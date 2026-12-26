#!/bin/sh
set -eu
mkdir -p "$TARGET_DIR/etc/systemd/system/local-fs.target.wants"
ln -sf /etc/systemd/system/efi.mount "$TARGET_DIR/etc/systemd/system/local-fs.target.wants/efi.mount"
cp "$(dirname "$0")/grub.cfg" "$BINARIES_DIR/efi-part/EFI/BOOT/grub.cfg"
# Pour un appareil déjà installé, voir albertos-chargeur.
install -D -m 0644 "$(dirname "$0")/grub.cfg" "$TARGET_DIR/usr/share/albertos/grub.cfg"

# Options du noyau, lues par grub.cfg : elles suivent ainsi chaque version.
mkdir -p "$TARGET_DIR/boot"
printf '# GRUB Environment Block\noptions=%s\n' \
    "console=tty1 console=ttyS0,115200 quiet panic=10 vt.global_cursor_default=0" > "$TARGET_DIR/boot/grubenv"
manque=$((1024 - $(wc -c < "$TARGET_DIR/boot/grubenv")))
head -c "$manque" /dev/zero | tr '\0' '#' >> "$TARGET_DIR/boot/grubenv"

# Correctifs des processeurs, que le noyau lit avant tout le reste dans une archive cpio
# non compressée (Documentation/arch/x86/microcode.rst).
microcode=$BUILD_DIR/microcode
rm -rf "$microcode" "$TARGET_DIR/lib/firmware/amd-ucode"
mkdir -p "$microcode/kernel/x86/microcode"
cat "$BINARIES_DIR"/intel-ucode/* > "$microcode/kernel/x86/microcode/GenuineIntel.bin"
cat "$BINARIES_DIR"/amd-ucode/microcode_amd*.bin > "$microcode/kernel/x86/microcode/AuthenticAMD.bin"
# Règles radio de chaque pays : le noyau les cherche une seule fois, avant de monter la
# racine. Il les trouve ici, dans la même archive.
mkdir -p "$microcode/lib/firmware"
cp "$TARGET_DIR/lib/firmware/regulatory.db" "$TARGET_DIR/lib/firmware/regulatory.db.p7s" "$microcode/lib/firmware/"
(cd "$microcode" && find kernel lib | LC_ALL=C sort | cpio --quiet -o -H newc -R 0:0) > "$TARGET_DIR/boot/microcode.img"

# Les modules de GRUB ne servent pas à l'appareil démarré.
rm -rf "$TARGET_DIR/lib/grub" "$TARGET_DIR/usr/lib/grub"
