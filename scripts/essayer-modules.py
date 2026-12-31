#!/usr/bin/env python3
"""Essaie dans QEMU les mises à jour des modules, avec l'image qui vient d'être construite.

    scripts/essayer-modules.py [--nuit] [--precedente IMAGE.img|IMAGE.img.zip]

1. Un appareil en 0.10.0, la dernière à lire l'ancien contrat, avec un module installé sous son
   seul nom, avant les identifiants, passe à la nouvelle : il dit quel module n'est plus pris
   en charge, reconnaît sa mise à jour au magasin et garde ses réglages.
2. Un appareil neuf met à jour seul, la nuit, un module signé ; il laisse en place celui
   dont la fiche a été changée après signature.

La 0.10.0 est, sans --precedente, celle d'output/x86_64/images, sinon celle que sert l'adresse
de ~/.config/albertos/update-url : ne l'efface pas des deux endroits.

Les fiches sont signées par la vraie clé des modules, comme à la publication, et le module
« suivant » est compilé dans un dossier temporaire. Rien n'est envoyé. Compte cinq minutes.
La machine s'ouvre dans une fenêtre ; ALBERTOS_ECRAN=none la cache.
"""
import argparse
import datetime
import functools
import http.server
import importlib.util
import json
import os
import pathlib
import re
import shutil
import subprocess
import sys
import tempfile
import threading
import time

ICI = pathlib.Path(__file__).resolve().parent
sys.dont_write_bytecode = True
modele = importlib.util.spec_from_file_location("appareil", ICI / "essayer-appareil.py")
appareil = importlib.util.module_from_spec(modele)
modele.loader.exec_module(appareil)
image, dire, verifier, attendre = appareil.image, appareil.dire, appareil.verifier, appareil.attendre
RACINE, IMAGES, CIBLE = image.RACINE, image.IMAGES, appareil.CIBLE
MODULES = pathlib.Path(os.environ.get("ALBERTOS_MODULES", RACINE.parent / "AlbertOSModules"))
METEO = "albertos.meteo"
# Dernière Météo du contrat 0.2, étiquetée dans AlbertOSModules.
ANCIENNE = "meteo-v0.1.1"
# Dernier AlbertOS qui lit ce contrat : les suivants refuseraient ce module d'emblée.
ANCIEN_SYSTEME = "0.10.0"


def fiche(fichier):
    """Fiche signée d'un module, telle qu'elle est publiée."""
    faite = json.loads(subprocess.run([MODULES / "scripts/fiche.py", fichier], check=True, capture_output=True, text=True).stdout)
    verifier(faite["signature"], "la clé des modules manque : scripts/gen-keys.sh modules")
    return faite | {"nouveautes": {}, "fichier": f"meteo-{faite['version']}.wasm"}


def compiler_ancienne(dossier):
    """La Météo de l'ancien contrat, d'après son étiquette."""
    copie = dossier / ANCIENNE
    copie.mkdir()
    archive = subprocess.run(["git", "-C", MODULES, "archive", ANCIENNE, "modules", "wit"], check=True, capture_output=True).stdout
    subprocess.run(["tar", "-x", "-C", copie], input=archive, check=True)
    subprocess.run(["cargo", "build", "--quiet", "--release", "--target", "wasm32-wasip2", "-p", "meteo", "--manifest-path", copie / "modules/Cargo.toml"], check=True)
    fichier = dossier / f"{ANCIENNE}.wasm"
    shutil.copy(copie / "modules/target/wasm32-wasip2/release/meteo.wasm", fichier)
    shutil.rmtree(copie)
    return fichier


def compiler(dossier, version=None):
    """Météo, telle quelle ou sous un autre numéro."""
    copie = dossier / f"meteo-{version or 'actuelle'}"
    shutil.copytree(MODULES / "modules/meteo", copie, ignore=shutil.ignore_patterns("target"))
    if version:
        cargo = copie / "Cargo.toml"
        lignes = cargo.read_text().splitlines()
        rang = next(i for i, ligne in enumerate(lignes) if ligne.startswith("version ="))
        lignes[rang] = f'version = "{version}"'
        cargo.write_text("\n".join(lignes) + "\n")
    fichier = dossier / f"{copie.name}.wasm"
    subprocess.run([copie / "compiler.sh", fichier], check=True, env=os.environ | {"CARGO_TARGET_DIR": str(copie / "target")})
    shutil.rmtree(copie)
    return fichier


class Magasin:
    """Le site, sur ce poste."""

    def __init__(self, dossier):
        self.dossier = dossier
        # Ce qu'on lui demande : la preuve que la nuit a bien eu lieu.
        self.lus = []
        muet = type("Muet", (http.server.SimpleHTTPRequestHandler,), {"log_message": lambda _, *mots: self.lus.append(str(mots))})
        self.serveur = http.server.ThreadingHTTPServer(("127.0.0.1", 0), functools.partial(muet, directory=dossier))
        threading.Thread(target=self.serveur.serve_forever, daemon=True).start()
        self.adresse = f"http://10.0.2.2:{self.serveur.server_port}"

    def offrir(self, faite, fichier):
        shutil.copy(fichier, self.dossier / faite["fichier"])
        (self.dossier / "modules.json").write_text(json.dumps({faite["id"]: faite}))


class Machine(appareil.Machine):
    heure = None
    # Sous quel nom Météo est installée ici.
    nom = METEO

    def deposer(self, fichier, nom):
        """Écrit un module sur le disque de la machine éteinte, sous un simple nom."""
        debuts = subprocess.run([image.SFDISK, "-l", "-o", "Start", self.disque], capture_output=True, text=True, check=True).stdout.split()
        donnees = f"{self.disque}?offset={int(debuts[-1]) * 512}"

        def debugfs(*ordres):
            return "".join(subprocess.run([image.DEBUGFS, "-w", "-R", ordre, donnees], capture_output=True, text=True).stdout for ordre in ordres)
        proprietaire = re.search(r"User:\s+(\d+)", debugfs("stat /albertos/config.toml"))[1]
        if "Inode:" not in debugfs("stat /albertos/modules"):
            debugfs("mkdir /albertos/modules", *(f"sif /albertos/modules {champ} {proprietaire}" for champ in ("uid", "gid")))
        debugfs(f"write {fichier} /albertos/modules/{nom}.wasm")
        verifier("Inode:" in debugfs(f"stat /albertos/modules/{nom}.wasm"), "le module n'est pas écrit sur le disque")

    def lancer(self):
        if not self.heure:
            return super().lancer()
        # L'heure donnée, et non celle de ce poste, que Linux lirait sinon par kvmclock.
        vrai = subprocess.Popen

        def lancer(ordre, *a, **k):
            ordre[ordre.index("-cpu") + 1] = "host,kvmclock=off,+invtsc"
            return vrai([*ordre, "-rtc", f"base={self.heure}"], *a, **k)
        try:
            subprocess.Popen = lancer
            super().lancer()
        finally:
            subprocess.Popen = vrai

    def module(self):
        return next((m for m in self.api("GET", "/api/modules") if m["id"] == self.nom), None)

    def en_marche(self, version=None):
        module = self.module()
        bon = module and module["state"] == "running" and (not version or module["manifest"]["version"] == version)
        return bon and module

    def autoriser(self):
        module = attendre("le module n'est pas décrit", lambda: (self.module() or {}).get("manifest") and self.module(), 40)

        def accord(r):
            ancien = r["modules"].get(self.nom)
            r["modules"][self.nom] = (ancien or {"settings": {"city": "Québec"}, "tools": {}, "channels": {}}) | {
                "enabled": True, "approved": module["digest"], "hosts": [h["host"] for h in module["manifest"]["hosts"]]}
        self.regler(accord)
        return attendre("le module ne démarre pas", self.en_marche, 40)


def ancien_contrat(ancienne, vieux, dossier, faite, fichier):
    """Première partie : la mise à jour du système laisse derrière elle un module de l'ancien contrat."""
    version = (IMAGES / f"{CIBLE}.version").read_text().strip()
    service = dossier / "service-1"
    service.mkdir()
    for nom in (f"{CIBLE}-{version}.raucb", f"{CIBLE}.version"):
        (service / nom).symlink_to(IMAGES / nom)
    if "-" in version:
        (service / f"{CIBLE}-beta.version").write_text(version)
        (service / f"{CIBLE}.version").unlink()
        (service / f"{CIBLE}.version").write_text("0.0.1")
    site = Magasin(service)
    machine = dossier / "vieille"
    machine.mkdir()
    with Machine(ancienne, machine) as m:
        m.version = m.demarrer()["version"]
        dire(f"Appareil en {m.version}")

        def premiers(r):
            r["welcomed"] = True
            r["language"] = "fr"
            r["update"] |= {"url": site.adresse, "nightly": False, "beta": True}
        m.regler(premiers)
        m.api("POST", "/api/device/shutdown")
        verifier(m.eteinte(60), "l'appareil ne s'éteint pas")
        m.nom = "meteo"
        m.deposer(vieux, m.nom)
        precedente = m.version
        m.lancer()
        m.revenir(precedente)
        avant = m.autoriser()
        dire(f"Météo {avant['manifest']['version']} marche sous le nom « {m.nom} », avec l'ancien contrat")
        verifier(m.chercher() == version, "la nouvelle version n'est pas trouvée")
        m.api("POST", "/api/device/install")
        attendre("la mise à jour ne finit pas", lambda: m.etape("ready"), 240)
        m.api("POST", "/api/device/restart")
        m.revenir(version)
        module = attendre("le contrat n'est pas lu", lambda: (m.module() or {}).get("contract") and m.module(), 40)
        verifier(module["contract"]["support"] == "outdated", f"contrat : {module['contract']}")
        rappel = attendre("rien ne prévient", lambda: [r for r in m.api("GET", "/api/reminders") if r["key"] == f"albertos/contract/{m.nom}"], 20)
        dire(f"Prévient : « {rappel[0]['title']} »")
        m.photo("essai-contrat.png")
        verifier(module["identity"] == METEO, f"mise à jour non reconnue : {module['identity']}")

        site.offrir(faite, fichier)
        verifier(m.api("GET", "/api/store")[0]["signed"], "la vraie signature n'est pas reconnue")
        m.api("POST", f"/api/store/{METEO}")
        attendre("la nouvelle version n'attend pas un accord", lambda: m.module()["state"] == "waiting", 30)
        m.autoriser()
        reglages = m.api("GET", "/api/config")["modules"][m.nom]
        verifier(len(m.api("GET", "/api/modules")) == 1, "la mise à jour s'est installée à côté de l'ancien")
        verifier(reglages["settings"].get("city") == "Québec", f"les réglages sont perdus : {reglages['settings']}")
        attendre("l'avertissement reste", lambda: not [r for r in m.api("GET", "/api/reminders") if r["key"].startswith("albertos/contract/")], 20)
        dire("Module remplacé, accepté, réglages gardés, avertissement retiré")
    site.serveur.shutdown()


def la_nuit(dossier, faites):
    """Deuxième partie : deux nuits d'un appareil neuf."""
    service = dossier / "service-2"
    service.mkdir()
    site = Magasin(service)
    (actuelle, ici), (suivante, la) = faites
    machine = dossier / "neuve"
    machine.mkdir()
    site.offrir(actuelle, ici)
    with Machine(IMAGES / f"{CIBLE}.img", machine) as m:
        version = m.demarrer()["version"]

        def premiers(r):
            r["welcomed"] = True
            # Sans cela, l'appareil reprend l'heure d'Internet, et la nuit ne vient jamais.
            r["clock"] |= {"automatic": False, "zone": "UTC"}
            r["position"] = {"place": "Québec", "country": "CA", "latitude": 46.8, "longitude": -71.2}
            r["update"] |= {"url": site.adresse, "nightly": False, "beta": False, "modules": True}
        m.regler(premiers)
        m.api("POST", f"/api/store/{METEO}")
        m.autoriser()

        def nuit():
            """Redémarre l'appareil demain à 3 h 09, et attend qu'il consulte le magasin.

            Son heure, réglée à la main, ne doit pas revenir à celle d'Internet."""
            m.api("POST", "/api/device/shutdown")
            verifier(m.eteinte(60), "l'appareil ne s'éteint pas")
            # Demain : le certificat des modules est né aujourd'hui.
            m.heure = f"{datetime.date.today() + datetime.timedelta(days=1)}T03:09:00"
            m.lancer()
            m.revenir(version)
            attendre("Météo ne repart pas", lambda: m.en_marche(), 40)
            site.lus.clear()
            attendre("la nuit ne consulte pas le magasin", lambda: any("modules.json" in lu for lu in site.lus), 120)

        # Changée après signature : la nuit ne doit rien en faire.
        site.offrir(suivante | {"version": "9.0.0"}, la)
        verifier(not m.api("GET", "/api/store")[0]["signed"], "une fiche changée passe pour signée")
        nuit()
        time.sleep(15)
        verifier(m.en_marche(actuelle["version"]), "un module non signé s'est installé seul")
        dire("Fiche changée après signature : la nuit l'a lue et n'en a rien fait")

        site.offrir(suivante, la)
        verifier(m.api("GET", "/api/store")[0]["signed"], "la vraie signature n'est pas reconnue")
        nuit()
        attendre("la nuit n'installe pas le module signé", lambda: m.en_marche(suivante["version"]), 40)
        dire(f"Météo {suivante['version']}, signée, installée seule et en marche")
        m.photo("essai-module-signe.png")
    site.serveur.shutdown()


def main():
    options = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    options.add_argument("--precedente")
    options.add_argument("--nuit", action="store_true", help="seulement la deuxième partie")
    choix = options.parse_args()
    donnee = choix.precedente
    reglage = pathlib.Path.home() / ".config/albertos/update-url"
    adresse = reglage.read_text().strip() if reglage.exists() else ""
    if not donnee and not adresse and not (IMAGES / f"{CIBLE}-{ANCIEN_SYSTEME}.img.zip").exists() and not choix.nuit:
        sys.exit(f"Donne --precedente, une image de la {ANCIEN_SYSTEME} : aucune adresse dans ~/.config/albertos/update-url")
    with tempfile.TemporaryDirectory(prefix="essai-", dir=RACINE / "output") as dossier:
        dossier = pathlib.Path(dossier)
        dire("Compile et signe deux versions de Météo")
        ici = compiler(dossier)
        faite = fiche(ici)
        majeur, mineur, correctif = map(int, faite["version"].split("."))
        la = compiler(dossier, f"{majeur}.{mineur}.{correctif + 1}")
        suivante = fiche(la)
        if not choix.nuit:
            ancien_contrat(image.precedente(donnee, adresse, dossier, ANCIEN_SYSTEME), compiler_ancienne(dossier), dossier, faite, ici)
        la_nuit(dossier, [(faite, ici), (suivante, la)])
    dire("RÉUSSI")


if __name__ == "__main__":
    main()
