# Plan : AlbertOS, dashboard domotique tactile et vocal en Rust

23 décembre 2026 · copie du [document partagé](https://claude.ai/code/artifact/e65362b3-b002-46b5-86ae-e809c3b667be)

## Résumé

AlbertOS est un terminal domotique tactile et vocal en Rust, branché sur tes LLM locaux, avec Home Assistant comme premier module. Le **core** porte le LLM et la voix ; les modules WASM sont ses outils et affichent des widgets. Il tourne sur Raspberry Pi et sur x86\_64, dans une image Buildroot avec mises à jour OTA.

| Brique | Choix |
| --- | --- |
| Projet | `/home/vincent/Projets/AlbertOS`, dépôt git, branche `main` |
| Langage | Rust, édition 2024, Pragmatic Rust Guidelines de Microsoft |
| Interface | Slint, affichage direct KMS, adaptable à l’écran |
| Assistant | Ollama par défaut, fournisseurs interchangeables, pilotés par le core |
| Voix | Wyoming par défaut (Whisper, Piper, openWakeWord), services en ligne possibles |
| Domotique | Home Assistant : entièrement dans un module, rien dans le core |
| Extensions | Modules WASM (Component Model, Wasmtime) |
| Matériel | Raspberry Pi 4 ou 5, mini PC x86\_64, QEMU pour les essais |
| Système | Buildroot LTS 2026.02.x, arbre `br2-external`, rootfs en lecture seule |
| Mises à jour | RAUC A/B : `tryboot` sur Pi, GRUB sur x86\_64 |

## Où en est le projet

- [x] Client Wyoming en Rust (`crates/wyoming`) : description du service, transcription, synthèse, mot de réveil.
- [x] 11 tests réussis, dont 6 contre un faux service bâti avec la bibliothèque Python officielle ; `clippy` sans avertissement.
- [x] Client, consignes, skills et plan commités dans `albertos.bundle`, à importer.
- [ ] Essai contre tes vrais Whisper, Piper et openWakeWord.
- [ ] Vérification de la version minimale de Rust déclarée (1.85) : essais faits avec 1.97 seulement.

L’interface, l’assistant, les modules et l’image restent à écrire.

## Principes

- **Core et modules :** le core est le seul à parler au LLM et à gérer la voix. Une capacité de plus est un outil ajouté, sans reflasher. Le core ne connaît aucun service domotique.
- **Inspirations :** [Cornelius](https://github.com/lfpoulain/Cornelius) (serveur Node et page web, modèle vocal en ligne, modules TypeScript qui remplissent des cartes, licence non commerciale) et agent-runner. On reprend les principes, pas le code.
- **Local :** par défaut, les modèles tournent sur ton serveur. Un service en ligne ne sert que si tu le choisis.

## Voix et LLM

| Étape | Qui s’en charge |
| --- | --- |
| Mot de réveil | openWakeWord, par Wyoming (port 10400 par défaut) |
| Parole vers texte | Whisper, par Wyoming (port 10300) |
| Choix des outils et réponse | Ollama par défaut, appelé par le core |
| Texte vers parole | Piper, par Wyoming (port 10200) |

- **Sans pipeline Assist :** le core parle directement aux services Wyoming.
- **Fin de parole :** le bouton pour parler suffit au début. Une détection de silence (VAD) dans le core est nécessaire avant le mot de réveil.
- **Interruption :** couper la synthèse dès que tu reprends la parole (le client le permet déjà).
- **Sécurité réseau :** Wyoming n’a ni chiffrement ni authentification, garde-le sur le réseau local.
- **Contexte Ollama :** même taille de contexte que les autres clients d’une instance, sinon le modèle se recharge.

### Fournisseurs interchangeables

Le core ne parle qu’à quatre interfaces Rust : `LanguageModel`, `SpeechToText`, `TextToSpeech` et `WakeWord`. Chaque fournisseur est un adaptateur, choisi dans la configuration.

| Fournisseur | LLM | Voix |
| --- | --- | --- |
| Ollama | adaptateur compatible OpenAI | non |
| OpenAI | adaptateur compatible OpenAI | adaptateur audio OpenAI |
| [OpenRouter](https://openrouter.ai/blog/announcing-audio-apis) | adaptateur compatible OpenAI | transcription et synthèse, à essayer avec le même adaptateur audio |
| Gemini | [mode compatible OpenAI](https://ai.google.dev/gemini-api/docs/openai) d’abord, natif si les outils posent problème | plus tard |
| Claude | adaptateur natif (API Messages) | non |
| Wyoming | non | STT, TTS et mot de réveil (déjà écrit) |

- **Deux adaptateurs LLM suffisent au départ :** compatible OpenAI et Claude. La [couche compatible d’Anthropic](https://platform.claude.com/docs/en/api/openai-sdk) sert surtout aux essais.
- **Format interne :** messages, outils et réponses en continu sont définis par le core ; chaque adaptateur traduit.
- **Choix séparés :** le LLM, la transcription et la synthèse se choisissent indépendamment. Le mot de réveil reste local.
- **Clés d’API :** sur `/data`, saisies dans la page d’administration, invisibles pour les modules.
- **Vie privée :** l’écran indique quand la voix ou le texte part vers un service en ligne.
- **Panne :** repli optionnel vers un second fournisseur, par exemple Ollama si Internet tombe.
- **Plus tard :** les modèles voix à voix (audio directement en entrée et en sortie) demanderaient une interface à part.

## Home Assistant

- **Tout dans le module :** connexion WebSocket, jeton, liste des entités visibles ou commandables, outils et tuiles.
- **Ce que le core fournit :** des capacités génériques (HTTP, WebSocket, configuration secrète, widgets), utilisables par n’importe quel module.
- **Actions sensibles :** pour une serrure ou le garage, le module n’agit pas tout de suite. Il affiche un bouton, et seul un toucher déclenche `on-action` ; le LLM ne le peut pas.
- **Caméras :** résumé du modèle vision produit par une automatisation Home Assistant, puis affiché par le module.

## Architecture

```text
AlbertOS/
  AGENTS.md      consignes pour les agents et les contributeurs
  docs/          règles Rust
  crates/
    wyoming/     client Whisper, Piper, openWakeWord (écrit)
    core/        agent LLM, voix, outils, état, configuration
    llm/         adaptateurs compatible OpenAI et Claude
    host/        Wasmtime, chargement des modules
    app/         interface Slint, templates de widgets
    admin/       page web locale de configuration
  wit/           contrat core <-> module
  modules/       home-assistant/  meteo/  calendrier/
  br2-external/  image Buildroot
  scripts/       build.sh, run-qemu.sh
```

- **Fils d’exécution :** Slint garde le fil principal, tokio et Wasmtime tournent à côté ; retour à l’écran par `slint::invoke_from_event_loop`.
- **État :** des fichiers sur `/data` (configuration, jetons, dernier rapport de chaque module) ; SQLite seulement pour de l’historique.
- **Développement :** backend `winit` sur PC, `linuxkms` sur l’appareil.

## Modules WASM

1. Tu parles ou tu écris.
2. Le core envoie à Ollama la demande et la liste des outils.
3. Le modèle choisit un outil, le core exécute le module.
4. Les widgets s’affichent ; le résumé retourne au modèle.
5. Le modèle répond, à l’écrit ou par Piper.

Les chiffres affichés viennent du module, pas du modèle. Un outil intégré `show_card` couvre les réponses sans module.

```mermaid
flowchart LR
  admin[Page d'administration] --> core[Core Rust : LLM, voix, permissions]
  core -- appel d'outil --> mods[Modules WASM]
  mods -- résultat --> core
  core -- widgets --> ui[Templates Slint]
  core <--> svc[Services : LLM, voix, réseau]
```

```wit
package albertos:module@0.1.0;

world module {
  import log: func(message: string);
  // réseau générique, limité aux hôtes approuvés
  import http-request: func(method: string, url: string, headers: list<tuple<string, string>>, body: option<string>) -> result<string, string>;
  import ws-connect: func(url: string) -> result<u32, string>;
  import ws-send: func(socket: u32, message: string) -> result<_, string>;

  record reply { summary: string, widgets: string }    // texte pour le LLM, blocs JSON pour l'écran

  export describe: func() -> string;                   // JSON : nom, config, permissions, outils
  export init: func(config: string) -> result<_, string>;
  export call: func(tool: string, args: string) -> result<reply, string>;
  export refresh: func() -> result<string, string>;    // tuile permanente, sans LLM
  export on-action: func(id: string) -> result<_, string>;
  export on-message: func(socket: u32, message: string) -> bool;   // vrai : rafraîchir la tuile
  export on-close: func(socket: u32);
}
```

- **Widgets :** `kpi`, `chart`, `table`, `timeline`, `text`, `actions`, `image`, un template Slint chacun.
- **Permissions :** un module ne voit que sa configuration (jetons compris) et les hôtes approuvés à l’installation. Il reste chargé entre les appels pour garder ses connexions.
- **Limites :** plafonds de mémoire et de temps par appel.
- **Ajout :** un `.wasm` déposé dans `/data/modules`, rechargé à chaud ; l’ancienne version reste en cas d’échec.
- **Versions :** WASI 0.2 (`wasm32-wasip2`) au début ; le contrat WIT n’évolue que par nouvelle version.

## Interface

Slint a été retenu plutôt que GPUI, qui exige un compositeur Wayland et dont le tactile n’est pas confirmé. La [licence gratuite « royalty-free » de Slint exclut l’embarqué](https://github.com/slint-ui/slint/blob/master/FAQ.md) : GPLv3 pour un projet ouvert, licence commerciale pour un produit fermé.

| Largeur logique | Disposition |
| --- | --- |
| Moins de 800 px | 1 colonne |
| De 800 à 1400 px | 2 ou 3 colonnes |
| Plus de 1400 px | 4 colonnes ou plus |

- **Tactile :** cibles d’au moins 48 px logiques.
- **Réglages :** échelle et rotation dans l’administration ; paysage et portrait.
- **Essais :** 800×480, 1280×720, 1920×1080 et 720×1280.

### Animation du core

Une petite animation montre ce que fait le core. Je propose un orbe en 2D avec un effet de profondeur : Slint n’a pas de moteur 3D intégré, et le Pi a peu de marge.

| État | Animation | Couleur |
| --- | --- | --- |
| En attente | respiration lente | bleu |
| En écoute | anneaux qui suivent le volume du micro | vert |
| En réflexion | particules en orbite, plus petites à l’arrière | violet |
| En réponse | barres qui suivent la voix | orange |
| En erreur | halo fixe et point d’exclamation | rouge |

- **Lisibilité :** chaque état a aussi un libellé, pour ne dépendre ni de la couleur ni du mouvement.
- **Sobriété :** une option réduit les animations ; mesurer le processeur au repos sur le Pi.
- **Code :** un composant `.slint` dans `crates/app`, piloté par l’état du core.

## Image et cibles

Un seul code produit deux images. Buildroot reste un sous-module non modifié ; ce qui t’est propre va dans `br2-external`.

|  | x86\_64 | Raspberry Pi |
| --- | --- | --- |
| Matériel | QEMU et mini PC | Pi 4 et Pi 5 |
| Démarrage | UEFI avec GRUB | Firmware Pi |
| Affichage | virtio-gpu, Intel ou AMD | v3d et vc4 |
| Bundle OTA | `albertos-x86_64` | `albertos-rpi` |

- **Base :** defconfigs Buildroot du PC EFI et du Raspberry Pi, glibc, systemd, libinput, Wi-Fi, NTP, SSH par clé.
- **Disque :** rootfs squashfs en lecture seule, `/data` en ext4.
- **Service :** `Restart=always` et watchdog systemd.
- **Itération :** compile en croisé et copie le binaire par SSH plutôt que de reflasher.
- **QEMU :** `virtio-tablet-pci` pour cliquer ; il ne valide ni `tryboot` ni les pilotes du Pi.

## Mises à jour OTA

RAUC écrit la nouvelle version dans le slot inactif ; l’ancien reste intact si l’essai échoue.

```mermaid
flowchart TD
  v{Nouvelle version ?} --> i[rauc install : signature vérifiée, slot inactif]
  i --> r[Un seul essai du nouveau slot]
  r --> h{Application saine après 2 min ?}
  h -- oui --> g[rauc status mark-good : nouveau slot par défaut]
  h -- non ou plantage --> o[Retour à l'ancien slot au redémarrage suivant]
```

- **Partitions (Pi) :** `autoboot.txt`, boot A et B, rootfs A et B, puis `/data`.
- **Modèle à copier :** [rasputin-os](https://github.com/geekdojo/rasputin-os) (Buildroot, RAUC, `tryboot`).
- **Limite du Pi :** le firmware ne compte pas les tentatives de démarrage, d’où le watchdog et le contrôle de santé.
- **Signature :** certificat dans l’image, clé privée hors du dépôt et sauvegardée.
- **Publication :** un tag Git déclenche la CI, qui produit les images et un bundle `.raucb` par cible, sur GitHub Releases ou ton serveur.
- **Déclencheur :** un timer systemd et un bouton dans l’interface.

## Façon de travailler

- **Commite souvent :** un commit par changement cohérent qui compile et passe les tests, plusieurs par étape.
- **Règles Rust :** les [Pragmatic Rust Guidelines](https://microsoft.github.io/rust-guidelines/agents/all.txt) sont copiées dans `docs/rust-guidelines.txt` et citées dans `AGENTS.md`.
- **Avant chaque commit :** `cargo fmt --all --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`.
- **Tests Wyoming :** `cargo test -- --ignored`, avec la bibliothèque Python `wyoming`.

**Skills des agents**, dans `.claude/skills/` : [slint](https://github.com/slint-ui/ai-plugins) pour l’interface, et [ceux de Jakub Krehel](https://github.com/jakubkrehel/skills/tree/main/skills) pour le mouvement, l’accessibilité, les couleurs et la mise en page. Ces derniers visent le web : on reprend leurs principes, pas leurs recettes CSS.

## Étapes

1. **Wyoming sur tes services :** essai avec l’outil `wyoming-cli`.
2. **Interface adaptable** en fenêtre sur ton PC, avec l’animation du core.
3. **Assistant du core :** les quatre interfaces, l’adaptateur compatible OpenAI branché sur Ollama, un premier outil écrit en dur.
4. **Modules WASM :** contrat WIT, capacités réseau et premier module.
5. Module **Home Assistant :** connexion WebSocket, entités permises, confirmations et tuiles.
6. **Voix :** micro, haut-parleur, bouton pour parler.
7. **Image x86\_64** dans QEMU, puis sur le mini PC.
8. **Administration :** page web locale, secrets, permissions.
9. **Image Raspberry Pi** sur le vrai matériel.
10. **A/B et RAUC**, avec essais de coupure de courant et d’image brisée.
11. **OTA automatique**, mot de réveil et VAD, veille.

## Risques

- **Écran, tactile et pilotes :** QEMU ne les valide pas.
- **Modèle Ollama :** il doit bien appeler les outils et répondre vite ; teste-le dès l’étape 3.
- **Version de Rust dans Buildroot :** Slint 1.19.1 exige Rust 1.95, plus que le 1.85 déclaré aujourd’hui dans le projet ; à relever avec l’interface. Wasmtime peut demander plus. Vérifie avant l’étape 7 ; au besoin, compile hors Buildroot.
- **Rotation :** `SLINT_KMS_ROTATION` tourne l’image seulement ; le tactile demande une règle udev.
- **CI :** un build Buildroot complet est lourd, un runner auto-hébergé avec cache aide.

## À décider

- [ ] Quel Pi ou mini PC, et quel écran ?
- [ ] Quel micro et quel haut-parleur ?
- [ ] Quoi afficher en premier ?
- [ ] Projet ouvert (GPLv3) ou produit fermé ?
