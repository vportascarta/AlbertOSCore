#!/bin/sh
# Publie la version construite : scripts/publier.sh x86_64 DESTINATION
#
# Le site part avec elle, depuis le dépôt AlbertOSWebsite ; pour lui seul, lance son
# scripts/publier.sh.
#
# DESTINATION est le dossier servi, ici ou par SSH. Sans elle, celle du fichier
# ~/.config/albertos/publication, hors du dépôt :
#   scripts/publier.sh x86_64 ../AlbertOSWebsite/serveur/versions
#   scripts/publier.sh x86_64 moi@serveur:albertos-maj/versions
#
# Une version d'essai, comme 0.11.0-beta.1, n'est annoncée que sur le canal bêta : un
# appareil stable ne lit jamais cette annonce.
#
# Deux fichiers partent avant l'annonce : le bundle, que les appareils installent, et
# l'image de disque en .zip, pour un appareil neuf. Qui voit la version les trouve.
set -eu
habituelle=$HOME/.config/albertos/publication
[ $# -ne 1 ] || [ ! -s "$habituelle" ] || set -- "$1" "$(cat "$habituelle")"
[ $# -eq 2 ] || { sed -n 's/^#   //p' "$0" >&2; exit 1; }
racine=$(cd "$(dirname "$0")/.." && pwd)
. "$racine/scripts/voisin.sh"
exiger "$site"
images=$racine/output/$1/images
annonce=$images/albertos-$1.version
image=$images/albertos-$1.img
[ -f "$annonce" ] || { echo "Aucune version construite pour $1." >&2; exit 1; }
version=$(cat "$annonce")
grep -q "^  \"${version%%-*}\"" "$site/site/nouveautes.json" || { echo "Le site ne dit rien de la $version : $site/site/nouveautes.json" >&2; exit 1; }
bundle=$images/albertos-$1-$version.raucb
"$racine/scripts/bundle.sh" verifier "$bundle" >/dev/null 2>&1 ||
    { echo "Signature refusée : $bundle" >&2; exit 1; }
archive=$images/albertos-$1-$version.img.zip
if [ ! -f "$archive" ] || [ "$image" -nt "$archive" ]; then
    echo "Compression de l'image…"
    rm -f "$images/albertos-$1"-*.img.zip
    zip -q -j "$archive" "$image"
fi
# rsync écrit à côté puis renomme : un fichier à moitié copié n'est jamais servi.
rsync --chmod=F644 --progress "$bundle" "$archive" "$2/"
"$site/scripts/publier.sh" "$2"
case $version in
    *-*) canal=albertos-$1-beta.version ;;
    *) canal=albertos-$1.version ;;
esac
rsync --chmod=F644 "$annonce" "$2/$canal"
echo "Version $version publiée : $canal"
