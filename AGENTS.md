# Consignes pour les agents et les contributeurs

## Git

Commite souvent : un commit par changement cohérent qui compile et passe les tests,
avec un message qui dit ce qui change et pourquoi. N'attends pas la fin d'une étape.

## Rust

Avant d'écrire ou de relire du Rust, lis `docs/rust-guidelines.txt`
(Pragmatic Rust Guidelines de Microsoft, licence MIT) et applique-les.
Un écart volontaire est noté avec sa raison (`#[expect(..., reason = "...")]` pour un lint).

Source : https://microsoft.github.io/rust-guidelines/agents/all.txt

## Avant de livrer

```sh
cargo fmt --all --check
cargo clippy --all-targets -- -D warnings
cargo test
WYOMING_PYTHON=/chemin/venv/bin/python cargo test -- --ignored   # pip install wyoming
```
