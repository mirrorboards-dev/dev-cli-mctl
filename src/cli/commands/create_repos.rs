//! create-repos command - create on GitHub the repositories that entries name but that do not
//! exist yet.
//!
//! Uses the GitHub CLI (`gh`), like from-org, so it reuses `gh`'s authentication. Every new
//! repository is private and empty; `mctl sync` clones it afterwards. The command checks that the
//! owner of every missing repository exists before it creates anything, so a missing organization
//! stops the run instead of leaving only some of the repositories created. GitHub creates
//! organizations only in the browser, so the command never creates one.

use crate::cli::commands::{print_info, print_success};
use crate::core::config::MirrorConfig;
use anyhow::{anyhow, bail, Result};
use std::collections::BTreeSet;
use std::path::Path;
use std::process::{Command, Output};

/// What `mctl create-repos` creates.
pub struct CreateReposOptions {
    /// Create only the repository of the entry with this path.
    pub path: Option<String>,

    /// Show what would be created and create nothing.
    pub dry_run: bool,
}

/// A repository on GitHub: its owner (an organization or a user) and its name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GithubRepository {
    pub owner: String,
    pub name: String,
}

impl GithubRepository {
    /// Read the owner and the name from a GitHub URL: `git@github.com:owner/name.git`,
    /// `ssh://git@github.com/owner/name.git` or `https://github.com/owner/name(.git)`. Any other
    /// URL, or one without exactly one owner and one name, gives `None`.
    pub fn from_git_url(git_url: &str) -> Option<Self> {
        let owner_and_name = git_url
            .strip_prefix("git@github.com:")
            .or_else(|| git_url.strip_prefix("https://github.com/"))
            .or_else(|| git_url.strip_prefix("ssh://git@github.com/"))?;
        let owner_and_name = owner_and_name.trim_end_matches('/');
        let owner_and_name = owner_and_name
            .strip_suffix(".git")
            .unwrap_or(owner_and_name);

        let (owner, name) = owner_and_name.split_once('/')?;

        let has_one_owner_and_one_name =
            !owner.is_empty() && !name.is_empty() && !name.contains('/');
        if !has_one_owner_and_one_name {
            return None;
        }

        Some(Self {
            owner: owner.to_string(),
            name: name.to_string(),
        })
    }

    /// `owner/name`, as `gh` takes it.
    pub fn full_name(&self) -> String {
        format!("{}/{}", self.owner, self.name)
    }
}

/// An entry of the mirror together with the GitHub repository it names.
struct PlannedRepository {
    entry_path: String,
    repository: GithubRepository,
}

pub fn execute(config_path: &str, options: CreateReposOptions) -> Result<()> {
    let mirror = MirrorConfig::load(Path::new(config_path))?;

    let entries: Vec<_> = match &options.path {
        Some(path) => {
            let Some(entry) = mirror.find_by_path(path) else {
                bail!("No repository with path {} in the configuration", path);
            };
            vec![entry]
        }
        None => mirror.repositories.iter().collect(),
    };

    // Every entry must name a GitHub repository before any call to GitHub is made.
    let mut planned = Vec::new();
    for entry in entries {
        let Some(repository) = GithubRepository::from_git_url(&entry.git) else {
            bail!(
                "{}: {} is not a GitHub URL, so mctl cannot create it",
                entry.path,
                entry.git
            );
        };

        planned.push(PlannedRepository {
            entry_path: entry.path.clone(),
            repository,
        });
    }

    let mut missing = Vec::new();
    for planned_repository in planned.iter() {
        let endpoint = format!("repos/{}", planned_repository.repository.full_name());
        let exists = github_resource_exists(&endpoint)?;

        if !exists {
            missing.push(planned_repository);
        }
    }

    let existing_count = planned.len() - missing.len();
    if missing.is_empty() {
        print_success(&format!(
            "All {} repositories exist on GitHub",
            existing_count
        ));
        return Ok(());
    }

    // A missing owner stops the run before anything is created.
    let missing_owners: BTreeSet<&str> = missing
        .iter()
        .map(|planned_repository| planned_repository.repository.owner.as_str())
        .collect();
    for owner in missing_owners {
        let owner_exists = github_resource_exists(&format!("users/{}", owner))?;

        if !owner_exists {
            bail!(
                "Owner {} does not exist on GitHub; create the organization in the browser first \
                 (nothing was created)",
                owner
            );
        }
    }

    if options.dry_run {
        print_info(&format!(
            "Would create {} private repositories ({} exist already):",
            missing.len(),
            existing_count
        ));
        for planned_repository in &missing {
            println!(
                "  {}  ({})",
                planned_repository.repository.full_name(),
                planned_repository.entry_path
            );
        }
        return Ok(());
    }

    for planned_repository in &missing {
        create_private_repository(&planned_repository.repository)?;

        print_success(&format!(
            "Created {} ({})",
            planned_repository.repository.full_name(),
            planned_repository.entry_path
        ));
    }

    println!();
    print_success(&format!(
        "Created {} private repositories ({} existed already)",
        missing.len(),
        existing_count
    ));
    print_info("Run 'mctl sync' to clone them");

    Ok(())
}

/// Whether `gh api <endpoint>` finds the resource. GitHub answers 404 for a resource that does not
/// exist (and for a private one the account cannot see); any other failure is an error.
fn github_resource_exists(endpoint: &str) -> Result<bool> {
    let output = run_gh(&["api", endpoint])?;

    if output.status.success() {
        return Ok(true);
    }

    let stderr = String::from_utf8_lossy(&output.stderr);
    if stderr.contains("(HTTP 404)") {
        return Ok(false);
    }

    Err(anyhow!("'gh api {}' failed: {}", endpoint, stderr.trim()))
}

/// Create an empty private repository on GitHub.
fn create_private_repository(repository: &GithubRepository) -> Result<()> {
    let full_name = repository.full_name();
    let output = run_gh(&["repo", "create", &full_name, "--private"])?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        bail!("'gh repo create {}' failed: {}", full_name, stderr.trim());
    }

    Ok(())
}

fn run_gh(args: &[&str]) -> Result<Output> {
    Command::new("gh").args(args).output().map_err(|error| {
        anyhow!(
            "Failed to run 'gh' (is the GitHub CLI installed and on PATH?): {}",
            error
        )
    })
}

#[cfg(test)]
mod tests {
    use super::GithubRepository;

    fn repository(owner: &str, name: &str) -> Option<GithubRepository> {
        Some(GithubRepository {
            owner: owner.to_string(),
            name: name.to_string(),
        })
    }

    #[test]
    fn reads_owner_and_name_from_github_urls() {
        assert_eq!(
            GithubRepository::from_git_url(
                "git@github.com:mirrorboards-chain/mirrorboards-node.git"
            ),
            repository("mirrorboards-chain", "mirrorboards-node")
        );
        assert_eq!(
            GithubRepository::from_git_url("https://github.com/org/repo.git"),
            repository("org", "repo")
        );
        assert_eq!(
            GithubRepository::from_git_url("https://github.com/org/repo"),
            repository("org", "repo")
        );
        assert_eq!(
            GithubRepository::from_git_url("ssh://git@github.com/org/repo.git"),
            repository("org", "repo")
        );
    }

    #[test]
    fn refuses_urls_outside_github_or_without_one_owner_and_one_name() {
        assert_eq!(
            GithubRepository::from_git_url("git@gitlab.com:org/repo.git"),
            None
        );
        assert_eq!(
            GithubRepository::from_git_url("git@github.com:org.git"),
            None
        );
        assert_eq!(
            GithubRepository::from_git_url("git@github.com:org/group/repo.git"),
            None
        );
    }
}
