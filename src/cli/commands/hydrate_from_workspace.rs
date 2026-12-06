//! `mctl hydrate <dir> --into <layout> --from-workspace`: lays out a directory's closure in
//! another root, as local clones of this workspace's checkouts.
//!
//! The closure is computed in this workspace, where every repository is already checked out, so
//! no fixed point is needed and nothing comes from the network. Each repository becomes a
//! `git clone --shared` of its checkout: the clone borrows the checkout's objects and never
//! writes into it. Its remote `workspace` is the checkout, so any branch of the checkout can be
//! taken, pushed or not; its remote `origin` is the repository's git URL, so a branch made in the
//! layout is pushed where the workspace's own would be.
//!
//! A layout like this builds and tests code of any branch without running Cargo or pnpm in the
//! workspace's checkouts, which other people work in.

use crate::cli::commands::print_success;
use crate::core::config::MirrorConfig;
use crate::core::graph::{closure, GraphError};
use crate::core::repository::Repository;
use anyhow::{anyhow, bail, Context, Result};
use colored::Colorize;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::process::Command;

/// The remote of a layout clone that points at the workspace's checkout.
const WORKSPACE_REMOTE: &str = "workspace";

pub struct HydrateIntoOptions<'a> {
    /// The workspace-relative directory whose closure is laid out.
    pub dir: &'a str,
    /// The root of the layout; created when missing.
    pub into: &'a Path,
    /// `path=ref` pairs: the branch, tag or commit of the workspace's checkout to take for that
    /// repository. A repository without one takes the checkout's current branch.
    pub refs: &'a [String],
}

pub fn execute(config_path: &Path, options: &HydrateIntoOptions<'_>) -> Result<()> {
    let config = MirrorConfig::load(config_path)
        .with_context(|| format!("cannot load {}", config_path.display()))?;
    let workspace = config
        .config_path
        .canonicalize()?
        .parent()
        .ok_or_else(|| anyhow!("the configuration file has no parent directory"))?
        .to_path_buf();

    let dir = options
        .dir
        .trim_start_matches("./")
        .trim_end_matches('/')
        .to_string();
    let refs = parse_refs(options.refs)?;

    std::fs::create_dir_all(options.into)
        .with_context(|| format!("cannot create {}", options.into.display()))?;
    let into = options.into.canonicalize()?;
    if into.starts_with(&workspace) {
        bail!(
            "the layout {} lies inside the workspace; Cargo would take the workspace's root manifest for it",
            into.display()
        );
    }

    // A directory without code, such as a specification, has no closure: its repository comes
    // alone.
    let owner = owner_of(&config, &dir)?;
    let mut paths: BTreeSet<String> = match closure(&workspace, &config, &dir) {
        Ok(graph) => graph.repos.keys().cloned().collect(),
        Err(GraphError::NoManifest { .. }) => BTreeSet::new(),
        Err(error) => bail!("{error}"),
    };
    paths.insert(owner.path.clone());

    // Cargo reads every member of the root's workspace, with its dependencies, whenever it builds
    // one of them or a crate that inherits from the root, so their closures come along.
    for member in root_workspace_members(&workspace)? {
        let member_graph =
            closure(&workspace, &config, &member).map_err(|error| anyhow!("{error}"))?;
        paths.extend(member_graph.repos.keys().cloned());
        paths.insert(owner_of(&config, &member)?.path.clone());
    }

    for path in refs.keys() {
        if !paths.contains(path) {
            bail!("--ref names {path}, which is not in the closure of {dir}");
        }
    }

    copy_root_files(&workspace, &into)?;

    for path in &paths {
        let repository = config
            .repositories
            .iter()
            .find(|repository| &repository.path == path)
            .ok_or_else(|| anyhow!("the repository {path} is not in the manifest"))?;
        let wanted = refs.get(path).map(String::as_str);

        let taken = lay_out(&workspace, &into, repository, wanted)?;
        println!(
            "  {} {} {}",
            path,
            taken.reference.bold(),
            taken.commit.dimmed()
        );
    }

    print_success(&format!(
        "the closure of {} lies in {}: {} repositories",
        dir.bold(),
        into.display(),
        paths.len()
    ));

    Ok(())
}

/// The members of the workspace's root `Cargo.toml`, a glob `dir/*` read as the directory's
/// children with a manifest; none without a root manifest or workspace.
fn root_workspace_members(workspace: &Path) -> Result<Vec<String>> {
    let manifest_path = workspace.join("Cargo.toml");
    if !manifest_path.is_file() {
        return Ok(Vec::new());
    }

    let text = std::fs::read_to_string(&manifest_path)
        .with_context(|| format!("cannot read {}", manifest_path.display()))?;
    let manifest: toml::Value = toml::from_str(&text)
        .with_context(|| format!("{} is not TOML", manifest_path.display()))?;

    let members = manifest
        .get("workspace")
        .and_then(|workspace| workspace.get("members"))
        .and_then(|members| members.as_array())
        .cloned()
        .unwrap_or_default();

    let mut found = Vec::new();
    for member in members.iter().filter_map(|member| member.as_str()) {
        let Some(parent) = member.strip_suffix("/*") else {
            found.push(member.to_string());
            continue;
        };

        let children = std::fs::read_dir(workspace.join(parent))
            .with_context(|| format!("the root workspace's member {member} does not exist"))?;
        for child in children.flatten() {
            if child.path().join("Cargo.toml").is_file() {
                found.push(format!("{parent}/{}", child.file_name().to_string_lossy()));
            }
        }
    }

    Ok(found)
}

/// What a layout clone has checked out.
struct Taken {
    reference: String,
    commit: String,
}

fn parse_refs(pairs: &[String]) -> Result<BTreeMap<String, String>> {
    let mut refs = BTreeMap::new();

    for pair in pairs {
        let Some((path, reference)) = pair.split_once('=') else {
            bail!("--ref {pair} is not path=ref");
        };

        let path = path.trim().trim_end_matches('/').to_string();
        let reference = reference.trim().to_string();
        if path.is_empty() || reference.is_empty() {
            bail!("--ref {pair} is not path=ref");
        }

        refs.insert(path, reference);
    }

    Ok(refs)
}

fn owner_of<'a>(config: &'a MirrorConfig, dir: &str) -> Result<&'a Repository> {
    let mut owners: Vec<&Repository> = config
        .repositories
        .iter()
        .filter(|repository| !repository.flat)
        .filter(|repository| {
            dir == repository.path || dir.starts_with(&format!("{}/", repository.path))
        })
        .collect();
    owners.sort_by_key(|repository| std::cmp::Reverse(repository.path.len()));

    owners
        .first()
        .copied()
        .ok_or_else(|| anyhow!("no repository covers {dir}"))
}

/// Copies the files the workspace's root repository tracks (the root manifests, the mirror's
/// configuration), overwriting older copies: the layout's root is the workspace's root as it is
/// now.
fn copy_root_files(workspace: &Path, into: &Path) -> Result<()> {
    let tracked = git_output(workspace, &["ls-files", "-z"])?;

    for file in tracked.split('\0').filter(|file| !file.is_empty()) {
        let source = workspace.join(file);
        if !source.is_file() {
            continue;
        }

        let target = into.join(file);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::copy(&source, &target)
            .with_context(|| format!("cannot copy {} into the layout", file))?;
    }

    Ok(())
}

/// Clones a repository's checkout into the layout, or brings an existing clone to the wanted
/// reference. A clone's own branches are never reset: a branch that exists in the clone only
/// moves forward to the checkout's.
fn lay_out(
    workspace: &Path,
    into: &Path,
    repository: &Repository,
    wanted: Option<&str>,
) -> Result<Taken> {
    let checkout = workspace.join(&repository.path);
    let clone = into.join(&repository.path);

    if !checkout.join(".git").exists() {
        bail!(
            "the workspace has no checkout of {}; run mctl sync first",
            repository.path
        );
    }

    let is_new = !clone.join(".git").exists();
    if is_new {
        clone_checkout(&checkout, &clone, repository)?;
    } else {
        git(&clone, &["fetch", "--quiet", WORKSPACE_REMOTE])?;
    }

    let reference = match wanted {
        Some(reference) => reference.to_string(),
        None if is_new => current_reference(&checkout)?,
        None => {
            let commit = git_output(&clone, &["rev-parse", "HEAD"])?;
            return Ok(Taken {
                reference: current_reference(&clone)?,
                commit: short(&commit),
            });
        }
    };

    check_out(&clone, &reference, &repository.path)?;

    let commit = git_output(&clone, &["rev-parse", "HEAD"])?;
    Ok(Taken {
        reference,
        commit: short(&commit),
    })
}

fn clone_checkout(checkout: &Path, clone: &Path, repository: &Repository) -> Result<()> {
    if let Some(parent) = clone.parent() {
        std::fs::create_dir_all(parent)?;
    }

    let parent = clone
        .parent()
        .ok_or_else(|| anyhow!("{} has no parent", clone.display()))?;
    let checkout_text = checkout.to_string_lossy().into_owned();
    let clone_text = clone.to_string_lossy().into_owned();
    git(
        parent,
        &[
            "clone",
            "--quiet",
            "--shared",
            "--origin",
            WORKSPACE_REMOTE,
            &checkout_text,
            &clone_text,
        ],
    )?;

    git(clone, &["remote", "add", "origin", &repository.git])?;

    Ok(())
}

/// The checkout's branch, or its commit when it is detached.
fn current_reference(checkout: &Path) -> Result<String> {
    let branch = git_output(checkout, &["branch", "--show-current"])?;
    if !branch.is_empty() {
        return Ok(branch);
    }

    git_output(checkout, &["rev-parse", "HEAD"])
}

/// Checks out `reference`: a branch of the checkout becomes a local branch of the same name that
/// tracks it; a tag or a commit is checked out detached.
fn check_out(clone: &Path, reference: &str, path: &str) -> Result<()> {
    let is_dirty = !git_output(clone, &["status", "--porcelain"])?.is_empty();
    if is_dirty {
        bail!("the layout's clone of {path} has uncommitted changes; it stays as it is");
    }

    let remote_branch = format!("{WORKSPACE_REMOTE}/{reference}");
    let is_remote_branch =
        git_succeeds(clone, &["rev-parse", "--verify", "--quiet", &remote_branch]);
    if !is_remote_branch {
        git(clone, &["checkout", "--quiet", "--detach", reference])?;
        return Ok(());
    }

    let local_branch = format!("refs/heads/{reference}");
    let has_local_branch =
        git_succeeds(clone, &["rev-parse", "--verify", "--quiet", &local_branch]);
    if has_local_branch {
        git(clone, &["checkout", "--quiet", reference])?;
        git(clone, &["merge", "--quiet", "--ff-only", &remote_branch])
            .with_context(|| format!("the branch {reference} of {path} has its own commits"))?;
        return Ok(());
    }

    git(
        clone,
        &[
            "checkout",
            "--quiet",
            "-b",
            reference,
            "--track",
            &remote_branch,
        ],
    )?;

    Ok(())
}

fn short(commit: &str) -> String {
    commit.chars().take(12).collect()
}

fn git(directory: &Path, args: &[&str]) -> Result<()> {
    git_output(directory, args).map(|_| ())
}

fn git_succeeds(directory: &Path, args: &[&str]) -> bool {
    Command::new("git")
        .current_dir(directory)
        .args(args)
        .output()
        .map(|output| output.status.success())
        .unwrap_or(false)
}

fn git_output(directory: &Path, args: &[&str]) -> Result<String> {
    let output = Command::new("git")
        .current_dir(directory)
        .args(args)
        .output()
        .with_context(|| format!("cannot run git in {}", directory.display()))?;

    if !output.status.success() {
        bail!(
            "git {} in {} failed: {}",
            args.join(" "),
            directory.display(),
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }

    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}
