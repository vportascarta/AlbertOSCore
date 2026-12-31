# Consignes pour les agents et les contributeurs

## Plan

Ce qui reste à faire et les décisions à respecter sont dans `PLAN.md`, le seul plan : lis-le
avant de commencer, et mets-le à jour quand une décision ou l'avancement change. Une étape
finie s'en retire : sa décision durable reste, et `docs/core.md` dit comment elle marche.

## Documentation

AlbertOS a trois dépôts, dans le même dossier : celui-ci, `AlbertOSModules` (les modules et
leur guide) et celui du site (le guide d'utilisation et le magasin), qui est privé.
`ALBERTOS_MODULES` désigne le premier s'il est ailleurs. Chacun a son `AGENTS.md` : lis-le
avant d'y toucher.

Rien ici ne connaît la place du dépôt du site : c'est lui qui vient prendre la version, la
vidéo et les images. Dans les fichiers d'ici, parle du « dépôt du site », sans son nom ni ses
chemins.

Mets à jour le guide que ton changement concerne, et commite dans chaque dépôt touché :

- **Développer AlbertOS :** `docs/core.md`, ici.
- **S'en servir :** le guide d'utilisation, dans le dépôt du site, dans les cinq langues.
- **Écrire un module :** `../AlbertOSModules/docs/modules.md`. Le dossier `wit/` y a une copie, à
  reprendre après chaque changement.

Une nouvelle bibliothèque ou ressource s'ajoute à `CREDITS.md`, avec sa licence.

## Git

Commite souvent : un commit par changement cohérent qui compile et passe les tests,
avec un message qui dit ce qui change et pourquoi. N'attends pas la fin d'une étape.

## Versions

L'app et l'OS partagent un seul numéro, `version` dans `[workspace.package]` de
`Cargo.toml`. Monte-le dans le même commit que le changement :

- **Fonctionnalité ajoutée :** le mineur monte et le correctif revient à zéro (0.2.3 → 0.3.0).
- **Corrections seulement :** le correctif monte (0.2.3 → 0.2.4).
- **Ni l'un ni l'autre** (documentation, plan, tests, outils de développement) : rien ne change.

Ajoute la version à `nouveautes.json`, dans le dépôt du site, dans les cinq langues, avec ce
qui change pour l'utilisateur.

`scripts/version.sh 0.4.0` change le numéro partout et efface les compilations de
l'ancienne version, que Cargo garderait. Le dépôt du site refuse de publier une
version dont les nouveautés manquent. Chaque module et
l'API des modules ont leur propre version.

## Skills

Les skills du projet sont dans `.claude/skills/` (origine dans `SOURCES.md`).
Lis `publier-version` avant de publier une version ou de refaire la vidéo et les images (les modules et le site ont chacun leur skill, dans leur dépôt), `controler-failles` avant chaque version ou quand une faille est annoncée, `rust-guidelines` avant d'écrire ou de relire du Rust, `slint` avant de toucher à un fichier `.slint`, `webawesome` avant de toucher à la page
d'administration (`crates/admin/web`), et `better-motion` et
`better-accessibility` avant d'ajouter une animation. Ceux de Jakub Krehel visent
le web : reprends les principes, pas les recettes CSS.

## Avant de livrer

```sh
cargo fmt --all --check
cargo clippy --all-targets -- -D warnings
cargo test
scripts/build-modules.sh                                         # crates/test, avant les tests ignorés
WYOMING_PYTHON=/chemin/venv/bin/python cargo test -- --ignored   # pip install wyoming
../AlbertOSModules/scripts/verifier.sh                            # si l'hôte ou l'API a changé
```
