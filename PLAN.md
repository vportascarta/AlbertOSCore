# Plan d'AlbertOS

30 décembre 2026

Ce plan ne contient que ce qui reste à faire et les décisions à respecter. Comment marche ce qui existe : [docs/core.md](docs/core.md). Ce que chaque version a apporté : les nouveautés, sur le site. Les deux plans précédents, avec leurs mesures et le détail des étapes finies, restent dans Git : `git show v0.16.0-beta.2:PLAN.md` et `git show v0.16.0-beta.2:PLAN2.md`. Les étapes finies de la 0.17 : `git show v0.17.0-beta.1:PLAN.md`.

## Où en est le projet

| | Version | État |
| --- | --- | --- |
| Stable | 0.16.0 | Publiée le 28 décembre 2026. Sa bêta tournait sur le mini PC sans défaut majeur |
| Bêta | 0.17.0-beta.1 | Publiée le 30 décembre 2026. Essayée dans QEMU, puis sur le mini PC : tout fonctionne |
| API des modules | v1.beta4 | Sept modules publiés : Météo, Home Assistant, Google Maps, Caméras, Radios, Balados, Agenda |

La 0.17 apporte des réglages et un premier démarrage plus simples, les applications par personne, OpenRouter en un toucher, la voix prête dans les cinq langues, la position en quatre niveaux, la recherche par adresse IP et les corrections de l'analyse de sécurité.

**Un appareil resté en 0.16 garde ses modules,** mais n'en installe plus du magasin jusqu'à la 0.17 stable.

## Ce qui reste

| Étape | Donne | Version |
| --- | --- | --- |
| [1. Sortir la 0.17 stable](#1-sortir-la-017-stable) | La bêta, une fois prouvée sur les mini PC | 0.17 |
| [2. API v1](#2-api-v1) | Un contrat qui ne casse plus les modules | À décider |
| [3. Reconnaissance](#3-reconnaissance) | Albert reconnaît qui parle, puis qui est devant l'écran | Plus tard |
| [4. Publication par la CI](#4-publication-par-la-ci) | Une étiquette Git suffit à construire une version | Plus tard |
| [5. Raspberry Pi](#5-raspberry-pi) | Une image de plus | En pause : pas de Pi pour l'essayer |

## 1. Sortir la 0.17 stable

- [x] La bêta 1 tourne sur le mini PC sans défaut majeur.
- [ ] [Demandes de la bêta 2](#demandes-de-la-bêta-2), puis le même essai.
- [ ] **Analyse de sécurité :** faite par relecture, et corrigée dans la bêta sauf trois points, décidés et prévus pour la bêta 2. Le rapport ne va pas dans le dépôt public avant.
- [ ] **Contrôles de sécurité qui manquent :** `zbus` à mettre à jour, failles connues des paquets de Buildroot, données au hasard envoyées à ce qui lit de l'extérieur, module d'essai hostile, attaques contre une image dans QEMU.
- [ ] Vidéo et images refaites : ce que l'on voit a changé.

## 2. API v1

Tant que l'API est en bêta, une nouvelle version oblige à recompiler tous les modules, et un appareil resté sur l'ancienne n'en installe plus depuis le magasin. La v1 met fin à cela. Au plus tôt après l'analyse de sécurité, sur ta décision.

| Changement | Permis dans 1.x ? |
| --- | --- |
| Nouvelle fonction ou interface fournie par AlbertOS | Oui, version mineure |
| Nouveau champ facultatif dans un JSON | Oui ; l'hôte ignore un champ inconnu |
| Nouvelle fonction à écrire par le module | Oui, dans une interface facultative à part |
| Champ ajouté à un `record`, signature ou sens modifiés | Non : version 2, à côté de la 1 |

- **Un changement cassant ne coupe jamais un module d'un coup :** l'ancienne API marche encore au moins six mois, dont trois avec un avertissement sur la page du module.
- **Dans l'hôte :** un adaptateur par API encore acceptée ; retirer une API revient à effacer le sien.
- **Garde-fous :** l'API publiée est comparée à chaque test, et un `.wasm` par version publiée est gardé et relancé.

**À voir avant de figer :** une adresse entière gardée comme secret, dont l'agenda iCal aurait besoin.

## 3. Reconnaissance

Aujourd'hui, un profil s'ouvre par un NIP. La voix d'abord, puisque le micro est déjà là ; le visage ensuite, avec une caméra.

| | Voix | Visage |
| --- | --- | --- |
| Moteur | Empreinte vocale par `sherpa-onnx` | YuNet pour trouver, SFace pour reconnaître |
| Moment | Sur chaque demande parlée | Quand l'écran se réveille |
| Effet | Les droits de cette demande seulement | La session de l'écran |
| Faiblesse | Phrases courtes, voix proches, enfants | Contre-jour, photo montrée à la caméra |

- **Dans le doute, mode invité.** Albert ne devine pas.
- **Elle n'ouvre jamais** l'administration, les identifiants ni une action sensible : une photo ou un enregistrement peut la tromper. Le NIP reste nécessaire.
- **Facultative, par personne,** éteinte au départ, effacée d'un toucher. Seules des empreintes restent, sur l'appareil.
- **À ajouter à l'image :** les caméras USB dans le noyau.

**Fini quand :** les erreurs sont mesurées avec les vraies personnes de la maison et des invités, et le seuil est choisi d'après ces mesures.

## 4. Publication par la CI

Une étiquette Git construit, signe et prépare une version. La CI doit réunir les trois dépôts côte à côte, et une construction complète est lourde : un ordinateur à soi, avec son cache, conviendrait mieux. **À décider d'abord :** où garder la clé de signature.

## 5. Raspberry Pi

En pause, faute de Pi 4 ou 5. Le démarrage passerait par `tryboot`, avec RAUC ; le firmware ne compte pas les essais, d'où le besoin d'une surveillance au démarrage. À mesurer : le dessin de l'écran et du visage, et la voix.

## Demandes de la bêta 2

Décidé le 30 décembre 2026 : la 0.17.0-beta.2 les réunit, avec les points de sécurité qui restent. La stable vient après.

- [ ] **Assombrir l'écran pendant « Ne pas déranger », au lieu de seulement le couper.** Un moniteur HDMI tactile s'éteint quand le signal vidéo s'arrête. À faire : un choix entre « Assombrir » et « Éteindre ». Assombri, l'écran garde son signal ; un rétroéclairage ou un moniteur DDC/CI baisse au plus bas, et un voile presque noir est dessiné par-dessus, seul moyen pour un moniteur qui ne se règle pas. Le premier toucher rallume sans rien actionner. À vérifier sur le vrai moniteur : s'il répond encore au toucher une fois le signal coupé, et la lueur qui reste la nuit.
- [ ] **Couper l'écoute pendant « Ne pas déranger ».** Une option à côté de l'écran, dans la même page, éteinte au départ : le micro ne guette plus le mot de réveil, et l'écran le montre. « Parler » marche toujours au toucher. L'écoute reprend seule à la fin de la période.
- [ ] **Un clavier qui suit le champ.** Aujourd'hui, le même clavier sert partout. À faire : chaque champ dit son type, et le clavier s'y adapte. Aperçu d'abord, en 800 × 480.
  - **Texte :** le clavier actuel. **Adresse web, IP ou courriel :** `.`, `/`, `:`, `@` et `-` à portée, sans majuscule automatique.
  - **Nombre :** un pavé de chiffres, avec la virgule et le signe seulement si le champ les accepte.
  - **NIP :** le même pavé que pour ouvrir un profil, chiffres cachés.
  - **Mot de passe :** le clavier de texte, avec un bouton pour voir ce qu'on tape.
  - **Date et heure :** un choix au toucher, calendrier ou heures et minutes, selon la langue et le format 12 ou 24 h.
  - Un module peut dire le type de ses réglages, sans rien changer pour ceux qui ne le disent pas. L'administration suit les mêmes types avec les champs du navigateur.

## Petits défauts

- [ ] **Dossier partagé après la 0.17.0-beta.1** : sur un appareil venu de la 0.16, les sous-dossiers déjà là ne se modifient plus. Corrigé dans la bêta 2, à prouver par une mise à jour dans QEMU.
- [ ] **Points des touches du clavier absents sur un petit écran** (800 × 480, 720p) : le rendu de Slint jette les traits de moins de 0,01 pixel. Rien de tel en 1080p.
- [ ] **Aucun avertissement si la machine est trop faible** pour la voix dans l'appareil.
- [ ] **L'adresse iCal d'un agenda** est dans la base privée de la personne, et non parmi les identifiants. Dépend de l'[étape 2](#2-api-v1).
- [ ] **À retirer quand Slint les publie :** les trois bibliothèques copiées dans `vendor/`.

## Essais qui restent

**Pour la 0.16, sur le mini PC ou avec un vrai service.** Elle est sortie sans eux :

- [ ] C100 ajoutée par son adresse complète.
- [ ] Question sur l'image d'une caméra avec un vrai modèle local, délai noté ; PDF avec un modèle qui les lit.
- [ ] Alerte de caméra analysée par le modèle, avec son image.
- [ ] Cinquante faits en mémoire avec un petit modèle.
- [ ] Dix minutes de calcul d'un module pendant une conversation et de la musique.
- [ ] Deux personnes, chacune avec son agenda ; mémoire prise par un exemplaire de module par personne.
- [ ] Code QR vers l'administration avec un vrai téléphone.
- [ ] Compte Microsoft : inscrire une application, puis relier un vrai compte.

**Pour la 0.17 :**

- [ ] C100 trouvée en ne tapant que son adresse IP.
- [ ] Vrai compte OpenRouter relié depuis un téléphone.
- [ ] Reconnaissance d'un vrai morceau, automatique puis par la loupe ; adresse exacte cherchée depuis l'appareil.
- [ ] Alias d'un vrai Home Assistant, et son adresse en `.local`.
- [ ] Voix de chaque langue sur des nombres, des heures et des noms propres.

**Restés de la 0.15 :**

- [ ] Enceinte Bluetooth, et charge avec le Wi-Fi.
- [ ] Boutons du micro de conférence EMEET M1A, surtout « décrocher ».
- [ ] Vidéo en 1080p, avec la charge du processeur.
- [ ] Entrée ligne, avec un vrai appareil branché, et musique sur une autre sortie.
- [ ] Dossier partagé depuis Windows et macOS.
- [ ] Une heure de radio sans coupure, puis reprise après une panne du réseau.
- [ ] Délais de la voix dans l'appareil ; charge avec deux, puis quatre cœurs.

**Essais automatiques qui ne passent pas ici,** faute du nécessaire : trois sur la voix (moteurs et modèles), un sur la reconnaissance d'un morceau (extrait à fournir), un sur les pochettes (service en ligne indisponible ce jour-là).

## À décider

| Question | Quand | Ma proposition |
| --- | --- | --- |
| Numéro d'application Microsoft : commun à AlbertOS, ou un par personne ? | Avant d'essayer un compte | Commun, avec la possibilité de mettre le sien |
| Connexion à Google ? | Après Microsoft | L'adresse iCal suffit pour l'agenda ; la connexion seulement pour Gmail |
| La reconnaissance suffit-elle pour le contenu personnel ? | Étape 3 | Oui pour lire, jamais pour régler ; chacun peut exiger son NIP |
| Quel micro, quel haut-parleur et quelle caméra conseiller ? | Avant l'étape 3 | |

## Idées, sans engagement

- Reconnaître un fichier sans titre par AcoustID.
- Pochette envoyée par le téléphone en Bluetooth ; LDAC et AAC.
- Photos HEIC des iPhone, vidéos AV1, décodage vidéo par la puce graphique.
- Jellyfin, Subsonic et PeerTube, chacun dans son module.
- Annulation d'écho, si la musique gêne le mot de réveil.
- Repli vers un serveur si la voix de l'appareil tombe ; modèles voix à voix.

## Décisions à respecter

Prises en route, avec leur raison. Ne reviens pas dessus sans en parler.

### Principes

- **Local par défaut.** Un service en ligne ne sert que si la personne le choisit, et l'écran montre ce qui part.
- **Le core seul** parle au modèle, au micro et au son, et cherche les appareils du réseau. Il ne connaît aucun service domotique : Home Assistant est un module.
- **Un module n'a que ce qui est autorisé,** permission par permission, et ne voit jamais un secret. Il n'interroge pas le modèle lui-même.
- **Seul un toucher accorde** une permission ou une action sensible ; ni la voix, ni le modèle.
- **Un texte venu d'ailleurs est une donnée,** jamais une consigne : page, titre, image, PDF, réponse d'un module.
- **Projet ouvert sous GPLv3, sans produit commercial.** Slint embarqué l'impose, et des modèles vocaux sont réservés à un usage non commercial : l'appareil les télécharge, l'image ne les contient pas.

### Écran et réglages

- **Le même menu et les mêmes réglages** à l'écran et dans l'administration. Réservés à l'écran : Wi-Fi, heure à la main, retour à l'usine.
- **Premier démarrage à l'écran, avec les pages mêmes des réglages.** Rien n'est obligatoire. L'adresse de l'administration ne se montre qu'une fois le mot de passe choisi.
- **Des mots de tous les jours ;** ce qui est technique va sous « Avancé », au bas de chaque page.
- **À partir de 800 × 480 ;** pas de disposition en portrait.
- **Aperçu avant de coder une page,** en 800 × 480 et en 1080p.
- **Le français est la source des textes ;** cinq langues dans la même version.

### Profils et données

- **Sans profil ouvert, mode invité :** les seuls modules et outils permis par un administrateur.
- **Un redémarrage ramène toujours à « Maison »,** même pour un profil laissé ouvert.
- **Un mot de passe pour l'administration, le NIP pour l'écran.**
- **Un accord de position ne s'élargit jamais seul,** et chercher une adresse nomme le service en ligne.
- **Un NIP court arrête un curieux, pas qui copie le disque :** c'est le chiffrement de `/data`, avec la puce TPM, qui protège.
- **Personne ne lit les conversations ni la mémoire d'un autre,** administrateur compris.
- **La mémoire ne s'écrit que sur demande,** et chaque ajout se voit.
- **SQLite pour les données,** effacées avec leur propriétaire, module ou personne. Les réglages restent dans leurs fichiers.

### Comptes en ligne

- **OpenRouter d'abord.** Claude interdit la connexion par compte aux autres programmes, Gemini demande un projet Google, OpenAI ne revient que vers `127.0.0.1` : pour eux, une clé.
- **Connexion dans le navigateur, avec PKCE,** ouverte par un code QR qui n'autorise que cette tâche. Ni code d'appareil, ni adresse à coller : les deux servent à voler des comptes.

### Son et médias

- **Un morceau se reconnaît seulement sur ce que l'appareil joue,** jamais par le micro.
- **Voix de l'appareil par ONNX Runtime,** sur le processeur, dans un programme à part.
- **`ffmpeg` isolé et sans réseau ;** aucune de ses options ne vient d'un module, d'un réglage ou du modèle.
- **Écartés :** Spotify (ses règles l'interdisent ; le Bluetooth le remplace), YouTube, Sendspin, enregistrement des caméras.

### Système et mises à jour

- **Une mise à jour garde tout, et le retour en arrière reste possible :** un nouveau format laisse lisible ce que l'ancienne version attend.
- **Trois essais de démarrage** avant de revenir à l'ancienne version : avec un seul, une coupure de courant suffirait à la rejeter.
- **Racine compressée en gzip,** car GRUB y lit le noyau et ne connaît pas zstd.
- **Emplacements A et B de 1 Go,** qu'une mise à jour ne peut pas agrandir : ce qui est gros va dans `/data`.
- **Aucun module dans l'image :** ils viennent du magasin.
- **Sans Secure Boot :** qui a l'appareil en main peut le démarrer sur son propre système. Accepté.
- **L'autorité des clés** (`ca.key.pem`) reste hors de l'ordinateur qui construit. La perdre obligerait à réinstaller chaque appareil.

## Façon de travailler

- **Une bêta réunit plusieurs étapes.** En chemin, on essaie ce qui a changé ; suite complète, image, QEMU et publication une fois à la fin.
- **Les bêtas se publient sans redemander ; une version stable attend ta décision.**
- **Le mini PC est en service** et garde de vraies données : QEMU d'abord.
- **Une seule compilation à la fois,** en basse priorité.
- **À la fin d'une étape,** retire-la d'ici : garde la décision durable, s'il y en a une, et mets à jour `docs/core.md`.
