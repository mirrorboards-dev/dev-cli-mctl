//! CLI command implementations.

pub mod add;
pub mod config;
pub mod create_repos;
pub mod diff;
pub mod from_org;
pub mod graph;
pub mod hydrate;
pub mod hydrate_from_workspace;
pub mod init;
pub mod list;
pub mod move_repository;
pub mod pin;
pub mod pull;
pub mod remove;
pub mod save;
pub mod set_url;
pub mod show;
pub mod snapshot;
pub mod status;
pub mod sync;
pub mod validate;

use crate::cli::app::{Cli, Commands, ConfigCommands};
use crate::core::config::find_including_config;
use anyhow::{bail, Result};
use colored::Colorize;
use std::path::Path;

/// Execute the CLI command.
pub fn execute(cli: Cli) -> Result<()> {
    // Disable colors if requested
    if cli.no_color {
        colored::control::set_override(false);
    }

    let reads_configuration = !matches!(
        cli.command,
        Commands::Init { .. } | Commands::FromOrg { .. }
    );
    if reads_configuration {
        ensure_not_included(Path::new(&cli.config))?;
    }

    match cli.command {
        Commands::Init { force } => init::execute(&cli.config, force),
        Commands::Add {
            git,
            path,
            branch,
            rev,
            tag,
            workspace,
            skip_push,
            include,
            comment,
            include_header,
        } => add::execute(
            &cli.config,
            add::AddOptions {
                git,
                path,
                branch,
                rev,
                tag,
                workspaces: workspace,
                skip_push,
                include,
                comment,
                include_header,
            },
        ),
        Commands::List { workspace, format } => list::execute(&cli.config, workspace, &format),
        Commands::Hydrate {
            dir,
            into,
            from_workspace,
            refs,
        } => {
            let config_path = std::path::Path::new(&cli.config);

            match into {
                Some(into) if from_workspace => {
                    let options = hydrate_from_workspace::HydrateIntoOptions {
                        dir: &dir,
                        into: std::path::Path::new(&into),
                        refs: &refs,
                    };
                    hydrate_from_workspace::execute(config_path, &options)
                }
                _ => hydrate::execute(config_path, &dir),
            }
        }
        Commands::Graph { dir, format } => {
            graph::execute(std::path::Path::new(&cli.config), &dir, &format)
        }
        Commands::Remove { path, delete } => remove::execute(&cli.config, &path, delete),
        Commands::SetUrl { path, git } => set_url::execute(&cli.config, &path, &git),
        Commands::Move { path, to, include } => move_repository::execute(
            &cli.config,
            move_repository::MoveOptions { path, to, include },
        ),
        Commands::Pin { from, paths } => pin::execute(&cli.config, &from, &paths),
        Commands::Show { path } => show::execute(&cli.config, &path),
        Commands::Validate => validate::execute(&cli.config),
        Commands::Pull { workspace } => pull::execute(&cli.config, workspace),
        Commands::Sync {
            workspace,
            path,
            into,
            dry_run,
            force,
            create_missing_branches,
        } => {
            let local_changes = if force {
                crate::git::LocalChanges::Discard
            } else {
                crate::git::LocalChanges::Keep
            };
            let options = sync::SyncOptions {
                workspace,
                repository_path: path,
                into: into.map(std::path::PathBuf::from),
                dry_run,
                local_changes,
                create_missing_branches,
            };

            sync::execute(&cli.config, &options)
        }
        Commands::Status {
            workspace,
            detailed,
            all,
        } => status::execute(&cli.config, workspace, detailed, all),
        Commands::Diff { workspace, staged } => diff::execute(&cli.config, workspace, staged),
        Commands::Save {
            workspace,
            message,
            dry_run,
        } => save::execute(&cli.config, workspace, &message, dry_run, cli.verbose),
        Commands::Snapshot { workspace, output } => {
            snapshot::execute(&cli.config, workspace, output)
        }
        Commands::FromOrg {
            org,
            output,
            workspace,
            limit,
            https,
            pin_branch,
            include_archived,
            include_forks,
        } => from_org::execute(
            &org,
            output,
            workspace,
            limit,
            https,
            pin_branch,
            include_archived,
            include_forks,
        ),
        Commands::CreateRepos { path, dry_run } => create_repos::execute(
            &cli.config,
            create_repos::CreateReposOptions {
                path,
                dry_run,
            },
        ),
        Commands::Config(config_cmd) => match config_cmd {
            ConfigCommands::Init { git, branch, path } => {
                config::init_remote(&cli.config, &git, &branch, &path)
            }
            ConfigCommands::Pull => config::pull(&cli.config, cli.verbose),
            ConfigCommands::Push { message } => config::push(&cli.config, &message, cli.verbose),
            ConfigCommands::Diff => config::diff(&cli.config),
        },
    }
}

/// Stop when the configuration given is an include of another one.
///
/// Repository paths in an included file are relative to the configuration
/// that includes it, so running against the include alone would clone and
/// look for repositories in the wrong directory.
fn ensure_not_included(config_path: &Path) -> Result<()> {
    let Some(including_config) = find_including_config(config_path) else {
        return Ok(());
    };

    bail!(
        "{} is included by {}, and the paths in it are relative to that file. \
         Run mctl with --config {} (to add a repository to the included file: mctl add <git> --include <file>)",
        config_path.display(),
        including_config.display(),
        including_config.display()
    );
}

/// Print success message.
pub fn print_success(message: &str) {
    println!("{} {}", "✓".green(), message);
}

/// Print error message.
pub fn print_error(message: &str) {
    eprintln!("{} {}", "✗".red(), message);
}

/// Print warning message.
pub fn print_warning(message: &str) {
    println!("{} {}", "!".yellow(), message);
}

/// Print info message.
pub fn print_info(message: &str) {
    println!("{} {}", "→".blue(), message);
}
