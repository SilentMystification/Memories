//! The only place of the program that goes online, and only if the user wants it: to look for
//! and fetch a new version, and to fetch models for faces. Nothing about the user, the
//! library or the photos is sent, only the address of a file. Every address is one of GitHub,
//! also after it was forwarded, and the connection is encrypted.

pub mod update;

use ring::digest;
use std::fmt;
use std::fs::File;
use std::io::{Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

/// Where the program and the models are.
const HOME: &str = "https://github.com/SilentMystification/Memories";
/// The same for programs, which have to ask here for what is no release.
const API: &str = "https://api.github.com/repos/SilentMystification/Memories";
/// GitHub keeps files of releases at two of them.
const HOSTS: [&str; 8] = [
    "github.com",
    "api.github.com",
    // Files of repositories, the second for large ones.
    "raw.githubusercontent.com",
    "media.githubusercontent.com",
    "objects.githubusercontent.com",
    "release-assets.githubusercontent.com",
    // One of the models for faces, which is too large for GitHub, and where it is kept. A star
    // stands for any name.
    "huggingface.co",
    "*.hf.co",
];
const MOST_FORWARDS: usize = 5;
/// Without a byte for so long, the connection is given up.
const PATIENCE: Duration = Duration::from_secs(30);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// The user does not want it any more.
    Stopped,
    /// No connection, or nobody answers.
    Unreachable(String),
    /// There is no such file.
    NotThere,
    /// It is not what it should be, or comes from somewhere else.
    Refused(String),
    /// It could not be stored.
    Disk(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Self::Stopped => write!(f, "it was stopped"),
            Self::Unreachable(why) => write!(f, "there is no connection: {why}"),
            Self::NotThere => write!(f, "the file is not there"),
            Self::Refused(why) => write!(f, "the download was refused: {why}"),
            Self::Disk(why) => write!(f, "it cannot be stored: {why}"),
        }
    }
}

impl std::error::Error for Error {}

fn disk(error: std::io::Error) -> Error {
    Error::Disk(error.to_string())
}

/// What a file must be.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Wanted<'a> {
    /// SHA-256 in hexadecimal digits.
    pub hash: &'a str,
    pub bytes: u64,
}

pub struct Online {
    agent: ureq::Agent,
    home: String,
    api: String,
    hosts: Vec<String>,
    scheme: &'static str,
}

static FORBIDDEN: AtomicBool = AtomicBool::new(false);

/// From now on nothing is asked of any server, for tests that press every button there is.
#[doc(hidden)]
pub fn forbid() {
    FORBIDDEN.store(true, Ordering::Relaxed);
}

impl Default for Online {
    fn default() -> Self {
        Self::new()
    }
}

impl Online {
    pub fn new() -> Self {
        let hosts = HOSTS.map(str::to_owned).to_vec();
        Self::with(HOME.into(), API.into(), hosts, "https://")
    }

    /// Asks a server on this computer instead.
    #[doc(hidden)]
    pub fn for_tests(home: &str) -> Self {
        let host = home.trim_start_matches("http://");
        let host = host.split('/').next().unwrap_or_default();
        Self::with(
            home.into(),
            format!("{home}/api"),
            vec![host.into()],
            "http://",
        )
    }

    fn with(home: String, api: String, hosts: Vec<String>, scheme: &'static str) -> Self {
        // The other one needs more tools to build. Nothing here is a secret, so it does not
        // matter what somebody could read in many years.
        #[allow(deprecated)]
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let tls = ureq::tls::TlsConfig::builder()
            .provider(ureq::tls::TlsProvider::Rustls)
            .root_certs(ureq::tls::RootCerts::WebPki)
            .unversioned_rustls_crypto_provider(provider)
            .build();
        let config = ureq::Agent::config_builder()
            .tls_config(tls)
            .https_only(scheme == "https://")
            // Each is looked at first.
            .max_redirects(0)
            .http_status_as_error(false)
            // The same for everybody, so it tells nothing about this one.
            .user_agent("Memories")
            .timeout_connect(Some(PATIENCE))
            .timeout_recv_response(Some(PATIENCE))
            .build();
        Self {
            agent: config.new_agent(),
            home,
            api,
            hosts,
            scheme,
        }
    }

    /// Whether this is an address that may be asked.
    fn is_allowed(&self, address: &str) -> bool {
        let Some(rest) = address.strip_prefix(self.scheme) else {
            return false;
        };
        let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
        // "github.com@elsewhere.org" and "github.com:99" are none of them.
        self.hosts
            .iter()
            .any(|allowed| match allowed.strip_prefix('*') {
                Some(end) => host.ends_with(end),
                None => allowed == host,
            })
    }

    fn ask(&self, address: &str) -> Result<ureq::http::Response<ureq::Body>, Error> {
        if FORBIDDEN.load(Ordering::Relaxed) {
            return Err(Error::Refused("no server may be asked".into()));
        }
        if !self.is_allowed(address) {
            return Err(Error::Refused("it is at another address".into()));
        }
        let answer = self.agent.get(address).call();
        answer.map_err(|error| Error::Unreachable(error.to_string()))
    }

    /// Where an address forwards to, if it does.
    fn forwarded(answer: &ureq::http::Response<ureq::Body>) -> Option<String> {
        let place = answer.headers().get("location")?.to_str().ok()?;
        answer.status().is_redirection().then(|| place.to_owned())
    }

    /// `path` is below the home of the program, or a whole address.
    fn open(&self, path: &str) -> Result<ureq::http::Response<ureq::Body>, Error> {
        let mut address = match path.contains("://") {
            true => path.to_owned(),
            false => format!("{}/{path}", self.home),
        };
        for _ in 0..MOST_FORWARDS {
            let answer = self.ask(&address)?;
            if let Some(next) = Self::forwarded(&answer) {
                address = next;
                continue;
            }
            return match answer.status().as_u16() {
                200 => Ok(answer),
                404 => Err(Error::NotThere),
                code => Err(Error::Unreachable(format!("answer {code}"))),
            };
        }
        Err(Error::Refused("it is forwarded without end".into()))
    }

    /// A short text.
    pub fn text(&self, path: &str) -> Result<String, Error> {
        self.beginning(path, 64 * 1024)
    }

    /// No more than so many bytes of a text.
    fn beginning(&self, path: &str, most: u64) -> Result<String, Error> {
        let mut answer = self.open(path)?;
        let mut text = Vec::new();
        let mut body = answer.body_mut().as_reader().take(most);
        body.read_to_end(&mut text)
            .map_err(|error| Error::Unreachable(error.to_string()))?;
        // The end can be in the middle of a letter.
        Ok(String::from_utf8_lossy(&text).into_owned())
    }

    /// Stores a file, which is only there once it is complete and is what was wanted.
    /// `progress` gets the bytes that are there, and stops it by returning `false`.
    pub fn file(
        &self,
        path: &str,
        wanted: Wanted,
        to: &Path,
        progress: &mut dyn FnMut(u64) -> bool,
    ) -> Result<(), Error> {
        let part = to.with_extension("part");
        let result = self.fetch(path, wanted, &part, progress);
        let result = result.and_then(|()| std::fs::rename(&part, to).map_err(disk));
        if result.is_err() {
            let _ = std::fs::remove_file(&part);
        }
        result
    }

    fn fetch(
        &self,
        path: &str,
        wanted: Wanted,
        part: &Path,
        progress: &mut dyn FnMut(u64) -> bool,
    ) -> Result<(), Error> {
        if !progress(0) {
            return Err(Error::Stopped);
        }
        let mut answer = self.open(path)?;
        let mut body = answer.body_mut().as_reader();
        if let Some(folder) = part.parent() {
            std::fs::create_dir_all(folder).map_err(disk)?;
        }
        let mut file = File::create(part).map_err(disk)?;
        let mut sum = digest::Context::new(&digest::SHA256);
        let mut buffer = vec![0; 64 * 1024];
        let mut bytes = 0;
        loop {
            let count = body
                .read(&mut buffer)
                .map_err(|error| Error::Unreachable(error.to_string()))?;
            if count == 0 {
                break;
            }
            bytes += count as u64;
            if bytes > wanted.bytes {
                return Err(Error::Refused("it is larger than it should be".into()));
            }
            sum.update(&buffer[..count]);
            file.write_all(&buffer[..count]).map_err(disk)?;
            if !progress(bytes) {
                return Err(Error::Stopped);
            }
        }
        let sum = hex(sum.finish().as_ref());
        if bytes != wanted.bytes || !sum.eq_ignore_ascii_case(wanted.hash) {
            return Err(Error::Refused("it is damaged or another file".into()));
        }
        file.sync_all().map_err(disk)
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Whether a file is what it should be, for one that was fetched before.
pub fn is_wanted(file: &Path, wanted: Wanted) -> bool {
    let sum = || -> std::io::Result<String> {
        let mut file = File::open(file)?;
        if file.metadata()?.len() != wanted.bytes {
            return Ok(String::new());
        }
        let mut sum = digest::Context::new(&digest::SHA256);
        let mut buffer = vec![0; 64 * 1024];
        loop {
            match file.read(&mut buffer)? {
                0 => break,
                count => sum.update(&buffer[..count]),
            }
        }
        Ok(hex(sum.finish().as_ref()))
    };
    sum().is_ok_and(|sum| sum.eq_ignore_ascii_case(wanted.hash))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_known_places_are_asked() {
        let online = Online::new();
        for good in [
            "https://github.com/a",
            "https://objects.githubusercontent.com/a?b=c",
            "https://huggingface.co/a",
            "https://us.aws.cdn.hf.co/a?b",
        ] {
            assert!(online.is_allowed(good), "{good}");
        }
        for bad in [
            "http://github.com/a",
            "https://github.com.elsewhere.org/a",
            "https://elsewhere.org/github.com",
            "https://github.com@elsewhere.org/a",
            "https://github.com:99/a",
            "https://gist.github.com/a",
            "https://hf.co.elsewhere.org/a",
            "https://elsewherehf.co/a",
            "https://a.hf.co@elsewhere.org/a",
            "https://cdn.huggingface.co/a",
            "file:///etc/passwd",
            "",
        ] {
            assert!(!online.is_allowed(bad), "{bad}");
            assert!(matches!(online.ask(bad), Err(Error::Refused(_))));
        }
    }
}
