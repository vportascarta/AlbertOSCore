# AlbertOS

Un assistant vocal pour la maison, sur un écran tactile, avec les services que tu choisis. Écrit en Rust.

https://albertos.nivtech.app

![Page de repos : le visage d'Albert, l'heure et les widgets de la maison](docs/images/repos.png)

Tu parles ou tu écris ; Albert répond, affiche ce qu'il a trouvé et agit sur la maison. Le modèle de langage tourne sur ton réseau, ou chez un fournisseur en ligne si tu le préfères. La voix peut rester dans l'appareil.

## Ce qu'il sait faire

- **Converser**, à la voix ou au clavier, avec Ollama, Claude, OpenAI, OpenRouter, Gemini ou un service compatible. Il réécoute de lui-même quand il pose une question.
- **Parler sans serveur** : mot de réveil, compréhension et voix peuvent tourner dans l'appareil, sans Internet une fois les modèles téléchargés. Ton propre mot de réveil s'ajoute, et une oreille à l'écran coupe l'écoute d'un toucher.
- **Montrer** ses réponses : valeurs, courbes, tableaux, chronologies, images et boutons.
- **Piloter la maison** par Home Assistant, avec une carte par pièce : lampes, stores, chauffage, musique, capteurs. Serrures, alarmes et garages attendent toujours un toucher à l'écran.
- **Ranger ses widgets** sur plusieurs pages, que l'on glisse du doigt ou que l'on demande à la voix.
- **Se faire entendre comme il faut** : la voix et les notifications ont chacune leur volume, se superposent, et un minuteur sonne toujours.
- **Se souvenir pour toi** : minuteurs, rappels, et vérifications régulières faites en silence, qui ne te préviennent que s'il y a quelque chose à faire.
- **S'étendre** par des modules WebAssembly isolés, en Rust, JavaScript, TypeScript ou Python, qui ne joignent que les adresses que tu approuves.
- **Trier ce qui arrive** : les notifications d'un module sont affichées, gardées en silence, ou analysées par Albert selon ta consigne.
- **Se régler** à l'écran ou depuis un navigateur, en cinq langues, avec un historique que l'on peut chercher et effacer.
- **S'expliquer** : chaque demande se relit étape par étape, avec les durées et les tokens consommés.

![Une conversation avec ses widgets](docs/images/conversation.png)

## Deux façons de l'utiliser

| | Application | Système complet |
| --- | --- | --- |
| Pour | Ton ordinateur sous Linux, dans une fenêtre | Un appareil au mur, qui ne fait que cela |
| Contient | Le programme | Linux minimal en lecture seule, données chiffrées si la machine a une puce TPM, mises à jour signées qui reviennent en arrière si elles échouent |

Le programme reconnaît seul dans quel mode il tourne.

## Essayer

Sans rien configurer, sur une maison imaginaire. Il faut [Rust](https://rustup.rs), un compilateur C, CMake, `pkg-config` et les en-têtes d'ALSA (`libasound2-dev` sous Debian et Ubuntu) :

```sh
mkdir AlbertOS && cd AlbertOS
git clone https://github.com/vportascarta/AlbertOSCore.git
git clone https://github.com/vportascarta/AlbertOSModules.git
cd AlbertOSCore
```

```sh
rustup target add wasm32-wasip2
```

```sh
scripts/demo.sh
```

Pour la suite, avec tes propres services ou sur un vrai appareil, suis le guide d'utilisation, sur le site d'AlbertOS.

## Documentation

| Guide | Pour |
| --- | --- |
| [Créer un module](https://github.com/vportascarta/AlbertOSModules/blob/master/docs/modules.md) | Ajouter une capacité, soi-même ou avec Claude |
| [Développer le core](docs/core.md) | Construire l'image, signer et publier une version |
| [Plan](PLAN.md) | Décisions et avancement |
| [Plaquettes](docs/plaquettes.pdf) | Le présenter |

## Deux dépôts, côte à côte

| Dépôt | Contient |
| --- | --- |
| `AlbertOSCore` | Celui-ci : le programme, l'image et l'API des modules |
| [AlbertOSModules](https://github.com/vportascarta/AlbertOSModules) | Les modules, leur guide et un exemple par langage |
| https://albertos.nivtech.app | Le site, le guide d'utilisation et le magasin de modules |

Garde les deux dépôts dans le même dossier, sous ces noms : leurs scripts se cherchent là.

## Contribuer

Lis [AGENTS.md](AGENTS.md), valable pour les personnes comme pour les agents, puis [Développer le core](docs/core.md).

## Licence

[GPLv3 seulement](LICENSE). Les projets dont AlbertOS dépend sont dans [CREDITS.md](CREDITS.md).
