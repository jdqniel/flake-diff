# flake-diff

[![CI](https://github.com/jdqniel/flake-diff/actions/workflows/ci.yml/badge.svg)](https://github.com/jdqniel/flake-diff/actions/workflows/ci.yml)

`flake-diff` turns `nix flake update` diffs into readable changelogs in your terminal or as pull request comments.

Instead of reading raw `flake.lock` hashes from `git diff`:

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

Run `flake-diff --format markdown --fetch-commits --max-commits 3` to get a summary with compare links and commit titles:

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

## What makes it different

- **Reads the lock file, not the built system.** It needs neither Nix nor an evaluation, so it runs on any CI machine.
- **Offline unless you ask.** Only `--fetch-commits` uses the network.
- **Follows inputs, not node names.** Inputs are matched by their path from the flake root, so Nix renumbering `nixpkgs_2` to `nixpkgs_3` is not reported as a change.
- **Flags suspicious updates.** It warns when the same revision has a different `narHash`.
- **One pull request comment.** The [GitHub Action](#github-action) updates its comment in place, without checking out the pull request.

## Install

With Homebrew, on macOS or Linux:

```sh
brew install jdqniel/tap/flake-diff
```

With a prebuilt binary from the [releases page](https://github.com/jdqniel/flake-diff/releases), for macOS and Linux on arm64 (`aarch64`) and x86_64. The Linux binaries are static:

```sh
version=v0.1.0
target=aarch64-apple-darwin   # or x86_64-apple-darwin, aarch64-unknown-linux-musl, x86_64-unknown-linux-musl
file=flake-diff-$version-$target.tar.gz
curl -fLO "https://github.com/jdqniel/flake-diff/releases/download/$version/$file"
curl -fLO "https://github.com/jdqniel/flake-diff/releases/download/$version/$file.sha256"
shasum -a 256 -c "$file.sha256"
tar -xzf "$file"
sudo mkdir -p /usr/local/bin
sudo install "flake-diff-$version-$target/flake-diff" /usr/local/bin/
```

With Cargo, using Rust 1.88 or newer:

```sh
cargo install --locked --git https://github.com/jdqniel/flake-diff
```

With Nix:

```sh
nix run github:jdqniel/flake-diff          # run without installing
nix profile install github:jdqniel/flake-diff
```

## Usage

```sh
flake-diff                              # compare HEAD against disk, or HEAD~1 against HEAD if clean
flake-diff --base main                  # compare a git ref against disk
flake-diff --base main --head HEAD      # compare two git refs
flake-diff old.lock new.lock            # compare two lock files directly
```

| Flag | Description |
| --- | --- |
| `--format terminal\|markdown\|json` | Choose the output format (default `terminal`). |
| `--fetch-commits` | Fetch commit titles for `github.com` inputs. Uses `GITHUB_TOKEN` when set. |
| `--max-commits N` | Maximum commits to list per input (default `10`). |
| `--summary-only` | Print only the summary counts. |
| `--exit-code` | Exit with `2` when inputs changed, `0` when unchanged, and `1` on errors. |
| `--path FILE` | Lock file path to compare (default `flake.lock`). |

Without `--fetch-commits`, `flake-diff` stays completely offline. With `--fetch-commits`, GitHub rate limits or network errors appear as a note in the report instead of failing the run.

## GitHub Action

Add this workflow to comment automatically on pull requests that touch `flake.lock`:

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
      - uses: jdqniel/flake-diff@v0
```

The action posts one comment and updates it in place on subsequent pushes. No repository checkout is required. The first run builds the binary and caches it for later runs.

| Input | Default | Description |
| --- | --- | --- |
| `path` | `flake.lock` | Lock file path relative to the repository root. |
| `base`, `head` | PR base and head | Git refs to compare (required outside pull request events). |
| `comment` | `true` | Post or update a PR comment. The job summary always includes the report. |
| `fetch-commits`, `max-commits` | `true`, `10` | Control whether GitHub commits are fetched and how many are listed. |
| `token` | `github.token` | Token used for GitHub API requests and PR comments. |

The action exposes two outputs: `changed` (`true` or `false`) and `report` (path to the generated Markdown file).

Pull requests from forks receive a read-only token, so they get the report in the job summary instead of a PR comment. Because the action reads `flake.lock` through the GitHub API and never executes code from the pull request, you can use `pull_request_target` if you want comments on fork PRs. Do not add a checkout of the pull request to that job.

## How it compares inputs

- `flake-diff` matches inputs by their path from the flake root, such as `home-manager/nixpkgs`. If Nix renumbers an internal node from `nixpkgs_2` to `nixpkgs_3`, `flake-diff` ignores the rename.
- It detects updated revisions, changed sources, branch changes, and `follows` changes, and warns if the same revision has a different `narHash`.
- Compare links work for GitHub and GitLab (including self-hosted instances) as well as `git` inputs hosted on `github.com` or `gitlab.com`. Other input types display their revision or hash and date.
- Requires `flake.lock` version 7, which Nix has generated since version 2.4.

## Development

```sh
make check   # runs fmt, clippy, tests, and release build
```

### Releasing

1. Set `version` in `Cargo.toml`, run `cargo check` to update `Cargo.lock`, and merge to `main`.
2. Tag that commit `vX.Y.Z` and push the tag. The [release workflow](.github/workflows/release.yml) builds the archives, publishes the GitHub release, and moves the major tag (`v0`) that the action uses.
3. Generate the Homebrew formula from the published checksums and commit it to the tap:

   ```sh
   gh release download vX.Y.Z --pattern '*.sha256' --dir checksums
   scripts/homebrew-formula.sh checksums > ../homebrew-tap/Formula/flake-diff.rb
   ```

To test the build without publishing, run the workflow by hand from the Actions tab.

License: [MIT](LICENSE).
