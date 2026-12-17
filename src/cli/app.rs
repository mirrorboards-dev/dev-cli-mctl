//! CLI application definition using clap.

use clap::{Parser, Subcommand};

/// Mirror configuration management tool.
///
/// mctl helps manage multiple git repositories defined in a mirror.toml configuration file.
/// It supports workspaces for grouping repositories, version pinning (branch/rev/tag),
/// and includes for composing configurations from multiple files.
#[derive(Parser, Debug)]
#[command(name = "mctl")]
#[command(version)]
#[command(about = "Mirror configuration management tool", long_about = None)]
#[command(propagate_version = true)]
pub struct Cli {
    /// Path to the configuration file
    #[arg(short, long, default_value = "mirror.toml", global = true)]
    pub config: String,

    /// Enable verbose output
    #[arg(short, long, global = true)]
    pub verbose: bool,

    /// Disable colored output
    #[arg(long, global = true)]
    pub no_color: bool,

    #[command(subcommand)]
    pub command: Commands,
}

#[derive(Subcommand, Debug)]
pub enum Commands {
    /// Initialize a new mirror.toml configuration
    Init {
        /// Force overwrite existing configuration
        #[arg(short, long)]
        force: bool,
    },

    /// Add a repository to the configuration
    Add {
        /// Git URL of the repository
        git: String,

        /// Local path for the repository (optional, derived from URL if not provided)
        #[arg(short, long)]
        path: Option<String>,

        /// Branch to track
        #[arg(short, long)]
        branch: Option<String>,

        /// Specific revision (commit hash)
        #[arg(long)]
        rev: Option<String>,

        /// Specific tag
        #[arg(short, long)]
        tag: Option<String>,

        /// Workspaces to add the repository to
        #[arg(short, long, value_delimiter = ',')]
        workspace: Vec<String>,

        /// Skip push operations for this repository
        #[arg(long)]
        skip_push: bool,

        /// Write the entry to this include file (relative to the configuration; created if missing) and list it in [includes]
        #[arg(long)]
        include: Option<String>,

        /// Comment written above the entry; each line of the text becomes a `#` line
        #[arg(long)]
        comment: Option<String>,

        /// Description at the top of the include file, written only when --include creates the file; each line becomes a `#` line
        #[arg(long, requires = "include")]
        include_header: Option<String>,
    },

    /// List repositories in the configuration
    List {
        /// Filter by workspace
        workspace: Option<String>,

        /// Output format (table, json)
        #[arg(short, long, default_value = "table")]
        format: String,
    },

    /// Remove a repository from the configuration
    Remove {
        /// Path of the repository to remove
        path: String,

        /// Also delete the local directory
        #[arg(long)]
        delete: bool,
    },

    /// Move a repository to a new path, its entry and its checkout, e.g. into vendors-legacy
    Move {
        /// Path of the repository now
        path: String,

        /// New path of the repository
        to: String,

        /// Include file that receives the entry (e.g. ./mirrors/vendors-legacy/org.toml); the
        /// entry stays in its own file when none is given
        #[arg(long)]
        include: Option<String>,
    },

    /// Point a repository at a new git URL, in its file and in its checkout's origin
    SetUrl {
        /// Path of the repository
        path: String,

        /// New git URL of the repository
        git: String,
    },

    /// Move the rev of pinned repositories to the commits their checkouts in a workspace have
    /// (before a release). Without paths every entry must have a rev, except one pinned by tag,
    /// which is skipped and reported
    Pin {
        /// Workspace whose checkouts give the commits, e.g. the mirror root
        #[arg(long)]
        from: String,

        /// Paths of the repositories to pin, each with a rev; every entry when none
        paths: Vec<String>,
    },

    /// Show details of a repository
    Show {
        /// Path of the repository to show
        path: String,
    },

    /// Validate the configuration file
    Validate,

    /// Clone exactly the repositories a directory's closure needs
    Hydrate {
        /// Workspace-relative directory (e.g. applications/…/xbooks-api)
        dir: String,

        /// Lay the closure out in this root instead of this workspace (with --from-workspace);
        /// the root becomes a clone of the workspace's root, so it must be empty or an earlier
        /// layout
        #[arg(long, requires = "from_workspace")]
        into: Option<String>,

        /// Clone the closure, and the workspace's root (the repository with path `.`), from this
        /// workspace's checkouts (`git clone --shared`), not from the network; needs --into
        #[arg(long, requires = "into")]
        from_workspace: bool,

        /// `path=ref`: the branch, tag or commit of a checkout to take (with --from-workspace);
        /// `.=ref` names the root. Repeatable. Without it a new clone takes its checkout's current
        /// branch; an existing clone stays where it is unless --ref names it, the root as any
        /// other repository
        #[arg(long = "ref", requires = "from_workspace")]
        refs: Vec<String>,
    },

    /// Print a directory's dependency closure computed from the workspace
    Graph {
        /// Directory to analyse; defaults to the current one
        #[arg(default_value = ".")]
        dir: String,

        /// Output format: table (default) or json
        #[arg(short, long, default_value = "table")]
        format: String,
    },

    /// Pull latest changes in all repositories
    Pull {
        /// Filter by workspace
        workspace: Option<String>,
    },

    /// Clone missing repositories and bring those pinned by rev or tag to their pins
    Sync {
        /// Filter by workspace
        workspace: Option<String>,

        /// Sync only the repository with this path
        #[arg(long, conflicts_with = "workspace")]
        path: Option<String>,

        /// Lay the repositories out under this root: entry paths are taken relative to it
        /// instead of to the configuration's directory
        #[arg(long)]
        into: Option<String>,

        /// Dry run - show what would be done
        #[arg(long)]
        dry_run: bool,

        /// Discard uncommitted changes of a checkout that has to move to its pin (rev or tag);
        /// without it such a checkout fails the sync
        #[arg(short, long)]
        force: bool,

        /// Create a local branch from the repository default branch and push it to origin when the configured remote branch is missing
        #[arg(long)]
        create_missing_branches: bool,
    },

    /// Show status of repositories
    Status {
        /// Filter by workspace
        workspace: Option<String>,

        /// Show detailed file changes (only dirty repos by default)
        #[arg(short, long)]
        detailed: bool,

        /// Show all repositories (with --detailed, otherwise ignored)
        #[arg(short, long)]
        all: bool,
    },

    /// Show diff of changes in repositories
    Diff {
        /// Filter by workspace
        workspace: Option<String>,

        /// Show only staged changes
        #[arg(long)]
        staged: bool,
    },

    /// Save (commit and push) changes in repositories
    Save {
        /// Filter by workspace
        workspace: Option<String>,

        /// Commit message
        #[arg(short, long, default_value = "Update")]
        message: String,

        /// Dry run - show what would be done
        #[arg(long)]
        dry_run: bool,
    },

    /// Create a snapshot of current repository states
    Snapshot {
        /// Filter by workspace
        workspace: Option<String>,

        /// Output file path
        #[arg(short, long)]
        output: Option<String>,
    },

    /// Generate a mirror.toml from a GitHub organization (uses the `gh` CLI)
    #[command(visible_alias = "get-repos")]
    FromOrg {
        /// GitHub organization (or user) name
        org: String,

        /// Write to a file instead of stdout
        #[arg(short, long)]
        output: Option<String>,

        /// Assign all repositories to this workspace
        #[arg(short, long)]
        workspace: Option<String>,

        /// Maximum number of repositories to fetch
        #[arg(short, long, default_value_t = 1000)]
        limit: u32,

        /// Use HTTPS clone URLs instead of SSH
        #[arg(long)]
        https: bool,

        /// Pin each repository to its current default branch
        #[arg(long)]
        pin_branch: bool,

        /// Include archived repositories
        #[arg(long)]
        include_archived: bool,

        /// Include forked repositories
        #[arg(long)]
        include_forks: bool,
    },

    /// Create on GitHub, private and empty, the repositories that entries name but that do not
    /// exist yet (uses the `gh` CLI); a missing organization stops the run before anything is
    /// created
    CreateRepos {
        /// Create only the repository of the entry with this path
        #[arg(long)]
        path: Option<String>,

        /// Show what would be created, create nothing
        #[arg(long)]
        dry_run: bool,
    },

    /// Remote config management
    #[command(subcommand)]
    Config(ConfigCommands),
}

#[derive(Subcommand, Debug)]
pub enum ConfigCommands {
    /// Initialize remote config
    Init {
        /// Git URL for the remote config repository
        git: String,

        /// Branch to use
        #[arg(short, long, default_value = "main")]
        branch: String,

        /// Path to config file in the repository
        #[arg(short, long, default_value = "mirror.toml")]
        path: String,
    },

    /// Pull config from remote
    Pull,

    /// Push config to remote
    Push {
        /// Commit message
        #[arg(short, long, default_value = "Update mirror.toml")]
        message: String,
    },

    /// Show diff between local and remote config
    Diff,
}

impl Cli {
    pub fn parse_args() -> Self {
        Cli::parse()
    }
}
