//! `mctl sync`: a repository pinned by `rev` or `tag` ends at exactly its pin, cloned or not, a
//! repository that fails fails the whole sync, and `--into` lays the repositories out under
//! another root than the configuration's directory.

use std::fs;
use std::path::{Path, PathBuf};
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

fn mctl(path: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_mctl"))
        .current_dir(path)
        .args(args)
        .output()
        .unwrap()
}

fn describe(output: &Output) -> String {
    format!(
        "status: {}\nstdout:\n{}\nstderr:\n{}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

/// An origin with two commits on main, the first tagged `v1`. Returns the origin and both commits.
fn origin_with_two_commits(root: &Path, name: &str) -> (PathBuf, String, String) {
    let origin = root.join(name);
    fs::create_dir_all(&origin).unwrap();

    git(&origin, &["init", "-b", "main"]);
    git(&origin, &["config", "user.email", "test@example.com"]);
    git(&origin, &["config", "user.name", "Test"]);

    fs::write(origin.join("lib.rs"), "pub fn one() {}\n").unwrap();
    git(&origin, &["add", "."]);
    git(&origin, &["commit", "-m", "One"]);
    git(&origin, &["tag", "-a", "v1", "-m", "v1"]);
    let first = git(&origin, &["rev-parse", "HEAD"]);

    fs::write(origin.join("lib.rs"), "pub fn two() {}\n").unwrap();
    git(&origin, &["commit", "-am", "Two"]);
    let second = git(&origin, &["rev-parse", "HEAD"]);

    (origin, first, second)
}

fn entry(origin: &Path, path: &str, pin: &str) -> String {
    format!(
        "[[repositories]]\ngit = {:?}\npath = {path:?}\n{pin}\n\n",
        origin.to_str().unwrap()
    )
}

fn write_config(workspace: &Path, entries: &[String]) {
    fs::create_dir_all(workspace).unwrap();
    fs::write(workspace.join("mirror.toml"), entries.concat()).unwrap();
}

fn head(checkout: &Path) -> String {
    git(checkout, &["rev-parse", "HEAD"])
}

fn is_detached(checkout: &Path) -> bool {
    git(checkout, &["branch", "--show-current"]).is_empty()
}

#[test]
fn a_repository_that_fails_fails_the_sync_and_every_failure_is_named() {
    let temp = TempDir::new().unwrap();
    let root = temp.path();
    let (origin, _, _) = origin_with_two_commits(root, "dep");
    let workspace = root.join("workspace");
    let missing_origin = root.join("missing");
    write_config(
        &workspace,
        &[
            entry(&origin, "deps/good", ""),
            entry(&missing_origin, "deps/gone", ""),
            entry(
                &origin,
                "deps/wrong-rev",
                "rev = \"2222222222222222222222222222222222222222\"",
            ),
        ],
    );

    let output = mctl(&workspace, &["sync"]);

    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "{}", describe(&output));
    assert!(stderr.contains("deps/gone"), "{}", describe(&output));
    assert!(stderr.contains("deps/wrong-rev"), "{}", describe(&output));
    assert!(
        stderr.contains("2222222222222222222222222222222222222222"),
        "{}",
        describe(&output)
    );
    assert!(!stderr.contains("deps/good"), "{}", describe(&output));
    assert!(workspace.join("deps/good/.git").exists());
}

#[test]
fn a_missing_configuration_fails_the_sync() {
    let temp = TempDir::new().unwrap();

    let output = mctl(temp.path(), &["sync"]);

    assert!(!output.status.success(), "{}", describe(&output));
}

#[test]
fn a_clone_pinned_by_rev_ends_detached_at_its_rev() {
    let temp = TempDir::new().unwrap();
    let root = temp.path();
    let (origin, first, _) = origin_with_two_commits(root, "dep");
    let workspace = root.join("workspace");
    write_config(
        &workspace,
        &[entry(&origin, "deps/dep", &format!("rev = \"{first}\""))],
    );

    let output = mctl(&workspace, &["sync"]);

    assert!(output.status.success(), "{}", describe(&output));
    let checkout = workspace.join("deps/dep");
    assert_eq!(head(&checkout), first);
    assert!(is_detached(&checkout));
}

#[test]
fn a_clone_pinned_to_a_commit_on_no_branch_fetches_the_commit() {
    let temp = TempDir::new().unwrap();
    let root = temp.path();
    let (origin, _, second) = origin_with_two_commits(root, "dep");
    // The commit stays reachable from a ref that is not a branch, as a pull request's is.
    git(&origin, &["update-ref", "refs/pull/1/head", &second]);
    git(&origin, &["reset", "--hard", "HEAD~1"]);
    let workspace = root.join("workspace");
    let file_url = format!("file://{}", origin.display());
    fs::create_dir_all(&workspace).unwrap();
    fs::write(
        workspace.join("mirror.toml"),
        format!("[[repositories]]\ngit = {file_url:?}\npath = \"deps/dep\"\nrev = \"{second}\"\n"),
    )
    .unwrap();

    let output = mctl(&workspace, &["sync"]);

    assert!(output.status.success(), "{}", describe(&output));
    assert_eq!(head(&workspace.join("deps/dep")), second);
}

#[test]
fn an_existing_checkout_is_brought_to_its_rev_and_its_tag() {
    let temp = TempDir::new().unwrap();
    let root = temp.path();
    let (rev_origin, rev_first, _) = origin_with_two_commits(root, "by-rev");
    let (tag_origin, tag_first, _) = origin_with_two_commits(root, "by-tag");
    let workspace = root.join("workspace");
    write_config(
        &workspace,
        &[
            entry(&rev_origin, "deps/by-rev", ""),
            entry(&tag_origin, "deps/by-tag", ""),
        ],
    );
    let cloned = mctl(&workspace, &["sync"]);
    assert!(cloned.status.success(), "{}", describe(&cloned));
    write_config(
        &workspace,
        &[
            entry(
                &rev_origin,
                "deps/by-rev",
                &format!("rev = \"{rev_first}\""),
            ),
            entry(&tag_origin, "deps/by-tag", "tag = \"v1\""),
        ],
    );

    let output = mctl(&workspace, &["sync"]);

    assert!(output.status.success(), "{}", describe(&output));
    assert_eq!(head(&workspace.join("deps/by-rev")), rev_first);
    assert!(is_detached(&workspace.join("deps/by-rev")));
    assert_eq!(head(&workspace.join("deps/by-tag")), tag_first);
}

#[test]
fn an_existing_checkout_fetches_a_rev_it_does_not_have() {
    let temp = TempDir::new().unwrap();
    let root = temp.path();
    let (origin, first, _) = origin_with_two_commits(root, "dep");
    let workspace = root.join("workspace");
    write_config(
        &workspace,
        &[entry(&origin, "deps/dep", &format!("rev = \"{first}\""))],
    );
    let cloned = mctl(&workspace, &["sync"]);
    assert!(cloned.status.success(), "{}", describe(&cloned));

    fs::write(origin.join("lib.rs"), "pub fn three() {}\n").unwrap();
    git(&origin, &["commit", "-am", "Three"]);
    let third = head(&origin);
    write_config(
        &workspace,
        &[entry(&origin, "deps/dep", &format!("rev = \"{third}\""))],
    );

    let output = mctl(&workspace, &["sync"]);

    assert!(output.status.success(), "{}", describe(&output));
    assert_eq!(head(&workspace.join("deps/dep")), third);
}

#[test]
fn a_checkout_with_uncommitted_changes_stays_unless_forced() {
    let temp = TempDir::new().unwrap();
    let root = temp.path();
    let (origin, first, second) = origin_with_two_commits(root, "dep");
    let workspace = root.join("workspace");
    write_config(&workspace, &[entry(&origin, "deps/dep", "")]);
    let cloned = mctl(&workspace, &["sync"]);
    assert!(cloned.status.success(), "{}", describe(&cloned));
    let checkout = workspace.join("deps/dep");
    fs::write(checkout.join("lib.rs"), "pub fn local() {}\n").unwrap();
    write_config(
        &workspace,
        &[entry(&origin, "deps/dep", &format!("rev = \"{first}\""))],
    );

    let refused = mctl(&workspace, &["sync"]);

    let stderr = String::from_utf8_lossy(&refused.stderr);
    assert!(!refused.status.success(), "{}", describe(&refused));
    assert!(stderr.contains("deps/dep"), "{}", describe(&refused));
    assert!(stderr.contains("uncommitted"), "{}", describe(&refused));
    assert_eq!(head(&checkout), second);
    assert_eq!(
        fs::read_to_string(checkout.join("lib.rs")).unwrap(),
        "pub fn local() {}\n"
    );

    let forced = mctl(&workspace, &["sync", "--force"]);

    assert!(forced.status.success(), "{}", describe(&forced));
    assert_eq!(head(&checkout), first);
    assert_eq!(
        fs::read_to_string(checkout.join("lib.rs")).unwrap(),
        "pub fn one() {}\n"
    );
}

#[test]
fn a_checkout_following_a_branch_is_left_where_it_is() {
    let temp = TempDir::new().unwrap();
    let root = temp.path();
    let (origin, first, _) = origin_with_two_commits(root, "dep");
    let workspace = root.join("workspace");
    write_config(
        &workspace,
        &[entry(&origin, "deps/dep", "branch = \"main\"")],
    );
    let cloned = mctl(&workspace, &["sync"]);
    assert!(cloned.status.success(), "{}", describe(&cloned));
    let checkout = workspace.join("deps/dep");
    git(&checkout, &["checkout", "-b", "work", &first]);

    let output = mctl(&workspace, &["sync"]);

    assert!(output.status.success(), "{}", describe(&output));
    assert_eq!(head(&checkout), first);
    assert_eq!(git(&checkout, &["branch", "--show-current"]), "work");
}

#[test]
fn into_lays_the_repositories_out_under_another_root() {
    let temp = TempDir::new().unwrap();
    let root = temp.path();
    let (origin, first, _) = origin_with_two_commits(root, "dep");
    let config_directory = root.join("package/release");
    write_config(
        &config_directory,
        &[entry(&origin, "deps/dep", &format!("rev = \"{first}\""))],
    );
    let layout = root.join("layout");

    let output = mctl(
        root,
        &[
            "sync",
            "--config",
            "package/release/mirror.toml",
            "--into",
            "layout",
        ],
    );

    assert!(output.status.success(), "{}", describe(&output));
    assert_eq!(head(&layout.join("deps/dep")), first);
    assert!(!config_directory.join("deps").exists());
}
