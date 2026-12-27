#!/usr/bin/env python3
"""Essaie dans QEMU la voix dans l'appareil, avec l'image qui vient d'être construite.

    scripts/essayer-voix.py [--complet]

Sans modèle choisi, le programme des moteurs ne tourne pas. Une voix et un mot de réveil se
téléchargent de leur source, puis il démarre et reste en marche ; un mot ajouté à la main
garde son texte ; la voix suit la langue ; sans modèle, il s'arrête. --complet ajoute la
transcription, 800 Mo. Demande Internet. QEMU n'a pas de son : parler et écouter s'essaient
sur un vrai appareil. Compte deux minutes, cinq avec --complet.
"""
import importlib.util
import json
import pathlib
import sys
import tempfile
import time
import urllib.parse
import urllib.request

ICI = pathlib.Path(__file__).resolve().parent
sys.dont_write_bytecode = True
modele = importlib.util.spec_from_file_location("image", ICI / "essayer-image.py")
image = importlib.util.module_from_spec(modele)
modele.loader.exec_module(image)
MOT = "https://github.com/dscripka/openWakeWord/releases/download/v0.5.1/hey_mycroft_v0.1.onnx"


class Appareil(image.Appareil):
    memoire = "4G"

    def choisir(self, **choix):
        reglages = self.api("GET", "/api/config")
        reglages["local"].update(choix)
        self.api("PUT", "/api/config", reglages)

    def modeles(self):
        return {modele["id"]: modele for modele in self.api("GET", "/api/voice")}

    def moteurs(self):
        services = self.api("GET", "/api/hardware")["services"]
        return [service for service in services if service["name"].startswith("albertos-engines@") and service["active"] == "active"]

    def installes(self, *noms):
        connus = self.modeles()
        for nom in noms:
            if connus[nom]["state"] == "failed":
                sys.exit(f"ÉCHEC : {nom} : {connus[nom]['message']}")
        return all(connus[nom]["state"] == "installed" for nom in noms)


def tient(appareil, duree=12):
    """Le même programme tourne encore après `duree` secondes."""
    avant = image.attendre("les moteurs ne démarrent pas", appareil.moteurs, 60)
    time.sleep(duree)
    apres = appareil.moteurs()
    if [service["name"] for service in avant] != [service["name"] for service in apres]:
        sys.exit(f"ÉCHEC : les moteurs redémarrent : {avant} puis {apres}")
    image.dire(f"  en marche : {json.dumps(apres, ensure_ascii=False)}")


def main():
    complet = "--complet" in sys.argv[1:]
    with tempfile.TemporaryDirectory(prefix="essai-", dir=image.RACINE / "output") as dossier:
        with Appareil(image.IMAGES / "albertos-x86_64.img", pathlib.Path(dossier)) as appareil:
            image.dire(f"Appareil neuf en {appareil.demarrer()['version']}")
            if appareil.moteurs():
                sys.exit("ÉCHEC : les moteurs tournent sans modèle choisi")
            image.dire("  aucun modèle : moteurs arrêtés")

            appareil.choisir(voice="fr_FR-siwis-medium", word="hey_jarvis")
            image.attendre("les modèles n'arrivent pas",
                           lambda: appareil.installes("fr_FR-siwis-medium", "hey_jarvis"), 180)
            image.dire("  voix et mot de réveil téléchargés")
            tient(appareil)

            if complet:
                appareil.choisir(speech="fluid-speech-pro")
                image.attendre("la transcription n'arrive pas", lambda: appareil.installes("fluid-speech-pro"), 900)
                image.dire("  transcription téléchargée")
                tient(appareil, 25)

            contenu = urllib.request.urlopen(MOT, timeout=60).read()
            demande = urllib.request.Request(
                f"https://127.0.0.1:{appareil.port}/api/voice/words/{urllib.parse.quote('OK Albert')}", contenu, method="PUT")
            with appareil.web.open(demande, timeout=60) as reponse:
                mot = json.loads(reponse.read())["id"]
            if appareil.modeles()[mot]["name"] != "OK Albert":
                sys.exit("ÉCHEC : le mot ajouté a perdu son texte")
            appareil.choisir(word=mot)
            time.sleep(3)
            tient(appareil)
            image.dire("  mot de réveil ajouté à la main, avec son texte")

            reglages = appareil.api("GET", "/api/config")
            reglages["language"] = "it"
            appareil.api("PUT", "/api/config", reglages)
            if appareil.api("GET", "/api/config")["local"]["voice"] != "it_IT-paola-medium":
                sys.exit("ÉCHEC : la voix ne suit pas la langue")
            image.attendre("la voix italienne n'arrive pas", lambda: appareil.installes("it_IT-paola-medium"), 120)
            tient(appareil)
            image.dire("  la voix a suivi la langue")
            appareil.photo("essai-voix.png")

            appareil.choisir(speech="", voice="", word="")
            image.attendre("les moteurs ne s'arrêtent pas", lambda: not appareil.moteurs(), 30)
            image.dire("  plus aucun modèle : moteurs arrêtés")
            messages = appareil.api("GET", "/api/hardware")["messages"]
            for message in messages:
                if "engines" in json.dumps(message):
                    image.dire(f"  à relire : {json.dumps(message, ensure_ascii=False)}")
    image.dire("RÉUSSI : la voix dans l'appareil")


if __name__ == "__main__":
    main()
