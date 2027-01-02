//! Against a server on this computer. No test asks GitHub.

#![allow(clippy::disallowed_methods)]

use memories_online::update::{begin, Installed, Looked, Release, Track};
use memories_online::{is_wanted, Error, Online, Wanted};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::Path;
use std::sync::{Arc, Mutex};

type Files = Arc<Mutex<HashMap<String, (u16, String, Vec<u8>)>>>;

/// Answers with a status, a place to go on, and contents.
fn server() -> (String, Files, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let home = format!("http://{}", listener.local_addr().unwrap());
    let files = Files::default();
    let asked: Arc<Mutex<Vec<String>>> = Arc::default();
    let (known, seen) = (files.clone(), asked.clone());
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut lines = BufReader::new(stream.try_clone().unwrap()).lines();
            let mut head = Vec::new();
            while let Some(Ok(line)) = lines.next().filter(|l| !matches!(l, Ok(l) if l.is_empty()))
            {
                head.push(line);
            }
            seen.lock().unwrap().push(head.join("\n"));
            let path = head.first().and_then(|line| line.split(' ').nth(1));
            let found = known.lock().unwrap().get(path.unwrap_or("")).cloned();
            let (code, place, body) = found.unwrap_or((404, String::new(), Vec::new()));
            let mut stream = stream;
            let _ = write!(
                stream,
                "HTTP/1.1 {code} X\r\nLocation: {place}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(&body);
        }
    });
    (home, files, asked)
}

fn put(files: &Files, path: &str, body: &[u8]) {
    let file = (200, String::new(), body.to_vec());
    files.lock().unwrap().insert(path.into(), file);
}

fn forward(files: &Files, path: &str, to: &str) {
    let file = (302, to.into(), Vec::new());
    files.lock().unwrap().insert(path.into(), file);
}

/// Of "hello".
const HELLO: Wanted = Wanted {
    hash: "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824",
    bytes: 5,
};

#[test]
fn a_file_is_only_there_if_it_is_the_right_one() {
    let (home, files, asked) = server();
    let online = Online::for_tests(&home);
    let dir = tempfile::tempdir().unwrap();
    let to = dir.path().join("models/face.onnx");
    let fetch = |path: &str, wanted| online.file(path, wanted, &to, &mut |_| true);
    let left = || std::fs::read_dir(dir.path().join("models")).map_or(0, |all| all.count());

    assert_eq!(fetch("nothing", HELLO), Err(Error::NotThere));
    put(&files, "/wrong", b"hallo");
    put(&files, "/long", b"hello and more");
    put(&files, "/short", b"hell");
    for path in ["wrong", "long", "short"] {
        assert!(
            matches!(fetch(path, HELLO), Err(Error::Refused(_))),
            "{path}"
        );
        assert_eq!(left(), 0, "nothing is left of it");
    }
    put(&files, "/there", b"hello");
    forward(&files, "/right", &format!("{home}/there"));
    fetch("right", HELLO).unwrap();
    assert_eq!(std::fs::read(&to).unwrap(), b"hello");
    assert!(is_wanted(&to, HELLO));
    assert!(!is_wanted(&to, Wanted { bytes: 4, ..HELLO }));
    assert!(!is_wanted(dir.path(), HELLO));

    // To another place, or around in circles.
    forward(&files, "/away", "http://elsewhere.org/file");
    assert!(matches!(fetch("away", HELLO), Err(Error::Refused(_))));
    forward(&files, "/circle", &format!("{home}/circle"));
    assert!(matches!(fetch("circle", HELLO), Err(Error::Refused(_))));

    // Nothing is told but the address and the name of the program.
    let head = asked.lock().unwrap().join("\n").to_lowercase();
    let known = ["get ", "host:", "user-agent: memories", "accept"];
    for line in head.lines() {
        assert!(known.iter().any(|known| line.starts_with(known)), "{line}");
    }
}

#[test]
fn a_download_can_be_stopped() {
    let (home, files, _) = server();
    let online = Online::for_tests(&home);
    let dir = tempfile::tempdir().unwrap();
    put(&files, "/file", &vec![7; 1_000_000]);
    let to = dir.path().join("file");
    let wanted = Wanted {
        hash: "00",
        bytes: 1_000_000,
    };
    let mut calls = 0;
    let result = online.file("file", wanted, &to, &mut |_| {
        calls += 1;
        calls < 3
    });
    assert_eq!(result, Err(Error::Stopped));
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
}

fn packed(program: &[u8]) -> (Vec<u8>, String) {
    let mut out = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    out.write_all(program).unwrap();
    let out = out.finish().unwrap();
    let sum = ring::digest::digest(&ring::digest::SHA256, &out);
    let sum: String = sum.as_ref().iter().map(|b| format!("{b:02x}")).collect();
    let about = format!("{sum} {}\n", out.len());
    (out, about)
}

/// The name of the file for the computer that runs the tests.
fn name() -> &'static str {
    match std::env::consts::OS {
        "windows" => "update-windows-x64.gz",
        "macos" => "update-macos-arm64.gz",
        _ => "update-linux-x64.gz",
    }
}

#[test]
fn a_new_version_takes_the_place_of_the_old_one() {
    let (home, files, _) = server();
    let online = Online::for_tests(&home);
    assert_eq!(online.newer("0.2.3", Track::Release), Err(Error::NotThere));
    forward(
        &files,
        "/releases/latest",
        &format!("{home}/releases/tag/v0.3.0"),
    );
    assert_eq!(online.newer("0.3.0", Track::Release), Ok(Looked::Nothing));
    assert_eq!(
        online.newer("0.3.0-dev.4", Track::Release),
        Ok(Looked::Nothing)
    );
    let newer = |this| match online.newer(this, Track::Release) {
        Ok(Looked::New(release)) => release,
        other => panic!("{other:?}"),
    };
    let release = newer("0.2.3");
    let expected = Release {
        version: "0.3.0".into(),
        file: None,
        page: None,
    };
    assert_eq!(release, expected, "its file is not there yet");
    if !(cfg!(target_arch = "x86_64") || cfg!(target_os = "macos")) {
        return;
    }

    let dir = tempfile::tempdir().unwrap();
    let program = dir.path().join("memories.exe");
    std::fs::write(&program, "old").unwrap();
    let read = |path: &Path| std::fs::read_to_string(path).unwrap();
    let place = format!("/releases/download/v0.3.0/{}", name());
    let (file, about) = packed(b"new");
    put(&files, &format!("{place}.txt"), about.as_bytes());
    let release = newer("0.2.3").file.unwrap();

    // Damaged on its way: everything stays as it was.
    put(&files, &place, &vec![1; file.len()]);
    let noted = Installed::new("0.2.3", "0.2.10", 1);
    let result = online.install(&release, &program, &noted, &mut |_| true);
    assert!(matches!(result, Err(Error::Refused(_))));
    assert_eq!(read(&program), "old");
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);

    put(&files, &place, &file);
    online
        .install(&release, &program, &noted, &mut |_| true)
        .unwrap();
    assert_eq!(read(&program), "new");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&program).unwrap().permissions().mode();
        assert_eq!(mode & 0o111, 0o111, "it can be started");
    }
    begin(&program, "1.0.0");
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);

    // Nonsense about the file.
    for about in ["", "abc 5", &format!("{} x", "0".repeat(64))] {
        put(&files, &format!("{place}.txt"), about.as_bytes());
        assert!(online.newer("0.2.3", Track::Release).is_err(), "{about}");
    }
}

/// One of what the builds have made, as GitHub writes it.
fn made(version: &str, run: u32, expired: bool, from: u32) -> String {
    let kind = name().trim_start_matches("update-").trim_end_matches(".gz");
    format!(
        r#"{{"id":1,"name":"memories-alpha-{version}-{kind}","size_in_bytes":5,"expired": {expired},
        "workflow_run":{{"id":{run},"repository_id":7,"head_repository_id":{from}}}}}"#
    )
}

#[test]
fn betas_and_alphas_are_only_told_to_those_who_want_them() {
    if !(cfg!(target_arch = "x86_64") || cfg!(target_os = "macos")) {
        return;
    }
    let (home, files, _) = server();
    let online = Online::for_tests(&home);
    let latest = format!("{home}/releases/tag/v0.4.0");
    forward(&files, "/releases/latest", &latest);
    let entry = |version: &str| {
        // What is written about it is nobody's link.
        let text = "href=&quot;x/releases/tag/v9.0.0&quot;";
        format!("<link href=\"{home}/releases/tag/v{version}\"/>{text}")
    };
    let list = [entry("0.4.9"), entry("0.4.10"), entry("0.4.0")].concat();
    put(&files, "/releases.atom", list.as_bytes());
    let artifacts = "/api/actions/artifacts?per_page=100";
    let alphas = |all: &[String]| {
        let text = format!("{{\"artifacts\":[{}]}}", all.join(","));
        put(&files, artifacts, text.as_bytes());
    };
    let version = |this: &str, track| match online.newer(this, track).unwrap() {
        Looked::New(release) => (release.version, release.page),
        other => (format!("{other:?}"), None),
    };
    let plain = |version: &str| (version.to_owned(), None);
    let page = |run: u32| Some(format!("{home}/actions/runs/{run}#artifacts"));

    assert_eq!(version("0.4.0", Track::Release), plain("Nothing"));
    assert_eq!(version("0.4.0", Track::Beta), plain("0.4.10"));
    assert_eq!(version("0.4.10", Track::Beta), plain("Nothing"));
    alphas(&[
        made("0.4.11-30", 5, true, 7),
        made("0.4.11-31", 6, false, 8),
        made("0.4.11-9", 3, false, 7),
        made("0.4.11-12", 4, false, 7),
    ]);
    // Neither one that is gone nor one from somebody else.
    let newest = ("0.4.11-12".to_owned(), page(4));
    assert_eq!(version("0.4.10", Track::Alpha), newest);
    assert_eq!(version("0.4.11-9", Track::Alpha), newest);
    assert_eq!(version("0.4.11-12", Track::Alpha), plain("Nothing"));
    // After a week they are gone, and a beta can still be newer.
    alphas(&[made("0.4.11-12", 4, true, 7)]);
    assert_eq!(version("0.4.11-12", Track::Alpha), plain("NoAlphas"));
    assert_eq!(version("0.4.3-2", Track::Alpha), plain("0.4.10"));
}

/// GitHub is not always there. That is no error of ours, unless it stays like that.
fn patiently<T>(mut ask: impl FnMut() -> Result<T, Error>) -> Result<T, Error> {
    for pause in [5, 20, 60] {
        match ask() {
            Err(Error::Unreachable(why)) => eprintln!("{why}, and again in {pause} s"),
            other => return other,
        }
        std::thread::sleep(std::time::Duration::from_secs(pause));
    }
    ask()
}

/// Only when asked for, because every other test works without a connection.
#[test]
#[ignore = "asks GitHub"]
fn github_answers_as_expected() {
    let online = Online::new();
    for track in Track::ALL {
        // Only alphas need the part of GitHub that answers each address so many times an hour.
        // Its own computers share addresses, so nothing is wrong if they have used that up.
        let spent = |found: &Result<Looked, Error>| {
            let text = format!("{found:?}");
            track == Track::Alpha
                && ["answer 403", "answer 429"]
                    .iter()
                    .any(|no| text.contains(no))
        };
        let first = online.newer("0.0.1", track);
        if spent(&first) {
            println!("{track:?}: GitHub answers no more questions for now");
            continue;
        }
        let first = first.or_else(|_| patiently(|| online.newer("0.0.1", track)));
        let Ok(Looked::New(release)) = first else {
            panic!("nothing for {track:?}: {first:?}");
        };
        assert!(release.version.split('.').count() == 3, "{release:?}");
        println!("{track:?}: {release:?}");
        let last = online.newer("999.0.0", track);
        if spent(&last) {
            continue;
        }
        let last = last.or_else(|_| patiently(|| online.newer("999.0.0", track)));
        // For some days there may be no alpha builds.
        assert!(matches!(last, Ok(Looked::Nothing | Looked::NoAlphas)));
    }
    // The models for faces are where the program looks for them.
    // Not the largest one, which would be 260 MB for each run of this test.
    let small = |model: &memories_faces::Model| model.bytes < 100_000_000;
    let all = std::env::var_os("MEMORIES_ALL_MODELS").is_some();
    for model in memories_faces::MODELS
        .into_iter()
        .filter(|m| all || small(m))
    {
        let dir = tempfile::tempdir().unwrap();
        let wanted = Wanted {
            hash: model.hash,
            bytes: model.bytes,
        };
        let to = dir.path().join(model.file);
        patiently(|| online.file(model.address, wanted, &to, &mut |_| true)).unwrap();
        memories_faces::Sface::open(&to, &model, &Default::default()).unwrap();
    }
}

/// The promise to the user: no other part of the program can go online.
#[test]
fn nothing_else_goes_online() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let mut open = vec![crates.to_path_buf()];
    let mut seen = 0;
    while let Some(folder) = open.pop() {
        for file in std::fs::read_dir(folder).unwrap().flatten() {
            let path = file.path();
            if path.is_dir() {
                if !path.ends_with("online") && !path.ends_with("target") {
                    open.push(path);
                }
                continue;
            }
            let ending = path.extension().unwrap_or_default();
            if ending != "rs" && ending != "toml" {
                continue;
            }
            seen += 1;
            let text = std::fs::read_to_string(&path).unwrap();
            for word in [
                "std::net",
                "TcpStream",
                "UdpSocket",
                "ureq",
                "reqwest",
                "hyper",
            ] {
                assert!(!text.contains(word), "{word} in {}", path.display());
            }
        }
    }
    assert!(seen > 100, "{seen}");
}
