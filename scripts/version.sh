#!/bin/sh
# Change le numéro de version de l'app et de l'OS : scripts/version.sh 0.4.0
#
# Une version d'essai porte un suffixe, 0.4.0-beta.1, et partage les nouveautés de la 0.4.0.
#
# La règle est dans AGENTS.md, « Versions ». Vérifie aussi que le site, dans le dépôt
# AlbertOSWebsite, dira ce qui change.
set -eu
nouvelle=${1:-}
echo "$nouvelle" | grep -qE '^[0-9]+\.[0-9]+\.[0-9]+(-beta\.[0-9]+)?$' || { sed -n 's/^# //p' "$0" >&2; exit 1; }
cd "$(dirname "$0")/.."
. scripts/voisin.sh
exiger "$site"
actuelle=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -n 1)
if [ "$nouvelle" != "$actuelle" ]; then
    # « ~ » passe avant tout pour GNU sort : 0.4.0-beta.1 vient alors avant 0.4.0.
    [ "$(printf '%s\n%s\n' "$actuelle" "$nouvelle" | tr - '~' | sort -V | tail -n 1 | tr '~' -)" = "$nouvelle" ] ||
        { echo "$nouvelle est plus ancienne que $actuelle : un appareil la refuserait." >&2; exit 1; }
    python3 - "$actuelle" "$nouvelle" <<'FIN'
import re, sys
avant, apres = (re.escape(sys.argv[1]), sys.argv[2])
nos = r'(name = "(?:albertos[\w-]*|wyoming)"\nversion = )"'
for fichier, motifs in {
    "Cargo.toml": [r'(\nversion = )"', r'(path = "crates/\w+", version = )"'],
    "crates/demo/Cargo.toml": [r'(path = "\.\./app", version = )"'],
    "Cargo.lock": [nos],
}.items():
    texte = open(fichier).read()
    for motif in motifs:
        texte, combien = re.subn(motif + avant + '"', rf'\g<1>"{apres}"', texte)
        if not combien:
            sys.exit(f"{fichier} : version {sys.argv[1]} introuvable")
    open(fichier, "w").write(texte)
FIN
    # Cargo garde les compilations de chaque ancienne version ; les dépendances restent.
    rm -rf target/debug/incremental target/debug/build/albertos* target/debug/build/wyoming
    echo "Version $actuelle -> $nouvelle"
fi
python3 - "${nouvelle%%-*}" "$site/site/nouveautes.json" <<'FIN'
import json, sys
notes = json.load(open(sys.argv[2])).get(sys.argv[1], {})
manque = [l for l in ("fr", "en", "es", "it", "pt") if not notes.get(l)]
if manque:
    sys.exit(f"À écrire dans {sys.argv[2]} pour {sys.argv[1]} : {', '.join(manque)}")
FIN
