#!/bin/sh
# Prépare la version construite pour sa publication : scripts/preparer.sh x86_64
#
# Contrôle la signature du bundle et compresse l'image de disque. Rien n'est envoyé. Trois
# fichiers d'output/x86_64/images sont alors à servir, les deux premiers avant l'annonce,
# pour que qui voit la version les trouve :
#   albertos-x86_64-VERSION.raucb     ce que les appareils installent
#   albertos-x86_64-VERSION.img.zip   l'image de disque, pour un appareil neuf
#   albertos-x86_64.version           l'annonce ; une version d'essai, comme 0.11.0-beta.1,
#                                     s'annonce sous albertos-x86_64-beta.version
set -eu
[ $# -eq 1 ] || { sed -n 's/^# \{0,1\}//p' "$0" >&2; exit 1; }
racine=$(cd "$(dirname "$0")/.." && pwd)
images=$racine/output/$1/images
annonce=$images/albertos-$1.version
image=$images/albertos-$1.img
[ -f "$annonce" ] || { echo "Aucune version construite pour $1." >&2; exit 1; }
version=$(cat "$annonce")
bundle=$images/albertos-$1-$version.raucb
"$racine/scripts/bundle.sh" verifier "$bundle" >/dev/null 2>&1 ||
    { echo "Signature refusée : $bundle" >&2; exit 1; }
archive=$images/albertos-$1-$version.img.zip
if [ ! -f "$archive" ] || [ "$image" -nt "$archive" ]; then
    echo "Compression de l'image…" >&2
    rm -f "$archive"
    zip -q -j "$archive" "$image"
fi
echo "Version $version prête dans $images"
