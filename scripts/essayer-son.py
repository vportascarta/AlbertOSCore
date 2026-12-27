#!/usr/bin/env python3
"""Essaie dans QEMU le son de l'image qui vient d'être construite, sur un haut-parleur USB.

    scripts/essayer-son.py

Un mot de réveil se télécharge, et la notification qui l'annonce doit s'entendre sur le
haut-parleur choisi dans la liste. La voix de l'appareil la lit ensuite, pendant que le mot de
réveil écoute un micro. QEMU enregistre ce qui sort dans un fichier : rien ne s'entend ici.
Demande Internet. Compte deux minutes.
"""
import array
import importlib.util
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
                "-device", "qemu-xhci", "-device", "usb-audio,audiodev=son",
                "-audiodev", "none,id=micro", "-device", "intel-hda", "-device", "hda-micro,audiodev=micro")

    def fort(self):
        """Échantillons bien audibles sortis jusqu'ici."""
        contenu = (self.dossier / "son.wav").read_bytes()[44:]
        return sum(abs(valeur) > 1000 for valeur in array.array("h", contenu[:len(contenu) // 2 * 2]))


def dire_messages(appareil):
    """Montre ce que le son, le micro et les moteurs ont signalé, et rend leur nombre."""
    mots = ("arecord", "audio", "micro", "haut-parleur", "moteur", "espeak", "réveil", "voix", "son ")
    messages = [message for message in appareil.api("GET", "/api/hardware")["messages"]
                if message["source"].startswith("albertos") and any(mot in message["text"].lower() for mot in mots)]
    for message in messages:
        image.dire(f"  signalé : {message['source']} : {message['text']}")
    return len(messages)


def main():
    with tempfile.TemporaryDirectory(prefix="essai-", dir=image.RACINE / "output") as dossier:
        with Appareil(image.IMAGES / "albertos-x86_64.img", pathlib.Path(dossier)) as appareil:
            etat = appareil.demarrer()
            image.dire(f"Appareil neuf en {etat['version']}")
            sorties = image.attendre("le haut-parleur USB n'est pas dans la liste", lambda: [
                nom for nom, titre in appareil.api("GET", "/api/device")["outputs"] if "USB" in titre], 30)
            entrees = [nom for nom, _ in appareil.api("GET", "/api/device")["inputs"] if nom != "default"]

            def regler(partie, **choix):
                reglages = appareil.api("GET", "/api/config")
                reglages[partie].update(choix)
                appareil.api("PUT", "/api/config", reglages)

            def annoncer(quoi, assez, delai=40):
                """Télécharge un mot de réveil, et attend que sa notification s'entende."""
                for rappel in appareil.api("GET", "/api/reminders"):
                    appareil.api("DELETE", f"/api/reminders/{rappel['id']}")
                avant = appareil.fort()
                appareil.api("DELETE", "/api/voice/alexa")
                appareil.api("POST", "/api/voice/alexa")
                try:
                    image.attendre(f"rien ne sort : {quoi}", lambda: appareil.fort() > avant + assez, delai)
                except SystemExit:
                    dire_messages(appareil)
                    raise
                time.sleep(8)
                return appareil.fort() - avant

            # De 22 h à 7 h, « Ne pas déranger » garderait la notification silencieuse.
            repos = appareil.api("GET", "/api/config")["notify"]["rest"]
            regler("notify", speak=False, rest={**repos, "mode": "off"})
            # La carte du micro passe avant l'USB : « default » serait la sienne, muette ici.
            regler("audio", output=sorties[0], input=entrees[0])
            carillon = annoncer(f"haut-parleur choisi, {sorties[0]}", 2000)
            image.dire(f"  s'entend sur {sorties[0]}")

            regler("local", voice="fr_FR-siwis-medium", word="hey_jarvis")
            image.attendre("la voix n'arrive pas", lambda: all(
                modele["state"] == "installed" for modele in appareil.api("GET", "/api/voice")
                if modele["id"] in ("fr_FR-siwis-medium", "hey_jarvis")), 120)
            time.sleep(10)
            regler("notify", speak=True)
            lue = annoncer("notification lue par la voix de l'appareil", carillon * 2)
            image.dire(f"  la voix de l'appareil la lit ({lue} échantillons audibles, contre {carillon} pour le son seul)")
            # Chaque changement coupe l'écoute du mot de réveil et la reprend aussitôt.
            for volume in (60, 50, 60, 50, 60, 50):
                regler("audio", input_volume=volume)
                time.sleep(1)
            if dire_messages(appareil):
                sys.exit("ÉCHEC : le son, le micro ou les moteurs se plaignent")
    image.dire("RÉUSSI : le son de l'image")


if __name__ == "__main__":
    main()
