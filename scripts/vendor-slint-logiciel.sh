#!/bin/sh
# Refait vendor/i-slint-renderer-software : la copie publiée, plus un correctif.
#
# Slint 1.19.1 peint deux fois un tracé translucide là où deux zones à redessiner se
# croisent : un graphique survolé gardait des bandes plus claires.
# vendor/correctifs/logiciel-chevauchement.patch reprend le correctif proposé à Slint,
# https://github.com/slint-ui/slint/pull/15777. À retirer dès qu'il est publié.
set -eu
version=1.19.1
racine=$(cd "$(dirname "$0")/.." && pwd)
sortie=$racine/vendor/i-slint-renderer-software
rm -rf "$sortie"
mkdir -p "$sortie"
curl -fsSL "https://static.crates.io/crates/i-slint-renderer-software/i-slint-renderer-software-$version.crate" |
    tar xz -C "$sortie" --strip-components=1
cd "$sortie"
rm -rf Cargo.lock Cargo.toml.orig .cargo_vcs_info.json
patch -p1 --no-backup-if-mismatch < "$racine/vendor/correctifs/logiciel-chevauchement.patch"
