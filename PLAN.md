# Plan d'AlbertOS

28 décembre 2026 · **ordre des étapes proposé, à approuver**

Ce plan ne contient que ce qui reste à faire et les décisions à respecter. Comment marche ce qui existe : [docs/core.md](docs/core.md). Ce que chaque version a apporté : les nouveautés, sur le site. Les deux plans précédents, avec leurs mesures et le détail des étapes finies, restent dans Git : `git show v0.16.0-beta.2:PLAN.md` et `git show v0.16.0-beta.2:PLAN2.md`.

## Où en est le projet

| | Version | État |
| --- | --- | --- |
| Stable | 0.16.0 | Publiée le 28 décembre 2026. Sa bêta tournait sur le mini PC sans défaut majeur |
| Bêta | Aucune | La prochaine ouvre la 0.17 |
| API des modules | v1.beta3 | Sept modules publiés : Météo, Home Assistant, Google Maps, Caméras, Radios, Balados, Agenda |

**Sortie avant l'analyse de sécurité, sur ta décision :** elle passe donc en tête de la 0.17.

La 0.16.0 apporte les réglages complets à l'écran, les permissions et les identifiants, le magasin, les tâches longues, les pièces jointes, les profils, la mémoire et la recherche d'appareils.

## Ce qui reste

| Étape | Donne | Version |
| --- | --- | --- |
| [1. Analyse de sécurité](#1-analyse-de-sécurité) | Examen complet, puis corrections | 0.17 ; une faille grave se corrige tout de suite, en 0.16.x |
| [2. Modules et profils plus simples](#2-modules-et-profils-plus-simples) | Comprendre du premier coup à qui est un module, et garder son profil ouvert | 0.17 |
| [3. Recherche par adresse IP](#3-recherche-par-adresse-ip) | Trouver un appareil qui est sur un autre réseau, comme la C100 | 0.17 |
| [4. Position précise](#4-position-précise) | L'adresse complète de la maison, et quatre niveaux pour la partager | 0.17 |
| [5. API v1](#5-api-v1) | Un contrat qui ne casse plus les modules | À décider |
| [6. Reconnaissance](#6-reconnaissance) | Albert reconnaît qui parle, puis qui est devant l'écran | Plus tard |
| [7. Publication par la CI](#7-publication-par-la-ci) | Une étiquette Git suffit à construire une version | Plus tard |
| [8. Raspberry Pi](#8-raspberry-pi) | Une image de plus | En pause : pas de Pi pour l'essayer |

**Pourquoi cet ordre :** la 0.16.0 est déjà en ligne, donc l'analyse passe en premier. L'étape 2 est la demande la plus forte à l'usage. La recherche par adresse est un petit ajout, à examiner avec les mêmes questions que l'analyse.

## 1. Analyse de sécurité

Sur tout le projet, tel que publié dans la 0.16.0.

**Qui attaque :** invité devant l'écran, appareil du réseau, module malveillant, site ou flux piégé, texte piégé donné au modèle, membre curieux, voleur de l'appareil, serveur de mises à jour compromis.

| Partie | Questions |
| --- | --- |
| Modules | Sortir du bac à sable, joindre une adresse refusée, épuiser la mémoire, lire la base ou le dossier d'un autre |
| Identifiants | Faire sortir un secret par une requête, une redirection, une erreur, le journal ou un rapport ; se servir de l'identifiant d'un autre module ; détourner une connexion OAuth ou la page de retour du site |
| Profils | Passer de membre à administrateur, lire les données d'un autre, deviner un NIP, sortir du mode invité ; accorder une permission depuis une notification sans NIP |
| Assistant | Consigne cachée dans une page, un titre, une image, un PDF ou la réponse d'un module ; action sans accord ; faux fait écrit dans la mémoire |
| Recherche d'appareils | Appareil qui se fait passer pour un autre ; module qui en voit plus que le choix ; recherche par adresse servant à sonder un réseau |
| Administration | Code QR photographié, réutilisé ou élargi à une autre tâche ; session volée ; requête forgée depuis un autre site ; route sans contrôle de rôle |
| Fichiers et flux | `ffmpeg`, PDF, images, sous-titres, listes HLS |
| Système | Demandes à `albertos-system`, droits des services, pare-feu, Samba, Bluetooth, SSH, USB |
| Mises à jour et magasin | Signature, retour forcé à une ancienne version, `modules.json` modifié en route |
| Dépendances | Failles connues, licences, bibliothèques embarquées dans `vendor/` |

**Moyens :**

- relecture du code par des agents séparés, un par partie, puis contre-vérification de chaque découverte ;
- `cargo audit` et contrôle des paquets de Buildroot ;
- données au hasard envoyées à tout ce qui lit de l'extérieur ;
- un module d'essai hostile, gardé ensuite dans les tests ;
- attaques réelles contre une image dans QEMU, **jamais contre le mini PC en service.**

**Résultat :** un rapport avec, pour chaque découverte, la gravité, la preuve, la correction et un test qui l'empêche de revenir. **Il ne va pas dans le dépôt public avant les corrections.**

**Fini quand :** rien de critique ni d'élevé ne reste ouvert ; le reste est corrigé ou accepté par écrit, avec sa raison.

## 2. Modules et profils plus simples

**Le constat, à l'usage de la 0.16 :** les modules par profil sont confus. Le même module paraît deux fois, « Agenda » et « Agenda, le tien », l'un pour l'autoriser et l'autre pour s'en servir. Il faut d'abord créer un profil, puis trouver « M'en servir ».

**Demandé le 28 décembre 2026 :** tout revoir pour simplifier, à l'écran comme dans l'administration, et pouvoir laisser son profil affiché tout le temps.

**Proposé, à approuver sur un aperçu avant de coder :**

- **Une seule entrée par module.** Sa page montre d'abord mes réglages, puis, pour un administrateur, ce qui vaut pour toute la maison.
- **Un module personnel dit ce qu'il lui faut :** sans profil, « Crée ton profil pour t'en servir », avec le bouton qui y mène, au lieu d'une page sans réglage.
- **L'installer, c'est s'en servir :** pour la personne qui l'installe, sans interrupteur de plus à trouver.
- **« Qui s'en sert » en une phrase :** toute la maison, certaines personnes, ou chacun le sien ; le détail est derrière.
- **Les mêmes mots** à l'écran, dans l'administration et dans le guide.
- **« Fermer le profil : jamais ».** Aujourd'hui, il se ferme après 1 à 30 minutes sans geste. L'écran avertit que toute personne devant lui verra alors tes pages, tes rappels et tes conversations. L'administration et les actions sensibles demandent toujours le NIP. Décidé le 30 décembre 2026 : un redémarrage ramène toujours à « Maison ».

**Pour une personne qui n'est pas technique,** demandé le 30 décembre 2026. Proposé, à approuver sur l'aperçu :

- **Un accueil dans l'administration** à la place d'une liste de 28 pages : ce qui demande une action, puis six grandes entrées, Albert, Applications, Famille, Écran et son, Maison, Appareil.
- **Des mots de tous les jours :** « Applications » pour Modules, « Intelligence » pour Modèle, « Comptes » pour Identifiants. Ni API, ni protocole, ni port hors d'« Avancé ».
- **Installer en un seul écran :** ce que l'application fait, qui s'en sert, ce qu'elle demande, un bouton. Puis ce qu'il lui manque, comme l'adresse d'un agenda.
- **Un seul choix pour toute la voix :** dans l'appareil, sur un serveur de la maison, ou éteinte. Le détail des trois parties passe dans « Avancé ».
- **L'intelligence se choisit parmi ce qui est trouvé** sur le réseau, ou un service en ligne avec sa clé.
- **Une panne dit quoi faire,** avec le bouton qui répare, au lieu de « En panne » seul.
- **« Avancé » replié au bas de chaque page,** jamais un mode à part : rien ne disparaît, et la recherche trouve tout.

**Premier démarrage,** demandé le 30 décembre 2026. Décidé : tout se fait à l'écran, sans parcours à part sur le téléphone.

- **Huit étapes, avec les pages mêmes des réglages** et leur mise à l'échelle : langue, réseau, toi, maison, intelligence, voix, applications, finaliser.
- **L'adresse de l'administration ne se montre qu'après le choix du mot de passe,** à la dernière étape.
- **Rien n'est obligatoire :** chacune peut se passer ; ce qui manque reste dans « À faire ».
- **Un câble branché suffit :** l'étape du réseau ne montre plus le Wi-Fi, seulement que l'appareil est relié, et « Continuer ».
- **Le haut-parleur et le micro ont chacun leur consigne** et leur résultat, dans leur partie.
- **Le téléphone n'est qu'une aide :** un code QR à côté d'un champ long, la connexion à OpenRouter, et l'adresse de l'administration à la fin.
- **Aucun code à retenir :** le code d'administration ne se demande plus pendant le premier démarrage. Il reste dans Accès.

**Voix prête pour chaque langue,** demandé le 30 décembre 2026 :

- **Un bouton « Dans l'appareil »** installe et choisit l'écoute (Fluid Speech Pro, 800 Mo, commun aux cinq langues), la voix de la langue (Siwis, Alba, Davefx, Paola, Faber, 63 Mo) et le réveil « Hey Jarvis ». Changer de langue change déjà la voix.
- **Vérifié le 30 décembre 2026 :** dans les cinq langues, la voix proposée parle et l'écoute la comprend sans faute, sur une phrase chacune (`chaque_langue`, dans `crates/local/tests/moteurs.rs`).
- **À mesurer avant de les garder :** ces voix sont les premières de la liste, pas les meilleures prouvées. Pour chaque langue, faire écouter deux ou trois voix sur les mêmes phrases, avec nombres, heures et noms propres ; mesurer les erreurs de l'écoute et le délai sur le mini PC. Tu choisis à l'oreille.
- **Une machine trop faible** se voit offrir le serveur, au lieu d'une voix lente.

**Relier une intelligence sans clé,** vérifié dans les documents officiels le 30 décembre 2026 :

| Service | Connexion par compte | Décision proposée |
| --- | --- | --- |
| OpenRouter | Oui, OAuth avec PKCE, plafond de dépense proposé | Le premier choix : un compte ouvre Claude, GPT et Gemini. À vérifier : la page de retour du site est-elle acceptée |
| OpenAI | Oui pour un programme libre et local, sur le forfait ChatGPT, encore en essai. Le retour se fait seulement vers `127.0.0.1` | Impossible depuis un téléphone sans coller une adresse, ce qu'on refuse. Possible quand AlbertOS tourne sur un ordinateur. À reprendre si OpenAI accepte une page HTTPS |
| Claude | Interdit aux autres programmes | Clé, collée depuis le téléphone |
| Gemini | Demande un projet Google Cloud, et l'API n'est pas offerte pour un usage grand public | Clé, collée depuis le téléphone |

**Ajouté le 30 décembre 2026 :**

- **Un mot de passe pour l'administration, à la place du NIP.** Aujourd'hui, le même NIP ouvre le profil à l'écran et l'administration dans un navigateur, d'où les 6 chiffres exigés d'un administrateur. Décidé : un administrateur entre dans le navigateur avec un vrai mot de passe, et son NIP à l'écran revient à 4 chiffres comme pour tous. À trancher : ce que demandent les réglages de l'appareil à l'écran, et comment entre un membre. Un administrateur d'avant garde son NIP jusqu'à ce qu'il choisisse un mot de passe.
- **Le NIP ne montre que les points tapés.** L'écran en dessine 4 vides d'avance (`profile.slint`), même quand il en faut 6 : on croit avoir fini. Les points paraissent un à un, et le nombre demandé est écrit au-dessus.

**Fini quand :** une personne qui n'a jamais vu AlbertOS installe Agenda et y met son calendrier sans aide, à l'écran comme dans l'administration ; un profil laissé ouvert l'est encore le lendemain, sauf si l'appareil a redémarré.

## 3. Recherche par adresse IP

La recherche pose sa question à tout le réseau local, et cette question ne passe pas d'un réseau (VLAN) à l'autre. Une caméra isolée sur le sien n'apparaît donc pas. Elle répond pourtant quand on l'interroge directement : essayé avec la C100, qui donne son nom et son adresse complète.

- **Un champ « Adresse IP »** dans la page de recherche, sous la liste des appareils trouvés, à l'écran et dans l'administration.
- **On tape l'adresse seule,** par exemple `192.168.1.20`. AlbertOS trouve le port et le chemin, puis montre l'appareil comme les autres ; le choisir remplit le champ.
- **Une seule adresse à la fois.** Jamais une plage, jamais de balayage d'un autre réseau.
- **Adresses de la maison seulement :** ni Internet, ni l'appareil lui-même.
- **Caméras :** la question ONVIF (WS-Discovery) part droit à l'adresse, port 3702.
- **Home Assistant et les autres services :** à vérifier en l'écrivant. Le mDNS ignore souvent une question venue d'un autre réseau. Sinon, essayer le port habituel du service.
- **Pas de réponse :** l'écran dit les deux causes possibles, l'adresse ou le routeur qui bloque entre les deux réseaux. L'adresse complète se tape toujours à la main.
- **Les modules ne changent pas :** ils ne reçoivent toujours que l'appareil choisi.

**Fini quand :** la C100 s'ajoute depuis le mini PC en ne tapant que son adresse IP, à l'écran comme dans l'administration ; une adresse publique est refusée ; une adresse muette donne une phrase claire en quelques secondes.

## 4. Position précise

**Demandé le 28 décembre 2026.** Aujourd'hui, Maison > Position prend une ville ou des coordonnées, et un module en reçoit la position exacte, à une dizaine de kilomètres près, ou rien.

- **L'adresse complète** de la maison : numéro, rue, ville, code postal et pays. Elle reste sur l'appareil.
- **Quatre niveaux, au choix pour chaque module :**

| Niveau | Le module reçoit |
| --- | --- |
| Exacte | L'adresse et les coordonnées |
| Ville | Le nom de la ville et le pays, avec le centre de la ville |
| À 10 km | Des coordonnées arrondies et le pays, sans nom de ville |
| Non | Rien ; il demande lui-même une ville |

- **Un module demande un niveau, la personne peut en accorder un plus bas.** La page Permissions dit ce qu'il reçoit vraiment, avec un exemple.
- **Un accord déjà donné ne s'élargit jamais seul :** « approximative » devient « À 10 km ».
- **Le contrat des modules change :** à grouper avec les autres changements de la 0.17, pour ne recompiler les modules qu'une fois.
- **À trancher :** trouver les coordonnées d'une adresse demande un service en ligne, qui apprend alors où est la maison. Open-Meteo, utilisé pour les villes, ne connaît pas les rues. Proposé : seulement quand la personne touche « Chercher », en nommant le service, et la saisie à la main reste possible.

**Fini quand :** Google Maps part de l'adresse exacte, Météo se contente de la ville, et un module d'essai ne reçoit jamais plus que le niveau accordé.

## 5. API v1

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

## 6. Reconnaissance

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

## 7. Publication par la CI

Une étiquette Git construit, signe et prépare une version. La CI doit réunir les trois dépôts côte à côte, et une construction complète est lourde : un ordinateur à soi, avec son cache, conviendrait mieux. **À décider d'abord :** où garder la clé de signature.

## 8. Raspberry Pi

En pause, faute de Pi 4 ou 5. Le démarrage passerait par `tryboot`, avec RAUC ; le firmware ne compte pas les essais, d'où le besoin d'une surveillance au démarrage. À mesurer : le dessin de l'écran et du visage, et la voix.

## Demandes de la 0.17

Relevées à l'usage. Les profils et le NIP sont à l'[étape 2](#2-modules-et-profils-plus-simples).

- [ ] **Home Assistant : scripts et scènes, même sans pièce.** Les scripts manquent parce que « Entités commandables » contient au départ `light.*, scene.*, fan.*`, sans `script.*`. Ce qui n'a pas de pièce est dans la dernière carte, « Autres », que les limites de 40 entités et de 24 blocs peuvent couper. À faire : ajouter `script.*`, aussi pour qui a gardé la valeur de départ, et une carte « Scènes et scripts » placée en tête. Lancer un script demande toujours l'accord à l'écran, sauf réglage contraire.
- [ ] **Balados et livres audio : une icône « écouté » dans la liste.** L'appareil retient où l'on s'est arrêté, mais l'oublie à la fin : rien ne distingue un épisode fini d'un épisode jamais ouvert. À faire : garder « terminé » dans la base, et montrer « commencé » ou « écouté » sur la ligne.
- [ ] **Une loupe pour reconnaître le morceau.** Shazam n'écoute que tout seul, et seulement si le réglage est allumé. À faire : un bouton dans le lecteur, qui lance une seule recherche sur ce qui joue et dit le résultat ou l'échec. Le premier toucher nomme le service et demande l'accord. Décidé : seulement ce que l'appareil joue, jamais le micro.

## Demandes de la version suivante

- [ ] **Assombrir l'écran pendant « Ne pas déranger », au lieu de seulement le couper.** Un moniteur HDMI tactile s'éteint quand le signal vidéo s'arrête. À faire : un choix entre « Assombrir » et « Éteindre ». Assombri, l'écran garde son signal ; un rétroéclairage ou un moniteur DDC/CI baisse au plus bas, et un voile presque noir est dessiné par-dessus, seul moyen pour un moniteur qui ne se règle pas. Le premier toucher rallume sans rien actionner. À vérifier sur le vrai moniteur : s'il répond encore au toucher une fois le signal coupé, et la lueur qui reste la nuit.
- [ ] **Couper l'écoute pendant « Ne pas déranger ».** Une option à côté de l'écran, dans la même page, éteinte au départ : le micro ne guette plus le mot de réveil, et l'écran le montre. « Parler » marche toujours au toucher. L'écoute reprend seule à la fin de la période.

## Petits défauts

- [ ] **« Ouvrir un profil pour voir plus » est coupé** dans le menu des réglages (0.17) : le texte est plus long que la colonne, large de 280 pixels. À vérifier dans les cinq langues.
- [ ] **Réglages > Son : le résultat de l'essai du haut-parleur** (« Tu devrais entendre un son », « rien entendu ») s'affiche dans la partie Micro (0.17). Chaque essai doit parler dans sa partie.
- [ ] **Points des touches du clavier absents sur un petit écran** (800 × 480, 720p) : le rendu de Slint jette les traits de moins de 0,01 pixel. Rien de tel en 1080p.
- [ ] **Aucun avertissement si la machine est trop faible** pour la voix dans l'appareil.
- [ ] **L'adresse iCal d'un agenda** est dans la base privée de la personne, et non parmi les identifiants. Dépend de l'[étape 5](#5-api-v1).
- [ ] **À retirer quand Slint les publie :** les trois bibliothèques copiées dans `vendor/`.

## Essais qui restent

**Pour la 0.16, sur le mini PC ou avec un vrai service.** Elle est sortie sans eux :

- [ ] C100 ajoutée par son adresse complète, puis par l'[étape 3](#3-recherche-par-adresse-ip).
- [ ] Question sur l'image d'une caméra avec un vrai modèle local, délai noté ; PDF avec un modèle qui les lit.
- [ ] Alerte de caméra analysée par le modèle, avec son image.
- [ ] Cinquante faits en mémoire avec un petit modèle.
- [ ] Dix minutes de calcul d'un module pendant une conversation et de la musique.
- [ ] Deux personnes, chacune avec son agenda ; mémoire prise par un exemplaire de module par personne.
- [ ] Code QR vers l'administration avec un vrai téléphone.
- [ ] Compte Microsoft : inscrire une application, puis relier un vrai compte.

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
| La reconnaissance suffit-elle pour le contenu personnel ? | Étape 6 | Oui pour lire, jamais pour régler ; chacun peut exiger son NIP |
| Quel micro, quel haut-parleur et quelle caméra conseiller ? | Avant l'étape 6 | |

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
- **À partir de 800 × 480 ;** pas de disposition en portrait.
- **Aperçu avant de coder une page,** en 800 × 480 et en 1080p.
- **Le français est la source des textes ;** cinq langues dans la même version.

### Profils et données

- **Sans profil ouvert, mode invité :** les seuls modules et outils permis par un administrateur.
- **Un NIP court arrête un curieux, pas qui copie le disque :** c'est le chiffrement de `/data`, avec la puce TPM, qui protège.
- **Personne ne lit les conversations ni la mémoire d'un autre,** administrateur compris.
- **La mémoire ne s'écrit que sur demande,** et chaque ajout se voit.
- **SQLite pour les données,** effacées avec leur propriétaire, module ou personne. Les réglages restent dans leurs fichiers.

### Comptes en ligne

- **Connexion dans le navigateur, avec PKCE,** ouverte par un code QR qui n'autorise que cette tâche. Ni code d'appareil, ni adresse à coller : les deux servent à voler des comptes.

### Son et médias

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
