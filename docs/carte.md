# Essais sur le badge

Ce que ni le code sur ordinateur ni l'émulateur ne peuvent prouver. Avant un flash, sauvegarder la
mémoire du badge dans `.local/`. Chaque essai demande le badge branché au poste qui le flashe.
L'émulateur n'associe ni ne chiffre une liaison Bluetooth (`docs/cli.md` d'esp32sim, `--ble full` :
« Pairing [...] unsupported ») : tout ce qui demande le téléphone se joue sur la carte.
Il ne sait pas non plus mettre un pilote en panne : ces essais demandent une image modifiée. Pour
HW-115, la broche doit monter dans la milliseconde qui précède la veille, un instant qui n'est pas le
même dans les deux firmwares et qu'un script commun ne peut donc pas viser.

| Identifiant | Essai | Résultat attendu | Présence de l'utilisateur |
| --- | --- | --- | --- |
| HW-007 | Démarrer le firmware et lire le journal série, puis afficher plusieurs écrans complets à la suite et redémarrer dix fois. | La PSRAM s'ouvre en octal à 80 MHz avant l'ordonnanceur, à chaque démarrage, et aucune image n'est corrompue. | Brancher le badge et regarder l'écran. |
| HW-180 | Écrire un réseau Wi-Fi et associer un téléphone, relever `otadata`, `nvs` et `storage`, puis flasher par câble avec la commande du dépôt et relire ces trois partitions avant le premier démarrage. | Chargeur et table du dépôt, application dans `ota_0`, `otadata` effacée, `nvs` et `storage` inchangées, journal ouvert. | Brancher le badge et lancer le flash. |
| HW-016 | Associer le téléphone, relever l'identifiant de session que l'application reçoit, redémarrer le badge et le relever de nouveau. | Deux identifiants différents, chacun de 16 chiffres hexadécimaux minuscules. | Oui : redémarrer et lire l'application. |
| HW-090 | Changer un réglage de notes depuis le téléphone, attendre l'extinction de l'écran, couper l'alimentation et redémarrer. | Le réglage est conservé. | Oui. |
| HW-122 | Sonde sur GPIO9 (BCLK) : au repos, puis pendant une prise et pendant une lecture. | Horloge seulement pendant la prise et la lecture. | Oui : badge associé au téléphone, parler ou écouter. |
| HW-123 | Pendant qu'une réponse est lue, ouvrir une prise. | La voix s'arrête avant que le micro s'ouvre. | Oui : badge associé au téléphone, parler ou écouter. |
| HW-124 | Laisser lire une réponse plus longue que le délai d'extinction. | La lecture ne se coupe pas et la carte ne dort pas avant sa fin. | Oui : badge associé au téléphone, parler ou écouter. |
| HW-133 | Envoyer plus de huit demandes de son pendant que le fil audio est occupé (ouvrir et annuler des prises en rafale) et lire le journal. | La commande en trop est perdue avec `Audio: a request was lost`. | Oui : badge associé au téléphone, parler ou écouter. |
| HW-134 | Ouvrir deux fois le même tour depuis le téléphone. | La seconde ouverture ne refait ni bip ni prise. | Oui : badge associé au téléphone, parler ou écouter. |
| HW-135 | Ouvrir une prise avec bip en filmant avec le son, ou sonde sur GPIO10 et GPIO46. | Silence 220 ms, bip 200 ms, queue 100 ms, ampli coupé, puis micro environ 540 ms après la demande. | Oui : badge associé au téléphone, parler ou écouter. |
| HW-140 | Fermer une prise et écouter la fin de l'enregistrement reçu. | Dernier bloc complété de silence, message de fin après lui, rien de coupé. | Oui : badge associé au téléphone, parler ou écouter. |
| HW-141 | Annuler une prise en cours. | Aucun dernier bloc n'arrive au téléphone. | Oui : badge associé au téléphone, parler ou écouter. |
| HW-142 | Pendant une prise, boucher le micro ne suffit pas : image d'essai qui coupe l'horloge du micro 600 ms. | `Audio: the microphone stopped (full: false), reopening it`, puis la prise continue. | Oui : badge associé au téléphone, parler ou écouter. |
| HW-143 | Même image, horloge du micro coupée pour de bon. | `Audio: no sound from the microphone, the take ends`, service vocal indisponible pour ce tour. | Oui : badge associé au téléphone, parler ou écouter. |
| HW-145 | Faire lire une réponse, sonde sur GPIO8 et GPIO46. | Ampli monté après le départ du DMA sur 220 ms de silence, 100 ms de silence, puis ampli coupé. | Oui : badge associé au téléphone, parler ou écouter. |
| HW-147 | Lire une réponse en éloignant le téléphone pour retarder les blocs. | Silences de 20 ms sans coupure de l'ampli, redémarrages comptés au journal. | Oui : badge associé au téléphone, parler ou écouter. |
| HW-148 | Image d'essai qui arrête le DMA d'émission pendant une réponse. | Après 500 ms : `Audio: the speaker is stuck`, voix arrêtée. | Oui : badge associé au téléphone, parler ou écouter. |
| HW-149 | Faire arriver une réponse pendant le bip. | La réponse remplace le bip, ampli toujours allumé. | Oui : badge associé au téléphone, parler ou écouter. |
| HW-150 | Toucher pour faire taire pendant une réponse, puis pendant un bip. | La voix s'arrête ; le bip va au bout. | Oui : badge associé au téléphone, parler ou écouter. |
| HW-152 | Enchaîner deux réponses, sonde sur GPIO8. | 20 ms de silence au moins entre les deux. | Oui : badge associé au téléphone, parler ou écouter. |
| HW-153 | Laisser le badge s'endormir juste après une réponse. | Son coupé avant la veille, sans claquement ni `Audio: the speaker did not stop in time`. | Oui : badge associé au téléphone, parler ou écouter. |
| HW-154 | Badge associé, écran éteint par la veille : faire demander une permission par le téléphone, en filmant avec le son. | L'écran se rallume d'abord, le bip d'alerte vient ensuite. | Oui : badge associé au téléphone, parler ou écouter. |
| HW-157 | Pendant une prise, appuyer, toucher et faire changer la jauge, journal ouvert. | Aucun évènement perdu : jauge, téléphone, tactile, son, boutons puis dessin à chaque tour. | Oui : badge associé au téléphone, parler ou écouter. |
| HW-161 | Recevoir des notes pendant une prise, couper l'alimentation juste après sa fin, puis recommencer en coupant pendant la prise. | Enregistrées après la prise, pas pendant. | Oui : badge associé au téléphone, parler ou écouter. |
| HW-163 | Couper et rétablir la liaison Bluetooth. | Le téléphone réaffiche la charge dès son premier message. | Oui : badge associé au téléphone, parler ou écouter. |
| HW-164 | Associer un téléphone neuf, puis redémarrer le badge. | Le code s'affiche, et l'association survit au redémarrage. | Oui : badge associé au téléphone, parler ou écouter. |
| HW-021 | Image d'essai dont l'initialisation de la dalle rend une erreur. | Pas de redémarrage : `Waveshare Rust: PSRAM=… bytes` chaque seconde, sans veille. | Oui : lire le journal série et regarder l'écran. |
| HW-040 | Image d'essai dont l'ouverture de l'I2C rend une erreur. | `I2C1 unavailable: no audio, gauge nor touch`, puis l'écran et les boutons continuent. | Oui : lire le journal série et regarder l'écran. |
| HW-067 | Image d'essai dont un envoi d'image sur deux rend une erreur. | `CO5300: frame transfer failed: …` et le badge continue. | Oui : lire le journal série et regarder l'écran. |
| BLE-007 | Image d'essai dont la première annonce Bluetooth échoue, puis image dont le contrôleur ne s'ouvre pas. | Nouvelle annonce 1 s plus tard ; sans contrôleur, le badge marche sans Bluetooth. | Oui : chercher le badge depuis le téléphone. |
| HW-101 | Image d'essai dont la mise au repos des codecs ne répond pas, puis laisser l'écran s'éteindre. | Après 500 ms : `Rest: the codecs did not answer in time`, et le badge continue. | Oui : lire le journal. |
| HW-115 | Image d'essai qui force une broche de réveil au niveau actif juste avant la veille profonde. | `Sleep: refused, restarting`, redémarrage ; PWR haut compte comme un réveil par PWR. | Oui : lire le journal. |
