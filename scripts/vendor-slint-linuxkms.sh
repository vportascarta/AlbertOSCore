#!/bin/sh
# Refait vendor/i-slint-backend-linuxkms : la copie publiée, plus trois correctifs.
#
# Slint 1.19.1 dessine droit dans la mémoire vidéo, très lente à relire, et redessine
# tout l'écran à chaque image. vendor/correctifs/linuxkms-memoire.patch le fait
# dessiner en mémoire ordinaire. linuxkms-pave.patch active le toucher pour cliquer et le
# défilement naturel des pavés tactiles, que libinput laisse éteints. linuxkms-veille.patch
# arrête le signal vidéo, pour qu'un moniteur se mette en veille. À retirer dès que Slint
# fait les trois lui-même.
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
for correctif in memoire pave veille; do
    patch -p1 --no-backup-if-mismatch < "$racine/vendor/correctifs/linuxkms-$correctif.patch"
done
