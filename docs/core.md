# Développer le core

Construire, tester, signer et publier AlbertOS.

- [Préparer sa machine](#préparer-sa-machine)
- [Se repérer dans le code](#se-repérer-dans-le-code)
- [Boucle de travail](#boucle-de-travail)
- [Vérifier avant de commiter](#vérifier-avant-de-commiter)
- [Construire l'image](#construire-limage)
- [Clés de signature](#clés-de-signature)
- [Publier une version](#publier-une-version)
- [Clé volée ou perdue](#clé-volée-ou-perdue)
- [Changer d'autorité](#changer-dautorité)
- [Comment une mise à jour s'installe](#comment-une-mise-à-jour-sinstalle)
- [Essayer dans QEMU](#essayer-dans-qemu)
- [Dépanner un appareil](#dépanner-un-appareil)

## Préparer sa machine

Linux x86\_64 avec :

| Pour | Il faut |
| --- | --- |
| Le programme | Rust stable récent (`rust-version` dans `Cargo.toml`), un compilateur C et CMake |
| Les modules | `rustup target add wasm32-wasip2` |
| Le son | `libasound2-dev` et `pkg-config` pour compiler ; `arecord` (paquet `alsa-utils`) pour le micro |
| L'image | Docker, 25 Go libres, `openssl` |
| Les essais de l'image | `qemu-system-x86`, `ovmf`, accès à KVM |
| Les tests avec la vraie bibliothèque vocale | Python et `pip install wyoming` dans un environnement virtuel |
| Les plaquettes et la vidéo | Node, Chromium, `ffmpeg` |

```sh
git submodule update --init
```

Lis aussi [AGENTS.md](../AGENTS.md) (règles du projet) et [PLAN.md](../PLAN.md) (décisions).

## Se repérer dans le code

| Dossier | Rôle |
| --- | --- |
| `crates/core` | Assistant, voix, outils, configuration, journal, base SQLite. Ne connaît ni écran, ni fournisseur, ni domotique |
| `crates/audio` | Mélangeur : une seule sortie ALSA, par `cpal`, où les sons s'additionnent chacun à son volume |
| `crates/link` | Messages échangés avec `engines/` et `crates/decoder` |
| `crates/media` | Médias : sources, relais du réseau et liaison avec `crates/decoder` |
| `crates/decoder` | Programme à part, qui fait lire un média à `ffmpeg` sans réseau |
| `crates/local` | Voix dans l'appareil : modèles à télécharger, et liaison avec `engines/` |
| `engines/` | Moteurs vocaux de l'appareil, dans leur propre espace de travail Cargo |
| `crates/llm` | Adaptateurs Claude et compatible OpenAI |
| `crates/wyoming` | Client des services vocaux locaux |
| `crates/host` | Fait tourner les modules WebAssembly et applique leurs permissions |
| `crates/admin` | Page d'administration : HTTPS, sessions, API, pages web sans étape de construction |
| `crates/i18n` | Traductions : `tr!`, `trn!` et langue en vigueur |
| `crates/face` | Visage animé |
| `crates/ui` | Composants Slint, à part car Slint génère du code `unsafe` |
| `crates/app` | Le programme : relie tout, dessine l'état, parle au service système |
| `crates/demo` | Démonstration, vérification de bout en bout, essai de modules |
| `crates/test` | Les modules d'essai : `demo`, la maison imaginaire, et `essai`, qui éprouve les limites de l'hôte |
| `wit/` | API des modules : ce que le core et un module attendent l'un de l'autre. Un fichier par version dans `versions/` ; `module.wit` est un lien vers celle en cours |
| `br2-external/` | Tout ce que l'image ajoute à Buildroot, qui n'est jamais modifié |
| `vendor/` | Trois bibliothèques de Slint copiées et adaptées, refaites par `scripts/vendor-*.sh` ; les correctifs sont dans `vendor/correctifs/` |

Deux autres dépôts vont à côté de celui-ci, dans le même dossier : `AlbertOSModules`, avec les modules et leur guide, et celui du site, privé, avec le guide d'utilisation, le magasin de modules et le serveur. Rien ici ne dépend du dernier : il vient prendre ce que celui-ci prépare. `ALBERTOS_MODULES` désigne le premier s'il est ailleurs.

**Une demande :** `Session` (`core/voice.rs`) écoute et transcrit, `Assistant` (`core/assistant.rs`) dialogue avec le modèle et appelle les outils, puis `Event` décrit chaque étape. `View` (`app/view.rs`) traduit ces événements pour Slint. Le journal et les traces passent par `core/journal.rs` et `core/conversation.rs`.

**Le son :** chaque son part sur une voie, `Lane` (`core/voice.rs`) : voix, notification, minuteur, musique ou essai. `Mixer` (`crates/audio`) convertit tout en 48 kHz stéréo, additionne et baisse la musique pendant un échange. Il ouvre la carte au premier son et la referme après cinq secondes de silence. L'outil `set_volume` est dans `core/volume.rs`. Pour essayer un vrai haut-parleur, qui doit laisser entendre trois notes superposées pendant dix secondes : `cargo run -p albertos-audio --example superposer -- plughw:CARD=USB,DEV=0`.

**La voix dans l'appareil :** `engines/` est un programme à part, qui garde environ 1 Go de modèles en mémoire et repose sur du C++. `crates/local` lui parle en direct, avec les messages de `crates/link` ; Wyoming ne sert que pour un serveur externe. Dans l'image, systemd garde `/run/albertos-engines.sock` ouverte et démarre un `albertos-engines@.service` à la connexion, donc seulement si un modèle est choisi ; ailleurs, AlbertOS lance le programme trouvé à côté de lui ou dans le `PATH`. S'il tombe, l'écran continue et AlbertOS se reconnecte. Les modèles, avec adresse figée, taille et empreinte, sont dans `local/catalogue.rs` ; ils vont dans `/data/albertos/voice`.

**Les médias :** `albertos-decoder` lance `ffmpeg` et choisit seul ses options. Un programme par média : abandonner la `Session` l'arrête. Dans l'image, il n'a aucun réseau (`PrivateNetwork=yes`) : `ffmpeg` se connecte à sa boucle locale, et chaque connexion passe par la socket jusqu'à `crates/media/src/relay.rs`, qui contrôle l'adresse IP trouvée d'après les règles de `core/reach.rs`. Ailleurs, AlbertOS lance le programme lui-même, à côté du sien ou celui d'`ALBERTOS_DECODER`, avec le `ffmpeg` de l'ordinateur. Les essais sur de vrais médias : `cargo test -p albertos-decoder -- --ignored`.

**Pièces jointes :** `app/pieces.rs` prépare un fichier du dossier partagé (photo réduite, huit images d'une vidéo, trente secondes d'un son), et `core/attachment.rs` l'adapte à chaque modèle, repli compris : telle quelle s'il sait la lire, sinon décrite par le modèle pour les images, transcrite dans la maison, ou en texte. Ce que lit un modèle vient d'Ollama, d'OpenRouter ou de Claude (`LanguageModel::reads`), sinon du réglage. Rien ne va à un service en ligne sans `Llm::files`, pas même une description. Les images viennent aussi d'un module (`reply.images`), d'une notification analysée, comme l'alerte d'une caméra, et de la page Média par l'outil `look_at_screen`. Le journal n'en garde que la sorte et la taille, et la conversation, qu'il y en avait une. Un PDF se lit dans `albertos-decoder`, sans réseau ni réglages.

**La page Média :** `studio.rs` tient ce qui joue, et `catalog.rs` réunit les sources derrière un même trait, `Provider` : le dossier partagé (`folder.rs`) et les modules (`crates/host/src/sources.rs`). AlbertOS n'a que le droit de lire le dossier partagé : il en supprime par la demande `media-delete` d'`albertos-system`. `crates/app/src/media.rs` porte tout cela à l'écran. Le doigt, la voix (`tools.rs`) et le rappel passent par les mêmes commandes. Une vidéo passe par `reel.rs`, qui accorde ses images au son et les réduit à leur place : l'écran, dessiné par le processeur, ne lisse rien ; l'entrée ligne et le téléphone, par `capture.rs`. `crates/app/src/tunes.rs` complète titres et pochettes par des services extérieurs, si la personne l'a permis. Pour revoir la page dans tous ses états, en trois tailles : `ALBERTOS_APERCUS=/tmp/vues cargo test -p albertos --test media`.

**Le Bluetooth :** `crates/app/src/bluetooth.rs` relit tout l'arbre de BlueZ à chaque nouvelle. Il ne tourne que dans l'image. `bluealsad` fait du téléphone et de l'enceinte des périphériques ALSA, décrits dans `/etc/asound.conf`. Les boutons d'une enceinte arrivent par un clavier que `bluetoothd` crée (`uinput`) et que lit `remote.rs`, avec ceux des cartes son USB ; « décrocher », sans touche, se lit dans `/dev/hidraw`.

**La police :** `crates/ui/fonts` est Inter, dont `scripts/chiffres-fixes.py` a mis les chiffres tabulaires (`tnum`) par défaut, faute de pouvoir les demander dans Slint.

**Le dossier partagé :** l'interface dépose la demande `share`, et `albertos-system` règle le compte Samba, le quota et le service. `albertos-partage.service` ouvre le port 445 dans le pare-feu et l'annonce, puis les referme.

**Application seule :** `system::mode()` décide. Le nom de l'appareil, le partage et le Bluetooth n'existent que dans l'OS. `Decoder::missing` dit si l'ordinateur a de quoi lire un média : `cargo build -p albertos-decoder` et `ffmpeg`. Sans eux, la page Média et l'assistant ne proposent rien.

**Le nom de l'appareil :** `host_name` en tire le nom sur le réseau, la demande `hostname` l'applique, et `albertos-data` le remet au démarrage. `systemd-resolved` y ajoute un numéro si un autre appareil l'a déjà ; l'interface montre alors le nom vraiment annoncé.

Compiler `engines/` demande g++ et l'archive `linux-x64-static-lib` de sherpa-onnx, téléchargée d'elle-même ou donnée par `SHERPA_ONNX_LIB_DIR` ; `ORT_LIB_PATH` désigne le même dossier, pour que tout partage un seul ONNX Runtime. Un changement de version se fait aussi dans `br2-external/package/sherpa-onnx`. Les essais sur de vrais modèles sont décrits en tête d'`engines/tests/moteurs.rs` et de `crates/local/tests/moteurs.rs`.

**Mémoire :** `core/memory.rs` garde ce que la personne demande de retenir : `memory.db` pour la maison, `people/PERSONNE/memory.db` pour chacun. `Memory::brief` le joint aux consignes, selon `Who`. L'outil `edit_memory` n'est ni donné à un travail en arrière-plan (`in_background`), ni accepté une fois qu'un texte venu d'ailleurs est entré dans la demande : une pièce jointe, ou un outil dont `ToolProvider::is_foreign` est vrai. **Un outil neuf qui rend un texte que la maison n'a pas écrit doit le dire.** Codes et mots de passe sont refusés.

**Recherche d'appareils :** `core/discover.rs` cherche en mDNS ou en WS-Discovery pendant trois secondes, seulement quand la personne touche « Rechercher ». Les deux questions partent du port 3702, que `nftables.conf` ouvre : les réponses viennent d'appareils à qui rien n'a été envoyé directement. L'adresse d'une caméra doit être celle qui a répondu. Un champ la propose avec `Row::find` à l'écran et `finder` sur le web ; un module avec `find` dans `describe`. Un appareil d'un autre réseau se cherche par son adresse IP : une seule à la fois, et de la maison seulement.

**Profils :** `core/people.rs` garde les personnes, leur NIP (PBKDF2, attente croissante après des échecs) et le code de secours, et dit qui est devant l'écran. Le profil se ferme après un temps sans aucun geste : `main.slint` voit passer tous ceux de la page, touches comprises. **Un redémarrage ramène toujours à la maison,** même avec « Fermer le profil : jamais ». Un administrateur a aussi un mot de passe : c'est lui, et non son NIP, qui ouvre l'administration dans un navigateur. `Who` est `Anyone` tant qu'aucun profil n'existe, sinon `Guest` ou `Person`. L'exemplaire personnel d'un module s'appelle `module@personne` ; ses fichiers, sa base et ses réglages sont dans `people/PERSONNE/`, effacé avec elle. **Tous les droits sont dans `Control`** (`app/control/people.rs`), qui agit pour quelqu'un : à l'écran, celui qui y est ; dans l'administration, celui de la session (`Backend::seen_by`). `restrict` refuse un réglage qui touche à ce qui n'est pas à soi, et `admin/secrets.rs` ne l'envoie pas au navigateur. Une page de réglages a son `Access` dans `core/menu.rs`. La fenêtre du NIP est dans `app/profile.rs` et `ui/slint/profile.slint`. Un nouveau genre de donnée doit dire à qui il est, et l'essai `crates/app/tests/profils.rs` vérifier que personne d'autre ne la voit.

**Champs :** `app/entry.rs` dit ce que chaque champ attend (`Nature`), ce qu'il accepte et ce que fait chaque touche. `Row::typed`, ou le `kind` d'un module, le choisit ; `entry.slint` ouvre alors le clavier, le pavé de chiffres ou le calendrier. L'heure s'enregistre en `08:45`, la date en `2027-01-14` et un nombre avec un point, quelle que soit la langue.

**« Ne pas déranger » :** `View::doze` endort l'écran après 5 minutes. `screen::turn` l'éteint, ou l'assombrit : le signal et l'image restent, `main.slint` pose un voile presque noir et la luminosité baisse si l'écran la règle. `Control::follow_rest` coupe l'écoute au début de la période et la rend à la fin, sans toucher au réglage de l'oreille ; toucher celle-ci la rend jusqu'à la fin.

**Sans demande :** `core/reminder.rs` garde minuteurs, rappels, tâches et notifications dans SQLite et surveille les échéances. `core/background.rs` les fait sonner et mène les tâches avec `Assistant::check`, muet à l'écran et sans mémoire de la conversation. Pendant qu'un minuteur sonne, `Session` ouvre le micro entre deux sonneries et n'y cherche que les mots d'arrêt de `core/stop.rs`. Un outil peut s'exclure de ces tâches avec `ToolProvider::in_background`. **Notifications des modules :** `Notifier` (`host/instance.rs`) vérifie le canal, `Reminders::post` applique le choix de la personne et reconnaît ce qui a déjà été vu, et `Assistant::analyze` traite le texte comme une donnée étrangère, sans outils par défaut. **Travaux en cours :** `core/work.rs` suit tout ce qui tourne en arrière-plan (tâches, analyses, calculs des modules, téléchargements), l'écrit dans SQLite à son début et à sa fin, et porte la demande d'arrêt. Ce qui n'a pas de fin au démarrage est marqué interrompu ; rien ne repart seul. Une analyse sans outils cède le modèle à qui parle, puis reprend au début. La tâche d'un module (`host/task.rs`) tourne dans un second exemplaire, sur un fil moins prioritaire, une à la fois par module ; elle s'arrête avec lui, à sa durée permise, ou cinq secondes après qu'on le lui a demandé. Les sons sont dans `crates/core/sounds`, en WAV non compressé.

**Modules :** l'hôte garde pour chacun `modules/ID/settings.toml`, ses réglages, et `modules/ID/data.db`, sa base privée (`host/storage.rs`, qui filtre chaque instruction et limite la place, le temps et les écritures). `host/contract.rs` lit l'API inscrite dans le fichier et dit si elle est prise en charge. `app/shelf.rs` montre les versions du magasin et les accords ; `Control::update_modules` installe la nuit celles qui sont signées et ne demandent rien de plus.

**Position de la maison :** `Level` (`host/permission.rs`) dit ce qu'un module en reçoit : l'adresse exacte, la ville, un point à dix kilomètres près, ou rien. L'adresse se cherche chez OpenStreetMap, seulement quand la personne le demande.

**Permissions :** `host/permission.rs` les énumère, `modules/ID/settings.toml` garde les réponses, et `Reach` (`core/reach.rs`) les adresses, chacune avec ses moyens. Tout est relu à chaque appel : un retrait vaut aussitôt, sans relancer le module. Une permission facultative se demande à l'écran au premier besoin, une seule fois sans geste de la personne.

**Secrets :** un module n'en voit aucun. Il reçoit un identifiant et place une marque, que `host/seal.rs` remplace au moment d'envoyer, vers les seules adresses liées à ce secret, puis retire des réponses. Ceux d'un réglage ou d'une liste restent dans la configuration ; ceux que des modules partagent sont dans le coffre chiffré, `core/vault.rs`.

**Magasin :** `app/store.rs` lit `modules.json`, `app/shelf.rs` garde ce que l'écran en sait, et `app/forms/modules.rs` dessine une seule page par module, installé ou non. La fiche porte le manifeste du module dans toutes les langues (`manifeste`) : il sert à montrer ce qu'il demande avant l'installation, mais l'accord se donne sur le fichier reçu. `app/forms/gate.rs` demande le code d'administration avant d'installer, d'autoriser ou de retirer ; il vaut cinq minutes pour le même module.

**Comptes en ligne :** `host/accounts.rs` ouvre un compte par OAuth avec PKCE, dans le navigateur de la personne. Une seule adresse de retour, celle du site, sert à tous les appareils : `state` commence par l'adresse de l'appareil, et la page du site y renvoie. Un service de la maison revient droit à `/compte`. Le coffre garde le jeton de renouvellement ; ceux d'accès restent en mémoire, un par ensemble de droits. L'essai, avec un faux serveur : `cargo test -p albertos-host --test accounts -- --ignored`.

**Intelligence par OpenRouter :** la même page de retour sert à relier un compte OpenRouter, sans clé à copier. C'est le choix simple ; les autres services se règlent sous « Avancé ».

**Premier démarrage :** `ui/slint/welcome.slint` enchaîne les pages mêmes des réglages, une par étape. La dernière, « Finaliser », ne montre l'adresse de l'administration qu'une fois le mot de passe choisi. Chacune se passe avec « Plus tard », et `app/home.rs` garde ce qui manque dans « À faire », à l'écran comme dans l'administration.

**Code QR vers l'administration :** `admin/pass.rs` ouvre à un téléphone un seul formulaire, sans le code d'accès. Le ticket est dans l'adresse après `#`, sert une fois, deux minutes, et s'échange contre un cookie de quinze minutes qui n'ouvre que `/api/pass`. L'écran relit l'accès chaque seconde (`app/forms/phone.rs`) ; dix secondes sans nouvelles de lui le ferment.

**Réglages :** `core/menu.rs` décrit le seul menu, sections, noms, icônes et mots de la recherche ; l'écran le lit par `app/menu.rs`, la page web par `/api/menu`. À l'écran, `app/forms/` décrit une page simple en groupes de lignes, chacune avec ce qu'elle fait, et `ui/slint/rows.slint` les dessine toutes pareil. Le Wi-Fi, le Bluetooth, le son, les widgets, les thèmes et les modèles vocaux ont leur propre dessin dans `settings.slint`. Une ligne s'enregistre dès qu'elle change ; si l'ensemble ne tient pas encore, la page dit ce qui manque et n'écrit rien. Les réglages ont leur taille, `display.settings_scale`, plus petite que celle de la page de repos sur un grand écran. Pour revoir chaque page en trois tailles : `ALBERTOS_APERCUS=/tmp/vues cargo test -p albertos --test reglages`.

**Droits :** le programme tourne sans privilège. Le décodeur de médias et les moteurs vocaux ont chacun leur compte, `decodeur` et `moteurs`, et leur propre espace de processus ; le groupe `albertos` leur laisse lire les médias, ou les modèles. Un compte de plus s'ajoute à la fin d'`ALBERTOS_USERS` : les numéros suivent cet ordre, et `/data` les garde. Aucun des deux ne voit les réglages, les conversations ni les demandes au système. Pour une mise à jour, le Wi-Fi, l'heure, SSH ou le retour à l'usine, `app/helper.rs` dépose une demande dans `/run/albertos/requests`. Le script `albertos-system`, en root, vérifie chaque champ avant d'agir. Une nouvelle action privilégiée suit ce chemin.

**Applications signalées :** `app/reported.rs` lit `signales.json` du magasin, une liste d'empreintes signée par la clé des modules sous un autre usage (`albertos-signales-1`), dont le numéro ne recule jamais. `Modules::set_reported` arrête celles qui tournent ; aucune ne se compile, ne se lance ni ne s'installe plus. La dernière liste reste sur l'appareil et sert avant le premier lancement, même sans réseau.

**Changements graves :** l'administration redemande le mot de passe, le NIP d'un membre ou le code d'accès (`prove` dans `admin/server.rs`) pour un nouveau profil, des droits, un NIP, un mot de passe, le code de secours et le code d'accès. Les essais ratés attendent comme à l'entrée. L'écran ne montre plus le code d'accès dès qu'un profil existe.

**SSH :** le programme ne peut que le demander. `albertos-system` ne l'ouvre que si une clé USB est branchée avec `albertos-ssh.pub`, qu'il lit lui-même, et garde ces clés dans un dossier de root. L'administration n'y touche pas, et `/run/albertos/ssh` dit s'il est ouvert.

**Données piégées :** `crates/hostile` abîme de bons exemples au hasard, toujours le même, et les donne à ce qui lit le réseau, le magasin, les images, les modèles et les modules. `ALBERTOS_ACHARNE=60 cargo test pieg` y passe une minute par essai. Rien ne se lance depuis `/data` ni les dossiers temporaires (`noexec`, `NoExecPaths`) ; le décodeur et les moteurs ne peuvent lancer que leur propre programme.

**Attaques :** `un_module_hostile_n_obtient_rien` tente ce que ferait un module malveillant. `scripts/essayer-attaques.py` attaque une image dans QEMU, du réseau, sous les comptes des programmes et par une clé USB.

**Conversations :** celles tenues sans profil ouvert sont à la maison. Chaque profil les voit avec les siennes ; seul un administrateur les efface.

**Deux modes :** `system::mode()` rend `Mode::Os` si `/etc/albertos-version` existe, donc dans l'image, et `Mode::App` sinon. L'écran le lit dans `State.os`, la page web dans `mode` de `/api/device`. Tout ce qui règle le système (réseau, horloge, SSH, mises à jour, retour à l'usine) n'est offert qu'en `Os`. `ALBERTOS_MODE=os` ou `app` force le mode pour un essai ; en `os` sur un PC, les demandes au système échouent, faute du service qui les traite.

| Pour ajouter… | Touche à |
| --- | --- |
| Un réglage | `core/config.rs`, `admin/web/settings.js`, et `app/forms/` pour l'écran. `crates/app/tests/complet.rs` refuse celui qui manque d'un côté |
| Une page de réglages | `MENU` dans `core/menu.rs`, `Section` dans `ui/slint/state.slint`, `PAGES` dans `app/menu.rs`, `pages` dans `admin/web/app.js` |
| Un contrôle fait à la main, à l'écran | Pose `Reach` (`ui/slint/reach.slint`) avant sa zone à toucher : un clavier l'atteint alors aussi |
| Un fournisseur de modèle | `llm/`, derrière `LanguageModel` ; puis les listes `PROVIDERS` de `settings.js` et d'`app/forms/assistant.rs` |
| Un type de widget | `core/widget.rs`, `ui/slint/cards.slint`, `app/view.rs`, `crates/test/examples/demo`, et `docs/modules.md` d'`AlbertOSModules`. Icônes : `scripts/icones.py` |
| Une capacité pour les modules | `wit/` et `host/`. Une version publiée ne change plus : copie-la sous son nouveau numéro, `wit/versions/module-X.Y.Z.wit`, déplace le lien (`ln -sfn versions/module-X.Y.Z.wit wit/module.wit`) et change `CURRENT` dans `host/contract.rs`. Puis copie le dossier dans `AlbertOSModules` : `cp -a wit/. ../AlbertOSModules/wit/` |
| Une permission de module | `host/permission.rs`, puis `host/manifest.rs` : ajoute-la aussi à `asks_no_more_than`, sinon une mise à jour de la nuit l'obtiendrait sans accord |
| Une action système | `albertos-system`, la liste des demandes de `post-build.sh`, `app` |

## Traduire

Le français est la langue du code et la clé des traductions. Chaque dossier de `lang/` est une langue, français compris : `lang/es/LC_MESSAGES/` contient `albertos-ui.po` pour l'écran, `albertos-admin.po` pour la page d'administration et `albertos.po` pour le reste, journaux et descriptions d'outils compris. Corriger un texte français se fait dans `lang/fr`, sans toucher au code.

**Ajouter une langue :** crée `lang/<code>/LC_MESSAGES/` avec ces trois fichiers, réduits à l'en-tête d'une autre langue adapté, puis lance la commande ci-dessous et remplis les `msgstr`. Aucune liste n'est à modifier : l'écran et la page proposent les dossiers trouvés à la compilation. Les modules ont leurs traductions dans leur dépôt. L'en-tête de `albertos.po` décrit la langue : `X-Name` (son nom), `X-Locale` (dates et nombres dans le navigateur), `X-Decimal` et `Plural-Forms`, où seuls `(n != 1)` et `(n > 1)` sont pris en charge. Les lettres accentuées du clavier à l'écran se règlent dans `keyboard.slint`.


- **Écran :** `@tr("Éteindre {}", nom)` dans les `.slint`.
- **Rust :** `tr!("module refusé : {reason}", reason)`, `trn!(n, "{n} heure", "{n} heures")` pour un pluriel, et `mark!("Océan")` dans une constante, traduite plus tard par `translate`. Pour `tracing`, écris `tracing::warn!(%error, "{}", tr!("image illisible"))`.
- **Administration :** `t("Version {version}", { version })` dans les scripts, `tn(count, "{n} outil", "{n} outils")` pour un pluriel, avec des guillemets droits. Le texte de `index.html` est traduit tel quel. L'appareil sert la langue et les textes dans `/lang.js`, même avant l'entrée ; la page se relit quand la langue change.
- **Reste en français :** les consignes générales données au modèle, les `expect`, et les messages d'erreur standard des scripts de l'image.
- **Une phrase entière par texte**, avec ses valeurs nommées. Un morceau de phrase ne se traduit pas.
- **Jamais de texte affiché comme identifiant :** il change avec la langue. Un module, un widget ou un thème a un `id`.

Après un texte ajouté ou changé, `ALBERTOS_TRADUCTIONS=1 cargo test -p albertos-i18n` met les catalogues à jour ; remplis ensuite les `msgstr` vides. Sans cette variable, le même test échoue s'il manque une traduction, si une valeur a disparu ou si un texte ne sert plus.

`i18n::set_language` est appelé par `Control` à chaque configuration appliquée. `View` redessine alors ce qui ne change pas de lui-même. Un texte déjà enregistré, comme une ligne du journal, garde la langue où il a été écrit.

## Boucle de travail

```sh
scripts/demo.sh
```

ouvre l'application sur une maison imaginaire, sans service externe. `--sans-son` évite le micro et le haut-parleur, `ALBERTOS_KEYBOARD=1` montre le clavier à l'écran. Avec ta propre configuration :

```sh
cargo run --release -p albertos
```

Les données sont dans `~/.local/share/albertos`, ou dans `ALBERTOS_DATA`. `RUST_LOG=debug` en dit plus.

Pour voir les écrans sans fenêtre, à chaque taille :

```sh
mkdir -p /tmp/apercus && ALBERTOS_APERCUS=/tmp/apercus cargo test -p albertos --test rendu
```

## Vérifier avant de commiter

```sh
cargo fmt --all --check && cargo clippy --all-targets -- -D warnings && cargo test
```

```sh
scripts/build-modules.sh && WYOMING_PYTHON=/chemin/venv/bin/python cargo test -- --ignored
```

```sh
../AlbertOSModules/scripts/verifier.sh
```

La dernière commande essaie les vrais modules avec cet hôte : lance-la après un changement de `crates/host`, des widgets ou de `wit/`.

Après un changement du core ou de l'interface, rejoue aussi les 22 demandes, 7 gestes et la tâche en arrière-plan de bout en bout :

```sh
scripts/demo.sh verifier
```

Après un changement de `wit/`, reprends-le dans `AlbertOSModules`, puis crée, compile et essaie un module dans chaque langage. Il faut npm, `python3-venv` et Internet :

```sh
../AlbertOSModules/scripts/essayer-exemples.sh
```

Après un changement de `grub.cfg`, d'`albertos-chargeur` ou du noyau, une fois l'image construite, coupe le courant à chaque écriture de la partition de démarrage (quelques secondes, `mtools`) :

```sh
scripts/essayer-chargeur.py
```

Mets à jour le guide concerné, ici ou dans le dépôt voisin, et, s'il y a une décision, `PLAN.md`.

## Construire l'image

Crée d'abord les [clés](#clés-de-signature), une seule fois. Puis :

```sh
scripts/build.sh x86_64
```

La première construction prend plus d'une heure et télécharge 3 Go ; les suivantes, quelques minutes. Tout se passe dans Docker. Résultat dans `output/x86_64/images/` :

| Fichier | Usage |
| --- | --- |
| `albertos-x86_64.img` | Disque complet, pour un appareil neuf |
| `albertos-x86_64-VERSION.raucb` | Mise à jour signée |
| `albertos-x86_64.version` | Numéro de version, à publier à côté |

| Variable | Rôle |
| --- | --- |
| `ALBERTOS_VERSION` | Version d'un essai, comme `1.4.2`. Sinon, celle de `Cargo.toml`, la même que l'application |
| `ALBERTOS_KEYS` | Dossier des clés. Sinon `~/.config/albertos/ota` |
| `ALBERTOS_UPDATE_URL` | Adresse des versions déjà réglée sur un appareil neuf. Sinon, celle du fichier `~/.config/albertos/update-url`, hors du dépôt ; sinon, aucune |
| `ALBERTOS_SSH_KEY` | Clé publique autorisée dès le départ. **Pour les essais seulement** : l'image s'ouvre alors en SSH |

- **Changer une option de Buildroot :** `scripts/build.sh x86_64 menuconfig` pour explorer, puis reporte l'option dans `br2-external/configs/albertos_x86_64_defconfig`. La construction échoue si une option demandée est ignorée.
- **Reconstruire un paquet dont l'option a changé :** `scripts/build.sh x86_64 NOM-dirclean`, puis une construction normale.
- **Ne modifie pas `crates/`, `lang/`, `vendor/`, `wit/` ni `Cargo.*` avant la ligne `albertos local Building`** du journal : Buildroot est en train de les copier.
- **Repartir de zéro :** efface `output/x86_64`. Les téléchargements et le cache restent dans `output/dl` et `output/ccache`.

## Clés de signature

L'appareil n'a qu'une autorité de confiance, inscrite dans l'image. Elle délivre une clé pour le système, que vérifie RAUC, et une pour les modules, que vérifie `crates/app/src/signature.rs` :

| Fichier | Rôle | Où le garder |
| --- | --- | --- |
| `ca.key.pem` | **Autorité.** Crée et révoque les clés de signature. Protégée par un mot de passe | Hors ligne : clé USB dans un tiroir, plus une copie |
| `ota.key.pem` | **Signature.** Sert à chaque construction, sans mot de passe | Sur la machine qui construit, nulle part ailleurs |
| `modules.key.pem`, `modules.cert.pem` | **Modules.** Signe les fiches du magasin. Son certificat a un usage à part : RAUC le refuse | Sur la machine qui publie les modules |
| `ca.cert.pem`, `crl.pem` | Autorité publique et liste des clés révoquées, inscrites dans chaque image | Avec la clé de signature |
| `index.txt`, `serial`, `crlnumber`, `delivrees/` | Registre des clés délivrées. Sans lui, impossible de révoquer | Avec l'autorité |

### Créer

```sh
scripts/gen-keys.sh
```

1. Choisis un mot de passe long et note-le dans ton gestionnaire de mots de passe.
2. Sauvegarde tout le dossier `~/.config/albertos/ota` sur deux supports chiffrés.
3. Retire ensuite `ca.key.pem` de la machine qui construit.

**Pour les modules,** remets `ca.key.pem` et le registre le temps d'une commande, puis refais la sauvegarde :

```sh
scripts/gen-keys.sh modules
```

`scripts/preparer.py` d'`AlbertOSModules` signe alors chaque fiche : identifiant, version, API et empreinte du fichier. Sans cette clé, les modules se publient non signés et ne se mettent pas à jour seuls.

Rien de tout cela ne va dans Git. Une image ne contient aucune clé privée.

**Sans l'autorité ni la clé de signature, tu ne pourras plus mettre à jour les appareils déjà installés.** Il faudrait les réinstaller un par un.

### Contrôler

```sh
scripts/gen-keys.sh verifier
```

montre la clé actuelle, son échéance (20 ans) et les clés révoquées.

### Clés d'essai

Pour un essai, n'utilise jamais tes vraies clés :

```sh
ALBERTOS_KEYS=/tmp/cles-essai scripts/gen-keys.sh
```

Construis ensuite avec la même variable. Une image d'essai refuse tes vraies mises à jour, et l'inverse.

## Publier une version

Avec Claude, demande simplement de publier : le skill `publier-version` suit ces étapes.

1. Vérifie tout ([plus haut](#vérifier-avant-de-commiter)) et commite. Le numéro est celui de `Cargo.toml` ; `scripts/version.sh` le change, selon la règle « Versions » d'[AGENTS.md](../AGENTS.md). Une version d'essai, `0.11.0-beta.1`, suit les mêmes étapes, mais ne s'annonce qu'aux appareils du canal bêta.
2. Pour une version stable seulement, si l'interface a changé depuis la dernière stable, refais la vidéo, les plaquettes et les images : `scripts/visuels.sh`. Celles du site restent dans `output/visuels`, où son dépôt les prend.
3. Construis **sans** `ALBERTOS_SSH_KEY` : `scripts/build.sh x86_64`.
4. Essaie l'image dans QEMU, neuve puis comme mise à jour de la version publiée : `scripts/essayer-image.py`. Écoute aussi le son avec `scripts/essayer-son.py`, et vérifie que l'appareil garde son adresse avec `scripts/essayer-adresse.py`. Après un changement de la voix dans l'appareil, `scripts/essayer-voix.py`. Après un changement du nom de l'appareil ou du dossier partagé, `scripts/essayer-partage.py`, avec `smbprotocol`. Après un changement de l'arrêt, de la veille ou des mises à jour, lance aussi `scripts/essayer-appareil.py`, environ douze minutes ; après un changement de l'API, du magasin ou de la signature des modules, `scripts/essayer-modules.py`, environ cinq. Les machines s'ouvrent dans une fenêtre ; `ALBERTOS_ECRAN=none` les cache.
5. Prépare les fichiers à servir :

   ```sh
   scripts/preparer.sh x86_64
   ```

   Le script contrôle la signature et compresse l'image de disque en `albertos-x86_64-VERSION.img.zip`. Copie ensuite le `.raucb` et le `.img.zip` dans le dossier servi, **puis** `albertos-x86_64.version` : un appareil qui voit la version doit trouver le fichier. Une version d'essai s'annonce sous `albertos-x86_64-beta.version`. Le dépôt du site fait tout cela pour AlbertOS, et refuse une version sans nouveautés.
6. Marque le commit construit : `git tag vVERSION`.

Le dossier publié est l'**Adresse des versions** réglée dans l'administration. Un simple serveur de fichiers suffit. La signature protège le contenu même sans HTTPS.

**Par clé USB :** copie le `.raucb`, sans le renommer, à la racine d'une clé FAT32, exFAT ou ext4. La même signature est exigée.

Une version ne se retire pas : un appareil refuse de reculer. Pour annuler un changement, publie l'ancien code avec un numéro plus grand.

La publication automatique par une CI reste à faire. La clé de signature ne devrait alors être lisible que par l'étape qui signe.

## Clé volée ou perdue

**Clé de signature volée, ou machine de construction compromise :**

1. Remets `ca.key.pem` et le registre dans le dossier des clés, sur une machine saine.
2. Révoque la clé et crée la suivante :

   ```sh
   scripts/gen-keys.sh renouveler
   ```

3. Construis et publie **tout de suite** une version.
4. Range de nouveau l'autorité et refais les sauvegardes.

Un appareil apprend la révocation en installant cette version. D'ici là, il accepte encore ce que signe la clé volée : fais installer la mise à jour sans attendre, par USB au besoin.

**Clé de signature perdue :** même procédure.

**Clé des modules volée ou perdue :** même procédure avec `scripts/gen-keys.sh renouveler-modules`, puis publie de nouveau les modules, chacun avec un numéro plus grand. Les appareils à jour ne croient plus l'ancienne.

**Autorité perdue, clé de signature intacte :** les mises à jour continuent, mais tu ne peux plus rien révoquer. [Change d'autorité](#changer-dautorité) sans attendre.

**Autorité volée :** change aussi d'autorité, et réinstalle les appareils dont tu doutes. Le voleur peut créer des clés valables tant que l'ancienne autorité est acceptée.

## Changer d'autorité

Chaque image ne connaît qu'une autorité. Il faut donc une version de passage : elle contient la nouvelle, et elle est signée par l'ancienne.

1. Crée la nouvelle autorité :

   ```sh
   ALBERTOS_KEYS=~/.config/albertos/ota-2 scripts/gen-keys.sh
   ```

2. Construis avec elle :

   ```sh
   ALBERTOS_KEYS=~/.config/albertos/ota-2 scripts/build.sh x86_64
   ```

3. Signe ce même fichier avec l'ancienne clé, celle que les appareils acceptent encore :

   ```sh
   ALBERTOS_KEYS=~/.config/albertos/ota-2 scripts/bundle.sh resigner output/x86_64/images/albertos-x86_64-VERSION.raucb ~/.config/albertos/ota passage.raucb
   ```

4. Publie `passage.raucb` sous le nom `albertos-x86_64-VERSION.raucb`.
5. Construis toutes les versions suivantes avec la nouvelle autorité.

Un appareil qui a manqué la version de passage ne peut pas installer les suivantes. Garde-la : elle s'installe par clé USB.

## Comment une mise à jour s'installe

Le disque a deux emplacements de 1 Go, A et B, en lecture seule, et `/data`, créé au premier démarrage sur tout le reste. Les tailles de A et B sont dans `br2-external/board/x86_64/genimage.cfg` ; une mise à jour ne les change pas, il faut réécrire l'image, ce qui efface `/data`.

1. RAUC vérifie la signature, les révocations, la cible et la version, qui doit être au moins celle en marche.
2. Il écrit l'emplacement inactif, puis GRUB l'essaie au redémarrage, trois fois au plus.
3. Deux minutes après le démarrage, `albertos-health` s'assure que l'interface tient et confirme la version, puis `albertos-chargeur` met `grub.cfg` à jour s'il a changé. Il sert au démarrage suivant.
4. Si l'interface plante, l'emplacement est écarté et l'appareil revient à l'ancien.

| Où | Quoi |
| --- | --- |
| `br2-external/board/x86_64/overlay/etc/rauc/system.conf` | Emplacements et exigences de signature |
| `br2-external/board/common/post-build.sh` | Autorité, révocations, version minimale, services |
| `br2-external/board/common/post-image.sh` | Disque complet et bundle signé |
| `br2-external/board/x86_64/grub.cfg` | Choix de l'emplacement et compte des essais |
| `br2-external/board/x86_64/overlay/usr/bin/albertos-chargeur` | Remplace le `grub.cfg` d'un appareil installé, une fois sa version confirmée. RAUC ne met à jour que la racine |
| `…/overlay/usr/bin/albertos-system` | Recherche, téléchargement, installation, clé USB, Wi-Fi, heure, SSH |
| `…/overlay/usr/bin/albertos-data` | Création, chiffrement et remise à zéro de `/data` |

**Sans Secure Boot :** la signature protège les mises à jour, pas le démarrage. Une personne qui a l'appareil en main peut lancer son propre système.

## Essayer dans QEMU

```sh
ALBERTOS_SSH_KEY=~/.ssh/id_ed25519.pub scripts/build.sh x86_64
```

```sh
scripts/run-qemu.sh --neuf
```

- Administration : `https://localhost:8081`. SSH : `ssh -p 2222 root@localhost`.
- Sans `--neuf`, le disque de la fois précédente est repris.
- QEMU n'a pas de puce TPM par défaut : les données y sont en clair.
- **Mise à jour par le réseau :** publie sur ta machine, puis donne `http://10.0.2.2:8099` comme adresse des versions :

  ```sh
  python3 -m http.server 8099 --bind 127.0.0.1 --directory output/x86_64/images
  ```

QEMU ne valide ni le tactile, ni le son, ni les pilotes d'un vrai appareil.

### Remplacer le programme sans refaire l'image

Sur un appareil ouvert en SSH, après une construction :

```sh
ssh -p 2222 root@localhost 'systemctl stop albertos; mkdir -p /run/essai && mount -t tmpfs none /run/essai && cat > /run/essai/albertos && chmod 755 /run/essai/albertos && mount --bind /run/essai/albertos /usr/bin/albertos && systemctl start albertos' < output/x86_64/build/albertos-local/target/x86_64-unknown-linux-gnu/release/albertos
```

Un redémarrage remet le programme de l'image. Rien ne se lance depuis `/data`, montée sans exécution.

## Dépanner un appareil

| Pour voir… | Commande |
| --- | --- |
| Le matériel, les services et les erreurs, sans SSH | La page **Matériel** de l'administration, et son rapport à copier |
| Les messages du programme | `journalctl -b -u albertos`, ou la page **Journal** de l'administration |
| Les services en échec | `systemctl --failed` |
| Les emplacements A et B | `rauc status` |
| La dernière demande système | `cat /run/albertos/update`, `cat /run/albertos/wifi` |
| Les données chiffrées ou non | `cat /run/albertos-data` : `tpm` ou `clair` |

- **La base** `/data/albertos/history.db` est en SQLite. Copie-la avec ses fichiers `-wal` et `-shm` pour l'ouvrir ailleurs. Elle contient les conversations : traite-la comme telle.
- **Configuration illisible :** elle est renommée `config.invalide.toml` et l'appareil repart avec ses réglages de départ.
- **Puce TPM vidée ou carte mère changée :** après trois démarrages sans pouvoir ouvrir `/data`, l'appareil l'efface et repart de l'accueil. Les données chiffrées sont perdues.
