#!/usr/bin/env python3
"""Vérifie dans QEMU que l'appareil garde son identité auprès du routeur.

    scripts/essayer-adresse.py

Le routeur donne une adresse à qui se présente. Une identité tirée au hasard à chaque démarrage
ferait changer l'adresse de l'administration. La machine ne se dit pas virtuelle : systemd lui
donnerait sinon une identité stable, qu'un vrai PC n'a pas. Compte une minute.
"""
import importlib.util
import pathlib
import struct
import sys
import tempfile

charge = importlib.util.spec_from_file_location("image", pathlib.Path(__file__).with_name("essayer-image.py"))
image = importlib.util.module_from_spec(charge)
charge.loader.exec_module(image)

DEMARRAGES = 3
ETHERNET, IPV4, UDP = 14, b"\x08\x00", 17
DEMANDE_DHCP = b"\x00\x44\x00\x43"
OPTIONS, IDENTITE, FIN = 282, 61, 255


class Appareil(image.Appareil):
    processeur = "host,-hypervisor"
    numero = 0

    def lancer(self):
        self.numero += 1
        super().lancer()

    @property
    def capture(self):
        return self.dossier / f"reseau-{self.numero}.pcap"

    @property
    def materiel(self):
        return ("-object", f"filter-dump,id=capture,netdev=n,file={self.capture}")

    def identite(self):
        """Carte et identité de la première demande d'adresse de ce démarrage."""
        contenu, place = self.capture.read_bytes(), 24
        while place + 16 <= len(contenu):
            taille = struct.unpack("<I", contenu[place + 8:place + 12])[0]
            paquet = contenu[place + 16:place + 16 + taille]
            place += 16 + taille
            if paquet[12:14] != IPV4 or paquet[23:24] != bytes([UDP]) or paquet[34:38] != DEMANDE_DHCP:
                continue
            options, ici = paquet[OPTIONS:], 0
            while ici + 1 < len(options) and options[ici] != FIN:
                if options[ici] == 0:
                    ici += 1
                    continue
                longueur = options[ici + 1]
                if options[ici] == IDENTITE:
                    return paquet[70:76].hex(":"), options[ici + 2:ici + 2 + longueur].hex(":")
                ici += 2 + longueur
        return None


def main():
    vues = set()
    with tempfile.TemporaryDirectory(prefix="essai-", dir=image.RACINE / "output") as dossier:
        with Appareil(image.IMAGES / "albertos-x86_64.img", pathlib.Path(dossier)) as appareil:
            for numero in range(1, DEMARRAGES + 1):
                if numero > 1:
                    appareil.qemu.kill()
                    appareil.qemu.wait()
                    appareil.lancer()
                carte, identite = image.attendre("l'appareil ne demande pas d'adresse", appareil.identite, 60)
                image.dire(f"  démarrage {numero} : carte {carte}, identité {identite}")
                vues.add(identite)
    if len(vues) > 1:
        sys.exit("ÉCHEC : l'identité change à chaque démarrage, l'adresse aussi peut changer")
    image.dire("RÉUSSI : le routeur reconnaît l'appareil")


if __name__ == "__main__":
    main()
