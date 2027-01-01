# Inventaire des comportements observables : matériel, veille, audio, scripts

Dépôt lu en lecture seule : `board-esp`, version 1.2.0. Rien n'a été compilé ni essayé sur la carte : tout vient de la lecture du code, sauf les points marqués « exécuté ». `main.rs` désigne `src/bin/main.rs`, et un nom de module seul (`audio.rs`, `power.rs`…) désigne `src/bin/main/<nom>`. `co5300/` désigne `vendor/esp-hal-co5300/src/`. `~crate` signale un fait lu dans la source d'une crate du registre cargo, à la version du `Cargo.lock`.

**O** = OBLIGATOIRE (visible de l'utilisateur, du téléphone, d'une puce, de la flash ou du journal, à reproduire). **I** = INTERNE (choix de réalisation ; seule sa conséquence doit être tenue).

Hors périmètre, couverts par d'autres inventaires : `net.rs`, `ota.rs`, `ble.rs`, `model/`, `ui/`, `board-web/`. Ils ne sont cités que là où le matériel en dépend. Il n'existe ni `src/bin/main/app.rs` (la logique est dans `model/src/badge/app.rs`), ni dossier `examples` sous `src/` (un seul exemple : `model/examples/badge_shots.rs`). Quand un document de phase contredit le code, le code fait foi (voir la partie 13).

**Total : 213 comportements** : 185 HW et 28 CLI, dont 189 OBLIGATOIRES et 24 INTERNES.

## 1. Démarrage et cycle de vie

| Id | Comportement | Source | Type |
| --- | --- | --- | --- |
| HW-001 | Au démarrage, le journal passe par l'USB Serial/JTAG avec le filtre fixé à la compilation `info,trouble_host=warn,trouble_host::security_manager=error`. | main.rs:159 ; .cargo/esp-config.toml:4 ; Cargo.toml (esp-println) | OBLIGATOIRE |
| HW-002 | Le processeur tourne à 240 MHz (`CpuClock::max()`). | main.rs:160 | OBLIGATOIRE |
| HW-003 | `esp_hal::init` désarme le super-watchdog et le RWDT laissés par le bootloader. Aucun watchdog ne surveille ensuite l'usage normal. | ~crate esp-hal lib.rs:844-848 ; main.rs:204-205 | OBLIGATOIRE |
| HW-004 | La pile principale est peinte avec `0x5AFE57AC`, en sautant 128 octets en bas et 256 octets sous la trame courante. Le minimum libre se lit en comptant les mots encore peints. | main.rs:162 ; stack.rs:7-52 | INTERNE |
| HW-005 | GPIO46 (ampli) est mis en sortie basse avant toute autre action sur les broches : aucun bruit au démarrage. | main.rs:164 | OBLIGATOIRE |
| HW-006 | La cause du réveil est lue une fois, avant toute tâche (voir la partie 7). | main.rs:166 ; power.rs:157-181 | OBLIGATOIRE |
| HW-007 | La PSRAM est ouverte en octal à 80 MHz, avant l'ordonnanceur et les interruptions. | main.rs:168-176 | OBLIGATOIRE |
| HW-008 | Un wake lock global est pris avant l'ordonnanceur : la veille légère automatique reste interdite tant que le badge n'est pas au repos. | main.rs:181 | OBLIGATOIRE |
| HW-009 | L'ordonnanceur utilise TIMG0 timer 0, avec le crochet de veille légère comme tâche de repos. | main.rs:178-185 | INTERNE |
| HW-010 | Les boutons sont surveillés dès le lancement de l'ordonnanceur (après la PSRAM), avant la flash, l'audio et la dalle : un appui pendant le démarrage attend dans la file, puis il est traité par l'écran. | main.rs:186-187, 706-712 | OBLIGATOIRE |
| HW-011 | Le framebuffer (466 × 466 × 2 = 434 312 octets, RGB565) occupe le début de la PSRAM. Le reste de la PSRAM forme le tas. Pointeur nul ou non aligné, PSRAM trop petite ou reste inférieur à 2 mots : refus. | framebuffer.rs:1-30 ; main.rs:189-198 | OBLIGATOIRE |
| HW-012 | Le tas sert les allocations dans l'ordre PSRAM, 64 Kio de RAM récupérée au bootloader, puis 36 Kio de RAM interne : Slint et la session vont en PSRAM et la RAM interne reste aux radios. | main.rs:199-203 | INTERNE |
| HW-013 | Sans PSRAM utilisable : journal `CO5300: unusable PSRAM framebuffer and Slint heap ({bytes} bytes)`. Seuls les boutons sont lus. Ni I2C, ni audio, ni radio, ni écran. | main.rs:293-295 | OBLIGATOIRE |
| HW-014 | Ordre d'initialisation : flash et mémoire enregistrée, session Bluetooth, I2C et codecs, fil audio, Bluetooth, tâche réseau, rapport des temps, SPI et dalle, interface. | main.rs:204-267 | OBLIGATOIRE |
| HW-015 | Sans stockage utilisable, le badge démarre avec la mémoire par défaut (aucun téléphone) et la tâche réseau n'est pas lancée. | main.rs:207-211, 243-245 | OBLIGATOIRE |
| HW-016 | L'identifiant de session est tiré au hasard à chaque démarrage : 16 chiffres hexadécimaux minuscules (`{:08x}{:08x}`). | main.rs:603-610 | OBLIGATOIRE |
| HW-017 | Le contrôleur Bluetooth est créé avant celui du Wi-Fi. | main.rs:236-245 | OBLIGATOIRE |
| HW-018 | Avec la feature `sim`, le Bluetooth n'est pas démarré. C'est le seul effet de cette feature dans le code. | main.rs:236-240 ; Cargo.toml (features) | OBLIGATOIRE |
| HW-019 | Avec la feature `ota-broken`, le programme panique avec `ota-broken: this build fails before its self-test` après l'initialisation de la dalle et avant l'interface. Le bootloader revient alors à l'image précédente. | main.rs:270-275 | OBLIGATOIRE |
| HW-020 | Le framebuffer est mis à zéro (noir) avant l'interface. | main.rs:280-284 | OBLIGATOIRE |
| HW-021 | Si la dalle ou Slint échoue, le programme ne redémarre pas : il écrit `Waveshare Rust: PSRAM={bytes} bytes` toutes les secondes, sans veille (voir le bug 4). | main.rs:269-300 | OBLIGATOIRE |
| HW-022 | Après une panique, esp-backtrace écrit le message et la pile d'appels sur l'USB, puis `custom_halt` fait un redémarrage logiciel. | main.rs:150-155 ; Cargo.toml (esp-backtrace) | OBLIGATOIRE |
| HW-023 | L'état du tas est écrit une fois au démarrage (`Heap: …`). | main.rs:250 | INTERNE |
| HW-024 | Une ligne `Times: wake= beep= mic= frame= adv= link= block= heap_min= stack_left=` sort au premier bloc de voix parti, ou 10 s après le démarrage. Temps en ms depuis le démarrage, premier passage seulement, −1 si non atteint. | times.rs:25-47, 64-66, 85-96 | OBLIGATOIRE |
| HW-025 | La ligne `Times:` est réécrite 5 s après chaque arrivée de l'USB (un USB déjà là compte). L'USB est regardé toutes les 500 ms, 60 s au repos. | times.rs:33-37, 67-80 | OBLIGATOIRE |
| HW-026 | `heap_min` est le plus petit tas interne libre vu, relevé à chaque tour de la boucle d'écran. `stack_left` est le minimum de la pile principale. | times.rs:49-59 ; main.rs:810 | INTERNE |

## 2. Watchdog matériel (RWDT)

| Id | Comportement | Source | Type |
| --- | --- | --- | --- |
| HW-027 | Le RWDT est gardé désarmé au démarrage. L'autotest d'une image neuve l'arme : étage 0, remise à zéro du système, délai `VERIFY_SECS` (90 s) + 120 s = 210 s. Il est désarmé quand le verdict est valide. | main.rs:204-205 ; ota.rs:64-69, 157-190, 205-208 ; model/src/ota_logic.rs:19 | OBLIGATOIRE |
| HW-028 | Sur le chemin de la veille profonde, le RWDT est armé à 40 s : une étape bloquée redémarre la carte au lieu de la laisser éveillée, écran noir. | main.rs:117, 306 ; ota.rs:195-203 | OBLIGATOIRE |
| HW-029 | Un badge associé qui quitte la veille légère pour la veille profonde arme d'abord le RWDT à 5 s pour l'arrêt du Bluetooth, puis le désarme. | rest.rs:15, 80-89 | OBLIGATOIRE |
| HW-030 | Le RWDT est désarmé juste avant la veille profonde et avant tout redémarrage volontaire. | power.rs:384, 445 | OBLIGATOIRE |

## 3. Boutons

| Id | Comportement | Source | Type |
| --- | --- | --- | --- |
| HW-031 | BOOT = GPIO0, repos haut. PWR = GPIO3, repos bas. Entrées sans tirage interne. | main.rs:332-333, 394-397 | OBLIGATOIRE |
| HW-032 | Un changement de niveau doit tenir 20 ms, dans les deux sens. Un rebond revenu au repos avant 20 ms ne compte pas. Un maintien ne se répète pas. | main.rs:399-413 ; model/src/button.rs:37-51 | OBLIGATOIRE |
| HW-033 | Le niveau de départ est lu au démarrage : un bouton tenu à ce moment ne compte pas comme un appui, et son relâchement non plus. Le PWR qui réveille la carte n'est donc compté qu'une fois. | main.rs:391-398 ; model/src/button.rs:28-35 | OBLIGATOIRE |
| HW-034 | Seul l'appui est transmis, avec son heure en ms prise après les 20 ms. Le relâchement est seulement journalisé. | main.rs:407-411 | OBLIGATOIRE |
| HW-035 | Journal `Button {Boot ou Pwr}: {Press ou Release}, high={true ou false}` à chaque transition confirmée. | main.rs:408 | INTERNE |
| HW-036 | La file des appuis a 8 places. Pleine, elle fait attendre la tâche du bouton, sans perdre l'appui en cours. | main.rs:133-136, 410 | INTERNE |
| HW-037 | Le niveau attendu par chaque bouton est aussi une source de réveil de la veille légère (chemin basse consommation). | main.rs:390, 416-422 | OBLIGATOIRE |
| HW-038 | Les deux boutons sont surveillés séparément : ils peuvent être pressés ensemble. | main.rs:384-387 | OBLIGATOIRE |

## 4. Bus I2C et jauge AXP2101

| Id | Comportement | Source | Type |
| --- | --- | --- | --- |
| HW-039 | I2C1 maître à 100 kHz, SDA GPIO15, SCL GPIO14, délai logiciel de 5 ms par transaction. | main.rs:368-382 | OBLIGATOIRE |
| HW-040 | Si l'I2C ne s'ouvre pas : `I2C1 unavailable: no audio, gauge nor touch`. Le badge continue sans jauge ni tactile, et les codecs ne sont pas configurés. | main.rs:213-223 | OBLIGATOIRE |
| HW-041 | L'I2C sert d'abord en mode bloquant aux codecs dans la tâche principale, puis il passe en asynchrone, partagé par un verrou entre trois tâches du fil d'entrée. | main.rs:215-220, 349-366 | INTERNE |
| HW-042 | L'AXP2101 répond à 0x34. Le registre 0x03 doit valoir 0x4A, sinon `UnexpectedId`. La sonde est refaite à chaque période jusqu'au succès. | src/axp2101.rs:3, 98-107 ; main.rs:434-448 | OBLIGATOIRE |
| HW-043 | Un relevé lit dans l'ordre 0x00 ; 0xA4 seulement si une batterie est présente ; 0x01 ; 0x90 ; 0x92. La première erreur l'arrête. | src/axp2101.rs:109-141 | OBLIGATOIRE |
| HW-044 | 0x00 : bit 3 = batterie présente, bit 5 = USB présent. | src/axp2101.rs:112-122 | OBLIGATOIRE |
| HW-045 | 0xA4 = charge en %. Au-dessus de 100 : `InvalidBatteryPercent`, relevé rejeté. | src/axp2101.rs:114-118 | OBLIGATOIRE |
| HW-046 | 0x01 bits 2-0 = charge (0 Trickle, 1 PreCharge, 2 ConstantCurrent, 3 ConstantVoltage, 4 Done, 5 Stopped, autre Unknown). Bits 6-5 = flux (0 Standby, 1 Charging, 2 Discharging, 3 Unknown). | src/axp2101.rs:16-58 | OBLIGATOIRE |
| HW-047 | 0x90 bit 0 = ALDO1 allumé. 0x92 bits 4-0 = consigne, 500 + 100 × n mV, 31 = inconnue. | src/axp2101.rs:126-132 | OBLIGATOIRE |
| HW-048 | Un relevé toutes les 5 s, ou toutes les 60 s au repos. Un changement de mode provoque un relevé immédiat. | main.rs:458 ; power.rs:87, 93-98 | OBLIGATOIRE |
| HW-049 | Journal `AXP2101: addr=0x34 id=0x4A`, puis `AXP2101: battery={n}% charger={état} ALDO1={on ou off} setpoint={n}mV` à chaque relevé. Variantes `battery=absent` et `setpoint=unknown`. | main.rs:443, 452 ; src/axp2101.rs:60-77 | OBLIGATOIRE |
| HW-050 | Un relevé en échec est journalisé et ne publie rien : la dernière valeur reste. Sans batterie, le dernier pourcentage lu reste aussi, et l'USB est mis à jour. | main.rs:455 ; power.rs:109-117 | OBLIGATOIRE |
| HW-051 | Une nouvelle valeur (%, USB) est donnée à l'interface et le % à la session Bluetooth, seulement quand la paire change. | main.rs:679-688 | OBLIGATOIRE |
| HW-052 | Écrire ALDO1 garde les autres bits de 0x90, et n'écrit que si le bit change. | src/axp2101.rs:143-163 | OBLIGATOIRE |

## 5. Écran CO5300

| Id | Comportement | Source | Type |
| --- | --- | --- | --- |
| HW-053 | SPI2, mode 0, 40 MHz, SCK GPIO38, CS GPIO12, SIO0-3 = GPIO4/5/6/7, DMA_CH0. Reset GPIO1. Ni D/C, ni rétroéclairage, ni TE (GPIO13 inutilisé). | main.rs:252-267 | OBLIGATOIRE |
| HW-054 | Tampons DMA internes : 2 × 4 096 octets en émission (l'un se remplit pendant que l'autre part), 64 octets en réception. | main.rs:533-536 ; co5300/transport.rs:108-145 | INTERNE |
| HW-055 | Commande : opcode 0x02 en 1 ligne, adresse 24 bits = registre << 8, données en 1 ligne. Pixels : opcode 0x32 et adresse en 1 ligne, données en 4 lignes. Aucun cycle vide. | co5300/transport.rs:117-134 | OBLIGATOIRE |
| HW-056 | Lecture : opcode 0x03 en 1 ligne. `read_id` (registre 0x04) existe et n'est jamais appelé. | co5300/transport.rs:147-177 ; co5300/driver.rs:489-498 | INTERNE |
| HW-057 | Reset : bas 10 ms, haut 150 ms. | co5300/driver.rs:226-232 | OBLIGATOIRE |
| HW-058 | Séquence d'initialisation, dans l'ordre : 36=00, 3A=55, FE=20, 19=10, 1C=A0, FE=00, C4=80, 3A=55, 35=00, 53=20, 51=FF, 63=FF, 2A=00 06 01 D7, 2B=00 00 01 D1, attente 600 ms, 11, attente 600 ms, 29. | co5300/driver.rs:236-264 ; vendor/esp-hal-co5300/host-tests/waveshare_1_75c.rs:53-85 | OBLIGATOIRE |
| HW-059 | L'initialisation de la dalle prend donc au moins 1,36 s d'attentes bloquantes dans la tâche principale, à chaque démarrage. | co5300/driver.rs:226-261 ; co5300/transport.rs:196-199 | OBLIGATOIRE |
| HW-060 | Luminosité fixe à 255. Aucun réglage n'est offert. | co5300/driver.rs:141-152 | OBLIGATOIRE |
| HW-061 | Fenêtre 466 × 466 avec décalage de 6 colonnes et 0 ligne, sans rotation ni miroir, RGB. | co5300/driver.rs:141-152, 302-315 | OBLIGATOIRE |
| HW-062 | Origine et tailles doivent être paires et dans la dalle, sinon l'appel est refusé avant toute écriture SPI. | co5300/driver.rs:285-299 | INTERNE |
| HW-063 | Pixels RGB565 envoyés octet fort d'abord, par morceaux de 4 096 octets : premier morceau RAMWR (2C), suivants RAMWRC (3C). | co5300/driver.rs:317-390 | OBLIGATOIRE |
| HW-064 | Chaque redessin envoie l'image entière (107 morceaux), même si Slint n'a repeint qu'une zone. L'image suivante attend la fin du DMA. Depuis la 1.3.0, le défilement s'en écarte : il n'envoie que les lignes changées, pendant que les suivantes se dessinent. | main.rs:777-796 | OBLIGATOIRE |
| HW-065 | Slint repeint dans un tampon réutilisé (`ReusedBuffer`). Sans changement d'interface, rien n'est envoyé. | main.rs:655, 777 | INTERNE |
| HW-066 | Après la première image : `CO5300: first Slint frame sent (466x466)`, et l'écran compte comme prêt pour l'autotest. | main.rs:791-795 | OBLIGATOIRE |
| HW-067 | Un envoi raté est journalisé (`CO5300: frame transfer failed: …`) et le programme continue (voir le bug 3). | main.rs:786-789 | OBLIGATOIRE |
| HW-068 | Extinction : DISPOFF (28), puis SLPIN (10) et 120 ms. | co5300/driver.rs:437-446 ; rest.rs:27-32 ; main.rs:313-318 | OBLIGATOIRE |
| HW-069 | Rallumage : SLPOUT (11) et 120 ms, image entière envoyée dalle éteinte, puis DISPON (29) : aucune ancienne image n'apparaît. | main.rs:771-803 ; rest.rs:52-63 ; co5300/driver.rs:447-452 | OBLIGATOIRE |
| HW-070 | Les autres fonctions du pilote (`fill_rect`, `clear`, rotation, inversion, TE, idle, `BufferedDisplay`) ne servent pas au firmware. | co5300/driver.rs:394-488 ; co5300/graphics.rs | INTERNE |

## 6. Tactile CST9217

| Id | Comportement | Source | Type |
| --- | --- | --- | --- |
| HW-071 | Adresse 0x5A, reset GPIO2 (sortie haute), interruption GPIO11 active basse avec tirage haut. | board_bus.rs:4 ; main.rs:360-362 | OBLIGATOIRE |
| HW-072 | Initialisation : reset bas 10 ms puis haut 100 ms ; mode commande D101 et 10 ms ; D1FC, dont les 16 bits hauts valent CACA ; D1F8 résolution ; D204 type (9217 ou 9220) ; D208 version, différente de A5A5A5A5. | ~crate cst92xx 0.2.4 ; main.rs:473-479 | OBLIGATOIRE |
| HW-073 | L'initialisation est tentée 5 fois, à 100 ms d'écart. Puis `CST92xx: initialization failed: …` et le badge reste sans tactile jusqu'au redémarrage. | main.rs:128, 476-486 | OBLIGATOIRE |
| HW-074 | Une résolution nulle donne `CST92xx: invalid panel resolution` et arrête le tactile. | main.rs:487-492 | OBLIGATOIRE |
| HW-075 | Une fois initialisé, le tactile compte comme prêt pour l'autotest. Journal `CST92xx: {modèle} {infos}`. | main.rs:488, 493 | OBLIGATOIRE |
| HW-076 | Lecture d'un rapport : écrire D0 00, attendre 2 ms, lire 10 octets en transaction séparée. Le reste du tampon de 15 octets est mis à zéro. | board_bus.rs:29-46 ; main.rs:472 | OBLIGATOIRE |
| HW-077 | L'acquittement D0 00 AB du pilote générique n'est jamais envoyé sur le bus. | board_bus.rs:21-27 | OBLIGATOIRE |
| HW-078 | Décodage : octet 6 = AB, octet 5 & 7F = nombre de points, identifiant = octet 0 >> 4, contact si le demi-octet bas vaut 6, x = o1<<4 + (o3>>4), y = o2<<4 + (o3&F). | ~crate cst92xx 0.2.4 ; board_bus.rs:64 (trame d'essai) | OBLIGATOIRE |
| HW-079 | Les deux axes sont inversés vers 466 × 466, puis bornés à 465 (voir le bug 1). | main.rs:464-471 ; model/src/touch.rs:29 | OBLIGATOIRE |
| HW-080 | Un seul contact est suivi, par son identifiant. Événements : Press, Move (seulement si la position change), Release (dernière position), Cancel. | main.rs:512-513 ; model/src/touch.rs:18-43 | OBLIGATOIRE |
| HW-081 | Une lecture ratée annule le contact en cours (Cancel), puis tout est ignoré jusqu'au lever du doigt. Journal `CST92xx: report read failed: …`. | main.rs:514-517 ; model/src/touch.rs:19-22, 39-43 | OBLIGATOIRE |
| HW-082 | La lecture part du niveau bas de GPIO11, pas d'un front. Les demandes en attente fusionnent, et 1 ms au moins sépare deux lectures. | main.rs:495-524 | OBLIGATOIRE |
| HW-083 | La file des événements tactiles a 8 places. Pleine, elle suspend la lecture du tactile. | main.rs:129-131, 519-521 | INTERNE |
| HW-084 | GPIO11 bas réveille aussi la veille légère. | main.rs:499 | OBLIGATOIRE |

## 7. Veille, repos et réveil

| Id | Comportement | Source | Type |
| --- | --- | --- | --- |
| HW-085 | L'interface décide de l'endormissement : 15 s sans activité, 2 min sur les pages Wi-Fi et mise à jour ou sans téléphone associé, jamais sur USB. Ces règles vivent dans `model/`. | main.rs:811 ; README.md:47 ; model/src/badge/browse.rs | OBLIGATOIRE |
| HW-086 | Le sommeil attend tant que la jauge n'a jamais été lue, 120 s au plus après le démarrage. Au-delà, la carte se croit sur batterie. | power.rs:125-130 ; model/src/power_logic.rs:59-66 | OBLIGATOIRE |
| HW-087 | Le sommeil attend aussi une mise à jour, un autotest en attente de verdict ou une connexion Wi-Fi en cours. | power.rs:131-137 ; model/src/power_logic.rs:68-93 | OBLIGATOIRE |
| HW-088 | Associé, et lié ou délié depuis moins de 600 000 ms : veille légère. Sinon : veille profonde. | model/src/badge/rest.rs:3-21 ; main.rs:816-822 | OBLIGATOIRE |
| HW-089 | Le compte des 10 minutes part de la perte de liaison et repart de zéro à toute liaison, même brève. | main.rs:805-809 ; model/src/badge/rest.rs:28-50 | OBLIGATOIRE |
| HW-090 | Avant tout sommeil, ce qui n'est pas enregistré est confié à la tâche qui écrit la flash. | main.rs:812-815 | OBLIGATOIRE |
| HW-091 | Entrée en veille légère : son coupé, dalle éteinte et endormie, IMU et codecs au repos, envois Bluetooth finis (interrompus par un bouton, un toucher ou un événement Bluetooth), tâches ralenties, wake lock rendu. | rest.rs:23-43 | OBLIGATOIRE |
| HW-092 | En veille légère, le badge attend un bouton, un toucher, un événement Bluetooth, un relevé de jauge ou l'échéance des 10 minutes (3 600 s s'il est lié). | rest.rs:65-76 ; main.rs:827 | OBLIGATOIRE |
| HW-093 | Un relevé de jauge (toutes les 60 s) suffit à voir l'arrivée de l'USB : le badge peut mettre jusqu'à une minute à réagir au branchement. | rest.rs:73 ; power.rs:81, 116 ; README.md:47 | OBLIGATOIRE |
| HW-094 | Sortie de veille légère : wake lock repris, tâches accélérées, codecs restaurés avant tout effet (bip ou micro), puis dalle. | main.rs:713-717, 771-804 ; rest.rs:45-50 | OBLIGATOIRE |
| HW-095 | Au repos, le badge demande un intervalle de liaison de 500 ms, et accepte de 400 à 600 ms. | model/src/badge/rest.rs:5-6, 23-26 | OBLIGATOIRE |
| HW-096 | Mise au repos de l'IMU QMI8658 : cherché à 0x6B puis 0x6A (registre 0x00 = 0x05), 08=00, puis bit 0 de 02 mis à 1. L'IMU n'a aucun autre usage : ni mesure, ni réveil. | power.rs:206-231 | OBLIGATOIRE |
| HW-097 | Repos ES7210 (0x40) : 4B=FF, 4C=FF, 40=C0, 06=07, 01=7F. | power.rs:233-244 | OBLIGATOIRE |
| HW-098 | Repos ES8311 (0x18) : 32=00, 0E=FF, 12=02, 00=1F, 01=00, 0D=FC. | power.rs:247-262 | OBLIGATOIRE |
| HW-099 | En veille légère, les registres modifiés sont lus une seule fois après le démarrage. Un codec illisible n'est pas mis au repos. | power.rs:315-335 | OBLIGATOIRE |
| HW-100 | Retour : ES8311 puis ES7210, registres réécrits en ordre inverse. L'ES7210 finit par 00=71, 00=41. | power.rs:336-344, 246 | OBLIGATOIRE |
| HW-101 | La mise au repos et le retour des codecs ont 500 ms. Au-delà : `Rest: the codecs did not answer in time` et le badge continue. | power.rs:89, 100-107 | OBLIGATOIRE |
| HW-102 | ALDO1 reste allumé pendant toute veille : l'éteindre a bloqué les deux lignes I2C à l'état bas, jusqu'à une coupure d'alimentation. | power.rs:306-310 | OBLIGATOIRE |
| HW-103 | Avant la veille profonde d'un badge associé : RWDT 5 s ; s'il était au repos, wake lock repris et 1 100 ms pour réveiller le contrôleur ; liaison fermée ; 200 ms pour l'arrêt de l'annonce. | rest.rs:14-19, 78-89 | OBLIGATOIRE |
| HW-104 | Entrée en veille profonde, dans l'ordre : RWDT 40 s, journal `Sleep: heap_min={n} stack_left={n}`, sauvegardes (15 s au plus), son coupé, liaison fermée, dalle éteinte et endormie, puis arrêt des bus et des broches. | main.rs:303-320 | OBLIGATOIRE |
| HW-105 | Arrêt des puces en veille profonde : IMU, ES7210, ES8311. 1 s au plus, sinon `Sleep: the I2C shutdown did not finish in 1 s` et la suite continue. | power.rs:347-354, 474-480 | OBLIGATOIRE |
| HW-106 | Les trois broches de réveil sont regardées toutes les 10 ms. Il faut 6 regards de suite au repos (tactile et BOOT hauts, PWR bas), 5 s au plus. | power.rs:388-407 ; model/src/power_logic.rs:8-32 | OBLIGATOIRE |
| HW-107 | Un appui (bouton ou toucher) pendant cette attente annule la veille : `Sleep: a press stopped it, restarting`, puis redémarrage. Si PWR en fait partie, le redémarrage compte comme un réveil par PWR. | power.rs:362-386, 396-401, 495-500 | OBLIGATOIRE |
| HW-108 | Une broche qui n'est pas au repos après 5 s n'est pas armée. Journal `Sleep: wake pins armed (touch, BOOT, PWR): [...]`. | power.rs:492-494, 448-457 | OBLIGATOIRE |
| HW-109 | Si aucune broche ne peut être armée, une minuterie de 60 s réveille la carte. Sinon, aucune minuterie. | model/src/power_logic.rs:34-38 ; power.rs:460-465 | OBLIGATOIRE |
| HW-110 | Le bus I2C est pris et gardé juste avant la veille, 100 ms au plus : aucune lecture tactile ne peut plus relâcher l'interruption. | power.rs:355-359, 485-491 | INTERNE |
| HW-111 | Réveils de la veille profonde : GPIO11 bas, GPIO0 bas, GPIO3 haut. | power.rs:446-453 | OBLIGATOIRE |
| HW-112 | GPIO1 et GPIO2 (resets) sont maintenus hauts pendant la veille profonde. GPIO46 est mis bas sans maintien : la résistance R31 garde l'ampli éteint. | power.rs:409-425 | OBLIGATOIRE |
| HW-113 | La mémoire RTC rapide reste alimentée, pour que le bootloader saute la vérification de l'image au réveil (gain d'environ 0,8 s). | power.rs:427-436 ; bootloader/README.md | OBLIGATOIRE |
| HW-114 | L'armement et la veille se font dans une seule section critique. | power.rs:440-467 | INTERNE |
| HW-115 | Si la puce refuse la veille : `Sleep: refused, restarting`, puis redémarrage. PWR haut et armé à cet instant compte comme un réveil par PWR. | power.rs:501-506 | OBLIGATOIRE |
| HW-116 | L'appui PWR est transmis au redémarrage par le mot 0x50575221 en RTC rapide persistante, remis à zéro dès sa lecture. | power.rs:55-60, 160-166, 379-386 | OBLIGATOIRE |
| HW-117 | Cause du réveil : 1 PWR, 2 tactile, 3 BOOT, 0 autre. PWR gagne sur BOOT. Après un redémarrage logiciel, seul le mot PWR compte. Toute autre remise à zéro donne 0. | power.rs:156-186 ; model/src/power_logic.rs:48-57 | OBLIGATOIRE |
| HW-118 | Un réveil par PWR est signalé à l'interface, qui le compte comme un premier appui. | main.rs:659-661 | OBLIGATOIRE |
| HW-119 | Les données en RTC rapide ne doivent pas atteindre 0x600FFFF0, réservé au bootloader. L'édition de liens le refuse. | rtc_retain.x:1-5 ; build.rs:4-8 | OBLIGATOIRE |

## 8. Audio

| Id | Comportement | Source | Type |
| --- | --- | --- | --- |
| HW-120 | I2S0, DMA_CH1, MCLK GPIO16, BCLK GPIO9, WS GPIO45, DIN GPIO10, DOUT GPIO8. Ampli GPIO46, actif haut. | main.rs:224-235 | OBLIGATOIRE |
| HW-121 | Format : TDM Philips, 2 voies de 16 bits, 16 000 Hz, MCLK = 256 × fs = 4,096 MHz. La réception utilise les horloges de l'émission. | audio.rs:59-60, 264-283 | OBLIGATOIRE |
| HW-122 | L'I2S n'existe que pendant une prise ou une lecture : hors de là, aucune horloge ne sort. | audio.rs:264-267, 600-603, 701 | OBLIGATOIRE |
| HW-123 | Le micro et le haut-parleur ne servent jamais ensemble : ouvrir le micro arrête d'abord la voix. | audio.rs:784-790 | OBLIGATOIRE |
| HW-124 | Pendant une prise ou une lecture, un wake lock interdit la veille légère. | audio.rs:594-595, 696-697 | OBLIGATOIRE |
| HW-125 | Au démarrage, ALDO1 est rallumé s'il est éteint (`Audio: ALDO1 switched back on`, puis 10 ms). | audio.rs:823-833 | OBLIGATOIRE |
| HW-126 | L'ES8311 n'est configuré que si ALDO1 est allumé à exactement 3 300 mV. Sinon `Audio: unexpected ALDO1 configuration: …`. L'ES7210 est configuré dans tous les cas. | audio.rs:808-848 ; model/src/tone.rs:5-8 | OBLIGATOIRE |
| HW-127 | ES8311 (0x18) : 00=1F, 20 ms, 00=00, 00=80 ; 01=3F ; bit 5 de 06 effacé ; 02=lu&07 ; 03=10 ; 04=10 ; 05=00 ; 06=(lu&E0)+03 ; 07=lu&C0 ; 08=FF ; 00=lu&BF ; 09=0C ; 0A=0C ; 0D=01 ; 0E=02 ; 12=00 ; 13=10 ; 1C=6A ; 37=08 ; 32=CB. | audio.rs:850-870 ; ~crate es8311 0.1.1 | OBLIGATOIRE |
| HW-128 | Volume du codec fixe à 80 %, soit 32=CB (+6 dB). Aucun réglage n'est offert. | audio.rs:866-867 | OBLIGATOIRE |
| HW-129 | ES7210 (0x40), première partie : 00=FF, 00=32, 09=30, 0A=30, 23=2A, 22=0A, 21=2A, 20=0A, 11=60, 12=00, 40=C3, 41=40, 42=40, 43 à 46=16, 47 à 4A=08, 07=20, 02=C1, 04=01, 05=00, 06=04, 4B=0F, 4C=0F, 00=71, 00=41. | audio.rs:873-886 ; ~crate es7210 0.1.0 | OBLIGATOIRE |
| HW-130 | ES7210, seconde partie (deux micros seulement) : 01=34, 06=00, 40=43, 43 à 46=06, 4B=FF, 4C=FF, 4B=00, 43=16, 44=16, puis 00=71, 00=41. Gain 18 dB, polarisation 2,55 V. | model/src/badge/capture.rs:285-307 ; audio.rs:884-890 | OBLIGATOIRE |
| HW-131 | Un codec en échec est journalisé (`ES8311:` ou `ES7210: initialization failed: …`) et le badge continue. | audio.rs:868-870, 891-893 | OBLIGATOIRE |
| HW-132 | Tampons DMA : réception circulaire 16 384 octets par 1 024 (16 ms par morceau, 256 ms en tout) ; émission 6 400 octets par 640 (5 blocs, 100 ms) ; boucle de 1 024 zéros pour horloger les micros. | audio.rs:61-68, 251-257 | INTERNE |
| HW-133 | Commandes : file de 8. Pleine : `Audio: a request was lost`, la commande est perdue (voir le bug 2). | audio.rs:105, 207-211 | OBLIGATOIRE |
| HW-134 | Une prise s'ouvre par `open(tour, bip)`. Rouvrir le même tour ne fait rien. | audio.rs:128-135 | OBLIGATOIRE |
| HW-135 | Avec bip : 220 ms de silence, bip d'ouverture (200 ms), 100 ms de queue, ampli coupé, 20 ms d'attente, puis micro. Le micro s'ouvre donc environ 540 ms après la demande. | audio.rs:464-488, 604-613 ; model/src/badge/speaker.rs:6-13, 100-127 ; scripts/chimes.mjs:14 | OBLIGATOIRE |
| HW-136 | Seul le micro de gauche est gardé. Les 160 premiers échantillons (10 ms) de la prise sont mis à zéro, et de nouveau après une réouverture de l'I2S. | model/src/badge/capture.rs:16-19, 156-185 | OBLIGATOIRE |
| HW-137 | Après un bip, les 2 400 premiers échantillons (150 ms) partent mais ne comptent pas dans le niveau. | audio.rs:608 ; model/src/badge/capture.rs:20-22, 137-141 | OBLIGATOIRE |
| HW-138 | La voix part par blocs de 320 échantillons (20 ms) en ADPCM 4 bits, chaque bloc avec son état de décodage. Le gain numérique ×16 sert au niveau affiché seulement. | model/src/badge/capture.rs:14, 210-234 ; audio.rs:490-512 | OBLIGATOIRE |
| HW-139 | Le niveau affiché est le maximum des blocs depuis la dernière lecture par l'écran. Tant que 4 blocs n'ont pas atteint le seuil de parole (0,05), il reste juste en dessous : un claquement ne passe pas pour de la voix. | audio.rs:191-194, 513-516 | OBLIGATOIRE |
| HW-140 | Fermeture : 20 ms d'attente, vidage du DMA, dernier bloc complété par du silence, puis réponse. L'écran attend cette fin 200 ms au plus, sinon `Audio: the take did not close in time`. Le message de fin part après le dernier bloc. | audio.rs:77-79, 137-148, 541-551 ; main.rs:725-737 | OBLIGATOIRE |
| HW-141 | L'annulation ferme sans attendre et sans envoyer de dernier bloc. | audio.rs:150-155, 339 | OBLIGATOIRE |
| HW-142 | Un micro muet (que des zéros) pendant 500 ms, ou un DMA de réception plein, fait rouvrir l'I2S une fois : `Audio: the microphone stopped (full: {bool}), reopening it`. | audio.rs:520-530, 555-577 ; model/src/badge/capture.rs:28-31, 237-283 | OBLIGATOIRE |
| HW-143 | Un second défaut termine la prise : `Audio: no sound from the microphone, the take ends`, et l'interface reçoit « service vocal indisponible » pour ce tour. Le droit à une réouverture revient après 5 s de son. | audio.rs:578, 797-802 ; main.rs:703-705 ; model/src/badge/capture.rs:260-282 | OBLIGATOIRE |
| HW-144 | Fin de prise : `Audio: take level peak {n}/1000, noise floor {n}/1000, echo {n}/1000, loud blocks {n}`, puis `Audio: {n} bytes of stack free`. | audio.rs:626-637, 667-670 | OBLIGATOIRE |
| HW-145 | Lecture : l'ampli monte juste après le départ du DMA, sur 220 ms de silence (l'enceinte ne sonne que 180 à 185 ms après). 100 ms de silence de fin, puis l'ampli descend. | audio.rs:400-462 ; model/src/badge/speaker.rs:6-13 | OBLIGATOIRE |
| HW-146 | La voix reçue est divisée par 8 (crête 4 096). Les bips sont joués tels quels. Le même échantillon va dans les deux voies. | model/src/badge/speaker.rs:62-77, 121-125 | OBLIGATOIRE |
| HW-147 | Un bloc de voix en retard est remplacé par 20 ms de silence. Si le DMA se vide, il repart, ampli toujours allumé, et le redémarrage est compté. | audio.rs:424-441 ; model/src/badge/speaker.rs:49-60 | OBLIGATOIRE |
| HW-148 | Un DMA qui n'avance plus depuis 500 ms arrête la lecture et la voix : `Audio: the speaker is stuck`. | audio.rs:70, 450-454 | OBLIGATOIRE |
| HW-149 | Une réponse qui arrive pendant un bip prend sa place, ampli toujours allumé. | audio.rs:681-721 | OBLIGATOIRE |
| HW-150 | « Hush » coupe la voix et la réserve, mais jamais un bip. Une ouverture de micro ou un nouveau bip coupe ce qui joue. | audio.rs:162-166, 641-654 | OBLIGATOIRE |
| HW-151 | Après une voix : `Audio: voice received {n}, lost {n}, underruns {n}, dropped {n}, DMA restarts {n}, {n} ms`. Des nombres seulement, jamais le contenu. | audio.rs:732-744 | OBLIGATOIRE |
| HW-152 | 20 ms de silence séparent la fin d'une lecture de la commande suivante. | audio.rs:72, 746-747 | OBLIGATOIRE |
| HW-153 | Avant une veille, le son est coupé et l'arrêt de l'ampli attendu 200 ms au plus : `Audio: the speaker did not stop in time`. | audio.rs:168-179 | OBLIGATOIRE |
| HW-154 | Le bip d'alerte d'un badge endormi attend que la dalle soit rallumée. | main.rs:755-756, 798-803 | OBLIGATOIRE |
| HW-155 | Quatre bips intégrés, PCM 16 bits mono 16 kHz : ouverture 200 ms, envoi 600 ms, annulation 560 ms, alerte 800 ms. | model/src/badge/speaker.rs:15-47 ; scripts/chimes.mjs:12-18 | OBLIGATOIRE |
| HW-156 | Aucun son n'est écrit en flash ni dans le journal. | audio.rs (aucun appel au stockage) | OBLIGATOIRE |

## 9. Boucle d'écran et effets

| Id | Comportement | Source | Type |
| --- | --- | --- | --- |
| HW-157 | Ordre de chaque tour : jauge, événements Bluetooth, tactile, état du haut-parleur, niveau du micro, défaut du micro, boutons, sortie de repos, effets, bips, sauvegarde, dessin, liaison, sommeil. | main.rs:677-831 | OBLIGATOIRE |
| HW-158 | Sans sommeil, la boucle cède la main un tick (1 µs) entre deux tours : elle tourne en continu et occupe le temps libre du processeur. | main.rs:830 ; ~crate esp-rtos Cargo.toml:268 | INTERNE |
| HW-159 | L'appui est jugé à son heure réelle, pas à l'heure du tour : le double appui PWR reste juste même si un dessin a pris du temps. | main.rs:706-712 | OBLIGATOIRE |
| HW-160 | L'écran lit l'état du haut-parleur juste après les effets, en supposant que le fil audio, plus prioritaire sur le même cœur, a déjà démarré le bip. | main.rs:761-762 | INTERNE |
| HW-161 | Les notes et l'association ne sont écrites en flash que hors prise et hors appel (`quiet`). | main.rs:718-719, 763-770 | OBLIGATOIRE |
| HW-162 | « Oublier le téléphone » : message au téléphone d'abord, puis liaison et association supprimées, notes remises par défaut sauf le bip, et effacement physique de la partition. | main.rs:732-752 | OBLIGATOIRE |
| HW-163 | À chaque message valide du téléphone, la charge connue est redonnée à la session, car une nouvelle liaison ne la connaît pas encore. Un message illisible est ignoré. | main.rs:620-637 | OBLIGATOIRE |
| HW-164 | Un code d'association reçu s'affiche ; une nouvelle association est enregistrée dès que possible. | main.rs:614-619, 689-693 | OBLIGATOIRE |

## 10. Stockage dans `nvs`

| Id | Comportement | Source | Type |
| --- | --- | --- | --- |
| HW-165 | La partition `nvs` (0x9000, 24 Kio) contient une table clé-valeur `sequential-storage` 8.0.2, et non le format NVS d'ESP-IDF. | store.rs:40-67 ; records.rs:45-54 ; partitions.csv:2 | OBLIGATOIRE |
| HW-166 | Clé 1 = réseau Wi-Fi. Clé 3 = mémoire du badge (association et notes). La clé 2 d'anciennes versions est ignorée. | records.rs:18-21 | OBLIGATOIRE |
| HW-167 | Un enregistrement illisible vaut absent : `Store: {opération}: unreadable record, treated as absent`. | records.rs:127-143 | OBLIGATOIRE |
| HW-168 | Une partition d'un autre format est effacée en entier, puis l'écriture est refaite une fois. Une panne de flash n'efface rien. | records.rs:144-207 | OBLIGATOIRE |
| HW-169 | Effacer le téléphone : retirer la clé 3, puis la clé 1, effacer la partition, réécrire le Wi-Fi et le réglage du bip. Une coupure ne ramène jamais un ancien téléphone, mais peut perdre le Wi-Fi. | records.rs:97-125 | OBLIGATOIRE |
| HW-170 | Les erreurs de stockage sont journalisées par type seulement, jamais avec le contenu. | records.rs:209-221 | OBLIGATOIRE |
| HW-171 | Table de partitions illisible, `nvs` absente ou flash déjà prise : `Store: …` et stockage absent (démarrage sans mémoire ni réseau). | store.rs:42-67, 161-179 | OBLIGATOIRE |

## 11. HTTPS et heure

| Id | Comportement | Source | Type |
| --- | --- | --- | --- |
| HW-172 | Heure : GET `https://www.cloudflare.com/cdn-cgi/trace`, ligne `ts=`, corps et en-tête limités à 4 096 octets, statut `HTTP/1.1 200 ` exigé. | https_time.rs:18-21, 79-127 | OBLIGATOIRE |
| HW-173 | Racines épinglées pour l'heure : ISRG Root X2, GTS Root R4, ISRG Root X1, puis GlobalSign Root CA. La dernière qui a marché passe en tête. Seule une erreur de certificat fait essayer la suivante. | https_time.rs:24-35 ; https.rs:84-113, 341-352 | OBLIGATOIRE |
| HW-174 | TLS 1.3 seulement, AES-128-GCM-SHA256, port 443, sans certificat client. Tant que l'heure est inconnue, la période de validité n'est pas vérifiée. | https.rs:37, 170-187, 326-339 ; https_time.rs:65-73 | OBLIGATOIRE |
| HW-175 | Délais de 10 s : connexion TCP, données non acquittées et chaque lecture. Aucun délai total. | https.rs:39, 154-172, 295-308 | OBLIGATOIRE |
| HW-176 | Requête : `GET {chemin} HTTP/1.1`, Host, `User-Agent: board-esp/{version}`, Accept, `Connection: close`. Chemin de 2 048 octets au plus, ASCII imprimable, sinon refus avant tout envoi. | https.rs:121-139 | OBLIGATOIRE |
| HW-177 | Tampons : TLS 16 640 et 16 384, TCP 2 × 4 096, certificat 8 192, en-tête 8 192, corps 4 096. Un en-tête plus long est une erreur. | https.rs:41-55, 224-260 | INTERNE |
| HW-178 | Une redirection n'est suivie que vers un hôte `*.githubusercontent.com` en HTTPS. Corps en longueur fixe ou en morceaux. | http.rs:16-19, 59-190 | OBLIGATOIRE |

## 12. Construction et image

| Id | Comportement | Source | Type |
| --- | --- | --- | --- |
| HW-179 | Cible `xtensa-esp32s3-none-elf`, chaîne `esp`, `core` et `alloc` recompilés. Release : `opt-level=s`, LTO complet, une unité, symboles complets ; esp-radio en niveau 3. | Cargo.toml (profils) ; .cargo/config.toml:6-15 ; rust-toolchain.toml | INTERNE |
| HW-180 | `cargo run` flashe et ouvre le journal : bootloader du dépôt, table du dépôt, image dans `ota_0`, `otadata` effacé. `nvs` et `storage` sont gardées. | .cargo/config.toml:4 | OBLIGATOIRE |
| HW-181 | Partitions : nvs 0x9000/0x6000, phy_init 0xF000/0x1000, otadata 0x10000/0x2000, ota_0 0x20000/0x400000, ota_1 0x420000/0x400000, storage (littlefs) 0x820000/0x400000. | partitions.csv:1-7 | OBLIGATOIRE |
| HW-182 | `storage` n'est utilisée par aucun code depuis la fin de la démonstration. | partitions.csv:7 | INTERNE |
| HW-183 | `build.rs` arrête la compilation si l'éditeur de liens Xtensa manque, avec la commande `source …/export-esp.sh` à lancer. Il traduit aussi certaines erreurs d'édition de liens. | build.rs:13-137 | OBLIGATOIRE |
| HW-184 | Clippy refuse une fonction dont la pile dépasse 1 024 octets, sauf exception écrite. | .clippy.toml:1 | INTERNE |
| HW-185 | Bootloader : ESP-IDF 6.1, retour arrière activé, table à 0x8000, vérification sautée au réveil de veille profonde. 21 680 octets, SHA-256 `3d04d874…bd084` (exécuté : le binaire du dépôt a cette empreinte). Il ne change que par USB. | bootloader/sdkconfig.defaults ; bootloader/README.md ; bootloader/build.sh | OBLIGATOIRE |

## 12 bis. Scripts en ligne de commande

| Id | Comportement | Source | Type |
| --- | --- | --- | --- |
| CLI-001 | `check-private.sh` sans argument lit tout l'historique de HEAD (auteur, valideur, message, diff). Rien trouvé : code 0 et `check-private.sh : aucune donnée personnelle trouvée.` sur stderr. | scripts/check-private.sh:36-44, 53 | OBLIGATOIRE |
| CLI-002 | `check-private.sh <fichiers>` lit ces fichiers, binaires compris (`grep -a`). | scripts/check-private.sh:26-33, 50-51 | OBLIGATOIRE |
| CLI-003 | `check-private.sh --pre-push` lit les références de Git sur stdin et contrôle l'historique de chaque commit envoyé. Les suppressions (identifiant de zéros) sont ignorées. | scripts/check-private.sh:45-49 | OBLIGATOIRE |
| CLI-004 | Liste privée `~/.config/board-esp/private-words` absente ou vide : code 1 et `liste des mots privés absente ou vide`. | scripts/check-private.sh:16-20 | OBLIGATOIRE |
| CLI-005 | Une trouvaille ou une erreur de lecture : 20 lignes au plus, de 200 caractères, sur stderr, puis code 1 et `donnée personnelle ou erreur de lecture dans …`. | scripts/check-private.sh:25-33 | OBLIGATOIRE |
| CLI-006 | Motifs intégrés, sans casse : dossiers personnels macOS, Windows et Linux, adresses gmail, outlook, hotmail et icloud, liens docs et drive de Google. | scripts/check-private.sh:22-23 | OBLIGATOIRE |
| CLI-007 | `chimes.mjs <dossier>` écrit `open.pcm` (6 400 octets), `sent.pcm` (19 200), `cancelled.pcm` (17 920) et `alert.pcm` (25 600), crête 4 096. Exécuté : les quatre fichiers sont identiques, octet pour octet, à `model/sounds/`. | scripts/chimes.mjs:12-35 | OBLIGATOIRE |
| CLI-008 | `chimes.mjs` sans argument échoue avec `ENOENT … undefined/open.pcm`, sans message d'usage (exécuté). | scripts/chimes.mjs:34 | INTERNE |
| CLI-009 | `esp32sim.sh [options]` compile le firmware avec `sim`, assemble `flash.bin`, puis émule 10 s. Les options suivantes vont à l'émulateur et peuvent remplacer les siennes. | scripts/esp32sim.sh:50-68 | OBLIGATOIRE |
| CLI-010 | `esp32sim.sh --build` (en premier argument seulement) s'arrête après l'assemblage, code 0. | scripts/esp32sim.sh:18-22, 64-66 | OBLIGATOIRE |
| CLI-011 | `espflash` ou l'éditeur de liens Xtensa absent, ou correctif inapplicable : code 1 et message `esp32sim.sh : …`. | scripts/esp32sim.sh:24-32, 44-45 | OBLIGATOIRE |
| CLI-012 | Tout va dans `${XDG_CACHE_HOME:-~/.cache}/board-esp-esp32sim`. L'émulateur n'est recompilé que si la révision ou le correctif change. | scripts/esp32sim.sh:13-14, 34-48 | OBLIGATOIRE |
| CLI-013 | `flash.bin` est refait à chaque lancement (32 Mo, bootloader et table du dépôt, image en `ota_0`) : aucun état ne passe d'une émulation à l'autre. | scripts/esp32sim.sh:53-55 | OBLIGATOIRE |
| CLI-014 | Les ROM sont téléchargées et vérifiées, sauf si `ESP32SIM_ROM_DIR` désigne un dossier, qui n'est pas modifié. | scripts/esp32sim.sh:57-62 | OBLIGATOIRE |
| CLI-015 | `release.sh` accepte `--features`, `--notes`, `--dry-run`, `--yes`, `-h` et `--help` (aide, code 0). Option inconnue : code 2. Option sans valeur : code 127 (exécuté sur la même construction bash). | scripts/release.sh:22-31 | OBLIGATOIRE |
| CLI-016 | `release.sh` refuse (code 1) : version introuvable, arbre non propre (hors `.superpowers`), donnée personnelle, étiquette déjà locale ou distante, GitHub illisible, chaîne Xtensa absente, ELF absent, image plus grande que `ota_0`. | scripts/release.sh:33-86, 101-127 | OBLIGATOIRE |
| CLI-017 | La compilation est verrouillée (`--locked`) et remplace le dossier personnel par `/build` et le dépôt par `/board-esp` dans les chemins gardés. | scripts/release.sh:88-99 | OBLIGATOIRE |
| CLI-018 | Produit : `$CARGO_TARGET_DIR/release-assets/board-esp.bin` (défaut `~/.cache/board-esp-mac-build`), image d'application seule, contrôlée par `check-private.sh`. Chemin, taille et SHA-256 affichés. | scripts/release.sh:107-131 | OBLIGATOIRE |
| CLI-019 | `--dry-run` s'arrête là, code 0, avec un avertissement si le commit n'est pas poussé. | scripts/release.sh:133-139 | OBLIGATOIRE |
| CLI-020 | La publication exige un commit poussé, `gh`, et la réponse exacte `oui` au terminal, ou `--yes`. Autre réponse ou pas de terminal : code 1. | scripts/release.sh:141-161 | OBLIGATOIRE |
| CLI-021 | Publication : `gh release create v{version}` avec l'image, le commit, et les notes (défaut `Version {version}`) suivies de `Features : {liste ou aucune}`. | scripts/release.sh:38-41, 163-164 | OBLIGATOIRE |
| CLI-022 | `web.sh` compile la page, copie Stack UI, puis sert `http://127.0.0.1:8765/`. Avec `--build`, il s'arrête avant de servir, code 0. | scripts/web.sh:28-39 | OBLIGATOIRE |
| CLI-023 | `web.sh` refuse (code 1) une version de `wasm-bindgen` différente de celle du `Cargo.lock`, et donne la commande d'installation. | scripts/web.sh:15-26 | OBLIGATOIRE |
| CLI-024 | `web.sh` écrit `board-web/www/pkg/` et `board-web/www/stack-ui/` (ignorés par Git), et compile dans `~/.cache/board-esp-web` par défaut. | scripts/web.sh:13, 29-34 | OBLIGATOIRE |
| CLI-025 | `sync-stack-ui.sh <clone>` recopie jetons, feuille, police et licence dans `ui/stack-ui/`, corrige l'URL de la police et écrit `VERSION`. Fin : `Stack UI {hash} copié.` | scripts/sync-stack-ui.sh:16-36 | OBLIGATOIRE |
| CLI-026 | `sync-stack-ui.sh` : argument absent ou dossier sans `tokens.css` = code 2 ; clone modifié = code 1 ; URL de police introuvable = code 1 (la copie est alors déjà en partie faite). | scripts/sync-stack-ui.sh:12-34 | OBLIGATOIRE |
| CLI-027 | `bootloader/build.sh` et `reference-c/*/build.sh` compilent dans l'image ESP-IDF 6.1 figée, avec podman, sinon docker, sinon code 1. Aucun ne flashe. | bootloader/build.sh ; reference-c/veille/build.sh ; reference-c/bilan/build.sh | OBLIGATOIRE |
| CLI-028 | `reference-c/bilan/build.sh <full ou partial> <screen ou radios>` : mauvais arguments = code 2 ; image de plus de 4 Mio = code 1. | reference-c/bilan/build.sh | OBLIGATOIRE |

## 13. Bugs et anomalies apparents

Trouvés à la lecture, non reproduits sur la carte. Le portage doit décider pour chacun : garder ou corriger. Un banc d'équivalence strict les verrait comme des différences.

1. **Tactile décalé d'un pixel.** L'inversion calcule 466 − x, puis borne à 465 (`main.rs:464-471`, crate cst92xx, `model/src/touch.rs:29`). Un brut de 0 et un brut de 1 donnent 465, un brut de 465 donne 1. La position 0 n'est atteinte que par un brut de 466. Même chose en y.
2. **Prise perdue sans signal.** `open` note le tour ouvert avant d'écrire dans la file de 8 (`audio.rs:129-135, 207-211`). File pleine : la commande est perdue, aucun défaut n'est signalé et l'interface croit écouter. Peu probable.
3. **Image perdue.** Après un envoi raté, `app.drawn()` est quand même appelé et rien ne redemande un dessin (`main.rs:786-797`). L'ancienne image reste jusqu'au prochain changement.
4. **Batterie vidée après un échec de dalle ou de Slint.** La boucle finale ne redémarre pas, ne dort pas et garde le wake lock (`main.rs:297-300`).
5. **Boucle active au repos.** Si `blocked()` devient vrai pendant la veille légère, la boucle tourne à un tick par tour, dalle éteinte, au lieu d'attendre (`main.rs:811, 830`).
6. **`check-private.sh` incomplet.** `git log -p` ne montre par défaut ni les diffs des fusions ni le contenu des binaires. Une ligne vide dans la liste privée refuse tout.
7. **`release.sh`.** Le contrôle « commit poussé » ne bloque qu'après toute la compilation (lignes 78 et 142). Le code 127 d'une option sans valeur diffère du code 2 d'une option inconnue. Les étapes numérotées sautent la 3.
8. **Restes.** Partition `storage` inutilisée. `reference-c/bilan/README.md` cite `src/bin/bilan.rs`, absent du dépôt. Le commentaire de `web.sh:16` dit que le `Cargo.lock` naît à la première compilation, alors qu'il est suivi par Git.

**Documents périmés.** Les phases et archives décrivent des comportements retirés : ALDO1 coupé en veille, disque d'inclinaison, enregistreur, réglage du volume, essai de coexistence, NLMS. `reference-c/veille` coupe ALDO1, ce que le firmware ne fait plus : sa mesure de courant ne serait plus comparable.

## 14. Tâches, interruptions et cœurs

Un seul cœur sert (ProCpu). Le second n'est jamais démarré.

| Fil | Priorité | Pile | Tâches |
| --- | --- | --- | --- |
| Principal | 0 | pile principale de l'éditeur de liens | boucle d'écran et Slint, tâche réseau, pile IP, rapport `Times:` |
| Entrées | 1 | 8 192 | boutons, repos des codecs et de l'IMU, jauge, tactile |
| Audio | 1 | 16 384 | une tâche : prises, bips, voix |
| Bluetooth | 2 | 20 480 | contrôleur et hôte |
| Repos | la plus basse | esp-rtos | crochet de veille légère |

Les tâches internes d'esp-radio (Wi-Fi, contrôleur Bluetooth) s'ajoutent, avec leurs propres priorités.

- **Interruptions** : I2C1 et GPIO sont liés au cœur du fil d'entrées, DMA_CH1 et I2S0 au fil audio. SPI2 et DMA_CH0 servent en attente active : l'envoi d'une image (au moins 21,7 ms) occupe la priorité 0, et les fils de priorité 1 et 2 le préemptent. C'est la raison des priorités : avant ce réglage, l'écran bloquait l'audio jusqu'à 74 ms.
- **Échanges entre fils** : files de 8 (boutons, tactile, audio, événements Bluetooth), signaux et cellules sous section critique, un `Watch` à 4 récepteurs pour le mode repos.
- **Hypothèse à garder** : l'écran lit `PLAYING` juste après avoir demandé un bip (`main.rs:761-762`). Cela marche parce que le fil audio préempte l'écran sur le même cœur. Avec FreeRTOS sur deux cœurs, il faut l'assurer autrement.

## 15. Crates et équivalents ESP-IDF 6.1

La colonne ESP-IDF vient des noms de composants connus et de `reference-c/`. Elle n'a pas été vérifiée dans la documentation 6.1 : à confirmer avant de s'engager.

| Crate (version) | Rôle | Équivalent ESP-IDF 6.1 | Risque |
| --- | --- | --- | --- |
| esp-hal 1.3 | GPIO, SPI, I2C, I2S, DMA, veille, RWDT | pilotes `esp_driver_*`, `esp_sleep`, `rtc_io`, `wdt_hal` | **Élevé** pour la veille : réveil par niveaux mixtes (ext0 + ext1), refus de la veille profonde, maintien de GPIO1/2, reprise de GPIO11 en entrée RTC |
| esp-rtos 0.5, embassy-executor, -time, -sync, -futures, -embedded-hal | ordonnanceur et tâches asynchrones | FreeRTOS (tâches, files, notifications), `esp_timer` | **Moyen** : chaque tâche asynchrone devient une tâche avec sa pile, alors que la RAM interne est très juste (52 octets libres au minimum pendant la phase 14). Le tick passe de 1 µs à 1 ms au mieux |
| Veille légère automatique d'esp-rtos | crochet de repos et wake locks | `esp_pm_configure` + `esp_pm_lock` | **Élevé** : comportement avec la liaison Bluetooth ouverte à 500 ms et réveil par GPIO à revalider sur la carte |
| esp-radio 1.0.0-rc.0 | Wi-Fi, contrôleur BLE, coexistence | `esp_wifi`, `esp_bt`, coexistence logicielle | Faible : mêmes blobs Espressif. Mémoire plus grande |
| trouble-host 0.8 | hôte BLE | NimBLE | **Élevé** : l'association enregistrée (format propre) doit être convertie, sinon chaque téléphone est à réassocier |
| embassy-net 0.9.1 | IP, DHCP, DNS | `esp_netif` + lwIP | Faible |
| embedded-tls 0.19 | TLS 1.3 avec racines épinglées | `esp-tls` / mbedTLS | Moyen : ordre des racines, dates non vérifiées sans heure et TLS 1.3 seul sont à configurer |
| sha2 0.10.9 | empreinte de mise à jour | mbedTLS / PSA | Faible |
| esp-bootloader-esp-idf 0.7 | table, OTA, otadata | `esp_ota_ops`, `esp_partition` | Faible : le bootloader est déjà celui d'ESP-IDF 6.1 |
| sequential-storage 8.0.2, embedded-storage-async | enregistrements dans `nvs` | `nvs_flash` | **Élevé** : format incompatible. Le modèle courant « effacer si l'initialisation échoue » détruirait le Wi-Fi et l'association. Lire l'ancien format avant toute ouverture par NVS |
| esp-hal-co5300 (vendu) | dalle QSPI | `esp_lcd` + `esp_lcd_co5300`, ou bibliothèque Waveshare | Moyen : séquence, décalage de 6 colonnes et envoi à dalle éteinte à reproduire |
| slint 1.19.1 | interface | Slint C++ pour ESP-IDF | Moyen à élevé : mêmes fichiers `.slint`, mais l'intégration (rendu logiciel, dessin entier, mémoire) est à refaire. LVGL imposerait de réécrire 1 371 lignes d'interface |
| cst92xx 0.2.4 | tactile | `esp_lcd_touch_cst9217` | Moyen : ne pas envoyer l'acquittement, lecture en deux temps, inversion |
| es8311 0.1.1, es7210 0.1.0 | codecs | `esp_codec_dev` | Moyen : séquences de registres différentes. Écrire les registres d'ici, ou comparer sur la carte |
| esp-alloc 0.12 | tas ordonné | `heap_caps_malloc`, seuils PSRAM | Moyen : l'ordre « PSRAM d'abord » n'est pas le réglage par défaut |
| esp-println, esp-backtrace, log | journal et panique | `esp_log`, console USB, panic handler | Faible : format de ligne différent |
| serde_json (dans `model/`) | messages | cJSON ou équivalent C++ | Voir l'inventaire du protocole |
| heapless, static_cell, critical-section | utilitaires | rien à remplacer | Nul |

## 16. Ce que l'émulateur esp32sim peut prouver

D'après `README.md:71-85`, `docs/plan.md:107-128` et le correctif `tools/esp32sim/amoled175c.patch`. Rien n'a été lancé ici.

| Peut prouver | Ne peut pas prouver |
| --- | --- |
| Démarrage réel : ROM, bootloader du dépôt, table, application | Bluetooth : le contrôleur bloque, d'où la feature `sim` |
| Image exacte de la dalle (`--tft-png`), donc séquence CO5300 et rendu | Son : les codecs ne sont que des registres, sans audio |
| Tactile et boutons rejoués à des instants précis (`--script`) | Réveil de veille : jamais essayé |
| I2C de la jauge, des codecs, de l'IMU et du tactile, au niveau des registres | Durées réelles : cache, PSRAM et débit d'écran |
| Wi-Fi, HTTPS et mise à jour, par le réseau du PC (version native) | Radio physique et consommation |
| Écran d'association sur une flash vide | État gardé entre deux lancements : `flash.bin` est refait à chaque fois |

- Le portage devra garder l'équivalent de la feature `sim`. L'émulateur a été conçu pour des firmwares ESP-IDF : un firmware porté devrait y démarrer, mais cela reste à essayer.
- Le correctif ajoute la carte `waveshare-amoled175c` : PWR sur GPIO3 au lieu d'un expandeur.
- Vitesse constatée par les documents : 10 s émulées en 40 s environ sur un Mac.
- Banc conseillé : esp32sim pour les écrans, les registres et le Wi-Fi ; tests sur ordinateur pour `model/` ; la carte pour le Bluetooth, le son, la veille et la consommation.

## 17. Dossier `reference-c/`

Rien ne l'utilise : ni le firmware, ni un script, ni la compilation. Seuls `.gitignore` et les documents le citent.

- `veille/` : programme ESP-IDF qui met la carte dans l'état du firmware avant la veille profonde, attend 10 s et dort, pour comparer les courants au multimètre. Le README et le plan disent que la mesure n'a pas été faite. Utile au portage comme exemple direct en C : maintien de GPIO1/2, ext0 sur PWR, ext1 sur BOOT et tactile, commandes QSPI de la dalle, arrêt de l'IMU.
- `bilan/` : programme ESP-IDF et LVGL 9.5 qui affiche deux scènes et imprime des lignes `BILAN` pour comparer C et Rust. Mesuré sur la carte. Utile pour les réglages `sdkconfig` (PSRAM octale, un cœur, NimBLE, coexistence) et pour l'interdiction d'ouvrir `nvs`. `esp_wifi_init` y échoue faute de mémoire dans la variante `partial` avec radios : un signal pour le portage.

## 18. Fichiers non Rust (147)

Liste complète de `git ls-files` sans les `.rs`. Les documents de `docs/archive/` ont été parcourus par titres et par recherche de mots-clés, non lus en entier. Le code de `reference-c/bilan/main/` n'a été lu qu'en partie ; `veille.c` en entier.

| Fichier | Rôle |
| --- | --- |
| `.cargo/config.toml` | cible, commande de flash, core et alloc recompilés |
| `.cargo/esp-config.toml` | filtre du journal |
| `.clippy.toml` | seuil de pile de clippy |
| `.gitignore` | fichiers ignorés |
| `AGENTS.md` | règles du projet pour les agents |
| `Cargo.lock` | versions figées du firmware |
| `Cargo.toml` | manifeste du firmware |
| `LICENSE` | GPL-3.0 |
| `README.md` | mode d'emploi du dépôt |
| `board-web/.cargo/config.toml` | cible WebAssembly |
| `board-web/Cargo.lock` | versions figées de la page |
| `board-web/Cargo.toml` | manifeste de la page |
| `board-web/rust-toolchain.toml` | chaîne Rust de la page |
| `board-web/www/badge-relay.js` | lien de la page avec le relais du Mac |
| `board-web/www/badge-relay.test.mjs` | tests de ce lien |
| `board-web/www/badge.css` | style de la page |
| `board-web/www/badge.js` | pilotage de la page du simulateur |
| `board-web/www/capture-worklet.js` | capture du micro du navigateur |
| `board-web/www/capture-worklet.test.mjs` | tests de la capture |
| `board-web/www/index.html` | page du simulateur |
| `bootloader/README.md` | origine, options et empreinte du bootloader |
| `bootloader/bootloader.bin` | bootloader ESP-IDF 6.1 flashé avec le firmware |
| `bootloader/build.sh` | compilation du bootloader en conteneur |
| `bootloader/sdkconfig.defaults` | options du bootloader |
| `certs/globalsign-root-ca.der` | racine TLS : heure (Cloudflare), expire le 28/01/2028 |
| `certs/gts-root-r4.der` | racine TLS : heure (Cloudflare), expire en 2036 |
| `certs/isrg-root-x1.der` | racine TLS : mise à jour (GitHub), voir l'inventaire réseau |
| `certs/isrg-root-x2.der` | racine TLS : mise à jour (GitHub), voir l'inventaire réseau |
| `certs/isrg-root-yr.der` | racine TLS : mise à jour (GitHub), voir l'inventaire réseau |
| `certs/sectigo-e46.der` | racine TLS : mise à jour (GitHub), voir l'inventaire réseau |
| `certs/usertrust-ecc.der` | racine TLS : mise à jour (GitHub), voir l'inventaire réseau |
| `docs/archive/demo.md` | archive : visite de la démonstration poc-0.6.1 |
| `docs/archive/design/essai-nlms.html` | archive : illustration de phase |
| `docs/archive/design/essai-nlms.webp` | archive : image d'illustration |
| `docs/archive/design/host-tests.sh` | archive : ancien script de test, cite des modules absents |
| `docs/archive/design/nlms-reference-numerique.html` | archive : illustration de phase |
| `docs/archive/design/nlms-reference-numerique.webp` | archive : image d'illustration |
| `docs/archive/design/nlms-sim.sh` | archive : ancien script de test, cite des modules absents |
| `docs/archive/design/phase-10-micros.html` | archive : illustration de phase |
| `docs/phases/2026-12-15-axp2101-phase-4-design.md` | spécification de phase, en partie périmée |
| `docs/phases/2026-12-15-buttons-phase-6-design.md` | spécification de phase, en partie périmée |
| `docs/phases/2026-12-15-cst92xx-phase-5-design.md` | spécification de phase, en partie périmée |
| `docs/phases/2026-12-15-slint-phase-3-design.md` | spécification de phase, en partie périmée |
| `docs/phases/2026-12-17-es8311-phase-9.md` | spécification de phase, en partie périmée |
| `docs/phases/2026-12-17-qmi8658-phase-8.md` | spécification de phase, en partie périmée |
| `docs/phases/2026-12-18-es7210-phase-10.md` | spécification de phase, en partie périmée |
| `docs/phases/2026-12-19-campagne-diagnostic-rx.md` | spécification de phase, en partie périmée |
| `docs/phases/2026-12-19-nlms-phase-10.md` | spécification de phase, en partie périmée |
| `docs/phases/2026-12-19-nlms-reference-numerique.md` | spécification de phase, en partie périmée |
| `docs/phases/2026-12-19-priorite-audio.md` | spécification de phase, en partie périmée |
| `docs/phases/2026-12-19-wifi-phase-11.md` | spécification de phase, en partie périmée |
| `docs/phases/2026-12-20-ota-phase-12.md` | spécification de phase, en partie périmée |
| `docs/phases/2026-12-21-ble-phase-13.md` | spécification de phase, en partie périmée |
| `docs/phases/2026-12-21-coexistence-phase-14.md` | spécification de phase, en partie périmée |
| `docs/phases/2026-12-21-flash-phase-15.md` | spécification de phase, en partie périmée |
| `docs/phases/2026-12-22-demo-bilan-phase-18.md` | spécification de phase, en partie périmée |
| `docs/phases/2026-12-22-simulateur-web-phase-7.md` | spécification de phase, en partie périmée |
| `docs/phases/2026-12-22-veille-phase-16.md` | spécification de phase, en partie périmée |
| `docs/plan.md` | plan du projet, jalons, écarts avec le C |
| `docs/superpowers/specs/2026-12-22-badge-vocal-design.md` | spécification du badge |
| `design/board-esp.bleed` | maquettes des écrans et des alertes |
| `docs/superpowers/specs/2026-12-27-alertes-badge-design.md` | spécification des alertes |
| `docs/superpowers/specs/2026-12-28-double-appui-et-notifications-design.md` | spécification du double appui et des notifications |
| `host-tests/records/Cargo.lock` | versions figées des tests de stockage |
| `host-tests/records/Cargo.toml` | manifeste des tests de stockage |
| `model/Cargo.lock` | versions figées de la logique |
| `model/Cargo.toml` | manifeste de la logique |
| `model/sounds/alert.pcm` | bip d'alerte |
| `model/sounds/cancelled.pcm` | bip d'annulation |
| `model/sounds/open.pcm` | bip d'ouverture du micro |
| `model/sounds/sent.pcm` | bip d'envoi |
| `model/tests/data/adpcm-vectors.txt` | vecteurs ADPCM, à réutiliser dans le banc |
| `model/tests/data/alert-messages.txt` | messages d'alerte, à réutiliser |
| `model/tests/data/link-vectors.txt` | vecteurs du protocole, à réutiliser |
| `partitions.csv` | table de partitions |
| `reference-c/bilan/CMakeLists.txt` | projet IDF |
| `reference-c/bilan/README.md` | mode d'emploi et écarts |
| `reference-c/bilan/build.sh` | compilation en conteneur |
| `reference-c/bilan/dependencies.lock` | composants figés |
| `reference-c/bilan/main/CMakeLists.txt` | composant principal |
| `reference-c/bilan/main/Kconfig.projbuild` | options full/partial et radios |
| `reference-c/bilan/main/bilan.c` | scènes et mesures |
| `reference-c/bilan/main/display.c` | démarrage de l'écran et comptage des images |
| `reference-c/bilan/main/display.h` | interface de display.c |
| `reference-c/bilan/main/idf_component.yml` | Waveshare 3.0.0 et LVGL 9.5.0 |
| `reference-c/bilan/main/radios.c` | démarrage BLE et Wi-Fi |
| `reference-c/bilan/main/radios.h` | interface de radios.c |
| `reference-c/bilan/sdkconfig.defaults` | réglages communs |
| `reference-c/bilan/sdkconfig.full` | réglages comparables au Rust |
| `reference-c/bilan/sdkconfig.partial` | réglages de l'exemple Waveshare |
| `reference-c/bilan/sdkconfig.radios` | réglages des radios |
| `reference-c/veille/CMakeLists.txt` | projet IDF |
| `reference-c/veille/README.md` | mode d'emploi |
| `reference-c/veille/build.sh` | compilation en conteneur |
| `reference-c/veille/main/CMakeLists.txt` | composant principal |
| `reference-c/veille/main/veille.c` | veille profonde de référence |
| `reference-c/veille/sdkconfig.defaults` | réglages |
| `rtc_retain.x` | garde de la RTC réservée au bootloader |
| `rust-toolchain.toml` | chaîne Rust esp |
| `scripts/check-private.sh` | contrôle des données personnelles |
| `scripts/chimes.mjs` | fabrique des bips |
| `scripts/esp32sim.sh` | émulation du firmware |
| `scripts/release.sh` | publication GitHub |
| `scripts/sync-stack-ui.sh` | copie de Stack UI |
| `scripts/web.sh` | simulateur web |
| `tools/esp32sim/amoled175c.patch` | modèle de la carte 1.75C pour l'émulateur |
| `tools/esp32sim/upstream` | adresse et révision de l'émulateur |
| `ui/badge.slint` | interface complète du badge |
| `ui/stack-ui/Figtree-Variable.ttf` | police |
| `ui/stack-ui/OFL.txt` | licence de la police |
| `ui/stack-ui/VERSION` | commit de Stack UI copié |
| `ui/stack-ui/bundle.css` | feuille Stack UI pour la page |
| `ui/stack-ui/tokens.css` | jetons CSS |
| `ui/stack-ui/tokens.json` | jetons de référence, comparés par un test |
| `ui/stack_tokens.slint` | jetons de style, écrits à la main |
| `vendor/esp-hal-co5300/Cargo.toml` | manifeste du pilote |
| `vendor/esp-hal-co5300/LICENSE-APACHE` | licence |
| `vendor/esp-hal-co5300/LICENSE-MIT` | licence |
| `vendor/esp-hal-co5300/README.md` | origine et adaptation du pilote |

## 19. Modules Rust et nombre de lignes

Lignes totales, tests et commentaires compris.

| Module | Lignes | Rôle |
| --- | --- | --- |
| `board-web/src/badge/mod.rs` | 131 | simulateur, hors périmètre |
| `board-web/src/badge/phone.rs` | 1269 | simulateur, hors périmètre |
| `board-web/src/badge/phone/alerts.rs` | 739 | simulateur, hors périmètre |
| `board-web/src/badge/relay.rs` | 158 | simulateur, hors périmètre |
| `board-web/src/badge/relay/tests.rs` | 344 | simulateur, hors périmètre |
| `board-web/src/badge/runtime.rs` | 325 | simulateur, hors périmètre |
| `board-web/src/badge/runtime/tests.rs` | 671 | simulateur, hors périmètre |
| `board-web/src/lib.rs` | 6 | simulateur, hors périmètre |
| `board-web/src/screen.rs` | 92 | simulateur, hors périmètre |
| `board-web/src/sim.rs` | 774 | simulateur, hors périmètre |
| `build.rs` | 137 | édition de liens |
| `docs/archive/design/nlms-sim.rs` | 836 | archive du NLMS |
| `host-tests/records/src/lib.rs` | 231 | tests du stockage |
| `model/build.rs` | 155 | logique, hors périmètre |
| `model/examples/badge_shots.rs` | 20 | logique, hors périmètre |
| `model/src/adpcm.rs` | 204 | logique, hors périmètre |
| `model/src/badge/alerts.rs` | 1643 | logique, hors périmètre |
| `model/src/badge/app.rs` | 1024 | logique, hors périmètre |
| `model/src/badge/browse.rs` | 812 | logique, hors périmètre |
| `model/src/badge/capture.rs` | 594 | logique, hors périmètre |
| `model/src/badge/gesture.rs` | 161 | logique, hors périmètre |
| `model/src/badge/memory.rs` | 201 | logique, hors périmètre |
| `model/src/badge/messages.rs` | 186 | logique, hors périmètre |
| `model/src/badge/mod.rs` | 17 | logique, hors périmètre |
| `model/src/badge/network.rs` | 1490 | logique, hors périmètre |
| `model/src/badge/playback.rs` | 499 | logique, hors périmètre |
| `model/src/badge/rest.rs` | 95 | logique, hors périmètre |
| `model/src/badge/session.rs` | 1258 | logique, hors périmètre |
| `model/src/badge/speaker.rs` | 246 | logique, hors périmètre |
| `model/src/badge/state.rs` | 1947 | logique, hors périmètre |
| `model/src/badge/text.rs` | 221 | logique, hors périmètre |
| `model/src/badge/wire.rs` | 796 | logique, hors périmètre |
| `model/src/ble_logic.rs` | 72 | logique, hors périmètre |
| `model/src/button.rs` | 108 | logique, hors périmètre |
| `model/src/clock.rs` | 39 | logique, hors périmètre |
| `model/src/credentials.rs` | 248 | logique, hors périmètre |
| `model/src/digits.rs` | 48 | logique, hors périmètre |
| `model/src/lib.rs` | 27 | logique, hors périmètre |
| `model/src/net_state.rs` | 614 | logique, hors périmètre |
| `model/src/networks.rs` | 184 | logique, hors périmètre |
| `model/src/ota_logic.rs` | 780 | logique, hors périmètre |
| `model/src/persist_logic.rs` | 25 | logique, hors périmètre |
| `model/src/power_logic.rs` | 170 | logique, hors périmètre |
| `model/src/release.rs` | 699 | logique, hors périmètre |
| `model/src/rules.rs` | 260 | logique, hors périmètre |
| `model/src/tone.rs` | 22 | logique, hors périmètre |
| `model/src/touch.rs` | 83 | logique, hors périmètre |
| `model/tests/badge.rs` | 703 | logique, hors périmètre |
| `model/tests/common/mod.rs` | 860 | logique, hors périmètre |
| `model/tests/stack_tokens.rs` | 79 | logique, hors périmètre |
| `src/axp2101.rs` | 479 | jauge et ALDO1 (tests dès la ligne 165) |
| `src/bin/main.rs` | 832 | démarrage, entrées, boucle d'écran |
| `src/bin/main/audio.rs` | 894 | prises, bips, voix, codecs |
| `src/bin/main/ble.rs` | 921 | Bluetooth (hors périmètre) |
| `src/bin/main/board_bus.rs` | 189 | adaptation des lectures tactiles (tests dès 57) |
| `src/bin/main/framebuffer.rs` | 111 | partage de la PSRAM (tests dès 32) |
| `src/bin/main/http.rs` | 330 | analyse HTTP |
| `src/bin/main/https.rs` | 352 | client TLS |
| `src/bin/main/https_time.rs` | 127 | heure |
| `src/bin/main/net.rs` | 1222 | Wi-Fi (hors périmètre) |
| `src/bin/main/ota.rs` | 814 | mise à jour et watchdog (hors périmètre sauf RWDT) |
| `src/bin/main/power.rs` | 507 | veille profonde, codecs, réveil |
| `src/bin/main/records.rs` | 221 | enregistrements |
| `src/bin/main/rest.rs` | 89 | veille légère |
| `src/bin/main/stack.rs` | 65 | mesure des piles |
| `src/bin/main/store.rs` | 179 | accès à la flash |
| `src/bin/main/times.rs` | 96 | ligne des temps |
| `src/lib.rs` | 1 | exporte `axp2101` |
| `vendor/esp-hal-co5300/host-tests/waveshare_1_75c.rs` | 141 | pilote CO5300 |
| `vendor/esp-hal-co5300/src/driver.rs` | 499 | pilote CO5300 |
| `vendor/esp-hal-co5300/src/graphics.rs` | 233 | pilote CO5300 |
| `vendor/esp-hal-co5300/src/lib.rs` | 28 | pilote CO5300 |
| `vendor/esp-hal-co5300/src/registers.rs` | 76 | pilote CO5300 |
| `vendor/esp-hal-co5300/src/transport.rs` | 200 | pilote CO5300 |

Totaux : board-web 4509, firmware 7566, docs 836, host-tests 231, model 16590, vendor 1177. Interface `ui/badge.slint` : 1371 lignes.
