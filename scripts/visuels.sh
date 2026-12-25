#!/bin/sh
# Refait tout ce qui montre l'interface, pour les documents et le site :
#   scripts/visuels.sh           vidéo, plaquettes et images
#   scripts/visuels.sh images    plaquettes et images, sans refaire la vidéo
#   scripts/visuels.sh film      la vidéo seulement
#
# La vidéo et les images du site vont dans le dépôt AlbertOSWebsite, à commiter aussi.
# Demande ffmpeg, Node et Chromium. Regarde le résultat avant de commiter. Si une légende
# de la vidéo a changé, le script finit en disant laquelle traduire.
set -eu
cd "$(dirname "$0")/.."
sortie=output/demo
. scripts/voisin.sh
exiger "$site"
site=$site/site
webp() { ffmpeg -y -loglevel error "$@"; }
if [ "${1:-}" != film ]; then
    scripts/demo.sh plaquettes
    cp "$sortie/plaquettes.pdf" docs/plaquettes.pdf
    cp "$sortie/images/repos.png" docs/images/repos.png
    cp "$sortie/images/conversation-meteo.png" docs/images/conversation.png
    webp -i docs/images/repos.png -vf scale=1600:-1:flags=lanczos -quality 86 "$site/accueil.webp"
    webp -i docs/images/conversation.png -vf scale=1600:-1:flags=lanczos -quality 86 "$site/conversation.webp"
fi
[ "${1:-}" != images ] || exit 0
scripts/demo.sh film
cp "$sortie/albertos.mp4" "$site/albertos.mp4"
# L'affiche : le visiteur à la porte, à 29 s. Change l'instant si le film a bougé.
webp -ss "${AFFICHE:-29}" -i "$site/albertos.mp4" -frames:v 1 -vf scale=1280:-1:flags=lanczos -quality 84 "$site/video.webp"
"$site/../scripts/legendes.py" "$sortie/albertos.vtt"
