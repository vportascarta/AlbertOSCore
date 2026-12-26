---
name: publier-version
description: Publier une version d'AlbertOS de bout en bout (numéro, vérifications, vidéo et images à jour, image signée, essai dans QEMU, site, mise en ligne, tag), ou seulement remettre à jour la vidéo, les images ou le site. À utiliser quand on demande de publier, sortir une version, mettre le site à jour ou refaire la vidéo.
---

# Publier une version d'AlbertOS

Le détail de chaque outil est en tête de son script. Une étape qui échoue arrête tout : ne publie jamais une version qui n'a pas passé l'essai de l'étape 6.

**Reste privé, jamais dans Git** (code, documents, messages de commit) : la destination, donc le serveur, et les clés. L'adresse du site est publique, mais seuls les README la donnent : scripts et code la lisent dans la configuration. Tout est dans `~/.config/albertos/`, avec les clés : `update-url`, `publication`, `ota/`. Les fichiers suivis gardent `maj.exemple.ca` et `moi@serveur`.

**Trois dépôts :** le site est dans `../AlbertOSWebsite`, qui doit être propre et commité avant de publier. Lis son `AGENTS.md`. Un module se publie à part, depuis `../AlbertOSModules`.

**Une tâche lourde à la fois.** Compilations, tests, film et image passent l'un après l'autre, en basse priorité et en arrière-plan. Contrôle `df -h .` d'abord : il faut environ 25 Go libres.

## 1. Décider ce qu'il y a à faire

```sh
git status --short
git log --oneline "$(git describe --tags --abbrev=0)"..HEAD
git diff --stat "$(git describe --tags --abbrev=0)" -- crates/ui crates/admin/web crates/demo docs
git -C ../AlbertOSWebsite status --short
```

| Demande ou changement | Étapes |
| --- | --- |
| Nouvelle version | 2 à 8 |
| Texte du site ou du guide seulement | 4, puis `../AlbertOSWebsite/scripts/publier.sh` |
| Vidéo ou images seulement | 3, puis `../AlbertOSWebsite/scripts/publier.sh` |

## 2. Numéro et nouveautés

1. Choisis le numéro avec la règle « Versions » d'`AGENTS.md`. S'il a déjà monté avec les commits, garde-le.
2. Ajoute la version à `../AlbertOSWebsite/site/nouveautes.json` : fr, en, es, it, pt. Dis ce qui change pour la personne, pas dans le code.
3. `scripts/version.sh X.Y.Z` change le numéro partout et refuse s'il manque une langue.

## 3. Vidéo et images, si l'interface a changé

**À refaire** quand ce que l'on voit a changé : disposition, couleurs, visage, widgets, réglages, ou une fonction que le film devrait montrer. **Pas pour** une correction invisible ou un écran que ni le film ni les plaquettes ne montrent. Dans le doute, compare d'abord : `scripts/demo.sh plaquettes`, puis les images d'`output/demo/images/` avec celles de `docs/images/`.

1. Une nouvelle fonction qui mérite d'être vue : ajoute sa scène et sa légende dans `crates/demo/src/film.rs`, et sa page dans `docs/plaquettes/plaquettes.html`.
2. `scripts/demo.sh verifier` : la démonstration doit passer.
3. `scripts/visuels.sh` (`images` ou `film`, en argument, pour une moitié).
4. S'il liste des légendes à traduire, traduis-les dans `../AlbertOSWebsite/site/video.LANGUE.vtt`, avec les mots de l'interface (`lang/`).
5. **Regarde** le résultat : une planche d'images du film, où chaque scène doit correspondre à sa légende, l'affiche `../AlbertOSWebsite/site/video.webp`, `docs/images/` et quelques pages du PDF. L'affiche doit montrer une scène parlante ; sinon, `AFFICHE=SECONDES scripts/visuels.sh`.

   ```sh
   ffmpeg -y -v error -i ../AlbertOSWebsite/site/albertos.mp4 -vf "fps=1/9.4,scale=400:-1,tile=4x4" -frames:v 1 output/planche.png
   ```

## 4. Guide et site

1. `guide/utilisateur.md`, dans `../AlbertOSWebsite`, et ses traductions `.en`, `.es`, `.it`, `.pt` disent la même chose, avec les noms exacts des boutons dans chaque langue. Même nombre de titres, de listes et de tableaux partout.
2. Le guide est lu sur le site : `./#version` mène aux téléchargements. N'écris pas ce qui a été essayé ou non.
3. Une fonction importante peut mériter une phrase sur l'accueil, `../AlbertOSWebsite/site/index.html`, dans les cinq langues.
4. Pour voir le site avant de l'envoyer :

   ```sh
   ../AlbertOSWebsite/scripts/publier.sh ../AlbertOSWebsite/serveur/versions
   (cd ../AlbertOSWebsite/serveur && COMPOSE_FILE=compose.yaml PORT=127.0.0.1:18099 docker compose up -d)
   ```

   Regarde l'accueil et le guide dans deux langues, sur ordinateur et téléphone, puis `docker compose down` avec le même `COMPOSE_FILE`.

## 5. Vérifier, commiter, construire

1. Lance la liste « Avant de livrer » d'`AGENTS.md`, puis commite. Le dépôt doit être propre : l'image porte le numéro du commit.
2. `scripts/build.sh x86_64`, **sans** `ALBERTOS_SSH_KEY`. Ne touche pas aux sources pendant la copie.

## 6. Essayer l'image

`scripts/essayer-image.py`, environ cinq minutes. Il part de la version publiée, la met à jour par un serveur local et coupe le courant. Avant lui, `scripts/essayer-chargeur.py`, quelques secondes, vérifie qu'une coupure n'abîme jamais `grub.cfg`. Regarde aussi `output/essai-neuf.png` et `output/essai-mise-a-jour.png`.

`scripts/essayer-appareil.py`, environ douze minutes, essaie l'arrêt, la veille d'un moniteur, le magasin et le canal bêta. À lancer si l'un d'eux a changé.

## 7. Publier

Une version publiée ne se reprend pas : un appareil refuse de reculer, et ceux qui installent la nuit la prendront seuls. **Si la personne n'a pas demandé clairement de publier, demande-lui maintenant**, avec le numéro et les nouveautés.

```sh
scripts/publier.sh x86_64                  # version et site
../AlbertOSWebsite/scripts/publier.sh      # site seulement
```

Si `../AlbertOSWebsite/serveur/nginx.conf` ou `compose.yaml` a changé, le serveur doit le recevoir **avant** le site. Compare d'abord avec ce qui est en place, garde une copie, et teste la configuration (`nginx -t`) avant de recharger.

Contrôle ensuite, avec l'adresse de `~/.config/albertos/update-url` : la version annoncée est la bonne, le `.raucb` et le `.img.zip` téléchargés sont identiques à ceux d'`output/x86_64/images/`, l'accueil et la vidéo s'affichent.

## 8. Finir

1. `git tag vX.Y.Z` sur le commit qui a servi à construire l'image. Ne pousse rien sans qu'on le demande.
2. Mets `PLAN.md` à jour si l'avancement a changé.
3. Dis ce qui est en ligne, ce qui a été vérifié et ce qui ne l'a pas été.
