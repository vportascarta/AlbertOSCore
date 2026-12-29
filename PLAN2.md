# Plan 2 : réglages, permissions, magasin et profils

28 décembre 2026 · **ordre des étapes et choix principaux approuvés**, détail à approuver étape par étape

Ce plan part de la 0.15.0 et couvre la suite. [PLAN.md](PLAN.md) reste la référence pour ce qui existe déjà : décisions prises, image, mises à jour, voix, média. Ses étapes 15, 16 et 18.12 sont reprises et remplacées ici.

## En bref

| Étape | Donne |
| --- | --- |
| [1. Réglages](#1-réglages) | Menu en sections, plus de place, tout se règle à l'écran, administration élargie |
| [2. Permissions et identifiants](#2-permissions-et-identifiants) | API v1.beta3, permissions à la Android, position de la maison, coffre des mots de passe et connexion aux comptes (OAuth) |
| [3. Magasin](#3-magasin) | Le menu Modules devient un magasin, avec une page par module |
| [4. Tâches longues](#4-tâches-longues) | Travail en arrière-plan et tâches à venir sur une seule page, visibles et annulables |
| [5. Pièces jointes](#5-pièces-jointes) | Images, documents et sons donnés au modèle, selon ce qu'il sait lire |
| [6. Profils](#6-profils) | Personnes, NIP, mode invité, modules et identifiants de chacun |
| [7. Mémoire de l'assistant](#7-mémoire-de-lassistant) | Albert retient ce qu'on lui demande de retenir, pour la maison et pour chacun |
| [8. Recherche d'appareils](#8-recherche-dappareils) | Choisir un appareil trouvé sur le réseau, au lieu de taper son adresse |
| [9. Analyse de sécurité](#9-analyse-de-sécurité) | Examen complet, puis corrections |

**Versions (décidé) :** l'étape 1 est dans la `0.16.0-beta.1`, publiée le 28 décembre 2026. **Les étapes 2 à 8 sont ensemble dans la `0.16.0-beta.2`,** publiée le même jour avec les sept modules ; il reste l'étape 9. Les réunir était voulu : suite d'essais complète, image, essais dans QEMU et publication prennent trop de temps pour être refaits à chaque étape. En chemin, seules les parties changées sont essayées, et chaque étape a ses commits. **La 0.16.0 stable attend ta décision.** Un défaut de la 0.15 se corrige à part, en 0.15.x, depuis l'étiquette `v0.15.0`.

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

**Une limite :** taper une clé de 100 caractères au doigt reste pénible, quelle que soit la place. À côté de chaque champ long, un [code QR](#code-qr-vers-ladministration) ouvre ce même champ sur le téléphone, dans l'administration, sans taper le code d'accès.

### Menu

**Un seul menu (décidé) :** mêmes sections, mêmes noms, même ordre et mêmes icônes, à l'écran et dans l'administration.

| Section | Pages de la beta.1 | À venir |
| --- | --- | --- |
| **Assistant** | Modèle, Voix et réveil, Conversation | Mémoire (étape 7) |
| **Écran** | Pages et widgets, Thèmes, Affichage, Langue | |
| **Son et médias** | Son, Bluetooth, Mes fichiers, Compléments en ligne | |
| **Modules** | Installés, Magasin | Permissions, Identifiants (étape 2), [Magasin](#3-magasin) refait (étape 3) |
| **Activité** | Notifications, Tâches, Conversations, Journal | [Tâches](#4-tâches-longues) en cours et terminées (étape 4) |
| **Maison** | Date et heure | Position (étape 2), Personnes (étape 6) |
| **Appareil** | Réseau, Mises à jour, Accès, Matériel, À propos | |

- **Recherche :** un champ en haut du menu trouve un réglage par son nom.
- **Ce qui ne s'applique pas ne s'affiche pas,** comme aujourd'hui en mode application.
- **Rien ne disparaît :** un tableau de correspondance entre l'ancien et le nouveau menu sert de contrôle, puis de mise à jour du guide.

### Disposition de l'administration

Sur un écran 4K, la page n'occupe qu'une colonne étroite au milieu. Étirer cette colonne donnerait des champs et des lignes de texte interminables : la place sert plutôt à montrer plus de choses à la fois.

**Fait autrement que prévu :** l'aperçu en blocs sur deux colonnes paraissait déséquilibré. Des lignes, réglage à gauche et champ à droite, l'ont remplacé.

| Page | Sur un grand écran |
| --- | --- |
| Réglages | Une colonne centrée, de largeur lisible. Au-delà de 150 rem, la section entière s'affiche, une page sous l'autre, et les groupes d'une page se rangent côte à côte |
| Modules | La liste à gauche, le module à droite |
| Conversations | Liste et conversation côte à côte, sur toute la largeur |
| Journal, Matériel | Toute la largeur, pour ne plus couper les lignes |

- **La disposition suit la place réelle,** pas la taille de l'écran : une fenêtre étroite ou un zoom du navigateur donnent toujours une page correcte.
- **L'ordre reste le même** au clavier et pour un lecteur d'écran.
- **À contrôler** sur téléphone, en 1080p et en 4K.

- **Sur un téléphone,** le menu d'abord, puis la page, comme sur le petit écran d'AlbertOS.
- **Refaite avec le menu commun,** et non avant, pour ne pas dessiner chaque page deux fois.

### Une seule description des réglages

L'écran et l'administration décrivent aujourd'hui les mêmes réglages chacun de leur côté. Les compléter à la main doublerait le travail, puis les écarts.

- **Fait :** le menu est décrit une seule fois, dans le core. À l'écran, les pages simples et les réglages des modules partagent un même dessin de lignes.
- **Pas fait :** l'administration garde ses pages écrites à la main. Une description commune de chaque réglage aurait demandé de refaire aussi ce qui marchait, pour un gain faible.
- **À la place, un essai** (`crates/app/tests/complet.rs`) refuse un réglage de la configuration absent d'un des deux côtés, sauf une courte liste d'exceptions écrites. Il cherche des noms : il repère un oubli, pas un réglage mal branché.
- **Pages dessinées à la main** quand il le faut : Wi-Fi, Bluetooth, son, disposition des widgets, thèmes, choix des modèles vocaux.

**Réservé à l'écran,** comme aujourd'hui : Wi-Fi, heure à la main, retour à l'usine. L'administration le dit au même endroit du menu, pour qu'on ne les y cherche pas.

**Reste pour la 0.16.0 stable :** refaire la démonstration, le film et les photos du guide, qui touchent encore l'ancien menu. Le skill de publication ne les demande pas pour une bêta.

**Fini quand :** un appareil neuf se règle en entier sans ouvrir l'administration, en 800 × 480 comme en 1080p ; l'administration remplit un écran 4K ; un aperçu de chaque page est approuvé avant d'écrire la suite.

## 2. Permissions et identifiants

Cette étape change l'API des modules. **Le contrat est dessiné en entier ici, en une seule nouvelle version, v1.beta3,** tâches longues, profils et recherche d'appareils compris : les modules ne sont à recompiler qu'une fois. Ce qui n'est pas encore écrit répond « non » à `context.supports`.

### Attaques à empêcher

| Attaque | Ce qui l'arrête |
| --- | --- |
| Un module écrit un secret dans le journal, sa base ou une requête vers un autre site | Il n'a qu'une marque ; elle n'est remplacée que vers les adresses de l'identifiant, et fait échouer toute autre requête |
| Il se fait renvoyer le secret par le serveur, dans une réponse ou une erreur | Le secret est retiré de tout ce que le module reçoit, sous chaque forme où il a été écrit |
| Il demande l'empreinte d'un mot de passe, puis le devine hors ligne | `digest` rend une marque, jamais l'empreinte |
| Il se sert de l'`id` d'un autre module | L'accord est par module : un `id` seul ne donne rien |
| Il ajoute une adresse à un identifiant déjà accordé | Un nouvel accord est demandé |
| Une redirection emmène la requête, et le secret, ailleurs | Elles ne sont pas suivies ; pour un média, l'adresse est contrôlée à chaque saut et la marque n'y est pas remise |
| Un nom public mène à une adresse de la maison | L'adresse IP trouvée est contrôlée, comme aujourd'hui |
| Il harcèle de demandes jusqu'à un « oui » | Une seule demande par permission et par besoin sans geste de la personne ; un refus reste |
| Il fait accorder une permission par la voix ou par le modèle | Seul un toucher accorde |
| Une nouvelle version en demande plus, la nuit | Elle attend un accord sur la différence |
| Un invité photographie le code QR | Il ne sert qu'une fois, deux minutes, pour une seule tâche |
| Une réponse OAuth volée ou forgée | `state` lié à ce téléphone, et PKCE : la preuve ne quitte pas l'appareil |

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
| `http`, `websocket` | Joindre les adresses permises par ses [filtres](#filtres-dadresses), et elles seules (existe) | L'appel est refusé |
| `media` | Jouer ou montrer un média des adresses permises par ses filtres ; ouvrir la page Média, en être une source (existe) | Idem |
| `notifications` | Ses canaux, réglables un à un (existe) | Rien ne s'affiche |
| `location` | La position, approximative ou exacte (nouveau) | La personne saisit une ville dans le module |
| `credentials` | Créer, utiliser et supprimer ses identifiants (nouveau) | Pas de connexion à un compte |
| `background` | Des [tâches longues](#4-tâches-longues) (nouveau) | 30 secondes par appel |

- **Demandée à l'installation** si le module ne peut rien faire sans elle ; **au premier besoin** si elle est facultative, avec une carte à l'écran.
- **Un choix par permission :** permise ou refusée, modifiable à tout moment. Une permission nécessaire refusée arrête le module et le dit.
- **Un refus est une réponse normale :** le module reçoit l'erreur `denied`, jamais un plantage. `context.permission(nom)` lui permet de s'adapter avant.
- **Jamais accordée à la voix ni par le modèle,** comme pour les actions sensibles : il faut un toucher.
- **Une mise à jour qui demande plus** attend un accord sur la seule différence, même signée.
- **Page Permissions :** dans les deux sens, par module et par permission (« qui connaît ma position ? »), avec la date du dernier usage.
- **Stockage :** sur la page du module, la place prise par la base et par le dossier, et un bouton pour effacer.

**Appareil en service :** les accords déjà donnés deviennent des permissions accordées. Rien n'est redemandé, sauf ce qui est nouveau.

### Filtres d'adresses

Ceux d'aujourd'hui restent, avec les mêmes contrôles. Ils deviennent le détail des permissions `http`, `websocket` et `media`, chacune avec sa propre liste : une adresse permise pour `media` ne l'est pas pour `http`.

| Filtre | Permet |
| --- | --- |
| `exemple.ca`, `exemple.ca:8000` | Un hôte, ou un hôte et un port |
| `192.168.1.49:*` | Tous les ports de cet appareil |
| `https://*`, `http://*` | Toute adresse publique, avec un avertissement selon le moyen |

- **`*` ne couvre jamais la maison :** ni adresse privée, ni l'appareil lui-même. Le contrôle porte sur l'adresse IP trouvée, à chaque connexion et à chaque redirection d'un média.
- **La personne peut ajouter ou retirer un filtre** sur la page du module. Une adresse saisie dans un réglage permet son hôte, comme aujourd'hui.

### Position de la maison

- **Un réglage global,** dans Maison > Position : adresse ou ville, coordonnées, pays. Saisi à la main, jamais deviné par l'adresse IP.
- **Deux niveaux :** approximatif, arrondi à une dizaine de kilomètres, ou exact. La personne peut accorder moins que ce que le module demande.
- **Une exception par module** reste possible, par exemple la météo d'une autre ville.
- **Premiers utilisateurs :** Météo (approximatif), Google Maps (exact), Radios (pays seulement). Leur réglage actuel est gardé comme exception, pour ne rien changer sans le dire.
- **À trancher en l'écrivant :** trouver des coordonnées depuis une adresse demande un service en ligne. À défaut, on les saisit, ou on choisit une ville dans une liste.

### Identifiants

Un coffre dans le core, pour les clés d'API, les jetons et les comptes avec mot de passe. Il sert aussi au core : modèles, voix, dossier partagé.

**Deux principes :**

- **Un identifiant se saisit une fois et peut servir à plusieurs modules.** Il a un numéro, `id`, que les modules se partagent si la personne le permet. Outlook Courriel et Outlook Agenda se servent ainsi du même compte.
- **Un module utilise un identifiant autorisé, sans jamais recevoir le mot de passe lui-même.** Il ne connaît que l'`id`.

**Déroulement :**

1. Le module demande un identifiant : service, sorte, adresses où il servira, droits voulus, raison.
2. AlbertOS montre d'abord ceux qui conviennent : « Utiliser le compte Outlook de Léa ? », ou « Ajouter un autre compte ». Accepter prend un toucher, sans rien retaper.
3. Le module reçoit l'`id`, et une marque à placer dans ses requêtes. Elle n'a aucune valeur hors de l'appareil.
4. AlbertOS remplace la marque par le vrai secret au moment d'envoyer, **seulement vers les adresses liées à cet identifiant.**

**Ce que cela évite :** aujourd'hui, Home Assistant reçoit son jeton en clair. Un module défectueux ou piégé pourrait l'écrire dans le journal, le garder dans sa base ou l'envoyer à une autre adresse permise. Avec la marque, il se connecte aussi bien, mais n'a rien à divulguer.

**Le contrat complet est écrit** dans `wit/versions/module-1.0.0-beta.3.wit` : `credentials`, mais aussi `files`, `location`, `tasks`, et ce que `context` en dit. Deux choix faits en l'écrivant :

- **`digest` rend une marque, et non l'empreinte.** Avec l'empreinte, un module devinerait hors ligne un mot de passe trop simple.
- **`marker` dit où la marque est placée** (adresse, JSON, XML, en-tête) : un mot de passe avec un guillemet ou un `&` casserait sinon la requête.

Il doit encore passer l'épreuve des trois modules actuels, chacun avec une façon différente de se connecter.

| Module | Où va le secret | Moyen |
| --- | --- | --- |
| Google Maps | Un en-tête, et l'adresse d'une image | `marker` |
| Home Assistant | Un message WebSocket, en JSON | `marker` |
| Caméras | Un calcul ONVIF, et l'adresse du flux RTSP | `digest` et `marker` |

- **L'`id` ne donne aucun droit :** connaître celui d'un autre module ne sert à rien sans l'accord de la personne.
- **Un accord par module :** le partage se retire pour l'un sans toucher à l'autre.
- **Portée :** maison, ou une personne (étape 6). Le module ne sait que « il y en a un », pas à qui il est.
- **Désinstaller un module** retire son accès et supprime les identifiants que lui seul utilisait. L'écran dit lesquels partent et lesquels restent.
- **Une adresse de plus** pour un identifiant demande un nouvel accord : un module ne peut pas l'envoyer ailleurs de lui-même.
- **Page Identifiants :** nom, sorte, modules qui s'en servent, dernier usage ; remplacer ou supprimer, jamais relire.
- **Masqués** dans le journal, les erreurs et les réponses que le module reçoit.

### Connexion à un compte (OAuth et OpenID Connect)

Pour Outlook, Google et les autres services où l'on se connecte sur leur propre page. AlbertOS ne voit jamais ce mot de passe.

- **Le core s'occupe de tout :** ouvrir la connexion, garder les jetons dans le coffre, les renouveler, les révoquer. Le module ne place que sa marque.
- **OpenID Connect** est la même mécanique, qui dit en plus à qui est le compte : l'écran affiche « léa@exemple.ca » plutôt que « compte 2 ». Il ne sert pas à ouvrir un profil AlbertOS.
- **Un service, plusieurs modules :** Microsoft, Google ou un serveur OpenID Connect sont décrits une fois, dans le core. Deux modules du même service partagent la connexion.
- **Droits séparés :** Outlook Courriel obtient un jeton pour les courriels, Outlook Agenda pour l'agenda. Un nouveau droit demande de repasser par la page du service.
- **Connexion perdue** (mot de passe changé, accès révoqué) : une notification, et « Se reconnecter » sur la page de l'identifiant.

**Un seul chemin, l'administration (décidé).** AlbertOS n'a pas de navigateur, le téléphone oui :

1. À l'écran, « Connecter un compte » montre un [code QR](#code-qr-vers-ladministration).
2. Le téléphone ouvre directement la page de ce compte, déjà autorisé à la remplir.
3. La page mène au service choisi. Une fois l'accord donné, l'écran affiche « Compte connecté » et le module continue.

Sur un ordinateur, on fait la même chose depuis la page Identifiants.

**Méthode : la connexion normale dans le navigateur** (code d'autorisation avec PKCE), où rien ne se recopie :

1. Le navigateur va chez le service, qui affiche sa vraie page et le nom de l'application.
2. Le service renvoie vers une **page de retour** sur le site d'AlbertOS, une adresse publique en `https`.
3. Cette page renvoie aussitôt le navigateur vers l'appareil, sur le réseau de la maison.
4. L'appareil vérifie que la réponse correspond à la demande de ce téléphone (`state`), puis l'échange contre ses jetons.

**Le site ne peut rien faire de ce qui passe :** la réponse ne sert à rien sans une preuve qui ne quitte jamais l'appareil (PKCE). La page n'a ni base, ni journal, et ne renvoie que vers une adresse de la maison, jamais vers Internet. Site en panne : les comptes déjà connectés continuent, on ne peut seulement pas en ajouter.

**Deux méthodes écartées (décidé le 28 décembre 2026) :**

| Méthode | Pourquoi |
| --- | --- |
| Code d'appareil | Un pirate envoie son propre code, et la personne qui le valide lui ouvre son compte. Microsoft conseille aux entreprises de le bloquer. Google ne l'offre ni pour Gmail, ni pour Agenda |
| Coller l'adresse de retour | Même piège : l'attaque [ConsentFix](https://pushsecurity.com/blog/consentfix) consiste justement à faire coller cette adresse. AlbertOS ne doit pas en donner l'habitude |

**Par service,** d'après leur documentation du 28 décembre 2026 :

| Service | Page de retour | À essayer |
| --- | --- | --- |
| Microsoft, **premier à faire** | Adresse en `https` acceptée ; aucun secret pour une application publique | L'inscrire comme application native : comme page web simple, la connexion expire après 24 heures |
| Google | Exige `https` et un domaine public : une adresse `.local` ne convient sans doute pas | Une application à soi, publiée : « en test », la connexion expire après 7 jours |
| Serveur OpenID Connect de la maison | Pas besoin : il peut renvoyer droit à l'appareil | |

- **Un compte de travail** peut demander l'accord de l'employeur. L'écran le dit clairement.
- **Pour un agenda en lecture seule,** une adresse iCal privée évite tout cela. C'est un secret : elle va dans le coffre.

**Inscription de l'application :** Microsoft et Google exigent un numéro d'application. Pour Microsoft, un numéro commun à AlbertOS serait plus simple, et chacun pourrait mettre le sien. Pour Google, chacun met le sien.

### Code QR vers l'administration

Il ouvre une page précise de l'administration sur le téléphone, sans taper le code d'accès. Il sert à connecter un compte et à saisir un champ long.

- **Un accès étroit, pas une session complète :** il permet seulement la tâche demandée à l'écran, comme connecter ce compte pour ce module. Le reste de l'administration demande toujours le code. Sinon, un invité n'aurait qu'à photographier l'écran pour tout régler.
- **Un code au hasard, à usage unique :** valable deux minutes, pour le premier téléphone qui l'ouvre. La page reste ensuite ouverte quinze minutes au plus, le temps de se connecter.
- **Annulé** dès que l'écran quitte cette page. L'écran montre qu'un téléphone est relié, et peut le couper.
- **Qui peut l'afficher :** avant les profils, il faut le code d'administration à l'écran, comme pour installer un module ; demandé une seule fois si les deux se suivent. Ensuite, le NIP de la personne à qui ira le compte.
- **Placé après le `#` de l'adresse,** il ne part pas dans la demande de page. Le journal le masque.
- **Deux limites :** le téléphone doit être sur le réseau de la maison, et il avertit que le certificat n'est pas reconnu. L'écran l'explique sous le code QR, avec l'empreinte.

### Rangement et retour en arrière

**Rangement :** un fichier à part, chiffré, dont la clé est protégée par la puce TPM s'il y en a une. Cela protège une copie du fichier ou un rapport envoyé par erreur. Sans puce, la clé est sur le même disque : l'écran doit le dire. Rien ne protège contre quelqu'un qui a les droits root.

**Retour à la version précédente :** elle ne connaît pas le coffre. Les secrets sont donc copiés, puis effacés des anciens fichiers seulement une version stable plus tard. L'écart est annoncé dans les nouveautés.

### État au 28 décembre 2026

Fait, dans la 0.16.0-beta.2 à venir : contrat v1.beta3, permissions, position, identifiants, code QR, les six modules, les exemples dans trois langages et leur guide, et les comptes en ligne, essayés avec un faux serveur. **Reste : l'essai chez Microsoft, avec une application inscrite, et l'envoi de la page de retour sur le site avec sa règle nginx.**

Choix faits en l'écrivant :

- **Les secrets des réglages et des listes d'un module restent dans sa configuration.** Il n'en reçoit que l'identifiant. Le coffre ne garde que les comptes demandés par `credentials.request`, à partager. La page Identifiants montre les deux.
- **Un accord d'avant reste entier :** une adresse déjà permise couvre les nouveaux moyens, jusqu'à la prochaine version acceptée du module.
- **`tasks` répond « refusé »** jusqu'à l'étape 4.
- **Position :** la recherche d'une ville passe par Open-Meteo, seulement quand la personne cherche ; sinon elle saisit les coordonnées.
- **Code QR, sans code d'administration à l'écran pour l'instant :** l'écran montre déjà ce code et permet déjà de saisir ces champs. Les profils (étape 6) y mettront le NIP. Le champ qui change le code d'administration n'a pas de code QR.
- **Comptes en ligne : un numéro d'application se saisit dans Identifiants.** Un numéro commun à AlbertOS remplacera le champ vide quand il existera.
- **Un jeton de Microsoft ne part que chez Microsoft** (`graph.microsoft.com`, `outlook.office.com`, `outlook.office365.com`), quoi que demande le module.
- **Un compte s'élargit par « Compléter ».** Le relier de nouveau avec moins de droits est refusé : cela couperait les autres modules.
- **Magasin (étape 3), fait :** page unique avant et après l'installation, recherche, catégories, icônes, nouveautés, images, code demandé à l'écran. Le module dit lui-même `author`, `category` et `icon`. La météo a son image ; les autres modules en auront quand un vrai service sera branché. Une permission accordée depuis une notification ne demande pas encore le code : les profils s'en chargeront.
- **Le téléphone est coupé dès que l'écran quitte la page.** Tant qu'il est relié, l'écran reste donc allumé sur elle, quinze minutes au plus.

**Ordre de travail :** attaques à empêcher, contrat complet, permissions et filtres, position, coffre et partage, les six modules et les exemples, code QR vers l'administration, puis OAuth avec Microsoft.

**Fini quand :** les six modules marchent en v1.beta3 ; un module d'essai malveillant n'obtient ni secret, ni position, ni adresse refusés ; deux modules d'essai se servent d'un même compte Microsoft, chacun avec ses droits, et retirer l'un laisse l'autre connecté ; un code QR déjà utilisé, périmé ou tourné vers une autre page est refusé ; la mise à jour du mini PC garde ses modules connectés, et le retour en arrière aussi.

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
- **Qui peut installer (décidé) :** avant les profils, toute personne devant l'écran, avec le code d'administration, demandé à chaque installation. Ensuite, un administrateur, avec son NIP. Désinstaller et accepter une permission suivent la même règle.
- **Désinstaller** dit ce qui part : réglages, base, dossier, identifiants, favoris, widgets.
- **Fichier `.wasm` ajouté à la main :** toujours possible, depuis l'administration, avec « non signé » bien visible.
- **Sans Internet :** les modules installés restent réglables.
- **Le même magasin dans l'administration et sur le site,** avec le même contenu.

**Dans les autres dépôts :** `modules.json` reçoit catégorie, icône, images et permissions. Les appareils plus anciens lisent encore ce fichier : on ajoute des champs, sans en retirer. Les images d'un module se font avec le banc d'essai, qui sait déjà dessiner ses widgets.

**Fini quand :** on installe, règle, met à jour et retire un module sans quitter l'écran, en 800 × 480 comme en 1080p.

## 4. Tâches longues

**État : écrite et essayée le 28 décembre 2026,** sur le poste. Reste à voir sur l'appareil : dix minutes de calcul pendant une conversation et de la musique.

**Une partie du core, pas un module.** Tu parlais d'un module pour les tâches en cours. Il devrait voir et arrêter le travail de tous les autres, ce que l'isolation interdit justement. Le core s'en charge donc, et les modules demandent la permission `background`.

**À l'écran :**

- **Une pastille** sous l'heure, avec les minuteurs, dès qu'une tâche dure plus de quelques secondes.
- **Une seule page, Activité > Tâches (décidé),** à la place de « Rappels et tâches » :

  | Partie | Contenu | On peut |
  | --- | --- | --- |
  | En cours | Qui travaille, sur quoi, depuis quand, avancement s'il est connu | Arrêter |
  | À venir | Tâches programmées, rappels et minuteurs, avec leur prochaine heure | Lancer maintenant, annuler |
  | Terminées | Les dernières, réussies ou en échec, avec la raison | Relancer, voir la conversation |

- **Une tâche programmée passe d'une partie à l'autre :** à venir, en cours, terminée, puis de nouveau à venir si elle se répète. C'est la même ligne, pas trois objets.
- **Rappels et minuteurs** n'y sont qu'« à venir » : ils sonnent, sans travail en arrière-plan.
- **La même page dans l'administration.**
- **Un widget** « Tâches », facultatif : celles en cours, puis les prochaines.
- **À la voix :** « qu'est-ce que tu fais ? », « qu'est-ce qui est prévu ce soir ? », « arrête l'analyse ».

**Ce qui y passe :**

| Travail | Aujourd'hui | Ensuite |
| --- | --- | --- |
| Analyse d'une notification par le modèle | Une à une, invisible | Visible, annulable |
| Tâche programmée | Une à une ; à venir seulement, sur la page « Rappels et tâches » | Suivie du début à la fin, au même endroit |
| Calcul d'un module | 30 secondes au plus | Des minutes, avec la permission |
| Téléchargement d'un modèle vocal | Son propre affichage | Au même endroit |

Le dossier partagé se lit en direct, sans index : il n'y a rien à suivre.

**Pour un module :**

- **`tasks.start(nom, arguments)`** lance le travail dans un second exemplaire du module, avec sa propre mémoire. Un module ne traite qu'un appel à la fois : sans cela, ses widgets seraient bloqués.
- **Il dit où il en est** et regarde s'il doit s'arrêter. Sans réponse après quelques secondes, il est arrêté de force.
- **Limites :** une tâche à la fois par module, durée maximale affichée et réglable, basse priorité. La voix et l'écran passent toujours avant.
- **Après un redémarrage,** une tâche interrompue est marquée ainsi. Le module décide de la relancer ; rien ne repart en boucle.

**Pour le modèle :** une seule file, où une demande parlée passe devant. Une analyse sans outils est coupée quand quelqu'un parle, puis reprise au début. Avec des outils elle continue, pour ne pas faire deux fois la même action.

**Fini quand :** un calcul de dix minutes tourne sans gêner une conversation ni la musique, se voit, et s'arrête d'un toucher ; une tâche programmée se suit d'« à venir » à « terminée » sur la même page.

## 5. Pièces jointes

**État : écrite et essayée le 28 décembre 2026,** avec de faux modèles et de vrais fichiers (photo, vidéo, son, PDF). Reste à faire avec un vrai modèle local : la question sur la cour et son délai, et un PDF avec un modèle qui les lit. Les sons n'ont pas d'essai par bouton.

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
- **Notifications :** l'image part avec le texte quand la personne a choisi l'analyse. **C'est le but premier (décidé) :** quand une caméra détecte quelque chose, le modèle regarde l'image et dit ce qu'il y a. S'il ne peut pas la voir, il signale l'alerte au lieu de la taire.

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
| Pages communes | Oui | Oui | Oui |
| Modules et outils | Ceux permis aux invités | Ceux qui lui sont permis | Tous, sauf ceux propres à un autre |
| Ses pages, modules, rappels, conversations | Non | Oui | Les siens |
| Ses identifiants et permissions | Non | Oui | Les siens et ceux de la maison |
| Installer un module, régler l'appareil | Non | Non | Oui |
| Lire les conversations d'un autre | Non | Non | Non |

- **NIP :** 4 chiffres au moins, 6 pour un administrateur ; attente de plus en plus longue après des échecs.
- **Un NIP court protège contre un curieux, pas contre qui copie le disque.** Cette protection vient du chiffrement de `/data`.
- **Conséquence pour le coffre :** les identifiants personnels ne sont pas chiffrés par le NIP. Il se devinerait vite, et un agenda doit pouvoir se mettre à jour quand la personne n'est pas là.
- **NIP oublié :** un administrateur le remplace. Pour le seul administrateur, un code de secours est donné à la création.
- **L'administration** demande un prénom et un NIP, à la place du code unique. Chacun n'y voit que ce qui est à lui.

### Mode invité

Sans profil ouvert, l'écran est en mode Maison. On peut parler à Albert sans NIP, avec les outils permis aux invités seulement.

- **Un interrupteur par module,** « Utilisable sans profil », et le même par outil pour plus de finesse : voir les lampes, mais pas ouvrir le garage.
- **Réglé par un administrateur,** sur la page du module. Demandé à l'installation, éteint au départ.
- **Un module peut le déconseiller,** jamais se l'accorder. Un module `user`, comme le courriel, n'y a pas droit : il n'aurait pas de compte à utiliser.
- **Cela vaut aussi pour ses widgets, ses boutons et ses notifications** à l'écran, pas seulement pour la voix.
- **Un outil refusé n'est pas donné au modèle.** Albert sait seulement qu'un profil ouvert permettrait plus, et le propose.
- **À la mise à jour,** les modules déjà installés restent utilisables sans profil, pour que la maison continue de marcher. L'écran en montre la liste à revoir.

### Modules et données de chacun

- **Portée,** déclarée par le module dès la v1.beta3 : `house` (Météo), `user` (courriel, agenda), ou les deux.
- **Un module `user`** a un exemplaire par personne : mémoire, base, dossier, réglages, permissions et identifiants séparés.
- **Accès :** l'administrateur installe, puis choisit qui s'en sert. L'assistant ne voit que les outils permis à la personne active.
- **Identifiant de maison ou personnel :** le personnel passe d'abord, s'il existe. Un membre peut se servir d'un identifiant de la maison sans le voir ni le changer.
- **Notifications personnelles :** « Pour Léa », sans le contenu, tant que Léa n'est pas là.
- **Supprimer une personne** efface son dossier : base, réglages, fichiers et identifiants.
- **Preuve :** un module Agenda, le premier de portée `user`.

**Appareil en service :** au premier démarrage, l'écran demande le code d'administration. Qui le connaît choisit un prénom et un NIP, et **devient le premier administrateur (décidé)**. L'ancien code ne sert plus ensuite. Tout ce qui existe reste à la maison ; un identifiant peut ensuite passer à une personne.

### État au 28 décembre 2026 (profils)

Fait à l'écran et dans l'administration, pour la 0.16.0-beta.2. Reste l'essai dans QEMU et sur le mini PC.

- **Le premier profil se crée quand on le veut,** depuis le rond ou la page Profils, avec le code d'administration. Sans profil, l'appareil marche comme avant.
- **Le NIP se tape dans une fenêtre à part,** par-dessus l'écran. Le rond l'ouvre, comme une page réservée.
- **Pages de réglages :** sans profil, Affichage, Son et Bluetooth ; un membre a en plus ses pages, ses modules, leurs permissions, ses identifiants, ses notifications, ses tâches, ses conversations et son profil ; le reste est à un administrateur. De loin, un membre n'a pas les trois premières : elles se règlent devant l'écran.
- **Le journal est réservé aux administrateurs.** Celui d'un module de la maison leur montre ce que chacun lui a demandé ; celui d'un module personnel n'est montré qu'à sa personne.
- **Agenda, premier module personnel,** lit les agendas par leur adresse iCal, répétitions et fuseaux compris, sans jamais y écrire. L'adresse, qui vaut un mot de passe, est dans la base privée de la personne, et non dans le coffre : une adresse entière ne peut pas encore être un secret que le module ne voit pas.
- **Un module peut demander le fuseau horaire** (`zone`), et `albertos module` essaie un module personnel et une liste (`--element`).
- **Un module nouveau est fermé aux invités et permis à tous les membres,** jusqu'à ce qu'un administrateur en décide.

**Fini quand :** deux personnes ont chacune leur agenda, et un test vérifie pour chaque liste (outils, widgets, notifications, historique, journal, identifiants, tâches, pièces jointes) que l'une ne voit rien de l'autre, ni l'invité d'elles deux. Mise à jour et retour en arrière essayés dans QEMU, puis sur le mini PC.

## 7. Mémoire de l'assistant

Aujourd'hui, Albert oublie les échanges après dix minutes de silence, et seules les consignes durent. Il retiendra des faits d'une conversation à l'autre : « les poubelles passent le mardi », « la lampe, c'est celle du salon ».

- **Des faits courts,** une phrase chacun, dans la base SQLite ; une cinquantaine au plus par mémoire.
- **Seulement sur demande :** « retiens que… », « oublie que… ». Retenir de lui-même garderait aussi les erreurs de transcription.
- **Un seul outil, `edit_memory` :** ajouter, corriger, supprimer. Les faits suivent les consignes à chaque demande, environ 1 000 jetons pour cinquante. À mesurer avec un petit modèle.
- **Rien depuis l'extérieur :** ni une notification, ni une tâche en arrière-plan, ni une pièce jointe ne peuvent y écrire. Sinon, un message piégé resterait dans les consignes. Un module n'y a pas accès.
- **Une mémoire par personne, à part de celle de la maison :**

  | Profil ouvert | Albert utilise | « Retiens que… » écrit dans |
  | --- | --- | --- |
  | Aucun (invité) | La maison | Rien : Albert propose d'ouvrir un profil, sauf si un administrateur le permet |
  | Léa | La maison et Léa | Celle de Léa ; celle de la maison seulement si elle le demande |

- **La maison est lue par tous, invités compris.** Albert le rappelle au moment d'y écrire, et rien n'y passe tout seul.
- **Jamais de mélange :** la mémoire de Léa est dans sa propre base, et n'est pas envoyée au modèle quand son profil est fermé. Fermer le profil ferme aussi la conversation.
- **En arrière-plan,** une tâche utilise la mémoire de la personne qui l'a créée. Son résultat s'affiche comme une notification personnelle, sans le contenu tant qu'elle n'est pas là. L'analyse d'une notification de la maison n'utilise que la mémoire de la maison.
- **Un administrateur** voit et corrige celle de la maison, jamais celle d'un autre. Il ne peut que supprimer le profil, ce qui efface aussi sa mémoire.
- **Page Assistant > Mémoire :** voir, corriger, effacer, à l'écran et dans l'administration. Elle dit que ces faits partent chez le fournisseur du modèle à chaque demande.
- **Codes et mots de passe refusés** quand ils se reconnaissent ; Albert propose les identifiants à la place.

**Après les profils,** pour ne pas avoir à trier ensuite ce qui est à qui.

**Fini quand :** un fait dit un jour sert le lendemain, après un redémarrage ; celui d'une personne n'apparaît ni pour une autre, ni pour un invité, ni dans ce qui est envoyé au modèle pour eux ; une notification qui dit « retiens que… » ne change rien.

### État au 28 décembre 2026 (mémoire)

Fait à l'écran et dans l'administration, pour la 0.16.0-beta.2. Reste à mesurer cinquante faits avec un vrai petit modèle.

- **Sans aucun profil,** tout va dans la mémoire de la maison, comme avant les profils.
- **Un membre peut ajouter à celle de la maison,** en le demandant ; seul un administrateur la corrige ou l'efface.
- **Chaque ajout s'affiche** sur une carte : ce qui est retenu ne l'est jamais en silence.
- **Une demande où est entré un texte venu d'ailleurs ne retient rien** : pièce jointe, réponse d'un module, liste des rappels. Il faut la redire à part.
- **À regarder à l'étape 9 :** la réponse d'un module reste dix minutes dans la conversation. Un piège pourrait y attendre la demande suivante ; la carte le montrerait, mais rien ne l'empêche.

## 8. Recherche d'appareils

Un bouton « Rechercher » à côté d'un champ d'adresse montre les appareils trouvés sur le réseau de la maison.

- **Dans le core, jamais dans un module :** un module qui balaie le réseau verrait tous les appareils. Il déclare ce qu'il cherche, par exemple `_home-assistant._tcp`, et ne reçoit que l'appareil choisi. Cette déclaration entre dans le contrat de l'[étape 2](#2-permissions-et-identifiants).
- **Seulement quand on touche le bouton.** Rien ne cherche en continu.
- **Choisir remplit l'adresse ;** l'enregistrer permet son hôte, comme une adresse tapée. La saisie à la main reste possible.
- **Deux protocoles, une seule liste :** mDNS d'abord (Home Assistant, serveur Wyoming), puis WS-Discovery (caméras ONVIF).
- **Un nom annoncé ne prouve rien :** n'importe quel appareil peut se dire Home Assistant. La liste montre aussi l'adresse, et aucun secret ne part avant le choix.
- **Aussi pour AlbertOS lui-même :** serveur du modèle ou de la voix, quand il s'annonce.
- **Pare-feu :** il n'ouvre que mDNS. À vérifier : les réponses de WS-Discovery arrivent d'une adresse à qui rien n'a été envoyé directement.

Elle ne dépend que des étapes 1 et 2 : elle peut être avancée.

**Fini quand :** Home Assistant et la caméra C100 s'ajoutent sans taper d'adresse, à l'écran comme dans l'administration, et un module d'essai ne voit rien d'autre que l'appareil choisi.

### État au 28 décembre 2026 (recherche)

Fait à l'écran et dans l'administration, pour la 0.16.0-beta.2.

- **Un module déclare `find`** sur une adresse, `onvif` ou un service comme `_home-assistant._tcp`. `wit/module.wit` n'a pas changé.
- **Home Assistant** est trouvé et choisi sur un vrai réseau, à l'écran comme dans l'administration.
- **La C100** répond à notre question, avec son nom et son adresse. Elle n'a été interrogée que directement : elle est sur un autre réseau que l'ordinateur d'essai, et une recherche ne passe pas d'un réseau à l'autre. Reste à la trouver depuis le mini PC, s'il est sur le même.
- **Pare-feu :** essayé avec une fausse caméra dans un réseau isolé. L'ancien laissait tomber sa réponse ; le port 3702 est maintenant ouvert.
- **Ollama ne s'annonce pas de lui-même :** le bouton ne trouve que celui que quelqu'un annonce sous `_ollama._tcp`.

## 9. Analyse de sécurité

Sur tout le projet, une fois les étapes 1 à 8 en place, avant la 0.16.0 stable.

**1. Qui attaque, et pour obtenir quoi.** Invité devant l'écran, appareil du réseau, module malveillant, site ou flux piégé, texte piégé donné au modèle, membre curieux, voleur de l'appareil, serveur de mises à jour compromis.

**2. Examen, partie par partie :**

| Partie | Questions |
| --- | --- |
| Modules | Sortir du bac à sable, joindre une adresse refusée, épuiser la mémoire, lire la base ou le dossier d'un autre |
| Coffre | Faire sortir un secret par une requête, une redirection, une erreur, le journal ou un rapport ; se servir de l'identifiant d'un autre module ; détourner une connexion OAuth, ou la page de retour du site |
| Profils | Passer de membre à administrateur, lire les données d'un autre, deviner un NIP, sortir du mode invité |
| Assistant | Consigne cachée dans une page, un titre, une image ou un PDF ; action sans accord ; faire écrire un faux fait dans la mémoire |
| Recherche d'appareils | Appareil qui se fait passer pour un autre ; module qui en voit plus que le choix |
| Administration | Code QR photographié, réutilisé ou élargi à une autre tâche ; session volée, requête forgée depuis un autre site, route sans contrôle de rôle |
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

- **Pas de bêta par étape :** la beta.2 réunit les étapes 2 à 8, puis s'essaie sur le mini PC. Pas de version stable avant ta décision.
- **Une mise à jour garde tout, et un retour en arrière reste possible.**
- **Aperçu avant de coder une page :** en 800 × 480 et en 1080p.
- **Cinq langues, guide d'utilisation et guide des modules** dans la même version.
- **Données dans SQLite,** effacées avec leur propriétaire, module ou personne. Les réglages restent dans leurs fichiers.
- **Une seule compilation à la fois,** en basse priorité.

## Risques

- **Réglages :** c'est l'étape la plus large à l'écran. La description commune doit venir en premier ; sans elle, chaque page se fait deux fois.
- **Coffre :** le jeton de remplacement doit marcher dans une adresse, du JSON et un flux RTSP, chacun avec son encodage. À essayer sur Home Assistant et Caméras avant de figer le contrat.
- **OAuth dépend des services :** leurs règles changent, et une entreprise peut refuser. Un module doit rester utile sans lui quand une autre voie existe.
- **Contrat dessiné d'avance :** les parties `tasks` et `user` ne serviront que plus tard. Une v1.beta4 reste possible si l'usage montre une erreur.
- **Fuite entre personnes :** d'où le test par liste, à deux personnes.
- **Mémoire :** un exemplaire par personne et par tâche. À mesurer avec un module Python, le plus lourd.

## Décidé le 28 décembre 2026

| Sujet | Décision |
| --- | --- |
| Ordre des étapes | Celui de ce plan |
| Taille des réglages en 1080p | 125 % |
| Versions | Une beta.1 pour l'étape 1, une seule beta.2 pour les étapes 2 à 8, publiées sans redemander ; la stable sur décision |
| Mémoire et recherche d'appareils | Deux étapes de plus, avant l'analyse de sécurité |
| Menu | Le même à l'écran et dans l'administration, dont la disposition est refaite |
| Installer un module avant les profils | Toute personne devant l'écran, avec le code d'administration ; elle devient administrateur au passage aux profils |
| Adresses | Les filtres actuels restent, pour `http`, `websocket` et `media` |
| Identifiants | Désignés par un `id`, réutilisables par plusieurs modules, chacun avec son accord |
| Tâches à venir | Sur la même page que les tâches en arrière-plan |
| Comptes en ligne | OAuth et OpenID Connect, gérés par le core, dans le navigateur avec PKCE et une page de retour sur le site ; ni code d'appareil, ni adresse à coller |
| Connecter un compte | Seulement par l'administration, ouverte par un code QR qui autorise cette seule tâche |
| Module qui interroge le modèle lui-même | Pas maintenant ; les notifications analysées couvrent le besoin |
| Parler à Albert sans NIP | Oui, avec les modules et outils permis en mode invité |

## À décider

| Question | Quand | Ma proposition |
| --- | --- | --- |
| Une page de retour sur le site te convient-elle ? | Avant l'étape 2 | Oui : c'est la seule voie trouvée sans code à recopier |
| Google vaut-il son effort ? | Étape 2, après un essai | iCal d'abord pour l'agenda ; la connexion complète si tu veux Gmail |
| Numéro d'application Microsoft : commun, ou un par personne ? | Étape 2 | Commun, avec la possibilité de mettre le sien |

## Plus tard

Repris de [PLAN.md](PLAN.md), sans changement :

- reconnaissance par la voix, puis par le visage ;
- publication par la CI ;
- image Raspberry Pi.

**Reste de la 0.15, à finir sans attendre :** les essais sur le mini PC listés dans [PLAN.md](PLAN.md#18-média) (enceinte Bluetooth, boutons de l'EMEET, vidéo en 1080p, entrée ligne, partage depuis Windows et macOS, une heure de radio), et les points manquants des icônes du clavier sur un petit écran.
