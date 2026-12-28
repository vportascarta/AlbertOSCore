#!/usr/bin/env python3
"""Essaie une vraie caméra avec le ffmpeg de l'image, sans démarrer l'image.

    scripts/essayer-camera.py ADRESSE...
    scripts/essayer-camera.py rtsp://192.168.1.49:554/stream1

Demande le compte et le mot de passe, sans l'afficher ni le garder ; ne les mets pas dans
l'adresse. Prend une image de chaque flux, dans un dossier temporaire, et dit le temps qu'il
a fallu. Le résultat peut être partagé : le compte et le mot de passe y sont masqués.
"""
import getpass
import pathlib
import subprocess
import sys
import tempfile
import time
import urllib.parse

CIBLE = pathlib.Path(__file__).resolve().parent.parent / "output/x86_64/target"
FFMPEG = [str(CIBLE / "lib/ld-linux-x86-64.so.2"), "--library-path", f"{CIBLE}/lib:{CIBLE}/usr/lib",
          str(CIBLE / "usr/bin/ffmpeg")]


def main():
    adresses = sys.argv[1:]
    if not adresses or any(a.startswith("-") for a in adresses):
        sys.exit(__doc__)
    if not (CIBLE / "usr/bin/ffmpeg").exists():
        sys.exit("Aucune image construite avec ffmpeg : scripts/build.sh x86_64")
    compte = input("Compte de la caméra : ")
    secret = getpass.getpass("Mot de passe : ")
    codes = [urllib.parse.quote(texte, safe="") for texte in (compte, secret)]

    def masquer(texte):
        for cache in sorted({compte, secret, *codes} - {""}, key=len, reverse=True):
            texte = texte.replace(cache, "***")
        return texte

    dossier = pathlib.Path(tempfile.mkdtemp(prefix="camera-"))
    erreurs = 0
    for rang, adresse in enumerate(adresses, 1):
        morceaux = urllib.parse.urlsplit(adresse)
        if "@" in morceaux.netloc:
            sys.exit("Retire le compte et le mot de passe de l'adresse : ils sont demandés à part.")
        complete = morceaux._replace(netloc=f"{codes[0]}:{codes[1]}@{morceaux.netloc}").geturl()
        transport = ["-rtsp_transport", "tcp"] if morceaux.scheme.startswith("rtsp") else []
        image = dossier / f"image-{rang}.jpg"
        debut = time.monotonic()
        try:
            fait = subprocess.run([*FFMPEG, "-hide_banner", *transport, "-i", complete, "-frames:v", "1",
                                   "-c:v", "mjpeg", "-f", "image2", "-update", "1", str(image)],
                                  stdin=subprocess.DEVNULL, capture_output=True, timeout=30)
            sortie, reussi = fait.stderr.decode(errors="replace"), fait.returncode == 0 and image.exists()
        except subprocess.TimeoutExpired:
            sortie, reussi = "aucune image après 30 s", False
        duree = time.monotonic() - debut
        erreurs += not reussi
        print(f"{'ok    ' if reussi else 'ERREUR'} {adresse}  {duree:.1f} s")
        lignes = [ligne.strip() for ligne in sortie.splitlines()]
        entree = lignes[:next((n for n, ligne in enumerate(lignes) if ligne.startswith("Output #")), None)]
        flux = [ligne for ligne in entree if ligne.startswith("Stream #") and "->" not in ligne]
        for ligne in flux if reussi else lignes[-4:]:
            print("      ", masquer(ligne))
    print(f"Images : {dossier}")
    sys.exit(1 if erreurs else 0)


main()
