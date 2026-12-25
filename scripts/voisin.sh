# À lire avec « . » : trouve les deux autres dépôts d'AlbertOS, à côté de celui-ci.
# Se lit depuis la racine du dépôt, ou avec « racine ». ALBERTOS_SITE et ALBERTOS_MODULES les désignent s'ils sont ailleurs.
voisins=$(cd "${racine:-$PWD}/.." && pwd)
site=${ALBERTOS_SITE:-$voisins/AlbertOSWebsite}
modules=${ALBERTOS_MODULES:-$voisins/AlbertOSModules}
exiger() { # dossier
    [ -d "$1/.git" ] || [ -f "$1/.git" ] || { echo "Dépôt introuvable : $1 (voir scripts/voisin.sh)" >&2; exit 1; }
}
