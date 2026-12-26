#!/bin/sh
# Clés qui signent les mises à jour, hors du dépôt.
#
#   scripts/gen-keys.sh             crée l'autorité et une première clé de signature
#   scripts/gen-keys.sh renouveler  révoque la clé actuelle et en crée une autre
#   scripts/gen-keys.sh modules     crée la clé qui signe les modules du magasin
#   scripts/gen-keys.sh renouveler-modules   révoque celle-ci et en crée une autre
#   scripts/gen-keys.sh verifier    montre les clés, et lesquelles sont révoquées
#
# L'autorité (ca.key.pem) ne sert qu'à créer et révoquer des clés. Elle est protégée
# par un mot de passe : garde-la avec sa sauvegarde, loin de la machine qui construit.
# La clé de signature (ota.key.pem) sert à chaque construction. Volée, elle se révoque :
# « renouveler », puis publie une version. Les appareils qui l'installent refusent
# ensuite tout ce que l'ancienne clé a signé.
# La clé des modules (modules.key.pem) vient de la même autorité, mais son certificat a un
# usage à part : RAUC le refuse. Volée, elle ne peut pas signer un système.
set -eu
umask 077
dossier=${ALBERTOS_KEYS:-$HOME/.config/albertos/ota}
jours=7300
# Le même que FOR_MODULES dans crates/app/src/signature.rs.
usage_modules=2.25.207615764452607856608645466808154676648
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
[modules]
basicConstraints = critical,CA:FALSE
keyUsage = critical,digitalSignature
extendedKeyUsage = critical,$usage_modules
FIN
}
liste() {
    # shellcheck disable=SC2046
    openssl ca -config "$dossier/ca.conf" -cert "$dossier/ca.cert.pem" -keyfile "$dossier/ca.key.pem" \
        $(passe -passin) -gencrl -out "$dossier/crl.pem"
}
delivrer() { # NOM, extensions, nom commun, type de clé
    openssl req -newkey "$4" -nodes -sha256 -subj "/CN=$3 $(date +%Y-%m-%d)" \
        -keyout "$dossier/$1.key.pem" -out "$dossier/demande.pem"
    # shellcheck disable=SC2046
    openssl ca -config "$dossier/ca.conf" -cert "$dossier/ca.cert.pem" -keyfile "$dossier/ca.key.pem" \
        $(passe -passin) -batch -notext -days "$jours" -extensions "$2" \
        -in "$dossier/demande.pem" -out "$dossier/$1.cert.pem"
    rm "$dossier/demande.pem"
}
delivrer_ota() { delivrer ota signature AlbertOS rsa:4096; }
delivrer_modules() { delivrer modules modules "AlbertOS, modules" ed25519; }
exiger_autorite() {
    [ -f "$dossier/ca.key.pem" ] || { echo "Il faut l'autorité : remets ca.key.pem dans $dossier." >&2; exit 1; }
}
revoquer() {
    # shellcheck disable=SC2046
    openssl ca -config "$dossier/ca.conf" -cert "$dossier/ca.cert.pem" -keyfile "$dossier/ca.key.pem" \
        $(passe -passin) -revoke "$dossier/$1.cert.pem" -crl_reason keyCompromise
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
        delivrer_ota
        liste
        echo "Clés créées dans $dossier. Sauvegarde ce dossier, puis range ca.key.pem ailleurs."
        ;;
    renouveler)
        exiger_autorite
        reglages
        revoquer ota
        delivrer_ota
        liste
        echo "Ancienne clé révoquée. Construis et publie une version : c'est elle qui prévient les appareils."
        ;;
    modules)
        [ ! -e "$dossier/modules.key.pem" ] || { echo "La clé des modules existe déjà dans $dossier : rien n'est changé." >&2; exit 1; }
        exiger_autorite
        reglages
        delivrer_modules
        echo "Clé des modules créée dans $dossier. Range de nouveau ca.key.pem ailleurs, et refais la sauvegarde."
        ;;
    renouveler-modules)
        exiger_autorite
        reglages
        revoquer modules
        delivrer_modules
        liste
        echo "Ancienne clé des modules révoquée. Construis et publie une version, puis publie de nouveau les modules."
        ;;
    verifier)
        for nom in ota modules; do
            [ ! -e "$dossier/$nom.cert.pem" ] || openssl x509 -in "$dossier/$nom.cert.pem" -noout -subject -serial -enddate
        done
        openssl crl -in "$dossier/crl.pem" -noout -text | sed -n '/Revoked/,/Signature/p;/No Revoked/p'
        ;;
    *) echo "usage : gen-keys.sh [creer|renouveler|modules|renouveler-modules|verifier]" >&2; exit 1 ;;
esac
