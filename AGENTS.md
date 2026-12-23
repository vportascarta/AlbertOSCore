# Consignes pour les agents et les contributeurs

## Plan

Le plan du projet est dans `PLAN.md` : lis-le avant de commencer, et mets-le à jour
quand une décision ou l'état d'avancement change.

## Git

Commite souvent : un commit par changement cohérent qui compile et passe les tests,
avec un message qui dit ce qui change et pourquoi. N'attends pas la fin d'une étape.

## Rust

Avant d'écrire ou de relire du Rust, lis `docs/rust-guidelines.txt`
(Pragmatic Rust Guidelines de Microsoft, licence MIT) et applique-les.
Un écart volontaire est noté avec sa raison (`#[expect(..., reason = "...")]` pour un lint).

Source : https://microsoft.github.io/rust-guidelines/agents/all.txt

## Skills

Les skills du projet sont dans `.claude/skills/` (origine dans `SOURCES.md`).
Lis `slint` avant de toucher à un fichier `.slint`, et `better-motion` et
`better-accessibility` avant d'ajouter une animation. Ceux de Jakub Krehel visent
le web : reprends les principes, pas les recettes CSS.

## Avant de livrer

```sh
cargo fmt --all --check
cargo clippy --all-targets -- -D warnings
cargo test
WYOMING_PYTHON=/chemin/venv/bin/python cargo test -- --ignored   # pip install wyoming
```
