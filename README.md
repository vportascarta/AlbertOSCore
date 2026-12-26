# AlbertOS

Un assistant vocal pour la maison, sur un écran tactile, avec les services que tu choisis. Écrit en Rust.

![Page de repos : le visage d'Albert, l'heure et les widgets de la maison](docs/images/repos.png)

Tu parles ou tu écris ; Albert répond, affiche ce qu'il a trouvé et agit sur la maison. Le modèle de langage et la voix tournent sur ton réseau, ou chez un fournisseur en ligne si tu le préfères.

## Ce qu'il sait faire

- **Converser**, à la voix ou au clavier, avec Ollama, Claude, OpenAI, OpenRouter, Gemini ou un service compatible. Il réécoute de lui-même quand il pose une question.
- **Montrer** ses réponses : valeurs, courbes, tableaux, chronologies, images et boutons.
- **Piloter la maison** par Home Assistant. Serrures, alarmes et garages attendent toujours un toucher à l'écran.
- **Se souvenir pour toi** : minuteurs, rappels, et vérifications régulières faites en silence, qui ne te préviennent que s'il y a quelque chose à faire.
- **S'étendre** par des modules WebAssembly isolés, en Rust, JavaScript, TypeScript ou Python, qui ne joignent que les adresses que tu approuves.
- **Trier ce qui arrive** : les notifications d'un module sont affichées, gardées en silence, ou analysées par Albert selon ta consigne.
- **Se régler** à l'écran ou depuis un navigateur, avec un historique que l'on peut chercher et effacer.

![Une conversation avec ses widgets](docs/images/conversation.png)

## Deux façons de l'utiliser

| | Application | Système complet |
| --- | --- | --- |
| Pour | Ton ordinateur sous Linux, dans une fenêtre | Un appareil au mur, qui ne fait que cela |
| Contient | Le programme | Linux minimal en lecture seule, données chiffrées si la machine a une puce TPM, mises à jour signées qui reviennent en arrière si elles échouent |

Le programme reconnaît seul dans quel mode il tourne.

## Essayer

Sans rien configurer, sur une maison imaginaire. Il faut [Rust](https://rustup.rs), un compilateur C et CMake :

```sh
mkdir AlbertOS && cd AlbertOS
git clone https://github.com/vportascarta/AlbertOSCore.git
git clone https://github.com/vportascarta/AlbertOSModules.git
git clone https://github.com/vportascarta/AlbertOSWebsite.git
cd AlbertOSCore
```

```sh
rustup target add wasm32-wasip2
```

```sh
scripts/demo.sh
```

Pour la suite, avec tes propres services ou sur un vrai appareil, suis le guide d'utilisation, dans le dépôt [AlbertOSWebsite](https://github.com/vportascarta/AlbertOSWebsite/blob/master/guide/utilisateur.md).

## Documentation

| Guide | Pour |
| --- | --- |
| [Utilisation](https://github.com/vportascarta/AlbertOSWebsite/blob/master/guide/utilisateur.md) | Installer, régler, utiliser, dépanner |
| [Créer un module](https://github.com/vportascarta/AlbertOSModules/blob/master/docs/modules.md) | Ajouter une capacité, soi-même ou avec Claude |
| [Développer le core](docs/core.md) | Construire l'image, signer et publier une version |
| [Plan](PLAN.md) | Décisions et avancement |
| [Plaquettes](docs/plaquettes.pdf) et [vidéo](https://github.com/vportascarta/AlbertOSWebsite/blob/master/site/albertos.mp4) | Le présenter |

## Trois dépôts, côte à côte

| Dépôt | Contient |
| --- | --- |
| `AlbertOSCore` | Celui-ci : le programme, l'image et le contrat des modules |
| [AlbertOSModules](https://github.com/vportascarta/AlbertOSModules) | Les modules, leur guide et un exemple par langage |
| [AlbertOSWebsite](https://github.com/vportascarta/AlbertOSWebsite) | Le site, le guide d'utilisation et le magasin de modules |

Garde-les dans le même dossier, sous ces noms : leurs scripts et ces liens se cherchent là.

## Contribuer

Lis [AGENTS.md](AGENTS.md), valable pour les personnes comme pour les agents, puis [Développer le core](docs/core.md).

## Licence

[GPLv3 seulement](LICENSE). Les projets dont AlbertOS dépend sont dans [CREDITS.md](CREDITS.md).
