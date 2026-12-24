#!/usr/bin/env python3
"""Reporte le minutage d'un nouveau film sur ses légendes traduites.

    scripts/legendes.py NOUVEAU.vtt

NOUVEAU.vtt est écrit par « scripts/demo.sh film ». Chaque légende française garde sa
traduction, à son nouveau moment. Une légende nouvelle ou modifiée est laissée en
français, listée, et le script finit en erreur : traduis-la dans serveur/site/video.*.vtt.
"""
import pathlib
import re
import sys

SITE = pathlib.Path(__file__).resolve().parent.parent / "serveur/site"
LANGUES = ("en", "es", "it", "pt")


def lire(chemin):
    blocs = re.split(r"\n\s*\n", pathlib.Path(chemin).read_text().strip())[1:]
    return [tuple(bloc.split("\n", 1)) for bloc in blocs]


if len(sys.argv) != 2:
    sys.exit(__doc__)
nouveau = lire(sys.argv[1])
ancien = [texte for _, texte in lire(SITE / "video.fr.vtt")]
manque = []
for langue in LANGUES:
    traduites = [texte for _, texte in lire(SITE / f"video.{langue}.vtt")]
    if len(traduites) != len(ancien):
        sys.exit(f"video.{langue}.vtt n'a pas autant de légendes que video.fr.vtt")
    # Un même texte peut revenir : ses traductions sont reprises dans l'ordre.
    connues = {}
    for francais, traduite in zip(ancien, traduites):
        connues.setdefault(francais, []).append(traduite)
    sortie = ["WEBVTT\n"]
    for quand, francais in nouveau:
        reste = connues.get(francais)
        # Restée en français après un passage précédent : toujours à traduire.
        if not reste or reste[0] == francais:
            manque.append((langue, quand, francais))
        texte = (reste.pop(0) if len(reste) > 1 else reste[0]) if reste else francais
        sortie.append(f"{quand}\n{texte}\n")
    (SITE / f"video.{langue}.vtt").write_text("\n".join(sortie))
(SITE / "video.fr.vtt").write_text("\n".join(["WEBVTT\n", *(f"{q}\n{t}\n" for q, t in nouveau)]))
for langue, quand, francais in manque:
    print(f"À traduire ({langue}) {quand.split()[0]} : {francais.replace(chr(10), ' / ')}", file=sys.stderr)
sys.exit(bool(manque))
