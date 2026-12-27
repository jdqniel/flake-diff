#!/usr/bin/env bash
# Builds the release archive of a target and its checksum in target/dist.
set -euo pipefail

usage="usage: scripts/package.sh TARGET | --version"
cd "$(dirname "$0")/.."

# Dependencies never set a version at the start of a line.
version=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml)

case ${1:?$usage} in
  --version)
    echo "$version"
    exit
    ;;
  -*)
    echo "$usage" >&2
    exit 1
    ;;
esac

target=$1
name="flake-diff-v$version-$target"
dist=target/dist
stage="target/package/$name"

cargo build --release --locked --target "$target" --target-dir target

mkdir -p "$dist" "$stage"
cp "target/$target/release/flake-diff" README.md LICENSE "$stage/"
# Without this, macOS adds ._ files to the archive.
COPYFILE_DISABLE=1 tar -czf "$dist/$name.tar.gz" -C target/package "$name"
(cd "$dist" && shasum -a 256 "$name.tar.gz" | tee "$name.tar.gz.sha256")
