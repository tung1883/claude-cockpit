//! Freezes what the repository views say about a small fixed repository, so that moving the code into
//! its own crate cannot change it unnoticed. `UPDATE_GOLDEN=1` writes the expected files anew.

use serde::Serialize;
use sha1::{Digest, Sha1};
use std::path::{Path, PathBuf};
use std::process::Command;
use umbr_repomap::{archdocs, flows, repomap, rules, Host};

fn git(root: &Path, args: &[&str]) {
    let fixed = "2026-01-01T00:00:00Z";
    let done = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "core.autocrlf=false", "-c", "commit.gpgsign=false"])
        .args(args)
        .env("GIT_AUTHOR_DATE", fixed)
        .env("GIT_COMMITTER_DATE", fixed)
        .output()
        .expect("git runs");
    assert!(done.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&done.stderr));
}

fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap().flatten() {
        let target = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

/// The JSON of `value` with the places that differ between computers replaced.
fn plain<T: Serialize>(value: &T, root: &Path) -> String {
    let mut text = serde_json::to_string_pretty(value).unwrap();
    let canonical = std::fs::canonicalize(root).unwrap();
    for path in [canonical.as_path(), root] {
        let path = path.to_string_lossy();
        for form in [path.to_string(), path.replace('\\', "/")] {
            let quoted = serde_json::to_string(&form).unwrap();
            text = text.replace(&quoted[1..quoted.len() - 1], "<root>");
        }
    }
    text + "\n"
}

fn compare(name: &str, found: String) {
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/repomap/expected").join(name);
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, &found).unwrap();
    }
    let expected = std::fs::read_to_string(&file).unwrap_or_else(|_| panic!("{} is missing", file.display()));
    assert_eq!(found, expected, "{name} changed");
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Where this computer keeps what it knows about a repository: the name comes from the path of its git
/// folder. Changing it would lose every user's approved commands and run history.
fn local_file(data: &Path, root: &Path) -> PathBuf {
    let common = std::fs::canonicalize(root.join(".git")).unwrap();
    let mut text = common.to_string_lossy().replace('\\', "/");
    if cfg!(windows) {
        text = text.to_lowercase();
    }
    data.join("rules").join(format!("{}.json", hex(&Sha1::digest(text.as_bytes()))))
}

#[test]
fn repository_views_stay_as_they_are() {
    let base = std::env::temp_dir().join(format!("umbr-golden-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let (root, data) = (base.join("repo"), base.join("data"));
    let host = Host { data_dir: data.clone(), drop_env: Vec::new() };
    copy(&Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/repomap/repo"), &root);
    git(&root, &["init", "-q", "-b", "main"]);
    git(&root, &["add", "-A"]);
    git(&root, &["commit", "-qm", "start"]);

    let map = repomap::scan(&root).unwrap();
    compare("map.json", plain(&map, &root));
    compare("pages.json", plain(&archdocs::plan(&root, &map).unwrap(), &root));
    compare("flows.json", plain(&flows::list(&root).unwrap(), &root));
    compare("rules.json", plain(&rules::report(&host, &root).unwrap(), &root));

    rules::approve(&host, &root, "totals-are-priced", "cargo test total").unwrap();
    let local = local_file(&data, &root);
    assert!(local.is_file(), "approvals moved: {} is not there", local.display());

    let _ = std::fs::remove_dir_all(base);
}
