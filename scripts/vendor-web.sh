#!/bin/sh
# Refait crates/admin/web/vendor : les composants Web Awesome et les icônes Font
# Awesome utilisés par l'administration, réunis en deux fichiers et une planche.
#
# Le résultat est commité : compiler AlbertOS ne demande ni Node ni Internet, et la
# page ne charge rien d'un CDN. À relancer pour changer de version, de composant ou
# d'icône ; demande npm.
set -eu
webawesome=3.16.0
fontawesome=7.3.1
esbuild=0.28.2
composants="badge button callout card details icon input option page select spinner switch tab-group textarea"
icones="arrow-down arrow-left arrow-up ban bars bolt brain check chevron-left chevron-right circle-check
    backward-step camera circle-exclamation comments cubes desktop download ear-listen eraser globe hand-pointer keyboard
    folder-open forward-step heart image list-ul lock magnifying-glass microphone music pause play plug plug-circle-xmark power-off puzzle-piece rotate-right table-cells-large
    share-nodes terminal trash triangle-exclamation upload video volume-high wrench xmark"

racine=$(cd "$(dirname "$0")/.." && pwd)
sortie=$racine/crates/admin/web/vendor
travail=$(mktemp -d)
trap 'rm -rf "$travail"' EXIT
cd "$travail"
npm init -y >/dev/null
npm install --silent --ignore-scripts "@awesome.me/webawesome@$webawesome" \
    "@fortawesome/fontawesome-free@$fontawesome" "esbuild@$esbuild"
node node_modules/esbuild/install.js

for composant in $composants; do
    echo "import '@awesome.me/webawesome/dist/components/$composant/$composant.js';"
done > entree.js
cat >> entree.js <<'FIN'
import '@awesome.me/webawesome/dist/translations/fr.js';
import { registerIconLibrary } from '@awesome.me/webawesome/dist/components/icon/library.js';
// Remplace le CDN de Font Awesome par la planche embarquée.
registerIconLibrary('default', { resolver: (name) => `/icons.svg#${name}`, spriteSheet: true });
FIN
mkdir -p "$sortie"
npx esbuild entree.js --bundle --minify --format=esm --legal-comments=none \
    --banner:js="/*! Web Awesome $webawesome, MIT, (c) Fonticons, Inc. Fait par scripts/vendor-web.sh */" \
    --outfile="$sortie/webawesome.js"
npx esbuild node_modules/@awesome.me/webawesome/dist/styles/webawesome.css --bundle --minify \
    --legal-comments=none \
    --banner:css="/*! Web Awesome $webawesome, MIT, (c) Fonticons, Inc. Fait par scripts/vendor-web.sh */" \
    --outfile="$sortie/webawesome.css"

{
    echo '<svg xmlns="http://www.w3.org/2000/svg">'
    echo "<!-- Font Awesome Free $fontawesome, https://fontawesome.com, CC BY 4.0, (c) Fonticons, Inc. -->"
    for icone in $icones; do
        sed -e 's/<!--.*-->//' -e "s/<svg [^>]*viewBox=\"\([^\"]*\)\"[^>]*>/<symbol id=\"$icone\" viewBox=\"\1\">/" \
            -e 's/<\/svg>/<\/symbol>/' "node_modules/@fortawesome/fontawesome-free/svgs/solid/$icone.svg"
        echo
    done
    echo '</svg>'
} > "$sortie/icons.svg"
cp node_modules/@awesome.me/webawesome/LICENSE.md "$sortie/LICENSE-webawesome"
ls -l "$sortie"
