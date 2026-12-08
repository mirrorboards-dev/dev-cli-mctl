//! Pin command - pin repositories to the commits their checkouts in a workspace have.

use crate::cli::commands::{print_info, print_success};
use crate::core::config::ConfigManager;
use crate::core::include::{IncludeResolver, RepositoryWithSource};
use crate::git::GitClient;
use anyhow::{bail, Context, Result};
use std::path::Path;

/// A repository whose pin changes or stays.
struct Pin<'a> {
    entry: &'a RepositoryWithSource,
    head: String,
}

/// Move the `rev` of every entry of the configuration (or only of `paths`) to the HEAD of the
/// checkout at the same path under `workspace`.
///
/// Used before a release whose configuration pins its sources (`.github-images/mirror.toml`,
/// x's `release/mirror.toml`), so the release builds what was tested in the workspace. Every
/// checkout is fetched first and must be clean and level with its upstream: a pin never names a
/// commit that exists only locally or one the branch has moved past. Nothing is written unless
/// every checkout passes.
///
/// pin moves pins; it never makes one. Without `paths` every entry is meant to be pinned: an
/// entry with a `rev` is pinned, an entry pinned by `tag` names a release and is skipped with a
/// line that says so, and an entry with neither (one that follows a branch) stops pin, which
/// names every such entry and writes nothing, since a release would build it from a moving
/// branch. A path given by name must have a `rev`.
pub fn execute(config_path: &str, workspace: &str, paths: &[String]) -> Result<()> {
    let config_file = Path::new(config_path);
    let workspace = Path::new(workspace);

    if !config_file.exists() {
        bail!("Configuration file not found: {}", config_path);
    }
    if !workspace.is_dir() {
        bail!("Workspace not found: {}", workspace.display());
    }

    let resolved = IncludeResolver::resolve(config_file)?;
    let wanted: Vec<&str> = paths
        .iter()
        .map(|path| path.trim_end_matches('/'))
        .collect();

    for path in &wanted {
        let known = resolved
            .repositories
            .iter()
            .any(|entry| entry.repository.path == *path);
        if !known {
            bail!("Repository not found: {}", path);
        }
    }

    let mut pinned: Vec<&RepositoryWithSource> = Vec::new();
    let mut skipped = Vec::new();
    let mut without_rev = Vec::new();

    for entry in &resolved.repositories {
        let repository = &entry.repository;
        let path = repository.path.as_str();

        let is_named = wanted.contains(&path);
        if !wanted.is_empty() && !is_named {
            continue;
        }

        if repository.rev.is_some() {
            pinned.push(entry);
            continue;
        }

        match (&repository.tag, &repository.branch) {
            (Some(tag), _) if !is_named => {
                skipped.push(format!(
                    "{path}: pinned by tag {tag}, which names a release"
                ));
            }
            (Some(tag), _) => {
                without_rev.push(format!("{path}: pinned by tag {tag}, not by a rev"));
            }
            (None, Some(branch)) => {
                without_rev.push(format!("{path}: follows branch {branch}"));
            }
            (None, None) => {
                without_rev.push(format!("{path}: follows the default branch"));
            }
        }
    }

    if !without_rev.is_empty() {
        bail!(
            "Nothing pinned; pin moves the rev of an entry, and these entries have none:\n  {}\n\
             An entry of a pinned configuration gets its first rev from \
             `mctl add --config {} --rev <commit>`",
            without_rev.join("\n  "),
            config_path
        );
    }

    for line in &skipped {
        print_info(&format!("Skipped {line}; pin moves revs only"));
    }

    if pinned.is_empty() {
        bail!(
            "Nothing pinned; no repository of {} is pinned by rev",
            config_path
        );
    }

    let git = GitClient::new();
    let mut pins = Vec::new();
    let mut problems = Vec::new();

    for entry in pinned {
        let checkout = workspace.join(&entry.repository.path);

        match checked_head(&git, &checkout) {
            Ok(head) => pins.push(Pin { entry, head }),
            Err(problem) => problems.push(format!("{}: {problem}", entry.repository.path)),
        }
    }

    if !problems.is_empty() {
        bail!(
            "Nothing pinned; these checkouts cannot give a commit:\n  {}",
            problems.join("\n  ")
        );
    }

    let mut changed = 0;
    for pin in &pins {
        let path = &pin.entry.repository.path;
        let previous = pin.entry.repository.rev.as_deref().unwrap_or("");
        if previous == pin.head {
            continue;
        }

        let mut manager = ConfigManager::open(&pin.entry.source_file)?;
        manager.set_repository_rev(path, &pin.head)?;
        manager.save()?;

        println!("  {}: {} -> {}", path, short(previous), short(&pin.head));
        changed += 1;
    }

    print_success(&format!(
        "Pinned {} of {} repositories to their checkouts in {} ({} unchanged)",
        changed,
        pins.len(),
        workspace.display(),
        pins.len() - changed
    ));

    Ok(())
}

/// HEAD of a checkout that is cloned, clean and level with its upstream
/// after a fetch; otherwise what is wrong with it.
fn checked_head(git: &GitClient, checkout: &Path) -> Result<String, String> {
    if !git.is_git_repository(checkout) {
        return Err(format!("no checkout at {}", checkout.display()));
    }

    git.fetch(checkout)
        .with_context(|| format!("fetching {}", checkout.display()))
        .map_err(|error| format!("{error:#}"))?;

    let status = git
        .status(checkout)
        .map_err(|error| format!("status: {error}"))?;

    if !status.is_clean() {
        return Err(format!("{} uncommitted changes", status.files.len()));
    }
    let Some(upstream) = &status.branch.upstream else {
        return Err(format!(
            "branch {} has no upstream, so its commit may exist only here",
            status.branch.name
        ));
    };
    if status.branch.ahead > 0 {
        return Err(format!(
            "{} commits not pushed to {upstream}",
            status.branch.ahead
        ));
    }
    if status.branch.behind > 0 {
        return Err(format!(
            "{} commits behind {upstream}; pull first",
            status.branch.behind
        ));
    }

    Ok(status.head_full)
}

fn short(rev: &str) -> &str {
    &rev[..rev.len().min(7)]
}
