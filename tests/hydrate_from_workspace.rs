//! `mctl hydrate <dir> --into <layout> --from-workspace`: the closure of a directory is laid out
//! in another root as `git clone --shared` copies of the workspace's checkouts, with any branch of
//! a checkout, pushed or not, and nothing written into the checkouts. A workspace member glob
//! (`crates/*`) counts as its children. The workspace's root is laid out first, as a clone like
//! the others.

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
    checkout_adding(path, files, &["add", "."]);
}

/// The same, with the files added by `add_args`.
fn checkout_adding(path: &Path, files: &[(&str, &str)], add_args: &[&str]) {
    fs::create_dir_all(path).unwrap();
    git(path, &["init", "-q", "-b", "main"]);
    git(path, &["config", "user.email", "test@example.com"]);
    git(path, &["config", "user.name", "Test"]);
    for (file, content) in files {
        write(&path.join(file), content);
    }
    git(path, add_args);
    git(path, &["commit", "-q", "-m", "One"]);
}

const ROOT_MANIFEST: &str = "[workspace.package]\nedition = \"2021\"\n";

const ROOT_URL: &str = "git@example.com:org/workspace.git";

fn mirror_toml(with_root: bool) -> String {
    let root = if with_root {
        format!("[[repositories]]\ngit = \"{ROOT_URL}\"\npath = \".\"\n\n")
    } else {
        String::new()
    };

    format!(
        r#"{root}[[repositories]]
git = "git@example.com:org/app.git"
path = "org/app"

[[repositories]]
git = "git@example.com:org/lib.git"
path = "org/lib"

[[repositories]]
git = "git@example.com:org/other.git"
path = "org/other"
"#
    )
}

/// A workspace with an app whose workspace member glob reaches a crate that depends on a library
/// of another repository, and a third repository outside the closure.
fn workspace(root: &Path) {
    workspace_with(root, true);
}

/// The root ignores every top-level entry, as a real mirror's does, and tracks its files by force.
fn workspace_with(root: &Path, with_root: bool) {
    checkout_adding(
        root,
        &[
            (".gitignore", "/*\n!mirrors/\n!mirrors/**\n"),
            ("Cargo.toml", ROOT_MANIFEST),
            ("mirror.toml", &mirror_toml(with_root)),
        ],
        &["add", "-f", "."],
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
    assert!(layout.join(".git").exists());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("3 repositories"), "{stdout}");
    let alternates = fs::read_to_string(layout.join(".git/objects/info/alternates")).unwrap();
    let objects = workspace_root.canonicalize().unwrap().join(".git/objects");
    assert_eq!(alternates.trim(), objects.to_str().unwrap());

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

fn tracked_root_commit(workspace: &Path, content: &str) -> String {
    write(&workspace.join("Cargo.toml"), content);
    git(workspace, &["commit", "-q", "-am", "Root change"]);
    git(workspace, &["rev-parse", "HEAD"])
}

#[test]
fn the_root_is_a_clone_of_the_workspace_root_like_the_others() {
    let temp = TempDir::new().unwrap();
    let workspace_root = temp.path().join("workspace");
    let layout = temp.path().join("layout");
    workspace(&workspace_root);
    write(&workspace_root.join("Cargo.toml"), "# not committed\n");

    let output = hydrate(&workspace_root, &layout, &[]);
    assert!(output.status.success(), "{output:?}");

    assert_eq!(git(&layout, &["remote", "get-url", "origin"]), ROOT_URL);
    let workspace_remote = git(&layout, &["remote", "get-url", "workspace"]);
    assert!(
        workspace_remote.ends_with("/workspace"),
        "{workspace_remote}"
    );
    assert_eq!(
        git(&layout, &["rev-parse", "HEAD"]),
        git(&workspace_root, &["rev-parse", "HEAD"])
    );
    assert_eq!(git(&layout, &["branch", "--show-current"]), "main");
    assert_eq!(
        git(&layout, &["rev-parse", "--abbrev-ref", "main@{upstream}"]),
        "workspace/main"
    );

    // The uncommitted change of the workspace root does not reach the layout.
    let manifest = fs::read_to_string(layout.join("Cargo.toml")).unwrap();
    assert_eq!(manifest, ROOT_MANIFEST);

    let status = git(&layout, &["status", "--porcelain"]);
    assert!(status.is_empty(), "{status}");

    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout
            .lines()
            .any(|line| line.trim_start().starts_with(". main ")),
        "{stdout}"
    );
}

#[test]
fn ref_of_the_root_takes_a_commit_detached() {
    let temp = TempDir::new().unwrap();
    let workspace_root = temp.path().join("workspace");
    let layout = temp.path().join("layout");
    workspace(&workspace_root);
    let first = git(&workspace_root, &["rev-parse", "HEAD"]);
    tracked_root_commit(&workspace_root, "# newer\n");

    let wanted = format!(".={first}");
    let output = hydrate(&workspace_root, &layout, &["--ref", &wanted]);
    assert!(output.status.success(), "{output:?}");

    assert_eq!(git(&layout, &["branch", "--show-current"]), "");
    assert_eq!(git(&layout, &["rev-parse", "HEAD"]), first);
    let manifest = fs::read_to_string(layout.join("Cargo.toml")).unwrap();
    assert_eq!(manifest, ROOT_MANIFEST);
}

#[test]
fn a_rerun_keeps_a_dirty_root_and_fast_forwards_a_clean_one() {
    let temp = TempDir::new().unwrap();
    let workspace_root = temp.path().join("workspace");
    let layout = temp.path().join("layout");
    workspace(&workspace_root);

    let output = hydrate(&workspace_root, &layout, &[]);
    assert!(output.status.success(), "{output:?}");

    let before = git(&layout, &["rev-parse", "HEAD"]);
    let newer = tracked_root_commit(&workspace_root, "# newer\n");
    write(&layout.join("Cargo.toml"), "# changed in the layout\n");
    let output = hydrate(&workspace_root, &layout, &["--ref", ".=main"]);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "{stderr}");
    assert!(stderr.contains("uncommitted changes"), "{stderr}");
    let kept = fs::read_to_string(layout.join("Cargo.toml")).unwrap();
    assert_eq!(kept, "# changed in the layout\n");
    assert_eq!(git(&layout, &["rev-parse", "HEAD"]), before);

    git(&layout, &["checkout", "--quiet", "--", "Cargo.toml"]);
    let output = hydrate(&workspace_root, &layout, &["--ref", ".=main"]);
    assert!(output.status.success(), "{output:?}");
    assert_eq!(git(&layout, &["rev-parse", "HEAD"]), newer);
}

#[test]
fn a_non_empty_directory_without_git_is_not_a_layout() {
    let temp = TempDir::new().unwrap();
    let workspace_root = temp.path().join("workspace");
    let layout = temp.path().join("layout");
    workspace(&workspace_root);
    write(&layout.join("Cargo.toml"), "# an old layout\n");

    let output = hydrate(&workspace_root, &layout, &[]);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "{stderr}");
    assert!(stderr.contains("not a layout"), "{stderr}");

    let mut entries: Vec<String> = fs::read_dir(&layout)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    entries.sort();
    assert_eq!(entries, ["Cargo.toml"]);
    let kept = fs::read_to_string(layout.join("Cargo.toml")).unwrap();
    assert_eq!(kept, "# an old layout\n");
}

#[test]
fn a_manifest_without_a_root_repository_fails_before_writing() {
    let temp = TempDir::new().unwrap();
    let workspace_root = temp.path().join("workspace");
    let layout = temp.path().join("layout");
    workspace_with(&workspace_root, false);

    let output = hydrate(&workspace_root, &layout, &[]);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "{stderr}");
    assert!(stderr.contains("path = \".\""), "{stderr}");

    assert!(!layout.exists(), "the layout was created");
}

#[test]
fn an_existing_empty_directory_takes_the_layout() {
    let temp = TempDir::new().unwrap();
    let workspace_root = temp.path().join("workspace");
    let layout = temp.path().join("layout");
    workspace(&workspace_root);
    fs::create_dir_all(&layout).unwrap();

    let output = hydrate(&workspace_root, &layout, &[]);
    assert!(output.status.success(), "{output:?}");
    assert!(layout.join(".git").exists());
}

#[test]
fn an_old_layout_with_root_files_and_clones_is_refused_untouched() {
    let temp = TempDir::new().unwrap();
    let workspace_root = temp.path().join("workspace");
    let layout = temp.path().join("layout");
    workspace(&workspace_root);
    write(&layout.join(".gitignore"), "/*\n");
    write(&layout.join("Cargo.toml"), "# an old layout\n");
    write(&layout.join("mirror.toml"), "# old\n");
    fs::create_dir_all(layout.join("org/app")).unwrap();
    git(&layout.join("org/app"), &["init", "-q"]);

    let output = hydrate(&workspace_root, &layout, &[]);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "{stderr}");
    assert!(stderr.contains("not a layout"), "{stderr}");
    assert!(!layout.join(".git").exists());
    assert!(layout.join("org/app/.git").exists());
    let kept = fs::read_to_string(layout.join("Cargo.toml")).unwrap();
    assert_eq!(kept, "# an old layout\n");
}

#[test]
fn an_untracked_file_in_the_layout_root_counts_as_a_change() {
    let temp = TempDir::new().unwrap();
    let workspace_root = temp.path().join("workspace");
    let layout = temp.path().join("layout");
    workspace(&workspace_root);

    let output = hydrate(&workspace_root, &layout, &[]);
    assert!(output.status.success(), "{output:?}");

    write(&layout.join("mirrors/x.toml"), "# new\n");
    let output = hydrate(&workspace_root, &layout, &["--ref", ".=main"]);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "{stderr}");
    assert!(stderr.contains("uncommitted changes"), "{stderr}");
}

#[test]
fn the_members_come_from_the_commit_the_layout_root_gets() {
    let temp = TempDir::new().unwrap();
    let workspace_root = temp.path().join("workspace");
    let layout = temp.path().join("layout");
    workspace(&workspace_root);
    let with_member =
        tracked_root_commit(&workspace_root, "[workspace]\nmembers = [\"org/other\"]\n");
    tracked_root_commit(&workspace_root, "[workspace]\n");

    let wanted = format!(".={with_member}");
    let output = hydrate(&workspace_root, &layout, &["--ref", &wanted]);
    assert!(output.status.success(), "{output:?}");
    assert!(layout.join("org/other/Cargo.toml").is_file());
}

#[test]
fn an_uncommitted_unparsable_root_manifest_does_not_stop_the_layout() {
    let temp = TempDir::new().unwrap();
    let workspace_root = temp.path().join("workspace");
    let layout = temp.path().join("layout");
    workspace(&workspace_root);
    write(&workspace_root.join("Cargo.toml"), "this is [not toml\n");

    let output = hydrate(&workspace_root, &layout, &[]);
    assert!(output.status.success(), "{output:?}");
    let manifest = fs::read_to_string(layout.join("Cargo.toml")).unwrap();
    assert_eq!(manifest, ROOT_MANIFEST);
}

#[test]
fn a_layout_inside_the_workspace_is_refused_before_anything_is_created() {
    let temp = TempDir::new().unwrap();
    let workspace_root = temp.path().join("workspace");
    workspace(&workspace_root);
    let layout = workspace_root.join("newdir");

    let output = hydrate(&workspace_root, &layout, &[]);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "{stderr}");
    assert!(stderr.contains("inside the workspace"), "{stderr}");
    assert!(!layout.exists());
}

const MEMBER_OTHER: &str = "[workspace]\nmembers = [\"org/other\"]\n";

fn layout_commit(layout: &Path, content: &str) -> String {
    git(layout, &["config", "user.email", "test@example.com"]);
    git(layout, &["config", "user.name", "Test"]);
    write(&layout.join("Cargo.toml"), content);
    git(layout, &["commit", "-q", "-am", "Layout change"]);
    git(layout, &["rev-parse", "HEAD"])
}

fn hydrated(workspace_root: &Path, layout: &Path) {
    let output = hydrate(workspace_root, layout, &[]);
    assert!(output.status.success(), "{output:?}");
}

#[test]
fn a_local_branch_ahead_of_the_workspace_gives_its_members() {
    let temp = TempDir::new().unwrap();
    let workspace_root = temp.path().join("workspace");
    let layout = temp.path().join("layout");
    workspace(&workspace_root);
    hydrated(&workspace_root, &layout);
    assert!(!layout.join("org/other").exists());
    let ahead = layout_commit(&layout, MEMBER_OTHER);

    let output = hydrate(&workspace_root, &layout, &["--ref", ".=main"]);
    assert!(output.status.success(), "{output:?}");
    assert_eq!(git(&layout, &["rev-parse", "HEAD"]), ahead);
    assert!(layout.join("org/other/Cargo.toml").is_file());
}

#[test]
fn a_commit_that_exists_only_in_the_layout_can_be_named() {
    let temp = TempDir::new().unwrap();
    let workspace_root = temp.path().join("workspace");
    let layout = temp.path().join("layout");
    workspace(&workspace_root);
    hydrated(&workspace_root, &layout);
    let ahead = layout_commit(&layout, MEMBER_OTHER);
    git(&layout, &["checkout", "-q", "--detach", "HEAD~1"]);

    let wanted = format!(".={ahead}");
    let output = hydrate(&workspace_root, &layout, &["--ref", &wanted]);
    assert!(output.status.success(), "{output:?}");
    assert_eq!(git(&layout, &["rev-parse", "HEAD"]), ahead);
    assert!(layout.join("org/other/Cargo.toml").is_file());
}

#[test]
fn a_rerun_without_ref_reads_the_members_of_the_layout_root() {
    let temp = TempDir::new().unwrap();
    let workspace_root = temp.path().join("workspace");
    let layout = temp.path().join("layout");
    workspace(&workspace_root);
    hydrated(&workspace_root, &layout);
    tracked_root_commit(&workspace_root, MEMBER_OTHER);

    let output = hydrate(&workspace_root, &layout, &[]);
    assert!(output.status.success(), "{output:?}");
    assert!(!layout.join("org/other").exists());

    let output = hydrate(&workspace_root, &layout, &["--ref", ".=main"]);
    assert!(output.status.success(), "{output:?}");
    assert!(layout.join("org/other/Cargo.toml").is_file());
}

#[test]
fn a_dirty_layout_root_gives_the_members_of_its_working_file() {
    let temp = TempDir::new().unwrap();
    let workspace_root = temp.path().join("workspace");
    let layout = temp.path().join("layout");
    workspace(&workspace_root);
    hydrated(&workspace_root, &layout);
    write(&layout.join("Cargo.toml"), MEMBER_OTHER);

    let output = hydrate(&workspace_root, &layout, &[]);
    assert!(output.status.success(), "{output:?}");
    assert!(layout.join("org/other/Cargo.toml").is_file());
}

#[test]
fn a_root_commit_without_a_manifest_lays_out_without_members() {
    let temp = TempDir::new().unwrap();
    let workspace_root = temp.path().join("workspace");
    let layout = temp.path().join("layout");
    workspace(&workspace_root);
    git(&workspace_root, &["rm", "-q", "Cargo.toml"]);
    git(&workspace_root, &["commit", "-q", "-m", "No manifest"]);

    let output = hydrate(&workspace_root, &layout, &[]);
    assert!(output.status.success(), "{output:?}");
    assert!(!layout.join("Cargo.toml").exists());
    assert!(!layout.join("org/other").exists());
}

#[test]
fn a_glob_member_of_the_root_lays_out_the_directory_children() {
    let temp = TempDir::new().unwrap();
    let workspace_root = temp.path().join("workspace");
    let layout = temp.path().join("layout");
    workspace(&workspace_root);
    tracked_root_commit(&workspace_root, "[workspace]\nmembers = [\"org/*\"]\n");

    let output = hydrate(&workspace_root, &layout, &[]);
    assert!(output.status.success(), "{output:?}");
    assert!(layout.join("org/other/Cargo.toml").is_file());
}

#[test]
fn a_relative_layout_with_the_configuration_named_from_outside_succeeds() {
    let temp = TempDir::new().unwrap();
    let workspace_root = temp.path().join("workspace");
    let elsewhere = temp.path().join("elsewhere");
    workspace(&workspace_root);
    fs::create_dir_all(&elsewhere).unwrap();

    let config = workspace_root.join("mirror.toml");
    let output = Command::new(env!("CARGO_BIN_EXE_mctl"))
        .current_dir(&elsewhere)
        .args(["-c", config.to_str().unwrap()])
        .args(["hydrate", "org/app", "--into", "layout", "--from-workspace"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    assert!(elsewhere.join("layout/.git").exists());
}

#[test]
fn dots_in_a_relative_layout_are_resolved_before_looking_for_its_place() {
    let temp = TempDir::new().unwrap();
    let workspace_root = temp.path().join("workspace");
    workspace(&workspace_root);

    let output = Command::new(env!("CARGO_BIN_EXE_mctl"))
        .current_dir(&workspace_root)
        .args(["hydrate", "org/app", "--from-workspace"])
        .args(["--into", "newdir/../../escape"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    assert!(temp.path().join("escape/.git").exists());
    assert!(!workspace_root.join("newdir").exists());
}

fn hydrate_dir(workspace: &Path, dir: &str, layout: &Path, extra: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_mctl"))
        .current_dir(workspace)
        .args(["hydrate", dir, "--into", layout.to_str().unwrap()])
        .arg("--from-workspace")
        .args(extra)
        .output()
        .unwrap()
}

fn refused_with(output: &Output, message: &str) {
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "{stderr}");
    assert!(stderr.contains(message), "{stderr}");
}

#[test]
fn a_dir_no_repository_covers_is_refused_before_anything_is_written() {
    let temp = TempDir::new().unwrap();
    let workspace_root = temp.path().join("workspace");
    let layout = temp.path().join("layout");
    workspace(&workspace_root);

    let output = hydrate_dir(&workspace_root, "typo/dir", &layout, &[]);
    refused_with(&output, "no repository covers typo/dir");
    assert!(!layout.exists());
}

#[test]
fn a_typo_dir_does_not_move_the_root_of_an_existing_layout() {
    let temp = TempDir::new().unwrap();
    let workspace_root = temp.path().join("workspace");
    let layout = temp.path().join("layout");
    workspace(&workspace_root);
    hydrated(&workspace_root, &layout);
    let before = git(&layout, &["rev-parse", "HEAD"]);
    tracked_root_commit(&workspace_root, "# newer\n");

    let output = hydrate_dir(&workspace_root, "typo/dir", &layout, &["--ref", ".=main"]);
    refused_with(&output, "no repository covers typo/dir");
    assert_eq!(git(&layout, &["rev-parse", "HEAD"]), before);
}

#[test]
fn a_bogus_root_ref_is_refused_before_anything_is_written() {
    let temp = TempDir::new().unwrap();
    let workspace_root = temp.path().join("workspace");
    let layout = temp.path().join("layout");
    workspace(&workspace_root);

    let output = hydrate(&workspace_root, &layout, &["--ref", ".=bogus"]);
    refused_with(&output, "names no branch, tag or commit of the root");
    assert!(!layout.exists());
}

#[test]
fn a_bogus_root_ref_leaves_an_existing_layout_where_it_is() {
    let temp = TempDir::new().unwrap();
    let workspace_root = temp.path().join("workspace");
    let layout = temp.path().join("layout");
    workspace(&workspace_root);
    hydrated(&workspace_root, &layout);
    let before = git(&layout, &["rev-parse", "HEAD"]);

    let output = hydrate(&workspace_root, &layout, &["--ref", ".=bogus"]);
    refused_with(&output, "names no branch, tag or commit of the root");
    assert_eq!(git(&layout, &["rev-parse", "HEAD"]), before);
}

#[cfg(unix)]
fn symlink(target: &Path, link: &Path) {
    std::os::unix::fs::symlink(target, link).unwrap();
}

#[cfg(unix)]
#[test]
fn a_symlink_to_a_workspace_subdirectory_is_refused() {
    let temp = TempDir::new().unwrap();
    let workspace_root = temp.path().join("workspace");
    workspace(&workspace_root);
    let link = temp.path().join("link");
    symlink(&workspace_root.join("org"), &link);

    let output = hydrate(&workspace_root, &link.join("newdir"), &[]);
    refused_with(&output, "inside the workspace");
    assert!(!workspace_root.join("org/newdir").exists());
}

#[cfg(unix)]
#[test]
fn dots_after_a_symlink_are_resolved_as_the_system_does() {
    let temp = TempDir::new().unwrap();
    let workspace_root = temp.path().join("workspace");
    workspace(&workspace_root);
    fs::create_dir_all(temp.path().join("deep/a")).unwrap();
    symlink(&temp.path().join("deep/a"), &temp.path().join("link"));
    symlink(&workspace_root.join("org"), &temp.path().join("link-ws"));

    let output = hydrate(&workspace_root, &temp.path().join("link/../lay"), &[]);
    assert!(output.status.success(), "{output:?}");
    assert!(temp.path().join("deep/lay/.git").exists());
    assert!(!temp.path().join("lay").exists());

    let output = hydrate(&workspace_root, &temp.path().join("link-ws/../lay2"), &[]);
    refused_with(&output, "inside the workspace");
    assert!(!workspace_root.join("lay2").exists());
}

/// `<workspace>` as the firmlink of macOS names it, which the canonical path does not resolve.
#[cfg(target_os = "macos")]
fn through_firmlink(path: &Path) -> std::path::PathBuf {
    let real = path.canonicalize().unwrap();
    let through = Path::new("/System/Volumes/Data").join(real.strip_prefix("/").unwrap());
    assert!(through.exists(), "{} does not exist", through.display());
    through
}

#[cfg(target_os = "macos")]
#[test]
fn a_path_through_a_firmlink_into_the_workspace_is_refused() {
    let temp = TempDir::new().unwrap();
    let workspace_root = temp.path().join("workspace");
    workspace(&workspace_root);

    let through = through_firmlink(&workspace_root);
    let output = hydrate(&workspace_root, &through.join("newdir"), &[]);
    refused_with(&output, "inside the workspace");
    assert!(!workspace_root.join("newdir").exists());

    let output = hydrate(&workspace_root, &through.join("org/app/x"), &[]);
    refused_with(&output, "inside the workspace");
    assert!(!workspace_root.join("org/app/x").exists());
}

#[cfg(target_os = "macos")]
#[test]
fn a_symlink_through_a_firmlink_into_the_workspace_is_refused() {
    let temp = TempDir::new().unwrap();
    let workspace_root = temp.path().join("workspace");
    workspace(&workspace_root);
    let link = temp.path().join("fl-link");
    symlink(&through_firmlink(&workspace_root).join("org"), &link);

    let output = hydrate(&workspace_root, &link.join("newdir"), &[]);
    refused_with(&output, "inside the workspace");
    assert!(!workspace_root.join("org/newdir").exists());
}

#[test]
fn a_branch_made_only_in_the_workspace_root_can_be_taken_by_a_rerun() {
    let temp = TempDir::new().unwrap();
    let workspace_root = temp.path().join("workspace");
    let layout = temp.path().join("layout");
    workspace(&workspace_root);
    hydrated(&workspace_root, &layout);
    git(&workspace_root, &["switch", "-q", "-c", "feat"]);
    tracked_root_commit(&workspace_root, "# feat\n");

    let output = hydrate(&workspace_root, &layout, &["--ref", ".=feat"]);
    assert!(output.status.success(), "{output:?}");
    assert_eq!(git(&layout, &["branch", "--show-current"]), "feat");
    assert_eq!(
        git(&layout, &["rev-parse", "--abbrev-ref", "feat@{upstream}"]),
        "workspace/feat"
    );
}

#[cfg(unix)]
#[test]
fn a_dangling_symlink_before_dots_is_refused_and_nothing_is_created() {
    let temp = TempDir::new().unwrap();
    let workspace_root = temp.path().join("workspace");
    workspace(&workspace_root);
    let link = temp.path().join("dl");
    symlink(&workspace_root.join("notyet"), &link);

    let output = hydrate(&workspace_root, &link.join("../lay-d"), &[]);
    refused_with(&output, "dangling symlink");
    assert!(!workspace_root.join("notyet").exists());
    assert!(!workspace_root.join("lay-d").exists());
    assert!(!temp.path().join("lay-d").exists());
}
