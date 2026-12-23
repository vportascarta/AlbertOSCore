#!/bin/sh
# Prépare la racine : certificat, version, points de montage et services.
set -eu
certificat=${ALBERTOS_KEYS:?}/ota.cert.pem
[ -f "$certificat" ] || { echo "Certificat absent : lance scripts/gen-keys.sh" >&2; exit 1; }
install -D -m 0644 "$certificat" "$TARGET_DIR/etc/rauc/ota.pem"
echo "${ALBERTOS_IMAGE_VERSION:?}" > "$TARGET_DIR/etc/albertos-version"
echo "${ALBERTOS_IMAGE_BUILD:?}" > "$TARGET_DIR/etc/albertos-build"
mkdir -p "$TARGET_DIR/data" "$TARGET_DIR/efi"

# Clés SSH sur /data : elles survivent aux mises à jour.
rm -rf "$TARGET_DIR/etc/dropbear" "$TARGET_DIR/root/.ssh"
ln -s /data/ssh "$TARGET_DIR/etc/dropbear"
ln -s /data/ssh "$TARGET_DIR/root/.ssh"
# Par clé seulement.
mkdir -p "$TARGET_DIR/etc/default"
echo 'DROPBEAR_ARGS="-s -g"' > "$TARGET_DIR/etc/default/dropbear"
mkdir -p "$TARGET_DIR/etc/systemd/system/dropbear.service.d"
printf '[Unit]\nRequiresMountsFor=/data\n' > "$TARGET_DIR/etc/systemd/system/dropbear.service.d/data.conf"

for unite in albertos-health.timer albertos-update.timer; do
    mkdir -p "$TARGET_DIR/etc/systemd/system/timers.target.wants"
    ln -sf "/etc/systemd/system/$unite" "$TARGET_DIR/etc/systemd/system/timers.target.wants/$unite"
done
mkdir -p "$TARGET_DIR/etc/systemd/system/paths.target.wants"
ln -sf /etc/systemd/system/albertos-request.path "$TARGET_DIR/etc/systemd/system/paths.target.wants/albertos-request.path"
