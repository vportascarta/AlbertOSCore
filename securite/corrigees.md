# Failles corrigées, par version

Faite par `scripts/failles.py --depuis`, puis complétée à la main.

## 0.17.0-beta.2

- **RUSTSEC-2026-0724** (zbus 5.19.0 → 5.19.2) : A message with an unknown header field can cut a program off from D-Bus
- **RUSTSEC-2026-0740** (zbus 5.19.0 → 5.19.2) : One message can cut a program off from D-Bus or use up its memory
- **RUSTSEC-2026-0741** (zvariant 5.15.1 → 5.15.2) : Untrusted data can use up memory or cause a panic
