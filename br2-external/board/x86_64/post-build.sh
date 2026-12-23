#!/bin/sh
set -eu
mkdir -p "$TARGET_DIR/etc/systemd/system/local-fs.target.wants"
ln -sf /etc/systemd/system/efi.mount "$TARGET_DIR/etc/systemd/system/local-fs.target.wants/efi.mount"
cp "$(dirname "$0")/grub.cfg" "$BINARIES_DIR/efi-part/EFI/BOOT/grub.cfg"
# Les modules de GRUB ne servent pas à l'appareil démarré.
rm -rf "$TARGET_DIR/lib/grub" "$TARGET_DIR/usr/lib/grub"
