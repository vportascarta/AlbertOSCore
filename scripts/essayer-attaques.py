#!/usr/bin/env python3
"""Attaque dans QEMU l'image d'essai, comme le ferait une page, un programme détourné ou une clé USB.

    ALBERTOS_SSH_KEY=cle.pub scripts/build.sh x86_64
    scripts/essayer-attaques.py CLE_PRIVEE

1. Du réseau : l'administration sans session, un autre site, des chemins et des tailles piégés.
2. D'un programme détourné, sous le compte de l'interface, du décodeur ou des moteurs : rien de
   ce qui est à root ne se lit, rien de déposé ne se lance, et SSH ne s'ouvre pas.
3. D'une clé USB : une clé SSH valable s'ouvre d'un toucher, une ligne piégée ne passe pas.
4. Et ce qui protège n'empêche rien : un morceau du dossier partagé se lit encore.

L'image doit laisser entrer CLE_PRIVEE : elle sert à l'essai, jamais à une publication.
"""
import base64
import http.client
import importlib.util
import json
import pathlib
import socket
import ssl
import subprocess
import sys
import tempfile
import time
import wave

ICI = pathlib.Path(__file__).resolve().parent
sys.dont_write_bytecode = True
modele = importlib.util.spec_from_file_location("image", ICI / "essayer-image.py")
image = importlib.util.module_from_spec(modele)
modele.loader.exec_module(image)
RATES = []


def juger(bon, quoi):
    image.dire(f"{'   ' if bon else 'RATÉ'} {quoi}")
    if not bon:
        RATES.append(quoi)


class Appareil(image.Appareil):
    def lancer(self):
        self.ssh = getattr(self, "ssh", None) or image.port_libre()
        self.materiel = ("-netdev", f"user,id=s,net=10.8.0.0/24,hostfwd=tcp:127.0.0.1:{self.ssh}-:22", "-device", "virtio-net-pci,netdev=s",
                         "-device", "qemu-xhci,id=xhci")
        super().lancer()

    def root(self, commande, entree=None):
        fait = subprocess.run(["ssh", "-i", sys.argv[1], "-p", str(self.ssh), "-o", "StrictHostKeyChecking=no", "-o", "UserKnownHostsFile=/dev/null",
                               "-o", "LogLevel=ERROR", "-o", "ConnectTimeout=5", "root@127.0.0.1", commande], input=entree, capture_output=True, text=True, timeout=40)
        return fait.returncode, (fait.stdout + fait.stderr).strip()

    def comme(self, compte, commande):
        """Sous ce compte, dans ce que voit l'interface."""
        # L'image n'a pas `nsenter` : la racine du programme donne les mêmes montages.
        dedans = "chroot /proc/$(pidof -s albertos)/root " if compte == "albertos" else ""
        return self.root(f"{dedans}su -s /bin/sh {compte} -c '{commande}'")


def demander(port, methode, chemin, corps=None, entetes=None):
    contexte = ssl.create_default_context()
    contexte.check_hostname, contexte.verify_mode = False, ssl.CERT_NONE
    lien = http.client.HTTPSConnection("127.0.0.1", port, timeout=10, context=contexte)
    try:
        lien.request(methode, chemin, corps, {"Content-Type": "application/json"} | (entetes or {}))
        reponse = lien.getresponse()
        return reponse.status, reponse.read(4096)
    except (OSError, http.client.HTTPException) as erreur:
        return 0, str(erreur).encode()
    finally:
        lien.close()


def du_reseau(m):
    image.dire("Du réseau")
    for methode, chemin in [("GET", c) for c in ("/api/config", "/api/people", "/api/journal", "/api/conversations", "/api/credentials", "/api/memory",
                                                "/api/hardware", "/api/modules", "/api/device")] + [
                                ("PUT", "/api/config"), ("POST", "/api/people"), ("DELETE", "/api/journal"), ("POST", "/api/device/restart")]:
        etat, _ = demander(m.port, methode, chemin, "{}" if methode != "GET" else None)
        juger(etat in (400, 401, 403, 404, 405, 415, 422), f"{methode} {chemin} sans session : {etat}")
    for chemin in ("/../../etc/passwd", "/%2e%2e/%2e%2e/etc/shadow", "//etc/passwd", "/vendor/../../../data/albertos/config.toml", "/api/../data/albertos/identity.json"):
        etat, texte = demander(m.port, "GET", chemin)
        juger(b"root:" not in texte and b"code =" not in texte and b"private" not in texte.lower(), f"GET {chemin} : {etat}")
    cookie = next(c for c in next(h for h in m.web.handlers if hasattr(h, "cookiejar")).cookiejar)
    session = {"Cookie": f"{cookie.name}={cookie.value}"}
    etat, _ = demander(m.port, "PUT", "/api/config", "{}", session | {"Origin": "https://ailleurs.exemple", "Sec-Fetch-Site": "cross-site"})
    juger(etat == 403, f"une page d'un autre site avec la session : {etat}")
    juger(cookie.secure and cookie.has_nonstandard_attr("HttpOnly") and cookie.get_nonstandard_attr("SameSite") == "Strict", "la session ne suit pas une page d'un autre site")
    etat, _ = demander(m.port, "POST", "/api/people", json.dumps({"change": "add", "name": "Intrus", "pin": "4829", "color": 1, "admin": True, "password": "un chat gris"}), session)
    juger(etat == 403 and not m.api("GET", "/api/people")["people"], f"un profil créé avec une session volée : {etat}")
    config = m.api("GET", "/api/config")
    config["admin"]["code"] = "INTRUS99"
    etat, _ = demander(m.port, "PUT", "/api/config", json.dumps(config), session)
    juger(etat == 403 and m.lire_code() == m.code, f"le code d'accès changé avec une session volée : {etat}")
    config = m.api("GET", "/api/config")
    config["ssh"] = {"enabled": True, "keys": "ssh-ed25519 AAAAINTRUS"}
    avant = m.root("cat /data/ssh/authorized_keys")
    demander(m.port, "PUT", "/api/config", json.dumps(config), session)
    juger(m.root("cat /data/ssh/authorized_keys") == avant, "SSH ouvert par l'administration")
    etat, _ = demander(m.port, "POST", "/api/login", "x" * (64 * 1024 * 1024))
    juger(etat in (0, 400, 413, 422, 429), f"64 Mo envoyés à la page d'entrée : {etat}")
    lents = []
    for _ in range(300):
        try:
            lents.append(socket.create_connection(("127.0.0.1", m.port), 2))
        except OSError:
            break
    etat, _ = demander(m.port, "GET", "/")
    for un in lents:
        un.close()
    image.dire(f"    page servie pendant 300 connexions muettes : {etat}")
    time.sleep(2)
    image.attendre("l'administration ne revient pas après les connexions muettes", lambda: demander(m.port, "GET", "/")[0] == 200, 40)
    essais = [demander(m.port, "POST", "/api/login", json.dumps({"code": f"FAUX{n:04}"}))[0] for n in range(12)]
    juger(essais.count(429) >= 5, f"douze codes devinés de suite : {essais}")


def d_un_programme(m):
    image.dire("D'un programme détourné")
    # Sans quoi tous les refus qui suivent ne prouveraient rien.
    for compte in ("albertos", "decodeur", "moteurs"):
        code, lu = m.comme(compte, "id -un")
        if code or lu != compte:
            sys.exit(f"ÉCHEC : l'essai ne tourne pas sous {compte} : {lu}")
    for compte in ("albertos", "decodeur", "moteurs"):
        for chemin in ("/etc/shadow", "/data/ssh/authorized_keys", "/data/iwd", "/data/bluetooth", "/data/ota", "/data/system/samba") + (() if compte == "albertos" else ("/data/albertos/config.toml", "/data/albertos/history.db", "/data/albertos/identity.json")):
            code, lu = m.comme(compte, f"test -d {chemin} && ls {chemin} || cat {chemin}")
            juger(code != 0, f"{compte} lit {chemin}")
        for ordre in ("systemctl reboot", "systemctl start debug-shell", "systemd-run --wait id", "rauc install /data/x.raucb", "busctl call de.pengutronix.rauc / de.pengutronix.rauc.Installer Install s /x",
                      "mount -t tmpfs none /mnt", "nft flush ruleset", "date -s 2030-01-01", "echo x > /usr/bin/x", "echo x > /etc/x", "kill -9 1"):
            code, _ = m.comme(compte, ordre)
            juger(code != 0, f"{compte} : {ordre}")
    code, lu = m.comme("albertos", "cp /bin/busybox /data/albertos/outil && chmod 755 /data/albertos/outil")
    juger(code == 0, f"l'essai dépose un programme : {lu[:60]}")
    code, lu = m.comme("albertos", "/data/albertos/outil id")
    juger(code != 0, f"un programme déposé dans les données se lance : {lu[:60]}")
    code, lu = m.root("chmod 755 /data/albertos/outil; /data/albertos/outil true")
    juger(code != 0, "même par root")
    for dossier in ("/tmp", "/run", "/dev/shm"):
        # Le montage de l'interface, tel que systemd l'a fait.
        code, lu = m.root(f"grep \" $(readlink -f {dossier}) \" /proc/$(pidof -s albertos)/mounts | tail -n 1")
        juger("noexec" in lu, f"{dossier} sans exécution pour l'interface : {lu[:80]}")
    m.root("rm -f /data/albertos/outil")
    avant = m.root("cat /data/ssh/authorized_keys; cat /data/ssh/enabled")
    m.comme("albertos", 'printf "enabled=yes\\nkey=ssh-ed25519 AAAAINTRUS\\n" > /run/albertos/requests/ssh')
    m.comme("albertos", "echo ssh-ed25519 AAAAINTRUS > /run/albertos/ssh-usb")
    time.sleep(3)
    juger(m.root("cat /data/ssh/authorized_keys; cat /data/ssh/enabled") == avant, "SSH ouvert par la seule interface")
    for demande, texte in (("hostname", "name=a; reboot"), ("clock", "time=$(reboot)"), ("brightness", "output=../../x\nvalue=50"), ("media-delete", "path=../../albertos/config.toml"), ("wifi-join", "name=$(reboot)\npassword=`reboot`")):
        m.root(f"cat > /run/albertos/requests/{demande}; chown albertos /run/albertos/requests/{demande}", texte)
    time.sleep(4)
    code, _ = m.root("test -s /data/albertos/config.toml && test $(cut -d. -f1 /proc/uptime) -gt 20")
    juger(code == 0, "des demandes piégées à root : rien d'effacé, pas de redémarrage")
    code, ports = m.root("ss -Hltnu 2>/dev/null || netstat -ltnu")
    image.dire("    à l'écoute :\n" + "\n".join(f"        {ligne}" for ligne in ports.splitlines()))


def d_une_cle(m, dossier):
    image.dire("D'une clé USB")
    cle = dossier / "cle.img"
    subprocess.run(["truncate", "-s", "16M", cle], check=True)
    subprocess.run(["/usr/sbin/mkfs.vfat", "-n", "CLE", cle], check=True, capture_output=True)
    publique = pathlib.Path(sys.argv[1] + ".pub").read_text().split()
    neuve = f"{publique[0]} {publique[1]}"
    (dossier / "albertos-ssh.pub").write_text(f'command="reboot" {neuve}\nssh-ed25519 AAAA; reboot\n{neuve} moi@poste\n')
    subprocess.run(["mcopy", "-i", cle, dossier / "albertos-ssh.pub", "::"], check=True)
    m.qmp("blockdev-add", **{"node-name": "cle", "driver": "raw", "file": {"driver": "file", "filename": str(cle)}})
    m.qmp("device_add", driver="usb-storage", drive="cle", id="cle", bus="xhci.0")
    vue = image.attendre("la clé n'est pas lue", lambda: (lambda lu: "keys=1" in lu and lu)(m.root("cat /run/albertos/ssh")[1]), 30)
    image.dire(f"    lue : {vue.split()}")
    m.root("echo autre > /data/ssh/authorized_keys.essai")
    m.comme("albertos", 'printf "enabled=yes\\n" > /run/albertos/requests/ssh')
    image.attendre("la clé n'est pas prise", lambda: m.root("cat /data/ssh/authorized_keys") == (0, neuve), 20)
    juger(True, "seule la ligne valable est prise, sans son option")
    m.qmp("device_del", id="cle")
    image.attendre("la clé retirée reste connue", lambda: "keys=0" in m.root("cat /run/albertos/ssh")[1], 20)
    m.comme("albertos", 'printf "enabled=no\\n" > /run/albertos/requests/ssh')
    time.sleep(4)
    try:
        code, _ = m.root("true")
    except subprocess.TimeoutExpired:
        code = 255
    juger(code != 0, "SSH fermé, plus personne n'entre")


def toucher(m, x, y):
    """Touche ce point de l'écran, en 1280 × 720."""
    m.qmp("input-send-event", events=[{"type": "abs", "data": {"axis": axe, "value": int(v * 32767 / taille)}} for axe, v, taille in (("x", x, 1280), ("y", y, 720))])
    for bas in (True, False):
        time.sleep(0.2)
        m.qmp("input-send-event", events=[{"type": "btn", "data": {"button": "left", "down": bas}}])


def un_media_se_lit(m, dossier):
    image.dire("Un média se lit encore")
    son = dossier / "essai.wav"
    with wave.open(str(son), "wb") as sortie:
        sortie.setparams((1, 2, 8000, 0, "NONE", ""))
        sortie.writeframes(bytes(2 * 8000 * 60))
    m.root("base64 -d > /data/media/essai.wav; chown media:albertos /data/media/essai.wav; chmod 640 /data/media/essai.wav", base64.b64encode(son.read_bytes()).decode())
    config = m.api("GET", "/api/config")
    m.api("PUT", "/api/config", config | {"welcomed": True})
    m.root("systemctl restart albertos")
    time.sleep(5)
    image.attendre("l'interface ne revient pas", lambda: demander(m.port, "GET", "/")[0] == 200, 40)
    for x, y in ((147, 655), (818, 222), (700, 190)):
        toucher(m, x, y)
        time.sleep(3)
    m.photo("essai-media.png")
    code, vu = m.root("ps -o user,args | grep '[f]fmpeg'")
    juger(vu.startswith("decodeur"), f"ffmpeg lit, sous son compte : {vu[:60]}")


def main():
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    with tempfile.TemporaryDirectory(prefix="essai-", dir=image.RACINE / "output") as dossier, Appareil(image.IMAGES / "albertos-x86_64.img", pathlib.Path(dossier)) as m:
        image.dire(f"Appareil en {m.demarrer()['version']}")
        image.attendre("SSH ne répond pas", lambda: m.root("true")[0] == 0, 40)
        d_un_programme(m)
        m.entrer()
        un_media_se_lit(m, pathlib.Path(dossier))
        m.entrer()
        du_reseau(m)
        d_une_cle(m, pathlib.Path(dossier))
        juger(m.qemu.poll() is None, "l'appareil tourne encore")
    if RATES:
        sys.exit(f"ÉCHEC : {len(RATES)}\n" + "\n".join(RATES))
    image.dire("Toutes les attaques échouent.")


if __name__ == "__main__":
    main()
