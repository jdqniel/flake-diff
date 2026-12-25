# flake-diff

[![CI](https://github.com/jdqniel/flake-diff/actions/workflows/ci.yml/badge.svg)](https://github.com/jdqniel/flake-diff/actions/workflows/ci.yml)

See what `nix flake update` actually changed, in the terminal or as a pull request comment.

**Before**, `git diff flake.lock`:

```diff
       "locked": {
-        "lastModified": 1796790674,
-        "narHash": "sha256-…",
+        "lastModified": 1798081427,
+        "narHash": "sha256-…",
         "owner": "nix-community",
         "repo": "home-manager",
-        "rev": "24e60be4c1e46ad242ef55631be1eabcb5f4065e",
+        "rev": "46141248e1f027240150fe3c140c25ec66523efa",
         "type": "github"
       },
```

**After**, `flake-diff --format markdown --fetch-commits --max-commits 3`:

> ### Flake inputs: 2 updated
>
> | Input | Status | Change | Age | Diff |
> | --- | --- | --- | --- | --- |
> | `home-manager` | updated | `24e60be` (2026-12-09) → `4614124` (2026-12-24) | +14 days | [27 commits](https://github.com/nix-community/home-manager/compare/24e60be4c1e4...46141248e1f0) |
> | `nixpkgs` | updated | `66e0bc3` (2026-12-09) → `cdaea04` (2026-12-24) | +14 days | [11768 commits](https://github.com/NixOS/nixpkgs/compare/66e0bc330392...cdaea047fcab) |
>
> <details>
> <summary><code>home-manager</code>: 27 commits</summary>
>
> - `4614124` `aerc: add includeDefaultBinds option` by `kfiz`
> - `ed41c13` `home-manager-auto-upgrade: add remote flake support` by `nim65s`
> - `8f684c3` `zapfast: add module` by `Cleboost`
> - … and 24 older
>
> </details>

## Install

```sh
nix run github:jdqniel/flake-diff          # try it
nix profile install github:jdqniel/flake-diff
cargo install --locked --git https://github.com/jdqniel/flake-diff
```

## Usage

```sh
flake-diff                              # HEAD vs. the file on disk, or HEAD~1 vs. HEAD if it is unchanged
flake-diff --base main                  # a ref vs. the file on disk
flake-diff --base main --head HEAD      # two refs
flake-diff old.lock new.lock            # two files
```

| Flag | Effect |
| --- | --- |
| `--format terminal\|markdown\|json` | Output format |
| `--fetch-commits` | List commits of github.com inputs. Uses `GITHUB_TOKEN` if set |
| `--max-commits N` | Commits to list per input (default 10) |
| `--summary-only` | Print only the counts |
| `--exit-code` | Exit with 2 if inputs changed, 0 if not, 1 on errors |
| `--path FILE` | Lock file to read (default `flake.lock`) |

Without `--fetch-commits` it never touches the network. With it, a rate limit or a missing connection becomes a note in the report, not a failure.

## GitHub Action

```yaml
name: flake-diff
on:
  pull_request:
    paths: [flake.lock]

permissions:
  contents: read
  pull-requests: write

jobs:
  flake-diff:
    runs-on: ubuntu-latest
    steps:
      - uses: jdqniel/flake-diff@main
```

It posts one comment and updates it on every push. The first run compiles the tool, later ones use the cache. No checkout is needed.

| Input | Default | |
| --- | --- | --- |
| `path` | `flake.lock` | Lock file, relative to the repository root |
| `base`, `head` | the pull request | Refs to compare, needed for other events |
| `comment` | `true` | Post the comment. The job summary always has the report |
| `fetch-commits`, `max-commits` | `true`, `10` | Commit lists |
| `token` | `github.token` | |

Outputs: `changed` (`true` or `false`) and `report` (path of the Markdown file).

Pull requests from forks get a read-only token, so they only get the job summary. The action never runs code from the pull request, so `pull_request_target` also works if you want comments there; do not add a checkout of the pull request to that job.

## What it compares

- Inputs are matched by their path from the root, such as `home-manager/nixpkgs`. Nix renumbering `nixpkgs_2` to `nixpkgs_3` is not a change.
- It reports new revisions, sources, branches and `follows`, and warns if the same revision has a different `narHash`.
- Compare links cover GitHub and GitLab, including self-hosted ones and `git` inputs on github.com and gitlab.com. Other inputs show their revision or hash and date.
- The lock file must be version 7, which Nix has written since 2.4.

## Development

```sh
make check   # fmt, clippy, tests, release build
```

Requires Rust 1.88+. License: [MIT](LICENSE).
