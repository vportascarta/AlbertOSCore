#!/bin/sh
# Refait vendor/i-slint-backend-linuxkms : la copie publiée, plus un correctif.
#
# Slint 1.19.1 dessine droit dans la mémoire vidéo, très lente à relire, et redessine
# tout l'écran à chaque image. vendor/correctifs/linuxkms-memoire.patch le fait
# dessiner en mémoire ordinaire. À retirer dès que Slint le fait lui-même.
set -eu
version=1.19.1
racine=$(cd "$(dirname "$0")/.." && pwd)
sortie=$racine/vendor/i-slint-backend-linuxkms
rm -rf "$sortie"
mkdir -p "$sortie"
curl -fsSL "https://static.crates.io/crates/i-slint-backend-linuxkms/i-slint-backend-linuxkms-$version.crate" |
    tar xz -C "$sortie" --strip-components=1
cd "$sortie"
rm -rf Cargo.lock Cargo.toml.orig .cargo_vcs_info.json
patch -p1 --no-backup-if-mismatch < "$racine/vendor/correctifs/linuxkms-memoire.patch"
