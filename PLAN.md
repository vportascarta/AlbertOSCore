# Plan : AlbertOS, dashboard domotique tactile et vocal en Rust

23 décembre 2026 · copie du [document partagé](https://claude.ai/code/artifact/e65362b3-b002-46b5-86ae-e809c3b667be)

## Résumé

AlbertOS est un terminal domotique tactile et vocal en Rust, branché sur tes LLM locaux, avec Home Assistant comme premier module. Le **core** porte le LLM et la voix ; les modules WASM sont ses outils et affichent des widgets. Il tourne sur x86\_64, et plus tard sur Raspberry Pi, dans une image Buildroot avec mises à jour OTA.

| Brique | Choix |
| --- | --- |
| Projet | Trois dépôts git côte à côte, branche `master`, sur [GitHub](https://github.com/vportascarta) : `AlbertOSCore` et `AlbertOSModules` publics, celui du site privé |
| Langage | Rust, édition 2024, Pragmatic Rust Guidelines de Microsoft |
| Interface | Slint avec slint-kit et SlintPlot, affichage direct KMS, à partir de 800×480 |
| Assistant | Ollama par défaut, fournisseurs interchangeables, pilotés par le core |
| Voix | Wyoming par défaut (Whisper, Piper, openWakeWord), services en ligne possibles |
| Domotique | Home Assistant : entièrement dans un module, rien dans le core |
| Extensions | Modules WASM (Component Model, Wasmtime) |
| Matériel | Mini PC x86\_64, QEMU pour les essais ; Raspberry Pi 4 ou 5 plus tard |
| Système | Dernière version stable de Buildroot (2026.11), arbre `br2-external`, rootfs en lecture seule |
| Mises à jour | RAUC A/B : `tryboot` sur Pi, GRUB sur x86\_64 |

## Où en est le projet

**Version 0.13.0** stable (27 décembre 2026) : un minuteur qui sonne s’arrête d’un mot. Essayée dans QEMU, puis confirmée sur le mini PC final. Le projet est en bêta. **Un PC x86 réel tourne** et se met à jour par RAUC, avec des versions signées par la vraie clé. Le détail de chaque version est dans `nouveautes.json`, dans le dépôt du site. Ce qui reste à faire est dans [À ajouter](#à-ajouter), [À corriger](#à-corriger) et [Suite proposée](#suite-proposée--étapes-12-à-19).

| Étape | État |
| --- | --- |
| 1. Wyoming sur tes services | Fait : client vérifié contre la bibliothèque officielle |
| 2. Interface adaptable | Refaite : page de repos, conversation en bulles, paramètres par catégories, dix thèmes et visage ; dessinée à trois tailles par `crates/app/tests/rendu.rs` |
| 3. Assistant du core | Fait : quatre interfaces, adaptateurs compatible OpenAI et Claude, repli |
| 4. Modules WASM | Fait : API des modules (WIT), réseau limité, rechargement à chaud, module météo |
| 5. Home Assistant | Fait : entités permises, commandes, confirmations, cartes par pièce, couleur des lampes, commandes des cartes de Mushroom |
| 6. Voix | Faite : bouton, fin de parole, interruption |
| 7. Image x86\_64 | Faite : accueil au doigt avec et sans câble, `/data` chiffré et rouvert par la puce, disque illisible sans elle, retour à l’usine ; en service sur un PC réel |
| 8. Administration | Faite : tous les réglages de l’écran, modules, appareil et mises à jour, page Matériel, suivi des conversations, journal des modules |
| 9. Image Raspberry Pi | En pause : pas de Pi 4 ou 5 pour l’essayer (26 décembre 2026). Rien d’autre n’en dépend |
| 10. A/B et RAUC | Fait sur x86\_64, mises à jour signées par la vraie clé en service sur le PC réel. Essais de panne : mise à jour par le réseau et par clé USB sans réseau, fausse signature, clé révoquée et retour en arrière refusés, interface qui plante, noyau illisible, coupure pendant l’installation |
| 11. OTA, mot de réveil, veille | Mot de réveil, VAD, mise à jour depuis l’écran, l’administration ou la nuit ; écran éteint pendant « Ne pas déranger » ; versions publiées depuis le dépôt du site, avec un site en cinq langues ; veille d’un moniteur ; à faire : publication par la CI |

**Langues :** l’écran, les textes du programme et les journaux existent en français, anglais, espagnol, italien et portugais (Brésil) ; la langue se choisit à l’accueil, dans les paramètres et dans l’administration. Les modules Météo et Home Assistant et les trois exemples aussi. La page d’administration et les descriptions d’outils suivent aussi. Les modules `demo` et `essai`, jamais installés sur un appareil, restent en français.

**Suite :** profils, musique et reconnaissance sont planifiés dans [Suite proposée](#suite-proposée--étapes-12-à-19), à approuver. Le module calendrier y trouve sa place, à l’étape 16.

### Essayer

```sh
# Sur un PC ; « Réglages » donne ensuite l’adresse et le code de l’administration
../AlbertOSModules/scripts/build-modules.sh ~/.local/share/albertos/modules
cargo run --release -p albertos

# L’image dans QEMU ; demande Docker et environ 21 Go
scripts/gen-keys.sh                 # une seule fois ; choisis un mot de passe et sauvegarde
ALBERTOS_SSH_KEY=~/.ssh/id_ed25519.pub scripts/build.sh x86_64
scripts/run-qemu.sh --neuf
```

### Démonstration

`scripts/demo.sh` montre tout sans service externe : une maison imaginaire, par pièces comme avec Home Assistant (`crates/test`), un faux modèle et une fausse voix (`crates/demo`) derrière la même API que les vrais.

- `scripts/demo.sh` ouvre l’application ; `--sans-son` évite le vrai micro et le vrai haut-parleur.
- `scripts/demo.sh verifier` joue 20 demandes, 6 gestes et une tâche programmée de bout en bout : chaque widget, plusieurs outils, échecs, confirmation, voix. À relancer après un changement du core ou de l’interface.
- `scripts/demo.sh film` et `scripts/demo.sh plaquettes` refont la vidéo et le PDF dans `output/demo`, avec la vraie interface. Les versions à montrer sont dans `docs/` et, pour la vidéo, dans le dépôt du site.

### Documentation

Un guide par lecteur : [core](docs/core.md) ici ; utilisation dans le dépôt du site ; modules dans `AlbertOSModules/docs`, écrit pour être donné à Claude. Celui du core couvre la construction, les clés et la publication. Dans le dépôt des modules, `scripts/nouveau-module.sh` crée un squelette et `scripts/essayer-module.sh` l’essaie dans le vrai hôte, avec une image de ses widgets. Un module peut vivre hors du dépôt et dans un autre langage : le programme embarque l’API et le banc d’essai ; `AlbertOSModules/scripts/nouveau-projet.sh` part d’un exemple en Rust, JavaScript ou Python, et `scripts/essayer-exemples.sh` les essaie. L’API 0.2 nomme `configure` l’ancienne fonction `init`, qui faisait planter l’outil Python.

### Décisions prises en route

- **Dernières versions partout :** Rust 1.98 au minimum (exigé par Wasmtime 52) et dernière version stable de Buildroot plutôt que la LTS. Buildroot 2026.11 fournit Rust 1.99, donc il compile l’application lui-même.
- **Composants Slint à part** (`crates/ui`) : Slint génère du code `unsafe`, interdit partout ailleurs.
- **Son :** le haut-parleur passe par `cpal`, qui sait quand un son sort et permet de les superposer ; il demande les en-têtes d’ALSA pour compiler (26 décembre 2026, à la place d’`aplay`). Le micro reste sur `arecord`, un programme que l’on arrête net.
- **Rendu logiciel sur x86\_64** (`SLINT_BACKEND=linuxkms-software`) : aucun pilote OpenGL dans l’image. La variante `device-gpu` servira au Pi.
- **Claude par son SDK Rust officiel**, encore en bêta.
- **Aucun module dans l’image** (24 décembre 2026) : copiés au premier démarrage seulement, ils n’étaient jamais mis à jour. Un appareil neuf démarre sans module et on les installe par un fichier `.wasm`, pris dans le magasin du site.
- **Trois dépôts côte à côte** (24 décembre 2026) : `AlbertOSCore`, `AlbertOSModules` et celui du site, chacun avec l’historique de ses fichiers. Un module se publie ainsi sans toucher au programme, et les nôtres sont écrits comme ceux des autres. En échange, un changement de l’API demande deux commits, le core d’abord.
- **Version et nouveautés par module :** chaque changement monte la version du module ; `scripts/version.py` le contrôle et en tire le journal. Un module dit la première version d’AlbertOS où il marche (`albertos`), et un appareil plus ancien le refuse depuis la 0.8.0.
- **Identifiant de module** (24 décembre 2026) : chaque module déclare le sien, `auteur.module`, comme `albertos.meteo`. À l'installation, il dit quel module mettre à jour, quel que soit le nom du fichier. Un ancien `meteo` sans identifiant devient ainsi `albertos.meteo` sans perdre ses réglages. L'identifiant ne prouve pas l'auteur : chaque fichier attend toujours un accord. Un module se retire depuis sa carte, avec ses réglages.
- **Magasin de modules :** une page du site, avec version, nouveautés, adresses jointes et empreinte. La page Modules de l’administration le lit aussi, pour installer et mettre à jour sans fichier.
- **Administration avec Web Awesome**, embarqué par `scripts/vendor-web.sh` : ni CDN, ni Node pour compiler.
- **Une base SQLite, `/data/history.db`, lisible du seul programme :** minuteurs et rappels, 1 000 conversations à relire à l’écran, 500 traces de débogage avec les paroles, 20 000 lignes de journal (modules et messages d’AlbertOS, secrets des modules masqués). Désactiver l’historique efface les conversations et n’en garde plus ; le journal, lui, reste. Ce qui est effacé est écrasé dans le fichier. Le micro n’est jamais enregistré, et le son des réponses reste en mémoire. Écritures groupées toutes les 5 secondes pour ménager la carte mémoire : une coupure de courant perd au plus ces dernières secondes.
- **Trois essais par version, et non un seul :** avec un seul, une coupure de courant dans les deux premières minutes ferait revenir en silence à l’ancienne version. Une interface qui plante est écartée sans attendre les trois essais.
- **Racine compressée en gzip :** GRUB y lit le noyau et ne connaît pas zstd.
- **Voix en flux :** la réponse est lue phrase par phrase pendant que le modèle l’écrit.
- **slint-kit-core embarqué** (`vendor/`, refait par `scripts/vendor-slint-kit.sh`) : ses versions figées excluaient Wasmtime. À retirer quand slint-kit les assouplit.
- **Volume appliqué au son par le programme**, et non par les réglages de chaque carte : le même curseur vaut pour le Realtek, le HDMI et l’USB. Au démarrage, l’appareil ouvre à fond les réglages propres aux cartes. Jamais sous 20 %, pour les minuteurs. L’étape 13 séparera la voix, les notifications et la musique.
- **Micros intégrés des PC Intel :** pilote SOF et microgiciels `sof-bin`, absents de Buildroot, donc dans `br2-external/package/sof-bin`. Les PC dont le son passe par SoundWire ne sont pas pris en charge.
- **Page Matériel de l’administration :** lecture seule, dans `/proc`, `/sys`, `udevadm`, `systemctl` et `journalctl`, sans passer par root ; le programme rejoint seulement le groupe `systemd-journal`. Ni numéros de série, ni adresses MAC.
- **i-slint-backend-linuxkms embarqué et corrigé** (`vendor/`, refait par `scripts/vendor-slint-linuxkms.sh`) : Slint 1.19.1 dessinait droit dans la mémoire vidéo et redessinait tout l’écran à chaque image. Relire cette mémoire pour un voile transparent prenait 522 ms par image en 1080p sur une puce Intel, contre 4 ms en mémoire ordinaire. À retirer quand Slint dessinera lui-même en mémoire ordinaire.
- **Visage BoopFace porté en Rust** (`crates/face`, licence MIT) : aucun moteur JavaScript.
- **Boutons à icône seule sous 1000 px de large**, avec leur texte au-delà ; le libellé reste lu par un lecteur d’écran.
- **Pas d’écran de moins de 800 px de large :** la disposition en portrait est abandonnée.
- **Deux modes, reconnus au lancement :** application (le programme seul, sur un ordinateur) et système complet (l’image). En application, ni Wi-Fi, ni heure, ni SSH, ni mise à jour, ni retour à l’usine : le système de l’ordinateur s’en charge.
- **Interface sans droits :** elle dépose une demande dans `/run/albertos/requests` ; `albertos-system`, en root, la vérifie et l’exécute (mises à jour, Wi-Fi, heure, SSH, retour à l’usine).
- **`chrono` et `zvariant`, plus maintenus :** Slint amène `chrono`, et l’accessibilité de Slint sur PC amène `zvariant` (absent de l’appareil). Aucune faille connue ; à retirer quand Slint les abandonnera. Notre code utilise `jiff`.
- **Installation de nuit désactivée par défaut :** la recherche a lieu, l’installation attend un accord.
- **Projet ouvert sous GPLv3** (`LICENSE`) : Slint embarqué, slint-kit et SlintPlot l’imposent sans licence payante. « GPLv3 seulement », comme Slint et SlintPlot. Qui reçoit une image doit pouvoir en obtenir les sources ; `make legal-info` de Buildroot les réunit. Un appareil vendu à des particuliers devra aussi permettre d’installer une version modifiée, malgré la signature des mises à jour.
- **Le français est la source des traductions :** les textes restent lisibles dans le code, et chaque dossier de `lang/`, français compris, est une langue en `.po`, trouvée à la compilation. Un test refuse un texte non traduit. Une langue sans dossier ne vaut que pour la voix. Les consignes générales données au modèle restent en français ; les descriptions d’outils sont traduites.
- **Clavier à l’écran** dans nos composants (`keyboard.slint`, `entry.slint`), d’après l’exemple officiel de Slint. Une ligne de saisie au-dessus des touches montre le texte ; le champ ne change qu’à la validation.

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

- **Tout dans le module :** connexion WebSocket, jeton, liste des entités visibles ou commandables, outils et tuiles. Il suit les choix d’affichage de Home Assistant : entités masquées et décimales des capteurs. Les lampes de couleur se règlent d’après la carte de Mushroom : un curseur à la fois, avec des options (`colors`, `color`, `tab`) ouvertes à tout module. Les autres commandes de Mushroom y sont aussi (`commands.rs`), sauf le code d’une alarme : tapé à l’écran, il passerait par le journal des modules.
- **Ce que le core fournit :** des capacités génériques (HTTP, WebSocket, configuration secrète, widgets), utilisables par n’importe quel module.
- **Actions sensibles :** pour une serrure ou le garage, le module n’agit pas tout de suite. Il affiche un bouton, et seul un toucher déclenche `on-action` ; le LLM ne le peut pas.
- **Conversation en pause** (26 décembre 2026) : devant une confirmation, le programme dit lui-même de toucher l’écran et n’appelle plus le modèle. La conversation reprend au choix, ou s’abandonne après deux minutes. Un « oui » à voix haute n’accorde rien.
- **Listes de module** (26 décembre 2026) : `describe` déclare une liste et ses champs, l’administration dessine le formulaire, et chaque geste arrive dans `call` sous un nom réservé, `@liste/save`. Les éléments vivent dans la base du module, partagés avec la voix. L’API ne change pas.
- **Caméras :** résumé du modèle vision produit par une automatisation Home Assistant, puis affiché par le module. Sera remplacé par les images envoyées au modèle d’Albert ([18.12](#1812-médias-pour-le-modèle)).

## Architecture

```text
AlbertOS/          simple dossier, pas un dépôt ; son CLAUDE.md présente les trois
AlbertOSCore/      le programme, l’image, l’API des modules et ce plan
  AGENTS.md      consignes pour les agents et les contributeurs
  .claude/skills/  skills des agents, dont les règles Rust
  crates/
    wyoming/     client Whisper, Piper, openWakeWord (écrit)
    core/        agent LLM, voix, outils, état, configuration
    llm/         adaptateurs compatible OpenAI et Claude
    host/        Wasmtime, chargement des modules
    test/        modules d’essai : demo et essai
    demo/        démonstration : vérification, film et images
    i18n/        traductions des textes Rust
    face/        visage animé, porté de BoopFace
    ui/          composants Slint et templates de widgets
    app/         programme : relie l’écran, le core, les modules et l’administration
    admin/       page web locale de configuration
  wit/           API core <-> module ; fait foi. Une version par fichier, dans versions/ ;
                 module.wit mène à celle en cours
  buildroot/     sous-module, non modifié
  br2-external/  image Buildroot
  docs/          guide du core et plaquettes
  scripts/       demo.sh, build.sh, bundle.sh, preparer.sh, version.sh, gen-keys.sh, run-qemu.sh, vendor-*.sh
  lang/          catalogues de traduction .po
  vendor/        slint-kit-core aux versions assouplies, i-slint-backend-linuxkms corrigé
AlbertOSModules/   les modules, chacun avec sa version
  modules/       google-maps/  home-assistant/  meteo/
  exemples/      un module par langage : rust/  javascript/  python/
  docs/          guide pour écrire un module
  outils/        contrôles communs à tous les modules
  scripts/       nouveau-module.sh, nouveau-projet.sh, essayer-module.sh, version.py, verifier.sh, preparer.py, fiche.py
  wit/           copie de l’API
Dépôt du site      ce qui est en ligne
  site/          pages, vidéo, nouveautes.json
  guide/         guide d’utilisation, en cinq langues
  magasin/       modules offerts et modules.json, écrits par AlbertOSModules
  serveur/       nginx en Docker Compose
  scripts/       verifier.py, prendre-modules.py, prendre-visuels.sh, publier-version.sh, publier.sh
```

**Entre les dépôts :** les deux dépôts publics préparent leurs fichiers chez eux et ne connaissent pas celui du site ; c'est lui qui vient les prendre et qui publie.

| Changement | Où, dans l’ordre |
| --- | --- |
| API ou hôte | `AlbertOSCore`, puis copie de `wit/module.wit` dans `AlbertOSModules`, dont `scripts/verifier.sh` essaie les modules dans le vrai hôte |
| Module | `AlbertOSModules` ; `scripts/preparer.py` le signe, puis le dépôt du site le range dans son magasin |
| Version d’AlbertOS | `AlbertOSCore`, avec ses nouveautés et le guide dans le dépôt du site |

- **Fils d’exécution :** Slint garde le fil principal, tokio et Wasmtime tournent à côté ; retour à l’écran par `slint::invoke_from_event_loop`.
- **État :** des fichiers sur `/data` (configuration, jetons, dernier rapport de chaque module) ; SQLite pour l’historique, les traces et le journal, avec recherche par mots (sans égard aux accents) et par jour.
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
package albertos:module@0.2.0;

world module {
  import log: func(message: string);
  // réseau générique, limité aux hôtes approuvés
  import http-request: func(method: string, url: string, headers: list<tuple<string, string>>, body: option<string>) -> result<string, string>;
  import ws-connect: func(url: string) -> result<u32, string>;
  import ws-send: func(socket: u32, message: string) -> result<_, string>;

  record reply { summary: string, widgets: string }    // texte pour le LLM, blocs JSON pour l'écran

  export describe: func() -> string;                   // JSON : nom, config, permissions, outils
  export configure: func(config: string) -> result<_, string>;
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
- **Versions :** WASI 0.2 (`wasm32-wasip2`) au début ; l’API des modules n’évolue que par nouvelle version, et l’ancienne restera acceptée un temps à partir de la v1 (étape 12).

## Sécurité

| Sujet | Choix |
| --- | --- |
| Administration | HTTPS avec un certificat fait par l’appareil ; le navigateur avertit, on peut passer outre, et l’empreinte est affichée dans À propos |
| Code d’accès | Choisi à l’accueil, 6 signes au moins ; essais comptés par appareil du réseau, attente de 30 s à 15 min après 5 échecs |
| Sessions | 1 h sans visite, 12 h au plus ; changer le code les ferme toutes |
| Secrets | Jamais réaffichés ; effacés si leur adresse ou les hôtes du module changent |
| Modules | Accord lié à l’empreinte du fichier ; hôtes déclarés avec leur raison ou saisis à la main, tout le reste est bloqué ; base de données à lui seul ; mise à jour sans accord seulement si elle est signée et ne demande rien de plus ; 512 Mo au plus, 64 Mo avant l’accord |
| Outils | Libre, sur accord à l’écran, ou désactivé, au choix pour chacun ; ils peuvent avoir leurs propres réglages |
| Home Assistant | Serrures, alarmes, ouvertures inconnues, scènes, scripts et boutons demandent un toucher ; les scènes peuvent être libérées |
| Mises à jour | Signées, seulement vers l’avant, par le réseau ou une clé USB ; une clé de signature volée se révoque (`scripts/gen-keys.sh renouveler`) |
| `/data` | Chiffré si l’appareil a une puce TPM 2 : le disque seul est illisible. L’appareil entier, lui, démarre sans rien demander |
| Réseau | Pare-feu : entrent l’administration, la découverte et SSH s’il est ouvert |
| SSH | Fermé par défaut, par clé seulement, ouvert dans l’administration. Il donne root : qui prend l’administration peut l’ouvrir |

- **Sans Secure Boot :** il faudrait signer GRUB et le noyau, inscrire nos clés dans chaque machine et revoir RAUC. Sans lui, quelqu’un qui a l’appareil en main peut le démarrer sur son propre système et demander la clé à la puce.
- **Clés :** l’autorité (`ca.key.pem`) ne sert qu’à créer et révoquer, la clé du système et celle des modules ; elle est protégée par un mot de passe et se range hors de la machine qui construit.

## Interface

Slint a été retenu plutôt que GPUI, qui exige un compositeur Wayland et dont le tactile n’est pas confirmé. La [licence gratuite « royalty-free » de Slint exclut l’embarqué](https://github.com/slint-ui/slint/blob/master/FAQ.md) : GPLv3 pour un projet ouvert, licence commerciale pour un produit fermé.

| Largeur logique | Panneau de la voix | Widgets | Boutons |
| --- | --- | --- | --- |
| De 800 à 999 px | 264 px | 2 colonnes | icône seule |
| De 1000 à 1599 px | 340 px | 2 ou 3 colonnes | icône et texte |
| 1600 px et plus | 420 px | jusqu’à 4 colonnes | icône et texte |

- **Page de repos :** la voix à gauche, les widgets choisis à droite.
- **Conversation :** elle remplace les widgets dès qu’on parle ou écrit. Les widgets des outils prennent place dans le fil. Retour au repos après une minute de calme.
- **Accueil au premier démarrage :** langue, sur un écran à part, code d’administration, réseau, son, puis code QR vers l’administration pour régler le reste. L’étape du réseau est sautée si un câble répond déjà ; sans Wi-Fi ni câble, elle demande d’en brancher un et repart seule dès qu’il répond.
- **Notifications :** un minuteur reste affiché avec son compte à rebours ; un rappel ou le résultat d’une tâche programmée arrive en bannière, puis attend dans le volet. Tout est dans SQLite et survit à un arrêt. Un minuteur ignore les réglages d’horloge tant que l’appareil reste allumé.
- **Canaux des modules :** chaque sorte de notification est affichée, silencieuse, analysée par l’assistant ou ignorée, au choix de la personne. Une notification déjà vue ne revient pas. Le texte d’un module est tenu pour étranger : l’analyse n’a pas d’outils, sauf permission par canal. `notify` et `withdraw` s’ajoutent à l’API sans casser les modules existants.
- **Son :** micro et haut-parleur se choisissent et s’essaient à l’accueil et dans les réglages.
- **Tâches programmées :** une demande faite en arrière-plan à intervalle ou à heure fixe. Le modèle répond « RIEN » s’il n’y a rien à signaler ; sinon, une seule notification par tâche, mise à jour ou retirée au passage suivant. Une tâche ne peut pas en créer d’autres.
- **Page de repos :** Réglages > Widgets > Déplacer les widgets, puis glisser. La disposition est gardée ; un nouveau widget va au bout de la colonne la plus courte.
- **Conversation :** le micro se rouvre si l’assistant pose une question (réglable : toujours ou jamais). Une minute sans rien faire ramène à la page de repos. L’historique se relit, se cherche et s’efface, une conversation ou toutes ; il ne garde ni photo ni bouton.
- **Paramètres :** Widgets, Conversation, Notifications, Son, Thèmes, Affichage, Langue, Réseau et Wi-Fi, Date et heure, Mise à jour, À propos. Les mêmes réglages se changent dans l’administration, sauf le Wi-Fi, l’heure à la main et le retour à l’usine, réservés à l’écran.
- **Tactile :** cibles d’au moins 48 px logiques.
- **Essais :** 800×480, 1280×720 et 1920×1080, et une page en 1440p et 4K.
- **Colonnes de cartes :** une en 800×480, deux en 720p et 1080p, trois en 1440p, quatre en 4K, en taille automatique. L’interface grandit avec l’écran (`app/zoom.rs`) : 1,5 fois en 1080p et 1440p, 2 fois en 4K.
- **Couleurs d’état :** une par sens (lumière, chaleur, froid, en ordre, à surveiller, problème), la même partout ; l’icône et le texte disent la même chose.

### Visage

Deux yeux animés sur un rond coloré montrent ce que fait le core.

| État | Expression | Couleur |
| --- | --- | --- |
| En attente | regarde autour, cligne ; un caprice toutes les 20 à 45 s, somnole, puis dort après 5 min, avec un sursaut de temps en temps | celle du thème |
| En écoute | un seul grand œil qui suit le volume du micro | vert |
| En réflexion | ovales qui tournent ; pendant un outil, examine, observe ou patiente | violet |
| En réponse | yeux qui suivent la voix | orange |
| Après la réponse | content ; fait non si on l’a interrompu, cherche autour de lui si personne n’a parlé ; approuve si un outil a réussi, se méfie si une confirmation attend | celle du thème |
| En erreur | déçu, puis refuse, puis se fâche si les échecs se suivent | rouge |

- **Expressions :** les 41 de BoopFace Embedded, déclenchées par `crates/app/src/avatar.rs`. La tête en 3D, les formes et les habillages de la version web ne sont pas repris.
- **Toucher :** le visage réagit au doigt, a le vertige à force, puis se fâche. Annuler une action lui fait dire non. Ses yeux filent du côté de la page de widgets qui arrive.
- **Lisibilité :** chaque état a aussi un libellé, pour ne dépendre ni de la couleur ni du mouvement. Le contraste des thèmes est vérifié par un test.
- **Sobriété :** une option fige le visage ; mesurer le processeur au repos sur le Pi.
- **Petites machines, à mesurer plus tard** (décidé le 26 décembre 2026) : le processeur au repos et pendant une demande, limité à deux puis quatre cœurs, puis sur un vrai mini PC. À surveiller : le dessin de l'écran, fait par le processeur sur un seul fil, surtout en 4K ; la compréhension, qui prend jusqu'à quatre fils ; l'absence d'avertissement si la machine est trop faible pour la voix. Le conseil du guide, quatre cœurs et 8 Go, reste une estimation.

## Image et cibles

Un seul code produit deux images. Buildroot reste un sous-module non modifié ; ce qui t’est propre va dans `br2-external`.

|  | x86\_64 | Raspberry Pi |
| --- | --- | --- |
| Matériel | QEMU et mini PC | Pi 4 et Pi 5 |
| Démarrage | UEFI avec GRUB | Firmware Pi |
| Affichage | virtio-gpu, Intel ou AMD | v3d et vc4 |
| Bundle OTA | `albertos-x86_64` | `albertos-rpi` |

- **Base :** defconfigs Buildroot du PC EFI et du Raspberry Pi, glibc, systemd, libinput, Wi-Fi, NTP, SSH par clé.
- **Disque :** rootfs squashfs en lecture seule, deux emplacements A et B de 1 Go, puis `/data` en ext4 sur tout le reste. Un appareil installé avec les emplacements de 512 Mo d’avant les garde : pour passer à 1 Go, il faut réécrire l’image, ce qui efface `/data`.
- **Service :** `Restart=always` et watchdog systemd.
- **Itération :** compile en croisé et copie le binaire par SSH plutôt que de reflasher.
- **QEMU :** `virtio-tablet-pci` pour cliquer ; il ne valide ni `tryboot` ni les pilotes du Pi.

## Mises à jour OTA

RAUC écrit la nouvelle version dans le slot inactif ; l’ancien reste intact si l’essai échoue.

```mermaid
flowchart TD
  v{Nouvelle version ?} --> i[rauc install : signature vérifiée, slot inactif]
  i --> r[Trois essais au plus du nouveau slot]
  r --> h{Application saine après 2 min ?}
  h -- oui --> g[rauc status mark-good : nouveau slot par défaut]
  h -- non ou plantage --> o[Slot écarté, retour à l'ancien]
```

- **Partitions (Pi) :** `autoboot.txt`, boot A et B, rootfs A et B, puis `/data`.
- **Modèle à copier :** [rasputin-os](https://github.com/geekdojo/rasputin-os) (Buildroot, RAUC, `tryboot`).
- **`grub.cfg` se met à jour aussi** (0.8.1) : RAUC ne remplace que la racine. `albertos-chargeur` l’échange d’un seul coup une fois la version confirmée ; `scripts/essayer-chargeur.py` coupe le courant à chaque écriture. Ses options du noyau viennent de `/boot/grubenv`, dans chaque version, comme données et non comme script. Le programme de GRUB, `bootx64.efi`, reste celui de l’installation.
- **Limite du Pi :** le firmware ne compte pas les tentatives de démarrage, d’où le watchdog et le contrôle de santé.
- **Signature :** l’image contient l’autorité et la liste des clés révoquées ; la clé de signature et l’autorité restent hors du dépôt, sauvegardées.
- **Versions :** `MAJEUR.MINEUR.CORRECTIF`, un seul numéro pour l’app et l’OS, dans `Cargo.toml`. Le mineur monte à chaque fonctionnalité, le correctif quand il n’y a que des corrections. Une préversion porte un suffixe, `-beta.1`, et reste sur le canal bêta. Les images d’essai numérotées jusqu’à 0.2.64 précèdent cette règle ; la première vraie version est la 0.2.0. RAUC refuse une version plus ancienne que celle en marche (`min-bundle-version`).
- **Clé USB :** un `albertos-x86_64-<version>.raucb` à la racine de la clé est proposé à l’écran. Même signature exigée, et rien ne s’installe sans un toucher.
- **Publication :** un tag Git déclenche la CI, qui produit les images et un bundle `.raucb` par cible, sur GitHub Releases ou ton serveur.
- **Adresse par défaut :** ajoutée à l’image à la construction, depuis un fichier hors du dépôt ; la page d’administration la change.
- **Déclencheur :** un bouton à l’écran ou dans l’administration, et l’interface à 3 h 30, heure de la maison.
- **Serveur :** dans le dépôt du site, un nginx en Docker Compose, en HTTP ; `scripts/publier-version.sh` y envoie une version, si ses nouveautés sont écrites, avec l’image d’installation en `.zip`. Le site présente aussi AlbertOS, les nouveautés et le guide d’utilisation, en cinq langues.
- **Dossier publié :** `albertos-x86_64.version` contient la version, et `albertos-x86_64-beta.version` la bêta en cours, s’il y en a une ; `albertos-x86_64-<version>.raucb` est à côté. `modules.json` décrit les modules du magasin.
- **Première installation :** une clé Ventoy avec Rescuezilla et l’image, sans ligne de commande, ou `dd` depuis un Linux d’essai. Le premier chemin est essayé de bout en bout dans QEMU (26 décembre 2026) : Rescuezilla lit l’image sur la clé où il a démarré.

## Façon de travailler

- **Commite souvent :** un commit par changement cohérent qui compile et passe les tests, plusieurs par étape.
- **Règles Rust :** les [Pragmatic Rust Guidelines](https://microsoft.github.io/rust-guidelines/agents/all.txt) forment le skill `rust-guidelines`.
- **Avant chaque commit :** `cargo fmt --all --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`.
- **Tests ignorés par défaut :** `cargo test -- --ignored`, avec la bibliothèque Python `wyoming` et les modules d’essai de `crates/test`, compilés par `scripts/build-modules.sh`.
- **Plusieurs dépôts :** un commit dans chacun, et l’`AGENTS.md` de chacun à lire avant d’y toucher.

**Skills des agents**, dans `.claude/skills/` : [slint](https://github.com/slint-ui/ai-plugins) pour l’interface, et [ceux de Jakub Krehel](https://github.com/jakubkrehel/skills/tree/main/skills) pour le mouvement, l’accessibilité, les couleurs et la mise en page. Ces derniers visent le web : on reprend leurs principes, pas leurs recettes CSS. `module-albertos` est dans `AlbertOSModules`.

**Un appareil est en service.** Le PC réel reçoit les versions publiées et garde de vraies données :

- **Matériel** (rapport du 24 décembre 2026) : portable Dell Inspiron 15 5510, Core i7-11370H (4 cœurs, 8 fils), 16 Go, Iris Xe, écran 1920 × 1080, disque NVMe de 512 Go, puce TPM 2. Micro intégré et Wi-Fi reconnus, emplacements A et B de 1 Go, `/data` chiffré. Au repos : 441 Mo de mémoire et 3 % du processeur.
- Chaque version stable doit s’installer par-dessus la précédente, et ses données rester lisibles après un retour à l’ancienne.
- Il n’accepte que des mises à jour signées par la même autorité. La perdre obligerait à réinstaller l’appareil, donc à effacer `/data` : elle doit être sauvegardée hors de ce poste.
- QEMU reste le premier essai, avec des clés d’essai ; le PC réel est le second.

## Étapes

1. **Wyoming sur tes services :** essai avec l’outil `wyoming-cli`.
2. **Interface adaptable** en fenêtre sur ton PC, avec l’animation du core.
3. **Assistant du core :** les quatre interfaces, l’adaptateur compatible OpenAI branché sur Ollama, un premier outil écrit en dur.
4. **Modules WASM :** API des modules (WIT), capacités réseau et premier module.
5. Module **Home Assistant :** connexion WebSocket, entités permises, confirmations et tuiles.
6. **Voix :** micro, haut-parleur, bouton pour parler.
7. **Image x86\_64** dans QEMU, puis sur un PC réel.
8. **Administration :** page web locale, secrets, permissions.
9. **Image Raspberry Pi** sur le vrai matériel.
10. **A/B et RAUC**, avec essais de coupure de courant et d’image brisée.
11. **OTA automatique**, mot de réveil et VAD, veille.

## Suite proposée : étapes 12 à 19

24 décembre 2026 · **proposition à approuver**, étape par étape. L'étape 12 est faite ; les 13 et 14 ont été approuvées et faites le 26 décembre 2026, et la 17 ensuite. Les versions citées ont été vérifiées ce jour-là.

| Étape | Donne | Dépend de |
| --- | --- | --- |
| 12. API des modules à interfaces versionnées | **Fait (0.11.0-beta.1)** : API v1.beta1 ; la cohabitation des versions vient avec la v1 | |
| 13. Mélangeur et volumes | **Fait (0.11.0)** : volumes séparés, sons qui se superposent | |
| 14. Pages de widgets | **Fait (0.11.0)** : plusieurs pages de repos | |
| 17. Voix locale | **Fait (0.11.0)** : mot de réveil, transcription et voix dans l'appareil, sur le processeur | |
| 15. Profils et page de configuration | Personnes, NIP, premier compte administrateur, accueil | 14 |
| 16. Modules par personne | Accès, réglages et données de chacun | 12, 15 |
| 18. Média | Page Média, pile `ffmpeg`, API v1.beta2, modules caméra et Radio Browser, dossier partagé, entrée ligne, Bluetooth | 13, 14 |
| 19. Reconnaissance | Voix, puis visage | 15, 16, 17 |

L'étape 12 passe en premier. La v1 de l'API attend au moins l'étape 16 : la portée « maison ou personne » en fait partie, et la changer après coup demanderait une version 2. L'étape 17 passe avant la 15 (décidé le 26 décembre 2026) ; les étapes gardent leur numéro. La 18 peut aussi être avancée : elle ne touche pas aux profils.

### 12. API des modules à interfaces versionnées

**Problème :** les fonctions de l'API 0.2 sont posées directement dans le `world`. Elles n'ont donc aucune version dans le fichier compilé, et Wasmtime ne peut pas rapprocher deux versions compatibles. Il ne le fait que pour des interfaces nommées, comme `albertos:module/http@1.2.0`.

- **Forme :** une interface par capacité fournie (`log`, `http`, `websocket`, `notifications`, `context`) et une interface `guest` pour ce que le module écrit.
- **Version :** l'API s'appelle **v1.beta1**, `1.0.0-beta.1` dans le fichier (décidé le 26 décembre 2026, à la place de 0.3.0). Une bêta ne marche qu'avec elle-même ; à partir de la v1, Wasmtime rapproche toutes les 1.x.
- **Base privée :** chaque module a son fichier SQLite, avec tout le SQL utile : `execute` et `batch`. Il ne voit que le sien. Une liste d'autorisations refuse le reste (`ATTACH`, `VACUUM`, tables temporaires) ; la place est limitée, 10 Mo au départ, comme la durée et les écritures d'une instruction.
- **Octets par HTTP :** `fetch` envoie et reçoit des images ou des fichiers ; `request` reste pour le texte.
- **Réglages :** un `settings.toml` par module, dans son dossier. La section `modules` de `config.toml` reste écrite, figée, pour un retour à la version précédente.
- **L'API remplace la version minimale :** un module ne déclare plus `albertos`. La fiche du magasin garde ce numéro, tiré de l'API, pour les appareils d'avant la 0.11.0.
- **API montrée partout :** carte du module, magasin, Réglages > Modules, et une notification quand un module autorisé n'est plus pris en charge.
- **Signature :** la clé des modules vient de la même autorité que celle du système, avec un usage à part. L'appareil met à jour seul, la nuit et si on le veut, les modules signés dont la nouvelle version ne demande rien de plus. Un module non signé s'installe à la main.
- **Dossiers indépendants :** chaque module d'`AlbertOSModules` est un projet à part, dans le langage de son choix.
- **Avant la v1 :** un changement cassant est permis, sans cohabitation. L'hôte n'accepte que l'API courante et refuse un module d'une ancienne API avec une phrase claire, qui demande sa nouvelle version ; ses réglages restent en place. Les nouveautés l'annoncent, et les modules recompilés entrent au magasin en même temps.
- **Essai :** cette étape sort d’abord sur le canal bêta (`0.11.0-beta.1`), avec ses modules recompilés.
- **Passage à la v1 :** ta décision, au plus tôt après l'étape 16. La dépréciation progressive commence là.
- **`context`** : `supports(nom)` dit si l'hôte connaît un widget ou une capacité, `current-user()` dit pour qui le module travaille (étape 16).

**À partir de la v1 :**

| Changement | Permis dans 1.x ? |
| --- | --- |
| Nouvelle fonction fournie, nouvelle interface fournie | Oui, version mineure |
| Nouveau champ facultatif dans un JSON (`describe`, widgets) | Oui ; l'hôte ignore un champ inconnu |
| Nouvelle fonction à écrire par le module | Oui, dans une interface facultative à part, que l'hôte cherche sans l'exiger |
| Champ ajouté à un `record`, signature ou sens modifiés | Non : version 2, à côté de la 1 |

**Dépréciation progressive, à partir de la v1 :** un changement cassant ne coupe jamais un module d'un coup. L'ancienne API et la nouvelle marchent ensemble un bout de temps, sur le même appareil.

| Phase | Ancienne API | Ce que voit la personne |
| --- | --- | --- |
| 1. Cohabitation | Marche comme avant, sans nouvelle capacité | Rien |
| 2. Déprécié | Marche encore | Sur la fiche du module et dans le journal : « à mettre à jour avant la version X » |
| 3. Retiré | Refusé, avec une phrase claire ; le module et ses réglages restent en place | Le module demande sa nouvelle version |

- **Durée :** au moins six mois entre les phases 1 et 3, dont trois en phase 2. Le retrait est annoncé dans les nouveautés, avec la version où il aura lieu.
- **Dans l'hôte :** un dossier `wit/` et un `bindgen!` par API encore acceptée, et un trait interne `Guest` avec un adaptateur pour chacun. Le reste du core ne connaît que `Guest` ; retirer une API revient à effacer son adaptateur.
- **Mise à jour d'un module :** il garde son identifiant, ses réglages, ses hôtes approuvés et la place de ses widgets en changeant d'API.
- **Garde-fous dans les tests, avec la v1 :** l'API publiée est copiée dans `wit/publie/`, dans `AlbertOSCore`, et comparée par `wit_component::semver_check`. Un `.wasm` compilé par version publiée y est gardé et relancé à chaque test : c'est la vraie preuve.
- **Dans `AlbertOSModules` :** il garde une copie de la seule API la plus récente, celle que ses modules visent. Le contrôle de `scripts/verifier.sh`, qui exige une copie identique, convient jusqu'à la v1 ; il sera ensuite à adapter aux dossiers par version.
- **Magasin :** il garde la dernière version de chaque module et dit quelle API elle suit. Pendant la bêta, les appareils restés en 0.10 ne peuvent donc plus installer de module depuis le magasin ; ceux qu'ils ont continuent de marcher. La 0.11.0 stable réglera cela.
- **API 0.2 :** remplacée par la v1.beta1, sans cohabitation. Météo, Home Assistant et les trois exemples (`AlbertOSModules`) y passent, comme `demo` et `essai` (`crates/test`). Sur le PC réel, les modules installés seront à mettre à jour juste après l'appareil.

**Publié le 26 décembre 2026 :** la bêta, Météo 0.2.0 et Home Assistant 0.3.0, signés. Elle tourne sur le PC réel, avec ses deux modules mis à jour. **Reste :** sortir la 0.11.0 stable, puis `current-user()` avec l'étape 16.

### 13. Mélangeur et volumes

**Fait le 26 décembre 2026.** Le mélange a été mesuré sur un PC, par ALSA et une sortie PipeWire virtuelle : trois sons superposés, musique à 20 % pendant la voix, puis revenue. **Reste :** l'essai sur le PC réel et un vrai haut-parleur USB.

**Problème de départ :** chaque son lançait son propre `aplay`. Sur l'appareil, un haut-parleur choisi (`plughw`) n'accepte qu'un programme à la fois : une notification pendant la musique aurait échoué.

- **Nouveau `crates/audio`** : une seule sortie ouverte, avec trois voies (voix, notifications, musique), chacune avec son volume, et un volume général. `Speaker` devient une voie du mélangeur ; `arecord` reste pour le micro.
- **`cpal` remplace `aplay`** : Sendspin doit savoir à quel instant un son sort, ce qu'un tube vers `aplay` ne dit pas. Il faudra les en-têtes d'ALSA pour compiler : la décision « rien d'ALSA pour compiler » tombe.
- **Baisse automatique :** la musique descend quand Albert écoute ou parle, et remonte ensuite.
- **Minuteurs :** jamais sous 20 %, même si les notifications sont coupées. Ils baissent aussi la musique ; une simple notification passe par-dessus.
- **Sortie :** ouverte au premier son, refermée après cinq secondes de silence, 48 kHz stéréo. L'heure de sortie de chaque bloc est connue ; l'étape 18 s'en servira.
- **La voie musique** n'a pas encore de lecteur : son curseur se règle et s'essaie, sans plus, jusqu'à l'étape 18.
- **Où régler :** les curseurs des trois voies s'ajoutent à Réglages > Son et à la page de configuration ; le volume général va aussi dans le volet ; et la voix (« baisse la musique »), par un outil `set_volume` du core.

**Fini quand :** une notification et une phrase se superposent à un son long, sur un vrai haut-parleur USB choisi à la main.

### 14. Pages de widgets

**Fait le 26 décembre 2026.** `crates/app/tests/pages.rs` joue les gestes sur une vraie configuration, en 800×480. **Reste :** l'essai au doigt sur le PC réel.

- **Écran :** on glisse d'une page à l'autre ; huit au plus. En bas, dans la marge, un point par page, ou son icône. À la souris, une flèche s'affiche de chaque côté des points. Retour à la première après une minute de calme, ou défilement de l'une à l'autre (Réglages > Widgets, 10 s à 5 min), qui saute les pages vides et que tout geste suspend une minute.
- **Édition :** ajouter, nommer, choisir une icône, ranger et supprimer dans Réglages > Widgets. Tenir un widget au bord de l'écran pendant qu'on le déplace le pose en tête de la page voisine, qui s'affiche. Supprimer une page rend ses widgets à la première.
- **Configuration :** `display.pages` remplace `display.layout`, qui reste écrit, figé, pour un retour à la version précédente. La disposition d'avant devient la page 1 au premier changement ; un widget nouveau va sur la première page.
- **Voix :** « montre la page Énergie », par l'outil `show_page` du core. La page s'affiche dès la réponse finie.
- **Un seul doigt pour trois gestes :** une page qui défile, un curseur tenu ou un widget déplacé gardent le doigt. Un geste vif parti sur un curseur règle le curseur, pas la page.

### 15. Profils et page de configuration

**Trois niveaux de confiance.** L'écran est partagé, donc il ne suppose jamais qui est là.

| Niveau | Comment | Donne |
| --- | --- | --- |
| Maison | Personne d'identifié | Pages et modules communs |
| Reconnu | Voix ou visage (étape 19) | En plus : ses pages, ses modules, son historique |
| Vérifié | NIP | En plus : ses jetons, ses réglages, l'administration, les actions sensibles |

Une photo ou un enregistrement peut tromper la reconnaissance : elle n'ouvre donc jamais le troisième niveau. Chacun peut aussi exiger le NIP pour tout ce qui est à lui.

- **Profil :** prénom, couleur, rôle (administrateur ou membre), NIP, thème, consignes pour l'assistant, pages personnelles. Douze au plus.
- **NIP :** 4 chiffres au moins, 6 pour un administrateur, gardé sous forme Argon2id. Essais limités comme aujourd'hui. Un NIP court ne résiste pas à qui copie le disque : c'est le chiffrement de `/data` qui protège, donc la puce TPM.
- **Premier compte :** administrateur. Le dernier administrateur ne peut être ni supprimé ni rétrogradé.
- **NIP oublié :** un administrateur le remplace. Pour le seul administrateur, un code de secours est montré une fois à l'accueil ; sans lui, il reste le retour à l'usine. Le code affiché dans À propos disparaît.
- **Session à l'écran :** l'avatar en haut du panneau de la voix montre qui est actif ; on le touche pour changer ou partir. Retour à Maison après deux minutes de calme, réglable. Changer de personne commence une nouvelle conversation, pour que rien ne passe de l'une à l'autre.

**Données :** un dossier par personne, `/data/albertos/users/<id>/`, avec son profil et sa propre base SQLite (conversations, rappels, tâches, notifications).

- Supprimer quelqu'un revient à effacer un dossier.
- Après un retour à l'ancienne version (A/B), celle-ci ignore ce dossier : elle ne montre rien de personnel et n'abîme rien.
- L'administrateur ne lit pas les conversations des autres. Le journal garde l'événement, sans les paroles.
- Une notification personnelle affiche « Pour Léa » tant que Léa n'est pas là. Une tâche programmée s'exécute avec les droits de son propriétaire.

**La page d'administration devient la page de configuration :** on y entre avec son prénom et son NIP. Les prénoms n'y sont pas proposés, pour ne rien dire à un inconnu du réseau.

| Membre | Administrateur, en plus |
| --- | --- |
| Mon profil, mes pages, mes modules, mes conversations, mes rappels | Personnes et accès, installation des modules, assistant, voix, appareil, journal |

Côté serveur, `/api/me` et `/api/admin` sont deux routeurs, chacun derrière son contrôle de rôle. Un test appelle chaque route d'administration avec une session de membre et attend un refus.

**Accueil :** Langue → Ton profil (prénom, NIP, code de secours) → Réseau → Son et volumes → Voix locale, si la machine suffit → Autres personnes, facultatif → Code QR. **Réglages > Personnes** permet ensuite d'ajouter, de modifier et de supprimer.

**Appareil déjà réglé :** au premier démarrage, l'écran demande l'ancien code, puis un prénom et un NIP. Tout ce qui existe reste à la maison.

**Fini quand :** l'accueil, la mise à jour d'un appareil existant et le retour à l'ancienne version sont essayés dans QEMU, puis la mise à jour sur le PC réel.

### 16. Modules par personne

`describe` déclare une portée, obligatoire :

```json
{ "name": "Courriel", "scope": "user" }
```

| | `global` | `user` |
| --- | --- | --- |
| Exemple | Météo, Home Assistant | Courriel, agenda |
| Exemplaires | Un pour la maison | Un par personne qui l'active : mémoire, connexions et jetons séparés |
| Réglages | Par un administrateur | Par chacun ; un réglage marqué `"shared": true`, comme un identifiant d'application, par l'administrateur |
| Widgets | Pages communes et personnelles | Pages personnelles seulement |

- **Installation :** un administrateur approuve toujours le fichier et ses hôtes, puis choisit qui y a accès : tout le monde, même sans être identifié, ou certaines personnes. L'assistant ne voit que les outils permis à la personne qui parle.
- **Qui demande :** `context.current-user()` rend un identifiant opaque, un prénom et le niveau de confiance, ou rien pour Maison. L'identifiant diffère d'un module à l'autre.
- **Outils sensibles :** un mode `verify` s'ajoute à `free`, `ask` et `off` ; il exige le NIP. Il conviendrait à une serrure.
- **Coût :** le code compilé est partagé, seule la mémoire de travail se multiplie. À mesurer avec un module Python, le plus lourd, et quatre personnes.
- **Preuve :** le module calendrier, prévu mais jamais écrit, naît dans `AlbertOSModules` et devient le premier module `user`.

**Fini quand :** deux personnes ont chacune leur agenda sans voir celui de l'autre, y compris dans les outils, les notifications et le journal. L'API peut alors passer en v1, si tu le décides.

### 17. Voix locale

Un programme à part, `albertos-engines`, fait les calculs. AlbertOS lui parle **en direct**, par un canal privé et sans port réseau (décidé le 26 décembre 2026) ; Wyoming reste pour un serveur externe. Le core garde ses interfaces : « Dans cet appareil » n'est qu'un choix de plus à côté de l'adresse d'un serveur, et la même chose marche en mode application.

**Fait (0.11.0-beta.7), essayé sur un PC avec les vrais modèles.** La voix suit la langue de l'interface, un message et une notification suivent l'installation, et les modèles choisis restent en mémoire. Essayée sur le PC réel. Le mot « OK Albert » est confirmé avec une vraie voix (27 décembre 2026). **Reste :** les délais à mesurer. Il n'y a pas de repli automatique vers un serveur si les moteurs tombent.

**Un seul moteur, ONNX Runtime, sur le processeur** (décidé le 26 décembre 2026) : il fait tourner les modèles d'openWakeWord, de Whisper et de Piper. Les projets `wyoming-*` en sous-modules ont été écartés : ils auraient mis Python et deux moteurs dans l'image.

| Usage | Modèle | Bibliothèque |
| --- | --- | --- |
| Mot de réveil | openWakeWord, ou le tien | `ort`, lié au même ONNX Runtime |
| Transcription | Fluid Speech Pro, une amélioration de Parakeet v3 (801 Mo) | `sherpa-onnx` |
| Synthèse | Piper, une voix par langue | `sherpa-onnx` |

- **Choix par usage,** éteints au départ, dans Réglages > Voix et dans l'administration. L'écran donne la taille et la licence de chaque modèle, et un bouton essaie la voix. Pas encore d'avertissement si la machine est trop faible.
- **Modèles sur `/data`, jamais dans l'image :** chaque emplacement A/B fait 1 Go, dont 176 Mo déjà pris, et une mise à jour ne peut pas l'agrandir. Le catalogue, dans l'image, donne l'adresse et l'empreinte SHA-256 ; un modèle altéré est refusé. Reprise après coupure, et suppression à l'écran.
- **Service systemd à part, dans l'image** (décidé le 26 décembre 2026) : `albertos-engines.socket` ouvre une socket Unix que seul AlbertOS peut joindre. Le service ne démarre qu'à la première connexion, donc jamais si aucun usage n'est réglé sur « Dans cet appareil », et s'arrête quand AlbertOS raccroche. Il a sa propre limite de mémoire et ses propres droits.
- **Panne :** la connexion se ferme, AlbertOS se reconnecte après une courte pause et systemd relance le programme ; l'écran ne s'arrête pas.
- **Sur un PC, sans l'image :** pas de service à installer, AlbertOS lance le programme lui-même, avec les mêmes messages.
- **Espace de travail séparé,** `engines/`, dans `AlbertOSCore` mais hors de son `Cargo.toml` : il part dans l'image avec le programme, mais ces bibliothèques C++, longues à compiler, ne doivent pas ralentir le reste.

- **Ne pas écouter :** l'oreille sous le visage, ou un interrupteur de l'administration, coupe le mot de réveil, celui de l'appareil comme celui d'un serveur (0.11.0-beta.8). Le micro reste fermé ; seul « Parler » l'ouvre.
- **Ton propre mot de réveil :** un fichier `.onnx` ajouté depuis l'administration, avec le texte à afficher, comme « OK Albert », montré partout à la place du nom du fichier. Le mot se choisit aussi à l'écran.
- **Choix faits sur l'appareil :** pour chaque usage, « Dans cet appareil » ou un serveur, puis le modèle, sa taille et sa licence, son téléchargement et sa suppression.

**Premier essai (26 décembre 2026),** sur un Core Ultra 5 125H, avec `sherpa-onnx` 2.0.4 et ONNX Runtime 1.28.2. Douze phrases de maison dites par la voix Siwis, sans vrai enregistrement ; le bruit est à 10 dB, avec un écho.

| Mesure | Résultat |
| --- | --- |
| Whisper `base` | 0,4 s ; 15 % de mots faux, 49 % avec du bruit ; 0,36 Go de mémoire |
| Whisper `small` | 1,1 s ; 6 % de mots faux, 20 % avec du bruit ; 0,83 Go de mémoire |
| Parakeet v3 | 0,23 s ; 4 %, 6 % avec du bruit ; 0,77 Go de mémoire |
| **Fluid Speech Pro** | 0,27 s ; 6 %, 4 % avec du bruit ; 0,8 Go de mémoire |
| Piper, voix Siwis | 25 à 30 fois plus vite que la parole |
| openWakeWord | 1,3 ms par bloc de 80 ms |
| Buildroot | se lie hors ligne avec sa chaîne et tourne avec les bibliothèques de l'image ; 33 Mo |

- **Fluid Speech Pro est retenu** pour la transcription. Ses erreurs restantes sont surtout des façons d'écrire (« 20 heures » pour « 20h »). Sur ces phrases, il fait jeu égal avec Parakeet v3 ; ses auteurs le donnent deux fois meilleur, mais n'ont pas mesuré le français. Il reconnaît la langue seul.
- **espeak-ng à ajouter à l'image :** depuis sa version 2.0, `sherpa-onnx` ne transforme plus le texte en phonèmes, dont les voix de Piper ont besoin. Il est sous GPLv3, comme AlbertOS.
- **« OK Albert » :** aucun modèle n'existe. openwakeword.com, un service indépendant du projet, en entraîne un pour environ 6 francs suisses, pour un usage personnel et non commercial : AlbertOS ne peut donc pas le livrer. Il l'estime à 55 % de détection dans des conditions très bruitées en français, 70 % avec ses voix par défaut. L'entraîner nous-mêmes reste possible, mais le projet ne documente que l'anglais.

**Licences :** les modèles fournis par openWakeWord sont réservés à un usage non commercial, et chaque voix Piper a la sienne. Cela convient à AlbertOS, projet ouvert sans but commercial. Le dépôt et l'image ne les contiennent pas, car la GPLv3 permet à d'autres un usage commercial que ces modèles interdisent : l'appareil les télécharge à la source, après avoir montré leur licence.

**Fini quand :** Internet coupé et aucun serveur vocal, avec Ollama sur le réseau de la maison, on réveille Albert, on lui parle et il répond ; délais mesurés et notés ici.

### 18. Média

Une page, un lecteur et une pile `ffmpeg` pour le son, les photos, la vidéo et les caméras. Le détail non marqué « décidé » est proposé, à approuver.

**Décidé le 27 décembre 2026 :**

- **L'appareil joue seul,** sans aucun autre serveur.
- **Une seule page Média,** à la place de la page Musique prévue d'abord.
- **Le core joue, les modules fournissent :** les sources sont des modules, Radio Browser en premier. Le Bluetooth, l'entrée ligne et le dossier partagé restent dans le core, car un module n'a accès ni au matériel, ni aux fichiers, ni au son.
- **Image ou photo :** deux mots, deux places, à garder dans le programme comme à l'écran. Une **image** informe et se renouvelle (caméra, carte radar) : elle peut aller dans une tuile, par le widget `image` actuel. Une **photo** se regarde : elle s'ouvre dans la page Média, comme le son, la vidéo et une caméra en direct. Il n'y a donc pas de widget vidéo ni photo ; une tuile peut avoir un bouton qui ouvre la page.
- **Tout se commande** au doigt et à la voix.

**Ordre proposé :**

| | Donne | Fini quand |
| --- | --- | --- |
| 18.0 Tampons audio | Une taille de bloc que chaque carte accepte, et un fil du son prioritaire | Un son sort de `default`, de l'EMEET et de l'audio Intel du mini PC, sans à-coup pendant qu'Albert transcrit |
| 18.1 Pile `ffmpeg` | Programme isolé, relais du réseau, formats complétés | Une image de la C100 et une heure de radio passent par lui ; il ne joint rien d'autre |
| 18.2 API v1.beta2 | `media`, notifications à bouton, listes complétées, HTTP en arrière-plan, images pour le modèle | Le module d'essai se sert de chaque nouveauté ; Météo, Google Maps et Home Assistant recompilés |
| 18.3 Module caméra | ONVIF : image en tuile, mouvement, réglages selon la caméra | La C100 s'ajoute depuis l'administration ; passer devant elle notifie en moins de 5 s |
| 18.4 Lecteur, page et commandes | Page Média pour le son, file, favoris, outils du core | Tout se commande au doigt et à la voix, avec des notifications et des questions par-dessus |
| 18.5 Module Radio Browser | Première source | Une heure de radio sans coupure, reprise seule après une panne du réseau |
| 18.6 Dossier partagé et photos | `/data/media` par SMB, bouton « Ouvrir » | Un fichier déposé depuis Windows, macOS et Linux s'ouvre ; disque plein et mauvais mot de passe essayés |
| 18.7 Vidéo | Fichiers, puis caméras en direct | Une caméra H.264 en direct sur le mini PC, sans gêner la voix ; charge mesurée et notée ici |
| 18.8 Autre sortie | Un haut-parleur pour la musique | Albert parle sur l'EMEET pendant que la musique joue, et baisse, sur l'audio Intel |
| 18.9 Entrée ligne | Une platine ou un téléviseur branché à l'appareil | Une heure sans dérive ni coupure, micro toujours utilisable |
| 18.10 Bluetooth | Le téléphone joue sur l'appareil, puis les enceintes | Une heure de musique d'un vrai téléphone, avec titre, artiste et commandes |
| 18.11 Pochettes en ligne | Option éteinte par défaut | Rien ne part vers un service externe tant qu'elle est éteinte |
| 18.12 Médias pour le modèle | Albert regarde une image, une photo ou une vidéo, et écoute un extrait | « Est-ce qu'il y a une auto dans la cour ? » reçoit une réponse juste avec un modèle local ; délai noté ici |

Les 18.0 à 18.11 font la 0.15.0 (décidé le 27 décembre 2026). Elles sortent en bêtas, et l'API n'est figée qu'à la fin : les modules publiés ne changent qu'une fois. La 18.12 suivra.

**Confirmé sur la C100 avec la beta.4 :** la caméra et son direct. Reste une alerte avec sa photo : la C100 les envoyait, le module Caméras 0.1.0 les ignorait. Le 0.2.0, publié avec la beta.5 le 28 décembre 2026, les prend et en fait une source de la page Média. Confirmée sur la vraie caméra le 28 décembre 2026. La C100 coupe chaque demande d'alertes tant que deux abonnements vivent chez elle, et garde dix minutes celui qu'on oublie : le 0.2.3 reprend le sien après un redémarrage. Une autre application abonnée en ONVIF, comme Home Assistant, aurait le même effet. Confirmé sur la vraie caméra : la reprise après un redémarrage, et les alertes de mouvement et de personne. Pour voir ce qu'une caméra répond : `scripts/essayer-alertes.py`, dans `AlbertOSModules`.

**Où en est la 0.15 :** la 0.15.0-beta.5 reprend les essais de la personne sur la beta.4 : page Média qui se refermait, vidéo décodée à la taille de l'écran, pochettes, suppression dans Mes fichiers, chemin, titre qui défile, danse. La 0.15.0-beta.4 est publiée sur le canal bêta, avec six modules, le 27 décembre 2026. À faire dans la suivante :

- **Réglé dans la beta.5.** Les deux points suivants : l'essai donnait un nom fini par des chiffres, que systemd change au lieu d'en ajouter, et le disque de l'ordinateur d'essai ralentissait QEMU. La demande bloquée après cinq essais, elle, s'est vue sur le mini PC.
- **`essayer-partage.py` échouait** quand deux appareils ont le même nom : le changement de nom n'arrive jamais jusqu'à l'administration, relue chaque seconde. Relue toutes les 4 s, elle le montre. Cause probable, à confirmer : systemd bloque une demande répétée plus de cinq fois en dix secondes, donc `StartLimitIntervalSec=0` sur `albertos-request@`.
- **La fin de cet essai n'a pas tourné** depuis la beta.2 : fermer le partage juste après une copie de 1 Go, corrigé par `60-albertos.conf`, reste à vérifier.

#### Vue d'ensemble

```mermaid
flowchart LR
  mods[Modules : Radio Browser, caméra] -- adresse, titre, couverture --> media
  local[Core : dossier, entrée ligne, Bluetooth] --> media[crates/media : file, état, favoris]
  outils[Voix, écran, administration] -- commandes --> media
  media <-- socket --> prog[albertos-decoder : ffmpeg, sans réseau]
  media -- relais, adresses permises --> net[Internet et caméras]
  media -- voie musique --> mix[Mélangeur]
  media -- photos et vidéo --> page[Page Média]
```

#### 18.0 Tampons audio

**Problème (journal du mini PC, 27 décembre 2026) :** `default` échoue avec « Buffer size 1920 is not in the supported range 1024..=1024 », et aucun son n'en sort. `crates/audio/src/output.rs` impose 1 920 trames, soit 40 ms.

**Fait le 27 décembre 2026,** essayé avec des cartes imitées. **Reste :** le mini PC, pour les trois sorties.

- **Taille du bloc :** la nôtre d'abord ; refusée, la plus proche parmi celles que la carte accepte ; refusée encore, la sienne. La taille retenue va dans le journal détaillé.
- **Priorité du fil du son,** à la place de la réserve prévue d'abord : `cpal` ne garde que deux blocs, et le fil qui viderait une réserve est justement celui qui se réveillerait en retard. Il passe donc devant le dessin et les calculs (`LimitNICE=31`, sans temps réel ni droit de plus).
- **À-coups comptés,** et dits en une ligne à la fermeture de la sortie : ils apparaissent dans les messages de la page Matériel.
- **Si les à-coups restent** sur le mini PC : garder plus de deux blocs, ce qui demande de corriger `cpal`.

**Les réserves de toute la chaîne,** pour qu'aucune ne s'ajoute en cachette. Valeurs de départ, à régler sur des mesures :

| Endroit | Réserve | Si elle se vide |
| --- | --- | --- |
| Carte | Deux blocs, 42 à 80 ms | À-coup compté |
| Radio, fichier | 2 à 5 s avant de jouer | Pause, « reconnexion », puis reprise |
| Caméra en direct | La plus courte possible, moins de 1 s | Image sautée |
| Vidéo d'un fichier | 1 s, le son mène | Image sautée |
| Entrée ligne | 40 à 100 ms | Vitesse ajustée très légèrement |
| Bluetooth | 100 à 200 ms | Vitesse ajustée ; silence bref si le téléphone décroche |

#### 18.1 Pile `ffmpeg`

**Déjà fait :** FFmpeg 9.0.3 est dans l'image depuis la 0.15.0-beta.1, sans ses parties GPL, qui interdiraient OpenSSL. `scripts/essayer-ffmpeg.py` réussit sur HTTP, HTTPS, RTSP et RTSPS. `scripts/essayer-camera.py` essaie une vraie caméra, à lancer à la main : il demande le mot de passe sans le garder. La mise à jour grossit de 5,1 Mo, à 240,7 Mo. Cette image, non publiée, est essayée dans QEMU : appareil neuf, mise à jour depuis la 0.14.1 et coupure de courant (27 décembre 2026). Rien ne s'en sert encore.

**Fait le 27 décembre 2026 :** `crates/decoder`, `crates/media` et `crates/core/src/reach.rs`. Essayé avec le `ffmpeg` du poste sur une radio et son titre, du HLS, une redirection interdite, un film, et une caméra imitée en RTSP et RTSPS. **Reste :** l'essai dans l'image, et la C100.

- **Programme `albertos-decoder` :** construit sur le modèle d'`albertos-engines`, avec une socket systemd, un programme par média, et les messages dans `crates/link`. Il lance `ffmpeg`, seul à lire ce qui vient du dehors, et ne voit ni réglages, ni conversations. Sur un PC, sans l'image, AlbertOS le lance lui-même avec le `ffmpeg` du poste.
- **Quatre travaux :** examiner un flux, en tirer une image JPEG, le jouer en PCM 48 kHz stéréo, le jouer en images et en son. Aucune option de `ffmpeg` ne vient d'un module, d'un réglage ou du modèle.
- **Aucun accès au réseau (`PrivateNetwork=yes`) :** le programme n'a que sa propre boucle locale. Il y ouvre un port, qui passe par la socket jusqu'au relais du core.
  - **HTTP, HTTPS et HLS :** le relais est un proxy. Chaque connexion est contrôlée, y compris les redirections et les morceaux d'un flux HLS. Le chiffrement reste vérifié par `ffmpeg`.
  - **RTSP et RTSPS :** en TCP seulement. Le relais mène à la caméra permise, et le core fait lui-même le TLS. À la maison, le premier certificat vu est retenu, et un autre est refusé ensuite ; sur Internet, une autorité doit le signer.
  - **À vérifier tôt :** la C100 doit accepter l'authentification quand `ffmpeg` croit parler à la boucle locale. Sinon, le relais réécrit l'adresse.
- **Adresses :** un module joint ce que ses règles permettent (18.2). Le contrôle porte sur l'adresse IP trouvée, à chaque connexion : un nom d'Internet qui mène à la maison est refusé.
- **Limites :** mémoire, processeur et durée par travail ; une photo ou une vidéo trop grande est réduite ou refusée. La voix passe avant.
- **Pannes :** un flux en direct reprend seul, après 1 s, puis 2, 4, jusqu'à 30 s ; la page dit « reconnexion ». Un fichier illisible donne une phrase claire.
- **À ajouter au paquet :**

| Pour | Composants |
| --- | --- |
| Relais | protocole `httpproxy` |
| Fichiers personnels | conteneur AVI ; MPEG-4, AC-3, E-AC-3, MP2 et WMA |
| Photos | WebP ; orientation des photos de téléphone |
| Bluetooth, plus tard | SBC, si BlueALSA n'est pas retenu |
| À étudier | HEIC des iPhone, AV1 (`dav1d`) |

#### 18.2 API v1.beta2

**Fait le 27 décembre 2026,** modules publiés recompilés et essayés. L'API ne sera figée qu'à la 0.15.0.

Tout ce qui touche au contrat se fait en une fois. Chaque changement va d'abord dans `wit/`, ici, puis dans `AlbertOSModules`.

```wit
interface media {
  /// Adresse http, https, rtsp ou rtsps, avec ses en-têtes. Un mot de passe va dans l'adresse.
  record stream { url: string, headers: list<tuple<string, string>> }

  /// Ce que la page montre autour. `cover` est une adresse ; il ne sert que pour un son.
  record about { title: string, subtitle: string, cover: option<string>, live: bool }

  record info { video: option<tuple<u32, u32>>, audio: bool, codec: string, seconds: option<f64> }
  enum state { opening, playing, paused, reconnecting, closed }

  /// Une image JPEG du flux, pour une tuile, une notification ou le modèle.
  snapshot: func(source: stream, max-width: u32) -> result<list<u8>, string>;
  probe: func(source: stream) -> result<info, string>;

  /// Ouvre dans la page Média. Le core reconnaît un son, une photo ou une vidéo.
  /// Permis seulement pendant `call` ou `on-action`.
  open: func(source: stream, about: about) -> result<u32, string>;
  update: func(id: u32, about: about) -> result<_, string>;
  close: func(id: u32) -> result<_, string>;
  status: func(id: u32) -> state;
}
```

- **Rien ne s'ouvre tout seul :** il faut une demande de la personne, à la voix ou par un bouton. Un module ne touche qu'à ce qu'il a ouvert, et ne reçoit jamais de son.
- **Ouvrir la page :** `"media": { "open": true }` dans `describe`.
- **Une permission est une adresse et un moyen (décidé le 27 décembre 2026) :** chaque règle de `hosts` dit par quelles interfaces de l'API elle vaut. L'accord porte sur les deux ensemble.

```json
"hosts": [
  { "host": "de1.api.radio-browser.info", "for": ["http"], "why": "Chercher des stations" },
  { "host": "https://*", "for": ["media"], "why": "Jouer la station choisie" }
]
```

| `for` | Le module peut | Il en reçoit |
| --- | --- | --- |
| `http` | Envoyer et lire ce qu'il veut | Toute la réponse |
| `websocket` | Garder une connexion ouverte | Tous les messages |
| `media` | Faire jouer, ou prendre une image | Une image et des informations, jamais le flux |

- **Sans `for`,** la règle vaut pour `http` et `websocket`, comme aujourd'hui. `media` se demande toujours.
- **Refus clair :** une adresse permise par `media` mais appelée par `http` est refusée, et l'erreur nomme le moyen qui manque.
- **Règles larges (décidé le 27 décembre 2026) :** elles s'écrivent dans `host`, par le module ou à la main, et l'écran avertit avant l'accord.

| Règle | Permet | Avertissement |
| --- | --- | --- |
| `exemple.ca`, `exemple.ca:8000` | Un hôte et un port | Aucun |
| `192.168.1.49:*` | Tous les ports de cet appareil | « Ce module pourra joindre tous les services de cet appareil. » |
| `https://*` | Toute adresse publique chiffrée | Selon le moyen, ci-dessous |
| `http://*` | Toute adresse publique non chiffrée | Le même, et « Le réseau peut lire ou changer ce qui passe. » |

- **L'avertissement suit le moyen :** par `media`, « pourra jouer un média de n'importe quel site » ; par `http` ou `websocket`, plus fort, « pourra envoyer ce qu'il sait à n'importe quel site ». Il l'est encore plus si le module a un mot de passe. Même par `media`, une adresse peut cacher quelques données : le premier avertissement le dit aussi.
- **`*` ne couvre jamais la maison :** adresses privées, locales ou de l'appareil lui-même. Une caméra se nomme toujours, par son adresse. `*:*` et `192.168.1.*` n'existent pas.
- **Radio Browser demande `https://*` et `http://*` :** ICI Musique, par exemple, s'annonce en `http`. Refuser le second cache ces stations, sans bloquer les autres.
- **Sur la fiche du module,** chaque règle montre ses moyens et son avertissement, avec un bouton pour la retirer. Une mise à jour qui ajoute une adresse, un moyen ou une règle large attend toujours un accord, même signée.
- **Réglages gardés :** les hôtes déjà permis deviennent des règles `http` et `websocket`.
- **Source :** `"media": { "source": { "title": "Radios", "icon": "radio", "search": true, "browse": true } }`. Le core appelle le module par `call`, sous des noms réservés, comme pour les listes :

| Appel | Reçoit | Rend |
| --- | --- | --- |
| `@media/browse` | Un dossier, ou rien pour l'accueil, et une page | Dossiers et éléments : identifiant, titre, sous-titre, couverture, sorte |
| `@media/search` | Un texte, une page | La même chose |
| `@media/resolve` | Un identifiant | L'adresse à jouer et ses informations, ou une suite d'éléments pour la file |

- **Notifications :** `notify` reçoit un `record`, avec une image et jusqu'à trois boutons facultatifs. Un toucher arrive dans `on-action`, qui peut ouvrir la caméra.
- **HTTP en arrière-plan :** `http.start` rend un numéro, et la réponse arrive par `on-response`. Un module ne reçoit qu'un appel à la fois : attendre dix secondes un mouvement le bloquerait. `refresh`, à 10 s au moins, serait trop lent.
- **Listes :** deux sortes de champ de plus, `url` et `secret`. AlbertOS garde les secrets avec les réglages, jamais dans la base du module, et ne les réaffiche pas. `@liste/check` peut rendre des champs de plus, dont les choix viennent de l'appareil trouvé.
- **Adresse saisie :** enregistrer un réglage ou un champ `url` permet son hôte, pour les moyens de son propre `for`. Une caméra demande `http` pour ONVIF et `media` pour ses flux. Avec `"ports": "all"`, il permet `adresse:*`, après l'avertissement : une caméra répond sur plusieurs ports, pour ONVIF, RTSP et les événements.
- **Images pour le modèle :** `reply` porte des images, à part des widgets. La suite est dans la [18.12](#1812-médias-pour-le-modèle).
- **Guide :** `docs/modules.md` et un exemple de source, dans `AlbertOSModules`.

#### 18.3 Module caméra (ONVIF)

**Écrit le 27 décembre 2026,** essayé de bout en bout avec une fausse caméra. **Reste :** la C100, puis le direct (18.7).

**Essayé à la main avec une Tapo C100 (27 décembre 2026) :**

| Fonction | C100 |
| --- | --- |
| Connexion ONVIF | Oui |
| Flux | `stream1` en 720p et `stream2` en 360p, avec son ; `stream8` en MJPEG 640 × 360 |
| Mouvement | Reçu, début et fin |
| Personne, intrusion, ligne, sabotage | Annoncés, pas essayés |
| Image fixe (`GetSnapshotUri`), orientation, relais | Non |

- **Ajouter une caméra,** dans l'administration : nom, adresse, compte et mot de passe, puis « Vérifier ». Le module lit la marque, les flux, les événements et l'orientation, prend une image et la montre. Le formulaire n'affiche ensuite que ce que cette caméra sait faire :

| Réglage | Affiché si | Au départ |
| --- | --- | --- |
| Image dans une tuile, et sa fréquence | Un flux ou une image fixe répond | Oui, chaque minute |
| Flux de l'image | Plusieurs flux | L'image fixe, sinon le MJPEG, sinon le plus petit |
| Flux en direct | Plusieurs flux | Le meilleur en H.264 |
| Son en direct | Le flux a du son | Coupé |
| Alertes, une par sorte annoncée | La caméra l'annonce : mouvement, personne, intrusion, ligne, sabotage, sonnette | Éteintes |
| Délai entre deux alertes | Une alerte existe | 2 minutes |
| Orientation et positions enregistrées | ONVIF PTZ répond | Boutons sous l'image |

- **Une sorte annoncée n'est pas une sorte qui marche :** la fiche montre la dernière reçue, et « jamais reçue » sinon.
- **Délais (décidés le 27 décembre 2026) :** une image par minute, une alerte toutes les deux minutes au plus, et le direct se ferme après cinq minutes sans geste.
- **Alertes :** abonnement ONVIF par `PullPoint`, relevé par `http.start`, renouvelé avant son terme et rouvert après une panne. Seul le passage de faux à vrai notifie. La notification porte l'image du moment et un bouton « Voir ». Un canal par sorte : la personne peut les faire analyser par le modèle.
- **Heure :** ONVIF refuse une demande mal datée. Le module lit d'abord l'heure de la caméra et en tient compte.
- **Outils :** `show_camera` ouvre le direct (l'image, avant la 18.7), `look_at_camera` donne l'image au modèle, `move_camera` rappelle une position. Aucun ne commande un relais.
- **Tuile :** l'image, son heure et « Voir en direct ». Caméra muette : la dernière image reste, avec son âge.
- **Sans caméra pour l'essayer :** un faux serveur ONVIF dans les tests du module, d'après les réponses de la C100, et une caméra orientable imitée.
- **Plus tard :** trouver les caméras seul, par la [recherche sur le réseau](#à-ajouter).

#### 18.4 Lecteur, page et commandes

**Écrit le 27 décembre 2026 :** page, rappel, file, favoris, outils, sources des modules et dossier `/data/media`. La vidéo reste à la 18.7. **Reste :** l'essai au doigt et à la voix sur le mini PC.

- **Dessin de la page :** une carte teintée par la couverture ; le cœur à côté du titre, trois commandes au centre, un volume discret. L'espace entre deux groupes fait au moins le double de celui dans un groupe : la couverture rapetisse avant les marges.

- **`crates/media` :** il tient la file, l'état, les favoris et les derniers écoutés. Chaque source, du core ou d'un module, passe par le même trait. Le son va sur la voie musique du mélangeur, déjà faite à l'étape 13.
- **Page Média :** à côté des pages de widgets, sans grille. Un rappel discret, avec pause, s'affiche ailleurs quand quelque chose joue.

| Ouvert | Au centre | Autour |
| --- | --- | --- |
| Son | Couverture | Titre, artiste ou station, avancement si la durée est connue ; précédent, pause, suivant, volume, favori |
| Entrée ligne ou Bluetooth | Couverture ou icône | Nom de l'appareil ; commandes si le téléphone les accepte |
| Photo | Photo | Titre, précédente, suivante, diaporama, plein écran |
| Vidéo | Vidéo | Titre, avancement, son, plein écran |
| Caméra | Direct | Nom, son, orientation si elle existe, plein écran |
| Rien | Favoris et derniers écoutés | Sources, « Ouvrir », recherche |

- **Couverture :** celle du morceau, sinon celle de la source, sinon la recherche en ligne si elle est activée (18.11), sinon un dessin de l'appareil. Le core la télécharge, avec les mêmes contrôles que le flux.
- **Titre en cours d'une radio :** lu dans le flux (ICY), quand la station l'envoie.
- **Un favori retient la source et l'identifiant,** pas l'adresse, qui peut expirer. Il est dans la base SQLite, comme les derniers écoutés. **Décidé le 27 décembre 2026 :** module supprimé, ses favoris partent avec lui ; module arrêté, ils restent, grisés.
- **Genre (décidé et fait le 27 décembre 2026) :** chaque source dit ce qu'elle donne, dans `resolve` : `song`, `radio`, `podcast`, `book` ou `film`. Le dossier partagé le déduit du fichier. Un balado, un livre ou un film reprend où l'on s'était arrêté (dans la base), sauf dans les trente dernières secondes, et a des boutons −30 s et +30 s s'ils ne serrent rien.
- **Liste de lecture,** sous la carte : elle défile, se fond aux deux bouts, suit le morceau en cours, et toucher un titre y passe.

**Qui passe devant :**

| Pendant que | Il arrive | Alors |
| --- | --- | --- |
| La musique joue | Albert écoute ou parle, un minuteur sonne | Elle baisse, puis remonte (déjà fait) |
| La musique joue | Une autre source de son | La nouvelle la remplace |
| La musique joue | Une photo ou une caméra | Elle continue ; la caméra s'ouvre sans son. Activer ce son met la musique en pause, qui reprend à la fermeture |
| La musique joue | Une vidéo avec son | Elle se met en pause, et reprend à la fermeture |
| Une caméra est ouverte | Cinq minutes sans geste | Retour à la page d'avant |
| Tout | « Ne pas déranger » ou la veille | La musique continue, écran éteint ; la vidéo s'arrête |

**Outils du core,** peu nombreux pour les petits modèles, et jamais offerts à une tâche en arrière-plan :

| Outil | Fait | Exemple |
| --- | --- | --- |
| `media_play` | Cherche dans les sources et joue, ou reçoit un identifiant ou une source | « Mets ICI Musique », « mets le Bluetooth » |
| `media_find` | Cherche sans jouer, et montre une liste à toucher | « Quelles radios de jazz ? » |
| `media_control` | Pause, reprise, arrêt, suivant, précédent, avancer, favori, plein écran, son ; offert seulement si un média est ouvert | « Passe à la suivante » |
| `media_status` | Dit ce qui joue | « C'est quoi, cette chanson ? » |
| `media_look` | Donne au modèle ce qui est ouvert (18.12) ; offert seulement si le modèle sait le lire | « C'est où, cette photo ? » |
| `set_volume` | Existe déjà, voie musique comprise | « Baisse la musique » |

- **Plusieurs réponses proches :** Albert joue la meilleure si elle est nette ; sinon, il montre la liste.
- **Titres et noms de station :** des textes étrangers, donnés au modèle comme des données.
- **Mêmes commandes partout :** page, rappel, volet, administration et voix passent par le même code.

#### 18.5 Module Radio Browser

**Écrit le 27 décembre 2026** (`modules/radio`, 0.1.0), essayé avec le vrai service : ICI Musique s'entend, en HLS comme par une redirection. **Reste :** une heure sans coupure et une panne du réseau, sur le mini PC.

- **Service libre, sans clé.** Le module déclare ses serveurs actuels (`de1` et `fi1.api.radio-browser.info`), lit la liste à jour et passe au suivant en cas de panne.
- **Accueil :** populaires dans le pays, par genre, par langue. Le pays est un réglage, jamais deviné par l'adresse IP. Les stations en panne sont cachées.
- **Lecture :** `resolve` demande l'adresse au service, qui compte ainsi une écoute, comme il le souhaite. Les redirections et le HLS passent par le relais : ICI Musique a besoin des deux.
- **Adresse saisie à la main :** une liste du module, pour une station absente du service.
- **Vie privée :** le mode d'emploi dit que le service voit les recherches, et la station l'adresse de la maison.
- **Module Balados (demandé le 27 décembre 2026) :** des liens RSS dans une liste de l'administration ; chacun devient un dossier, avec ses épisodes et leurs chapitres.
- **Sources suivantes possibles, chacune son module :** Jellyfin, Subsonic, PeerTube. YouTube, non : pas d'adresse de flux officielle, et l'extraire va contre ses conditions.

#### 18.6 Dossier partagé et photos

**Écrit le 27 décembre 2026 :** Samba isolé (`albertos-partage.service`), un compte `media`, SMB 3 seulement, port 445 et annonce ouverts avec lui, limite par quota de projet ext4, diaporama. Un appareil en service reçoit le quota au démarrage suivant ; sans lui, le dossier reste fermé. **Reste :** l'essai depuis Windows et macOS.

**Décidé le 27 décembre 2026 :** `/data/media` reçoit de la musique, des photos et des vidéos, déposées depuis un ordinateur par SMB. « Ouvrir » ne montre que ce dossier. Un module n'y a pas accès : il ouvre une adresse du réseau.

- **Fermé par défaut,** ouvert dans l'administration, comme SSH. Un compte et un mot de passe propres au partage, jamais d'invité ni de SMB 1 ; le port 445 n'est ouvert que pendant ce temps.
- **Samba plutôt que `ksmbd` :** plus gros, mais hors du noyau et isolé, avec ce dossier pour seul accès. Taille à mesurer.
- **Place (décidé le 27 décembre 2026) :** au départ, la moitié du disque libre ; réglable, sans partition de plus.
  - **`max disk size`, dans Samba,** montre cette limite à l'ordinateur, mais n'empêche pas de la dépasser.
  - **La vraie limite** est un quota de dossier d'ext4, sur la même partition : le noyau de l'image a déjà les quotas, et `/data` doit les activer, y compris sur un appareil en service. Si c'est impossible sans risque, AlbertOS surveille la place et passe le partage en lecture seule.
  - **Pourquoi :** `/data` contient aussi les réglages et les mises à jour, qu'un disque plein bloquerait.
- **Lecture seule pour AlbertOS.** Les liens qui sortent du dossier sont refusés.
- **Index :** titre, artiste, album et couverture lus dans les fichiers, pour la recherche et la voix. Refait quand le dossier change, à basse priorité.
- **Photos :** un dossier s'ouvre en suite, avec diaporama.
- **À trouver sans adresse :** l'annonce mDNS le montre dans le Finder et sous Linux. L'Explorateur de Windows demande WS-Discovery : sinon, taper `\\albertos.local\media`.
- **Retour à l'usine :** il efface aussi ce dossier ; l'écran doit le dire.

#### 18.7 Vidéo

**Écrit le 27 décembre 2026,** essayé avec un film de 640 × 360 : 25 images par seconde, tenues. Le son règle l'horloge et une image en retard est sautée (`crates/media/src/reel.rs`). **Mesuré avant d'écrire :** les images passent par la socket, au plus 1280 × 720 à 30 par seconde ; la mémoire partagée n'est pas nécessaire. **Reste :** la charge sur le mini PC, et une caméra H.264 en direct.

- **Plein écran (demandé) :** le bouton de la vue photo sert aussi à la vidéo ; à essayer dans les trois tailles.
- **Chapitres (demandé et fait pour le son le 27 décembre 2026) :** ils prennent la place de la liste de lecture sous la carte ; toucher un chapitre y va, et des encoches les montrent sur l'avancement. Ceux d'un fichier (MP3, M4B, MP4, MKV) sont lus par `ffmpeg`, dans le core. Ceux d'un balado (`<podcast:chapters>`, un JSON à part) sont lus par son module, qui les donne dans `resolve`, champ `chapters`. « Suivant » et « précédent » passent d'un chapitre à l'autre, au doigt comme à la voix, puis d'un média à l'autre.
- **Images :** réduites par `ffmpeg` à la taille affichée, puis passées par mémoire partagée. À 720p et 30 images par seconde, c'est plus de 100 Mo par seconde, trop pour une socket.
- **Son et image ensemble :** le mélangeur connaît l'heure de sortie de chaque bloc. L'image suit le son, et saute plutôt que de prendre du retard.
- **Direct :** l'écart avec la réalité compte plus que la fluidité ; pas de longue réserve.
- **À mesurer sur le mini PC,** dont l'écran est dessiné par le processeur : 360p, 720p et 1080p, pendant qu'Albert transcrit. Si c'est trop, moins d'images par seconde, puis le décodage par la puce graphique (`libva`, `intel-mediadriver`), qui demande d'ouvrir `/dev/dri` au programme isolé.

#### 18.8 Autre sortie

**Écrit le 27 décembre 2026 :** une seconde sortie dans le mélangeur ; la musique passe de l'une à l'autre sans s'arrêter, et baisse sur la sienne quand Albert parle sur l'autre. Le réglage est dans Réglages > Son et dans l'administration, pas dans la page Média. **Reste :** les deux cartes du mini PC.

**Décidé le 27 décembre 2026 :** la musique peut jouer sur un autre haut-parleur que la voix et les notifications, par exemple une chaîne en USB ou une télé en HDMI. Dans Réglages > Son, un interrupteur « Autre sortie pour la musique », éteint au départ ; allumé, il montre la liste des haut-parleurs, avec un essai. Éteint, la musique suit la sortie normale, et le dernier choix est retenu. La page Média donne le même réglage ; il change sans arrêter la chanson.

- Le mélangeur garde une sortie par carte. Si les deux choix désignent la même carte, il n'en ouvre qu'une : une carte n'accepte qu'un programme.
- La musique baisse aussi sur l'autre carte quand Albert écoute ou parle, et pendant un minuteur.
- Haut-parleur débranché : la musique se met en pause et la page le dit, plutôt que de sortir ailleurs sans prévenir.
- Le PC réel a deux cartes pour l'essai : l'EMEET M1A en USB et l'audio Intel (prise ou HDMI).

#### 18.9 Entrée ligne

**Écrit le 27 décembre 2026.** La vitesse est corrigée de trois pour mille au plus, sans claquement. Le retard est d'environ un quart de seconde, celui du mélangeur : sans effet pour une platine, visible pour un téléviseur. **Reste :** un vrai branchement.

- **Une source comme les autres :** « Entrée ligne », dans la page Média et à la voix. Elle ne s'ouvre que si on la choisit, et la page montre qu'elle est ouverte : c'est aussi une prise de micro.
- **Réglages > Son :** quelle entrée, son nom (« Platine ») et son niveau. Celle du micro d'Albert n'est pas proposée, car une carte n'accepte qu'un programme.
- **Rien n'est gardé ni transcrit :** le son va droit au mélangeur.
- **Dérive :** deux cartes n'ont pas la même horloge. La réserve est tenue courte en ajustant très peu la vitesse.
- **À vérifier :** que la prise du mini PC accepte un niveau de ligne ; sinon, une petite carte USB.

#### 18.10 Bluetooth

**Écrit le 27 décembre 2026,** sans aucune puce pour l'essayer : BlueALSA donne le son du téléphone comme un périphérique ALSA (`/etc/asound.conf`), et `crates/app/src/bluetooth.rs` parle à BlueZ par D-Bus. L'enceinte reliée devient un haut-parleur de plus. La pochette du téléphone n'est pas reprise. **Confirmé sur le mini PC avec la beta.4 :** son, titre, pause et lecture, suivant et précédent. **Reste :** une enceinte, dont les boutons sont lus depuis la beta.5 (`remote.rs`), comme ceux d'un micro de conférence USB : à essayer sur l'EMEET M1A, surtout « décrocher », que certains n'envoient qu'une fois leur voyant allumé par l'ordinateur ; et la charge avec le Wi-Fi.

**Codecs : SBC seulement (décidé le 27 décembre 2026).** Pistes pour plus tard : le LDAC vers une enceinte (encodeur libre de Sony) ; l'AAC dans les deux sens (`fdk-aac`, licence à vérifier). Recevoir du LDAC demanderait un décodeur non officiel.

La voie retenue pour les services comme Spotify, car le téléphone joue n'importe lequel sur l'appareil, sans clé ni compte.

- **Reçu du téléphone :** titre, artiste, album, durée, avancement, et les commandes lecture, pause, suivant et précédent. Choisir une chanson se fait sur le téléphone.
- **Associer :** l'appareil n'est visible que deux minutes, depuis Réglages, et un code se confirme à l'écran. Les téléphones connus se voient et se retirent dans l'administration.
- **Lancer la musique du téléphone** ouvre la source ; c'est un geste de la personne, comme un toucher.
- **Pochette :** elle dépend du téléphone (AVRCP 1.6), et BlueZ la reçoit par une fonction encore expérimentale. Sinon, l'ordre des couvertures de la 18.4 s'applique.
- **Son :** il passe par la voie musique du mélangeur. Deux chemins à comparer : BlueALSA, déjà dans Buildroot, ou le flux SBC de BlueZ décodé par `albertos-decoder`.
- **PC réel :** puce Intel 9460/9560 (USB `8087:0aaa`), vue mais sans pilote. À ajouter à l'image : `CONFIG_BT` et `CONFIG_BT_HCIBTUSB`, `BR2_PACKAGE_LINUX_FIRMWARE_IBT`, et BlueZ avec OBEX pour les pochettes.
- **Enceintes Bluetooth :** ensuite, comme une sortie de plus dans la 18.8.
- **À essayer :** la puce, les pochettes d'un téléphone Android et d'un iPhone, et le son quand le Wi-Fi, sur la même puce, travaille beaucoup.

#### 18.11 Pochettes en ligne

**Écrit le 27 décembre 2026.** L'empreinte réécrite en Rust reconnaît un vrai morceau de FIP en moins d'une seconde, avec le vrai nom du programme. La pochette est celle de l'album officiel qui revient le plus souvent dans MusicBrainz ; à égalité, le plus ancien ; sans album, le disque qui porte le nom du morceau, puis l'oreille si elle est permise. AcoustID, pour les fichiers sans titre, n'est pas fait.

**Décidé le 27 décembre 2026 :** une option, éteinte par défaut, cherche la pochette par artiste et titre, par exemple dans MusicBrainz et Cover Art Archive. Le réglage dit qu'un service externe apprend ainsi ce qu'on écoute. Titre et artiste doivent être les mêmes, à la ponctuation et à la version près : pas de pochette plutôt qu'une fausse. Les images trouvées sont gardées sur l'appareil, dans une place limitée.

**Reconnaître un morceau sans titre** (idée du 27 décembre 2026, à approuver) : une autre option, éteinte par défaut, car une empreinte ou un extrait du son part vers un service.

- **Fichiers :** AcoustID, libre et gratuit, avec une clé d'application. Chromaprint calcule l'empreinte dans l'appareil. Il compare des morceaux depuis leur début : il ne convient ni à une radio, ni à l'entrée ligne.
- **Radio, entrée ligne, « c'est quoi, cette chanson ? » (retenu le 27 décembre 2026) :** par la base de Shazam, réécrit en Rust, d'après `songrec` (GPL-3.0).
  - **L'extrait** vient du son que le lecteur décode déjà : 5 à 8 secondes, en mono 16 kHz, en mémoire. Ni second `ffmpeg`, ni fichier. L'empreinte se calcule dans l'appareil ; elle seule part.
  - **Le titre ICY d'abord :** beaucoup de stations le donnent. Sans lui, un essai toutes les 30 à 60 secondes au plus, et un seul par morceau reconnu.
  - **Rien de reconnu** (nouvelles, publicité, animateur) : le dernier titre reste, puis s'efface après quelques minutes.
  - **Accès non officiel :** il peut cesser de marcher ou être bloqué. La fonction échoue en silence et ralentit ses essais. Elle ne doit rien empêcher d'autre. AudD et ACRCloud, payants, restent l'autre choix.
- **Jamais le micro :** l'extrait vient du lecteur ou de l'entrée choisie.

#### Nom de l'appareil (demandé et écrit le 27 décembre 2026)

Demandé au premier démarrage, puis réglable à l'écran (Réseau) et dans l'administration. « Cuisine » répond à `cuisine.local`. Deux appareils du même nom : `systemd-resolved` ajoute un numéro à l'un des deux, et la page Réseau le dit. Essayé pour de vrai : dans QEMU, l'appareil s'est renommé seul face au mini PC de la maison, qui répondait déjà à `albertos.local`.

#### Mode application seule (demandé et fait le 27 décembre 2026)

**Revu :** le nom de l'appareil, le dossier partagé et le Bluetooth n'apparaissent que dans l'OS. La page Média marche avec le `ffmpeg` de l'ordinateur et `albertos-decoder` ; s'il en manque un, elle le dit, ne propose aucune source, et l'assistant n'en parle pas. L'administration montre le dossier où déposer ses fichiers. L'entrée ligne et l'autre sortie marchent si `PipeWire` ne tient pas la carte.

En dernier, une fois le reste fini : passer en revue chaque fonction hors de l'OS (dossier partagé, Bluetooth, entrée ligne, autre sortie, décodeur sans isolation), désactiver et masquer ce qui n'y marche pas, puis l'écrire dans `docs/core.md` et dans le guide d'utilisation, en cinq langues.

#### 18.12 Médias pour le modèle

Le modèle ne reçoit que du texte pour l'instant. **Décidé le 27 décembre 2026 :** il recevra aussi des médias. Le détail est proposé.

| Média | Ce que reçoit le modèle |
| --- | --- |
| Image, photo | Elle-même, réduite à environ 1 000 pixels |
| Vidéo, caméra en direct | Quelques images réparties, avec leur heure ; huit au plus |
| Son | L'extrait, 30 s au plus, si le modèle sait écouter ; sinon, la transcription faite dans l'appareil |

- **Par où :** `media_look` pour ce qui est ouvert, `look_at_camera` et les autres outils des modules par leur `reply`, et une notification qui porte une image, si la personne la fait analyser. « Une personne à la porte » remplace alors « mouvement ».
- **Dans le core :** `Message` porte des médias, que chaque adaptateur de `crates/llm` traduit : dans le résultat de l'outil pour Claude, dans un message de la personne pour les services compatibles OpenAI, dont Ollama.
- **Ce que sait le modèle :** demandé au service quand il le dit, sinon réglé à la main, avec un essai sur une image connue. Il n'est jamais supposé.
- **Second modèle, facultatif (décidé le 27 décembre 2026) :** si le modèle principal ne voit pas, un autre décrit l'image et lui rend du texte. Utile en local, où un petit modèle rapide peut garder la conversation.
- **Vie privée (décidé le 27 décembre 2026) :** pour un service en ligne, un réglage à part, éteint au départ, y compris pour le repli ; l'écran montre chaque envoi. Le son du micro n'est jamais un média.
- **Mémoire :** un média sert à la question en cours. Il ne va ni dans l'historique, ni dans le journal, qui note seulement sa sorte et sa taille.
- **Confiance :** ce que le modèle voit ou entend ne confirme jamais une action, et un texte lu dans un média est une donnée, pas une consigne.
- **À mesurer :** le délai avec Ollama, pour une image puis huit.

#### Risques

- **Charge :** voix, vidéo et écran partagent le même processeur. La 18.7 se décide sur des mesures.
- **Flux hostiles :** `ffmpeg` lit des données venues de partout. D'où l'isolation, la courte liste de formats et les mises à jour de sécurité à suivre.
- **ONVIF varie d'une marque à l'autre :** une seule caméra est essayée. Le module montre ce qu'il a lu, pour pouvoir aider sans l'avoir sous la main.
- **Retour à une version précédente :** les modules en v1.beta2 ne marchent pas avec une ancienne API ; leurs réglages restent.

#### Écarté

- **Connexion TCP pour les modules :** remplacée par `media`, plus simple et plus sûre.
- **Options libres pour `ffmpeg` :** elles liraient des fichiers et joindraient n'importe quoi.
- **Enregistrer les caméras, et parler par elles :** un autre projet.
- **Sendspin :** il demande Music Assistant. La musique synchronisée dans plusieurs pièces serait aussi un autre projet.
- **Spotify par [Soloist](https://developer.spotify.com/personal/documentation/soloist) :** ses règles pour développeurs interdisent la commande par un assistant vocal et la superposition avec d'autres sons ; il demande Premium, une clé par personne et PipeWire ou PulseAudio ; ses versions expirent après 90 jours et ne peuvent pas être livrées dans l'image.
- **`librespot` :** non officiel, il se voit refuser les clés de lecture sur certains comptes.

### 19. Reconnaissance

**La voix d'abord,** puisque le micro est déjà là ; le visage ensuite, avec une caméra.

| | Voix | Visage |
| --- | --- | --- |
| Moteur | Empreinte vocale par `sherpa-onnx` | YuNet pour trouver, SFace pour reconnaître, par `ort` |
| Inscription | Quelques phrases lues à l'écran | Quelques angles, guidés à l'écran |
| Moment | Sur chaque demande parlée | Quand l'écran se réveille ou au mot de réveil, quelques secondes |
| Effet | Les droits de cette demande seulement | La session de l'écran |
| Faiblesse | Phrases très courtes, voix proches, enfants | Contre-jour, photo présentée à la caméra |

- **Dans le doute, Maison.** Albert ne devine pas : il traite la demande sans rien de personnel, ou propose de choisir son profil.
- **Facultatif, par personne :** éteint par défaut, activé par la personne elle-même avec son NIP, effacé d'un toucher.
- **Rien n'est enregistré :** seules des empreintes chiffrées restent sur l'appareil. Elles ne partent ni vers le LLM, ni vers un module, ni dans le journal. L'écran montre quand la caméra est ouverte.
- **Image :** ajouter les caméras USB au noyau (`CONFIG_MEDIA_SUPPORT`, `CONFIG_USB_VIDEO_CLASS`). La webcam intégrée du PC réel est en USB, sans pilote pour l'instant : elle peut servir aux essais.
- **Prévu pour la maison :** le guide d'utilisation dira qu'une entreprise qui l'installe a ses propres obligations sur la biométrie, comme la déclaration à la CAI au Québec.

**Fini quand :** les erreurs sont mesurées avec les vraies personnes de la maison et des invités, et le seuil est choisi d'après ces mesures.

### Risques de la suite

- **Matériel :** les étapes 13, 17, 18 et 19 se valident sur le PC réel, avec son micro et son haut-parleur ; la 19 demande aussi une caméra.
- **Fuite entre personnes :** c'est le risque principal des étapes 15 et 16. Chaque liste (outils, widgets, notifications, historique, journal) a un test avec deux personnes.
- **Écho :** la musique gêne le mot de réveil. Le micro du PC réel est un haut-parleur de conférence USB (EMEET M1A), qui ne peut retirer que le son qu'il joue lui-même : à essayer avec la musique sur une autre sortie. La baisse automatique n'agit qu'après lui. Le mélangeur connaît le son joué, ce qui permettra d'ajouter une annulation d'écho si l'essai le demande.
- **Place pour construire :** 85 Go libres sur ce poste le 24 décembre 2026 ; une construction complète de l'image en demande 21, sans les nouveaux moteurs.

### À décider pour la suite

- [ ] Reconnaissance : suffit-elle pour le contenu personnel, ou faut-il toujours le NIP ?
- [x] Jamais de produit commercial : AlbertOS reste un projet ouvert. Les modèles réservés à un usage non commercial conviennent.
- [x] Voix locale (étape 17) : le PC réel atteint les seuils prévus (4 cœurs, 16 Go, AVX2). Les délais restent à mesurer.
- [ ] Micro, haut-parleur et caméra : ceux du PC réel suffisent pour les essais ; quels modèles ensuite ?

## Risques

- **Écran, tactile et pilotes :** QEMU ne les valide pas ; à contrôler sur le PC réel.
- **Modèle Ollama :** il doit bien appeler les outils et répondre vite ; teste-le dès l’étape 3.
- **Version de Rust dans Buildroot :** réglé avec la 2026.11 (Rust 1.99). À revérifier quand Wasmtime ou Slint monte de version.
- **Rotation :** `SLINT_KMS_ROTATION` tourne l’image seulement ; le tactile demande une règle udev.
- **CI :** elle doit réunir les trois dépôts côte à côte ; un build Buildroot complet est lourd, un runner auto-hébergé avec cache aide.

## À ajouter

- [ ] **Publication par la CI :** voir l’étape 11 et les [risques](#risques).
- [ ] **Recherche d’appareils sur le réseau** (idée retenue le 27 décembre 2026, à faire plus tard) : proposer les appareils trouvés au lieu de faire taper leur adresse. L’image a déjà mDNS pour `albertos.local`, par `systemd-resolved` ; il manque la recherche de services.
  - **Dans le core, jamais dans un module :** un module qui balaie le réseau verrait tous les appareils de la maison. Il déclare dans `describe` ce qu’il cherche, par exemple `_home-assistant._tcp`. Les fonctions de `module.wit` ne devraient pas changer.
  - **Dans l’administration :** un bouton « Rechercher » à côté d’un réglage `url`, seulement quand la personne le touche. Choisir un appareil remplit l’adresse ; l’enregistrer approuve son hôte, comme aujourd’hui. Le module ne reçoit que l’appareil choisi, et la saisie à la main reste possible.
  - **Deux protocoles, une seule liste :** mDNS (Zeroconf) d’abord, pour Home Assistant et un serveur Wyoming qui s’annonce ; WS-Discovery ensuite (UDP multicast, port 3702), que demandent les caméras ONVIF.
  - **Pare-feu :** pour la découverte, il n’ouvre que mDNS (UDP 5353). Les réponses de WS-Discovery arrivent d’une adresse à qui rien n’a été envoyé directement : vérifier qu’elles passent.
  - **Un nom annoncé ne prouve rien :** n’importe quel appareil peut se dire Home Assistant. La liste montre aussi l’adresse, et aucun secret ne part avant le choix.
- [ ] **Mémoire durable de l’assistant** (idée retenue le 27 décembre 2026, à faire plus tard) : Albert retient des faits d’une conversation à l’autre, comme « les poubelles passent le mardi » ou « la lampe, c’est celle du salon ». Aujourd’hui, il oublie les échanges après dix minutes de silence, et seules les consignes de la configuration durent.
  - **Des faits courts,** une phrase chacun, dans la base SQLite, une cinquantaine au plus.
  - **Un seul outil, `edit_memory` :** ajouter, corriger, supprimer. Pas d’outil de lecture : les faits, avec leur numéro, suivent les consignes à chaque demande, soit environ 1 000 jetons pour cinquante. À mesurer avec un petit modèle.
  - **Seulement si la personne le demande :** retenir de lui-même garderait aussi les erreurs de transcription.
  - **Rien depuis l’extérieur :** ni une notification ni une tâche en arrière-plan n’ont cet outil, sinon un message piégé resterait dans les consignes.
  - **Dans les réglages et l’administration :** voir, corriger et effacer les faits. Dire qu’ils partent chez le fournisseur du modèle à chaque demande, et refuser les codes et les mots de passe.
  - **Commune à la maison d’abord :** avec les profils (étape 15), chacun a aussi la sienne, dans sa propre base, et elle ne sert que s’il est reconnu.

Fait dans la 0.10.0, publiée le 26 décembre 2026, essayé dans QEMU par `scripts/essayer-appareil.py` ; veille et réveil d’un moniteur, luminosité, bouton d’alimentation et taille de l’affichage confirmés sur le PC réel (26 décembre 2026) :

- [x] **Réveil sans action :** toucher, clic, mouvement, molette ou touche réveillent l’écran sans rien commander. Les gestes restent ignorés une demi-seconde, deux secondes pour un moniteur, et tant que le doigt n’est pas levé.
- [x] **Veille d’un moniteur :** le signal vidéo s’arrête (`DPMS`) quand l’écran s’éteint. Un écran intégré garde son rétroéclairage coupé, qui se rallume plus vite. Demande un troisième correctif à `i-slint-backend-linuxkms`.
- [x] **Éteindre et redémarrer :** `systemd-logind` écoute le bouton et ignore le couvercle ; « Redémarrer » et « Éteindre » sont dans Réglages > À propos et dans l’administration, avec confirmation. Quand systemd arrête l’interface (`SIGTERM`), elle enregistre la conversation et le journal. Refusé pendant l’installation d’une mise à jour. Plus tard, réservé à un administrateur (étape 15), sauf le bouton.
- [x] **Taille de l’affichage :** `display.scale`, de 100 à 200 % par pas de 5, ou automatique ; dans Réglages > Affichage, à l’accueil et dans l’administration. Jamais moins de 800 × 480 pixels logiques. Les colonnes suivent la place, sans maximum : 4 en 1080p et 9 en 4K à 100 %. Chaque nombre de colonnes garde sa disposition (`display.other_layouts`).
- [x] **Luminosité :** `display.brightness`, dans Réglages > Affichage et dans l’administration, en système complet. Un écran intégré se règle par `/sys/class/backlight`, un moniteur par DDC/CI, avec l’`i2ctransfer` de BusyBox. Les messages sont essayés sur un vrai moniteur DisplayPort (26 décembre 2026).
- [x] **Notification de mise à jour :** `update::announce`, entre 8 h et 22 h, une fois par version même après un redémarrage ; elle ouvre Réglages > Mise à jour. Rien pour une version qui n’a pas tenu, ni si « Installer la nuit » est activé.
- [x] **Canal bêta :** `update.beta`, à l’écran et dans l’administration. Une préversion, `0.11.0-beta.1`, partage les nouveautés de sa version finale et s’annonce dans `albertos-x86_64-beta.version`, que seul un appareil bêta lit ; il prend la plus récente des deux annonces. L’appareil ne recule jamais. Le site ne montre une bêta que si elle est plus récente que la version stable. Le PC réel reste sur Stable, sauf choix contraire. `devance`, dans `albertos-system`, suit l’ordre de RAUC (`scripts/essayer-versions.sh`). Le serveur accepte ces fichiers depuis le 26 décembre 2026.
- [x] **Magasin de modules dans l’administration :** page Modules, lu dans `modules.json` à l’adresse des versions (`app/store.rs`). Un module y est désigné par son identifiant seul (`albertos.meteo`), qui range aussi `modules.json` ; un fichier qui contient un autre module est refusé. L’empreinte du fichier est vérifiée et le module attend un accord. En HTTP, elle ne prouve pas l’auteur.

Fait en dehors des versions :

- [x] **Publier le code** (26 décembre 2026) **:** [AlbertOSCore](https://github.com/vportascarta/AlbertOSCore) et [AlbertOSModules](https://github.com/vportascarta/AlbertOSModules) sont publics ; le dépôt du site reste privé. Chaque dépôt a son skill de publication, et les deux publics ne connaissent ni le nom ni la place de celui du site. Le guide se lit sur le site ; les README publics en donnent l’adresse, et rien d’autre du serveur.

## À corriger

À faire :

- [ ] **Points des icônes, sur un petit écran seulement :** sans agrandissement (800 × 480, 720p), le clavier s’affiche sans les points de ses touches. Lucide les dessine par des traits de 0,01 unité, que le rendu logiciel de Slint (`zeno`) jette sous 0,01 pixel. Ils sont bien là sur le mini PC final, en 1080p sur 15 pouces (27 décembre 2026).
- [ ] **Sortie audio qui refuse la taille du bloc :** aucun son ne sort de `default` sur le mini PC. Voir la [18.0](#180-tampons-audio).

Confirmé à l’usage, en dehors des versions :

- [x] **Mot « OK Albert » :** il fonctionne bien à l’usage, sans raté ni réveil sans raison (27 décembre 2026). Avant cela, avec une voix de synthèse, les trois modèles reconnaissent 16, 17 et 19 « OK Albert » sur 20 à la française, aucun sur 3 à l’anglaise, et ne se trompent sur aucun des 224 autres sons (27 décembre 2026). `rung3_quarter` est le meilleur.

Fait dans la 0.13.0, publiée le 27 décembre 2026 :

- [x] **Arrêter un minuteur d’un mot** (27 décembre 2026) : pendant qu’il sonne, le micro s’ouvre entre deux sonneries, espacées alors de trois secondes, et « stop », « arrête », « basta », « para »… l’arrêtent dans les cinq langues, sans mot de réveil ni modèle (`core/stop.rs`). Le reste est oublié, sans trace. Oreille coupée, le micro reste fermé. Confirmé sur le mini PC final, avec une vraie voix et la vraie sonnerie.
- [x] **« Enregistrer » absent dans l’administration :** un module installé puis autorisé aussitôt était le même objet dans les réglages gardés et dans le brouillon ; le régler ne comptait pas comme un changement. Reproduit et vérifié dans Chromium, avec la maison de démonstration.

Corrigé dans la 0.12.0, publiée le 27 décembre 2026 ; relevé sur le PC réel, vérifié par des tests et confirmé sur le mini PC final :

- [x] **Annuler pendant l’écoute :** « Terminer » envoyait la phrase, et une question de l’assistant pouvait tourner en boucle. « Terminer », en vert, et « Annuler », en rouge, se partagent la rangée. Après une annulation, le mot de réveil se repose deux secondes.
- [x] **Réveil sans raison :** chaque écoute partait d’une mémoire vide, qu’un modèle fait maison prenait pour son mot une demi-seconde plus tard, même dans le silence. Elle part maintenant d’une pièce silencieuse. L’essai `le_silence_ne_reveille_pas` des moteurs essaie tous les mots d’un dossier.
- [x] **Bandes claires sur un graphique survolé :** Slint peignait deux fois un tracé translucide là où deux zones à redessiner se croisent. `vendor/i-slint-renderer-software` reprend le correctif proposé à Slint ([slint-ui/slint#15777](https://github.com/slint-ui/slint/pull/15777)) ; à retirer dès qu’il est publié.
- [x] **Icône d’une page :** la grille s’ouvrait décalée, et l’icône prise n’était pas celle qu’on touchait.
- [x] **Glissement entre les pages de widgets :** les widgets passent sous le panneau du visage.
- [x] **Icônes des pages, en bas :** une marge les sépare du bord de l’écran et des widgets. Une page plus longue que l’écran s’y fond au lieu d’être coupée net.

Corrigé dans la 0.11.0, après la dernière bêta ; vérifié dans QEMU :

- [x] **Administration introuvable après un redémarrage :** relevé et confirmé sur le PC réel, son adresse avait changé. `machine-id`, tiré au hasard à chaque démarrage, servait d’identité auprès du routeur ; c’est maintenant l’adresse MAC. QEMU le cachait en donnant une identité stable : `scripts/essayer-adresse.py` imite un vrai PC. Le port de l’administration, lui, est redemandé tant qu’il est pris.

Dans la 0.11.0-beta.9, confirmé sur le PC réel :

- [x] **Page Voix de l’administration trop chargée :** chaque usage commence par l’endroit où il se fait, dans l’appareil, sur le réseau, en ligne ou nulle part, puis ne montre que ses réglages. Le mot de réveil n’a pas de choix en ligne.
- [x] **Menu Widgets peu clair :** la page de chaque widget se choisit sous son nom, et les pages passent avant les widgets.
- [x] **Contrôles faits à la main hors d’atteinte d’un clavier :** `crates/ui/slint/reach.slint` les y rend, avec un contour. Pose-le dans tout nouveau contrôle de ce genre.
- [x] **Gemini refusait les outils :** il signe ses appels (`extra_content.google.thought_signature`) et veut retrouver la signature avec le résultat. Elle est rendue telle quelle ; un appel venu d’un autre modèle, après un repli, reçoit celle que Google prévoit pour ce cas. Vérifié contre un faux serveur et la documentation, puis dit fonctionnel sur le PC réel.
- [x] **Tokens dans Conversations :** ceux que le service compte, par tour et en tout. Un service qui refuse de les compter est rappelé sans cette option.
- [x] **Modules lancés avant le réseau :** leur première tuile échouait à chaque démarrage. Chacun attend qu’une de ses propres adresses se résolve et qu’une route y mène, 15 secondes au plus ; un module sans adresse part tout de suite, et tous répondent aux demandes pendant ce temps. Sans Internet, ceux de la maison marchent donc quand même.

Corrigé dans la 0.11.0-beta.8, relevé sur le PC réel avec la beta.7, et confirmé dessus. Un essai QEMU, `scripts/essayer-son.py`, écoute maintenant ce qui sort de l’image :

- [x] **Haut-parleur choisi à la main « absent » :** `cpal` ne connaît que les noms qu’ALSA annonce, et l’image, au contraire d’Ubuntu, n’annonce pas ceux des cartes. La carte est cherchée aussi par son rang.
- [x] **Voix de l’appareil muette :** le programme appelait une fonction d’espeak-ng ajoutée par Ubuntu, absente de la 1.52.0 de l’image. Les phrases sont maintenant découpées par AlbertOS.
- [x] **Micro occupé :** une écoute s’ouvrait avant que la précédente n’ait fini de le rendre. Chacune attend son tour.

Corrigé dans la 0.11.0-beta.4, publié avec la beta.7, à confirmer sur le PC réel. Relevé dans les messages de sa page Matériel ; les autres viennent de son BIOS, de ses pilotes, ou sont sans effet :

- [x] **Règles radio par pays :** le noyau cherchait `regulatory.db` avant de monter la racine, sans réessayer. Le fichier et sa signature sont maintenant dans `/boot/microcode.img`.
- [x] **Nom d’hôte :** l’appareil ignore celui que propose le routeur (`UseHostname=no`), au lieu d’un refus à chaque connexion.
- [x] **Messages inutiles :** `systemd-report-sign-tpm2.socket` est masqué et le suivi d’IRC retiré du noyau.

Corrigé dans la 0.8.1, publiée le 24 décembre 2026 et confirmée le jour même sur le PC réel :

- [x] **Connexion série :** `serial-getty@` est masqué ; il écrivait deux erreurs toutes les 10 secondes. `console=ttyS0` reste, `essayer-image.py` en lit la sortie.
- [x] **Tactile en I2C :** pilotes des contrôleurs et des broches d’Intel et d’AMD. Le pavé du PC réel n’était qu’une souris, sans défilement. Le défilement à deux doigts et le toucher pour cliquer y marchent maintenant.
- [x] **Microcode :** `/boot/microcode.img`, lu par GRUB. Sur le PC réel, le noyau ne signale plus de version ancienne depuis le deuxième démarrage après la mise à jour, ce qui confirme aussi le remplacement de `grub.cfg`. QEMU ne peut pas l’essayer : le noyau n’y charge pas de microcode.
- [x] **`/root/.ssh` :** `systemd-tmpfiles` ne le signale plus en erreur.

## À décider

- [x] PC x86 : en service.
- [ ] Quel Pi, et quel écran ? En pause avec l’étape 9.
- [ ] Quel micro et quel haut-parleur ?
- [ ] Quoi afficher en premier ?
