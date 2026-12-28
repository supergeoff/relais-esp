# board-esp

Ce dépôt contient le firmware Rust d'un badge vocal sur la carte Waveshare ESP32-S3-Touch-AMOLED-1.75C. On parle au badge, l'application Android RELAIS (dépôt `application relais`) mène l'appel avec Open WebUI, et le badge affiche la phrase comprise et la réponse sur sa dalle ronde de 466 pixels. L'interface est écrite avec Slint, et les mêmes écrans tournent dans un simulateur web.

## Structure

| Dossier | Contenu |
| --- | --- |
| `src/` (racine) | Firmware : esp-hal, codecs audio, Bluetooth, Wi-Fi, mise à jour, veille |
| `ui/` | Fichiers `.slint` de l'interface |
| `model/` | Logique du badge et de ses écrans, sans matériel |
| `board-web/` | Simulateur : les mêmes écrans compilés en WebAssembly |
| `bootloader/` | Chargeur de démarrage ESP-IDF et sa compilation |
| `host-tests/records/` | Tests sur ordinateur des écritures en flash |
| `scripts/` | Simulateur web, émulateur, publication, bips |
| `tools/esp32sim/` | Révision et correctif de l'émulateur esp32sim |
| `docs/` | `plan.md`, les spécifications de phases et celle du badge |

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

**Alertes.** Le badge annonce par un bip une question du modèle, une autorisation d'outil ou une réponse finie d'Open WebUI ([spécification](docs/superpowers/specs/2026-12-27-alertes-badge-design.md)).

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

## Compiler et flasher

Prérequis : la chaîne Rust Xtensa d'espup avec son environnement chargé (`~/export-esp.sh`), et `espflash` 4.7.0 dans le `PATH`. Depuis la racine du dépôt, carte branchée en USB :

```
CARGO_TARGET_DIR=$HOME/.cache/board-esp-mac-build cargo +esp run --release
```

La commande compile, puis flashe le firmware avec `bootloader/bootloader.bin` et la table `partitions.csv`, et affiche le journal série. Le [bootloader](bootloader/README.md) ne revérifie pas l'image au réveil du sommeil profond. Il se flashe seulement par USB : une mise à jour à distance ne le remplace pas.

## Lancer le simulateur web

Prérequis : Rust 1.100.1 avec la cible `wasm32-unknown-unknown`, et `wasm-bindgen-cli` dans la version indiquée par `board-web/Cargo.lock` (le script la rappelle si elle diffère).

```
scripts/web.sh
```

Le script compile la page puis la sert sur `http://127.0.0.1:8765/`. Les écrans, la navigation et la logique sont ceux du firmware. Le téléphone, le Wi-Fi et les mises à jour sont simulés par la page, et le micro vient de celui du navigateur.

La page est le simulateur du badge, avec un téléphone fictif ou le relais du Mac (dépôt `application relais`). Avec le téléphone fictif, les boutons « Alerte à simuler » font arriver sur le badge une question, une autorisation (courte, longue ou coupée), une réponse finie, trois questions à la suite, ou traitent la demande ailleurs. La liste « Panne à simuler » s'applique aussi aux réponses données à une alerte. Les réseaux sont fictifs : `demo` (ouvert), `Voisin` (protégé, mot de passe `demo1234`) et `Bureau` (non pris en charge).

## Lancer le firmware dans esp32sim

[esp32sim](https://github.com/mikroverk/esp32sim) (licence MIT) émule l'ESP32-S3 et exécute le firmware compilé, contrairement au simulateur web. C'est une dépendance de développement : le script la récupère et la compile dans `~/.cache/board-esp-esp32sim`, et ce dépôt ne garde que sa révision et notre correctif qui ajoute la carte 1.75C.

Prérequis : Git, Rust 1.100.1 pour l'émulateur, la chaîne Rust Xtensa d'espup avec son environnement chargé (`~/export-esp.sh`), et `espflash` 4.7.0 dans le `PATH`. Le premier lancement a besoin du réseau.

```
scripts/esp32sim.sh --tft-png ecran.png
```

La commande émule 10 secondes, ce qui a pris environ 40 secondes sur un Mac, puis écrit l'image de la dalle dans `ecran.png`. Les options suivantes sont transmises à l'émulateur, par exemple `--max-seconds 20` ou un fichier de touchers avec `--script`. L'option `--build` s'arrête avant l'émulation. Les ROM de démarrage de la puce sont téléchargées depuis [espressif/esp-rom-elfs](https://github.com/espressif/esp-rom-elfs) (licence Apache-2.0), et elles ne sont pas dans ce dépôt.

Le firmware est compilé avec la feature `sim`, qui saute le démarrage du Bluetooth parce qu'il bloque dans l'émulateur. Avec une flash vide, l'écran demande d'ouvrir RELAIS pour associer le téléphone. Le son n'est pas émulé, et le réveil de veille n'a pas été essayé.

Pour changer de version, remplacez la ligne `rev` de `tools/esp32sim/upstream` par le commit voulu, puis relancez le script. Il s'arrête avec un message si le correctif ne s'applique plus.

## Lancer les tests sur le Mac

La configuration de la racine vise Xtensa. Les tests se lancent donc depuis un dossier extérieur au dépôt, en donnant le chemin des manifestes. Les tests de `model/` demandent la feature `std`, ceux de `board-web/` et de `host-tests/records/` n'en demandent aucune :

```
CARGO_TARGET_DIR=$HOME/.cache/board-esp-host cargo +1.100.1 test --manifest-path <dépôt>/model/Cargo.toml --features std
CARGO_TARGET_DIR=$HOME/.cache/board-esp-host cargo +1.100.1 test --manifest-path <dépôt>/board-web/Cargo.toml
CARGO_TARGET_DIR=$HOME/.cache/board-esp-host-records cargo +1.100.1 test --release --manifest-path <dépôt>/host-tests/records/Cargo.toml
```

Les deux scripts de la page ont leurs tests : `node --test board-web/www/*.test.mjs`.

## Pour aller plus loin

Le plan et les objectifs sont dans `docs/plan.md`, et chaque phase a sa spécification dans `docs/phases/`. Le badge est décrit dans [sa spécification](docs/superpowers/specs/2026-12-22-badge-vocal-design.md). La publication d'une version passe par `scripts/release.sh`. La démonstration des composants de la carte reste disponible à l'étiquette Git `poc-0.6.1`, et son tour de deux minutes est décrit dans [docs/archive/demo.md](docs/archive/demo.md).
