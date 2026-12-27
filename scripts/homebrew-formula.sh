#!/usr/bin/env bash
# Prints the Homebrew formula of the version in Cargo.toml. DIR holds the
# .sha256 files of its GitHub release.
set -euo pipefail

dir=${1:?usage: scripts/homebrew-formula.sh DIR}
version=$("$(dirname "$0")/package.sh" --version)
base="https://github.com/jdqniel/flake-diff/releases/download/v$version"

# Prints the url and sha256 lines of a target.
source_of() {
  local file="flake-diff-v$version-$1.tar.gz" sha
  sha=$(awk -v file="$file" '$2 == file { print $1 }' "$dir/$file.sha256")
  if ! [[ $sha =~ ^[0-9a-f]{64}$ ]]; then
    echo "error: no sha256 for $file in $dir/$file.sha256" >&2
    return 1
  fi
  printf '      url "%s"\n      sha256 "%s"' "$base/$file" "$sha"
}

macos_arm=$(source_of aarch64-apple-darwin)
macos_intel=$(source_of x86_64-apple-darwin)
linux_arm=$(source_of aarch64-unknown-linux-musl)
linux_intel=$(source_of x86_64-unknown-linux-musl)

cat <<FORMULA
class FlakeDiff < Formula
  desc "Turn flake.lock diffs into readable changelogs"
  homepage "https://github.com/jdqniel/flake-diff"
  license "MIT"

  on_macos do
    on_arm do
$macos_arm
    end
    on_intel do
$macos_intel
    end
  end

  on_linux do
    on_arm do
$linux_arm
    end
    on_intel do
$linux_intel
    end
  end

  def install
    bin.install "flake-diff"
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/flake-diff --version")
    (testpath/"flake.lock").write '{"nodes": {"root": {}}, "root": "root", "version": 7}'
    system bin/"flake-diff", "--exit-code", "flake.lock", "flake.lock"
  end
end
FORMULA
