#!/bin/sh
# Compile les modules d'essai de crates/test, avant la démonstration et les tests ignorés.
# Les vrais modules sont dans leur dépôt, AlbertOSModules.
set -eu
cd "$(dirname "$0")/.."
exec cargo build -p albertos-test --examples --release --target wasm32-wasip2 "$@"
