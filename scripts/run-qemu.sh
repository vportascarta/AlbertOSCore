#!/bin/sh
# Démarre l'image x86_64 dans QEMU, avec un pointeur absolu pour simuler le tactile.
#   SSH : ssh -p 2222 root@localhost    Administration : http://localhost:8081
# ALBERTOS_ECRAN=none pour aucune fenêtre ; « gtk » imposerait 640×480 à la machine.
# ALBERTOS_LARGEUR et ALBERTOS_HAUTEUR changent la taille de l'écran. SDL_VIDEODRIVER=wayland si
# la fenêtre est minuscule sur un écran agrandi.
# Le disque de travail est gardé d'une fois à l'autre ; --neuf repart de l'image.
set -eu
racine=$(cd "$(dirname "$0")/.." && pwd)
images=$racine/output/x86_64/images
disque=$racine/output/qemu.img
vars=$racine/output/qemu-vars.fd
if [ "${1:-}" = --neuf ]; then rm -f "$disque" "$vars"; shift; fi
if [ ! -f "$disque" ]; then
    cp --sparse=always "$images/albertos-x86_64.img" "$disque"
    truncate -s 4G "$disque"
fi
[ -f "$vars" ] || cp /usr/share/OVMF/OVMF_VARS_4M.fd "$vars"
exec qemu-system-x86_64 -enable-kvm -machine q35 -cpu host -smp 2 -m 2G \
    -drive if=pflash,format=raw,readonly=on,file=/usr/share/OVMF/OVMF_CODE_4M.fd \
    -drive if=pflash,format=raw,file="$vars" \
    -drive if=virtio,format=raw,file="$disque" \
    -display "${ALBERTOS_ECRAN:-sdl}" -device virtio-vga,xres="${ALBERTOS_LARGEUR:-1280}",yres="${ALBERTOS_HAUTEUR:-720}" -device virtio-tablet-pci -device virtio-keyboard-pci \
    -device i6300esb \
    -netdev user,id=net,hostfwd=tcp:127.0.0.1:2222-:22,hostfwd=tcp:127.0.0.1:8081-:8080 \
    -device virtio-net-pci,netdev=net "$@"
