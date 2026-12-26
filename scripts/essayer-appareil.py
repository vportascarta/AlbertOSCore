#!/usr/bin/env python3
"""Essaie dans QEMU ce qui demande une vraie machine, avec l'image qui vient d'être construite.

    scripts/essayer-appareil.py

Redémarrage et arrêt par l'administration et par le bouton, sans perdre la conversation en
cours ; magasin de modules ; veille du moniteur et réveil sans action ; canal bêta, d'une
version stable à une bêta, puis à la finale. Les versions d'essai sont signées comme les
vraies : elles restent dans un dossier temporaire et disparaissent à la fin.

La machine s'ouvre dans une fenêtre ; n'y touche pas. Compte douze minutes, surtout
d'attente : l'écran s'éteint après cinq minutes de calme.
"""
import functools
import http.server
import importlib.util
import os
import pathlib
import shutil
import sqlite3
import subprocess
import sys
import tempfile
import threading
import time
import urllib.error

ICI = pathlib.Path(__file__).resolve().parent
sys.dont_write_bytecode = True
modele = importlib.util.spec_from_file_location("image", ICI / "essayer-image.py")
image = importlib.util.module_from_spec(modele)
modele.loader.exec_module(image)
RACINE, IMAGES, attendre = image.RACINE, image.IMAGES, image.attendre
OUTILS = RACINE / "output/x86_64/host/bin"
CLES = pathlib.Path(os.environ.get("ALBERTOS_KEYS", pathlib.Path.home() / ".config/albertos/ota"))
MAGASIN = pathlib.Path(os.environ.get("ALBERTOS_SITE", RACINE.parent / "AlbertOSWebsite")) / "magasin"
CIBLE = "albertos-x86_64"
debut = time.monotonic()


def dire(texte):
    print(f"[{time.monotonic() - debut:4.0f} s] {texte}", flush=True)


def verifier(vrai, quoi):
    if not vrai:
        sys.exit(f"ÉCHEC : {quoi}")


def fabriquer(version, dossier):
    """Le même système, sous un autre numéro, dans un bundle signé."""
    travail = dossier / f"bundle-{version}"
    travail.mkdir()
    # Il se cherche là où Buildroot l'a construit, dans son conteneur.
    faux_root = [OUTILS / "fakeroot", "-l", OUTILS.parent / "lib/libfakeroot-0.so", "-f", OUTILS / "faked"]
    subprocess.run([*faux_root, "--", "sh", "-ec", """
        "$1/unsquashfs" -q -n -processors 3 -d "$2/racine" "$3" >/dev/null
        echo "$4" > "$2/racine/etc/albertos-version"
        "$1/mksquashfs" "$2/racine" "$2/rootfs.img" -quiet -no-progress -processors 3 -comp gzip >/dev/null
    """, "sh", OUTILS, travail, IMAGES / "rootfs.squashfs", version], check=True)
    contenu = travail / "contenu"
    contenu.mkdir()
    (travail / "rootfs.img").rename(contenu / "rootfs.img")
    (contenu / "manifest.raucm").write_text(
        f"[update]\ncompatible={CIBLE}\nversion={version}\n\n[bundle]\nformat=verity\n\n[image.rootfs]\nfilename=rootfs.img\n")
    subprocess.run([OUTILS / "rauc", "bundle", f"--cert={CLES}/ota.cert.pem", f"--key={CLES}/ota.key.pem",
                    contenu, dossier / "service" / f"{CIBLE}-{version}.raucb"], check=True, capture_output=True)


class Machine(image.Appareil):
    def toucher(self, x, y, fois=1):
        """Clique en x, y, sur un écran de 1280 × 720."""
        place = [{"type": "abs", "data": {"axis": a, "value": int(v * 32767 / m)}} for a, v, m in (("x", x, 1280), ("y", y, 720))]
        self.qmp("input-send-event", events=place)
        for _ in range(fois):
            for bas in (True, False):
                self.qmp("input-send-event", events=[{"type": "btn", "data": {"button": "left", "down": bas}}])
                time.sleep(0.06)

    def ecrire(self, texte):
        for touche in [*texte, "ret"]:
            self.qmp("send-key", keys=[{"type": "qcode", "data": touche}])
            time.sleep(0.12)

    def montre(self, nom):
        """Ce que l'écran montre : « repos », « autre », ou « rien » si le signal est coupé."""
        self.photo(nom)
        points = self.dossier / "points.ppm"
        self.qmp("screendump", filename=str(points), format="ppm")
        time.sleep(1)
        _, taille, _, pixels = points.read_bytes().split(b"\n", 3)
        largeur = int(taille.split()[0])

        def point(x, y):
            return pixels[3 * (y * largeur + x):][:3]
        # Sans signal, QEMU écrit une phrase sur du noir ; la page, elle, n'est jamais noire.
        if point(20, 700) == bytes(3) and point(640, 100) == bytes(3):
            return "rien"
        # Le bas du visage, bleu dans le thème de départ, qu'il y ait une notification ou non.
        return "repos" if point(186, 398)[2] > 200 else "autre"

    def eteinte(self, delai):
        try:
            self.qemu.wait(delai)
        except subprocess.TimeoutExpired:
            return False
        return True

    def base(self, dossier):
        """Copie de history.db, lue sur le disque d'une machine éteinte."""
        debuts = subprocess.run([image.SFDISK, "-l", "-o", "Start", self.disque], capture_output=True, text=True, check=True).stdout.split()
        for nom in ("history.db", "history.db-wal"):
            subprocess.run([image.DEBUGFS, "-R", f"dump /albertos/{nom} {dossier / nom}", f"{self.disque}?offset={int(debuts[-1]) * 512}"],
                           capture_output=True, check=True)
        return sqlite3.connect(dossier / "history.db")

    def regler(self, changer):
        reglages = self.api("GET", "/api/config")
        changer(reglages)
        self.api("PUT", "/api/config", reglages)

    def etape(self, *voulues):
        maj = self.api("GET", "/api/device")["update"]
        verifier(maj["step"] != "failed", maj["message"])
        return maj["step"] in voulues and maj

    def chercher(self, bavard=True):
        self.api("POST", "/api/device/check")
        time.sleep(3)
        maj = attendre("la recherche ne finit pas", lambda: self.etape("latest", "available"), 60)
        return maj["version"] if maj["step"] == "available" else None

    def revenir(self, version):
        # L'ancienne session répond encore un instant pendant l'arrêt.
        time.sleep(8)
        attendre(f"l'appareil ne revient pas en {version}", lambda: self.entrer()["version"] == version, 120)

    def refuse(self, chemin):
        try:
            self.api("POST", chemin)
        except urllib.error.HTTPError as erreur:
            return erreur.code == 400
        return False


def main():
    actuelle = (IMAGES / f"{CIBLE}.version").read_text().strip()
    majeur, mineur, correctif = map(int, actuelle.split("-")[0].split("."))
    finale = f"{majeur}.{mineur}.{correctif + 1}"
    beta = f"{finale}-beta.1"
    with tempfile.TemporaryDirectory(prefix="essai-", dir=RACINE / "output") as dossier:
        dossier = pathlib.Path(dossier)
        service, machine = dossier / "service", dossier / "machine"
        service.mkdir()
        machine.mkdir()
        for version in (beta, finale):
            dire(f"Prépare la {version}")
            fabriquer(version, dossier)
        for fichier in [*MAGASIN.glob("*.wasm"), MAGASIN / "modules.json"]:
            shutil.copy(fichier, service)
        (service / f"{CIBLE}.version").write_text(actuelle)
        (service / f"{CIBLE}-beta.version").write_text(beta)
        muet = type("Muet", (http.server.SimpleHTTPRequestHandler,), {"log_message": lambda *_: None})
        serveur = http.server.ThreadingHTTPServer(("127.0.0.1", 0), functools.partial(muet, directory=service))
        threading.Thread(target=serveur.serve_forever, daemon=True).start()

        with Machine(IMAGES / f"{CIBLE}.img", machine) as m:
            verifier(m.demarrer()["version"] == actuelle, "mauvaise version")
            dire(f"Appareil neuf en {actuelle}")

            def premiers(r):
                r["welcomed"] = True
                r["language"] = "fr"
                r["update"] |= {"url": f"http://10.0.2.2:{serveur.server_port}", "nightly": False, "beta": False}
                r["notify"]["rest"] |= {"mode": "always", "screen": True}
                r["display"]["scale"] = 100
            m.regler(premiers)
            m.api("POST", "/api/device/restart")
            m.revenir(actuelle)
            time.sleep(4)
            verifier(m.montre("essai-accueil.png") == "repos", "la page de repos n'est pas dessinée")
            dire("Redémarre depuis l'administration")
            verifier(m.api("GET", "/api/device")["brightness"] is None, "QEMU n'a pas de luminosité à régler")

            offerts = {offre["id"]: offre for offre in m.api("GET", "/api/store")}
            verifier(offerts["albertos.meteo"]["supported"], "le magasin refuse un module qui convient")
            m.api("POST", "/api/store/albertos.meteo")
            attendre("le module n'arrive pas", lambda: any(
                (x["manifest"] or {}).get("id") == "albertos.meteo" for x in m.api("GET", "/api/modules")), 40)
            dire("Module installé depuis le magasin")

            verifier(m.chercher() is None, "un appareil stable voit une bêta")
            m.regler(lambda r: r["update"].update(beta=True))
            verifier(m.chercher() == beta, "un appareil bêta ne voit pas la bêta")
            dire("Le canal bêta trouve la bêta, le canal stable l'ignore")
            if 8 <= time.localtime().tm_hour < 22:
                cle = f"albertos/update/{beta}"
                attendre("la nouvelle version n'est pas annoncée", lambda: any(x["key"] == cle for x in m.api("GET", "/api/reminders")), 80)
                dire("La nouvelle version est annoncée")

            m.toucher(80, 656)
            time.sleep(1.5)
            m.ecrire("bonjour")
            time.sleep(1)
            # La touche Entrée referme le clavier ; la demande part avec « Envoyer ».
            m.toucher(1200, 678)
            time.sleep(1)
            m.photo("essai-conversation.png")
            m.qmp("system_powerdown")
            verifier(m.eteinte(60), "le bouton d'alimentation n'éteint pas")
            titres = [titre for (titre,) in m.base(dossier).execute("SELECT title FROM talks")]
            verifier("bonjour" in titres, f"la conversation en cours est perdue : {titres}")
            dire("Le bouton éteint, et la conversation est gardée")

            m.lancer()
            m.revenir(actuelle)
            calme = time.monotonic()
            m.chercher()
            m.api("POST", "/api/device/install")
            attendre("l'écriture ne commence pas", lambda: m.etape("installing", "ready"), 120)
            if m.etape("installing"):
                verifier(m.refuse("/api/device/shutdown"), "l'arrêt coupe une mise à jour")
                dire("L'arrêt est refusé pendant l'écriture")
            attendre("la bêta ne s'installe pas", lambda: m.etape("ready"), 240)
            dire("Bêta installée ; attend que l'écran s'éteigne")
            time.sleep(max(0, 330 - (time.monotonic() - calme)))
            verifier(m.montre("essai-veille.png") == "rien", "le signal vidéo ne s'arrête pas")
            # Sur « Réglages » : un double clic pendant le réveil ne doit pas l'ouvrir.
            m.toucher(291, 656, fois=2)
            time.sleep(3)
            verifier(m.montre("essai-reveil.png") == "repos", "l'écran reste éteint, ou le réveil a ouvert une page")
            dire("Le signal s'arrête, et un double clic réveille l'écran sans rien ouvrir")
            m.toucher(291, 656)
            time.sleep(2)
            verifier(m.montre("essai-reglages.png") == "autre", "l'écran réveillé n'obéit plus")

            m.api("POST", "/api/device/restart")
            m.revenir(beta)
            dire(f"En marche : {beta} ; attend le contrôle de santé")
            time.sleep(135)
            (service / f"{CIBLE}.version").write_text(finale)
            verifier(m.chercher() == finale, "la bêta ne voit pas la version finale")
            m.api("POST", "/api/device/install")
            attendre("la finale ne s'installe pas", lambda: m.etape("ready"), 240)
            m.api("POST", "/api/device/restart")
            m.revenir(finale)
            dire(f"En marche : {finale}")
            verifier(m.chercher() is None, "la finale voit une bêta plus ancienne")
            m.api("POST", "/api/device/shutdown")
            verifier(m.eteinte(60), "l'administration n'éteint pas l'appareil")
            dire("Éteint depuis l'administration")
        serveur.shutdown()
    dire("RÉUSSI")


if __name__ == "__main__":
    main()
