#!/bin/sh
# Publica una versión: ./publicar.sh 0.2.0
# Sube la versión, compila, prueba, etiqueta y crea la release en GitHub con el instalador.
set -eu
version="${1:?falta la versión, p. ej. 0.2.0}"
echo "$version" | grep -qE '^[0-9]+\.[0-9]+\.[0-9]+$' || { echo "versión no válida: $version"; exit 1; }
cd "$(dirname "$0")"
[ -z "$(git status --porcelain)" ] || { echo "hay cambios sin commit"; exit 1; }
[ "$(git branch --show-current)" = main ] || { echo "no estás en main"; exit 1; }
export PATH="$HOME/w64devkit/bin:$PATH"
sed -i "0,/^version = \".*\"/s//version = \"$version\"/" Cargo.toml
cargo build --release
cargo test --release
git diff --quiet || git commit -am "Versión $version"
git tag "v$version"
git push origin main "v$version"
cp target/release/talis-files.exe target/release/TalisFiles-Setup.exe
gh release create "v$version" target/release/TalisFiles-Setup.exe --title "Talis Files $version" --generate-notes
