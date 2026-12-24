#!/bin/sh
# Clés qui signent les mises à jour, hors du dépôt.
#
#   scripts/gen-keys.sh             crée l'autorité et une première clé de signature
#   scripts/gen-keys.sh renouveler  révoque la clé actuelle et en crée une autre
#   scripts/gen-keys.sh verifier    montre les clés, et lesquelles sont révoquées
#
# L'autorité (ca.key.pem) ne sert qu'à créer et révoquer des clés. Elle est protégée
# par un mot de passe : garde-la avec sa sauvegarde, loin de la machine qui construit.
# La clé de signature (ota.key.pem) sert à chaque construction. Volée, elle se révoque :
# « renouveler », puis publie une version. Les appareils qui l'installent refusent
# ensuite tout ce que l'ancienne clé a signé.
set -eu
umask 077
dossier=${ALBERTOS_KEYS:-$HOME/.config/albertos/ota}
jours=7300
passe() { # -passin ou -passout, pour ne rien demander dans un essai automatique
    [ -z "${ALBERTOS_CA_PASS:-}" ] || echo "$1 env:ALBERTOS_CA_PASS"
}
reglages() {
    cat > "$dossier/ca.conf" <<FIN
[ca]
default_ca = albertos
[albertos]
database = $dossier/index.txt
serial = $dossier/serial
crlnumber = $dossier/crlnumber
new_certs_dir = $dossier/delivrees
default_md = sha256
default_crl_days = $jours
unique_subject = no
policy = libre
[libre]
commonName = supplied
[signature]
basicConstraints = critical,CA:FALSE
keyUsage = critical,digitalSignature
extendedKeyUsage = codeSigning
FIN
}
liste() {
    # shellcheck disable=SC2046
    openssl ca -config "$dossier/ca.conf" -cert "$dossier/ca.cert.pem" -keyfile "$dossier/ca.key.pem" \
        $(passe -passin) -gencrl -out "$dossier/crl.pem"
}
delivrer() {
    openssl req -newkey rsa:4096 -nodes -sha256 -subj "/CN=AlbertOS $(date +%Y-%m-%d)" \
        -keyout "$dossier/ota.key.pem" -out "$dossier/demande.pem"
    # shellcheck disable=SC2046
    openssl ca -config "$dossier/ca.conf" -cert "$dossier/ca.cert.pem" -keyfile "$dossier/ca.key.pem" \
        $(passe -passin) -batch -notext -days "$jours" -extensions signature \
        -in "$dossier/demande.pem" -out "$dossier/ota.cert.pem"
    rm "$dossier/demande.pem"
}

case ${1:-creer} in
    creer)
        if [ -e "$dossier/ca.key.pem" ] || [ -e "$dossier/ota.key.pem" ]; then
            echo "Des clés existent déjà dans $dossier : rien n'est changé." >&2
            exit 1
        fi
        mkdir -p "$dossier/delivrees"
        chmod 700 "$dossier"
        : > "$dossier/index.txt"
        echo 1000 > "$dossier/serial"
        echo 1000 > "$dossier/crlnumber"
        reglages
        echo "Choisis un mot de passe pour l'autorité ; il sera demandé à chaque renouvellement."
        # shellcheck disable=SC2046
        openssl genrsa -aes256 $(passe -passout) -out "$dossier/ca.key.pem" 4096
        # shellcheck disable=SC2046
        openssl req -utf8 -x509 -new -key "$dossier/ca.key.pem" $(passe -passin) -sha256 -days "$jours" \
            -subj "/CN=AlbertOS, autorité" -addext "keyUsage=critical,keyCertSign,cRLSign" \
            -addext "basicConstraints=critical,CA:TRUE" -out "$dossier/ca.cert.pem"
        delivrer
        liste
        echo "Clés créées dans $dossier. Sauvegarde ce dossier, puis range ca.key.pem ailleurs."
        ;;
    renouveler)
        [ -f "$dossier/ca.key.pem" ] || { echo "Il faut l'autorité : remets ca.key.pem dans $dossier." >&2; exit 1; }
        reglages
        # shellcheck disable=SC2046
        openssl ca -config "$dossier/ca.conf" -cert "$dossier/ca.cert.pem" -keyfile "$dossier/ca.key.pem" \
            $(passe -passin) -revoke "$dossier/ota.cert.pem" -crl_reason keyCompromise
        delivrer
        liste
        echo "Ancienne clé révoquée. Construis et publie une version : c'est elle qui prévient les appareils."
        ;;
    verifier)
        openssl x509 -in "$dossier/ota.cert.pem" -noout -subject -serial -enddate
        openssl crl -in "$dossier/crl.pem" -noout -text | sed -n '/Revoked/,/Signature/p;/No Revoked/p'
        ;;
    *) echo "usage : gen-keys.sh [creer|renouveler|verifier]" >&2; exit 1 ;;
esac
