//! `mctl hydrate <dir>` on a fresh root: the closure of a crate whose path dependencies reach
//! fifteen repositories in a chain is cloned in one run. Each round of the fixed point clones the
//! one repository its graph's first dead path names, so a chain needs a round per repository.

use std::fs;
use std::path::Path;
use std::process::Command;
use tempfile::TempDir;

/// How many repositories the chain has: more than the twelve rounds hydrate once allowed.
const CHAIN_LENGTH: usize = 15;

fn git(path: &Path, args: &[&str]) {
    let output = Command::new("git")
        .current_dir(path)
        .args(args)
        .output()
        .unwrap();

    assert!(
        output.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// A repository at `path` with `files`, committed on `main`.
fn repository(path: &Path, files: &[(&str, String)]) {
    fs::create_dir_all(path).unwrap();
    git(path, &["init", "-q", "-b", "main"]);
    git(path, &["config", "user.email", "test@example.com"]);
    git(path, &["config", "user.name", "Test"]);

    for (file, content) in files {
        fs::write(path.join(file), content).unwrap();
    }

    git(path, &["add", "."]);
    git(path, &["commit", "-q", "-m", "One"]);
}

fn name_of(link: usize) -> String {
    format!("r{link:02}")
}

/// The crate of link `link` of the chain, which depends on the next link by path.
fn manifest_of(link: usize) -> String {
    let name = name_of(link);
    let package = format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\n");

    let is_last = link + 1 == CHAIN_LENGTH;
    if is_last {
        return package;
    }

    let next = name_of(link + 1);

    format!("{package}\n[dependencies]\n{next} = {{ path = \"../{next}\" }}\n")
}

#[test]
fn a_chain_longer_than_twelve_repositories_is_cloned_in_one_run() {
    let temp = TempDir::new().unwrap();
    let sources = temp.path().join("sources");
    let root = temp.path().join("root");
    fs::create_dir_all(&root).unwrap();

    let mut mirror = String::new();
    for link in 0..CHAIN_LENGTH {
        let name = name_of(link);
        let source = sources.join(&name);
        repository(&source, &[("Cargo.toml", manifest_of(link))]);

        mirror.push_str(&format!(
            "[[repositories]]\ngit = \"{}\"\npath = \"org/{name}\"\n\n",
            source.display()
        ));
    }
    fs::write(root.join("mirror.toml"), mirror).unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_mctl"))
        .current_dir(&root)
        .args(["hydrate", "org/r00"])
        .output()
        .unwrap();

    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    for link in 0..CHAIN_LENGTH {
        let cloned = root.join("org").join(name_of(link)).join("Cargo.toml");

        assert!(cloned.is_file(), "{} was not cloned", cloned.display());
    }
}
