#!/bin/sh
# Refait vendor/slint-kit-core : la copie publiée, aux versions près.
#
# slint-kit-core fige ses dépendances (« =2.5.8 »), ce qui empêche de le compiler
# avec Wasmtime, qui demande plus récent. Seul Cargo.toml change. À retirer dès que
# slint-kit accepte des versions compatibles.
set -eu
version=0.10.1
racine=$(cd "$(dirname "$0")/.." && pwd)
sortie=$racine/vendor/slint-kit-core
rm -rf "$sortie"
mkdir -p "$sortie"
curl -fsSL "https://static.crates.io/crates/slint-kit-core/slint-kit-core-$version.crate" |
    tar xz -C "$sortie" --strip-components=1
cd "$sortie"
rm -rf Cargo.lock Cargo.toml.orig .cargo_vcs_info.json tests benches
# « ="x" » devient « ="^x" » ; le numéro du crate lui-même ne bouge pas.
sed -i 's/^version = "=\(.*\)"$/version = "\1"/' Cargo.toml
grep -n 'version = ' Cargo.toml
