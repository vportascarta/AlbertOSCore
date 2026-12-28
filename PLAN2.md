# Plan 2 : réglages, permissions, magasin et profils

28 décembre 2026 · **proposition à approuver**

Ce plan part de la 0.15.0 et couvre la suite. [PLAN.md](PLAN.md) reste la référence pour ce qui existe déjà : décisions prises, image, mises à jour, voix, média. Ses étapes 15, 16 et 18.12 sont reprises et remplacées ici.

## En bref

| Étape | Version | Donne |
| --- | --- | --- |
| [1. Réglages](#1-réglages) | 0.16 | Menu en sections, plus de place, tout se règle à l'écran, administration élargie |
| [2. Permissions et identifiants](#2-permissions-et-identifiants) | 0.17 | API v1.beta3, permissions à la Android, position de la maison, coffre des mots de passe |
| [3. Magasin](#3-magasin) | 0.18 | Le menu Modules devient un magasin, avec une page par module |
| [4. Tâches longues](#4-tâches-longues) | 0.19 | Travail en arrière-plan, visible et annulable |
| [5. Pièces jointes](#5-pièces-jointes) | 0.20 | Images, documents et sons donnés au modèle, selon ce qu'il sait lire |
| [6. Profils](#6-profils) | 0.21 | Personnes, NIP, modules et identifiants de chacun |
| [7. Analyse de sécurité](#7-analyse-de-sécurité) | 0.22 | Examen complet, puis corrections |

**Pourquoi cet ordre :**

- **Les réglages d'abord :** chaque étape suivante ajoute des pages à l'écran. Il leur faut leur place dès le départ.
- **Les permissions avant le magasin :** la page d'un module montre surtout ce qu'il demande.
- **Les profils après les identifiants :** le coffre distingue dès le début « maison » et « personne ». Les profils n'ont alors qu'à s'en servir.
- **La sécurité à la fin, comme demandé, mais préparée avant :** les étapes 2 et 6 commencent chacune par une courte liste des attaques à empêcher. Un coffre mal conçu coûterait cher à refaire après l'analyse.

L'étape 5 ne dépend que de la 1 : elle peut être avancée.

## Ce qui existe déjà

Vérifié dans le code le 28 décembre 2026.

| Sujet | Aujourd'hui | Ce qui manque |
| --- | --- | --- |
| Réglages à l'écran | 14 pages dans une seule liste, sans section | Assistant, services de voix, réglages et outils des modules, dossier partagé, SSH, journal : dans l'administration seulement |
| Taille | En 1080p, tout est agrandi 1,5 fois : il reste 1280 × 720 | Une taille propre aux réglages |
| Largeur de l'administration | La colonne s'arrête à 46 rem (736 px), 76 rem pour Conversations, Journal et Matériel : une grande part d'un écran 4K reste vide | Une page qui suit la largeur de l'écran |
| Permissions | Adresses, base, canaux, ouverture de médias, déclarés chacun à sa façon ; accord donné en bloc | Une liste unique, avec un choix par permission |
| Position | Chaque module la demande : ville pour Météo, adresse pour Google Maps, pays pour Radios | Un réglage commun |
| Mots de passe | En clair dans `config.toml` et dans le `settings.toml` de chaque module, lisibles du seul programme ; `/data` est chiffré s'il y a une puce TPM. Le module reçoit le sien en clair | Un coffre, et des modules qui ne voient plus le secret |
| Images pour le modèle | L'API a un champ `images`, mais le programme ne le lit pas. `Message` ne porte que du texte | Toute la chaîne |
| Arrière-plan | Les analyses de notifications et les tâches programmées passent une à une, 5 minutes au plus, sans rien à l'écran. Un appel de module dure 30 secondes au plus | Suivi, annulation, calculs longs |
| Magasin | Dans l'administration ; à l'écran, on ne peut que mettre à jour et accepter une version | Installer depuis l'écran, page par module |

## 1. Réglages

### Mon avis sur la place

Oui, tout doit pouvoir se régler à l'écran. Réduire le zoom aide, mais ne suffit pas : sur un écran de 800 × 480, il est déjà au minimum. Trois changements ensemble règlent le problème :

1. **Une taille propre aux réglages.** On les lit de près, le doigt sur l'écran, alors que la page de repos se lit de loin.

   | Écran | Page de repos | Réglages, au départ | Place gagnée |
   | --- | --- | --- | --- |
   | 800 × 480 | 100 % | 100 % | Aucune |
   | 1280 × 720 | 100 % | 100 % | Aucune |
   | 1920 × 1080 | 150 % | 125 % | 44 % de surface en plus |
   | 3840 × 2160 | 200 % | 150 % | 78 % de surface en plus |

   Un choix à part, dans Affichage, permet de descendre jusqu'à 100 %. Les réglages occupent déjà tout l'écran : changer de taille en y entrant ne touche pas aux widgets. À vérifier : la disposition des colonnes ne doit pas être réenregistrée au passage.

2. **Deux niveaux sur un petit écran.** Le menu et la page côte à côte ne laissent qu'environ 480 px à la page. Sous 1000 px de large, le menu prend tout l'écran, puis la page le remplace, avec « Retour ».

3. **L'essentiel d'abord.** Chaque page montre ses quelques réglages courants ; le reste est sous « Avancé », replié.

**Une limite :** taper une clé de 100 caractères au doigt reste pénible, quelle que soit la place. À côté de chaque champ long, un code QR ouvre ce même champ sur le téléphone, dans l'administration.

### Menu

Les mêmes sections, dans le même ordre, à l'écran et dans l'administration :

| Section | Pages |
| --- | --- |
| **Assistant** | Modèle et repli, Consignes, Conversation, Voix et mot de réveil |
| **Écran** | Pages et widgets, Thèmes, Affichage, Langue |
| **Son et médias** | Son, Bluetooth, Dossier partagé, Pochettes en ligne |
| **Modules** | [Magasin](#3-magasin), Installés, Permissions, Identifiants |
| **Activité** | Notifications, Rappels et tâches, En cours, Conversations, Journal |
| **Maison** | Personnes (étape 6), Position, Date et heure |
| **Appareil** | Nom et réseau, Mises à jour, Matériel, Accès (administration, SSH), À propos |

- **Recherche :** un champ en haut du menu trouve un réglage par son nom.
- **Ce qui ne s'applique pas ne s'affiche pas,** comme aujourd'hui en mode application.
- **Rien ne disparaît :** un tableau de correspondance entre l'ancien et le nouveau menu sert de contrôle, puis de mise à jour du guide.

### Largeur de l'administration

Sur un écran 4K, la page n'occupe qu'une colonne étroite au milieu. Étirer cette colonne donnerait des champs et des lignes de texte interminables : la place sert plutôt à montrer plus de choses à la fois.

| Page | Sur un grand écran |
| --- | --- |
| Réglages | Les groupes se rangent en deux, puis trois colonnes ; un champ garde une largeur lisible |
| Magasin | Une grille de modules, puis la page du module à côté de la liste |
| Conversations | Liste et conversation côte à côte, sur toute la largeur |
| Journal, Matériel | Toute la largeur, pour ne plus couper les lignes |

- **Le nombre de colonnes suit la place réelle,** pas la taille de l'écran : une fenêtre étroite ou un zoom du navigateur donnent toujours une page correcte.
- **L'ordre reste le même** au clavier et pour un lecteur d'écran, quel que soit le nombre de colonnes.
- **À contrôler** sur téléphone, en 1080p et en 4K.

Ce changement ne dépend de rien d'autre : il peut sortir en premier.

### Une seule description des réglages

L'écran et l'administration décrivent aujourd'hui les mêmes réglages chacun de leur côté. Les compléter à la main doublerait le travail, puis les écarts.

- **Dans le core,** chaque réglage simple est décrit une fois : nom, sorte, choix possibles, section, courant ou avancé, qui peut le changer.
- **Deux dessins :** Slint à l'écran, Web Awesome dans l'administration. Les réglages des modules, déjà décrits dans `describe`, passent par le même dessin.
- **Pages dessinées à la main** quand il le faut : Wi-Fi, Bluetooth, disposition des widgets, choix des modèles vocaux.
- **Un test** refuse un réglage de la configuration absent d'un des deux côtés, sauf une courte liste d'exceptions écrites.

**Réservé à l'écran,** comme aujourd'hui : Wi-Fi, heure à la main, retour à l'usine.

**Ordre de travail :** largeur de l'administration, description commune, menu et sections, taille, puis les pages manquantes, l'assistant en premier et les listes des modules en dernier.

**Fini quand :** un appareil neuf se règle en entier sans ouvrir l'administration, en 800 × 480 comme en 1080p ; l'administration remplit un écran 4K ; un aperçu de chaque page est approuvé avant d'écrire la suite.

## 2. Permissions et identifiants

Cette étape change l'API des modules. **Le contrat est dessiné en entier ici, en une seule nouvelle version, v1.beta3,** tâches longues et profils compris : les modules ne sont à recompiler qu'une fois. Ce qui n'est pas encore écrit répond « non » à `context.supports`.

### Permissions

Un module déclare tout ce qu'il demande au même endroit, avec une raison dans chaque langue :

```json
"permissions": [
  { "name": "http", "hosts": ["api.open-meteo.com"], "why": "Prévisions" },
  { "name": "location", "level": "approximate", "why": "Prévisions chez toi" },
  { "name": "notifications", "optional": true, "why": "Alertes de tempête" }
]
```

| Permission | Donne | Sans elle |
| --- | --- | --- |
| `database` | Une base SQLite, à lui seul (existe) | Rien n'est gardé |
| `files` | Un dossier à lui seul, avec une place limitée (nouveau) | Idem |
| `http`, `websocket` | Les adresses nommées, et elles seules (existe) | L'appel est refusé |
| `media` | Ouvrir un média, être une source de la page Média (existe) | Idem |
| `notifications` | Ses canaux, réglables un à un (existe) | Rien ne s'affiche |
| `location` | La position, approximative ou exacte (nouveau) | La personne saisit une ville dans le module |
| `credentials` | Créer, utiliser et supprimer ses identifiants (nouveau) | Pas de connexion à un compte |
| `background` | Des [tâches longues](#4-tâches-longues) (nouveau) | 30 secondes par appel |

- **Demandée à l'installation** si le module ne peut rien faire sans elle ; **au premier besoin** si elle est facultative, avec une carte à l'écran.
- **Un choix par permission :** permise ou refusée, modifiable à tout moment. Une permission nécessaire refusée arrête le module et le dit.
- **Un refus est une réponse normale :** le module reçoit l'erreur `denied`, jamais un plantage. `context.granted(nom)` lui permet de s'adapter avant.
- **Jamais accordée à la voix ni par le modèle,** comme pour les actions sensibles : il faut un toucher.
- **Une mise à jour qui demande plus** attend un accord sur la seule différence, même signée.
- **Page Permissions :** dans les deux sens, par module et par permission (« qui connaît ma position ? »), avec la date du dernier usage.
- **Stockage :** sur la page du module, la place prise par la base et par le dossier, et un bouton pour effacer.

**Appareil en service :** les accords déjà donnés deviennent des permissions accordées. Rien n'est redemandé, sauf ce qui est nouveau.

### Position de la maison

- **Un réglage global,** dans Maison > Position : adresse ou ville, coordonnées, pays. Saisi à la main, jamais deviné par l'adresse IP.
- **Deux niveaux :** approximatif, arrondi à une dizaine de kilomètres, ou exact. La personne peut accorder moins que ce que le module demande.
- **Une exception par module** reste possible, par exemple la météo d'une autre ville.
- **Premiers utilisateurs :** Météo (approximatif), Google Maps (exact), Radios (pays seulement). Leur réglage actuel est gardé comme exception, pour ne rien changer sans le dire.
- **À trancher en l'écrivant :** trouver des coordonnées depuis une adresse demande un service en ligne. À défaut, on les saisit, ou on choisit une ville dans une liste.

### Identifiants

Un coffre dans le core, pour les clés d'API, les jetons et les comptes avec mot de passe. Il sert aussi au core : modèles, voix, dossier partagé.

**Le principe : un module utilise un identifiant sans jamais le voir.**

1. Le module demande un identifiant : nom, sorte, adresses où il servira, raison.
2. AlbertOS affiche le formulaire. La personne saisit, ou choisit un identifiant qu'elle a déjà.
3. Le module reçoit un jeton de remplacement, sans valeur hors de l'appareil.
4. Il le place où il veut dans sa requête. AlbertOS y met le vrai secret au moment d'envoyer, et **seulement vers les adresses liées à cet identifiant.**

```wit
interface credentials {
  enum kind { api-key, token, login }
  /// Demande un identifiant à la personne, ou rend celui qui existe déjà.
  request: func(name: string, kind: kind) -> result<handle, error>;
  /// Texte à placer dans une requête ; remplacé par le secret à l'envoi.
  marker: func(credential: handle, part: part) -> string;
  /// Empreinte calculée par AlbertOS, pour les services qui n'acceptent pas le secret tel quel.
  digest: func(credential: handle, algorithm: algorithm, before: list<u8>, after: list<u8>) -> result<list<u8>, error>;
  remove: func(credential: handle) -> result<_, error>;
}
```

Une esquisse : elle doit d'abord passer l'épreuve des trois modules actuels, chacun avec une façon différente de se connecter.

| Module | Où va le secret | Moyen |
| --- | --- | --- |
| Google Maps | Un en-tête, et l'adresse d'une image | `marker` |
| Home Assistant | Un message WebSocket, en JSON | `marker` |
| Caméras | Un calcul ONVIF, et l'adresse du flux RTSP | `digest` et `marker` |

- **Portée :** maison, ou une personne (étape 6). Le module ne sait que « il y en a un », pas à qui il est.
- **Partagé entre modules :** seulement si la personne choisit elle-même un identifiant existant, et vers les mêmes adresses.
- **Désinstaller un module efface ses identifiants.** Un identifiant partagé reste tant qu'un autre s'en sert. L'écran dit lesquels partent.
- **Changer d'adresse efface le lien :** le secret est redemandé, comme aujourd'hui.
- **Page Identifiants :** nom, sorte, qui s'en sert, dernier usage ; remplacer ou supprimer, jamais relire.
- **Masqués** dans le journal, les erreurs et les réponses que le module reçoit.

**Rangement :** un fichier à part, chiffré, dont la clé est protégée par la puce TPM s'il y en a une. Cela protège une copie du fichier ou un rapport envoyé par erreur. Sans puce, la clé est sur le même disque : l'écran doit le dire. Rien ne protège contre quelqu'un qui a les droits root.

**Retour à la version précédente :** elle ne connaît pas le coffre. Les secrets sont donc copiés, puis effacés des anciens fichiers seulement une version plus tard. L'écart est annoncé dans les nouveautés.

**Ordre de travail :** attaques à empêcher, contrat complet, permissions, position, coffre, puis les six modules et les exemples.

**Fini quand :** les six modules marchent en v1.beta3 ; un module d'essai malveillant n'obtient ni secret, ni position, ni adresse refusés ; la mise à jour du mini PC garde ses modules connectés, et le retour en arrière aussi.

## 3. Magasin

Le menu Modules s'ouvre sur le magasin.

- **Liste :** icône, nom, une phrase, et l'état : « Installer », « Mettre à jour », « Installé ». En haut, ce qui attend un accord ou une mise à jour. Recherche et catégories.
- **Toucher un module ouvre sa page.**

| Partie | Contenu |
| --- | --- |
| En tête | Icône, nom, auteur, signé ou non, version, taille, bouton principal |
| Présentation | Description, images de ses widgets, mode d'emploi |
| Ce qu'il demande | Chaque permission, avec sa raison et son avertissement |
| Nouveautés | Les dernières versions |
| Une fois installé | Réglages, permissions, identifiants, outils, notifications, place prise, arrêter, désinstaller |

- **La même page avant et après l'installation :** plus besoin de chercher où un module se règle.
- **Installer :** toucher, lire les permissions, accepter, remplir les réglages exigés, terminé. L'empreinte et la signature sont contrôlées comme aujourd'hui.
- **Désinstaller** dit ce qui part : réglages, base, dossier, identifiants, favoris, widgets.
- **Fichier `.wasm` ajouté à la main :** toujours possible, depuis l'administration, avec « non signé » bien visible.
- **Sans Internet :** les modules installés restent réglables.
- **Le même magasin dans l'administration et sur le site,** avec le même contenu.

**Dans les autres dépôts :** `modules.json` reçoit catégorie, icône, images et permissions. Les appareils plus anciens lisent encore ce fichier : on ajoute des champs, sans en retirer. Les images d'un module se font avec le banc d'essai, qui sait déjà dessiner ses widgets.

**Fini quand :** on installe, règle, met à jour et retire un module sans quitter l'écran, en 800 × 480 comme en 1080p.

## 4. Tâches longues

**Une partie du core, pas un module.** Tu parlais d'un module pour les tâches en cours. Il devrait voir et arrêter le travail de tous les autres, ce que l'isolation interdit justement. Le core s'en charge donc, et les modules demandent la permission `background`.

**À l'écran :**

- **Une pastille** sous l'heure, avec les minuteurs, dès qu'une tâche dure plus de quelques secondes.
- **Une page Activité > En cours :** qui travaille, sur quoi, depuis quand, avancement s'il est connu, et « Arrêter ». Dessous, les dernières finies ou en échec.
- **Un widget** « En cours », facultatif.
- **À la voix :** « qu'est-ce que tu fais ? », « arrête l'analyse ».

**Ce qui y passe :**

| Travail | Aujourd'hui | Ensuite |
| --- | --- | --- |
| Analyse d'une notification par le modèle | Une à une, invisible | Visible, annulable |
| Tâche programmée | Idem | Idem |
| Calcul d'un module | 30 secondes au plus | Des minutes, avec la permission |
| Téléchargement d'un modèle vocal, index du dossier partagé | Chacun son affichage | Au même endroit |

**Pour un module :**

- **`tasks.start(nom, arguments)`** lance le travail dans un second exemplaire du module, avec sa propre mémoire. Un module ne traite qu'un appel à la fois : sans cela, ses widgets seraient bloqués.
- **Il dit où il en est** et regarde s'il doit s'arrêter. Sans réponse après quelques secondes, il est arrêté de force.
- **Limites :** une tâche à la fois par module, durée maximale affichée et réglable, basse priorité. La voix et l'écran passent toujours avant.
- **Après un redémarrage,** une tâche interrompue est marquée ainsi. Le module décide de la relancer ; rien ne repart en boucle.

**Pour le modèle :** une seule file, où une demande parlée passe devant. À mesurer : couper une analyse en cours quand quelqu'un parle, puis la reprendre au début. Avec un modèle local, les deux se disputent la même carte.

**Fini quand :** un calcul de dix minutes tourne sans gêner une conversation ni la musique, se voit, et s'arrête d'un toucher.

## 5. Pièces jointes

Reprend la 18.12 de [PLAN.md](PLAN.md) et l'élargit : la personne peut aussi joindre quelque chose elle-même.

### Ce que sait lire le modèle

Demandé au service quand il le dit, sinon réglé à la main. Jamais supposé d'après le nom.

| Service | Comment le savoir | À vérifier en l'écrivant |
| --- | --- | --- |
| Ollama | Ses fiches de modèle annoncent la vision | Images seulement, ou plus |
| OpenRouter | Sa liste de modèles donne les entrées acceptées | Le format des documents |
| Claude | Documentation, puis fiche du modèle | Images et PDF, tailles permises |
| OpenAI, Gemini en mode compatible | Réglage à la main, avec un essai | Ce qui passe vraiment par le mode compatible |

La page Assistant > Modèle montre le résultat : texte, images, documents, son. Un bouton l'essaie avec un fichier connu.

### Ce que reçoit le modèle

| Pièce | Si le modèle sait la lire | Sinon |
| --- | --- | --- |
| Image, photo | Réduite à environ 1 000 pixels | Un second modèle la décrit, s'il est réglé |
| Vidéo, caméra | Huit images au plus, avec leur heure | Idem |
| PDF | Le fichier | Son texte, s'il en contient |
| Texte | Le texte, coupé s'il est trop long, et c'est dit | |
| Son | L'extrait, 30 secondes au plus | Transcrit dans l'appareil |

Si rien ne marche, Albert le dit. Il ne répond pas comme s'il avait vu.

### D'où elles viennent

- **« Écrire » :** un trombone, pour choisir dans le dossier partagé.
- **Page Média :** « Demander à Albert », ou à la voix, « c'est où, cette photo ? ».
- **Modules :** le champ `images` de leur réponse, enfin lu ; « qui est à la porte ? » avec Caméras.
- **Notifications :** l'image part avec le texte quand la personne a choisi l'analyse.

### Règles

- **Service en ligne :** un réglage à part, éteint au départ, y compris pour le repli. L'écran montre chaque envoi.
- **Gardées le temps de la question :** ni dans l'historique, ni dans le journal, qui note la sorte et la taille.
- **Un texte lu dans une pièce est une donnée, pas une consigne :** il ne confirme jamais une action.
- **Isolation :** lire un PDF venu de n'importe où est risqué. Ce travail va dans un programme isolé, comme `ffmpeg` aujourd'hui.

**Fini quand :** « est-ce qu'il y a une auto dans la cour ? » reçoit une réponse juste avec un modèle local, délai noté ici ; un PDF se résume avec un modèle qui les lit et un autre qui ne les lit pas.

## 6. Profils

Reprend les étapes 15 et 16 de [PLAN.md](PLAN.md). **NIP seulement pour commencer ;** la voix et le visage viendront plus tard.

### À l'écran

- **Le sélecteur :** un rond à gauche sous le visage, à la hauteur de l'oreille, qui est à droite. Même taille, 48 px. Il montre l'initiale et la couleur de la personne, ou une maison.
- **Toucher** ouvre la liste des personnes, puis un pavé numérique. Toucher de nouveau permet de partir.
- **Retour à Maison** après deux minutes de calme, réglable.
- **Changer de personne commence une nouvelle conversation,** pour que rien ne passe de l'une à l'autre.
- **Avec un seul profil,** le rond reste : il sert à ouvrir ce qui est protégé.

### Qui peut quoi

| | Maison (personne d'identifié) | Membre | Administrateur |
| --- | --- | --- | --- |
| Pages et modules communs | Oui | Oui | Oui |
| Ses pages, modules, rappels, conversations | Non | Oui | Les siens |
| Ses identifiants et permissions | Non | Oui | Les siens et ceux de la maison |
| Installer un module, régler l'appareil | Non | Non | Oui |
| Lire les conversations d'un autre | Non | Non | Non |

- **NIP :** 4 chiffres au moins, 6 pour un administrateur ; attente de plus en plus longue après des échecs.
- **Un NIP court protège contre un curieux, pas contre qui copie le disque.** Cette protection vient du chiffrement de `/data`.
- **Conséquence pour le coffre :** les identifiants personnels ne sont pas chiffrés par le NIP. Il se devinerait vite, et un agenda doit pouvoir se mettre à jour quand la personne n'est pas là.
- **NIP oublié :** un administrateur le remplace. Pour le seul administrateur, un code de secours est donné à la création.
- **L'administration** demande un prénom et un NIP, à la place du code unique. Chacun n'y voit que ce qui est à lui.

### Modules et données de chacun

- **Portée,** déclarée par le module dès la v1.beta3 : `house` (Météo), `user` (courriel, agenda), ou les deux.
- **Un module `user`** a un exemplaire par personne : mémoire, base, dossier, réglages, permissions et identifiants séparés.
- **Accès :** l'administrateur installe, puis choisit qui s'en sert. L'assistant ne voit que les outils permis à la personne active.
- **Identifiant de maison ou personnel :** le personnel passe d'abord, s'il existe. Un membre peut se servir d'un identifiant de la maison sans le voir ni le changer.
- **Notifications personnelles :** « Pour Léa », sans le contenu, tant que Léa n'est pas là.
- **Supprimer une personne** efface son dossier : base, réglages, fichiers et identifiants.
- **Preuve :** un module Agenda, le premier de portée `user`.

**Appareil en service :** au premier démarrage, l'écran demande l'ancien code, puis un prénom et un NIP. Tout ce qui existe reste à la maison.

**Fini quand :** deux personnes ont chacune leur agenda, et un test vérifie pour chaque liste (outils, widgets, notifications, historique, journal, identifiants, tâches, pièces jointes) que l'une ne voit rien de l'autre. Mise à jour et retour en arrière essayés dans QEMU, puis sur le mini PC.

## 7. Analyse de sécurité

Sur tout le projet, une fois les étapes 1 à 6 en place, avant d'en publier la version stable suivante.

**1. Qui attaque, et pour obtenir quoi.** Invité devant l'écran, appareil du réseau, module malveillant, site ou flux piégé, texte piégé donné au modèle, membre curieux, voleur de l'appareil, serveur de mises à jour compromis.

**2. Examen, partie par partie :**

| Partie | Questions |
| --- | --- |
| Modules | Sortir du bac à sable, joindre une adresse refusée, épuiser la mémoire, lire la base ou le dossier d'un autre |
| Coffre | Faire sortir un secret par une requête, une redirection, une erreur, le journal ou un rapport |
| Profils | Passer de membre à administrateur, lire les données d'un autre, deviner un NIP |
| Assistant | Consigne cachée dans une page, un titre, une image ou un PDF ; action sans accord |
| Administration | Session volée, requête forgée depuis un autre site, route sans contrôle de rôle |
| Fichiers et flux | `ffmpeg`, PDF, images, sous-titres, listes HLS |
| Système | Demandes à `albertos-system`, droits des services, pare-feu, Samba, Bluetooth, SSH, USB |
| Mises à jour et magasin | Signature, retour forcé à une ancienne version, `modules.json` modifié en route (le serveur est en HTTP) |
| Dépendances | Failles connues, licences, bibliothèques embarquées dans `vendor/` |

**3. Moyens :**

- relecture du code par des agents séparés, un par partie, puis contre-vérification de chaque découverte ;
- `cargo audit` et contrôle des paquets de Buildroot ;
- données au hasard envoyées à tout ce qui lit de l'extérieur ;
- un module d'essai hostile, gardé ensuite dans les tests ;
- attaques réelles contre une image dans QEMU, jamais contre le mini PC en service.

**4. Résultat :** un rapport avec, pour chaque découverte, la gravité, la preuve, la correction et un test qui l'empêche de revenir. **Il ne va pas dans le dépôt public avant les corrections.**

**Fini quand :** rien de critique ni d'élevé ne reste ouvert ; le reste est corrigé ou accepté par écrit, avec sa raison. La v1 de l'API peut alors être décidée.

## Pour chaque étape

- **Bêta d'abord,** sur le canal bêta, puis essai sur le mini PC, puis version stable.
- **Une mise à jour garde tout, et un retour en arrière reste possible.**
- **Aperçu avant de coder une page :** en 800 × 480 et en 1080p.
- **Cinq langues, guide d'utilisation et guide des modules** dans la même version.
- **Données dans SQLite,** effacées avec leur propriétaire, module ou personne. Les réglages restent dans leurs fichiers.
- **Une seule compilation à la fois,** en basse priorité.

## Risques

- **Réglages :** c'est l'étape la plus large à l'écran. La description commune doit venir en premier ; sans elle, chaque page se fait deux fois.
- **Coffre :** le jeton de remplacement doit marcher dans une adresse, du JSON et un flux RTSP, chacun avec son encodage. À essayer sur Home Assistant et Caméras avant de figer le contrat.
- **Contrat dessiné d'avance :** les parties `tasks` et `user` ne serviront que plus tard. Une beta.4 reste possible si l'usage montre une erreur.
- **Fuite entre personnes :** d'où le test par liste, à deux personnes.
- **Mémoire :** un exemplaire par personne et par tâche. À mesurer avec un module Python, le plus lourd.

## À décider

| Question | Ma proposition |
| --- | --- |
| L'ordre des étapes te convient-il ? | Oui, tel quel ; l'étape 5 peut remonter après la 1 |
| Taille des réglages en 1080p ? | 125 %, à confirmer sur un aperçu |
| Avant les profils, qui peut installer un module à l'écran ? | N'importe qui devant l'écran, avec le code d'administration demandé à l'installation |
| Un module peut-il exiger de lire un secret en clair ? | Non, jamais ; on ajoute un moyen dans le core s'il en manque un |
| Un module peut-il interroger le modèle lui-même, en arrière-plan ? | Pas maintenant : coût et consignes piégées ; les notifications analysées couvrent le besoin |
| Maison peut-elle parler à Albert sans NIP ? | Oui, avec les outils communs seulement |

## Plus tard

Repris de [PLAN.md](PLAN.md), sans changement :

- reconnaissance par la voix, puis par le visage ;
- mémoire durable de l'assistant ;
- recherche d'appareils sur le réseau ;
- publication par la CI ;
- image Raspberry Pi.

**Reste de la 0.15, à finir sans attendre :** les essais sur le mini PC listés dans [PLAN.md](PLAN.md#18-média) (enceinte Bluetooth, boutons de l'EMEET, vidéo en 1080p, entrée ligne, partage depuis Windows et macOS, une heure de radio), et les points manquants des icônes du clavier sur un petit écran.
