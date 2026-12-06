//! `mctl hydrate <dir> --into <layout> --from-workspace`: the closure of a directory is laid out
//! in another root as `git clone --shared` copies of the workspace's checkouts, with any branch of
//! a checkout, pushed or not, and nothing written into the checkouts. A workspace member glob
//! (`crates/*`) counts as its children.

use std::fs;
use std::path::Path;
use std::process::{Command, Output};
use tempfile::TempDir;

fn git(path: &Path, args: &[&str]) -> String {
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

    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

fn write(path: &Path, content: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, content).unwrap();
}

/// A checkout at `path` with `files`, committed on `main`.
fn checkout(path: &Path, files: &[(&str, &str)]) {
    fs::create_dir_all(path).unwrap();
    git(path, &["init", "-q", "-b", "main"]);
    git(path, &["config", "user.email", "test@example.com"]);
    git(path, &["config", "user.name", "Test"]);
    for (file, content) in files {
        write(&path.join(file), content);
    }
    git(path, &["add", "."]);
    git(path, &["commit", "-q", "-m", "One"]);
}

/// A workspace with an app whose workspace member glob reaches a crate that depends on a library
/// of another repository, and a third repository outside the closure.
fn workspace(root: &Path) {
    checkout(
        root,
        &[(
            "mirror.toml",
            r#"
[[repositories]]
git = "git@example.com:org/app.git"
path = "org/app"

[[repositories]]
git = "git@example.com:org/lib.git"
path = "org/lib"

[[repositories]]
git = "git@example.com:org/other.git"
path = "org/other"
"#,
        )],
    );
    checkout(
        &root.join("org/app"),
        &[
            ("Cargo.toml", "[workspace]\nmembers = [\"crates/*\"]\n"),
            (
                "crates/cli/Cargo.toml",
                "[package]\nname = \"cli\"\nversion = \"0.1.0\"\n\n[dependencies]\nlib = { path = \"../../../lib\" }\n",
            ),
        ],
    );
    checkout(
        &root.join("org/lib"),
        &[(
            "Cargo.toml",
            "[package]\nname = \"lib\"\nversion = \"0.1.0\"\n",
        )],
    );
    checkout(
        &root.join("org/other"),
        &[(
            "Cargo.toml",
            "[package]\nname = \"other\"\nversion = \"0.1.0\"\n",
        )],
    );
}

fn hydrate(workspace: &Path, layout: &Path, extra: &[&str]) -> Output {
    let mut args = vec![
        "hydrate",
        "org/app",
        "--into",
        layout.to_str().unwrap(),
        "--from-workspace",
    ];
    args.extend_from_slice(extra);

    Command::new(env!("CARGO_BIN_EXE_mctl"))
        .current_dir(workspace)
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn the_closure_is_cloned_from_the_checkouts_with_both_remotes() {
    let temp = TempDir::new().unwrap();
    let workspace_root = temp.path().join("workspace");
    let layout = temp.path().join("layout");
    workspace(&workspace_root);

    let output = hydrate(&workspace_root, &layout, &[]);
    assert!(output.status.success(), "{output:?}");

    let app = layout.join("org/app");
    assert!(app.join("crates/cli/Cargo.toml").is_file());
    assert!(layout.join("org/lib/Cargo.toml").is_file());
    assert!(!layout.join("org/other").exists());
    assert!(layout.join("mirror.toml").is_file());

    assert_eq!(
        git(&app, &["remote", "get-url", "origin"]),
        "git@example.com:org/app.git"
    );
    let workspace_remote = git(&app, &["remote", "get-url", "workspace"]);
    assert!(
        workspace_remote.ends_with("workspace/org/app"),
        "{workspace_remote}"
    );
    assert_eq!(git(&app, &["branch", "--show-current"]), "main");

    // The checkouts got no worktree and nothing else from the layout.
    let checkout_status = git(&workspace_root.join("org/app"), &["status", "--porcelain"]);
    assert!(checkout_status.is_empty(), "{checkout_status}");
}

#[test]
fn a_named_branch_of_a_checkout_is_taken_even_unpushed() {
    let temp = TempDir::new().unwrap();
    let workspace_root = temp.path().join("workspace");
    let layout = temp.path().join("layout");
    workspace(&workspace_root);

    let output = hydrate(&workspace_root, &layout, &[]);
    assert!(output.status.success(), "{output:?}");

    let lib_checkout = workspace_root.join("org/lib");
    git(&lib_checkout, &["switch", "-q", "-c", "fix"]);
    write(&lib_checkout.join("src/lib.rs"), "pub fn fixed() {}\n");
    git(&lib_checkout, &["add", "."]);
    git(&lib_checkout, &["commit", "-q", "-m", "Fix"]);

    let output = hydrate(&workspace_root, &layout, &["--ref", "org/lib=fix"]);
    assert!(output.status.success(), "{output:?}");

    let lib = layout.join("org/lib");
    assert_eq!(git(&lib, &["branch", "--show-current"]), "fix");
    assert!(lib.join("src/lib.rs").is_file());
}

#[test]
fn a_clone_with_uncommitted_changes_stays_as_it_is() {
    let temp = TempDir::new().unwrap();
    let workspace_root = temp.path().join("workspace");
    let layout = temp.path().join("layout");
    workspace(&workspace_root);

    let output = hydrate(&workspace_root, &layout, &[]);
    assert!(output.status.success(), "{output:?}");

    write(
        &layout.join("org/lib/Cargo.toml"),
        "# changed in the layout\n",
    );
    let output = hydrate(&workspace_root, &layout, &["--ref", "org/lib=main"]);

    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "{stderr}");
    assert!(stderr.contains("uncommitted changes"), "{stderr}");
    let kept = fs::read_to_string(layout.join("org/lib/Cargo.toml")).unwrap();
    assert_eq!(kept, "# changed in the layout\n");
}
