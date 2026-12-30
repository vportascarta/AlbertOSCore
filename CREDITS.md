# Crédits

AlbertOS repose sur le travail de ces projets. Leurs licences restent les leurs ; AlbertOS est distribué sous [GPLv3](LICENSE), que Slint, slint-kit et SlintPlot imposent à un projet embarqué ouvert.

## Interface

| Projet | Rôle | Licence |
| --- | --- | --- |
| [Slint](https://slint.dev) | Interface graphique. `vendor/i-slint-backend-linuxkms` est une copie corrigée de son affichage sans bureau, et `vendor/i-slint-renderer-software` de son rendu logiciel | GPL-3.0, ou licences Slint |
| [pdf-extract](https://github.com/jrmuizel/pdf-extract) | Texte des PDF, lu dans `albertos-decoder` | MIT |
| [slint-kit](https://github.com/damione1/slint-kit) | Composants et thèmes. `vendor/slint-kit-core` en est une copie aux versions assouplies | GPL-3.0 ou ultérieure |
| [SlintPlot](https://github.com/trondegil/slintplot) | Graphiques | GPL-3.0, ou licences SlintPlot |
| [BoopFace](https://github.com/CX-ArtLab/BoopFace) | Expressions du visage, portées en Rust dans `crates/face` | MIT, © 2026 CX ART Lab |
| [Lucide](https://lucide.dev) | Icônes de l'écran et des modules, par slint-kit | ISC |
| [Inter](https://rsms.me/inter/) | Police de l’écran, dont `scripts/chiffres-fixes.py` rend les chiffres de même largeur | SIL OFL 1.1 |

## Page d'administration

| Projet | Rôle | Licence |
| --- | --- | --- |
| [Web Awesome](https://webawesome.com) | Composants, copiés dans `crates/admin/web/vendor` | MIT |
| [Font Awesome Free](https://fontawesome.com) | Icônes | CC BY 4.0 |

## Programme

| Bibliothèque | Rôle | Licence |
| --- | --- | --- |
| [Tokio](https://tokio.rs), [futures-util](https://github.com/rust-lang/futures-rs), [async-trait](https://github.com/dtolnay/async-trait) | Tâches asynchrones | MIT ; MIT ou Apache-2.0 |
| [Wasmtime](https://wasmtime.dev) | Exécute les modules, isolés | Apache-2.0 avec exception LLVM |
| [wit-bindgen](https://github.com/bytecodealliance/wit-bindgen) | API des modules | Apache-2.0 avec exception LLVM, ou MIT |
| [SDK Claude pour Rust](https://github.com/anthropics/anthropic-sdk-rust) | Modèles Claude | Apache-2.0 |
| [reqwest](https://github.com/seanmonstar/reqwest), [url](https://github.com/servo/rust-url) | Requêtes HTTP | MIT ou Apache-2.0 |
| [tokio-tungstenite](https://github.com/snapview/tokio-tungstenite) | WebSocket | MIT |
| [axum](https://github.com/tokio-rs/axum) | Serveur de l'administration | MIT |
| [rustls](https://github.com/rustls/rustls) par tokio-rustls, [rcgen](https://github.com/rustls/rcgen) | HTTPS et certificat | MIT ou Apache-2.0 |
| [AWS-LC](https://github.com/aws/aws-lc-rs) | Cryptographie | ISC et Apache-2.0 |
| [SQLite](https://sqlite.org) par [rusqlite](https://github.com/rusqlite/rusqlite) | Historique, journal et rappels | Domaine public ; MIT |
| [cpal](https://github.com/RustAudio/cpal), sur [alsa-lib](https://www.alsa-project.org) | Sortie du son | Apache-2.0 ; LGPL-2.1 ou ultérieure |
| [Serde](https://serde.rs), [serde_json](https://github.com/serde-rs/json), [toml](https://github.com/toml-rs/toml) | Lecture et écriture des données | MIT ou Apache-2.0 |
| [rspolib](https://github.com/mondeja/rspolib) | Lecture des traductions, à la compilation | MIT |
| [Jiff](https://github.com/BurntSushi/jiff) | Dates, heures et fuseaux | MIT ou Unlicense |
| [image](https://github.com/image-rs/image) | Images des modules | MIT ou Apache-2.0 |
| [QR Code generator](https://github.com/nayuki/QR-Code-generator) | Code QR de l'accueil | MIT |
| [mimalloc](https://github.com/microsoft/mimalloc) | Mémoire | MIT |
| [zbus](https://github.com/z-galaxy/zbus) | Dialogue avec BlueZ, pour le Bluetooth | MIT |
| [SongRec](https://github.com/marin-m/SongRec) | Empreinte sonore de Shazam, réécrite dans `crates/media/src/print.rs` | GPL-3.0 ou ultérieure, © Marin Moulinier et contributeurs |
| [crc32fast](https://github.com/srijs/rust-crc32fast) | Somme de contrôle de cette empreinte | MIT ou Apache-2.0 |
| [tracing](https://github.com/tokio-rs/tracing) | Journaux | MIT |
| [rustls-webpki](https://github.com/rustls/webpki), [rustls-pki-types](https://github.com/rustls/pki-types) | Signature des modules | ISC ; MIT ou Apache-2.0 |
| [sha2](https://github.com/RustCrypto/hashes), [getrandom](https://github.com/rust-random/getrandom), [base64](https://github.com/marshallpierce/rust-base64), [if-addrs](https://github.com/messense/if-addrs), [roxmltree](https://github.com/RazrFalcon/roxmltree), [anyhow](https://github.com/dtolnay/anyhow) | Utilitaires | MIT ou équivalent |
| [hound](https://github.com/ruuda/hound), [tempfile](https://github.com/Stebalien/tempfile) | Essais et démonstration | Apache-2.0 ; MIT ou Apache-2.0 |

Ces bibliothèques en amènent d'autres. La liste exacte, avec chaque version, est dans `Cargo.lock`. Leurs licences s'affichent avec :

```sh
cargo tree --workspace --prefix none --format "{p} {l}" | sort -u
```

## Système

| Projet | Rôle | Licence |
| --- | --- | --- |
| [Buildroot](https://buildroot.org) 2026.11 | Construit l'image | GPL-2.0 ou ultérieure |
| [Linux](https://kernel.org) | Noyau | GPL-2.0 |
| [Samba](https://www.samba.org) | Dossier partagé | GPL-3.0 ou ultérieure |
| [Linux DiskQuota](https://sourceforge.net/projects/linuxquota/) | Limite de place du dossier partagé | GPL-2.0 |
| [BlueZ](http://www.bluez.org) | Bluetooth | GPL-2.0 ou ultérieure |
| [BlueALSA](https://github.com/arkq/bluez-alsa), [SBC](https://www.kernel.org/pub/linux/bluetooth/) | Son du Bluetooth | MIT ; LGPL-2.1 ou ultérieure |
| [systemd](https://systemd.io) | Services, réseau, heure | LGPL-2.1 ou ultérieure |
| [Sound Open Firmware](https://github.com/thesofproject/sof-bin) | Microgiciels des puces audio Intel | BSD-3-Clause, avec une licence de brevet Intel |
| [RAUC](https://rauc.io) | Mises à jour signées | LGPL-2.1 |
| [nginx](https://nginx.org) | Serveur des mises à jour, hors de l’image | BSD-2-Clause |
| [GNU GRUB](https://www.gnu.org/software/grub/) | Démarrage | GPL-3.0 ou ultérieure |
| [BusyBox](https://busybox.net) | Commandes de base | GPL-2.0 |
| [iwd](https://iwd.wiki.kernel.org) | Wi-Fi | LGPL-2.1 ou ultérieure |
| [FFmpeg](https://ffmpeg.org) | Lecture de la musique et de la vidéo, sans ses parties GPL | LGPL-2.1 ou ultérieure |
| [cryptsetup](https://gitlab.com/cryptsetup/cryptsetup), [tpm2-tss](https://github.com/tpm2-software/tpm2-tss) | Chiffrement des données | GPL-2.0 ou ultérieure ; BSD-2-Clause |
| [Dropbear](https://matt.ucc.asn.au/dropbear/dropbear.html) | SSH | MIT |
| [ALSA](https://www.alsa-project.org) | Micro et haut-parleur | GPL-2.0, LGPL-2.1 |
| [nftables](https://netfilter.org/projects/nftables/) | Pare-feu | GPL-2.0 |
| [linux-firmware](https://git.kernel.org/pub/scm/linux/kernel/git/firmware/linux-firmware.git) | Micrologiciels Wi-Fi et graphiques, correctifs des processeurs AMD | Licences des fabricants, redistribution permise |
| [Microcode d'Intel](https://github.com/intel/Intel-Linux-Processor-Microcode-Data-Files) | Correctifs des processeurs Intel | Licence d'Intel, redistribution permise |

Buildroot réunit les textes de licence et les sources de tout ce que contient une image. À fournir avec toute image distribuée :

```sh
scripts/build.sh x86_64 legal-info
```

## Voix dans l'appareil

Le programme `engines/` et les modèles qu'il fait tourner. Aucun modèle n'est dans ce dépôt ni dans l'image.

| Projet | Version | Rôle | Licence |
| --- | --- | --- | --- |
| [sherpa-onnx](https://github.com/k2-fsa/sherpa-onnx) | 2.0.4 | Transcription et synthèse | Apache-2.0 |
| [ONNX Runtime](https://onnxruntime.ai) | 1.28.2, fourni par sherpa-onnx | Fait tourner tous les modèles | MIT |
| [ort](https://github.com/pykeio/ort) | 2.0.0-rc.15 | ONNX Runtime en Rust | MIT ou Apache-2.0 |
| [espeak-ng](https://github.com/espeak-ng/espeak-ng) | 1.52.0 | Prononciation | GPL-3.0 ou ultérieure |
| [libloading](https://github.com/nagisa/rust_libloading), [unicode-normalization](https://github.com/unicode-rs/unicode-normalization) | `engines/Cargo.lock` | Utilitaires | ISC ; MIT ou Apache-2.0 |
| [Fluid Speech Pro](https://huggingface.co/rhasspy/fluid-speech-pro-onnx-int8) | révision `b44d4b4` | Transcription. « Fluid Speech Pro by FluidVoice. Built on NVIDIA Parakeet TDT 0.6B v3 and Moondream Parakeet Ultra. » | CC BY 4.0 |
| [Voix de Piper](https://github.com/OHF-Voice/piper1-gpl) | révisions dans `crates/local/src/catalogue.rs` | [Siwis](https://datashare.is.ed.ac.uk/handle/10283/2353) (français), [Alba](https://datashare.ed.ac.uk/handle/10283/3270) (anglais), [Davefx](https://github.com/NabuCasa/voice-datasets) (espagnol), [Paola](https://huggingface.co/datasets/paolapersico1/Voice-Dataset-Italian) (italien), [Faber](https://github.com/NabuCasa/voice-datasets) (portugais) | CC BY 4.0 pour les enregistrements de Siwis et d'Alba ; CC0 pour les autres |
| [openWakeWord](https://github.com/dscripka/openWakeWord) | modèles 0.5.1 | Mot de réveil, dont la méthode est reprise dans `engines/src/wake.rs` | Apache-2.0 ; CC BY-NC-SA 4.0 pour les modèles, sans usage commercial |

## Services, à installer à part

[Ollama](https://ollama.com), [Whisper](https://github.com/rhasspy/wyoming-faster-whisper), [Piper](https://github.com/rhasspy/wyoming-piper) et [openWakeWord](https://github.com/rhasspy/wyoming-openwakeword) par le protocole [Wyoming](https://github.com/OHF-Voice/wyoming), [Home Assistant](https://www.home-assistant.io) et [Open-Meteo](https://open-meteo.com) (données météo, CC BY 4.0). La position de la maison se cherche avec [Nominatim](https://nominatim.org), sur les données d'[OpenStreetMap](https://www.openstreetmap.org/copyright), © les contributeurs d'OpenStreetMap, ODbL.

## Sons

`crates/core/sounds` : composés pour AlbertOS par `scripts/sons.py`, sans aucun enregistrement. Domaine public, [CC0 1.0](https://creativecommons.org/publicdomain/zero/1.0/deed.fr).

## Inspirations et outils

- [Cornelius](https://github.com/lfpoulain/Cornelius) : principes d'un assistant dont les modules remplissent des cartes. Aucun code repris.
- [rasputin-os](https://github.com/geekdojo/rasputin-os) : modèle de mises à jour pour Raspberry Pi.
- Skills des agents dans `.claude/skills` : origines et licences dans [SOURCES.md](.claude/skills/SOURCES.md).
- Développé avec [Claude Code](https://claude.com/claude-code).
