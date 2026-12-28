#!/usr/bin/env python3
"""Essaie dans QEMU l'image qui vient d'être construite, avant de la publier.

    scripts/essayer-image.py [--precedente IMAGE.img|IMAGE.img.zip]

1. Un appareil neuf démarre, son administration répond, et il connaît l'adresse des versions.
2. Un appareil de la version précédente trouve la nouvelle sur un serveur local, l'installe,
   redémarre dessus, garde ses réglages, et y reste après une coupure brutale.

La version précédente est, sans --precedente, celle qui est publiée à l'adresse de
~/.config/albertos/update-url. Rien n'est envoyé. Compte cinq minutes.
Chaque machine s'ouvre dans une fenêtre s'il y a un écran ; ALBERTOS_ECRAN=none la cache.
N'y touche pas pendant l'essai.
"""
import argparse
import functools
import http.cookiejar
import http.server
import json
import os
import pathlib
import re
import shutil
import socket
import ssl
import subprocess
import sys
import tempfile
import threading
import time
import urllib.request
import zipfile

RACINE = pathlib.Path(__file__).resolve().parent.parent
IMAGES = RACINE / "output/x86_64/images"
ECRAN = os.environ.get("ALBERTOS_ECRAN") or ("sdl" if os.environ.get("DISPLAY") or os.environ.get("WAYLAND_DISPLAY") else "none")
OVMF = pathlib.Path("/usr/share/OVMF")
SFDISK, DEBUGFS = (shutil.which(n, path="/usr/sbin:/sbin:/usr/bin:/bin") for n in ("sfdisk", "debugfs"))


def dire(texte):
    print(texte, flush=True)


def port_libre():
    with socket.socket() as prise:
        prise.bind(("127.0.0.1", 0))
        return prise.getsockname()[1]


def attendre(quoi, essai, delai):
    fin = time.monotonic() + delai
    while time.monotonic() < fin:
        try:
            if resultat := essai():
                return resultat
        except (OSError, ValueError, KeyError):
            pass
        time.sleep(1)
    sys.exit(f"ÉCHEC : {quoi} (attendu {delai} s)")


class Appareil:
    """Une machine virtuelle, avec son disque jetable."""

    memoire = "2G"
    processeur = "host"
    materiel = ()

    def __init__(self, image, dossier):
        self.dossier, self.disque = dossier, dossier / "disque.img"
        subprocess.run(["cp", "--sparse=always", image, self.disque], check=True)
        subprocess.run(["truncate", "-s", "8G", self.disque], check=True)
        shutil.copy(OVMF / "OVMF_VARS_4M.fd", dossier / "vars.fd")
        self.port, self.code = port_libre(), None
        self.serie = dossier / "serie.log"
        self.qemu = None
        self.lancer()
        contexte = ssl.create_default_context()
        contexte.check_hostname, contexte.verify_mode = False, ssl.CERT_NONE
        self.web = urllib.request.build_opener(
            urllib.request.HTTPCookieProcessor(http.cookiejar.CookieJar()), urllib.request.HTTPSHandler(context=contexte))

    def lancer(self):
        """Met la machine en marche, avec le disque qu'elle a déjà."""
        self.qemu = subprocess.Popen([
            "nice", "-n10", "qemu-system-x86_64", "-enable-kvm", "-machine", "q35", "-cpu", self.processeur, "-smp", "2", "-m", self.memoire,
            "-drive", f"if=pflash,format=raw,readonly=on,file={OVMF}/OVMF_CODE_4M.fd",
            "-drive", f"if=pflash,format=raw,file={self.dossier}/vars.fd",
            "-drive", f"if=virtio,format=raw,file={self.disque}",
            "-display", ECRAN, "-device", "virtio-vga,xres=1280,yres=720", "-device", "i6300esb",
            "-serial", f"file:{self.serie}", "-qmp", f"unix:{self.dossier}/qmp,server,nowait",
            "-netdev", f"user,id=n,hostfwd=tcp:127.0.0.1:{self.port}-:8080", "-device", "virtio-net-pci,netdev=n",
            "-device", "virtio-tablet-pci", "-device", "virtio-keyboard-pci", *self.materiel,
        ])

    def __enter__(self):
        return self

    def __exit__(self, *_):
        self.qemu.kill()
        self.qemu.wait()
        self.disque.unlink(missing_ok=True)

    def qmp(self, ordre, **valeurs):
        with socket.socket(socket.AF_UNIX) as prise:
            prise.connect(str(self.dossier / "qmp"))
            flux = prise.makefile("rw")
            flux.readline()
            for demande in ({"execute": "qmp_capabilities"}, {"execute": ordre, "arguments": valeurs}):
                flux.write(json.dumps(demande) + "\n")
                flux.flush()
                while "event" in json.loads(flux.readline()):
                    pass

    def lire_code(self):
        """Le code d'administration, sur le disque : l'écran peut changer d'une version à l'autre."""
        debuts = subprocess.run([SFDISK, "-l", "-o", "Start", self.disque], capture_output=True, text=True, check=True).stdout.split()
        lu = subprocess.run([DEBUGFS, "-R", "cat /albertos/config.toml", f"{self.disque}?offset={int(debuts[-1]) * 512}"],
                            capture_output=True, text=True).stdout
        trouve = re.search(r'^code = "(.+)"$', lu, re.M)
        return trouve and trouve[1]

    def api(self, methode, chemin, corps=None):
        donnees = None if corps is None else json.dumps(corps).encode()
        demande = urllib.request.Request(f"https://127.0.0.1:{self.port}{chemin}", donnees, method=methode,
                                         headers={"Content-Type": "application/json"} if donnees else {})
        with self.web.open(demande, timeout=8) as reponse:
            return json.loads(reponse.read() or b"{}")

    def entrer(self):
        self.api("POST", "/api/login", {"code": self.code})
        return self.api("GET", "/api/device")

    def demarrer(self):
        self.code = attendre("le code d'administration n'est pas créé", self.lire_code, 90)
        return attendre("l'administration ne répond pas", self.entrer, 60)

    def emplacement(self):
        return re.findall(r"AlbertOS, version ([AB])", self.serie.read_text(errors="replace"))

    def chargeur(self):
        """Le grub.cfg de la partition de démarrage, qu'une mise à jour doit remplacer elle aussi."""
        table = subprocess.run([SFDISK, "--json", self.disque], capture_output=True, text=True, check=True).stdout
        esp = json.loads(table)["partitiontable"]["partitions"][0]["start"] * 512
        return subprocess.run(["mtype", "-i", f"{self.disque}@@{esp}", "::/EFI/BOOT/grub.cfg"], capture_output=True, check=True).stdout

    def photo(self, nom):
        cible = RACINE / "output" / nom
        self.qmp("screendump", filename=str(cible), format="png")
        dire(f"  écran : output/{nom}")


def precedente(donnee, base, dossier, version=None):
    """Image de disque donnée, sinon celle de `version`, sinon celle qui est publiée."""
    if not donnee:
        # Une version demandée peut venir d'ici ; la publiée se prend telle qu'elle est servie.
        ici = IMAGES / f"albertos-x86_64-{version}.img.zip" if version else None
        version = version or urllib.request.urlopen(f"{base}/albertos-x86_64.version", timeout=20).read().decode().strip()
        if not re.fullmatch(r"\d+\.\d+\.\d+", version):
            sys.exit(f"Version publiée illisible : {version}")
        donnee = RACINE / f"output/precedente-{version}.img.zip"
        if ici and ici.exists():
            donnee = ici
        elif not donnee.exists():
            dire(f"Télécharge la {version} publiée")
            partiel = donnee.with_suffix(".partiel")
            with urllib.request.urlopen(f"{base}/albertos-x86_64-{version}.img.zip", timeout=60) as source, partiel.open("wb") as copie:
                shutil.copyfileobj(source, copie)
            partiel.rename(donnee)
    donnee = pathlib.Path(donnee)
    if donnee.suffix != ".zip":
        return donnee
    with zipfile.ZipFile(donnee) as archive:
        return pathlib.Path(archive.extract("albertos-x86_64.img", dossier))


def main():
    options = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    options.add_argument("--precedente")
    donnee = options.parse_args().precedente
    version = (IMAGES / "albertos-x86_64.version").read_text().strip()
    reglage = pathlib.Path.home() / ".config/albertos/update-url"
    adresse = reglage.read_text().strip() if reglage.exists() else ""
    if not donnee and not adresse:
        sys.exit("Donne --precedente : aucune adresse dans ~/.config/albertos/update-url")
    subprocess.run([RACINE / "scripts/bundle.sh", "verifier", IMAGES / f"albertos-x86_64-{version}.raucb"], check=True, capture_output=True)
    dire(f"Signature de la {version} valide")

    # Sous output/ : les disques y restent creux, et /tmp est parfois en mémoire.
    with tempfile.TemporaryDirectory(prefix="essai-", dir=RACINE / "output") as dossier:
        dossier = pathlib.Path(dossier)
        neuf = dossier / "neuf"
        neuf.mkdir()
        dire(f"Appareil neuf en {version}")
        with Appareil(IMAGES / "albertos-x86_64.img", neuf) as appareil:
            etat = appareil.demarrer()
            if etat["version"] != version:
                sys.exit(f"ÉCHEC : l'appareil dit {etat['version']}")
            reglee = appareil.api("GET", "/api/config")["update"]["url"]
            if reglee != adresse:
                sys.exit("ÉCHEC : l'adresse des versions n'est pas celle de ce poste")
            appareil.photo("essai-neuf.png")

        vieux = dossier / "vieux"
        vieux.mkdir()
        ancienne = precedente(donnee, adresse, dossier)
        service = dossier / "service"
        service.mkdir()
        for nom in (f"albertos-x86_64-{version}.raucb", "albertos-x86_64.version"):
            (service / nom).symlink_to(IMAGES / nom)
        muet = type("Muet", (http.server.SimpleHTTPRequestHandler,), {"log_message": lambda *_: None})
        serveur = http.server.ThreadingHTTPServer(("127.0.0.1", 0), functools.partial(muet, directory=service))
        threading.Thread(target=serveur.serve_forever, daemon=True).start()
        with Appareil(ancienne, vieux) as appareil:
            avant = appareil.demarrer()["version"]
            dire(f"Mise à jour de la {avant} vers la {version}")
            if avant == version:
                sys.exit("ÉCHEC : la version précédente est la même ; monte le numéro ou donne --precedente")
            reglages = appareil.api("GET", "/api/config")
            reglages["update"]["url"] = f"http://10.0.2.2:{serveur.server_port}"
            appareil.api("PUT", "/api/config", reglages)

            def etape(voulue):
                maj = appareil.api("GET", "/api/device")["update"]
                if maj["step"] == "failed":
                    sys.exit(f"ÉCHEC : {maj['message']}")
                return maj["step"] == voulue and maj

            appareil.api("POST", "/api/device/check")
            attendre("la nouvelle version n'est pas trouvée", lambda: etape("available"), 60)
            appareil.api("POST", "/api/device/install")
            attendre("l'installation ne finit pas", lambda: etape("ready"), 180)
            appareil.api("POST", "/api/device/restart")
            attendre("l'appareil ne revient pas dans la nouvelle version", lambda: appareil.entrer()["version"] == version, 90)
            if appareil.api("GET", "/api/config")["update"]["url"] != reglages["update"]["url"]:
                sys.exit("ÉCHEC : les réglages n'ont pas suivi")
            dire("  installée ; attend le contrôle de santé (2 min)")
            time.sleep(135)
            grub = (RACINE / "br2-external/board/x86_64/grub.cfg").read_bytes()
            attendre("grub.cfg n'est pas mis à jour", lambda: appareil.chargeur() == grub, 40)
            dire("  confirmée, grub.cfg à jour ; coupe le courant")
            appareil.qmp("system_reset")
            time.sleep(5)
            attendre("la nouvelle version ne tient pas après une coupure", lambda: appareil.entrer()["version"] == version, 90)
            if appareil.emplacement() != ["A", "B", "B"]:
                sys.exit(f"ÉCHEC : démarrages {appareil.emplacement()}, attendu A, B, B")
            # Sa partition de données, faite par une version d'avant, a reçu les quotas en passant.
            neufs = appareil.api("GET", "/api/config")
            neufs["share"] = {"enabled": True, "password": "essai-mise-a-jour", "limit": 1}
            appareil.api("PUT", "/api/config", neufs)
            partage = attendre("le dossier partagé ne répond pas", lambda: (
                lambda e: (e["open"] or e["message"]) and e)(appareil.api("GET", "/api/device")["share"]), 40)
            if not partage["open"] or partage["limit"] != 1 << 20:
                sys.exit(f"ÉCHEC : dossier partagé sur un appareil mis à jour : {partage}")
            dire("  dossier partagé ouvert, avec sa limite")
            appareil.photo("essai-mise-a-jour.png")
        serveur.shutdown()
    dire(f"RÉUSSI : la {version} peut être publiée")


if __name__ == "__main__":
    main()
