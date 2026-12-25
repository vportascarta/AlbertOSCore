#!/usr/bin/env python3
"""Reprend les icônes Lucide de slint-kit pour les widgets des modules.

    python3 scripts/icones.py

Écrit crates/core/src/icons.tsv (nom, traits, remplissage), puis, dans le
dépôt AlbertOSModules, docs/icones.md et docs/images/icones.svg. À relancer après une mise à jour de slint-kit.
"""
import os
import re
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
MODULES = Path(os.environ.get("ALBERTOS_MODULES", ROOT.parent / "AlbertOSModules"))
SOURCES = sorted(Path.home().glob(".cargo/registry/src/*/slint-kit-slint-*/ui/icons/lucide/all.slint"))
PATTERN = re.compile(
    r'public pure function ([a-z0-9-]+)\(\) -> IconGlyph \{ return \{ stroke: "([^"]*)", fill: "([^"]*)", viewbox: 24 \}; \}'
)
# Les plus utiles à la maison, avec leur sens.
USEFUL = {
    "Lecture et son": {
        "play": "Lire", "pause": "Pause", "square": "Arrêter", "skip-back": "Précédent", "skip-forward": "Suivant",
        "rewind": "Reculer", "fast-forward": "Avancer", "shuffle": "Ordre aléatoire", "repeat": "Répéter",
        "volume-x": "Couper le son", "volume-1": "Baisser le son", "volume-2": "Monter le son", "mic": "Micro",
        "mic-off": "Micro coupé", "headphones": "Casque", "speaker": "Enceinte", "radio": "Radio", "tv": "Télévision",
    },
    "Lumière et énergie": {
        "lightbulb": "Lampe", "lightbulb-off": "Lampe éteinte", "lamp": "Lampe sur pied", "lamp-ceiling": "Plafonnier",
        "sun": "Jour, luminosité", "sun-dim": "Lumière douce", "moon": "Nuit", "palette": "Couleur", "power": "Marche ou arrêt",
        "plug": "Prise", "zap": "Électricité", "battery": "Batterie", "gauge": "Consommation",
    },
    "Climat": {
        "thermometer": "Température", "snowflake": "Froid", "flame": "Chaleur", "heater": "Radiateur", "fan": "Ventilateur",
        "air-vent": "Climatiseur", "wind": "Vent", "droplets": "Humidité", "cloud": "Nuage", "cloud-rain": "Pluie",
        "cloud-snow": "Neige", "umbrella": "Parapluie", "leaf": "Mode éco",
    },
    "Maison et sécurité": {
        "house": "Maison", "door-open": "Porte ouverte", "door-closed": "Porte fermée", "lock": "Verrouiller",
        "lock-open": "Déverrouiller", "blinds": "Stores", "warehouse": "Garage", "shield": "Alarme", "shield-off": "Alarme coupée",
        "camera": "Caméra", "bell": "Sonnerie", "bell-off": "Sonnerie coupée", "key-round": "Clé", "bed": "Chambre", "sofa": "Salon",
        "cooking-pot": "Cuisine", "bath": "Salle de bain", "washing-machine": "Lave-linge", "bot": "Aspirateur robot", "car": "Voiture",
        "baby": "Bébé", "paw-print": "Animal", "flower": "Plante", "trash": "Poubelles",
    },
    "Commandes": {
        "plus": "Plus", "minus": "Moins", "arrow-up": "Vers le haut", "arrow-down": "Vers le bas", "arrow-left": "Vers la gauche",
        "arrow-right": "Vers la droite", "check": "Valider", "x": "Fermer, annuler", "refresh-cw": "Actualiser",
        "rotate-ccw": "Revenir", "heart": "Aimer", "star": "Favori", "timer": "Minuteur", "calendar": "Agenda",
        "phone": "Appeler", "mail": "Courriel", "settings": "Réglages", "info": "Renseignement", "triangle-alert": "Attention",
    },
}

if not SOURCES:
    raise SystemExit("slint-kit absent : lance d'abord « cargo fetch »")
icons = {name: (stroke, fill) for name, stroke, fill in PATTERN.findall(SOURCES[-1].read_text())}
total = SOURCES[-1].read_text().count("public pure function")
if len(icons) != total:
    raise SystemExit(f"{total - len(icons)} icônes illisibles : la forme du fichier a changé")
unknown = [name for group in USEFUL.values() for name in group if name not in icons]
if unknown:
    raise SystemExit(f"icônes disparues : {', '.join(unknown)}")
# Trié par octets : le programme y cherche par moitiés.
names = sorted(icons)
(ROOT / "crates/core/src/icons.tsv").write_text("".join(f"{name}\t{icons[name][0]}\t{icons[name][1]}\n" for name in names))

page = [f"""# Icônes des modules

Un bouton ou un curseur du widget [`controls`](modules.md#les-widgets) accepte les {len(names)} icônes de [Lucide](https://lucide.dev/icons), par leur nom exact :

```json
{{ "id": "pause", "icon": "pause", "label": "Mettre en pause" }}
```

Cherche une image par mot-clé sur [lucide.dev/icons](https://lucide.dev/icons). Un nom inconnu fait refuser le widget, et `albertos module` dit lequel.

## Les plus utiles à la maison

![Planche des icônes les plus utiles](images/icones.svg)
"""]
for title, group in USEFUL.items():
    page.append(f"### {title}\n\n| Nom | Sens |\n| --- | --- |")
    page.append("\n".join(f"| `{name}` | {meaning} |" for name, meaning in group.items()) + "\n")
page.append("## Toutes les icônes\n")
for letter in sorted({name[0] for name in names}):
    page.append(f"**{letter.upper()}** : " + ", ".join(f"`{name}`" for name in names if name[0] == letter) + "\n")
(MODULES / "docs/icones.md").write_text("\n".join(page))

# Planche : fond clair, lisible dans un lecteur sombre comme clair.
columns, cell, height = 8, 130, 84
shown = [name for group in USEFUL.values() for name in group]
rows = -(-len(shown) // columns)
svg = [f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {columns * cell} {rows * height}" font-family="sans-serif" font-size="12" text-anchor="middle">',
       '<rect width="100%" height="100%" rx="12" fill="#ffffff"/>']
for index, name in enumerate(shown):
    x, y = index % columns * cell, index // columns * height
    stroke, fill = icons[name]
    svg.append(f'<g transform="translate({x + cell / 2 - 16} {y + 14}) scale(1.333)" fill="none" stroke="#17202c" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="{stroke}"/>'
               + (f'<path d="{fill}" fill="#17202c" stroke="none"/>' if fill else "") + "</g>")
    svg.append(f'<text x="{x + cell / 2}" y="{y + 66}" fill="#505e74">{name}</text>')
svg.append("</svg>")
(MODULES / "docs/images/icones.svg").write_text("\n".join(svg) + "\n")
print(f"{len(names)} icônes")
