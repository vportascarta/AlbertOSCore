# Consignes pour les agents et les contributeurs

## Plan

Le plan du projet est dans `PLAN.md` : lis-le avant de commencer, et mets-le à jour
quand une décision ou l'état d'avancement change.

## Documentation

`docs/` a un guide pour chaque lecteur : `utilisateur.md`, `modules.md` et `core.md`.
Mets à jour celui que ton changement concerne, dans le même commit, avec les traductions
du guide d'utilisation (`utilisateur.en.md`, `.es`, `.it`, `.pt`), que le site affiche. Une nouvelle
bibliothèque ou ressource s'ajoute à `CREDITS.md`, avec sa licence.

## Git

Commite souvent : un commit par changement cohérent qui compile et passe les tests,
avec un message qui dit ce qui change et pourquoi. N'attends pas la fin d'une étape.

## Versions

L'app et l'OS partagent un seul numéro, `version` dans `[workspace.package]` de
`Cargo.toml`. Monte-le dans le même commit que le changement :

- **Fonctionnalité ajoutée :** le mineur monte et le correctif revient à zéro (0.2.3 → 0.3.0).
- **Corrections seulement :** le correctif monte (0.2.3 → 0.2.4).
- **Ni l'un ni l'autre** (documentation, plan, tests, outils de développement) : rien ne change.

Ajoute la version à `serveur/site/nouveautes.json`, dans les cinq langues, avec ce qui
change pour l'utilisateur.

Reporte le numéro dans les dépendances `crates/*` de `Cargo.toml` et dans
`crates/demo/Cargo.toml`, puis lance `cargo check` pour `Cargo.lock`. Les modules et
le contrat WIT ont leur propre version.

Cargo garde les compilations de chaque ancienne version. Après une montée de
version, efface celles de nos paquets ; les dépendances restent :

```sh
rm -rf target/debug/incremental target/debug/build/albertos* target/debug/build/wyoming
```

## Skills

Les skills du projet sont dans `.claude/skills/` (origine dans `SOURCES.md`).
Lis `module-albertos` avant de toucher à `modules/`, `rust-guidelines` avant d'écrire ou de relire du Rust, `slint` avant de toucher à un fichier `.slint`, `webawesome` avant de toucher à la page
d'administration (`crates/admin/web`), et `better-motion` et
`better-accessibility` avant d'ajouter une animation. Ceux de Jakub Krehel visent
le web : reprends les principes, pas les recettes CSS.

## Avant de livrer

```sh
cargo fmt --all --check
cargo clippy --all-targets -- -D warnings
cargo test
scripts/build-modules.sh                                         # avant les tests ignorés
WYOMING_PYTHON=/chemin/venv/bin/python cargo test -- --ignored   # pip install wyoming
(cd modules && cargo fmt --check && cargo test && cargo clippy --target wasm32-wasip2 -- -D warnings)
```
