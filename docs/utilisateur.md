# Guide d'utilisation

AlbertOS est un écran tactile à qui l'on parle. Il répond avec un modèle de langage que tu choisis, et pilote la maison par des modules.

- [Application ou système complet](#application-ou-système-complet)
- [Ce qu'il faut](#ce-quil-faut)
- [Installer](#installer)
- [Premier démarrage](#premier-démarrage)
- [Régler l'assistant, la voix et les modules](#régler-lassistant-la-voix-et-les-modules)
- [Au quotidien](#au-quotidien)
- [Mettre à jour](#mettre-à-jour)
- [Tes données](#tes-données)
- [Dépannage](#dépannage)

## Application ou système complet

AlbertOS s'utilise de deux façons et reconnaît seul laquelle :

| | Application | Système complet |
| --- | --- | --- |
| Pour | Ton ordinateur, dans une fenêtre | Un appareil au mur, qui ne fait que cela |
| Installation | Lancer le programme | Écrire l'image sur le disque, qui est effacé |
| Assistant, voix, modules, widgets, historique | Oui | Oui |
| Wi-Fi, heure, SSH, retour à l'usine | Dans le système de l'ordinateur | À l'écran ou dans l'administration |
| Mises à jour | En remplaçant le programme | Signées, par le réseau ou une clé USB |
| Clavier à l'écran | Non, l'ordinateur a le sien | Oui |
| Données chiffrées | Selon l'ordinateur | Oui, avec une puce TPM 2 |

**Réglages > À propos** dit dans quel mode tu es. Ce qui suit décrit le système complet ; en application, les réglages absents sont ceux que l'ordinateur gère déjà.

## Ce qu'il faut

| Élément | Détail |
| --- | --- |
| Mini PC | x86\_64 d'une dizaine d'années au plus, démarrage UEFI, Secure Boot désactivé, 2 Go de mémoire, disque de 4 Go ou plus |
| Écran | Tactile, au moins 800 × 480, en paysage. L'affichage grandit avec l'écran, et les cartes passent d'une colonne à quatre en 4K |
| Réseau | Câble Ethernet, ou Wi-Fi à puce Intel récente |
| Son | Micro et haut-parleur USB ou intégrés, pour parler. Sans eux, on écrit |
| Puce TPM 2 | Facultative. Présente, elle chiffre les données de l'appareil |
| Un modèle de langage | [Ollama](https://ollama.com) sur un ordinateur de la maison, ou un service en ligne |
| Services vocaux | Facultatifs : transcription, synthèse, mot de réveil |

L'appareil ne calcule ni le modèle ni la voix : un autre ordinateur du réseau, ou un service en ligne, s'en charge.

### Préparer les services de la maison

Sur l'ordinateur qui fera les calculs, avec Docker. Ces services n'ont ni mot de passe ni chiffrement : garde-les sur ton réseau.

```sh
# Transcription : ta parole en texte
docker run -d --restart unless-stopped -p 10300:10300 -v whisper:/data rhasspy/wyoming-whisper --model small-int8 --language fr
```

```sh
# Synthèse : la voix d'Albert
docker run -d --restart unless-stopped -p 10200:10200 -v piper:/data rhasspy/wyoming-piper --voice fr_FR-siwis-medium
```

```sh
# Mot de réveil, facultatif : ouvrir le micro sans toucher l'écran
docker run -d --restart unless-stopped -p 10400:10400 rhasspy/wyoming-openwakeword
```

Pour Ollama, télécharge un modèle qui sait appeler des outils (`ollama pull qwen3:8b`) et fais-le écouter sur le réseau avec la variable `OLLAMA_HOST=0.0.0.0`.

## Installer

Télécharge l'[image d'installation](./#version) et décompresse-la : tu obtiens `albertos-x86_64.img`.

> **Cette opération efface tout le disque du mini PC.** Vérifie deux fois le nom du disque.

1. Copie `albertos-x86_64.img` sur une clé USB.
2. Démarre le mini PC sur une autre clé contenant un Linux d'essai, par exemple Ubuntu, sans l'installer.
3. Dans les réglages du BIOS, désactive Secure Boot.
4. Ouvre un terminal et repère le disque interne :

   ```sh
   lsblk -o NAME,SIZE,MODEL
   ```

5. Écris l'image, en remplaçant `DISQUE` par ce nom, par exemple `nvme0n1` ou `sda` :

   ```sh
   sudo dd if=albertos-x86_64.img of=/dev/DISQUE bs=4M status=progress conv=fsync
   ```

6. Éteins, retire les clés et rallume. L'accueil s'affiche.

Au premier démarrage, AlbertOS crée l'espace des données sur le reste du disque et le chiffre si la machine a une puce TPM 2.

### En application, sans rien effacer

Il faut Rust ([rustup.rs](https://rustup.rs)) et le code source.

```sh
rustup target add wasm32-wasip2
```

```sh
scripts/demo.sh
```

C'est une maison imaginaire, avec un faux modèle et une fausse voix. Pour l'utiliser avec tes vrais services :

```sh
scripts/build-modules.sh ~/.local/share/albertos/modules
```

```sh
cargo run --release -p albertos
```

## Premier démarrage

1. **Langue.** Choisis la tienne dans la liste : la suite s'affiche aussitôt dans cette langue.
2. **Code d'administration.** Choisis-en un d'au moins 6 lettres ou chiffres. Il protège la page où tout se règle.
3. **Réseau.** Avec un câble déjà branché, cette étape est sautée. Sinon, choisis ton Wi-Fi. S'il n'y a ni Wi-Fi ni câble, l'écran le dit et continue tout seul dès qu'un câble répond.
4. **Son.** Choisis le haut-parleur et le micro dans leur liste, puis essaie-les : un son est joué, et ce que tu dis au micro est rejoué. Règle le volume et la sensibilité du micro avec les curseurs. Tout se change ensuite dans **Réglages > Son**.
5. **Code QR.** Scanne-le avec un téléphone du même réseau : il ouvre la page d'administration.

Le navigateur avertit que la connexion n'est pas sûre : l'appareil a fabriqué son certificat lui-même. Choisis « Avancé », puis « Continuer ». Pour vérifier que tu parles bien à ton appareil, compare l'empreinte du certificat avec celle de **Réglages > À propos**.

## Régler l'assistant, la voix et les modules

Ouvre l'adresse affichée dans **Réglages > À propos**, ou `https://albertos.local:8080` si ton réseau connaît ce nom. Rien n'est appliqué avant **Enregistrer**.

### Assistant

| Fournisseur | À remplir |
| --- | --- |
| Ollama | Adresse `http://ordinateur:11434/v1` et nom du modèle |
| Claude, OpenAI, OpenRouter, Gemini | Clé d'API et modèle. Tes demandes partent alors vers ce service, et l'écran l'indique |
| Autre service compatible OpenAI | Adresse, modèle et clé |

Un **modèle de repli** prend le relais si le premier est en panne. Les **consignes supplémentaires** décrivent ta maison ou le ton voulu.

### Voix

Donne l'adresse de chaque service : `ordinateur:10300` pour la transcription, `:10200` pour la synthèse, `:10400` pour le mot de réveil. Sans transcription, on écrit ; sans synthèse, les réponses restent à l'écran.

### Modules

Un module ajoute des capacités. Un appareil neuf n'en a aucun : **Installer un module** ajoute un fichier `.wasm`.

1. Lis ce que le module demande : les adresses qu'il veut joindre et ses outils.
2. **Autoriser ce module.** Il ne peut joindre que les adresses que tu permets.
3. Remplis ses réglages, puis choisis pour chaque outil : **Libre**, **Demander à l'écran** ou **Désactivé**.

Si le fichier d'un module change, il s'arrête et redemande ton accord.

**Home Assistant :** dans ton profil Home Assistant, page Sécurité, crée un jeton d'accès de longue durée. Colle-le dans le module avec l'adresse, puis choisis les entités visibles et commandables, par exemple `light.*, climate.salon`. **Entités affichées en permanence** choisit celles de la page de repos ; vide, elle montre les 40 premières, une carte par pièce de Home Assistant. Une entité masquée dans Home Assistant n'est ni affichée ni trouvée par l'assistant, et chaque capteur garde la précision d'affichage choisie là-bas. Les serrures, alarmes, garages et scènes demandent toujours un toucher à l'écran : l'assistant seul ne peut pas les actionner. Les scènes peuvent être libérées dans les réglages.

Pour régler un appareil depuis sa carte, ajoute-le aux **entités commandables**, sous l'outil **Commander un appareil** : `light.*, fan.*, climate.*, media_player.*, cover.*`. Une lampe à intensité variable, un ventilateur à plusieurs vitesses, un thermostat ou un lecteur ont alors leur curseur et leurs boutons. Allumée, une lampe de couleur a aussi des boutons sous son curseur, pour passer de l'intensité à la couleur ou au blanc, chaud ou froid. L'assistant sait aussi le faire : « Mets le salon en bleu. » D'autres appareils ont leurs commandes : position et inclinaison d'un volet, humidité, nombre ou liste (`humidifier.*, number.*, select.*, input_number.*, input_select.*`), aspirateur (`vacuum.*`), mise à jour (`update.*`) et alarme (`alarm_control_panel.*`). Une mise à jour et une alarme demandent toujours une confirmation. Une alarme qui exige un code se commande dans Home Assistant.

N'installe que des modules dont tu connais l'auteur : un module autorisé lit ses réglages et peut les envoyer aux adresses que tu lui as permises.

## Au quotidien

- **Parler :** touche **Parler** ou dis le mot de réveil. Reprends la parole pour couper une réponse.
- **Écrire :** la touche clavier ouvre un clavier à l'écran. Le texte apparaît au-dessus des touches et n'est envoyé qu'avec ✓.
- **Suite de la conversation :** si Albert pose une question, il réécoute tout seul. Change cela dans **Réglages > Conversation** : toujours, ou jamais.
- **Retour au repos :** une minute sans rien faire referme la conversation.
- **Sons :** deux notes qui montent disent que c'est à toi de parler, un battement discret qu'Albert réfléchit, trois notes vives qu'une action est faite, deux notes qui descendent que tu as annulé. **Réglages > Notifications > Sons** les coupe tous.
- **Historique :** relis une conversation, cherche un mot ou une date (« 23 décembre »), efface-en une ou toutes. Elles disparaissent aussi de l'administration, et Albert les oublie.
- **Boutons de confirmation :** une action sensible attend deux minutes au plus, puis s'annule.

### Minuteurs, rappels et vérifications

Demande-les en parlant ou en écrivant :

| Tu dis | Albert |
| --- | --- |
| « Mets dix minutes pour les pâtes » | Affiche un compte à rebours sous l'heure, puis sonne, avec deux secondes de pause entre chaque sonnerie, jusqu'à ce que tu l'arrêtes, une minute au plus |
| « Rappelle-moi de sortir les poubelles tous les mardis à 20 h » | Affiche et lit le rappel à l'heure dite. **Dans 10 min** le repousse |
| « Vérifie la maison toutes les heures et dis-moi s'il y a quelque chose à faire » | Travaille en silence. Une notification n'arrive que s'il y a quelque chose à signaler, et disparaît une fois le problème réglé |
| « Ajoute cinq minutes », « annule le rappel du dentiste », « qu'est-ce qui est prévu ? » | Modifie ou liste |

Les notifications s'ouvrent en touchant la pastille sous l'heure, en glissant le doigt depuis le haut de l'écran, ou en cliquant la petite barre blanche du haut. Tu y trouves aussi ce qui est à venir. **En parler** ouvre une conversation sur ce qu'une vérification a trouvé.

- **Après un arrêt ou une coupure**, les minuteurs et les rappels reprennent. Ce qui est arrivé entre-temps est annoncé comme manqué.
- **Une vérification utilise ton modèle à chaque fois.** Avec un service en ligne, elle est facturée : choisis l'intervalle en conséquence, 5 minutes au moins.
- **Une vérification peut agir** avec les outils laissés libres, comme éteindre une lampe. Une serrure attendra toujours ton toucher : la notification le dit.
- **Pour ne pas être dérangé**, choisis tes heures : voir [Ne pas déranger](#ne-pas-déranger).

### Ne pas déranger

Pendant cette période, les notifications attendent dans le volet : ni bannière, ni son, ni lecture à voix haute. Une lune s'affiche près de l'heure. Tu peux toujours parler à Albert. Dans **Réglages > Notifications**, ou dans l'administration :

- **Quand :** jamais, chaque jour entre deux heures (de 22 h à 7 h au départ), ou maintenant jusqu'à ce que tu l'arrêtes.
- **Laisser sonner minuteurs et rappels :** activé au départ, puisque tu en as choisi l'heure.
- **Éteindre l'écran :** il devient noir après 5 minutes sans toucher. Un toucher le réveille, sans actionner ce qu'il y a dessous ; ta voix ou un minuteur aussi. Il se rendort 5 minutes plus tard.

Avec le système complet, le rétroéclairage d'un écran intégré se coupe aussi. Un moniteur HDMI reste allumé et n'affiche que du noir.

### Notifications des modules

Un module peut te prévenir de lui-même, par exemple d'un rendez-vous ou d'un courriel. Pour chaque sorte de notification, choisis dans **Réglages > Notifications** ou sur la carte du module dans l'administration :

- **Afficher et sonner.**
- **Garder en silence :** elle t'attend dans le volet.
- **Analyser avec l'assistant :** il la lit avec ta consigne, comme « Dis-moi si je dois répondre, ignore les publicités », et n'affiche que ce qui compte. Il utilise ton modèle, 12 fois par heure au plus.
- **Ne rien montrer.**

Un courriel peut contenir un piège destiné à l'assistant. L'analyse le traite comme un simple texte et n'a pas accès aux outils. Ne lui permets les outils, dans l'administration, que pour une source que toi seul alimentes.

### Arranger la page de repos

**Réglages > Widgets > Déplacer les widgets**, puis glisse chaque widget. L'œil barré le masque. **Terminé** garde la disposition.

Dans **Réglages > Widgets**, l'interrupteur d'un module suit ses widgets : il s'éteint avec le dernier et se rallume avec le premier.

### Réglages de l'écran

| Page | Pour |
| --- | --- |
| Widgets | Afficher, masquer, déplacer |
| Conversation | Réécoute et historique |
| Notifications | Sons, lecture à voix haute, ne pas déranger et écran éteint, choix pour chaque sorte de notification |
| Son | Micro et haut-parleur, volume et sensibilité, avec essai |
| Thèmes | Dix thèmes, cinq sombres et cinq clairs ; animations réduites |
| Langue | Français, anglais, espagnol, italien ou portugais, pour l'écran, la voix, les réponses et le journal. Aussi à l'accueil, et dans la page d'administration, sous Écran |
| Réseau (système complet) | Adresses et Wi-Fi |
| Date et heure | Fuseau ; en système complet, heure automatique ou à la main |
| Mise à jour (système complet) | Chercher, installer, installer la nuit |
| À propos | Adresse et code d'administration, version, retour à l'usine |

## Mettre à jour

En application, reconstruis ou remplace le programme. Pour le système complet :

- **Par le réseau :** un bouton dans **Réglages > Mise à jour**. **Installer la nuit** le fait tout seul vers 3 h 30.
- **Adresse des versions :** l'image l'a en général déjà. Change-la dans la page d'administration, page **Appareil** ; vide, l'appareil ne cherche plus.
- **Par clé USB, sans Internet :** télécharge la [mise à jour](./#version) et copie `albertos-x86_64-VERSION.raucb` à la racine d'une clé FAT32, exFAT ou ext4, sans le renommer. Branche-la : la mise à jour est proposée dans **Réglages > Mise à jour**.

L'appareil refuse une version non signée par le fabricant de ton image, et toute version plus ancienne. Si la nouvelle ne démarre pas bien, il revient seul à la précédente. Tes réglages sont conservés.

## Tes données

- Tout reste sur l'appareil, sauf ce que tu envoies à un service en ligne que tu as choisi.
- Le son du micro n'est jamais gardé.
- L'historique garde le texte et les widgets, sans photo ni bouton. **Garder l'historique** désactivé efface les conversations et n'en garde plus.
- Le journal garde les 20 000 derniers échanges des modules, pour dépanner. L'état de ta maison peut y paraître. **Effacer conversations et journal**, dans l'administration, vide les deux, après confirmation. Une suppression faite à l'écran n'y touche pas.
- Avec une puce TPM, le disque retiré ou copié est illisible. L'appareil entier, lui, démarre sans rien demander : quelqu'un qui l'emporte garde accès à ce qu'il affiche.

**Donner ou vendre l'appareil :** **Réglages > À propos > Réinitialiser l'appareil** efface réglages, conversations, jetons, modules ajoutés, Wi-Fi et clés SSH. La version du système reste la même.

## Dépannage

| Problème | Que faire |
| --- | --- |
| Code d'administration oublié | Il s'affiche dans **Réglages > À propos** |
| « Trop d'essais » à l'entrée | Attends le délai indiqué, de 30 secondes à 15 minutes |
| La page d'administration ne s'ouvre pas | AlbertOS est-il lancé ? Même réseau ? Adresse commençant par `https://` ? Compare avec **À propos** |
| Le bouton Parler est grisé | Aucune transcription n'est réglée dans **Voix** |
| Un micro, un écran ou un disque n'est pas reconnu | Dans la page d'administration, ouvre **Matériel**, puis **Copier le rapport** pour demander de l'aide |
| Albert n'entend rien | Dans **Réglages > Son**, essaie le micro, monte la sensibilité, puis un autre périphérique de la liste |
| « Le service a refusé la demande » | Vérifie l'adresse, le nom du modèle et la clé dans **Assistant** |
| Une réponse est lente ou fausse | Administration, **Conversations** : chaque étape y est, avec sa durée |
| Un module est « En panne » | Son message est sur sa carte ; le détail est dans **Journal** |
| Une vérification programmée ne dit rien | C'est normal s'il n'y a rien à signaler. Administration, **Rappels et tâches** > **Lancer maintenant**, puis lis le résultat dans **Conversations** |
| Une mise à jour est refusée | Fichier d'une autre source, plus ancien, ou renommé |

Pour aller plus loin, ouvre SSH dans **Appareil** avec ta clé publique, puis `ssh root@adresse`. SSH donne tous les droits : referme-le ensuite.
