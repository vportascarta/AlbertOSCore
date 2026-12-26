#!/bin/sh
# Essaie l'ordre des versions du service de l'appareil, avec le BusyBox de ce poste s'il y
# en a un : scripts/essayer-versions.sh
set -eu
service=$(dirname "$0")/../br2-external/board/common/overlay/usr/bin/albertos-system
[ "${1:-}" = dedans ] || {
    sh "$0" dedans
    ! command -v busybox >/dev/null || busybox sh "$0" dedans busybox
    exit
}
[ "${2:-}" != busybox ] || awk() { busybox awk "$@"; }
eval "$(sed -n '/^devance() {/,/^}/p' "$service")"
ancienne=
# De la plus ancienne à la plus récente.
for version in 0.9.0 0.9.10 0.10.0-beta.1 0.10.0-beta.2 0.10.0-beta.10 0.10.0-rc.1 0.10.0 0.10.1-beta.1 0.10.1 1.0.0; do
    if devance "$version" "$version"; then echo "ÉCHEC : $version devance elle-même" >&2; exit 1; fi
    if [ -n "$ancienne" ]; then
        devance "$version" "$ancienne" || { echo "ÉCHEC : $version ne devance pas $ancienne" >&2; exit 1; }
        if devance "$ancienne" "$version"; then echo "ÉCHEC : $ancienne devance $version" >&2; exit 1; fi
    fi
    ancienne=$version
done
echo "Ordre des versions correct${2:+ ($2)}"
