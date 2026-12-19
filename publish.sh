#!/bin/sh
# Publishes a version of one program of the suite: ./publish.sh files 0.2.0
# Bumps its version, builds, tests, tags (files-v0.2.0) and creates the GitHub release with its installer.
set -eu
app="${1:?missing program, e.g. files}"
version="${2:?missing version, e.g. 0.2.0}"
# One line per program of the suite: its name and the file of its installer.
case "$app" in
    files) name="Talis Files"; setup=TalisFiles-Setup.exe ;;
    shot) name="Talis Shot"; setup=TalisShot-Setup.exe ;;
    replay) name="Talis Replay"; setup=TalisReplay-Setup.exe ;;
    notes) name="Talis Notes"; setup=TalisNotes-Setup.exe ;;
    hub) name="Talis"; setup=Talis.exe ;;
    *) echo "unknown program: $app"; exit 1 ;;
esac
echo "$version" | grep -qE '^[0-9]+\.[0-9]+\.[0-9]+$' || { echo "invalid version: $version"; exit 1; }
cd "$(dirname "$0")"
[ -z "$(git status --porcelain)" ] || { echo "there are uncommitted changes"; exit 1; }
[ "$(git branch --show-current)" = main ] || { echo "you are not on main"; exit 1; }
# The programs only install what is signed with this key (see shared/src/update.rs): without it there is no release.
key="${TALIS_SIGNING_KEY:-$USERPROFILE/.talis/signing.key}"
[ -f "$key" ] || { echo "the signing key is missing ($key): make it once with 'cargo run --release -p talis-sign -- keygen'"; exit 1; }
# The release notes are the version's section of its changelog, written by hand.
changes=$(awk -v title="## $version" '{ sub(/\r$/, "") } $0 == title { on = 1; next } /^## / { on = 0 } on' "apps/$app/CHANGELOG.md")
[ -n "$(echo "$changes" | tr -d '[:space:]')" ] || { echo "write the '## $version' section of apps/$app/CHANGELOG.md and commit it"; exit 1; }
previous=$(git tag --list "$app-v*" --sort=-v:refname | head -1)
export PATH="$HOME/w64devkit/bin:$PATH"
# Only the [package] line starts like this. The check is there because a sed that does nothing publishes the old version.
sed -i "s/^version = \"[^\"]*\"/version = \"$version\"/" "apps/$app/Cargo.toml"
grep -q "^version = \"$version\"" "apps/$app/Cargo.toml" || { echo "could not set the version in apps/$app/Cargo.toml"; exit 1; }
cargo build --release -p "talis-$app" -p talis-sign
cargo test --release
# The Download links of the READMEs point at the newest installer.
sed -i "s#releases/download/$app-v[0-9.]*/#releases/download/$app-v$version/#g" README.md "apps/$app/README.md"
# Adding also settles the line endings sed rewrote, so the tree stays clean for the next release.
git add "apps/$app/Cargo.toml" Cargo.lock README.md "apps/$app/README.md"
git diff --cached --quiet || git commit -m "$name $version"
git tag "$app-v$version"
git push origin main "$app-v$version"
cp "target/release/talis-$app.exe" "target/release/$setup"
# The signature is what the programs check before installing an update; the .sha256 is for people.
TALIS_SIGNING_KEY="$key" target/release/talis-sign.exe sign "target/release/$setup"
# The hash people compare their download with: see "Checking your installer" in the README.
hash=$(sha256sum "target/release/$setup" | cut -d' ' -f1)
echo "$hash  $setup" > "target/release/$setup.sha256"
notes="$changes

SHA-256 of $setup: \`$hash\`"
# Uploads the installer to VirusTotal; over 32 MB it needs an upload address of its own.
scan() {
    url=$(curl -fsS -H "x-apikey: $VT_API_KEY" https://www.virustotal.com/api/v3/files/upload_url |
        sed -n 's/.*"data": *"\([^"]*\)".*/\1/p') &&
        [ -n "$url" ] &&
        curl -fsS -H "x-apikey: $VT_API_KEY" -F "file=@$1" "$url" >/dev/null
}
# The tag is already pushed: a failed scan must not leave it without its release.
if [ -z "${VT_API_KEY:-}" ]; then
    echo "VT_API_KEY is not set: the release goes without a VirusTotal scan"
elif scan "target/release/$setup"; then
    notes="$notes

[VirusTotal scan](https://www.virustotal.com/gui/file/$hash)"
else
    echo "the VirusTotal upload failed: the release goes without its link"
fi
# The repository's "Latest release" is always the one that gets every program.
latest=false
[ "$app" = hub ] && latest=true
[ -z "$previous" ] || notes="$notes

**Full Changelog**: https://github.com/juanigarciadev/talis/compare/$previous...$app-v$version"
gh release create "$app-v$version" "target/release/$setup" "target/release/$setup.minisig" "target/release/$setup.sha256" --title "$name $version" --latest="$latest" --notes "$notes"
# The "VirusTotal" entry under Deployments in the repository's page, linking to this scan.
case "$notes" in
    *virustotal.com/gui/file/*)
        scanned="https://www.virustotal.com/gui/file/$hash"
        id=$(gh api "repos/{owner}/{repo}/deployments" -f ref="$app-v$version" -f environment=VirusTotal \
            -f description="$name $version" -F auto_merge=false -F "required_contexts[]" --jq .id) &&
            gh api "repos/{owner}/{repo}/deployments/$id/statuses" -f state=success -F auto_inactive=false \
                -f log_url="$scanned" -f environment_url="$scanned" >/dev/null ||
            echo "could not record the VirusTotal deployment"
        ;;
esac
