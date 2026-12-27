#!/usr/bin/env python3
"""Essaie dans QEMU le son de l'image qui vient d'être construite, sur un haut-parleur USB.

    scripts/essayer-son.py

Un mot de réveil se télécharge, et la notification qui l'annonce doit s'entendre : d'abord
sur le haut-parleur choisi dans la liste, puis sur celui du système. QEMU enregistre ce qui
sort dans un fichier : rien ne s'entend ici. Demande Internet. Compte une minute.
"""
import array
import importlib.util
import json
import pathlib
import sys
import tempfile
import time

ICI = pathlib.Path(__file__).resolve().parent
sys.dont_write_bytecode = True
modele = importlib.util.spec_from_file_location("image", ICI / "essayer-image.py")
image = importlib.util.module_from_spec(modele)
modele.loader.exec_module(image)


class Appareil(image.Appareil):
    @property
    def materiel(self):
        return ("-audiodev", f"wav,id=son,path={self.dossier}/son.wav",
                "-device", "qemu-xhci", "-device", "usb-audio,audiodev=son")

    def fort(self):
        """Échantillons bien audibles sortis jusqu'ici."""
        contenu = (self.dossier / "son.wav").read_bytes()[44:]
        return sum(abs(valeur) > 1000 for valeur in array.array("h", contenu[:len(contenu) // 2 * 2]))


def main():
    with tempfile.TemporaryDirectory(prefix="essai-", dir=image.RACINE / "output") as dossier:
        with Appareil(image.IMAGES / "albertos-x86_64.img", pathlib.Path(dossier)) as appareil:
            etat = appareil.demarrer()
            image.dire(f"Appareil neuf en {etat['version']}")
            sorties = image.attendre("le haut-parleur USB n'est pas dans la liste", lambda: [
                nom for nom, _ in appareil.api("GET", "/api/device")["outputs"] if nom != "default"], 30)
            for sortie in (sorties[0], "default"):
                reglages = appareil.api("GET", "/api/config")
                reglages["audio"]["output"] = sortie
                appareil.api("PUT", "/api/config", reglages)
                avant = appareil.fort()
                appareil.api("DELETE", "/api/voice/alexa")
                appareil.api("POST", "/api/voice/alexa")
                try:
                    image.attendre(f"rien ne sort de {sortie}", lambda: appareil.fort() > avant + 2000, 40)
                except SystemExit:
                    messages = appareil.api("GET", "/api/hardware")["messages"][:15]
                    image.dire(json.dumps(messages, ensure_ascii=False, indent=1))
                    raise
                image.dire(f"  s'entend sur {sortie}")
                # La notification suivante attend la fin de celle-ci.
                for rappel in appareil.api("GET", "/api/reminders"):
                    appareil.api("DELETE", f"/api/reminders/{rappel['id']}")
                time.sleep(8)
    image.dire("RÉUSSI : le son de l'image")


if __name__ == "__main__":
    main()
