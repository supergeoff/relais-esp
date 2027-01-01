# Portage de board-esp en Blood : spécification

Version de référence : commit `709e17f` (1.2.0). Blood est figé à la version 0.0.28 (`c3b7430d145ebedb7248e0b92a86780d14c8c211`).

## 1. Périmètre

Sont portés : le firmware, le modèle partagé, l'interface, le simulateur web, les scripts, les tests et le banc d'équivalence.

Sont abandonnés, et restent dans l'historique Git : `reference-c/`, `vendor/esp-hal-co5300/`, l'exécution du badge en WebAssembly dans le navigateur.

Le portage n'ajoute aucune fonctionnalité. Il reproduit les bugs connus et les liste dans le rapport pour une correction ultérieure.

## 2. Comportements

L'inventaire compte 898 comportements numérotés. Il fait foi, avec le code d'origine en cas de doute.

| Préfixe | Nombre | Fichier |
|---|---:|---|
| BDG | 248 | `inventaire/badge.md` |
| NET, BLE, STO | 219 | `inventaire/reseau.md` |
| HW, CLI | 213 | `inventaire/materiel.md` |
| UI, WEB | 218 | `inventaire/interface.md` |

Un comportement OBLIGATOIRE a au moins un cas au banc ou un essai sur la carte. Un comportement INTERNE peut être réalisé autrement. Les bugs apparents listés à la fin de chaque inventaire sont des comportements à reproduire.

## 3. Écarts acceptés

1. **Couches système.** Les délais internes, la consommation, les priorités et les messages de journal peuvent différer, car les bibliothèques Rust disparaissent. Les bugs de ces bibliothèques ne sont pas reproduits. Ceux du code du dépôt le sont.
2. **Simulateur web.** La page est rendue par un serveur Blood local avec htmx. Le badge simulé tourne dans ce serveur, et le serveur parle lui-même au relais du Mac (`ws://127.0.0.1:8766/badge`). Les réglages, états et textes visibles restent les mêmes. Les 17 exports WebAssembly n'ont plus d'équivalent direct, mais leurs effets restent testés.
3. **Commandes.** Les scripts deviennent des commandes d'un seul programme Blood, avec les mêmes options, codes de sortie et messages, sauf ceux qui parlent de Cargo ou de wasm-bindgen.
4. **Performance.** L'affichage ne doit pas être visiblement plus lent. Ce point se juge sur la carte.

Un écart découvert pendant le portage et absent de cette liste compte comme un échec du module.

## 4. Compatibilité obligatoire

- **Bluetooth** : UUID, ordre des services, handles, propriétés, format des messages et appairage inchangés. L'application relais n'est pas modifiée.
- **Flash** : même table de partitions et même format `sequential-storage` pour le Wi-Fi, la mémoire et l'association. La mise à jour depuis la 1.2.0 garde ces données, et le retour à la 1.2.0 aussi.
- **Mise à jour** : même dépôt, même nom de fichier publié (`board-esp.bin`), même taille d'emplacement (4 Mio), autotest de 90 s et retour arrière.
- **Chargeur de démarrage** : `bootloader/bootloader.bin` inchangé.

## 5. Interface

- La scène est décrite avec le paquet officiel `ui`, par sa surface sans fenêtre, sans carte graphique et sans code natif compilé.
- Un moteur logiciel en Blood dessine la liste de rectangles et de textes produite par `ui`, en RGB565.
- L'objectif est zéro pixel d'écart sur les 69 captures de référence. Quand la mise en page de `ui` ne donne pas la position exacte, la scène fixe elle-même la position.
- Les lettres viennent d'un fichier de données extrait une fois de Slint. Un nouveau caractère demande de refaire ce fichier.
- Le défilement garde l'inertie de l'original (UI-185), écrite dans la scène si celle de `ui` diffère.

## 6. Firmware

Aucun fichier C et pas d'ESP-IDF dans le firmware. Le démarrage en Blood est prouvé dans l'émulateur avec le chargeur du dépôt.

| Couche | Réalisation |
|---|---|
| Entrée, vecteurs, changement de tâche, accès aux registres | assembleur et LLVM IR écrits par l'outil de construction en Blood |
| Noyau, pilotes, stockage, IP, WPA2, hôte Bluetooth | Blood |
| TLS 1.3 et certificats | paquet officiel `tls` |
| Radio | bibliothèques fermées d'Espressif, seule dépendance native |
| Fonctions de la ROM et `libgcc` | celles de la puce et de sa chaîne de compilation |

Bibliothèques fermées admises : `libpp`, `libnet80211`, `libcore`, `libphy`, `libbtbb`, `libbtdm_app`, et celles que ces bibliothèques exigent à la liaison. `libwpa_supplicant` et `libmbedcrypto`, qui sont du C ouvert, ne sont pas admises. L'outil de construction les télécharge à une révision fixe et vérifie leur empreinte. Elles ne sont pas commitées.

### Règles de compilation prouvées

1. Émettre l'IR avec `BLOOD_CPU=-mno-simd128 blood build <entrée> --emit ir --target wasm32-unknown-unknown`. L'entrée `main` doit appeler chaque fonction exportée.
2. Adapter l'IR : cible et disposition mémoire Xtensa, retrait de `target-features`, `target-cpu`, `frame-pointer` et `thread_local`, `private` en `internal`, tas et pages fournis par le firmware.
3. Retirer du runtime `memcpy`, `memmove` et `memset`, qui s'appelleraient eux-mêmes, et utiliser ceux de la ROM.
4. Compiler avec le Clang d'Espressif 22.1.4, `-fno-vectorize -fno-slp-vectorize`. La version 20 échoue.
5. Ne jamais décaler l'adresse d'un symbole pour en garder les bits hauts : ce Clang compile mal cette forme.
6. Placer code et constantes dans des pages de flash distinctes : ils partagent la même table de pages.
7. À l'entrée, remettre à zéro les fenêtres de registres et préparer la zone de sauvegarde sous la pile.
8. Compiler sans les registres booléens (`-bool`), sauf `boot.ll` et `radio.ll` dont l'assembleur les nomme et qui n'ont aucun vecteur : Clang relit la première voie d'une comparaison de vecteurs pour toutes les autres. `tool` refuse un vecteur dans ces deux modules et un registre booléen déplacé dans les autres.
9. Compiler pour la taille (`minsize optsize`), sauf la scène, `ui`, le noyau, les pilotes et le paquet `aes`. Sans cela, l'image dépasse l'emplacement de 4 Mio.
10. Réunir en un module les fragments d'IR qui définissent la scène, avec `ld.lld --plugin-opt=emit-llvm` : Blood les répartit selon toute l'image et Clang n'intègre rien d'un module à l'autre. Sans cela, le dessin perd jusqu'à 14 %.
11. Faire appeler par l'AES-GCM de `std.crypto` celui du paquet `aes` (`tool/swap.blood`) : Clang découpe ses vecteurs de 256 bits en octets, et une mise à jour durait près de dix fois plus longtemps. `tool` refuse l'image si le corps d'une fonction remplacée, ou d'une fonction qui tient ses clés ou ses tables, a changé d'un caractère. Cet AES lit une table à des indices secrets, ce que l'original ne faisait pas ; il ne sert qu'aux clés d'une connexion TLS.
12. Refuser un module où Clang lit une constante comme une adresse (`misread_constant`, `tool/firmware.blood`), ce qu'il fait parfois en gardant une moitié ou un octet d'une constante de 32 bits. Seule l'option `-combiner-disabled` l'évite, pour un assembleur 17 % plus long.
13. Réduire l'offre du client de `tls` à celle de l'original, la suite TLS_AES_128_GCM_SHA256 et le groupe P-256 (`tool/offer.blood`) : le paquet offre trois suites sans réglage, et le groupe se choisit par `ClientConfig.groups` (`net/tls_dialer.blood`). Les mêmes listes servent à lire la réponse du serveur, donc un choix non offert est refusé. `tool` refuse l'image si le corps d'une de ces fonctions, le contenu de ces listes ou leurs codes ont changé, ou si une autre fonction les lit. Le simulateur et les tests sur ordinateur gardent l'offre du paquet.

### Concurrence

Le runtime de Blood pour cette cible ne connaît qu'un fil. L'outil ajoute donc à son allocateur une section critique (`lock_heap`, `tool/ir.blood`), fait effacer par `calloc` tout son bloc (la PSRAM n'est pas vide au démarrage, à la différence de la mémoire de WebAssembly), empêche `realloc` de déplacer un bloc avec les interruptions masquées, retire le verrou d'entrée de WebAssembly, qui compte les appels d'un fil unique, et refuse un état global partagé qu'il ne connaît pas : l'application et le réseau, deux tâches, se préemptent alors sans risque. Chaque mutex de `std` appartient à une seule tâche ; entre elles, tout passe par `chip.kernel`. Les fonctions appelées par les bibliothèques radio et les interruptions n'allouent pas dans le tas de Blood : elles utilisent un allocateur à part, avec les interruptions masquées, et communiquent par files de taille fixe. Le noyau sauvegarde l'état global du runtime à chaque changement de tâche.

Les piles des tâches des pilotes (boutons, tactile, jauge, bus) et celle de la tâche réseau, 160 Ko dont une poignée TLS utilise 92, sont en PSRAM : la RAM interne ne suffit pas aux deux radios avec elles. Une opération de flash suspend le cache qui sert la PSRAM, une telle tâche la confie donc à celle des minuteries.

## 7. Dépendances

| Paquet officiel | Usage |
|---|---|
| `ui`, `ui.web` | scène du badge ; `allow_ffi` est exigé par leur manifeste, mais aucun code natif n'est lié |
| `tls` | HTTPS du badge |
| `http`, `html` | serveur du simulateur |
| `image` | captures PNG |
| dépendances transitives de ces paquets | selon `package.lock` |

Aucun paquet tiers. Si un besoin apparaît, les règles du cadrage s'appliquent : au moins 50 étoiles, commit de moins de 14 jours, sans `ffi`.

Outils externes de construction et d'essai, jamais livrés dans le firmware : Clang et binutils d'Espressif, `espflash`, `esp32sim`, Chromium.

## 8. Fichiers non Blood autorisés à la fin

- `index.html` minimal si le serveur ne peut pas le produire, CSS de la page et de Stack UI, htmx en fichier local.
- Un fichier JavaScript limité à ce que le navigateur impose : envoi du pointeur, affichage des images reçues, micro (`AudioWorklet`), lecture du son.
- `bootloader/` (binaire, configuration et script de construction), `certs/`, police, lettres extraites, sons.
- `partitions.csv`, script de liaison de l'éditeur de liens, `tools/esp32sim/` (correctif de l'émulateur).
- Documentation, `.gitignore`, `package.lock`, et un lanceur shell d'une ligne par commande si nécessaire.
- Fichiers de cas du banc et captures de référence.

L'assembleur et l'IR écrits dans des chaînes du code Blood sont comptés et déclarés dans le rapport.

## 9. Carte

La carte peut être flashée sans la présence de l'utilisateur, si elle est branchée au Mac. Avant le premier flash, les 32 Mio de flash sont lus deux fois, comparés, puis gardés dans `.local/` sur le Mac. Cette sauvegarde contient des secrets : elle n'est ni affichée, ni copiée ailleurs, ni commitée. En fin de nuit, la sauvegarde est restaurée si le firmware Blood n'a pas passé tous les essais faisables sans l'utilisateur.

L'appairage, la voix, le son et la sortie de veille au bouton demandent l'utilisateur.

## 10. Livraison

- Travail sur `blood/integration`, un commit par module avec la ligne `Blood-Module: <nom>`.
- Tag `pre-blood` sur l'ancien `main`, poussé dans la nuit.
- Pull request de `blood/integration` vers `main`, en brouillon tant qu'une condition ci-dessous manque. **L'utilisateur fusionne**, après l'essai sur la carte.
- Aucune version publiée, aucun force-push.

### Conditions pour sortir du brouillon

Sur un clone neuf :

1. `blood check`, `blood lint`, `blood test` et `blood build` passent.
2. Tous les cas du banc passent.
3. Le simulateur démarre et son parcours principal fonctionne dans Chromium.
4. Le firmware démarre dans l'émulateur, affiche les écrans attendus, répond au tactile et aux boutons, rejoint le Wi-Fi et installe une mise à jour.
5. Aucun code non Blood hors de la liste du § 8, aucune dépendance hors du § 7, aucun `TODO` ni fonction factice.

### Conditions de fusion, avec l'utilisateur

Appairage avec RELAIS, reprise d'une association existante, dictée, lecture de la voix, bips, veille et réveil, mise à jour depuis la 1.2.0 et retour arrière.
