//! `mctl hydrate <dir> --into <layout> --from-workspace`: lays out a directory's closure in
//! another root, as local clones of this workspace's checkouts, the workspace's own root
//! included.
//!
//! The closure is computed in this workspace, where every repository is already checked out, so
//! no fixed point is needed and nothing comes from the network. Each repository becomes a
//! `git clone --shared` of its checkout: the clone borrows the checkout's objects and never
//! writes into it. Its remote `workspace` is the checkout, so any branch of the checkout can be
//! taken, pushed or not; its remote `origin` is the repository's git URL, so a branch made in the
//! layout is pushed where the workspace's own would be.
//!
//! The workspace's root is the manifest's repository whose path is `.`; it is laid out first, as
//! a clone into the layout's root directory like any other, so the layout's root manifests are
//! committed ones and the layout can show that they are pushed. A layout root that has no `.git`
//! and is not empty is not a layout of this mctl and is refused: nothing is migrated.
//!
//! The root's members of a Cargo workspace are read from the file Cargo will read: the laid-out
//! root's `Cargo.toml`, so `--ref .=` may name any branch or commit of the layout as well.
//!
//! Everything that does not depend on the members is refused before anything is written: no root
//! in the manifest, a layout inside the workspace, a non-empty directory without `.git`, a
//! directory no repository covers, a dead path in its closure, and a `--ref .=` that names no
//! branch, tag or commit of the root. Only refusals that depend on the members come after the root
//! is laid out: the root's manifest is not TOML, the closure of a member fails, a `--ref` of
//! another path is outside the closure, or a nested clone fails. The root then stays laid out.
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
#[cfg(unix)]
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};
use std::process::Command;

/// The remote of a layout clone that points at the workspace's checkout.
const WORKSPACE_REMOTE: &str = "workspace";

/// The path of the manifest's root repository.
const ROOT_PATH: &str = ".";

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

    let root = config
        .repositories
        .iter()
        .find(|repository| repository.path == ROOT_PATH)
        .ok_or_else(|| {
            anyhow!("the manifest has no root repository (a [[repositories]] with path = \".\")")
        })?;

    // Nothing is written before these refusals. The layout may not exist yet, so its place is
    // judged lexically from the working directory, by its nearest existing ancestor.
    let target = absolute_lexical(options.into)?;
    if is_inside(&target, &workspace)? {
        bail!(
            "the layout {} lies inside the workspace; Cargo would take the workspace's root manifest for it",
            options.into.display()
        );
    }

    if target.exists() && !target.join(".git").exists() && !is_empty(&target)? {
        bail!(
            "{} is not a layout of this mctl (it has no .git and is not empty); lay it out anew in an empty directory",
            options.into.display()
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

    if let Some(reference) = refs.get(ROOT_PATH) {
        if !names_a_ref_of_the_root(&workspace, &target, reference) {
            bail!("--ref .={reference} names no branch, tag or commit of the root");
        }
    }

    std::fs::create_dir_all(&target)
        .with_context(|| format!("cannot create {}", target.display()))?;
    let into = target.canonicalize()?;

    // The root goes first: the others are cloned into it, and git clones only into an empty
    // directory. Its `--ref` is resolved here, in the layout, like any repository's, so a commit
    // or branch that exists only in the layout works.
    let taken = lay_out(
        &workspace,
        &into,
        root,
        refs.get(ROOT_PATH).map(String::as_str),
    )?;
    println!(
        "  {} {} {}",
        root.path,
        taken.reference.bold(),
        taken.commit.dimmed()
    );

    // Cargo reads every member of the root's workspace, with its dependencies, whenever it builds
    // one of them or a crate that inherits from the root, so their closures come along.
    for member in root_workspace_members(&workspace, &into)? {
        let member_graph =
            closure(&workspace, &config, &member).map_err(|error| anyhow!("{error}"))?;
        paths.extend(member_graph.repos.keys().cloned());
        paths.insert(owner_of(&config, &member)?.path.clone());
    }
    paths.remove(ROOT_PATH);

    for path in refs.keys() {
        if path != ROOT_PATH && !paths.contains(path) {
            bail!("--ref names {path}, which is not in the closure of {dir}");
        }
    }

    let mut laid_out = Vec::new();
    for path in &paths {
        let repository = config
            .repositories
            .iter()
            .find(|repository| &repository.path == path)
            .ok_or_else(|| anyhow!("the repository {path} is not in the manifest"))?;
        laid_out.push(repository);
    }

    for repository in laid_out {
        let wanted = refs.get(&repository.path).map(String::as_str);

        let taken = lay_out(&workspace, &into, repository, wanted)?;
        println!(
            "  {} {} {}",
            repository.path,
            taken.reference.bold(),
            taken.commit.dimmed()
        );
    }

    print_success(&format!(
        "the closure of {} lies in {}: {} repositories",
        dir.bold(),
        into.display(),
        paths.len() + 1
    ));

    Ok(())
}

/// Whether `reference` is a branch, tag or commit the root will take: one of the layout's own
/// root when there is one (or its `workspace` remote's branch), or of the workspace's root.
fn names_a_ref_of_the_root(workspace: &Path, target: &Path, reference: &str) -> bool {
    let commit = format!("{reference}^{{commit}}");
    let remote_commit = format!("{WORKSPACE_REMOTE}/{reference}^{{commit}}");
    let verify = |directory: &Path, spec: &str| {
        git_succeeds(directory, &["rev-parse", "--verify", "--quiet", spec])
    };

    let in_layout =
        target.join(".git").exists() && (verify(target, &commit) || verify(target, &remote_commit));

    in_layout || verify(workspace, &commit)
}

/// `path` made absolute against the working directory, with `.` and `..` resolved as the system
/// does: a `..` after an existing part follows that part's symlinks (it is `cd -P`); a part that
/// does not exist yet is no symlink, so a `..` after it only drops it. A `..` after a dangling
/// symlink cannot be resolved, so it is refused.
fn absolute_lexical(path: &Path) -> Result<PathBuf> {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()?.join(path)
    };

    let mut resolved = PathBuf::new();
    for component in absolute.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if resolved.exists() {
                    resolved = resolved.canonicalize()?;
                } else if std::fs::symlink_metadata(&resolved)
                    .map(|metadata| metadata.file_type().is_symlink())
                    .unwrap_or(false)
                {
                    bail!(
                        "{} has `..` after a dangling symlink ({}); its place cannot be told",
                        path.display(),
                        resolved.display()
                    );
                }
                resolved.pop();
            }
            other => resolved.push(other),
        }
    }

    Ok(resolved)
}

/// Whether `target`, which may not exist yet, lies in `workspace`: by the canonical place of its
/// nearest existing ancestor, and by the identity (device and inode) of every existing ancestor,
/// which also catches a path through a firmlink or a bind mount.
fn is_inside(target: &Path, workspace: &Path) -> Result<bool> {
    let mut missing = Vec::new();
    let mut existing = target;
    while !existing.exists() {
        let name = existing
            .file_name()
            .ok_or_else(|| anyhow!("{} has no existing ancestor", target.display()))?;
        missing.push(name.to_owned());
        existing = existing
            .parent()
            .ok_or_else(|| anyhow!("{} has no existing ancestor", target.display()))?;
    }

    let mut place = existing.canonicalize()?;
    place.extend(missing.iter().rev());
    if place.starts_with(workspace) {
        return Ok(true);
    }

    shares_an_identity(&existing.canonicalize()?, workspace)
}

/// Whether an ancestor of `place` is the very directory `workspace` (the same device and inode),
/// which a canonical path does not show when it passes a firmlink or a bind mount.
#[cfg(unix)]
fn shares_an_identity(place: &Path, workspace: &Path) -> Result<bool> {
    let identity = |path: &Path| -> Result<(u64, u64)> {
        let metadata = std::fs::metadata(path)
            .with_context(|| format!("cannot read the metadata of {}", path.display()))?;

        Ok((metadata.dev(), metadata.ino()))
    };

    let workspace_identity = identity(workspace)?;
    for ancestor in place.ancestors() {
        if identity(ancestor)? == workspace_identity {
            return Ok(true);
        }
    }

    Ok(false)
}

#[cfg(not(unix))]
fn shares_an_identity(_place: &Path, _workspace: &Path) -> Result<bool> {
    Ok(false)
}

/// The members of the laid-out root's `Cargo.toml`, the file Cargo reads; a glob `dir/*` is read
/// as the workspace's directory's children with a manifest. None when the layout's root has no
/// manifest or no workspace.
fn root_workspace_members(workspace: &Path, layout_root: &Path) -> Result<Vec<String>> {
    let manifest_path = layout_root.join("Cargo.toml");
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

fn is_empty(directory: &Path) -> Result<bool> {
    let mut entries = std::fs::read_dir(directory)
        .with_context(|| format!("cannot read {}", directory.display()))?;

    Ok(entries.next().is_none())
}

/// Where a repository's directory lies under `root`; the root repository is `root` itself.
fn directory_of(root: &Path, path: &str) -> PathBuf {
    if path == ROOT_PATH {
        root.to_path_buf()
    } else {
        root.join(path)
    }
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

/// Clones a repository's checkout into the layout, or brings an existing clone to the wanted
/// reference. A clone's own branches are never reset: a branch that exists in the clone only
/// moves forward to the checkout's.
fn lay_out(
    workspace: &Path,
    into: &Path,
    repository: &Repository,
    wanted: Option<&str>,
) -> Result<Taken> {
    let checkout = directory_of(workspace, &repository.path);
    let clone = directory_of(into, &repository.path);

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
