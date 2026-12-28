#!/usr/bin/env python3
"""Refait la police de l'écran : Inter, avec des chiffres de même largeur par défaut.

    scripts/chiffres-fixes.py DOSSIER_DES_INTER    # pip install fonttools

Une heure, un minuteur ou un pourcentage qui change ne déplace alors plus rien. Slint ne sait
pas demander ces chiffres (« tnum »), que la police contient déjà : ils prennent ici la place
des autres. Rien d'autre ne change que le nom, pour ne pas la confondre avec l'originale.
Les fichiers d'Inter sont ceux de slint-kit, `ui/fonts` dans `slint-kit-slint`.
"""
import pathlib
import shutil
import sys

from fontTools.ttLib import TTFont

SORTIE = pathlib.Path(__file__).resolve().parent.parent / "crates/ui/fonts"
NOM = "Inter Albert"

if len(sys.argv) != 2:
    sys.exit(__doc__)
source = pathlib.Path(sys.argv[1])
SORTIE.mkdir(exist_ok=True)
for graisse in ("Regular", "Medium", "SemiBold", "Bold"):
    police = TTFont(source / f"Inter-{graisse}.ttf")
    regles = police["GSUB"].table
    fixes = {}
    for option in regles.FeatureList.FeatureRecord:
        if option.FeatureTag == "tnum":
            for numero in option.Feature.LookupListIndex:
                for partie in regles.LookupList.Lookup[numero].SubTable:
                    fixes |= getattr(partie, "ExtSubTable", partie).mapping
    largeurs = set()
    for table in police["cmap"].tables:
        for chiffre in range(ord("0"), ord("9") + 1):
            if chiffre in table.cmap:
                # Déjà fait dans une table partagée, il n'a plus de remplaçant.
                table.cmap[chiffre] = fixes.get(table.cmap[chiffre], table.cmap[chiffre])
                largeurs.add(police["hmtx"][table.cmap[chiffre]][0])
    if len(largeurs) != 1:
        sys.exit(f"{graisse} : chiffres de largeurs différentes, {largeurs}")
    for ligne in police["name"].names:
        # Famille, nom complet, nom PostScript et famille typographique.
        if ligne.nameID in (1, 3, 4, 6, 16):
            nom = NOM.replace(" ", "") if ligne.nameID == 6 else NOM
            ligne.string = ligne.toUnicode().replace("Inter", nom, 1)
    police.save(SORTIE / f"InterAlbert-{graisse}.ttf")
    print(f"{graisse} : chiffres de {largeurs.pop()} unités")
shutil.copy(source / "Inter-OFL.txt", SORTIE / "OFL.txt")
