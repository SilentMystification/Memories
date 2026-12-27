//! Finds out which version this is, for builds that are no release: the last release, how
//! many commits came after it, and the last of them, such as `0.2.6+25 (da71219)`.

use std::path::Path;
use std::process::Command;

fn git(arguments: &[&str]) -> Option<String> {
    let done = Command::new("git").args(arguments).output().ok()?;
    let text = String::from_utf8(done.stdout).ok()?;
    let text = text.trim();
    (done.status.success() && !text.is_empty()).then(|| text.to_owned())
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=MEMORIES_VERSION");
    // Each commit, change of the branch and new release writes to one of these.
    for file in ["HEAD", "logs/HEAD", "packed-refs", "refs/tags"] {
        let path = git(&["rev-parse", "--git-path", file]);
        // One that is not there would run this at every build.
        if let Some(path) = path.filter(|path| Path::new(path).exists()) {
            println!("cargo:rerun-if-changed={path}");
        }
    }
    let version = std::env::var("MEMORIES_VERSION").ok();
    let version = version.filter(|version| !version.is_empty());
    println!(
        "cargo:rustc-env=MEMORIES_BUILD={}",
        version.unwrap_or_else(local)
    );
}

fn local() -> String {
    // Such as v0.2.6-25-gda71219. The numbers before the 25 are those of a release.
    let known = git(&["describe", "--tags", "--long", "--match", "v[0-9]*"]);
    let known = known.and_then(|text| {
        let (rest, commit) = text.strip_prefix('v')?.rsplit_once("-g")?;
        let (release, count) = rest.rsplit_once('-')?;
        Some(format!("{release}+{count} ({commit})"))
    });
    known.unwrap_or_else(|| {
        // Without the releases, as in a copy that has only the last commit.
        let own = env!("CARGO_PKG_VERSION");
        match git(&["rev-parse", "--short", "HEAD"]) {
            Some(commit) => format!("{own}+ ({commit})"),
            None => format!("{own}+"),
        }
    })
}
