#!/bin/sh
# Construit l'image et le bundle de mise à jour : scripts/build.sh x86_64
#
#   ALBERTOS_KEYS     dossier de la clé de signature (~/.config/albertos/ota)
#   ALBERTOS_SSH_KEY  clé publique autorisée sur l'appareil, facultative
#   ALBERTOS_UPDATE_URL  adresse des versions déjà réglée sur un appareil neuf, et que
#                     l'on peut changer ; sinon, celle de ~/.config/albertos/update-url
#   ALBERTOS_VERSION  version inscrite dans l'image, pour un essai ; sinon, celle de
#                     Cargo.toml, la même que l'application
#
# D'autres arguments sont passés à make : scripts/build.sh x86_64 menuconfig
set -eu
cible=${1:?usage : scripts/build.sh x86_64 [cibles make]}
shift
racine=$(cd "$(dirname "$0")/.." && pwd)
cles=${ALBERTOS_KEYS:-$HOME/.config/albertos/ota}
version=${ALBERTOS_VERSION:-$(sed -n 's/^version = "\(.*\)"$/\1/p' "$racine/Cargo.toml" | head -n 1)}
# Les versions se comparent : un appareil n'accepte que d'avancer.
echo "$version" | grep -qE '^[0-9]+\.[0-9]+\.[0-9]+(-beta\.[0-9]+)?$' || { echo "Version invalide : $version (attendu : 1.4.2 ou 1.4.2-beta.1)" >&2; exit 1; }
adresse=${ALBERTOS_UPDATE_URL-$(cat "$HOME/.config/albertos/update-url" 2>/dev/null || true)}
# Le même filtre que l'appareil, qui refuserait l'adresse au démarrage.
[ -z "$adresse" ] || printf '%s' "$adresse" | tr '\n' ' ' | grep -qE '^https?://[A-Za-z0-9:/._~%-]+$' ||
    { echo "Adresse des versions invalide : $adresse" >&2; exit 1; }
echo "Adresse des versions : ${adresse:-aucune}"
construction="$(date '+%Y-%m-%d %H:%M') ($(git -C "$racine" rev-parse --short HEAD))"
sortie=$racine/output/$cible
[ -f "$racine/buildroot/Makefile" ] || git -C "$racine" submodule update --init
[ -f "$cles/ca.cert.pem" ] || { echo "Clé absente : lance scripts/gen-keys.sh" >&2; exit 1; }
# Téléchargements et compilations gardés hors de $sortie : on peut l'effacer sans les perdre.
mkdir -p "$sortie" "$racine/output/dl" "$racine/output/ccache"
docker build -q -t albertos-build "$racine/scripts/docker" >/dev/null

options=
[ -t 0 ] && options=-it
if [ -n "${ALBERTOS_SSH_KEY:-}" ]; then
    options="$options -v $(realpath "$ALBERTOS_SSH_KEY"):/ssh.pub:ro -e ALBERTOS_SSH_KEY=/ssh.pub"
fi
# Buildroot écrit des chemins absolus partout dans $sortie. Le conteneur voit donc toujours
# le projet là où il a été construit la première fois : déplacer le dossier ne coûte rien.
dedans=$(sed -n 's/^export BR2_EXTERNAL_ALBERTOS_PATH = \(.*\)\/br2-external$/\1/p' "$sortie/.br2-external.mk" 2>/dev/null | head -n 1)
dedans=${dedans:-$racine}
construire() {
    # shellcheck disable=SC2086
    docker run --rm $options --user "$(id -u):$(id -g)" \
        -v "$racine:$dedans" -v "$cles:/cles:ro" \
        -e ALBERTOS_KEYS=/cles -e ALBERTOS_IMAGE_VERSION="$version" -e ALBERTOS_IMAGE_BUILD="$construction" -e ALBERTOS_UPDATE_URL="$adresse" -e BR2_DL_DIR="$dedans/output/dl" \
        -e BR2_CCACHE_DIR="$dedans/output/ccache" \
        albertos-build make -C "$dedans/buildroot" O="$dedans/output/$cible" \
        BR2_EXTERNAL="$dedans/br2-external" "$@"
}
construire "albertos_${cible}_defconfig"
# Buildroot ignore sans rien dire une option dont une dépendance manque.
grep -E '^BR2_[A-Za-z0-9_]+=y$' "$racine/br2-external/configs/albertos_${cible}_defconfig" |
    while read -r option; do
        grep -qx "$option" "$sortie/.config" || { echo "Option ignorée : $option" >&2; exit 1; }
    done
# Une source locale n'est pas surveillée par Buildroot : la relire à chaque fois.
if [ $# -eq 0 ]; then
    [ ! -d "$sortie/build/albertos-local" ] || set -- albertos-rebuild
    [ ! -d "$sortie/build/albertos-engines-local" ] || set -- "$@" albertos-engines-rebuild
    set -- "$@" all
fi
construire "$@"
