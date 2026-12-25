#!/usr/bin/env python3
"""Coupe le courant à chaque écriture pendant qu'albertos-chargeur remplace grub.cfg.

    scripts/essayer-chargeur.py

Sans grub.cfg valable, un appareil ne démarre plus. Le vrai noyau et le vrai script de
l'image construite remplacent donc un ancien grub.cfg dans QEMU, qui note chaque écriture du
disque. On refait ensuite le disque tel qu'une coupure l'aurait laissé : après chaque
écriture, et en perdant celles que le disque n'avait pas encore confirmées. Chaque fois,
grub.cfg doit être entier, l'ancien ou le nouveau, et le programme de démarrage intact.
Compte moins d'une minute.
"""
import pathlib
import shutil
import struct
import subprocess
import sys
import tempfile
import threading

RACINE = pathlib.Path(__file__).resolve().parent.parent
IMAGES = RACINE / "output/x86_64/images"
NOUVEAU = (RACINE / "br2-external/board/x86_64/grub.cfg").read_bytes()
# Plus long que le nouveau, et d'une autre taille : un mélange des deux se verrait.
ANCIEN = b"# Ancien fichier\n" + b"".join(b"# ligne %d de l'ancien\n" % n for n in range(400))
SECTEUR = 512
VIDAGE, ABANDON, MARQUE = 1, 4, 8


def lire(disque, nom):
    fait = subprocess.run(["mtype", "-i", disque, f"::/EFI/BOOT/{nom}"], capture_output=True)
    return fait.stdout if fait.returncode == 0 else None


def remplacer(dossier):
    """Lance le script dans QEMU ; rend le journal des écritures."""
    journal = dossier / "journal"
    journal.touch()
    ordres = "\n".join([
        "mount -t proc proc /proc",
        "mount -t vfat -o umask=0077,sync,nodev,nosuid,noexec /dev/vdb /efi",
        "albertos-chargeur && echo CHARGEUR''-REUSSI",
        # Sans systemd, « poweroff » ne marche pas.
        "umount /efi; sync; echo o > /proc/sysrq-trigger", ""])
    qemu = subprocess.Popen([
        "qemu-system-x86_64", "-enable-kvm", "-cpu", "host", "-m", "1G", "-display", "none", "-monitor", "none",
        "-serial", "stdio", "-no-reboot", "-kernel", IMAGES / "bzImage",
        "-append", "root=/dev/vda ro rootfstype=squashfs init=/bin/sh console=ttyS0 quiet panic=-1",
        # Dans cet ordre : la racine est vda, la partition de démarrage vdb.
        "-blockdev", f"driver=file,node-name=racine,read-only=on,filename={IMAGES}/rootfs.squashfs",
        "-device", "virtio-blk-pci,drive=racine",
        "-blockdev", f"driver=file,node-name=esp,filename={dossier}/esp",
        "-blockdev", f"driver=file,node-name=notes,filename={journal}",
        "-blockdev", "driver=blklogwrites,node-name=suivi,file=esp,log=notes",
        "-device", "virtio-blk-pci,drive=suivi",
    ], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
    veille = threading.Timer(40, qemu.kill)
    veille.start()
    try:
        # Le terminal garde ce qui arrive avant que le shell soit prêt, sauf au tout début.
        lu = b""
        while b"# " not in lu:
            morceau = qemu.stdout.read1(4096)
            if not morceau:
                sys.exit(f"ÉCHEC : le noyau ne démarre pas\n{lu.decode(errors='replace')}")
            lu += morceau
        suite = qemu.communicate(ordres.encode())[0]
    finally:
        veille.cancel()
        qemu.kill()
    if b"CHARGEUR-REUSSI" not in suite:
        sys.exit(f"ÉCHEC : albertos-chargeur\n{suite.decode(errors='replace')}")
    return journal.read_bytes()


def ecritures(journal):
    """Rend (position, octets) pour une écriture, ou None quand le disque a tout confirmé."""
    magie, _, nombre, taille = struct.unpack_from("<QQQI", journal)
    if magie != 0x6A736677736872:
        sys.exit("ÉCHEC : journal illisible")
    place = taille
    for _ in range(nombre):
        secteur, combien, drapeaux, _ = struct.unpack_from("<QQQQ", journal, place)
        place += taille
        if drapeaux & VIDAGE:
            yield None
        if drapeaux & (ABANDON | MARQUE) or not combien:
            continue
        longueur = combien * taille
        yield secteur * taille, journal[place:place + longueur]
        place += longueur


def main():
    if not shutil.which("mtype"):
        sys.exit("mtools est absent")
    with tempfile.TemporaryDirectory(prefix="essai-", dir=RACINE / "output") as dossier:
        dossier = pathlib.Path(dossier)
        esp, essai = dossier / "esp", dossier / "coupure"
        shutil.copy(IMAGES / "esp.vfat", esp)
        (dossier / "ancien").write_bytes(ANCIEN)
        subprocess.run(["mcopy", "-o", "-i", esp, dossier / "ancien", "::/EFI/BOOT/grub.cfg"], check=True)
        depart = esp.read_bytes()
        demarrage = lire(esp, "bootx64.efi")
        etapes = list(ecritures(remplacer(dossier)))
        if lire(esp, "grub.cfg") != NOUVEAU:
            sys.exit("ÉCHEC : grub.cfg n'a pas été remplacé")

        shutil.copy(esp, essai)
        vus, essais = {"ancien": 0, "nouveau": 0}, 0

        def verifier(base, faites):
            nonlocal essais
            with essai.open("r+b") as disque:
                for position, octets in faites:
                    disque.seek(position)
                    disque.write(octets)
            contenu = lire(essai, "grub.cfg")
            etat = {ANCIEN: "ancien", NOUVEAU: "nouveau"}.get(contenu)
            if not etat or lire(essai, "bootx64.efi") != demarrage:
                shutil.copy(essai, RACINE / "output/coupure-ratee.vfat")
                sys.exit("ÉCHEC : une coupure abîme le démarrage (output/coupure-ratee.vfat)")
            vus[etat] += 1
            essais += 1
            # Remet ce que cette coupure a changé.
            with essai.open("r+b") as disque:
                for position, octets in faites:
                    disque.seek(position)
                    disque.write(base[position:position + len(octets)])

        base, attente = bytearray(depart), []
        essai.write_bytes(base)
        for etape in [*etapes, None]:
            if etape is None:
                for position, octets in attente:
                    base[position:position + len(octets)] = octets
                attente = []
                essai.write_bytes(base)
                verifier(base, [])
                continue
            attente.append(etape)
            verifier(base, attente)
            for perdue in range(len(attente) - 1):
                verifier(base, attente[:perdue] + attente[perdue + 1:])
        if bytes(base) != esp.read_bytes():
            sys.exit("ÉCHEC : le journal ne redonne pas le disque final")
        combien = sum(etape is not None for etape in etapes)
        if not combien or not all(vus.values()):
            sys.exit(f"ÉCHEC : l'essai n'a rien prouvé ({combien} écritures, {vus})")
        print(f"RÉUSSI : {combien} écritures, {essais} coupures, grub.cfg toujours entier ({vus})")


if __name__ == "__main__":
    main()
