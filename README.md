```bash
cargo install --git ssh://git@github.com/mirrorboards-dev/dev-cli-mctl.git --config net.git-fetch-with-cli=true
```

# mctl - Mirror Configuration Management Tool (Next)

A new version of the CLI tool for managing multiple git repositories defined in a `mirror.toml` file. It uses the external `git` CLI instead of libgit2, which solves SSH agent issues across different systems.

## Features

- **Workspaces** - group repositories into logical spaces
- **Versioning** - branch/rev/tag for each repo
- **Includes** - compose configuration from multiple files
- **Remote Config** - synchronize mirror.toml with a remote repo
- **Snapshots** - create snapshots with exact commit hashes

## Installation

```bash
cargo install --git ssh://git@github.com/mirrorboards-dev/dev-cli-mctl.git --config net.git-fetch-with-cli=true
```

## Quick start

```bash
# Initialization
mctl init

# Adding repositories
mctl add git@github.com:org/repo.git --workspace api
mctl add git@github.com:org/lib.git --workspace api --workspace core
mctl add git@github.com:org/app.git --path apps/org/app --include ./mirrors/apps/org.toml

# Synchronization
mctl sync                    # all
mctl sync api                # only the api workspace
mctl sync --path apps/org/app  # only one repository
mctl sync --create-missing-branches  # if the configured branch doesn't exist remotely, create it from the default one
mctl sync --config release/mirror.toml --into ../layout  # lay the entries out under another root

# Status
mctl status
mctl status api --detailed

# Saving changes
mctl save --message "Update"
mctl save api --message "Update API"

# Snapshot
mctl snapshot                # → mirror.snapshot.toml
mctl snapshot api            # only the api workspace
```

## Configuration format

```toml
# mirror.toml

# Optional: include other files
[includes]
paths = [
    "teams/frontend.toml",
    "teams/backend.toml",
]

# Optional: synchronize with remote
[remote]
git = "git@github.com:org/mirror-config.git"
branch = "main"

# Repositories
[[repositories]]
git = "git@github.com:org/api.git"
path = "services/api"
branch = "main"              # or: rev = "abc123..." or: tag = "v1.0.0"
workspaces = ["api", "core"]

[[repositories]]
git = "git@github.com:external/lib.git"
path = "external/lib"
tag = "v2.0.0"
skip-push = true             # read-only
workspaces = ["external"]
```

## Commands

| Command | Description |
|---------|-------------|
| `mctl init` | Initialize a new configuration |
| `mctl add <url>` | Add a repository; `--include <file>` writes it to an include file and lists that file in `[includes]` |
| `mctl list [workspace]` | List repositories |
| `mctl remove <path>` | Remove a repository from whichever file defines it |
| `mctl move <path> <new path> [--include <file>]` | Move a repository's checkout and entry to a new path, into another include file when given |
| `mctl set-url <path> <url>` | Point a repository at a new git URL in whichever file defines it and in the `origin` of its checkout |
| `mctl pin --from <workspace> [path…]` | Move the `rev` of pinned repositories to the HEAD of their checkouts in a workspace; every checkout must be clean and level with its upstream after a fetch, and every entry must have a rev (one pinned by tag is skipped and reported), or nothing changes; see [Pins](#pins) |
| `mctl show <path>` | Repository details |
| `mctl validate` | Validate the configuration |
| `mctl sync [workspace]` | Clone missing repositories and bring those pinned by `rev` or `tag` to their pins; fails when any repository fails; `--path <path>` syncs one repository; `--into <root>` lays the entries out under another root; `--force` discards uncommitted changes of a checkout that has to move to its pin; `--create-missing-branches` creates the branch from the default one when the configured branch doesn't exist remotely; see [Pins](#pins) |
| `mctl status [workspace]` | Repository status |
| `mctl diff [workspace]` | Diff of changes |
| `mctl save [workspace]` | Commit and push changes |
| `mctl snapshot [workspace]` | Create a snapshot |
| `mctl from-org <org>` | Generate mirror.toml from a GitHub organization (alias: `get-repos`) |
| `mctl create-repos` | Create on GitHub, private and empty, the repositories that entries name but that do not exist yet (`--dry-run`, `--path`) |
| `mctl config init <url>` | Initialize remote config |
| `mctl config pull` | Pull config from remote |
| `mctl config push` | Push config to remote |
| `mctl config diff` | Diff against remote config |

## Global options

- `--config <file>` - use a different configuration file (default: `mirror.toml`)
- `--verbose` / `-v` - detailed output
- `--no-color` - disable colors

## Workspaces

Workspaces let you group repositories and run operations only on a selected group:

```bash
# Add a repo to multiple workspaces
mctl add git@github.com:org/shared.git --workspace api --workspace web

# Workspace operations
mctl sync api           # sync only api
mctl status web         # status only web
mctl save core          # save only core
```

## Includes

Compose configuration from multiple files:

```toml
# mirror.toml
[includes]
paths = [
    "teams/frontend.toml",
    "teams/backend.toml",
]
```

Repository paths in an included file are relative to the configuration that
includes it, not to the included file. Always run mctl against the including
configuration: given an included file as `--config`, mctl stops and names the
configuration to use instead.

Manage included files through mctl as well:

```bash
# Write the entry to teams/backend.toml (created if missing) and list the file in [includes]
mctl add git@github.com:org/api.git --path backend/api --include ./teams/backend.toml

# Remove the entry from whichever file defines it
mctl remove backend/api

# Clone just that repository
mctl sync --path backend/api

# Retire a repository: its checkout, with its history and uncommitted work, and its entry move
mctl move backend/old-api vendors-legacy/org/old-api --include ./mirrors/vendors-legacy/org.toml

# After the organization is renamed on GitHub: new URL, checkout stays in place
mctl set-url backend/api git@github.com:org-legacy/api.git

# Before a release: the image pins follow what the workspace tested
mctl --config .github-images/mirror.toml pin --from ~/workspaces/mirrorboards-prod
```

`add` and `remove` edit files in place: comments, blank lines and the order of
sections stay as they were. Comment lines directly above a `[[repositories]]`
entry belong to it and are removed with it; text separated from the entry by a
blank line, such as the description at the top of a file, stays.

## Pins

An entry pinned by `rev` or `tag` names one commit. `mctl sync` leaves every pinned checkout at
exactly that commit, on a detached HEAD, whether it clones the repository now or it was cloned
before: a commit the checkout lacks is fetched from origin (a full hash on its own, so also a
commit no branch has), then checked out, and HEAD is verified to be it. A checkout already at
its pin is left as it is. One that has to move but has uncommitted changes fails the sync and
stays where it is, unless `--force` discards the changes. An entry that follows a branch is
cloned when missing and otherwise left alone: sync never pulls or switches branches.

`mctl sync` fails when any repository fails: it syncs the others, then ends non-zero and names
every repository that failed and why. A configuration file that is missing fails it too.

`--into <root>` lays the entries out under `<root>` instead of the configuration's directory,
so a configuration kept inside a repository can lay out a mirror elsewhere without being copied
there:

```bash
# x's release: the root of the mirror and every repository of the closure at their pins
mctl sync --config mirror/mirrorboards/mirrorboards-x/x/release/mirror.toml --into mirror
```

`mctl pin --from <workspace>` moves pins; it never makes one. Without paths every entry of the
configuration is meant to be pinned: each entry with a `rev` gets the commit of its checkout; an
entry pinned by `tag` names a release, so it is skipped with a line that says so; an entry with
neither follows a branch, which a release would build from wherever the branch is, so pin stops,
names every such entry and writes nothing. A new entry of a pinned configuration gets its first
rev from `mctl add --config <file> --rev <commit>`. A path given by name must have a `rev`.

## Remote Config

Synchronize configuration between machines:

```bash
# Set the remote
mctl config init git@github.com:org/mirror-config.git

# Push local configuration
mctl config push -m "Update config"

# Pull on another machine
mctl config pull
```

## Snapshot

Create a snapshot with exact commit hashes:

```bash
mctl snapshot                          # → mirror.snapshot.toml
mctl snapshot --output prod.toml       # → prod.toml
mctl snapshot api                      # only the api workspace

# Restore from a snapshot: every checkout goes to its commit
mctl --config mirror.snapshot.toml sync
```

## Generating from a GitHub organization

Build a `mirror.toml` from all repositories of an organization (or a user). The command uses the GitHub CLI (`gh`), so it relies on its authentication and pagination — it must be installed and logged in (`gh auth login`).

```bash
# Print mirror.toml to stdout (pipeable)
mctl from-org holonym-foundation > mirror.toml

# Alias
mctl get-repos holonym-foundation

# Write directly to a file
mctl from-org holonym-foundation --output mirror.toml

# Assign all repos to a workspace, use HTTPS, pin the default branch
mctl from-org holonym-foundation --workspace holonym --https --pin-branch
```

By default, archived repositories and forks are skipped (`--include-archived`, `--include-forks` to include them). SSH URLs are used by default (`--https` for HTTPS). Diagnostics go to stderr, so `> mirror.toml` produces a clean configuration file.

## License

MIT OR Apache-2.0

## graph / hydrate — domknięcie zależności katalogu

Domknięcie liczone MECHANICZNIE z prawdziwych plików: dla Rusta rekurencyjnie
po `path =` w `Cargo.toml`, dla Node po `workspace:*` i `file:`. Rodzaj
wykrywany z obecności manifestów, nic nie trzeba deklarować.

    mctl graph                       # bieżący katalog
    mctl graph <katalog> [--format json]
    mctl hydrate <katalog>           # sklonuj DOKŁADNIE to domknięcie
    mctl hydrate <katalog> --into <układ> --from-workspace   # to samo z checkoutów, obok

`graph` odpowiada na pytanie „co właściwie wchodzi w skład tej aplikacji"
i **znajduje martwe ścieżki** — odwołania do układu sprzed migracji, które
inaczej wychodzą dopiero przy budowaniu, godzinę później:

    $ mctl graph applications/applications-swaplock-query/swaplock-query-api
    Error: …/Cargo.toml references '../../boards-acta-network/acta-network-envelopes',
    which resolves to … — the path does not exist (stale layout?)

`hydrate` montuje domknięcie na świeżej maszynie bez pełnego `sync` 230
repozytoriów: klonuje repo katalogu, liczy graf tym, co ma, dociąga repo
wskazane przez błąd i powtarza aż do punktu stałego (xbooks-api: 6 repo, 15 s).

`hydrate <katalog> --into <układ> --from-workspace [--ref <ścieżka>=<gałąź>]…` kładzie domknięcie
w innym korzeniu, jako kopie `git clone --shared` checkoutów tego workspace'u: bez sieci i bez
zapisu w checkoutach. Kopia ma zdalne `workspace` (checkout) i `origin` (URL z manifestu), więc
bierze dowolną gałąź checkoutu, także niewypchniętą, a gałąź zrobiona w układzie wypycha się tam,
gdzie gałąź workspace'u. Korzeń workspace'u (repozytorium z `path = "."` w manifeście; bez
niego komenda kończy się błędem) idzie pierwszy, tak samo jako klon, więc jego `Cargo.toml` w
układzie to zatwierdzona treść, a nie plik z katalogu roboczego; `--ref .=<ref>` bierze jego
gałąź, tag lub commit, także istniejące tylko w układzie. Członkowie workspace'u Cargo są
czytani z `Cargo.toml` korzenia układu, czyli z pliku, który czyta Cargo. `<układ>` bez `.git`
musi być pusty, inaczej to nie jest układ tego mctl i komenda odmawia, niczego nie migrując;
`<układ>` wewnątrz workspace'u też jest odrzucany, także przez symlink lub firmlink. Przed
jakimkolwiek zapisem komenda odmawia też, gdy: manifest nie ma korzenia, żadne repozytorium nie
obejmuje katalogu, domknięcie ma martwą ścieżkę albo `--ref .=` nie jest gałęzią, tagiem ani
commitem korzenia. Dopiero po położeniu korzenia (który zostaje) odmawia z powodów zależnych od
członków: `Cargo.toml` korzenia nie jest TOML, domknięcie członka się nie udaje, `--ref` innej
ścieżki jest poza domknięciem albo klon zagnieżdżony zawodzi. Do układu idą też domknięcia
członków workspace'u Cargo z korzenia, bo Cargo czyta ich wszystkich.
Katalog bez kodu (np. specyfikacja) idzie sam.
Kopia z niezatwierdzonymi zmianami zostaje, jak jest. Tak buduje się i testuje kod dowolnej
gałęzi bez uruchamiania Cargo w checkoutach, w których pracują inni
(`xsystem-xdeploy-runner/local/xdeploy-local.sh`).

Zależność `file:` wskazująca w głąb kraty Rusta jest traktowana jako
ARTEFAKT jej budowania (`pkg` wasm-packa), nie paczka — do domknięcia wchodzi
wtedy krata. Sprawdzane przed istnieniem katalogu, żeby wynik nie zależał od
tego, co ktoś kiedyś lokalnie zbudował.

### Te dwie komendy KOŃCZĄ SIĘ NIEZEROWO

Tak jak `sync` i `pin`. Znalezisko, które nie wywraca wywołania,
przechodzi niezauważone — a od połykania błędów zaczęło się gnicie
kontekstów obrazów.

Status lists repositories needing attention: local file changes, unpublished commits, missing upstreams, and incoming commits. The `Commits` column describes branch history independently of the `Files` column: `Up to date` can appear alongside uncommitted files, `Push` means outgoing commits, and `Pull` means incoming commits. Save commits and pushes local work; it does not pull incoming commits.

Status compares branches with locally cached upstream references; run pull or fetch to refresh them. A clean working tree without an upstream is shown as `No upstream`, not synced. Save retries publishing such branches, and reports push failures with a nonzero exit code even when the local commit succeeded.

## Creating the repositories a mirror names

When a mirror is planned before its repositories exist, `create-repos` creates on GitHub every repository an entry names but GitHub does not have yet. Each one is private and empty; `mctl sync` clones it afterwards. It uses the GitHub CLI (`gh`) like `from-org`. Organizations are never created (GitHub creates them only in the browser): if the owner of a missing repository does not exist, the command stops before it creates anything.

```bash
# What would be created
mctl create-repos --dry-run

# Create every missing repository, then clone them
mctl create-repos
mctl sync

# Only one entry
mctl create-repos --path mirrorboards/aura-chain/aura-node
```
