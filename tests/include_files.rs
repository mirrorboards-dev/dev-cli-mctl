//! Working with a mirror split into include files, using only mctl commands.

use std::fs;
use std::path::Path;
use std::process::{Command as StdCommand, Output};
use tempfile::TempDir;

const ROOT_CONFIG: &str = r#"# Root of the mirror.
[[repositories]]
git = "git@github.com:org/workspace.git"
path = "."

[includes]
paths = [
    "./mirrors/existing.toml",
]
"#;

const EXISTING_INCLUDE: &str = r#"# Libraries shared by every application.

# The library everything else builds on.
[[repositories]]
git = "git@github.com:org/library.git"
path = "group/library"
"#;

#[test]
fn add_with_include_creates_the_file_and_lists_it_in_the_configuration(
) -> Result<(), Box<dyn std::error::Error>> {
    let temp_dir = TempDir::new()?;
    let root = temp_dir.path();
    write_mirror(root)?;

    let output = mctl(
        root,
        &[
            "add",
            "git@github.com:org/application.git",
            "--path",
            "applications/org/application",
            "--include",
            "./mirrors/applications/org.toml",
        ],
    )?;
    assert_success(&output, "mctl add --include");

    let expected_root = r#"# Root of the mirror.
[[repositories]]
git = "git@github.com:org/workspace.git"
path = "."

[includes]
paths = [
    "./mirrors/existing.toml",
    "./mirrors/applications/org.toml",
]
"#;
    assert_eq!(fs::read_to_string(root.join("mirror.toml"))?, expected_root);

    let expected_include = r#"[[repositories]]
git = "git@github.com:org/application.git"
path = "applications/org/application"
"#;
    assert_eq!(
        fs::read_to_string(root.join("mirrors/applications/org.toml"))?,
        expected_include
    );

    Ok(())
}

#[test]
fn add_into_a_file_holding_only_its_description_keeps_the_description_at_the_top(
) -> Result<(), Box<dyn std::error::Error>> {
    let temp_dir = TempDir::new()?;
    let root = temp_dir.path();
    write_mirror(root)?;
    fs::create_dir_all(root.join("mirrors/applications"))?;
    fs::write(
        root.join("mirrors/applications/org.toml"),
        "# The applications of the organization.\n",
    )?;

    for name in ["first", "second"] {
        let output = mctl(
            root,
            &[
                "add",
                &format!("git@github.com:org/{name}.git"),
                "--path",
                &format!("applications/org/{name}"),
                "--include",
                "./mirrors/applications/org.toml",
            ],
        )?;
        assert_success(&output, "mctl add --include");
    }

    let expected_include = r#"# The applications of the organization.

[[repositories]]
git = "git@github.com:org/first.git"
path = "applications/org/first"

[[repositories]]
git = "git@github.com:org/second.git"
path = "applications/org/second"
"#;
    assert_eq!(
        fs::read_to_string(root.join("mirrors/applications/org.toml"))?,
        expected_include
    );

    Ok(())
}

#[test]
fn add_to_a_listed_include_keeps_its_comments_and_the_configuration(
) -> Result<(), Box<dyn std::error::Error>> {
    let temp_dir = TempDir::new()?;
    let root = temp_dir.path();
    write_mirror(root)?;

    // Spelled without "./", the include is still the one already listed.
    let output = mctl(
        root,
        &[
            "add",
            "git@github.com:org/second.git",
            "--path",
            "group/second",
            "--include",
            "mirrors/existing.toml",
        ],
    )?;
    assert_success(&output, "mctl add --include");

    assert_eq!(fs::read_to_string(root.join("mirror.toml"))?, ROOT_CONFIG);

    let expected_include = r#"# Libraries shared by every application.

# The library everything else builds on.
[[repositories]]
git = "git@github.com:org/library.git"
path = "group/library"

[[repositories]]
git = "git@github.com:org/second.git"
path = "group/second"
"#;
    assert_eq!(
        fs::read_to_string(root.join("mirrors/existing.toml"))?,
        expected_include
    );

    Ok(())
}

#[test]
fn add_refuses_a_path_already_mirrored_in_another_file() -> Result<(), Box<dyn std::error::Error>> {
    let temp_dir = TempDir::new()?;
    let root = temp_dir.path();
    write_mirror(root)?;

    let output = mctl(
        root,
        &[
            "add",
            "git@github.com:org/other.git",
            "--path",
            "group/library",
        ],
    )?;

    assert!(!output.status.success(), "mctl add accepted a taken path");
    assert!(String::from_utf8_lossy(&output.stderr).contains("group/library"));
    assert_eq!(fs::read_to_string(root.join("mirror.toml"))?, ROOT_CONFIG);

    Ok(())
}

#[test]
fn add_with_comment_writes_it_above_the_entry() -> Result<(), Box<dyn std::error::Error>> {
    let temp_dir = TempDir::new()?;
    let root = temp_dir.path();
    write_mirror(root)?;

    let output = mctl(
        root,
        &[
            "add",
            "git@github.com:org/second.git",
            "--path",
            "group/second",
            "--include",
            "./mirrors/existing.toml",
            "--comment",
            "The second library, built on the first.\n← old/second",
        ],
    )?;
    assert_success(&output, "mctl add --comment");

    let expected_include = r#"# Libraries shared by every application.

# The library everything else builds on.
[[repositories]]
git = "git@github.com:org/library.git"
path = "group/library"

# The second library, built on the first.
# ← old/second
[[repositories]]
git = "git@github.com:org/second.git"
path = "group/second"
"#;
    assert_eq!(
        fs::read_to_string(root.join("mirrors/existing.toml"))?,
        expected_include
    );

    Ok(())
}

#[test]
fn add_with_include_header_starts_the_new_file_with_its_description(
) -> Result<(), Box<dyn std::error::Error>> {
    let temp_dir = TempDir::new()?;
    let root = temp_dir.path();
    write_mirror(root)?;

    let output = mctl(
        root,
        &[
            "add",
            "git@github.com:org/application.git",
            "--path",
            "applications/org/application",
            "--include",
            "./mirrors/applications/org.toml",
            "--include-header",
            "The applications of the organization.\nOrganization org.",
            "--comment",
            "The first application.",
        ],
    )?;
    assert_success(&output, "mctl add --include-header");

    let expected_include = r#"# The applications of the organization.
# Organization org.

# The first application.
[[repositories]]
git = "git@github.com:org/application.git"
path = "applications/org/application"
"#;
    assert_eq!(
        fs::read_to_string(root.join("mirrors/applications/org.toml"))?,
        expected_include
    );

    Ok(())
}

#[test]
fn add_refuses_an_include_header_for_a_file_that_exists() -> Result<(), Box<dyn std::error::Error>>
{
    let temp_dir = TempDir::new()?;
    let root = temp_dir.path();
    write_mirror(root)?;

    let output = mctl(
        root,
        &[
            "add",
            "git@github.com:org/second.git",
            "--path",
            "group/second",
            "--include",
            "./mirrors/existing.toml",
            "--include-header",
            "Another description.",
        ],
    )?;

    assert!(
        !output.status.success(),
        "mctl add replaced the description of an existing include"
    );
    assert!(String::from_utf8_lossy(&output.stderr).contains("--include-header"));
    assert_eq!(
        fs::read_to_string(root.join("mirrors/existing.toml"))?,
        EXISTING_INCLUDE
    );

    Ok(())
}

#[test]
fn sync_with_path_clones_only_that_repository() -> Result<(), Box<dyn std::error::Error>> {
    let temp_dir = TempDir::new()?;
    let origins = temp_dir.path().join("origins");
    let root = temp_dir.path().join("mirror");

    let first_origin = origins.join("first");
    let second_origin = origins.join("second");
    init_git_repo(&first_origin)?;
    init_git_repo(&second_origin)?;

    let include = format!(
        "[[repositories]]\ngit = \"{}\"\npath = \"group/first\"\n\n[[repositories]]\ngit = \"{}\"\npath = \"group/second\"\n",
        first_origin.display(),
        second_origin.display()
    );
    fs::create_dir_all(root.join("mirrors"))?;
    fs::write(
        root.join("mirror.toml"),
        "[includes]\npaths = [\"./mirrors/group.toml\"]\n",
    )?;
    fs::write(root.join("mirrors/group.toml"), include)?;

    let output = mctl(&root, &["sync", "--path", "group/first/"])?;
    assert_success(&output, "mctl sync --path");

    assert!(root.join("group/first/.git").exists());
    assert!(!root.join("group/second").exists());

    Ok(())
}

#[test]
fn commands_refuse_an_included_file_as_the_configuration() -> Result<(), Box<dyn std::error::Error>>
{
    let temp_dir = TempDir::new()?;
    let root = temp_dir.path();
    write_mirror(root)?;

    let output = mctl(root, &["--config", "mirrors/existing.toml", "sync"])?;

    assert!(
        !output.status.success(),
        "mctl sync ran against an included file"
    );
    assert!(String::from_utf8_lossy(&output.stderr).contains("is included by"));
    assert!(!root.join("mirrors/group").exists());

    Ok(())
}

#[test]
fn remove_edits_the_include_and_keeps_the_file_description(
) -> Result<(), Box<dyn std::error::Error>> {
    let temp_dir = TempDir::new()?;
    let root = temp_dir.path();
    write_mirror(root)?;

    let output = mctl(root, &["remove", "group/library"])?;
    assert_success(&output, "mctl remove");

    assert_eq!(fs::read_to_string(root.join("mirror.toml"))?, ROOT_CONFIG);
    assert_eq!(
        fs::read_to_string(root.join("mirrors/existing.toml"))?,
        "# Libraries shared by every application.\n"
    );

    Ok(())
}

#[test]
fn removing_the_first_entry_hands_the_file_description_to_the_next(
) -> Result<(), Box<dyn std::error::Error>> {
    let temp_dir = TempDir::new()?;
    let root = temp_dir.path();
    write_mirror(root)?;

    let added = mctl(
        root,
        &[
            "add",
            "git@github.com:org/second.git",
            "--path",
            "group/second",
            "--include",
            "./mirrors/existing.toml",
        ],
    )?;
    assert_success(&added, "mctl add --include");

    let removed = mctl(root, &["remove", "group/library"])?;
    assert_success(&removed, "mctl remove");

    let expected_include = r#"# Libraries shared by every application.

[[repositories]]
git = "git@github.com:org/second.git"
path = "group/second"
"#;
    assert_eq!(
        fs::read_to_string(root.join("mirrors/existing.toml"))?,
        expected_include
    );

    Ok(())
}

#[test]
fn removing_the_last_entry_of_an_include_deletes_the_file_and_its_listing(
) -> Result<(), Box<dyn std::error::Error>> {
    let temp_dir = TempDir::new()?;
    let root = temp_dir.path();
    write_mirror(root)?;

    let added = mctl(
        root,
        &[
            "add",
            "git@github.com:org/application.git",
            "--path",
            "applications/org/application",
            "--include",
            "./mirrors/applications/org.toml",
        ],
    )?;
    assert_success(&added, "mctl add --include");

    let removed = mctl(root, &["remove", "applications/org/application"])?;
    assert_success(&removed, "mctl remove");

    assert_eq!(fs::read_to_string(root.join("mirror.toml"))?, ROOT_CONFIG);
    assert!(!root.join("mirrors/applications/org.toml").exists());

    Ok(())
}

#[test]
fn removing_the_first_entry_leaves_no_blank_line_at_the_top_of_the_file(
) -> Result<(), Box<dyn std::error::Error>> {
    let temp_dir = TempDir::new()?;
    let root = temp_dir.path();
    write_mirror(root)?;

    for (git, repo_path) in [
        ("git@github.com:org/first.git", "group/first"),
        ("git@github.com:org/second.git", "group/second"),
    ] {
        let added = mctl(
            root,
            &[
                "add",
                git,
                "--path",
                repo_path,
                "--include",
                "./mirrors/group.toml",
            ],
        )?;
        assert_success(&added, "mctl add --include");
    }

    let removed = mctl(root, &["remove", "group/first"])?;
    assert_success(&removed, "mctl remove");

    let expected_include = r#"[[repositories]]
git = "git@github.com:org/second.git"
path = "group/second"
"#;
    assert_eq!(
        fs::read_to_string(root.join("mirrors/group.toml"))?,
        expected_include
    );

    Ok(())
}

#[test]
fn remove_with_delete_also_removes_the_directories_it_leaves_empty(
) -> Result<(), Box<dyn std::error::Error>> {
    let temp_dir = TempDir::new()?;
    let root = temp_dir.path();
    write_mirror(root)?;

    let added = mctl(
        root,
        &[
            "add",
            "git@github.com:org/application.git",
            "--path",
            "applications/org/application",
            "--include",
            "./mirrors/applications/org.toml",
        ],
    )?;
    assert_success(&added, "mctl add --include");
    fs::create_dir_all(root.join("applications/org/application"))?;
    fs::write(root.join("applications/org/application/README.md"), "app\n")?;
    fs::write(root.join("applications/notes.md"), "kept\n")?;

    let removed = mctl(
        root,
        &["remove", "applications/org/application", "--delete"],
    )?;
    assert_success(&removed, "mctl remove --delete");

    // applications/org held only the checkout; applications/ still holds a file.
    assert!(!root.join("applications/org").exists());
    assert!(root.join("applications/notes.md").exists());

    Ok(())
}

#[test]
fn remove_with_delete_of_a_checkout_at_the_mirror_root_succeeds(
) -> Result<(), Box<dyn std::error::Error>> {
    let temp_dir = TempDir::new()?;
    let root = temp_dir.path();
    write_mirror(root)?;

    let added = mctl(
        root,
        &[
            "add",
            "git@github.com:org/example.git",
            "--path",
            "example",
            "--include",
            "./mirrors/existing.toml",
        ],
    )?;
    assert_success(&added, "mctl add --include");
    fs::create_dir_all(root.join("example"))?;
    fs::write(root.join("example/README.md"), "example\n")?;

    let removed = mctl(root, &["remove", "example", "--delete"])?;
    assert_success(&removed, "mctl remove --delete");

    assert!(!root.join("example").exists());
    assert!(root.join("mirror.toml").exists());

    Ok(())
}

fn write_mirror(root: &Path) -> Result<(), Box<dyn std::error::Error>> {
    fs::create_dir_all(root.join("mirrors"))?;
    fs::write(root.join("mirror.toml"), ROOT_CONFIG)?;
    fs::write(root.join("mirrors/existing.toml"), EXISTING_INCLUDE)?;

    Ok(())
}

fn mctl(directory: &Path, args: &[&str]) -> Result<Output, Box<dyn std::error::Error>> {
    let output = StdCommand::new(env!("CARGO_BIN_EXE_mctl"))
        .current_dir(directory)
        .args(args)
        .output()?;

    Ok(output)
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

fn init_git_repo(path: &Path) -> Result<(), Box<dyn std::error::Error>> {
    fs::create_dir_all(path)?;
    fs::write(path.join("README.md"), "# fixture\n")?;

    run_git(path, &["init", "-b", "main"])?;
    run_git(path, &["add", "."])?;
    run_git(
        path,
        &[
            "-c",
            "user.name=Test User",
            "-c",
            "user.email=test@example.com",
            "commit",
            "-m",
            "Initial commit",
        ],
    )?;

    Ok(())
}

fn run_git(path: &Path, args: &[&str]) -> Result<(), Box<dyn std::error::Error>> {
    let output = StdCommand::new("git")
        .args(args)
        .current_dir(path)
        .output()?;

    if output.status.success() {
        return Ok(());
    }

    Err(format!(
        "git {:?} failed\nstdout:\n{}\nstderr:\n{}",
        args,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
    .into())
}

#[test]
fn set_url_changes_the_entry_in_its_include_and_the_origin_of_the_checkout(
) -> Result<(), Box<dyn std::error::Error>> {
    let temp_dir = TempDir::new()?;
    let root = temp_dir.path();
    write_mirror(root)?;

    let checkout = root.join("group/library");
    init_git_repo(&checkout)?;
    run_git(
        &checkout,
        &["remote", "add", "origin", "git@github.com:org/library.git"],
    )?;

    let output = mctl(
        root,
        &[
            "set-url",
            "group/library",
            "git@github.com:org-legacy/library.git",
        ],
    )?;
    assert_success(&output, "mctl set-url");

    let expected_include = r#"# Libraries shared by every application.

# The library everything else builds on.
[[repositories]]
git = "git@github.com:org-legacy/library.git"
path = "group/library"
"#;
    assert_eq!(
        fs::read_to_string(root.join("mirrors/existing.toml"))?,
        expected_include
    );
    assert_eq!(fs::read_to_string(root.join("mirror.toml"))?, ROOT_CONFIG);

    let origin = StdCommand::new("git")
        .args(["remote", "get-url", "origin"])
        .current_dir(&checkout)
        .output()?;
    assert_eq!(
        String::from_utf8_lossy(&origin.stdout).trim(),
        "git@github.com:org-legacy/library.git"
    );

    Ok(())
}

#[test]
fn move_into_another_include_takes_the_checkout_and_the_entry_along(
) -> Result<(), Box<dyn std::error::Error>> {
    let temp_dir = TempDir::new()?;
    let root = temp_dir.path();
    write_mirror(root)?;
    init_git_repo(&root.join("group/library"))?;
    fs::write(root.join("group/library/work.txt"), "not committed yet\n")?;

    let output = mctl(
        root,
        &[
            "move",
            "group/library",
            "vendors-legacy/org/library",
            "--include",
            "./mirrors/vendors-legacy/org.toml",
        ],
    )?;
    assert_success(&output, "mctl move");

    let moved = root.join("vendors-legacy/org/library");
    assert!(moved.join(".git").exists());
    assert_eq!(
        fs::read_to_string(moved.join("work.txt"))?,
        "not committed yet\n"
    );
    assert!(
        !root.join("group").exists(),
        "the emptied group directory stays"
    );

    let target = fs::read_to_string(root.join("mirrors/vendors-legacy/org.toml"))?;
    assert!(target.contains("path = \"vendors-legacy/org/library\""));
    assert!(target.contains("git = \"git@github.com:org/library.git\""));
    // The file keeps its description, as after `mctl remove`, and loses the entry.
    let source = fs::read_to_string(root.join("mirrors/existing.toml"))?;
    assert!(source.starts_with("# Libraries shared by every application."));
    assert!(!source.contains("group/library"));

    let config = fs::read_to_string(root.join("mirror.toml"))?;
    assert!(config.contains("./mirrors/vendors-legacy/org.toml"));

    Ok(())
}

#[test]
fn moving_the_last_entry_out_of_a_generated_include_deletes_the_file(
) -> Result<(), Box<dyn std::error::Error>> {
    let temp_dir = TempDir::new()?;
    let root = temp_dir.path();
    write_mirror(root)?;

    // A file `mctl from-org` wrote: its header says where the entries came from, nothing more.
    let generated_include = r#"# Generated with: mctl from-org org

[[repositories]]
git = "git@github.com:org/chain.git"
path = "group/chain"
"#;
    fs::write(root.join("mirrors/org.toml"), generated_include)?;
    let listed = fs::read_to_string(root.join("mirror.toml"))?
        .replace("paths = [", "paths = [\n    \"./mirrors/org.toml\",");
    fs::write(root.join("mirror.toml"), listed)?;

    let output = mctl(
        root,
        &[
            "move",
            "group/chain",
            "renamed/chain",
            "--include",
            "./mirrors/renamed.toml",
        ],
    )?;
    assert_success(&output, "mctl move");

    assert!(!root.join("mirrors/org.toml").exists());
    let config = fs::read_to_string(root.join("mirror.toml"))?;
    assert!(!config.contains("./mirrors/org.toml"));
    assert!(config.contains("./mirrors/renamed.toml"));

    Ok(())
}

#[test]
fn move_within_its_file_changes_only_the_path() -> Result<(), Box<dyn std::error::Error>> {
    let temp_dir = TempDir::new()?;
    let root = temp_dir.path();
    write_mirror(root)?;

    let output = mctl(root, &["move", "group/library", "group/core-library"])?;
    assert_success(&output, "mctl move");

    let include = fs::read_to_string(root.join("mirrors/existing.toml"))?;
    assert_eq!(
        include,
        EXISTING_INCLUDE.replace("path = \"group/library\"", "path = \"group/core-library\"")
    );

    Ok(())
}

#[test]
fn move_refuses_a_path_that_is_taken() -> Result<(), Box<dyn std::error::Error>> {
    let temp_dir = TempDir::new()?;
    let root = temp_dir.path();
    write_mirror(root)?;
    init_git_repo(&root.join("group/library"))?;
    fs::create_dir_all(root.join("elsewhere/library"))?;

    let mirrored = mctl(root, &["move", "group/library", "."])?;
    let on_disk = mctl(root, &["move", "group/library", "elsewhere/library"])?;

    assert!(!mirrored.status.success());
    assert!(String::from_utf8_lossy(&mirrored.stderr).contains("already mirrored"));
    assert!(!on_disk.status.success());
    assert!(String::from_utf8_lossy(&on_disk.stderr).contains("already exists on disk"));
    assert!(
        root.join("group/library/.git").exists(),
        "the checkout stays where it was"
    );
    let include = fs::read_to_string(root.join("mirrors/existing.toml"))?;
    assert!(include.contains("path = \"group/library\""));

    Ok(())
}
