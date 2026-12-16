#!/bin/sh
# Publishes a version: ./publish.sh 0.2.0
# Bumps the version, builds, tests, tags and creates the GitHub release with the installer.
set -eu
version="${1:?missing version, e.g. 0.2.0}"
echo "$version" | grep -qE '^[0-9]+\.[0-9]+\.[0-9]+$' || { echo "invalid version: $version"; exit 1; }
cd "$(dirname "$0")"
[ -z "$(git status --porcelain)" ] || { echo "there are uncommitted changes"; exit 1; }
[ "$(git branch --show-current)" = main ] || { echo "you are not on main"; exit 1; }
export PATH="$HOME/w64devkit/bin:$PATH"
sed -i "0,/^version = \".*\"/s//version = \"$version\"/" Cargo.toml
cargo build --release
cargo test --release
git diff --quiet || git commit -am "Version $version"
git tag "v$version"
git push origin main "v$version"
cp target/release/talis-files.exe target/release/TalisFiles-Setup.exe
gh release create "v$version" target/release/TalisFiles-Setup.exe --title "Talis Files $version" --generate-notes
