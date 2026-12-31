#!/bin/sh
# Prépare la racine : certificat, version, points de montage et services.
set -eu
cles=${ALBERTOS_KEYS:?}
[ -f "$cles/ca.cert.pem" ] || { echo "Autorité absente : lance scripts/gen-keys.sh" >&2; exit 1; }
# L'autorité qui signe les clés, et la liste de celles qu'elle a révoquées.
mkdir -p "$TARGET_DIR/etc/rauc"
cat "$cles/ca.cert.pem" "$cles/crl.pem" > "$TARGET_DIR/etc/rauc/ota.pem"
# RAUC refusera toute version antérieure à celle-ci.
sed -i '/^min-bundle-version=/d' "$TARGET_DIR/etc/rauc/system.conf"
sed -i "s/^\\[system\\]$/&\\nmin-bundle-version=${ALBERTOS_IMAGE_VERSION:?}/" "$TARGET_DIR/etc/rauc/system.conf"
echo "${ALBERTOS_IMAGE_VERSION:?}" > "$TARGET_DIR/etc/albertos-version"
echo "${ALBERTOS_IMAGE_BUILD:?}" > "$TARGET_DIR/etc/albertos-build"
mkdir -p "$TARGET_DIR/data" "$TARGET_DIR/efi"

# Buildroot range les fuseaux derrière des liens vers posix/, que jiff ne suit pas : la
# liste serait vide et aucun fuseau ne pourrait être choisi.
fuseaux=$TARGET_DIR/usr/share/zoneinfo
for lien in "$fuseaux"/*; do
    [ -L "$lien" ] || continue
    vrai=$(readlink -f "$lien")
    rm "$lien"
    mv "$vrai" "$lien"
done
[ -f "$fuseaux/America/Toronto" ] && [ ! -L "$fuseaux/America" ]

# Clés SSH sur /data : elles survivent aux mises à jour.
rm -rf "$TARGET_DIR/etc/dropbear" "$TARGET_DIR/root/.ssh"
ln -s /data/ssh "$TARGET_DIR/etc/dropbear"
ln -s /data/ssh "$TARGET_DIR/root/.ssh"
# systemd voudrait en faire un dossier, et le signale en erreur à chaque démarrage.
sed -i '\|[[:space:]]/root/\.ssh|d' "$TARGET_DIR/usr/lib/tmpfiles.d/provision.conf"
# Par clé seulement.
mkdir -p "$TARGET_DIR/etc/default"
echo 'DROPBEAR_ARGS="-s -g"' > "$TARGET_DIR/etc/default/dropbear"

# Données d'un appareil neuf, copiées au premier démarrage et après un retour à l'usine.
# Aucun module : une mise à jour ne les remplacerait pas. Chacun installe les siens.
modele=$TARGET_DIR/usr/share/albertos/data
rm -rf "$modele"
mkdir -p "$modele/albertos" "$modele/ssh"
cp "$(dirname "$0")/config.toml" "$modele/albertos/"
if [ -n "${ALBERTOS_UPDATE_URL:-}" ]; then
    printf '\n[update]\nurl = "%s"\n' "$ALBERTOS_UPDATE_URL" >> "$modele/albertos/config.toml"
fi
if [ -n "${ALBERTOS_SSH_KEY:-}" ]; then
    # Image d'essai : SSH est ouvert dès le départ.
    cp "$ALBERTOS_SSH_KEY" "$modele/ssh/authorized_keys"
    : > "$modele/ssh/enabled"
fi

activer() { # cible unité...
    mkdir -p "$TARGET_DIR/etc/systemd/system/$1.wants"
    ln -sf "/etc/systemd/system/$3" "$TARGET_DIR/etc/systemd/system/$1.wants/$2"
}
activer timers.target albertos-health.timer albertos-health.timer
activer local-fs.target albertos-data.service albertos-data.service
activer multi-user.target albertos-partage.service albertos-partage.service
activer sysinit.target albertos-firewall.service albertos-firewall.service
for demande in check install restart shutdown nightly wifi-scan wifi-join clock hostname hostname-status share share-status media-delete ssh ssh-status screen brightness reset; do
    activer paths.target "albertos-request@$demande.path" albertos-request@.path
done
# albertos-data crée la partition ; systemd ne doit pas le faire de son côté.
ln -sf /dev/null "$TARGET_DIR/etc/systemd/system/systemd-repart.service"
# Demandé par console=ttyS0, qui ne sert qu'à lire le démarrage dans QEMU. Sans port série,
# il échoue toutes les 10 secondes ; et root n'a pas de mot de passe pour s'y connecter.
ln -sf /dev/null "$TARGET_DIR/etc/systemd/system/serial-getty@.service"
# Vient avec cryptsetup et ne sert qu'à LVM.
ln -sf /dev/null "$TARGET_DIR/etc/systemd/system/blk-availability.service"
# Signe des rapports, ce qui ne sert pas ici ; sa condition échoue à chaque démarrage.
ln -sf /dev/null "$TARGET_DIR/etc/systemd/system/systemd-report-sign-tpm2.socket"
# De Samba, seul le serveur de fichiers sert, par notre propre unité.
for unite in smb nmb winbind samba samba-bgqd ctdb; do
    rm -f "$TARGET_DIR/usr/lib/systemd/system/$unite.service" "$TARGET_DIR"/etc/systemd/system/*.wants/$unite.service
done
# BlueALSA jouerait lui-même le téléphone ; ici, c'est le mélangeur qui le fait.
ln -sf /dev/null "$TARGET_DIR/etc/systemd/system/bluealsa-aplay.service"
rm -f "$TARGET_DIR"/usr/sbin/nmbd "$TARGET_DIR"/usr/sbin/winbindd "$TARGET_DIR"/usr/lib/tmpfiles.d/samba.conf
# Reste d'une construction précédente.
rm -f "$TARGET_DIR/etc/systemd/system/paths.target.wants/albertos-request.path" \
    "$TARGET_DIR/etc/systemd/system/timers.target.wants/albertos-update.timer" \
    "$TARGET_DIR"/etc/systemd/system/albertos-update.* "$TARGET_DIR"/etc/systemd/system/albertos-request.* \
    "$TARGET_DIR/usr/bin/albertos-update" "$TARGET_DIR/usr/lib/repart.d/50-data.conf"
rm -rf "$TARGET_DIR/etc/systemd/system/systemd-repart.service.d"
