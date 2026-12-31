---
name: controler-failles
description: Faire le tour des failles connues d'AlbertOS (bibliothèques Rust, paquets du système comme Linux, ffmpeg ou Samba, page d'administration, modules), mettre à jour ce qui doit l'être et écrire la liste des failles corrigées d'une version. À utiliser avant chaque version, quand une faille est annoncée, ou quand on demande si AlbertOS est à jour.
---

# Contrôler les failles connues

Une compilation à la fois, en basse priorité. Ne publie rien : ce skill s'arrête à des commits.

## 1. Chercher

```sh
scripts/failles.py --figer
```

En arrière-plan : huit minutes la première fois, puis un jour de mémoire. Il lit OSV (Rust et web), NVD (paquets de Buildroot) et les versions de Buildroot, retient les paquets de l'image dans `securite/paquets.json`, et écrit `output/failles/rapport.md`.

NVD met des jours, parfois des semaines, à donner les versions touchées par une faille : zéro veut dire « rien de connu », pas « rien ». Le script compare lui-même les plages, car NVD rend aussi les vieilles failles.

Lis aussi à la main, car NVD ne les suit pas ou mal : « Sans nom chez NVD » du rapport, et les annonces de sherpa-onnx, espeak-ng et RAUC.

## 2. Trier

Pour chaque ligne « À examiner », dans cet ordre :

1. **Est-ce que ça nous touche ?** Regarde si la partie fautive est dans l'image (`br2-external/configs/`, options du noyau, formats de `ffmpeg`), et si quelqu'un peut l'atteindre : réseau de la maison, média, module, page web, personne devant l'écran.
2. **Non :** note-la dans `securite/ecartees.toml`, avec une raison vérifiable. « Pas compilé » ou « serveur jamais lancé », jamais « peu probable ».
3. **Oui, et une version la corrige :** étape 3.
4. **Oui, sans correction :** cherche un correctif du projet à poser dans `br2-external`, ou ferme l'accès. Sinon, préviens tout de suite, avec la gravité.

N'écarte pas une faille parce que la partie est isolée : l'isolement limite les dégâts, il ne corrige rien.

## 3. Mettre à jour

| Quoi | Comment |
| --- | --- |
| Bibliothèque Rust | `cargo update -p NOM`, aussi dans `engines/` ; monter un majeur seulement s'il le faut |
| Module | La même chose dans son dossier d'`AlbertOSModules`, puis sa version et ses nouveautés |
| Page d'administration | Versions en tête de `scripts/vendor-web.sh`, puis relance-le |
| Paquet du système | La dernière version de la même série de Buildroot d'abord : dans `buildroot`, `git fetch --depth 1 origin tag X` puis `git checkout X`, et commite le sous-module. Un seul paquet en retard : un correctif dans `br2-external` |
| « Plus entretenue » | Pas une faille. Note-la dans `PLAN.md` si une remplaçante existe |

Lance les essais de ce qui a changé (`AGENTS.md`, « Avant de livrer »). Un paquet du système changé demande une image et la série QEMU de `publier-version`. Commite par sujet, puis relance `scripts/failles.py --figer` : il doit rendre 0.

## 4. Écrire ce qui est corrigé

```sh
scripts/failles.py --depuis vX.Y.Z      # la dernière version publiée
```

Range sa sortie en tête de `securite/corrigees.md`, sous le numéro de la version, et ajoute les failles de notre propre code, une fois corrigées. Une phrase dans les nouveautés du site suffit : « N failles corrigées dans les composants », avec les plus graves nommées simplement.

Nos dépôts sont publics : une faille à nous, pas encore corrigée, ne s'écrit ni dans `PLAN.md`, ni dans un message de commit.

## 5. Dire

Combien examinées, corrigées, écartées et restantes ; ce qui a été mis à jour ; ce qui n'a pas été essayé.
