#!/bin/sh
# Crée la clé qui signe les mises à jour, hors du dépôt. Sauvegarde-la : sans
# elle, les appareils installés ne peuvent plus être mis à jour.
set -eu
dossier=${ALBERTOS_KEYS:-$HOME/.config/albertos/ota}
if [ -e "$dossier/ota.key.pem" ]; then
    echo "Une clé existe déjà dans $dossier : rien n'est changé." >&2
    exit 1
fi
mkdir -p "$dossier"
chmod 700 "$dossier"
umask 077
openssl req -x509 -newkey rsa:4096 -nodes -sha256 -days 7300 -subj "/CN=AlbertOS OTA" \
    -addext "keyUsage=critical,digitalSignature" -addext "basicConstraints=critical,CA:TRUE" \
    -keyout "$dossier/ota.key.pem" -out "$dossier/ota.cert.pem"
echo "Clé créée dans $dossier. Fais-en une copie de sauvegarde."
