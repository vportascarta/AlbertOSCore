#!/usr/bin/env python3
"""Essaie dans QEMU les mises à jour des modules, avec l'image qui vient d'être construite.

    scripts/essayer-modules.py [--precedente IMAGE.img|IMAGE.img.zip]

1. Un appareil de la version précédente, avec un module de l'ancien contrat, passe à la
   nouvelle : il dit quel module n'est plus pris en charge, le met à jour depuis le magasin
   et garde ses réglages.
2. Un appareil neuf met à jour seul, la nuit, un module signé ; il laisse en place celui
   dont la fiche a été changée après signature.

Les fiches sont signées par la vraie clé des modules, comme à la publication, et le module
« suivant » est compilé dans un dossier temporaire. Rien n'est envoyé. Compte quinze minutes.
La machine s'ouvre dans une fenêtre ; ALBERTOS_ECRAN=none la cache.
"""
import argparse
import datetime
import functools
import hashlib
import http.server
import importlib.util
import json
import os
import pathlib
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
SITE = subprocess.run(["sh", "-c", '. scripts/voisin.sh; echo "$site"'], cwd=RACINE, check=True, capture_output=True, text=True).stdout.strip()
MAGASIN = pathlib.Path(SITE) / "magasin"
MODULES = pathlib.Path(os.environ.get("ALBERTOS_MODULES", RACINE.parent / "AlbertOSModules"))
METEO = "albertos.meteo"


def fiche(fichier):
    """Fiche signée d'un module, par le code même de scripts/publier.py."""
    decrit = subprocess.run(["cargo", "run", "--quiet", "--manifest-path", MODULES / "outils/Cargo.toml", "--", fichier],
                            check=True, capture_output=True, text=True).stdout
    contenu = fichier.read_bytes()
    faite = json.loads(decrit) | {"octets": len(contenu), "sha256": hashlib.sha256(contenu).hexdigest(), "nouveautes": {}}
    source = (MODULES / "scripts/publier.py").read_text()
    # Seulement la fonction : le reste du script publie.
    portee = {}
    exec("import base64, os, pathlib, subprocess, tempfile\n" + source[source.index("CLES ="):source.index("def lancer(")], portee)
    faite |= portee["signer"](faite)
    verifier(faite["signature"], "la clé des modules manque : scripts/gen-keys.sh modules")
    faite["fichier"] = f"meteo-{faite['version']}.wasm"
    return faite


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
        muet = type("Muet", (http.server.SimpleHTTPRequestHandler,), {"log_message": lambda *_: None})
        self.serveur = http.server.ThreadingHTTPServer(("127.0.0.1", 0), functools.partial(muet, directory=dossier))
        threading.Thread(target=self.serveur.serve_forever, daemon=True).start()
        self.adresse = f"http://10.0.2.2:{self.serveur.server_port}"

    def offrir(self, faite, fichier):
        shutil.copy(fichier, self.dossier / faite["fichier"])
        (self.dossier / "modules.json").write_text(json.dumps({faite["id"]: faite}))


class Machine(appareil.Machine):
    heure = None

    def lancer(self):
        self.ne = time.monotonic()
        if not self.heure:
            return super().lancer()
        # L'horloge de la machine, et non celle de ce poste.
        vrai = subprocess.Popen
        try:
            subprocess.Popen = lambda ordre, *a, **k: vrai([*ordre, "-rtc", f"base={self.heure}"], *a, **k)
            super().lancer()
        finally:
            subprocess.Popen = vrai

    def module(self):
        return next((m for m in self.api("GET", "/api/modules") if m["id"] == METEO), None)

    def en_marche(self, version=None):
        module = self.module()
        bon = module and module["state"] == "running" and (not version or module["manifest"]["version"] == version)
        return bon and module

    def autoriser(self):
        module = attendre("le module n'est pas décrit", lambda: (self.module() or {}).get("manifest") and self.module(), 40)

        def accord(r):
            ancien = r["modules"].get(METEO)
            r["modules"][METEO] = (ancien or {"settings": {"city": "Québec"}, "tools": {}, "channels": {}}) | {
                "enabled": True, "approved": module["digest"], "hosts": [h["host"] for h in module["manifest"]["hosts"]]}
        self.regler(accord)
        return attendre("le module ne démarre pas", self.en_marche, 40)


def ancien_contrat(ancienne, dossier, faite, fichier):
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
    for publie in [*MAGASIN.glob("*.wasm"), MAGASIN / "modules.json"]:
        shutil.copy(publie, service)
    site = Magasin(service)
    machine = dossier / "vieille"
    machine.mkdir()
    with Machine(ancienne, machine) as m:
        dire(f"Appareil en {m.demarrer()['version']}")

        def premiers(r):
            r["welcomed"] = True
            r["language"] = "fr"
            r["update"] |= {"url": site.adresse, "nightly": False, "beta": True}
        m.regler(premiers)
        m.api("POST", f"/api/store/{METEO}")
        avant = m.autoriser()
        dire(f"Météo {avant['manifest']['version']} marche, avec l'ancien contrat")
        verifier(m.chercher() == version, "la nouvelle version n'est pas trouvée")
        m.api("POST", "/api/device/install")
        attendre("la mise à jour ne finit pas", lambda: m.etape("ready"), 240)
        m.api("POST", "/api/device/restart")
        m.revenir(version)
        module = attendre("le contrat n'est pas lu", lambda: (m.module() or {}).get("contract") and m.module(), 40)
        verifier(module["contract"]["support"] == "outdated", f"contrat : {module['contract']}")
        rappel = attendre("rien ne prévient", lambda: [r for r in m.api("GET", "/api/reminders") if r["key"] == f"albertos/contract/{METEO}"], 20)
        dire(f"Prévient : « {rappel[0]['title']} »")
        m.photo("essai-contrat.png")
        offert = m.api("GET", "/api/store")[0]
        verifier(offert["contract"]["support"] == "outdated", "une fiche de l'ancien contrat passe pour bonne")

        site.offrir(faite, fichier)
        verifier(m.api("GET", "/api/store")[0]["signed"], "la vraie signature n'est pas reconnue")
        m.api("POST", f"/api/store/{METEO}")
        attendre("la nouvelle version n'attend pas un accord", lambda: m.module()["state"] == "waiting", 30)
        m.autoriser()
        reglages = m.api("GET", "/api/config")["modules"][METEO]
        verifier(reglages["settings"].get("city") == "Québec", f"les réglages sont perdus : {reglages['settings']}")
        attendre("l'avertissement reste", lambda: not [r for r in m.api("GET", "/api/reminders") if r["key"].startswith("albertos/contract/")], 20)
        dire("Module remplacé, accepté, réglages gardés, avertissement retiré")
    site.serveur.shutdown()


def la_nuit(dossier, faites):
    """Deuxième partie : la nuit d'un appareil neuf."""
    service = dossier / "service-2"
    service.mkdir()
    site = Magasin(service)
    (actuelle, ici), (suivante, la) = faites
    machine = dossier / "neuve"
    machine.mkdir()
    # Demain, un peu avant 3 h 10 : le certificat des modules est né aujourd'hui.
    demain = datetime.date.today() + datetime.timedelta(days=1)
    Machine.heure = f"{demain}T03:05:30"
    site.offrir(actuelle, ici)
    with Machine(IMAGES / f"{CIBLE}.img", machine) as m:
        m.demarrer()

        def premiers(r):
            r["welcomed"] = True
            r["clock"] |= {"automatic": False, "zone": "UTC"}
            r["update"] |= {"url": site.adresse, "nightly": False, "beta": False, "modules": True}
        m.regler(premiers)
        m.api("POST", f"/api/store/{METEO}")
        m.autoriser()
        # Changée après signature : la nuit ne doit rien en faire.
        fausse = suivante | {"version": "9.0.0"}
        site.offrir(fausse, la)
        verifier(not m.api("GET", "/api/store")[0]["signed"], "une fiche changée passe pour signée")
        dire("Fiche changée après signature : dite non signée ; attend 3 h 10")
        time.sleep(max(0, 330 - (time.monotonic() - m.ne)))
        verifier(m.en_marche(actuelle["version"]), "un module non signé s'est installé seul")
        dire("La nuit a laissé en place le module non signé")

    machine = dossier / "neuve-2"
    machine.mkdir()
    site.offrir(actuelle, ici)
    with Machine(IMAGES / f"{CIBLE}.img", machine) as m:
        m.demarrer()
        m.regler(premiers)
        m.api("POST", f"/api/store/{METEO}")
        m.autoriser()
        site.offrir(suivante, la)
        verifier(m.api("GET", "/api/store")[0]["signed"], "la vraie signature n'est pas reconnue")
        dire("Nouvelle version signée au magasin ; attend 3 h 10")
        attendre("la nuit n'installe pas le module signé", lambda: m.en_marche(suivante["version"]), 330)
        dire(f"Météo {suivante['version']} installée seule, et en marche")
        m.photo("essai-module-signe.png")
    site.serveur.shutdown()


def main():
    options = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    options.add_argument("--precedente")
    donnee = options.parse_args().precedente
    reglage = pathlib.Path.home() / ".config/albertos/update-url"
    adresse = reglage.read_text().strip() if reglage.exists() else ""
    if not donnee and not adresse:
        sys.exit("Donne --precedente : aucune adresse dans ~/.config/albertos/update-url")
    with tempfile.TemporaryDirectory(prefix="essai-", dir=RACINE / "output") as dossier:
        dossier = pathlib.Path(dossier)
        dire("Compile et signe deux versions de Météo")
        ici = compiler(dossier)
        faite = fiche(ici)
        majeur, mineur, correctif = map(int, faite["version"].split("."))
        la = compiler(dossier, f"{majeur}.{mineur}.{correctif + 1}")
        suivante = fiche(la)
        ancien_contrat(image.precedente(donnee, adresse, dossier), dossier, faite, ici)
        la_nuit(dossier, [(faite, ici), (suivante, la)])
    dire("RÉUSSI")


if __name__ == "__main__":
    main()
