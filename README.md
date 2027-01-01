# board-esp

Ce dépôt contient le firmware d'un badge vocal sur la carte Waveshare ESP32-S3-Touch-AMOLED-1.75C, écrit en [Blood](https://github.com/anomalyco/blood). On parle au badge, l'application Android relais mène l'appel avec le serveur de conversation, et le badge affiche la phrase comprise et la réponse sur sa dalle ronde de 466 pixels. L'interface est décrite avec le paquet `ui` de Blood, et les mêmes écrans tournent dans un simulateur web.

## Structure

| Dossier | Contenu |
| --- | --- |
| `badge/` | Logique du badge, sans matériel |
| `scene/` | Écrans, moteur de dessin, lettres, tactile et défilement |
| `flash/`, `net/`, `ble/`, `aes/` | Écritures en flash, réseau et mise à jour, hôte Bluetooth, chiffrement AES |
| `chip/`, `board/` | Démarrage, noyau, pilotes et radio, puis les images qui les assemblent |
| `sim/`, `web/` | Simulateur web : téléphone fictif, relais, serveur de la page, puis le programme qui le lance |
| `tool/` | Construction du firmware, émulateur, publication, contrôles, sons |
| `trials/` | Tests du badge entier et parcours facultatif de la page dans Chromium |
| `bootloader/` | Chargeur de démarrage ESP-IDF et sa compilation |
| `certs/` | Certificats racine épinglés |
| `scripts/` | Deux lanceurs : la page du simulateur et le contrôle avant envoi |
| `tools/esp32sim/` | Révision et correctif de l'émulateur esp32sim |
| `docs/` | `plan.md`, les spécifications de phases, celles du badge et celle du portage (`docs/blood/`) |

## Utiliser le badge

| Geste | Effet |
| --- | --- |
| PWR, deux appuis en une demi-seconde | Ouvre le micro, en coupant la voix si elle parle |
| PWR, un appui | Ferme le micro et envoie la phrase. Micro fermé, il allume seulement l'écran |
| BOOT | Jette la phrase en cours, coupe la voix, ou prépare une nouvelle conversation |
| Glissement horizontal | Ouvre la liste des conversations, ou referme l'écran consulté |
| Glissement vers le haut | Ouvre les derniers messages |
| Glissement vers le bas | Ouvre les réglages |
| Appui long sur la réponse | La fait dire, quand elle n'a été qu'écrite |

**Alertes.** Le badge annonce par un bip une question du modèle, une autorisation d'outil ou une réponse finie du serveur de conversation ([spécification](docs/superpowers/specs/2026-12-27-alertes-badge-design.md)).

| Geste sur une alerte | Effet |
| --- | --- |
| Toucher | Ouvre la demande ou la conversation. Un choix, « Autoriser » et « Refuser » se font ensuite au toucher |
| PWR, deux appuis | Répond à la voix à une question ou à un message. Il n'autorise jamais rien |
| BOOT | Ignore l'alerte, qui reste en attente dans la liste des conversations |

L'accueil affiche le nombre de demandes en attente, et elles sont en tête de la liste.

**Association.** Un badge sans téléphone affiche « Ouvre RELAIS et touche Associer », puis un code à six chiffres à saisir sur le téléphone. Un badge associé n'accepte que ce téléphone. Pour en changer, il faut toucher « Oublier le téléphone » dans les réglages.

**Bips et voix.** Trois bips marquent l'ouverture du micro, l'envoi et l'annulation. L'application choisit où les entendre (aucun, badge, téléphone) et où la réponse est lue (silence, badge, téléphone). Le micro et le haut-parleur du badge ne fonctionnent jamais en même temps.

**Wi-Fi et mise à jour.** La voix passe par le Bluetooth. Le Wi-Fi ne sert qu'à la mise à jour : il s'allume sur les pages « Wi-Fi » et « Mise à jour » des réglages, et se coupe quand on les quitte. Il s'allume aussi au premier démarrage d'une version installée à distance, pour l'autotest. Le réseau et son mot de passe se saisissent sur le badge.

**Veille.** Le badge s'endort après 15 secondes sans activité, ou 2 minutes sur les pages Wi-Fi et mise à jour et tant qu'aucun téléphone n'est associé. Il ne dort pas quand il est branché en USB. PWR, BOOT et le toucher le réveillent, et deux appuis sur PWR ouvrent aussi le micro. En veille profonde, le second appui peut se perdre pendant le démarrage : il faut alors refaire le geste. Associé à un téléphone, il dort en veille légère, écran éteint et Bluetooth ouvert, avec un intervalle de liaison allongé : une alerte rallume l'écran. Après 10 minutes sans liaison, ou sans téléphone associé, il passe en veille profonde. Branché pendant qu'il se repose, il peut mettre jusqu'à une minute à répondre en USB, et un toucher le réveille aussitôt.

## Maquettes

Les écrans du badge et la page du simulateur sont dans `design/board-esp.bleed`, qui s'ouvre avec [Bleed](https://github.com/anomalyco/bleed). Le code fait foi : un changement d'écran se reporte dans ce fichier. Les couleurs, la feuille de style et la police viennent de [Stack UI](https://github.com/supergeoff/stack-ui), version épinglée dans `sim/package.blood` et `scene/package.blood`.

## Installer

Le projet est figé sur Blood 0.0.28. Installez Blood avec l'installateur décrit dans [son dépôt](https://github.com/anomalyco/blood), puis la version du projet :

```
blood toolchain install 0.0.28
```

Sur un clone neuf, récupérez les paquets **avant toute autre commande**, depuis la racine du dépôt :

```
blood pkg fetch
```

Puis les outils du firmware :

```
blood run tool.main -- setup
```

La commande télécharge le Clang et les binutils Xtensa d'Espressif, `espflash` 4.7.0, les bibliothèques radio fermées et les fichiers de la ROM, à des versions figées dont elle vérifie l'empreinte, puis compile l'émulateur. Tout va dans `~/.cache/board-esp-blood-tools` (ou sous `XDG_CACHE_HOME`). Prérequis : Git, `curl`, `tar`, le réseau, et Cargo pour la seule compilation d'esp32sim, qui est un programme Rust. Les machines prises en charge sont Linux x86-64 ou arm64 et macOS arm64.

## Construire et vérifier

```
blood check
blood lint
blood test
blood build
blood build web.main -o build/sim-server
blood run tool.main -- firmware
```

- Suite rapide : `blood test --skip-tag verify`.
- Tests longs : tout test qui utilise le paquet `verify` porte `@tag("verify")`. Il se joue quand on touche au code qu'il protège : `blood test --tag verify --timeout 180 <fichier ou paquet>`.

`blood build` produit `board_esp`, le même programme que `blood run tool.main`. La dernière commande écrit dans `build/` l'ELF, l'image d'application `board-esp.bin` et l'image complète de la flash. `blood run tool.main -- check-tree` refuse un fichier qui n'a pas sa place dans le dépôt, et un marqueur de travail inachevé ou de raccourci laissé dans le code.

## Lancer le firmware dans esp32sim

[esp32sim](https://github.com/mikroverk/esp32sim) (licence MIT) émule l'ESP32-S3 et exécute le firmware compilé, contrairement au simulateur web. C'est une dépendance de développement : ce dépôt ne garde que sa révision et notre correctif qui ajoute la carte 1.75C.

```
blood run tool.main -- emulate --tft-png build/ecran.png
```

La commande construit le firmware dans `build/sim/`, émule 10 secondes, puis écrit l'image de la dalle dans `build/ecran.png`. Les options sont transmises à l'émulateur, par exemple `--max-seconds 20` ou un fichier de touchers avec `--script`. `emulate --build` s'arrête avant l'émulation. Les ROM de démarrage de la puce sont téléchargées depuis [espressif/esp-rom-elfs](https://github.com/espressif/esp-rom-elfs) (licence Apache-2.0), et elles ne sont pas dans ce dépôt.

Le firmware est alors construit pour l'émulateur, qui n'a pas le Bluetooth. Le son n'est pas émulé, et le réveil de veille n'a pas été essayé.

Une mise à jour complète se répète aussi dans l'émulateur, depuis un serveur local : `good` installe une image qui se valide, `broken` une image dont l'autotest échoue et que le chargeur rejette.

```
blood run tool.main -- update-test good
blood run tool.main -- update-test broken
```

`blood run tool.main -- update-test refusals` place le badge devant des serveurs qui choisissent une suite, un groupe ou une version que le badge n'a pas offerts : il doit refuser chacun aussitôt. Tous les essais `update-test` écoutent sur le port 443 de la machine : il doit être libre, et Linux le réserve d'ordinaire à root.

Pour changer de version de l'émulateur, remplacez la ligne `rev` de `tools/esp32sim/upstream` par le commit voulu, puis relancez `setup`. Il s'arrête avec un message si le correctif ne s'applique plus.

## Lancer le simulateur web

```
scripts/web.sh
```

La commande compile puis sert la page sur `http://127.0.0.1:8765/`, la seule adresse que le relais accepte. Le badge simulé tourne dans ce serveur : les écrans, la navigation et la logique sont ceux du firmware. Le téléphone, le Wi-Fi et les mises à jour sont simulés, et le micro vient de celui du navigateur.

La page est le simulateur du badge, avec un téléphone fictif ou le relais du Mac. Avec le téléphone fictif, les boutons « Alerte à simuler » font arriver sur le badge une question, une autorisation (courte, longue ou coupée), une réponse finie, trois questions à la suite, ou traitent la demande ailleurs. La liste « Panne à simuler » s'applique aussi aux réponses données à une alerte. Les réseaux sont fictifs : `demo` (ouvert), `Voisin` (protégé, mot de passe `demo1234`) et `Bureau` (non pris en charge).

## Parcours facultatif dans Chromium

```
blood run trials.walk.main -- <chemin de Chromium>
```

Le programme parcourt la page dans un Chromium sans fenêtre, avec un relais de remplacement ; sans chemin, il cherche Chromium dans le `PATH`. Il se lance à la main et ne fait pas partie des tests. Les essais qui demandent la carte sont dans `docs/carte.md`.

## Flasher la carte

Carte branchée en USB, depuis la racine du dépôt, après `blood run tool.main -- firmware` :

```
~/.cache/board-esp-blood-tools/espflash/espflash flash --monitor --chip esp32s3 --bootloader bootloader/bootloader.bin --partition-table partitions.csv --erase-parts otadata --target-app-partition ota_0 build/firmware.elf
```

La commande flashe le firmware avec le [chargeur de démarrage](bootloader/README.md) et la table `partitions.csv`, puis affiche le journal série. Le chargeur ne revérifie pas l'image au réveil du sommeil profond. Il se flashe seulement par USB : une mise à jour à distance ne le remplace pas.

## Publier une version

La version se lit dans `board/package.blood`. `net/net.blood`, que le badge compare aux versions publiées, et `START` de `sim/board.blood` portent la même : la construction refuse un écart du premier, `blood test` un écart du second. `NEXT`, à côté de `START`, est la version que le simulateur propose : la mineure suivante.

```
blood run tool.main -- release --dry-run
blood run tool.main -- release
```

La commande exige un arbre Git propre, un commit poussé, une étiquette libre et une confirmation. Elle pousse ensuite l'étiquette `v<version>`, et le workflow `release` de GitHub Actions joue les tests rapides, compile le firmware et publie la release avec les notes de l'étiquette. `--dry-run` s'arrête avant l'étiquette, et `blood run tool.main -- release-image` compile l'image publiée sur la machine.

Le contrôle des données personnelles est facultatif et se lance à la main. Il cherche dans l'historique les mots de `~/.config/board-esp/private-words`, une expression régulière étendue par ligne, gardés hors du dépôt :

```
blood run tool.main -- check-private
```

## Pour aller plus loin

Le plan et les objectifs sont dans `docs/plan.md`, et chaque phase a sa spécification dans `docs/phases/`. Le badge est décrit dans [sa spécification](docs/superpowers/specs/2026-12-22-badge-vocal-design.md), et le passage de Rust à Blood dans [la spécification du portage](docs/blood/SPEC.md). La version Rust reste à l'étiquette Git `pre-blood`. La démonstration des composants de la carte reste disponible à l'étiquette `poc-0.6.1`, et son tour de deux minutes est décrit dans [docs/archive/demo.md](docs/archive/demo.md).
