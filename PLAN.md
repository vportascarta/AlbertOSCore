# Plan : AlbertOS, dashboard domotique tactile et vocal en Rust

23 décembre 2026 · copie du [document partagé](https://claude.ai/code/artifact/e65362b3-b002-46b5-86ae-e809c3b667be)

## Résumé

AlbertOS est un terminal domotique tactile et vocal en Rust, branché sur tes LLM locaux, avec Home Assistant comme premier module. Le **core** porte le LLM et la voix ; les modules WASM sont ses outils et affichent des widgets. Il tourne sur Raspberry Pi et sur x86\_64, dans une image Buildroot avec mises à jour OTA.

| Brique | Choix |
| --- | --- |
| Projet | `/home/vincent/Projets/AlbertOS`, dépôt git, branche `master` |
| Langage | Rust, édition 2024, Pragmatic Rust Guidelines de Microsoft |
| Interface | Slint avec slint-kit et SlintPlot, affichage direct KMS, à partir de 800×480 |
| Assistant | Ollama par défaut, fournisseurs interchangeables, pilotés par le core |
| Voix | Wyoming par défaut (Whisper, Piper, openWakeWord), services en ligne possibles |
| Domotique | Home Assistant : entièrement dans un module, rien dans le core |
| Extensions | Modules WASM (Component Model, Wasmtime) |
| Matériel | Raspberry Pi 4 ou 5, mini PC x86\_64, QEMU pour les essais |
| Système | Dernière version stable de Buildroot (2026.11), arbre `br2-external`, rootfs en lecture seule |
| Mises à jour | RAUC A/B : `tryboot` sur Pi, GRUB sur x86\_64 |

## Où en est le projet

| Étape | État |
| --- | --- |
| 1. Wyoming sur tes services | Client testé contre la bibliothèque officielle ; **reste l’essai sur tes serveurs** |
| 2. Interface adaptable | Refaite : page de repos, conversation en bulles, paramètres par catégories, dix thèmes et visage ; dessinée à trois tailles par `crates/app/tests/rendu.rs` |
| 3. Assistant du core | Fait : quatre interfaces, adaptateurs compatible OpenAI et Claude, repli ; **reste l’essai avec ton Ollama** |
| 4. Modules WASM | Fait : contrat WIT, réseau limité, rechargement à chaud, module météo |
| 5. Home Assistant | Module testé contre un faux serveur ; **reste l’essai sur ta maison** |
| 6. Voix | Faite : bouton, fin de parole, interruption ; **pas encore essayée avec un vrai micro** |
| 7. Image x86\_64 | Essayée dans QEMU : accueil au doigt avec et sans câble, `/data` chiffré et rouvert par la puce, disque illisible sans elle, retour à l’usine ; **reste le mini PC** |
| 8. Administration | Faite : tous les réglages de l’écran, modules, appareil et mises à jour, suivi des conversations, journal des modules |
| 9. Image Raspberry Pi | À faire, avec le matériel |
| 10. A/B et RAUC | Fait sur x86\_64, essayé dans QEMU : mise à jour par le réseau et par clé USB sans réseau, fausse signature, clé révoquée et retour en arrière refusés, interface qui plante, noyau illisible, coupure pendant l’installation |
| 11. OTA, mot de réveil, veille | Mot de réveil, VAD, mise à jour depuis l’écran, l’administration ou la nuit ; écran éteint pendant « Ne pas déranger » ; à faire : publication par la CI, veille d’un moniteur HDMI |

**Langues :** l’écran, les textes du programme et les journaux existent en français, anglais, espagnol, italien et portugais (Brésil) ; la langue se choisit à l’accueil, dans les paramètres et dans l’administration. Les modules Météo et Maison aussi ; les trois exemples, en français et en anglais seulement. La page d’administration et les descriptions d’outils suivent aussi. Les modules `demo` et `essai`, jamais installés sur un appareil, restent en français.

Le module calendrier de l’architecture n’est rattaché à aucune étape : il reste à écrire.

### Essayer

```sh
# Sur un PC ; « Réglages » donne ensuite l’adresse et le code de l’administration
scripts/build-modules.sh
mkdir -p ~/.local/share/albertos/modules && cp modules/dist/*.wasm ~/.local/share/albertos/modules/
cargo run --release -p albertos

# L’image dans QEMU ; demande Docker et environ 21 Go
scripts/gen-keys.sh                 # une seule fois ; choisis un mot de passe et sauvegarde
ALBERTOS_SSH_KEY=~/.ssh/id_ed25519.pub scripts/build.sh x86_64
scripts/run-qemu.sh --neuf
```

### Démonstration

`scripts/demo.sh` montre tout sans service externe : une maison imaginaire (`modules/demo`), un faux modèle et une fausse voix (`crates/demo`) derrière la même API que les vrais.

- `scripts/demo.sh` ouvre l’application ; `--sans-son` évite le vrai micro et le vrai haut-parleur.
- `scripts/demo.sh verifier` joue 20 demandes, 6 gestes et une tâche programmée de bout en bout : chaque widget, plusieurs outils, échecs, confirmation, voix. À relancer après un changement du core ou de l’interface.
- `scripts/demo.sh film` et `scripts/demo.sh plaquettes` refont la vidéo et le PDF dans `output/demo`, avec la vraie interface. Les versions à montrer sont dans `docs/`.

### Documentation

`docs/` a un guide par lecteur : [utilisation](docs/utilisateur.md), [modules](docs/modules.md), écrit pour être donné à Claude, et [core](docs/core.md), avec la construction, les clés et la publication. `scripts/nouveau-module.sh` crée un squelette et `scripts/essayer-module.sh` l’essaie dans le vrai hôte, avec une image de ses widgets. Un module peut vivre hors du dépôt et dans un autre langage : le programme embarque le contrat, le banc d’essai et trois exemples (`albertos module nouveau rust|javascript|python`), et `scripts/essayer-exemples.sh` les essaie. Le contrat 0.2 nomme `configure` l’ancienne fonction `init`, qui faisait planter l’outil Python.

### Décisions prises en route

- **Dernières versions partout :** Rust 1.98 au minimum (exigé par Wasmtime 52) et dernière version stable de Buildroot plutôt que la LTS. Buildroot 2026.11 fournit Rust 1.99, donc il compile l’application lui-même.
- **Composants Slint à part** (`crates/ui`) : Slint génère du code `unsafe`, interdit partout ailleurs.
- **Son par `arecord` et `aplay`** : rien d’ALSA pour compiler, et couper la voix revient à arrêter un programme.
- **Rendu logiciel sur x86\_64** (`SLINT_BACKEND=linuxkms-software`) : aucun pilote OpenGL dans l’image. La variante `device-gpu` servira au Pi.
- **Claude par son SDK Rust officiel**, encore en bêta.
- **Administration avec Web Awesome**, embarqué par `scripts/vendor-web.sh` : ni CDN, ni Node pour compiler.
- **Une base SQLite, `/data/history.db`, lisible du seul programme :** minuteurs et rappels, 1 000 conversations à relire à l’écran, 500 traces de débogage avec les paroles, 20 000 lignes de journal (modules et messages d’AlbertOS, secrets des modules masqués). Désactiver l’historique efface les conversations et n’en garde plus ; le journal, lui, reste. Ce qui est effacé est écrasé dans le fichier. Le micro n’est jamais enregistré, et le son des réponses reste en mémoire. Écritures groupées toutes les 5 secondes pour ménager la carte mémoire : une coupure de courant perd au plus ces dernières secondes.
- **Trois essais par version, et non un seul :** avec un seul, une coupure de courant dans les deux premières minutes ferait revenir en silence à l’ancienne version. Une interface qui plante est écartée sans attendre les trois essais.
- **Racine compressée en gzip :** GRUB y lit le noyau et ne connaît pas zstd.
- **Voix en flux :** la réponse est lue phrase par phrase pendant que le modèle l’écrit.
- **slint-kit-core embarqué** (`vendor/`, refait par `scripts/vendor-slint-kit.sh`) : ses versions figées excluaient Wasmtime. À retirer quand slint-kit les assouplit.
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

- **Tout dans le module :** connexion WebSocket, jeton, liste des entités visibles ou commandables, outils et tuiles.
- **Ce que le core fournit :** des capacités génériques (HTTP, WebSocket, configuration secrète, widgets), utilisables par n’importe quel module.
- **Actions sensibles :** pour une serrure ou le garage, le module n’agit pas tout de suite. Il affiche un bouton, et seul un toucher déclenche `on-action` ; le LLM ne le peut pas.
- **Caméras :** résumé du modèle vision produit par une automatisation Home Assistant, puis affiché par le module.

## Architecture

```text
AlbertOS/
  AGENTS.md      consignes pour les agents et les contributeurs
  .claude/skills/  skills des agents, dont les règles Rust
  crates/
    wyoming/     client Whisper, Piper, openWakeWord (écrit)
    core/        agent LLM, voix, outils, état, configuration
    llm/         adaptateurs compatible OpenAI et Claude
    host/        Wasmtime, chargement des modules
    demo/        démonstration : vérification, film et images
    i18n/        traductions des textes Rust
    face/        visage animé, porté de BoopFace
    ui/          composants Slint et templates de widgets
    app/         programme : relie l’écran, le core, les modules et l’administration
    admin/       page web locale de configuration
  wit/           contrat core <-> module
  modules/       home-assistant/  meteo/  demo/  calendrier/
  buildroot/     sous-module, non modifié
  br2-external/  image Buildroot
  docs/          guides, plaquettes et vidéo
  scripts/       demo.sh, nouveau-module.sh, essayer-module.sh, essayer-exemples.sh, bundle.sh, build.sh, build-modules.sh, gen-keys.sh, run-qemu.sh, vendor-*.sh
  lang/          catalogues de traduction .po
  vendor/        slint-kit-core aux versions assouplies
```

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
- **Versions :** WASI 0.2 (`wasm32-wasip2`) au début ; le contrat WIT n’évolue que par nouvelle version.

## Sécurité

| Sujet | Choix |
| --- | --- |
| Administration | HTTPS avec un certificat fait par l’appareil ; le navigateur avertit, on peut passer outre, et l’empreinte est affichée dans À propos |
| Code d’accès | Choisi à l’accueil, 6 signes au moins ; essais comptés par appareil du réseau, attente de 30 s à 15 min après 5 échecs |
| Sessions | 1 h sans visite, 12 h au plus ; changer le code les ferme toutes |
| Secrets | Jamais réaffichés ; effacés si leur adresse ou les hôtes du module changent |
| Modules | Accord lié à l’empreinte du fichier ; hôtes déclarés avec leur raison ou saisis à la main, tout le reste est bloqué ; 512 Mo au plus, 64 Mo avant l’accord |
| Outils | Libre, sur accord à l’écran, ou désactivé, au choix pour chacun ; ils peuvent avoir leurs propres réglages |
| Home Assistant | Serrures, alarmes, ouvertures inconnues, scènes, scripts et boutons demandent un toucher ; les scènes peuvent être libérées |
| Mises à jour | Signées, seulement vers l’avant, par le réseau ou une clé USB ; une clé de signature volée se révoque (`scripts/gen-keys.sh renouveler`) |
| `/data` | Chiffré si l’appareil a une puce TPM 2 : le disque seul est illisible. L’appareil entier, lui, démarre sans rien demander |
| Réseau | Pare-feu : entrent l’administration, la découverte et SSH s’il est ouvert |
| SSH | Fermé par défaut, par clé seulement, ouvert dans l’administration. Il donne root : qui prend l’administration peut l’ouvrir |

- **Sans Secure Boot :** il faudrait signer GRUB et le noyau, inscrire nos clés dans chaque machine et revoir RAUC. Sans lui, quelqu’un qui a l’appareil en main peut le démarrer sur son propre système et demander la clé à la puce.
- **Clés :** l’autorité (`ca.key.pem`) ne sert qu’à créer et révoquer ; elle est protégée par un mot de passe et se range hors de la machine qui construit.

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
- **Canaux des modules :** chaque sorte de notification est affichée, silencieuse, analysée par l’assistant ou ignorée, au choix de la personne. Une notification déjà vue ne revient pas. Le texte d’un module est tenu pour étranger : l’analyse n’a pas d’outils, sauf permission par canal. `notify` et `withdraw` s’ajoutent au contrat sans casser les modules existants.
- **Son :** micro et haut-parleur se choisissent et s’essaient à l’accueil et dans les réglages.
- **Tâches programmées :** une demande faite en arrière-plan à intervalle ou à heure fixe. Le modèle répond « RIEN » s’il n’y a rien à signaler ; sinon, une seule notification par tâche, mise à jour ou retirée au passage suivant. Une tâche ne peut pas en créer d’autres.
- **Page de repos :** Réglages > Widgets > Déplacer les widgets, puis glisser. La disposition est gardée ; un nouveau widget va au bout de la colonne la plus courte.
- **Conversation :** le micro se rouvre si l’assistant pose une question (réglable : toujours ou jamais). Une minute sans rien faire ramène à la page de repos. L’historique se relit, se cherche et s’efface, une conversation ou toutes ; il ne garde ni photo ni bouton.
- **Paramètres :** Widgets, Conversation, Notifications, Son, Thèmes, Réseau et Wi-Fi, Date et heure, Mise à jour, À propos. Les mêmes réglages se changent dans l’administration, sauf le Wi-Fi, l’heure à la main et le retour à l’usine, réservés à l’écran.
- **Tactile :** cibles d’au moins 48 px logiques.
- **Essais :** 800×480, 1280×720 et 1920×1080, et une page en 1440p et 4K.
- **Colonnes de cartes :** une en 800×480, deux en 720p et 1080p, trois en 1440p, quatre en 4K. L’interface grandit avec l’écran (`app/zoom.rs`) : 1,5 fois en 1080p et 1440p, 2 fois en 4K.
- **Couleurs d’état :** une par sens (lumière, chaleur, froid, en ordre, à surveiller, problème), la même partout ; l’icône et le texte disent la même chose.

### Visage

Deux yeux animés sur un rond coloré montrent ce que fait le core.

| État | Expression | Couleur |
| --- | --- | --- |
| En attente | regarde autour, cligne ; un caprice toutes les 20 à 45 s, somnole, puis dort après 5 min | celle du thème |
| En écoute | un seul grand œil qui suit le volume du micro | vert |
| En réflexion | ovales qui tournent ; pendant un outil, examine, observe ou patiente | violet |
| En réponse | yeux qui suivent la voix | orange |
| Après la réponse | content ; approuve si un outil a réussi, se méfie si une confirmation attend | celle du thème |
| En erreur | déçu, puis refuse, puis se fâche si les échecs se suivent | rouge |

- **Expressions :** les 41 de BoopFace Embedded, déclenchées par `crates/app/src/avatar.rs`. La tête en 3D, les formes et les habillages de la version web ne sont pas repris.
- **Toucher :** le visage réagit au doigt, a le vertige à force, puis se fâche. Annuler une action lui fait dire non.
- **Lisibilité :** chaque état a aussi un libellé, pour ne dépendre ni de la couleur ni du mouvement. Le contraste des thèmes est vérifié par un test.
- **Sobriété :** une option fige le visage ; mesurer le processeur au repos sur le Pi.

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
  i --> r[Trois essais au plus du nouveau slot]
  r --> h{Application saine après 2 min ?}
  h -- oui --> g[rauc status mark-good : nouveau slot par défaut]
  h -- non ou plantage --> o[Slot écarté, retour à l'ancien]
```

- **Partitions (Pi) :** `autoboot.txt`, boot A et B, rootfs A et B, puis `/data`.
- **Modèle à copier :** [rasputin-os](https://github.com/geekdojo/rasputin-os) (Buildroot, RAUC, `tryboot`).
- **Limite du Pi :** le firmware ne compte pas les tentatives de démarrage, d’où le watchdog et le contrôle de santé.
- **Signature :** l’image contient l’autorité et la liste des clés révoquées ; la clé de signature et l’autorité restent hors du dépôt, sauvegardées.
- **Versions :** `MAJEUR.MINEUR.CORRECTIF`. RAUC refuse une version plus ancienne que celle en marche (`min-bundle-version`).
- **Clé USB :** un `albertos-x86_64-<version>.raucb` à la racine de la clé est proposé à l’écran. Même signature exigée, et rien ne s’installe sans un toucher.
- **Publication :** un tag Git déclenche la CI, qui produit les images et un bundle `.raucb` par cible, sur GitHub Releases ou ton serveur.
- **Déclencheur :** un bouton à l’écran ou dans l’administration, et l’interface à 3 h 30, heure de la maison.
- **Dossier publié :** `albertos-x86_64.version` contient la version, `albertos-x86_64-<version>.raucb` est à côté.

## Façon de travailler

- **Commite souvent :** un commit par changement cohérent qui compile et passe les tests, plusieurs par étape.
- **Règles Rust :** les [Pragmatic Rust Guidelines](https://microsoft.github.io/rust-guidelines/agents/all.txt) forment le skill `rust-guidelines`.
- **Avant chaque commit :** `cargo fmt --all --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`.
- **Tests ignorés par défaut :** `cargo test -- --ignored`, avec la bibliothèque Python `wyoming` et les modules compilés par `scripts/build-modules.sh`.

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
- **Version de Rust dans Buildroot :** réglé avec la 2026.11 (Rust 1.99). À revérifier quand Wasmtime ou Slint monte de version.
- **Rotation :** `SLINT_KMS_ROTATION` tourne l’image seulement ; le tactile demande une règle udev.
- **CI :** un build Buildroot complet est lourd, un runner auto-hébergé avec cache aide.

## À décider

- [ ] Quel Pi ou mini PC, et quel écran ?
- [ ] Quel micro et quel haut-parleur ?
- [ ] Quoi afficher en premier ?
