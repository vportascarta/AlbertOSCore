---
name: publier-version
description: Publier une version d'AlbertOS, le programme et l'image du système (numéro, vérifications, vidéo et images à jour, image signée, essais dans QEMU, mise en ligne, tag), ou refaire seulement la vidéo et les images. À utiliser quand on demande de publier ou de sortir une version. Les modules et le site ont leur propre skill, dans leur dépôt.
---

# Publier une version d'AlbertOS

Le détail de chaque outil est en tête de son script. Une étape qui échoue arrête tout : ne publie jamais une version qui n'a pas passé les essais de l'étape 5.

**Reste privé, jamais dans Git** (code, documents, messages de commit) : la destination, donc le serveur, et les clés. Tout est dans `~/.config/albertos/` : `update-url`, `publication`, `ota/`. Les fichiers suivis gardent `maj.exemple.ca` et `moi@serveur`.

**Autres dépôts :** `scripts/voisin.sh` dit où ils sont. Celui des modules se publie par son skill `publier-module`, celui du site par `publier-site`. Une version a besoin des deux : ses nouveautés et son guide sont dans le dépôt du site, et un nouveau contrat demande des modules recompilés.

**Une tâche lourde à la fois.** Compilations, tests, film et image passent l'un après l'autre, en basse priorité et en arrière-plan. Contrôle `df -h .` d'abord : il faut environ 25 Go libres.

## 1. Décider ce qu'il y a à faire

```sh
git status --short
git log --oneline "$(git describe --tags --abbrev=0)"..HEAD
git diff --stat "$(git describe --tags --abbrev=0)" -- crates/ui crates/admin/web crates/demo docs wit
```

| Changement | À faire en plus |
| --- | --- |
| Ce que l'on voit à l'écran | La vidéo et les images, étape 3 |
| `wit/module.wit` | `publier-module` pour chaque module, avant l'étape 6 |
| Ce que fait la personne | Le guide, par `publier-site` |

## 2. Numéro et nouveautés

1. Choisis le numéro avec la règle « Versions » d'`AGENTS.md`. S'il a déjà monté avec les commits, garde-le. Une version d'essai, `X.Y.Z-beta.N`, n'est annoncée qu'au canal bêta.
2. Ajoute la version à `nouveautes.json`, dans le dépôt du site, en fr, en, es, it et pt. Dis ce qui change pour la personne, pas dans le code.
3. `scripts/version.sh X.Y.Z` change le numéro partout et refuse s'il manque une langue.

## 3. Vidéo et images, si l'interface a changé

**À refaire** quand ce que l'on voit a changé : disposition, couleurs, visage, widgets, réglages, ou une fonction que le film devrait montrer. **Pas pour** une correction invisible ou un écran que ni le film ni les plaquettes ne montrent. Dans le doute, compare d'abord : `scripts/demo.sh plaquettes`, puis les images d'`output/demo/images/` avec celles de `docs/images/`.

1. Une nouvelle fonction qui mérite d'être vue : ajoute sa scène et sa légende dans `crates/demo/src/film.rs`, et sa page dans `docs/plaquettes/plaquettes.html`.
2. `scripts/demo.sh verifier` : la démonstration doit passer.
3. `scripts/visuels.sh` (`images` ou `film`, en argument, pour une moitié). Il écrit la vidéo et ses images dans le dépôt du site, et dit quelles légendes traduire.
4. **Regarde** le résultat : `docs/images/`, quelques pages du PDF, et la vidéo selon `publier-site`.

## 4. Vérifier, commiter, construire

1. Lance la liste « Avant de livrer » d'`AGENTS.md`, puis commite. Le dépôt doit être propre : l'image porte le numéro du commit.
2. `scripts/build.sh x86_64`, **sans** `ALBERTOS_SSH_KEY`. Ne touche pas aux sources pendant la copie.

## 5. Essayer l'image

| Essai | Durée | Quand |
| --- | --- | --- |
| `scripts/essayer-chargeur.py` | Quelques secondes | Toujours : une coupure n'abîme jamais `grub.cfg` |
| `scripts/essayer-image.py` | 5 min | Toujours : appareil neuf, mise à jour de la version publiée, coupure de courant |
| `scripts/essayer-appareil.py` | 12 min | Si l'arrêt, la veille ou les mises à jour ont changé |
| `scripts/essayer-modules.py` | 15 min | Si le contrat, le magasin ou la signature des modules ont changé |

Regarde aussi les images `output/essai-*.png`.

## 6. Publier

Une version publiée ne se reprend pas : un appareil refuse de reculer, et ceux qui installent la nuit la prendront seuls. **Si la personne n'a pas demandé clairement de publier, demande-lui maintenant**, avec le numéro et les nouveautés.

```sh
scripts/publier.sh x86_64
```

Le site part avec elle : son dépôt doit être propre et contrôlé. Vérifie ensuite, à l'adresse de `~/.config/albertos/update-url`, que la version annoncée est la bonne et que le `.raucb` et le `.img.zip` téléchargés sont identiques à ceux d'`output/x86_64/images/`.

## 7. Finir

1. `git tag vX.Y.Z` sur le commit qui a servi à construire l'image. Ne pousse rien sans qu'on le demande.
2. Mets `PLAN.md` à jour si l'avancement a changé.
3. Dis ce qui est en ligne, ce qui a été vérifié et ce qui ne l'a pas été.
