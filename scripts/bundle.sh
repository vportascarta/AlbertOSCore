#!/bin/sh
# Vérifie ou resigne une mise à jour, comme le ferait un appareil.
#
#   scripts/bundle.sh verifier FICHIER.raucb
#       avec l'autorité et les révocations de ALBERTOS_KEYS
#   scripts/bundle.sh resigner FICHIER.raucb DOSSIER SORTIE.raucb
#       signe le même contenu avec la clé de DOSSIER, pour passer d'une autorité à
#       l'autre (docs/core.md, « Changer d'autorité »)
set -eu
usage() { sed -n 's/^#   //p' "$0" >&2; exit 1; }
[ $# -ge 2 ] || usage
racine=$(cd "$(dirname "$0")/.." && pwd)
cles=${ALBERTOS_KEYS:-$HOME/.config/albertos/ota}
rauc=${RAUC:-$racine/output/x86_64/host/bin/rauc}
[ -x "$rauc" ] || { echo "rauc absent : construis d'abord une image, ou indique RAUC=/chemin/rauc" >&2; exit 1; }
[ -f "$2" ] || { echo "Fichier absent : $2" >&2; exit 1; }
essai=$(mktemp -d)
trap 'rm -rf "$essai"' EXIT
# Les mêmes exigences que l'appareil : autorité, révocations, usage de la clé.
reglages() { # dossier de clés, nom
    cat "$1/ca.cert.pem" "$1/crl.pem" > "$essai/$2.pem"
    cat > "$essai/$2.conf" <<FIN
[system]
compatible=$(basename "$bundle" | sed 's/^\(albertos-[a-z0-9_]*\)-.*/\1/')
bootloader=noop
[keyring]
path=$essai/$2.pem
check-crl=true
check-purpose=codesign
use-bundle-signing-time=true
FIN
}
bundle=$2
case $1 in
    verifier)
        reglages "$cles" ici
        "$rauc" --conf="$essai/ici.conf" info "$bundle"
        ;;
    resigner)
        [ $# -eq 4 ] || usage
        [ ! -e "$4" ] || { echo "$4 existe déjà." >&2; exit 1; }
        reglages "$cles" ici
        reglages "$3" autre
        "$rauc" --conf="$essai/ici.conf" resign --signing-keyring="$essai/autre.pem" \
            --cert="$3/ota.cert.pem" --key="$3/ota.key.pem" "$bundle" "$4"
        "$rauc" --conf="$essai/autre.conf" info "$4" >/dev/null
        echo "Signé avec la clé de $3 : $4"
        ;;
    *) usage ;;
esac
