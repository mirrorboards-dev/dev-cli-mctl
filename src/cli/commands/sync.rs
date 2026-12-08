//! Sync command - clone the repositories and bring the pinned ones to their pins.
//!
//! A repository that follows a branch is cloned when it is missing and otherwise left as it is:
//! the checkouts of a workspace are where people work. A repository pinned by `rev` or `tag`
//! ends at exactly the commit of its pin, cloned now or before, so a layout built from pins
//! builds what the pins name. A repository that fails fails the whole sync.

use crate::cli::commands::{print_info, print_success};
use crate::core::config::MirrorConfig;
use crate::core::error::ConfigError;
use crate::core::repository::{Pin, Repository, VersionSpec};
use crate::git::{GitClient, LocalChanges};
use anyhow::{anyhow, bail, Context, Result};
use colored::Colorize;
use std::path::{Path, PathBuf};

pub struct SyncOptions {
    /// Sync only the repositories of this workspace
    pub workspace: Option<String>,
    /// Sync only the repository with this path
    pub repository_path: Option<String>,
    /// Lay the repositories out under this root instead of the configuration's directory
    pub into: Option<PathBuf>,
    /// Say what would be done and do nothing
    pub dry_run: bool,
    /// What a checkout that has to move to its pin does with uncommitted changes
    pub local_changes: LocalChanges,
    /// Create a configured branch that origin lacks from the default branch
    pub create_missing_branches: bool,
}

/// What became of one repository.
enum Synced {
    /// Cloned, following a branch
    Cloned,
    /// Cloned and at the commit of its pin
    ClonedAtPin { commit: String },
    /// The files of a flat repository copied in
    CopiedFlat,
    /// Already cloned and following a branch: left as it is
    LeftAsItIs,
    /// Already cloned and brought to the commit of its pin
    BroughtToPin(PinReached),
}

/// How a checkout reached the commit of its pin.
enum PinReached {
    /// It was there already
    Already { commit: String },
    /// It moved there from `from` (none when it had no commit yet)
    Moved { from: Option<String>, to: String },
}

impl PinReached {
    fn commit(&self) -> &str {
        match self {
            PinReached::Already { commit } => commit,
            PinReached::Moved { to, .. } => to,
        }
    }
}

pub fn execute(config_path: &str, options: &SyncOptions) -> Result<()> {
    let config_file = Path::new(config_path);

    if !config_file.exists() {
        bail!(
            "Configuration file not found: {}; nothing synced",
            config_path
        );
    }

    let git = GitClient::new();
    git.check_git_available()
        .map_err(|error| anyhow!("Git is not available, so nothing can be synced: {error}"))?;

    let config = load_sync_config(config_file, &git, options)?;
    let repos = select_repositories(&config, config_path, options)?;

    if repos.is_empty() {
        if let Some(workspace) = &options.workspace {
            println!("No repositories in workspace '{}'", workspace);
        } else {
            println!("No repositories configured");
        }
        return Ok(());
    }

    print_header(&repos, options);

    if options.dry_run {
        for repo in &repos {
            let local_path = local_path_of(repo, config_file, options);
            println!(
                "{} {} - {}",
                "→".blue(),
                repo.path,
                planned_sync(&git, repo, &local_path)
            );
        }

        println!();
        print_info("Dry run complete - no changes made");
        return Ok(());
    }

    let mut synced_count = 0;
    let mut failures = Vec::new();

    for repo in &repos {
        let local_path = local_path_of(repo, config_file, options);

        match sync_repository(&git, repo, &local_path, options) {
            Ok(synced) => {
                println!("{} {} - {}", "✓".green(), repo.path, describe(&synced));
                synced_count += 1;
            }
            Err(error) => {
                println!("{} {} - failed: {error:#}", "✗".red(), repo.path);
                failures.push(format!("{}: {error:#}", repo.path));
            }
        }
    }

    println!();
    if !failures.is_empty() {
        bail!(
            "{} of {} repositories failed to sync, so the layout is incomplete:\n  {}",
            failures.len(),
            repos.len(),
            failures.join("\n  ")
        );
    }

    print_success(&format!("Sync complete: {} repositories", synced_count));

    Ok(())
}

fn select_repositories<'a>(
    config: &'a MirrorConfig,
    config_path: &str,
    options: &SyncOptions,
) -> Result<Vec<&'a Repository>> {
    if let Some(path) = &options.repository_path {
        // Shell completion leaves a trailing slash on directory names.
        let path = path.trim_end_matches('/');

        let Some(repo) = config.find_by_path(path) else {
            bail!("No repository with path {} in {}", path, config_path);
        };
        return Ok(vec![repo]);
    }

    if let Some(workspace) = &options.workspace {
        return Ok(config.filter_by_workspace(workspace));
    }

    Ok(config.repositories.iter().collect())
}

fn print_header(repos: &[&Repository], options: &SyncOptions) {
    if let Some(path) = &options.repository_path {
        println!("{} {}", "Syncing repository:".bold(), path.cyan());
    } else if let Some(workspace) = &options.workspace {
        println!(
            "{} {} ({} repositories)",
            "Syncing workspace:".bold(),
            workspace.cyan(),
            repos.len()
        );
    } else {
        println!(
            "{} ({} repositories)",
            "Syncing all repositories".bold(),
            repos.len()
        );
    }

    if let Some(into) = &options.into {
        println!("into {}", into.display().to_string().cyan());
    }
    if options.dry_run {
        println!("{}", "(dry run)".yellow());
    }
    println!();
}

/// Where a repository is laid out: under `--into` when given, else beside the configuration.
fn local_path_of(repo: &Repository, config_file: &Path, options: &SyncOptions) -> PathBuf {
    match &options.into {
        Some(root) => repo.resolve_local_path_in(root),
        None => repo.resolve_local_path(config_file),
    }
}

/// A checkout is cloned when its directory is a repository's root. A directory inside another
/// checkout (a flat repository's target, or a path laid out in a mirror's root checkout) is not,
/// though git commands run in it would reach the outer repository.
fn is_cloned(local_path: &Path) -> bool {
    local_path.join(".git").exists()
}

fn planned_sync(git: &GitClient, repo: &Repository, local_path: &Path) -> String {
    let cloned = is_cloned(local_path);

    match (cloned, repo.pin()) {
        (false, Some(pin)) => format!("would clone from {} at its {}", repo.git, pin),
        (false, None) => format!("would clone from {}", repo.git),
        (true, Some(pin)) if is_at_pin(git, local_path, &pin) => {
            format!("at its {}; would be left as it is", pin)
        }
        (true, Some(pin)) => format!("would bring the checkout to its {}", pin),
        (true, None) => "already cloned; would be left as it is".to_string(),
    }
}

/// Whether HEAD is the commit of the pin. A checkout that lacks the pinned commit, or has no
/// commit yet, is not at its pin.
fn is_at_pin(git: &GitClient, local_path: &Path, pin: &Pin) -> bool {
    let head = git.get_head_rev(local_path);
    let pinned_commit = git.resolve_commit(local_path, &pin.reference());

    match (head, pinned_commit) {
        (Ok(head), Ok(pinned_commit)) => head == pinned_commit,
        _ => false,
    }
}

fn describe(synced: &Synced) -> String {
    match synced {
        Synced::Cloned => "cloned".to_string(),
        Synced::ClonedAtPin { commit } => format!("cloned at its pin {}", short(commit)),
        Synced::CopiedFlat => "synced (flat)".to_string(),
        Synced::LeftAsItIs => "skipped (already cloned)".to_string(),
        Synced::BroughtToPin(PinReached::Already { commit }) => {
            format!("at its pin {}", short(commit))
        }
        Synced::BroughtToPin(PinReached::Moved { from, to }) => {
            let from = from.as_deref().map(short).unwrap_or("no commit");
            format!("moved from {} to its pin {}", from, short(to))
        }
    }
}

fn sync_repository(
    git: &GitClient,
    repo: &Repository,
    local_path: &Path,
    options: &SyncOptions,
) -> Result<Synced> {
    let already_cloned = is_cloned(local_path);

    if repo.flat {
        if already_cloned {
            return Ok(Synced::LeftAsItIs);
        }

        flat_sync(git, repo, local_path, &repo.version_spec())?;
        return Ok(Synced::CopiedFlat);
    }

    if !already_cloned {
        clone_repository(
            git,
            repo,
            local_path,
            &repo.version_spec(),
            options.create_missing_branches,
        )?;
    }

    let Some(pin) = repo.pin() else {
        if already_cloned {
            return Ok(Synced::LeftAsItIs);
        }
        return Ok(Synced::Cloned);
    };

    // A fresh clone is checked against its pin too: the clone checked it out, this verifies it.
    let reached = bring_to_pin(git, local_path, &pin, options.local_changes)?;

    if !already_cloned {
        return Ok(Synced::ClonedAtPin {
            commit: reached.commit().to_string(),
        });
    }

    Ok(Synced::BroughtToPin(reached))
}

/// Bring a cloned checkout to the commit of its pin, verified to be HEAD after.
///
/// A checkout already at that commit is left as it is, uncommitted changes included, since it
/// is where the pin says. One that has to move must have no uncommitted changes, unless they are
/// discarded (`--force`): a sync never loses work nobody asked it to drop.
fn bring_to_pin(
    git: &GitClient,
    local_path: &Path,
    pin: &Pin,
    local_changes: LocalChanges,
) -> Result<PinReached> {
    // A repository cloned from an empty origin has no HEAD commit yet.
    let head = git.get_head_rev(local_path).ok();

    if let Some(head) = &head {
        if is_at_pin(git, local_path, pin) {
            return Ok(PinReached::Already {
                commit: head.clone(),
            });
        }
    }

    if local_changes == LocalChanges::Keep {
        let status = git
            .status(local_path)
            .with_context(|| format!("reading the status of {}", local_path.display()))?;

        if !status.is_clean() {
            let at = head.as_deref().map(short).unwrap_or("no commit");
            bail!(
                "{} uncommitted changes, so the checkout stays at {} instead of its {}; \
                 commit or discard them, or sync with --force to discard them",
                status.files.len(),
                at,
                pin
            );
        }
    }

    let commit = git.check_out_pin(local_path, pin, local_changes)?;

    Ok(PinReached::Moved {
        from: head,
        to: commit,
    })
}

fn load_sync_config(
    config_file: &Path,
    git: &GitClient,
    options: &SyncOptions,
) -> Result<MirrorConfig> {
    match MirrorConfig::load(config_file) {
        Ok(config) => Ok(config),
        Err(ConfigError::IncludeNotFound { .. }) if !options.dry_run => {
            if bootstrap_top_level_repositories(config_file, git, options)? {
                print_info("Bootstrapped top-level repositories for include resolution");
            }
            Ok(MirrorConfig::load(config_file)?)
        }
        Err(err) => Err(err.into()),
    }
}

fn bootstrap_top_level_repositories(
    config_file: &Path,
    git: &GitClient,
    options: &SyncOptions,
) -> Result<bool> {
    let raw_config = MirrorConfig::load_raw(config_file)?;
    let mut bootstrapped = false;

    for repo in &raw_config.repositories {
        let local_path = local_path_of(repo, config_file, options);

        if is_cloned(&local_path) {
            continue;
        }

        clone_repository(
            git,
            repo,
            &local_path,
            &repo.version_spec(),
            options.create_missing_branches,
        )
        .with_context(|| format!("cloning {}, which the includes need", repo.path))?;
        bootstrapped = true;
    }

    Ok(bootstrapped)
}

/// Sync a flat repository: clone into a temporary directory, then copy the
/// files (without .git metadata) into the target path. Existing files are
/// never overwritten, so a config file living in the target (e.g. mirror.toml)
/// survives the sync.
fn flat_sync(
    git: &GitClient,
    repo: &Repository,
    local_path: &Path,
    version: &VersionSpec,
) -> Result<()> {
    let tmp = std::env::temp_dir().join(format!(
        "mctl-flat-{}-{}",
        std::process::id(),
        repo.name().replace(['/', ':', '@'], "-")
    ));
    if tmp.exists() {
        std::fs::remove_dir_all(&tmp)?;
    }

    git.clone(&repo.git, &tmp, version)?;

    std::fs::create_dir_all(local_path)?;
    let result = copy_missing_files(&tmp, local_path);
    let _ = std::fs::remove_dir_all(&tmp);
    result
}

/// Recursively copy `src` into `dst`, merging directories, skipping `.git`
/// entries and files that already exist in the destination.
fn copy_missing_files(src: &Path, dst: &Path) -> Result<()> {
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let name = entry.file_name();
        if name == ".git" {
            continue;
        }

        let src_path = entry.path();
        let dst_path = dst.join(&name);

        if entry.file_type()?.is_dir() {
            std::fs::create_dir_all(&dst_path)?;
            copy_missing_files(&src_path, &dst_path)?;
        } else if !dst_path.exists() {
            std::fs::copy(&src_path, &dst_path)?;
        }
    }
    Ok(())
}

fn clone_repository(
    git: &GitClient,
    repo: &Repository,
    local_path: &Path,
    version: &VersionSpec,
    create_missing_branches: bool,
) -> Result<()> {
    match (repo.path == ".", create_missing_branches, version) {
        (true, true, VersionSpec::Branch(branch)) => {
            git.clone_into_existing_dir_or_create_branch(
                &repo.git,
                local_path,
                branch,
                !repo.skip_push,
            )?;
        }
        (true, _, _) => {
            git.clone_into_existing_dir(&repo.git, local_path, version)?;
        }
        (false, true, VersionSpec::Branch(branch)) => {
            git.clone_or_create_branch(&repo.git, local_path, branch, !repo.skip_push)?;
        }
        (false, _, _) => {
            git.clone(&repo.git, local_path, version)?;
        }
    }

    Ok(())
}

fn short(commit: &str) -> &str {
    &commit[..commit.len().min(7)]
}
