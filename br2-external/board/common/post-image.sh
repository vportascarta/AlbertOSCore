#!/bin/sh
# Assemble l'image de disque et le bundle de mise à jour signé.
set -eu
cible=$2
carte=$(dirname "$0")/../$cible
cd "$BINARIES_DIR"

# Bloc d'environnement GRUB : 1024 octets exactement, complétés par « # ».
printf '# GRUB Environment Block\nORDER=A B\nA_OK=1\nA_TRY=0\nB_OK=0\nB_TRY=0\n' > grubenv
manque=$((1024 - $(wc -c < grubenv)))
head -c "$manque" /dev/zero | tr '\0' '#' >> grubenv

rm -rf "$BUILD_DIR/genimage.tmp" "$BUILD_DIR/genimage.root"
mkdir -p "$BUILD_DIR/genimage.root"
genimage --rootpath "$BUILD_DIR/genimage.root" --tmppath "$BUILD_DIR/genimage.tmp" \
    --inputpath "$BINARIES_DIR" --outputpath "$BINARIES_DIR" --config "$carte/genimage.cfg"

bundle=$BUILD_DIR/bundle
rm -rf "$bundle"
mkdir -p "$bundle"
ln "$BINARIES_DIR/rootfs.squashfs" "$bundle/rootfs.img"
cat > "$bundle/manifest.raucm" <<FIN
[update]
compatible=albertos-$cible
version=$ALBERTOS_IMAGE_VERSION

[bundle]
format=verity

[image.rootfs]
filename=rootfs.img
FIN
rm -f albertos-"$cible"-*.raucb
"$HOST_DIR/bin/rauc" bundle --cert="$ALBERTOS_KEYS/ota.cert.pem" --key="$ALBERTOS_KEYS/ota.key.pem" \
    "$bundle" "albertos-$cible-$ALBERTOS_IMAGE_VERSION.raucb"
echo "$ALBERTOS_IMAGE_VERSION" > "albertos-$cible.version"
