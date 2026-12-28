#!/usr/bin/env python3
"""Essaie dans QEMU le nom de l'appareil et son dossier partagé.

    python3 scripts/essayer-partage.py        # pip install smbprotocol

1. Deux appareils neufs sur le même réseau portent le même nom : l'un des deux le dit.
2. Renommé, un appareil répond à son nouveau nom, et le garde après un redémarrage.
3. Le dossier est fermé au départ. Ouvert, il prend un fichier avec le bon mot de passe,
   refuse le mauvais, s'arrête à sa limite, et montre ce fichier dans la page Média.
4. Refermé, le port 445 ne répond plus.

Rien n'est envoyé. Compte trois minutes.
"""
import importlib.util
import os
import pathlib
import sys
import tempfile
import time

import smbclient
import smbprotocol.exceptions

ICI = pathlib.Path(__file__).resolve().parent
sys.dont_write_bytecode = True
modele = importlib.util.spec_from_file_location("image", ICI / "essayer-image.py")
image = importlib.util.module_from_spec(modele)
modele.loader.exec_module(image)
SECRET = "essai-partage-42"
CABLE = image.port_libre()


class Appareil(image.Appareil):
    """Avec une seconde carte pour le port 445, et une troisième reliée à l'autre appareil.

    Un vrai câble, et non un réseau partagé de QEMU : celui-ci rend à chacun ses propres
    annonces, et l'appareil se croirait en double.
    """

    bout = "listen"

    def lancer(self):
        if not hasattr(self, "partage"):
            self.partage = image.port_libre()
        octet = 1 + self.port % 250
        self.materiel = (
            "-netdev", f"user,id=smb,net=10.9.0.0/24,hostfwd=tcp:127.0.0.1:{self.partage}-:445",
            "-device", "virtio-net-pci,netdev=smb",
            "-netdev", f"socket,id=cable,{self.bout}=127.0.0.1:{CABLE}",
            "-device", f"virtio-net-pci,netdev=cable,mac=52:54:00:44:55:{octet:02x}",
        )
        super().lancer()

    def regler(self, partie, valeur):
        reglages = self.api("GET", "/api/config")
        if isinstance(valeur, dict):
            reglages[partie].update(valeur)
        else:
            reglages[partie] = valeur
        self.api("PUT", "/api/config", reglages)

    def etat(self):
        return self.api("GET", "/api/device")["share"]

    def ouvrir(self, secret):
        smbclient.reset_connection_cache()
        smbclient.register_session("127.0.0.1", username="media", password=secret, port=self.partage, connection_timeout=10)

    def ecoute(self):
        """Vrai si un serveur répond : QEMU, lui, accepte toujours la connexion."""
        try:
            self.ouvrir(SECRET)
        except (OSError, ValueError, smbprotocol.exceptions.SMBException):
            return False
        return True


class Voisin(Appareil):
    bout = "connect"


def main():
    with tempfile.TemporaryDirectory(prefix="essai-", dir=image.RACINE / "output") as dossier:
        dossiers = [pathlib.Path(dossier) / nom for nom in ("a", "b")]
        for chemin in dossiers:
            chemin.mkdir()
        neuve = image.IMAGES / "albertos-x86_64.img"
        with Appareil(neuve, dossiers[0]) as un:
            image.dire(f"Appareil neuf en {un.demarrer()['version']}")
            # « albertos » peut être pris par un vrai appareil de la maison : QEMU le laisse répondre.
            # Sans chiffre à la fin : systemd changerait ce numéro au lieu d'en ajouter un.
            nom = "essai-" + "".join(chr(ord("a") + int(chiffre)) for chiffre in str(os.getpid()))
            un.regler("name", nom)
            image.attendre("le nom n'est pas annoncé", lambda: un.etat()["host"] == nom, 30)
            with Voisin(neuve, dossiers[1]) as autre:
                autre.demarrer()
                autre.regler("name", nom)
                noms = image.attendre("aucun des deux n'a changé de nom", lambda: (
                    lambda paire: len(set(paire)) == 2 and all(n.startswith(nom) for n in paire) and paire)([un.etat()["host"], autre.etat()["host"]]), 60)
                image.dire(f"Deux appareils du même nom répondent à : {noms[0]}.local et {noms[1]}.local")
            un.regler("name", "Cuisine d’été")
            image.attendre("le nouveau nom n'est pas annoncé", lambda: un.etat()["host"] == "cuisine-d-ete", 30)
            image.dire("Renommé : cuisine-d-ete.local")

            assert not un.etat()["open"] and not un.ecoute(), "le dossier devrait être fermé"
            un.regler("share", {"enabled": True, "password": SECRET, "limit": 1})
            etat = image.attendre("le dossier ne s'ouvre pas", lambda: (lambda e: (e["open"] or e["message"]) and e)(un.etat()), 40)
            assert etat["open"], etat["message"]
            image.attendre("le partage ne répond pas", un.ecoute, 20)
            limite = un.etat()["limit"] / 1048576
            image.dire(f"Ouvert, avec une place de {limite:.2f} Go")
            assert 0.9 < limite < 1.1, limite
            try:
                un.ouvrir("mauvais-mot-de-passe")
                sys.exit("ÉCHEC : un mauvais mot de passe est accepté")
            except (ValueError, smbprotocol.exceptions.SMBException):
                pass
            un.ouvrir(SECRET)
            racine = r"\\127.0.0.1\media"
            smbclient.mkdir(rf"{racine}\Vacances", port=un.partage)
            image_jpeg = (image.RACINE / "crates/demo/assets/photo.jpg")
            contenu = image_jpeg.read_bytes() if image_jpeg.exists() else b"\xff\xd8essai\xff\xd9"
            with smbclient.open_file(rf"{racine}\Vacances\plage.jpg", mode="wb", port=un.partage) as fichier:
                fichier.write(contenu)
            assert smbclient.listdir(rf"{racine}\Vacances", port=un.partage) == ["plage.jpg"]
            image.dire("Un fichier déposé, et le mauvais mot de passe refusé")
            ecrit, plein = 0, False
            try:
                with smbclient.open_file(rf"{racine}\gros.bin", mode="wb", port=un.partage) as fichier:
                    while ecrit < 1400:
                        fichier.write(os.urandom(1 << 20) * 8)
                        ecrit += 8
            except (OSError, smbprotocol.exceptions.SMBException):
                plein = True
            assert plein and 900 < ecrit < 1100, f"la limite n'arrête rien : {ecrit} Mo écrits"
            image.dire(f"Arrêté à sa limite, après {ecrit} Mo")
            smbclient.remove(rf"{racine}\gros.bin", port=un.partage)

            # QEMU rend le disque de l'ordinateur responsable de tout ce qu'il a gardé en
            # mémoire : un disque USB met plus de dix secondes à écrire ce gigaoctet.
            debut = time.monotonic()
            os.sync()
            vide = time.monotonic() - debut
            debut = time.monotonic()
            un.regler("share", {"enabled": False})
            image.dire(f"Réglage enregistré en {time.monotonic() - debut:.1f} s, une fois le disque d'ici vidé en {vide:.0f} s")
            image.attendre("le dossier ne se referme pas", lambda: not un.etat()["open"], 30)
            assert not un.ecoute(), "le port 445 répond encore"
            image.dire("Refermé")
            un.api("POST", "/api/device/restart")
            time.sleep(8)
            image.attendre("l'appareil ne revient pas", un.entrer, 90)
            image.attendre("le nom est perdu", lambda: un.etat()["host"] == "cuisine-d-ete", 40)
            pannes = [s["name"] for s in un.api("GET", "/api/hardware")["services"] if s["active"] == "failed"]
            assert not pannes, f"services en échec : {pannes}"
            image.dire("Le nom survit au redémarrage, aucun service en échec")
    image.dire("RÉUSSI")


if __name__ == "__main__":
    main()
