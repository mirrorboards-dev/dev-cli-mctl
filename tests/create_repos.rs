//! Creating the repositories a mirror names on GitHub, against a stand-in `gh` that records every
//! call: org/existing and the owner org exist, every other repository and owner do not.
#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Command as StdCommand, Output};
use tempfile::TempDir;

const MIRROR: &str = r#"[[repositories]]
git = "git@github.com:org/workspace.git"
path = "."

[[repositories]]
git = "git@github.com:org/existing.git"
path = "group/existing"

[[repositories]]
git = "git@github.com:org/missing.git"
path = "group/missing"
"#;

const STAND_IN_GH: &str = r#"#!/bin/sh
echo "$*" >> "$GH_CALLS"
case "$1 $2" in
  "api repos/org/existing" | "api users/org")
    echo '{}'
    exit 0
    ;;
  "api repos/"* | "api users/"*)
    echo '{"message":"Not Found","status":"404"}'
    echo 'gh: Not Found (HTTP 404)' >&2
    exit 1
    ;;
  "repo create")
    exit 0
    ;;
esac
echo "unexpected gh call: $*" >&2
exit 2
"#;

#[test]
fn creates_every_missing_repository_as_private_and_leaves_existing_ones(
) -> Result<(), Box<dyn std::error::Error>> {
    let workspace = Workspace::new(MIRROR)?;

    let output = workspace.mctl(&["create-repos"])?;
    assert_success(&output, "mctl create-repos");

    let created = workspace.created_repositories()?;
    assert_eq!(
        created,
        vec![
            "repo create org/workspace --private".to_string(),
            "repo create org/missing --private".to_string(),
        ]
    );

    Ok(())
}

#[test]
fn dry_run_names_the_missing_repositories_and_creates_none(
) -> Result<(), Box<dyn std::error::Error>> {
    let workspace = Workspace::new(MIRROR)?;

    let output = workspace.mctl(&["create-repos", "--dry-run"])?;
    assert_success(&output, "mctl create-repos --dry-run");

    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("org/missing"), "stdout:\n{}", stdout);
    assert!(stdout.contains("org/workspace"), "stdout:\n{}", stdout);
    assert!(!stdout.contains("org/existing"), "stdout:\n{}", stdout);
    assert!(workspace.created_repositories()?.is_empty());

    Ok(())
}

#[test]
fn path_limits_the_run_to_one_entry() -> Result<(), Box<dyn std::error::Error>> {
    let workspace = Workspace::new(MIRROR)?;

    let output = workspace.mctl(&["create-repos", "--path", "group/missing"])?;
    assert_success(&output, "mctl create-repos --path group/missing");

    assert_eq!(
        workspace.created_repositories()?,
        vec!["repo create org/missing --private".to_string()]
    );

    Ok(())
}

#[test]
fn missing_owner_stops_the_run_before_anything_is_created() -> Result<(), Box<dyn std::error::Error>>
{
    let mirror = r#"[[repositories]]
git = "git@github.com:org/missing.git"
path = "group/missing"

[[repositories]]
git = "git@github.com:absent-org/new.git"
path = "absent/new"
"#;
    let workspace = Workspace::new(mirror)?;

    let output = workspace.mctl(&["create-repos"])?;

    assert!(!output.status.success(), "mctl create-repos succeeded");
    let all_output = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(all_output.contains("absent-org"), "output:\n{}", all_output);
    assert!(workspace.created_repositories()?.is_empty());

    Ok(())
}

#[test]
fn url_outside_github_stops_the_run_before_any_call() -> Result<(), Box<dyn std::error::Error>> {
    let mirror = r#"[[repositories]]
git = "git@gitlab.com:org/elsewhere.git"
path = "group/elsewhere"
"#;
    let workspace = Workspace::new(mirror)?;

    let output = workspace.mctl(&["create-repos"])?;

    assert!(!output.status.success(), "mctl create-repos succeeded");
    assert!(!workspace.calls_file.exists(), "gh was called");

    Ok(())
}

/// A mirror in a temporary directory, with a stand-in `gh` first on PATH.
struct Workspace {
    _temp_dir: TempDir,
    root: PathBuf,
    bin: PathBuf,
    calls_file: PathBuf,
}

impl Workspace {
    fn new(mirror: &str) -> Result<Self, Box<dyn std::error::Error>> {
        let temp_dir = TempDir::new()?;
        let root = temp_dir.path().join("mirror");
        let bin = temp_dir.path().join("bin");
        let calls_file = temp_dir.path().join("gh-calls");

        fs::create_dir_all(&root)?;
        fs::write(root.join("mirror.toml"), mirror)?;

        fs::create_dir_all(&bin)?;
        let gh = bin.join("gh");
        fs::write(&gh, STAND_IN_GH)?;
        fs::set_permissions(&gh, fs::Permissions::from_mode(0o755))?;

        Ok(Self {
            _temp_dir: temp_dir,
            root,
            bin,
            calls_file,
        })
    }

    fn mctl(&self, args: &[&str]) -> Result<Output, Box<dyn std::error::Error>> {
        let path = format!("{}:{}", self.bin.display(), std::env::var("PATH")?);

        let output = StdCommand::new(env!("CARGO_BIN_EXE_mctl"))
            .current_dir(&self.root)
            .env("PATH", path)
            .env("GH_CALLS", &self.calls_file)
            .args(args)
            .output()?;

        Ok(output)
    }

    /// The `gh repo create` calls, in order.
    fn created_repositories(&self) -> Result<Vec<String>, Box<dyn std::error::Error>> {
        if !self.calls_file.exists() {
            return Ok(Vec::new());
        }

        let calls = fs::read_to_string(&self.calls_file)?;
        let created = calls
            .lines()
            .filter(|call| call.starts_with("repo create"))
            .map(str::to_string)
            .collect();

        Ok(created)
    }
}

fn assert_success(output: &Output, command: &str) {
    assert!(
        output.status.success(),
        "{} failed\nstdout:\n{}\nstderr:\n{}",
        command,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}
