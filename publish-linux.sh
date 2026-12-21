#!/bin/sh
# Publishes a version of one program from Linux, for Windows and Linux together: ./publish-linux.sh files 0.4.0
# The version must already be in apps/<app>/Cargo.toml and its CHANGELOG.md, committed. It builds both systems, makes
# the Linux packages (package-linux.py) and the portable .zip of Windows, signs every file, tags and creates the
# GitHub release. (publish.sh does the same from Windows, without the Linux part.)
set -eu
app="${1:?missing program, e.g. files}"
version="${2:?missing version, e.g. 0.2.0}"
case "$app" in
    files) name="Talis Files"; stem=TalisFiles; slug=talis-files; setup=TalisFiles-Setup.exe ;;
    shot) name="Talis Shot"; stem=TalisShot; slug=talis-shot; setup=TalisShot-Setup.exe ;;
    notes) name="Talis Notes"; stem=TalisNotes; slug=talis-notes; setup=TalisNotes-Setup.exe ;;
    hub) name="Talis"; stem=Talis; slug=talis; setup=Talis.exe ;;
    *) echo "unknown program: $app (replay has no Linux version yet: use publish.sh from Windows)"; exit 1 ;;
esac
echo "$version" | grep -qE '^[0-9]+\.[0-9]+\.[0-9]+$' || { echo "invalid version: $version"; exit 1; }
cd "$(dirname "$0")"
[ -z "$(git status --porcelain)" ] || { echo "there are uncommitted changes"; exit 1; }
[ "$(git branch --show-current)" = main ] || { echo "you are not on main"; exit 1; }
grep -q "^version = \"$version\"" "apps/$app/Cargo.toml" || { echo "apps/$app/Cargo.toml is not at $version"; exit 1; }
key="${TALIS_SIGNING_KEY:-$HOME/.talis/signing.key}"
[ -f "$key" ] || { echo "the signing key is missing ($key)"; exit 1; }
changes=$(awk -v title="## $version" '$0 == title { on = 1; next } /^## / { on = 0 } on' "apps/$app/CHANGELOG.md")
[ -n "$(echo "$changes" | tr -d '[:space:]')" ] || { echo "write the '## $version' section of apps/$app/CHANGELOG.md"; exit 1; }
previous=$(git tag --list "$app-v*" --sort=-v:refname | head -1)

export PATH="$HOME/.cargo/bin:$PATH"
export CARGO_TARGET_X86_64_PC_WINDOWS_GNU_RUSTFLAGS="-Cdlltool=/usr/bin/x86_64-w64-mingw32-dlltool" RC_x86_64_pc_windows_gnu=/usr/bin/x86_64-w64-mingw32-windres
# APPIMAGETOOL: where appimagetool is, to make the AppImage.
[ -n "${APPIMAGETOOL:-}" ] || { echo "set APPIMAGETOOL to appimagetool-x86_64.AppImage"; exit 1; }
cargo build --release -p "talis-$app" -p talis-sign
cargo build --release --target x86_64-pc-windows-gnu -p "talis-$app"
python3 -I package-linux.py "$app" "$version"

dist="target/dist/$app"
win="target/x86_64-pc-windows-gnu/release/talis-$app.exe"
cp "$win" "$dist/$setup"
# The portable one for Windows: the same program, which runs from any folder without installing.
portable="$stem-$version-windows-portable.zip"
tmp=$(mktemp -d)
mkdir "$tmp/$stem-$version"
cp "$win" "$tmp/$stem-$version/talis-$app.exe"
printf '%s %s\r\n\r\nRun talis-%s.exe from this folder: nothing is installed.\r\nThe installer, %s, adds it to the Start menu and updates it.\r\n' "$name" "$version" "$app" "$setup" > "$tmp/$stem-$version/README.txt"
(cd "$tmp" && zip -qr "$OLDPWD/$dist/$portable" "$stem-$version")
rm -rf "$tmp"

# The "Download" links of the READMEs point at the newest installer.
sed -i "s#releases/download/$app-v[0-9.]*/#releases/download/$app-v$version/#g" README.md README.es.md "apps/$app/README.md"
git add README.md README.es.md "apps/$app/README.md"
git diff --cached --quiet || git commit -q -m "$name $version"

TALIS_SIGNING_KEY="$key" target/release/talis-sign sign "$dist"/*
notes="$changes

| File | For |
|------|-----|
| \`$setup\` | Windows: the installer |
| \`$portable\` | Windows: portable, runs from any folder |
| \`$stem-linux-x86_64\` | Linux: the program alone (what the updater downloads); \`--setup\` installs it for your user |
| \`$stem-$version-linux-x86_64.tar.gz\` | Linux: portable, with its icon and entry |
| \`${slug}_${version}_amd64.deb\` | Debian, Ubuntu and derivatives |

SHA-256:
\`\`\`
$(cd "$dist" && sha256sum --  $setup $portable $stem-linux-x86_64 $stem-$version-linux-x86_64.tar.gz *_amd64.deb *.rpm *.AppImage)
\`\`\`"
(cd "$dist" && for f in $setup $portable $stem-linux-x86_64 $stem-$version-linux-x86_64.tar.gz *_amd64.deb *.rpm *.AppImage; do sha256sum -- "$f" > "$f.sha256"; done)
[ -z "$previous" ] || notes="$notes

**Full Changelog**: https://github.com/juanigarciadev/talis/compare/$previous...$app-v$version"
latest=false
[ "$app" = hub ] && latest=true
git tag "$app-v$version"
git push -q origin main "$app-v$version"
gh release create "$app-v$version" "$dist"/* --title "$name $version" --latest="$latest" --notes "$notes"
