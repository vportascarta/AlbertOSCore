#!/bin/sh
# Démonstration d'AlbertOS, sans service externe ni matériel.
#   scripts/demo.sh             ouvre l'application sur une maison imaginaire
#   scripts/demo.sh verifier    joue chaque widget, outil, réponse et geste
#   scripts/demo.sh film        filme une conversation            (demande ffmpeg)
#   scripts/demo.sh plaquettes  photographie et compose le PDF    (node, chromium)
# --sans-son, en premier, remplace le micro et le haut-parleur par des faux.
# Les fichiers vont dans output/demo.
set -eu
racine=$(cd "$(dirname "$0")/.." && pwd)
cd "$racine"
sortie=$racine/output/demo
son=
[ "${1:-}" != --sans-son ] || { son=oui; shift; }
commande=${1:-essayer}
cargo build --quiet --manifest-path modules/Cargo.toml -p demo --release --target wasm32-wasip2
cargo build --quiet --release -p albertos -p albertos-demo
demo=$racine/target/release/albertos-demo
export ALBERTOS_DEMO="$demo"
polices=$(dirname "$(find "${CARGO_HOME:-$HOME/.cargo}/registry/src" -path '*slint-kit-slint*' -name Inter-Regular.ttf | sort | tail -n 1)")
export ALBERTOS_DEMO_POLICES="$polices"
mkdir -p "$sortie"
# La vidéo et les plaquettes montrent un appareil complet, pas ce PC.
comme_appareil() { ALBERTOS_MODE=os; export ALBERTOS_MODE; }
faux_son() { PATH="$racine/crates/demo/son:$PATH"; export PATH; }
[ -z "$son" ] || faux_son

case $commande in
    essayer) exec "$demo" ;;
    verifier) faux_son; RUST_LOG=${RUST_LOG:-error} exec "$demo" verifier ;;
    film) comme_appareil; faux_son; "$demo" film "$sortie/albertos.mp4" ;;
    plaquettes)
        comme_appareil
        faux_son
        "$demo" images "$sortie/images"
        RUST_LOG=error "$demo" serveur > "$sortie/serveur.log" &
        serveur=$!
        trap 'kill "$serveur" 2>/dev/null || true' EXIT
        for _ in $(seq 60); do ! grep -q code "$sortie/serveur.log" || break; sleep 1; done
        sleep 1
        # Port pris ou service en panne : ne pas photographier une autre page.
        kill -0 "$serveur" 2>/dev/null || { echo "l'administration de démonstration ne démarre pas" >&2; exit 1; }
        node scripts/demo-admin.mjs "$sortie/images"
        node scripts/demo-pdf.mjs "$sortie" "$polices"
        ;;
    *) echo "commande inconnue : $commande" >&2; exit 1 ;;
esac
