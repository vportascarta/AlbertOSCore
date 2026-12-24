#!/bin/sh
# Publie la version construite : scripts/publier.sh x86_64 DESTINATION
#
# DESTINATION est le dossier servi, ici ou par SSH :
#   scripts/publier.sh x86_64 serveur/versions
#   scripts/publier.sh x86_64 moi@serveur:albertos-maj/versions
#
# Le bundle part avant l'annonce : un appareil qui voit la version trouve le fichier.
set -eu
[ $# -eq 2 ] || { sed -n 's/^#   //p' "$0" >&2; exit 1; }
racine=$(cd "$(dirname "$0")/.." && pwd)
images=$racine/output/$1/images
annonce=$images/albertos-$1.version
[ -f "$annonce" ] || { echo "Aucune version construite pour $1." >&2; exit 1; }
version=$(cat "$annonce")
bundle=$images/albertos-$1-$version.raucb
"$racine/scripts/bundle.sh" verifier "$bundle" >/dev/null 2>&1 ||
    { echo "Signature refusée : $bundle" >&2; exit 1; }
# rsync écrit à côté puis renomme : un fichier à moitié copié n'est jamais servi.
rsync --chmod=F644 --progress "$bundle" "$2/"
rsync --chmod=F644 "$annonce" "$2/"
echo "Version $version publiée."
