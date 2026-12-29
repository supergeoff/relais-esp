# Inventaire de l'interface : scène du badge et page web

Sources lues : `ui/badge.slint` (1 371 lignes), `ui/stack_tokens.slint`, `ui/stack-ui/`, `model/build.rs`, `model/examples/badge_shots.rs`, `model/tests/common/mod.rs`, `model/src/badge/app.rs` et `gesture.rs` (tactile et défilement), `board-web/` en entier, et les sources de Slint 1.19.1 (rendu logiciel, texte, Flickable).

Conventions :
- **OBLIGATOIRE** : visible ou audible, ou attendu par un protocole. **INTERNE** : le portage peut faire autrement.
- Positions et tailles en pixels de l'écran, 466 × 466. `x y l×h`. « 24/400 » = taille 24, graisse 400. « il » = facteur d'interligne.
- Les chemins courts : `badge.slint` = `ui/badge.slint` ; `www/` = `board-web/www/` ; `web/` = `board-web/src/`.
- Les règles de la machine à états (`state.rs`, `alerts.rs`, `network.rs`…) relèvent des autres inventaires. Ici : ce que la scène affiche et émet.

**Précision de périmètre.** Il n'y a **pas** de « relais Bluetooth Web » : la page n'appelle jamais Web Bluetooth. Elle parle à un relais lancé sur le Mac par **WebSocket** (`ws://127.0.0.1:8766/badge`).
Il n'y a **aucune image** dans l'interface, et `vendor/` ne contient que `esp-hal-co5300`, le pilote de l'écran, non lu ici.

---

# Partie 1 : la scène

## 1.1 Écran, couleurs, texte

- **UI-001** OBLIGATOIRE : surface de 466 × 466, une seule fenêtre. `badge.slint:1189-1190`
- **UI-002** OBLIGATOIRE : fond `#0b0b0b` sur toutes les pages, `#000000` en veille. `badge.slint:1192`. En RGB565 tronqué puis étendu, le fond des captures vaut `#080808`.
- **UI-003** OBLIGATOIRE : masque circulaire dessiné en dernier : rectangle −120 −120 706×706, bordure 120 de la couleur du fond, rayon 353, donc un trou de rayon 233 centré en (233, 233). Il cache tout contenu hors du disque. `badge.slint:1362-1370`
- **UI-004** INTERNE (mais visible dans les captures) : l'antialiasing de ce masque laisse un liseré d'environ 980 pixels plus sombres que le fond (`#000400` et `#000800`) entre les rayons 232,5 et 233,3 (mesuré sur `accueil.ppm`). À reproduire seulement si l'on vise l'égalité stricte.
- **UI-005** OBLIGATOIRE : couleurs du thème sombre. `stack_tokens.slint:1-44`

| Jeton | Valeur | Jeton | Valeur |
|---|---|---|---|
| background | `#0b0b0b` | warning | `#f5b83d` |
| foreground | `#ececec` | warning-surface | `#f5b83d29` |
| card | `#151515` | destructive | `#ff7b72` |
| muted | `#1c1c1c` | destructive-surface | `#ff7b7229` |
| muted-foreground | `#a3a3a3` | button-secondary-bg | `#242424` |
| border | `#ffffff1f` | button-danger-bg | `#ff7b7229` |
| accent | `#2f2f2f` | button-danger-text | `#ff7b72` |

- **UI-006** OBLIGATOIRE : rayons : sm 10, md 16, lg 19, xl 26. `stack_tokens.slint`
- **UI-007** INTERNE : jetons jamais utilisés par la scène : `accent-foreground`, `success`, `radius-inner` (13), `radius-pill` (1598).
- **UI-008** INTERNE : `model/tests/stack_tokens.rs` vérifie que chaque jeton vaut celui de Stack UI, longueurs × 1,6 arrondies au pixel. Garder un contrôle équivalent.
- **UI-009** OBLIGATOIRE : police unique Figtree (fichier variable `ui/stack-ui/Figtree-Variable.ttf`, licence OFL). `badge.slint:1191`
- **UI-010** OBLIGATOIRE : styles de texte :

| Style | Taille/graisse | il | Couleur, alignement | Lignes |
|---|---|---|---|---|
| Caption | 21/500 | 1,2 | muted-foreground, centré, retour à la ligne | `badge.slint:15-22` |
| Body | 24/400 | 1,286 | foreground, centré, retour | `badge.slint:24-31` |
| ModalTitle | 35/700 | 1,048 | foreground, centré, retour | `badge.slint:33-40` |
| ItemTitle | 26/700 | 1,065 | foreground, centré, retour | `badge.slint:42-49` |
| titre de page | 51/700, espacement −1 px | 0,918 | foreground, centré | `badge.slint:196-204`, `358-366` |
| titre de section | 29/700 | 1,057 | foreground, centré, retour | `badge.slint:234-242` |
| body-sm | 22/400 | 1,231 | foreground | `badge.slint:367-375`, `557-564` |
| caption-strong | 19/600 | 1 (1,045 dans les messages) | selon le composant | `badge.slint:82-88`, `549-556` |
| bouton | 24/600 | 1 | selon le composant, centré | `badge.slint:104-111` |
| titre de rangée | 24/500 | 1,107 | foreground, à gauche | `badge.slint:453-463` |
| détail de rangée | 21/400 | 1,16 | muted-foreground, à gauche, retour | `badge.slint:464-471` |

- **UI-011** OBLIGATOIRE : 11 couples taille × graisse réellement dessinés : 21, 22, 24 en 400 ; 21, 24 en 500 ; 19, 24 en 600 ; 26, 29, 35, 51 en 700. `model/build.rs`, fichier généré `badge.rs`
- **UI-012** OBLIGATOIRE : jeu de caractères fermé, propriété `charset`, identique à `CHARSET` (`model/src/badge/text.rs`). `badge.slint:1094-1095`. Un caractère absent ne dessine rien mais avance de la taille de la police.
- **UI-013** INTERNE : `●` figure dans les 166 glyphes générés par Slint, mais Figtree ne le contient pas (il vient d'une police de secours de la machine de compilation) et la scène ne le dessine jamais. L'exclure du portage.
- **UI-014** OBLIGATOIRE : le mot de passe masqué s'écrit avec `•`. `model/src/badge/network.rs:680`

## 1.2 Composants partagés

- **UI-020** OBLIGATOIRE : **Pill** : hauteur 42, rayon 21, marges latérales 16, texte 19/600, centrée dans la largeur donnée. Par défaut encre muted-foreground sur muted. `badge.slint:52-91`
- **UI-021** OBLIGATOIRE : pastille optionnelle de Pill : disque 11×11 (rayon 5,5), centré en hauteur, à 10 px du texte. Variante creuse : fond transparent, bordure 2. `badge.slint:70-80`
- **UI-022** OBLIGATOIRE : **Button** : hauteur 77 par défaut, largeur minimale = texte + 58, rayon 16, fond button-secondary-bg, texte 24/600 centré. `badge.slint:93-114`
- **UI-023** OBLIGATOIRE : la zone tactile d'un Button est tout son rectangle. Aucun retour visuel à l'appui. `badge.slint:113`
- **UI-024** OBLIGATOIRE : **Center** : colonne 57 0 352×466, contenu centré en hauteur, écart 19. `badge.slint:117-124`
- **UI-025** OBLIGATOIRE : **Hint** : Caption à x 89, largeur 288, y donné par la page. `badge.slint:127-130`
- **UI-026** OBLIGATOIRE : **List** : colonne à marges latérales 61 (contenu large de 344), haut 64, ou 6 sous un bandeau, bas 122, écart 16. `badge.slint:402-411`
- **UI-027** OBLIGATOIRE : **Group** : fond card, bordure 1 px border, rayon 26, marge intérieure 1. `badge.slint:413-424`
- **UI-028** OBLIGATOIRE : **Row** : hauteur max(90, contenu), marges 19 en haut et en bas, 25 sur les côtés, écart 3, contenu centré en hauteur. `badge.slint:427-451`
- **UI-029** OBLIGATOIRE : fond de Row accent si sélectionnée, sinon transparent ; coins hauts de rayon 26 pour la première, coins bas pour la dernière. `badge.slint:440-444`
- **UI-030** OBLIGATOIRE : titre de Row sur une ligne avec ellipse, ou entier avec retour à la ligne si `wraps` ; gris si `inactive`. `badge.slint:453-463`
- **UI-031** OBLIGATOIRE : séparateur de Row : 1 px border en haut, sauf pour la première. `badge.slint:474-478`
- **UI-032** OBLIGATOIRE : zone tactile de Row : toute la rangée, sans retour visuel. `badge.slint:480`
- **UI-033** OBLIGATOIRE : **RequestPill** : « Question » ou « À autoriser » en warning sur warning-surface, « Nouveau message » en foreground sur muted ; toujours une pastille. `badge.slint:633-640`
- **UI-034** OBLIGATOIRE : **Warning** : Caption en couleur warning. `badge.slint:642-644`
- **UI-035** OBLIGATOIRE : **TooLong** : Warning « Trop long pour le badge, valide dans Open WebUI ». `badge.slint:739-741`
- **UI-036** OBLIGATOIRE : **Decision** : deux boutons centrés, écart 16. « Refuser » : foreground sur button-secondary-bg, ou muted-foreground sur muted si `locked`. `badge.slint:714-728`
- **UI-037** OBLIGATOIRE : « Autoriser » n'apparaît que si `allowable`. Encre background sur foreground si `can-allow`, sinon gris sur muted, et le toucher est alors ignoré. `badge.slint:729-736`

## 1.3 Écrans

### Accueil (Home)
- **UI-040** OBLIGATOIRE : rangée de pastilles centrée à y 54, hauteur 42, écart 10 : « Téléphone » avec disque plein, ou « Hors ligne » avec disque creux. `badge.slint:140-149`
- **UI-041** OBLIGATOIRE : deuxième pastille avec la batterie, absente si le texte est vide. `badge.slint:150`
- **UI-042** OBLIGATOIRE : titre ModalTitle centré, 3 lignes au plus, ellipse. `badge.slint:153-158`
- **UI-043** OBLIGATOIRE : pastille « n en attente » (warning, disque) sous le titre s'il y a des demandes. `badge.slint:159-164`
- **UI-044** OBLIGATOIRE : zone tactile 80 150 306×180, présente seulement avec cette pastille : ouvre les demandes. `badge.slint:167-173`
- **UI-045** OBLIGATOIRE : conseil à y 355 : « Appuie deux fois sur PWR⏎pour parler », ou « Phrase annulée ». `badge.slint:175-178`

### Écoute (Listening)
- **UI-050** OBLIGATOIRE : anneau 8 8 450×450, rayon 225, bordure 6 foreground. `badge.slint:185-193`
- **UI-051** OBLIGATOIRE : « Je t'écoute » en 51/700, espacement −1. `badge.slint:196-204`
- **UI-052** OBLIGATOIRE : 11 barres larges de 13, rayon 6,5, écart 10, dans une rangée haute de 90. Hauteur = 13 + 77 × niveau × (1 − |i − 5| / 8), centrée. `badge.slint:205-219`
- **UI-053** OBLIGATOIRE : durée « m:ss » en ItemTitle. `badge.slint:220`
- **UI-054** OBLIGATOIRE : conseil à y 365 : « PWR pour envoyer⏎BOOT pour annuler ». `badge.slint:223-226`

### Traitement (Working)
- **UI-060** OBLIGATOIRE : sans question : « Je transcris ta question » en 29/700. `badge.slint:234-242`
- **UI-061** OBLIGATOIRE : avec question : Body, 5 lignes au plus, ellipse, puis pastille « En cours ». `badge.slint:243-248`
- **UI-062** OBLIGATOIRE : pastille « Sans la voix » si la voix est coupée. `badge.slint:249`

### Réponse (AnswerFrame et AnswerText)
- **UI-070** OBLIGATOIRE : question en Caption à 105 54 256×30, une ligne, ellipse. `badge.slint:259-267`
- **UI-071** OBLIGATOIRE : conseil à y 336 (deux lignes) si la voix parle ou si le mode est discret, sinon y 365. Textes : « PWR deux fois pour enchaîner⏎BOOT pour couper la voix » ; « Appui long pour écouter⏎PWR deux fois pour enchaîner » ; « PWR deux fois pour enchaîner ». `badge.slint:269-274`
- **UI-072** OBLIGATOIRE : texte de la réponse en Body aligné à gauche, dans une zone défilante 64 96 332×252, réduite à 216 avec un conseil de deux lignes. `badge.slint:282-285`, `1280-1286`
- **UI-073** OBLIGATOIRE : réponse coupée : 36 px vides puis « Suite dans Open WebUI » en Caption à gauche. `badge.slint:286-291`

### Pannes (Failure), validation, association, confirmation
- **UI-080** OBLIGATOIRE : pastille « Panne » (destructive) ou « À faire » (warning) pour session expirée et versions trop anciennes. `badge.slint:296-310`
- **UI-081** OBLIGATOIRE : neuf couples titre et explication. `badge.slint:311-332`

| Fault | Titre | Explication | Conseil |
|---|---|---|---|
| phone-missing | Téléphone introuvable | Ta phrase est abandonnée et ne sera pas renvoyée. | oui |
| no-network | Pas de réseau | Ta phrase ne sera pas envoyée plus tard. | oui |
| link-lost | Liaison Bluetooth coupée | Ce qui est déjà enregistré reste dans la conversation. | oui |
| voice-unavailable | Service vocal indisponible | Appuie deux fois sur PWR pour réessayer. | non |
| not-understood | Je n'ai pas compris | Appuie deux fois sur PWR pour recommencer. | non |
| model-failed | Échec | La réponse du modèle n'a pas abouti. | oui |
| session-expired | Reconnecte-toi sur le téléphone | Ta session a expiré. | non |
| badge-outdated | Mets à jour le badge | RELAIS est plus récent que lui. | non |
| phone-outdated | Mets à jour RELAIS | L'application est plus ancienne que le badge. | non |

- **UI-082** OBLIGATOIRE : conseil « PWR deux fois pour parler » à y 355 pour les lignes « oui ». `badge.slint:335-338`
- **UI-083** OBLIGATOIRE : **Approval** : pastille « En attente » (warning), « À valider dans Open WebUI », « Ouvre la notification du téléphone. ». `badge.slint:341-350`
- **UI-084** OBLIGATOIRE : **Pairing** sans code : « Ouvre RELAIS et touche Associer ». `badge.slint:356`
- **UI-085** OBLIGATOIRE : **Pairing** avec code : « Code d'association », le code en 51/700 (« 482 915 »), « Saisis ce code sur ton téléphone. » en 22/400. `badge.slint:357-375`
- **UI-086** OBLIGATOIRE : **Confirm** : « Oublier le téléphone ? », « Il faudra l'associer à nouveau. », bouton « Oublier » (danger) au-dessus de « Annuler ». `badge.slint:378-399`

### Listes consultées
- **UI-090** OBLIGATOIRE : **Conversations** : en-tête « Conversations », ou pastille « Hors ligne » en warning sans disque. `badge.slint:490-495`
- **UI-091** OBLIGATOIRE : groupe des demandes en attente au-dessus, s'il y en a. `badge.slint:496-505`
- **UI-092** OBLIGATOIRE : groupe des conversations ; la courante est sélectionnée. `badge.slint:506-516`
- **UI-093** OBLIGATOIRE : **Messages** : en-tête « Derniers messages ». `badge.slint:522`
- **UI-094** OBLIGATOIRE : message de la personne : bulle à droite, fond muted, rayon 19, marges 19 et 13, largeur = min(282, texte sur une ligne + 38). Nom « Toi » à droite. `badge.slint:523-567`
- **UI-095** OBLIGATOIRE : message de l'assistant : largeur 344, sans fond ni marge, nom « Assistant » à gauche. `badge.slint:523-567`
- **UI-096** INTERNE : la largeur de la bulle vient d'un texte invisible mesuré sur une ligne. `badge.slint:535-541`
- **UI-097** OBLIGATOIRE : **Settings** : « Réglages », rangées Batterie, Téléphone associé, Wi-Fi, Mise à jour ; les deux dernières ouvrent leur page. `badge.slint:579-591`
- **UI-098** OBLIGATOIRE : bouton danger « Oublier le téléphone » sur toute la largeur. `badge.slint:592-597`
- **UI-099** OBLIGATOIRE : **Networks** : « Wi-Fi », pastille de note facultative, groupe des réseaux s'il y en a. `badge.slint:608-620`
- **UI-100** OBLIGATOIRE : « Actualiser », caché tant que la note vaut exactement « Recherche… ». `badge.slint:621-624`
- **UI-101** OBLIGATOIRE : bouton danger « Oublier le réseau » si un réseau est enregistré. `badge.slint:625-630`

### Alertes
- **UI-110** OBLIGATOIRE : **Alerted** : colonne haute de 406 : RequestPill, titre (2 lignes, ellipse), aperçu (3 lignes, ellipse), note en warning. `badge.slint:647-668`
- **UI-111** OBLIGATOIRE : pour une autorisation, l'aperçu est remplacé par « Un outil demande ton accord. ». `badge.slint:663`
- **UI-112** OBLIGATOIRE : conseil à y 364 : « Toucher pour voir les choix⏎PWR deux fois pour répondre » ; « Toucher pour lire⏎PWR deux fois pour répondre » ; « Toucher pour voir ». `badge.slint:670-675`
- **UI-113** OBLIGATOIRE : **Question** (liste, bas 92) : note, titre sur une ligne avec ellipse, « Question i sur n », texte en Body, groupe des choix, puis « PWR deux fois pour⏎répondre à la voix ». `badge.slint:678-712`
- **UI-114** OBLIGATOIRE : les choix ont un titre entier ; ils sont gris si la réponse est partie (`locked`). `badge.slint:700-709`
- **UI-115** OBLIGATOIRE : **Permission** : RequestPill à y 80, boutons à y 263 (hauteur 77). `badge.slint:755-760`, `782-790`
- **UI-116** OBLIGATOIRE : aperçu 61 134 344×120, contenu centré en hauteur s'il tient. Sinon hauteur 110, calé en haut et coupé net. `badge.slint:762-778`
- **UI-117** OBLIGATOIRE : « tient » = titre + 16 + texte ≤ 120 px, mesuré à part. `badge.slint:1153`, `1194-1203`
- **UI-118** OBLIGATOIRE : si le texte ne tient pas, toucher l'aperçu ouvre la lecture complète. `badge.slint:779`
- **UI-119** OBLIGATOIRE : bas d'écran à 89 355, largeur 288 : la note, sinon « Toucher le texte pour tout lire », sinon TooLong si non autorisable. `badge.slint:792-806`
- **UI-120** OBLIGATOIRE : **Reading** (liste) : note, RequestPill, outil, texte entier à gauche (retraits conservés), TooLong si non autorisable, Decision. `badge.slint:810-834`
- **UI-121** OBLIGATOIRE : « Autoriser » ne s'active qu'une fois la fin du texte **affichée** (tolérance 3 px, `EDGE_PX`), y compris sans toucher. `model/src/badge/app.rs:34`, `alerts.rs:713-717`
- **UI-122** OBLIGATOIRE : **Done** : titre et texte (4 lignes, ellipse) centrés ; remplace Question et Permission une fois la réponse donnée. `badge.slint:836-846`, `1230-1233`

### Clavier (Password et Key)
- **UI-130** OBLIGATOIRE : **Key** : 30×40, rayon 10, texte 19/600 centré. Fond button-secondary-bg, accent pendant l'appui : c'est le **seul** retour visuel tactile de la scène. `badge.slint:849-868`
- **UI-131** OBLIGATOIRE : nom du réseau à 108 44 250×32, ItemTitle, une ligne, ellipse. `badge.slint:885-893`
- **UI-132** OBLIGATOIRE : champ 68 86 204×44, rayon 10, bordure 1, fond card ; texte à 12 px, 21/500, ellipse ; « Mot de passe » en gris s'il est vide. `badge.slint:895-915`
- **UI-133** OBLIGATOIRE : bouton « Afficher » / « Masquer » 280 86 118×44. `badge.slint:917-924`
- **UI-134** OBLIGATOIRE : note 68 134 330×25, une ligne, ellipse, destructive en cas d'échec. `badge.slint:926-935`
- **UI-135** OBLIGATOIRE : pas horizontal de 33 px depuis x 70 ; rangées à y 168, 212, 256 et 300. `badge.slint:937-1005`
- **UI-136** OBLIGATOIRE : page lettres AZERTY : `azertyuiop` ; `qsdfghjklm` ; « Maj » (x 76, l 48), `wxcvbn` depuis x 127, « Effacer » (x 325, l 64) ; « 123 » (x 95, l 60), « espace » (x 158, l 180), `'` (x 341). `badge.slint:937-961`
- **UI-137** OBLIGATOIRE : « Maj » bascule et reste active jusqu'au prochain appui. `badge.slint:950`
- **UI-138** OBLIGATOIRE : page chiffres : `1234567890` ; `@#&_-+()/*` ; `!?:;,.%=~` ; « #+= » (367 256, l 42). `badge.slint:963-983`
- **UI-139** OBLIGATOIRE : page symboles : `$"^[]{}<>\` ; `` |` `` ; « 123 » (367 212, l 42). `badge.slint:985-999`
- **UI-140** OBLIGATOIRE : bas des pages chiffres et symboles : « ABC » (x 78, l 60), « espace » (x 141, l 180), « Effacer » (x 324, l 64). `badge.slint:1001-1005`
- **UI-141** OBLIGATOIRE : « Annuler » 78 350 150×48 et « Connecter » 238 350 150×48, ce dernier foreground si le mot de passe est recevable, gris sinon. `badge.slint:1007-1024`
- **UI-142** INTERNE : la page du clavier (`keys`) vit dans la scène et revient aux minuscules à chaque ouverture. `badge.slint:883`

### Mise à jour (Update)
- **UI-150** OBLIGATOIRE : colonne à écart 14 : « Mise à jour⏎Version x », titre d'état (destructive en cas d'échec). `badge.slint:1041-1047`
- **UI-151** OBLIGATOIRE : barre 260×14, rayon 7, muted ; remplissage foreground de largeur max(14, 260 × % / 100). Absente si le pourcentage est négatif. `badge.slint:1048-1062`
- **UI-152** OBLIGATOIRE : détail en Caption, destructive en cas d'échec. `badge.slint:1063-1066`
- **UI-153** OBLIGATOIRE : boutons selon l'action : « Installer » (2), « Réessayer » (3), « Rechercher » (1), et « Réseaux » s'il n'y a pas de connexion. `badge.slint:1067-1090`

### Veille et bandeau
- **UI-160** OBLIGATOIRE : veille : tous les pixels à `#000000`. `badge.slint:1192`, `model/tests/badge.rs:38-41`
- **UI-161** OBLIGATOIRE : bandeau « Réponse prête » ou « Sans la voix » : Pill centrée à y 29 au-dessus des écrans consultés. `badge.slint:1354-1359`

## 1.4 Contrat de BadgeScene

- **UI-170** INTERNE : **BadgeScene** choisit l'écran selon `page`, plus `confirm`, `reading` et `done-title`. `badge.slint:1093-1278`
- **UI-171** INTERNE : 52 propriétés d'entrée (textes déjà mis en forme, listes, drapeaux), 1 entrée-sortie `scroll`, 3 sorties `charset`, `permission-fits`, `scroll-max`. `badge.slint:1095-1158`
- **UI-172** OBLIGATOIRE (comme liste d'actions) : 21 rappels : `chosen`, `forget`, `forgetting`, `open-wifi`, `open-update`, `open-networks`, `rescan`, `picked`, `forget-network`, `key`, `erase`, `toggle-shown`, `connect`, `cancel`, `check-update`, `install`, `open-waiting`, `waiting-chosen`, `picked-choice`, `decided`, `read-all`. `badge.slint:1160-1180`

## 1.5 Défilement et tactile

- **UI-180** OBLIGATOIRE : une seule zone défilante, verticale. Réponse : 64 96 332×252 ou 216. Listes : tout l'écran, ou depuis y 77 sous un bandeau. `badge.slint:1280-1290`
- **UI-181** OBLIGATOIRE : un contenu qui tient ne bouge pas. `badge.slint:1289-1290`
- **UI-182** OBLIGATOIRE : pas de rebond : la position est bornée entre 0 et `scroll-max`. Aucune barre de défilement.
- **UI-183** OBLIGATOIRE : le glissement commence après 8 px, si ce seuil est franchi dans les 500 ms ; le seuil est retranché du premier déplacement. Slint `items/flickable.rs:1370-1390`, `1477-1483`
- **UI-184** OBLIGATOIRE : inertie de type Android au relâchement : vitesse minimale 50 px/s, nulle si le doigt s'est arrêté plus de 40 ms. Friction 0,015, taux 2,3582, coefficient 9,80665 × 39,37 × 160 × 0,84, durée = 1000 × exp(ln(0,35·v/(f·C)) / (taux − 1)) ms, courbe spline de l'OverScroller. Slint `items/flickable.rs`
- **UI-185** INTERNE : l'estimation de la vitesse dépend de la cible : trois derniers intervalles pondérés 0,6/0,35/0,05 sur la carte et dans les tests, moindres carrés sur 100 ms en WebAssembly. Choisir celle de la carte partout.
- **UI-186** OBLIGATOIRE : un appui pendant l'inertie l'arrête et n'active rien. `model/src/badge/app.rs:71-105`
- **UI-187** OBLIGATOIRE : retour en haut à chaque nouvelle page, nouveau contenu, nouvelle alerte ou nouvelle note. `model/src/badge/app.rs:134-180`
- **UI-188** OBLIGATOIRE : gestes : balayage ≥ 80 px, doigt immobile ≤ 13 px, appui long 700 ms, glissement 8 px. L'axe dominant l'emporte ; une diagonale exacte est horizontale. `model/src/badge/gesture.rs:6-10`, `app.rs:36`
- **UI-189** OBLIGATOIRE : le toucher qui réveille le badge n'active rien. `model/src/badge/app.rs:186, 246-265`
- **UI-190** OBLIGATOIRE : si le contenu change sous le doigt, le toucher est annulé. `model/src/badge/app.rs:73-87`
- **UI-191** OBLIGATOIRE : un toucher lent agit au relâchement, sauf sur la réponse où l'appui long fait redire la voix. `model/src/badge/app.rs:94-108`
- **UI-192** INTERNE : un relâchement qui n'est pas un toucher est transmis à Slint comme une sortie du pointeur, pour ne rien cliquer. `model/src/badge/app.rs:94-108, 246-300`

## 1.6 Mouvement

- **UI-195** OBLIGATOIRE : **aucune animation déclarée** : ni `animate`, ni transition, ni fondu, ni minuterie dans la scène. Les changements d'écran sont instantanés. Seuls bougent le défilement et son inertie, les barres de niveau, la durée, le pourcentage.
- **UI-196** OBLIGATOIRE : un écran au repos n'est pas redessiné. `model/tests/badge.rs:219-223`
- **UI-197** INTERNE : le firmware garde un tampon de 466×466 en RGB565, ne redessine que les zones changées, mais envoie l'image entière. `src/bin/main.rs:649-800`

## 1.7 Règles exactes du rendu (pour une comparaison au pixel)

- **UI-200** INTERNE : police **embarquée en bitmap** à la compilation : une image alpha 8 bits par glyphe, taille et graisse, sans hinting (rastériseur swash). 166 glyphes × 11 jeux = 513 034 octets d'alpha. `model/build.rs`, compilateur Slint `passes/embed_glyphs.rs:432-507`
- **UI-201** INTERNE : ni crénage, ni ligature, ni position fractionnaire : avance arrondie à l'entier, (avance × 64 + 32) / 64, espacement entier ajouté. Slint `fonts/pixelfont.rs`
- **UI-202** INTERNE : hauteur de police = ⌊taille × 1,2⌋ ; hauteur de ligne = arrondi(hauteur × il) ; demi-interligne entier ; ligne de base = haut + demi-interligne + ascendante tronquée (0,95 × taille). Slint `textlayout.rs`
- **UI-203** OBLIGATOIRE : retour à la ligne **seulement** sur un blanc ASCII, sur `\n` et sur U+2028/U+2029. Un tiret ne coupe pas (« mi-février » reste entier). Un mot plus large que la ligne est coupé n'importe où. Les trois compilations inspectées (carte, tests, tests web) utilisent `linebreak_simple.rs` ; celle en WebAssembly n'a pas été inspectée, mais ses options Slint sont les mêmes que celles des tests web.
- **UI-204** OBLIGATOIRE : ellipse `…` à la place du premier glyphe qui dépasse, ou en fin de dernière ligne permise ; la hauteur disponible limite aussi le nombre de lignes. Slint `textlayout.rs`
- **UI-205** INTERNE : coins arrondis lissés par une approximation à la tangente en virgule fixe 1/16, couverture 0 à 255 ; géométrie arrondie à l'entier. Slint `draw_functions.rs:440-705`
- **UI-206** INTERNE : mélange en RGB565 avec un alpha réduit à 5 bits, (255 − alpha + 4) >> 3 ; conversion par troncature. Slint `draw_functions.rs:1593-1611`
- **UI-207** INTERNE : une bordure semi-transparente est mélangée au fond du rectangle avant le dessin. Slint `lib.rs:1728-1746`

## 1.8 Captures

- **UI-210** INTERNE : `cargo run --example badge_shots --features std -- <dossier>` écrit une image PPM (`P6 466 466 255`) par nom de `SCREENS`. `model/examples/badge_shots.rs:1-20`
- **UI-211** INTERNE : 69 écrans nommés, `model/tests/common/mod.rs:320-390`. Chacun est atteint par de vrais messages et gestes, avec une horloge simulée et une fausse radio, sur un badge neuf (`show`, ligne 451).
- **UI-212** INTERNE : l'image est rendue en RGB565 puis étendue à 8 bits par répétition des bits de poids fort. 317 couleurs distinctes sur les 69 captures. `shots.png` ne montre que 12 écrans.
- **UI-213** INTERNE : captures dépendantes du défilement : `question-bas`, `wifi-liste-bas`, `reglages-connecte`, `reglages-eteint`, `reglages-maj`. Elles exigent les mêmes règles de glissement.
- **UI-214** OBLIGATOIRE : aucun texte fixe n'atteint le bord : la couronne de rayon 229 à 232 reste de la couleur du fond, même avec des textes très longs. `model/tests/badge.rs:29-63`

---

# Partie 2 : la page web

## 2.1 Exports WebAssembly

Tous dans `web/badge/mod.rs`, pour `wasm32` seulement. Avant `badge_start`, chacun est sans effet ou rend une valeur vide.

- **WEB-001** OBLIGATOIRE : `badge_start(now_ms: f64) -> Result<(), String>` : crée le badge ; un second appel est ignoré. `:27`
- **WEB-002** OBLIGATOIRE : `badge_frame(now_ms: f64) -> Option<Uint8ClampedArray>` : un tour de boucle ; rend l'image RGBA 466×466 si l'écran a changé, sinon `undefined`. `:39`
- **WEB-003** OBLIGATOIRE : `badge_pointer(kind: u8, x: f32, y: f32)` : 0 appui, 1 déplacement, 2 relâchement, 3 annulation ; position bornée à 0-465. `:45`, `runtime.rs:179-188`
- **WEB-004** OBLIGATOIRE : `badge_press(boot: bool)` : faux = PWR, vrai = BOOT. `:50`
- **WEB-005** OBLIGATOIRE : `badge_level(level: f32)` : niveau du micro, 0 à 1. `:56`
- **WEB-006** OBLIGATOIRE : `badge_power(percent: u8, usb: bool)`. `:61`
- **WEB-007** OBLIGATOIRE : `badge_fault(code: u8)` : 0 aucune, 1 injoignable, 2 réseau, 3 Bluetooth coupé, 4 appel refusé, 5 non compris, 6 modèle, 7 session, 8 validation. Ignoré avec le relais. `:68`
- **WEB-008** OBLIGATOIRE : `badge_alert(kind: u8)` : 0 question, 1 autorisation, 2 réponse finie, 3 trois questions, 4 autorisation coupée, 5 traitée ailleurs, 6 autorisation longue. Ignoré avec le relais. `:75`
- **WEB-009** OBLIGATOIRE : `badge_output(ear: bool, speaker: bool)`. `:81`
- **WEB-010** OBLIGATOIRE : `badge_status() -> String` : nom de l'écran. La page compare ce texte à « Écoute » et « Veille ». `:87`, `runtime.rs:281-322`
- **WEB-011** OBLIGATOIRE : `badge_take_beep() -> bool` : vrai une fois après l'ouverture du micro. `:93`
- **WEB-012** OBLIGATOIRE : `badge_voice() -> String` : ce que le téléphone fictif fait de la réponse ; vide avec le relais. `:99`
- **WEB-013** OBLIGATOIRE : `badge_phone(relay: bool) -> Result<(), String>` : change de téléphone. Un changement crée un badge neuf qui garde l'alimentation et la sortie. `:105`
- **WEB-014** OBLIGATOIRE : `badge_relay_link(open: bool)` : la socket s'ouvre ou se ferme. `:110`
- **WEB-015** OBLIGATOIRE : `badge_relay_receive(text: &str) -> bool` : message JSON du relais ; faux s'il n'est pas reconnu. `:116`
- **WEB-016** OBLIGATOIRE : `badge_relay_take() -> Option<String>` : prochain message JSON à envoyer. `:122`
- **WEB-017** OBLIGATOIRE : `badge_relay_turn() -> u32` : numéro de la prise en cours, 0 sans relais. `:128`
- **WEB-018** INTERNE : ces 17 fonctions sont les seules exportées, avec `init` produit par wasm-bindgen 0.2.130 (`--target web`).

## 2.2 Boucle du badge simulé (Rust)

- **WEB-020** OBLIGATOIRE : départ : batterie 82 %, USB débranché, écouteurs connectés, téléphone déjà associé, version 1.3.0 disponible. `runtime.rs:30-105`
- **WEB-021** INTERNE : ordre d'un tour : horloge monotone, carte simulée, redémarrage éventuel, échange des messages jusqu'à épuisement, dessin. `runtime.rs:108-164`
- **WEB-022** OBLIGATOIRE : en veille, une seule image noire, puis rien jusqu'au réveil, qui redessine tout. `runtime.rs:166-176`
- **WEB-023** OBLIGATOIRE : seul le bip d'ouverture du micro est joué ; les autres sons du badge sont ignorés. `runtime.rs:141-150`
- **WEB-024** OBLIGATOIRE : une installation finie redémarre le badge avec ce que la carte a gardé, le même type de téléphone, l'alimentation et la sortie. `runtime.rs:126-139`
- **WEB-025** OBLIGATOIRE : noms d'écran : Accueil, Écoute, Traitement, Réponse, Validation, Alerte, Question, Autorisation, Association, Conversations, Derniers messages, Réglages, Wi-Fi, Mot de passe, Mise à jour, Veille. Pannes : Téléphone injoignable, Pas de réseau, Bluetooth coupé, Appel refusé, Non compris, Échec du modèle, Session expirée, Badge à mettre à jour, RELAIS à mettre à jour. `runtime.rs:281-322`
- **WEB-026** INTERNE : rendu par le moteur logiciel de Slint en RGB565, puis conversion en RGBA. `web/screen.rs:1-82`

## 2.3 Téléphone fictif

- **WEB-030** OBLIGATOIRE : délais : liaison 300 ms, compréhension 1 s, réponse 2 s, voix 15 s, voix d'échec 3 s, fin d'appel inactif 20 s, retour du Bluetooth 5 s, association 5 s, abandon de la conversation 10 min. `web/badge/phone.rs:16-25`
- **WEB-031** OBLIGATOIRE : limites : réponse 1 200 caractères, titre 40, 10 conversations, 6 messages ; coupe entre deux mots. `phone.rs:25-30`, `688`
- **WEB-032** OBLIGATOIRE : téléphone « Pixel de poche », trois échanges dits à tour de rôle, le dernier plus long que la limite, dix conversations. `phone.rs:32-110`
- **WEB-033** OBLIGATOIRE : textes sous les réglages : « Le téléphone dit la réponse. », « Le téléphone dit que le modèle a échoué. », « Voix coupée. », « Réponse seulement écrite. Un appui long sur le texte la fait dire. ». `phone.rs:35-38`
- **WEB-034** OBLIGATOIRE : les huit pannes agissent sur l'échange ; la coupure Bluetooth se déclenche au moment de la réponse et revient seule. `phone.rs:539-640`
- **WEB-035** OBLIGATOIRE : hors liaison, les messages attendent ; une phrase annulée ne part jamais, une nouvelle remplace l'ancienne. `phone.rs:320-337`
- **WEB-036** OBLIGATOIRE : alertes : une demande par type ; le même bouton remplace la sienne ; réponse prise en compte après 1 s. `phone/alerts.rs:8, 1-388`
- **WEB-037** OBLIGATOIRE : au retour de la liaison : la liste des demandes, puis une seule alerte. `phone/alerts.rs:222-275`
- **WEB-038** OBLIGATOIRE : une autorisation coupée ne peut jamais être accordée. `phone/alerts.rs`, test `:544`

## 2.4 Carte simulée : Wi-Fi et mises à jour

- **WEB-040** OBLIGATOIRE : réseaux « demo » (ouvert, −50), « Voisin » (WPA2, −70), « Bureau » (WPA3, −75). Mot de passe accepté : `demo1234`. `web/sim.rs:363-382`
- **WEB-041** OBLIGATOIRE : durées : recherche 500 ms, connexion 1 s, heure 700 ms, recherche de version 1 s, téléchargement 10 s, vérification 500 ms, redémarrage 1 s. `web/sim.rs:21-29`
- **WEB-042** OBLIGATOIRE : versions 1.2.0 → 1.3.0 ; une recherche automatique par démarrage. `web/sim.rs:301-343`
- **WEB-043** INTERNE : scénarios « téléchargement en échec » et « retour arrière » : tests seulement, inaccessibles depuis la page.

## 2.5 Relais du Mac, côté Rust

- **WEB-050** OBLIGATOIRE : les messages du badge ne partent qu'après `link` à vrai reçu du relais. `web/badge/relay.rs:44-56`, `108-116`
- **WEB-051** OBLIGATOIRE : l'état de sortie `{"type":"output","ear":…,"speaker":…}` est redit à chaque ouverture, avant `link`. `relay.rs:64-76`, `127-132`, `155`
- **WEB-052** OBLIGATOIRE : hors liaison, une réponse à une alerte est abandonnée ; un nouveau départ remplace la phrase en attente ; une annulation retire départ et envoi ; un envoi sans son départ est abandonné. `relay.rs:139-153`
- **WEB-053** OBLIGATOIRE : si la liaison tombe pendant une association, son retour en annonce la fin. `relay.rs:111-114`

## 2.6 Relais du Mac, côté JavaScript

- **WEB-060** OBLIGATOIRE : `ws://127.0.0.1:8766/badge`, page acceptée seulement à `http://127.0.0.1:8765`. `www/badge-relay.js:5-7`
- **WEB-061** OBLIGATOIRE : premier message `{"type":"hello","version":1,"session":UUID}`. `badge-relay.js:102-108`
- **WEB-062** OBLIGATOIRE : trame de voix binaire : numéro de tour sur 4 octets, puis PCM 16 bits mono 16 kHz, petit-boutiste. `badge-relay.js:18-27`
- **WEB-063** OBLIGATOIRE : ordre : `start` ou `dictate`, puis la voix, puis `send` ; rien après `discard`. `badge-relay.js:43-63`
- **WEB-064** OBLIGATOIRE : `send` attend le dernier bloc du micro, 200 ms au plus. `badge-relay.js:50`, `84-87`
- **WEB-065** OBLIGATOIRE : la voix d'un tour pas encore parti est gardée, 30 s au plus. `badge-relay.js:65-77`
- **WEB-066** OBLIGATOIRE : nouvel essai 2 s après une fermeture, sauf codes 4001 (version) et 4002 (remplacée). `badge-relay.js:112-117`
- **WEB-067** OBLIGATOIRE : une trame reçue non textuelle est ignorée. `badge-relay.js:109-111`

## 2.7 Page et contrôles

- **WEB-070** OBLIGATOIRE : page en français, titre « Simulateur du badge », description, sans bibliothèque. `www/index.html:1-26`
- **WEB-071** OBLIGATOIRE : politique de sécurité : fichiers de la page, `wasm-unsafe-eval` et la socket du relais, rien d'autre. `index.html:7`
- **WEB-072** OBLIGATOIRE : thème Clair, Sombre ou Système ; le boîtier du badge reste sombre. `index.html:21-25`, `32` ; `badge.js:37-60`
- **WEB-073** OBLIGATOIRE : canvas rond de 466 px, 378 sous 1 040 px, 291 sous 520 px ; une colonne sous 860 px. `www/badge.css:5-29`
- **WEB-074** OBLIGATOIRE : boutons PWR et BOOT à droite du disque. `index.html:34-35`, `badge.css:11-13`
- **WEB-075** OBLIGATOIRE : ligne d'état annoncée : « Écran du badge : … », ou « Le badge dort. Touche l'écran ou appuie sur un bouton pour le réveiller. ». `badge.js:9`, `414-418`
- **WEB-076** OBLIGATOIRE : choix du téléphone Fictif ou Relais du Mac ; le relais cache les pannes et les alertes. `index.html:45-49`, `badge.js:248-273`
- **WEB-077** OBLIGATOIRE : liste des neuf pannes, 0 à 8. `index.html:57-70`
- **WEB-078** OBLIGATOIRE : sept boutons d'alerte, dans l'ordre 0, 1, 2, 3, 6, 4, 5. `index.html:71-82`, `badge.js:390-393`
- **WEB-079** OBLIGATOIRE : interrupteur « Écouteurs connectés » ; s'il est coupé, choix Discret ou Haut-parleur. `index.html:83-87`, `badge.js:378-382`
- **WEB-080** OBLIGATOIRE : batterie de 0 à 100 avec sa valeur, interrupteur USB. `index.html:95-99`, `badge.js:374-377`
- **WEB-081** OBLIGATOIRE : au chargement, le badge reçoit les valeurs que montre la page, même restaurées par le navigateur. `badge.js:364-406`
- **WEB-082** OBLIGATOIRE : pointeur principal et bouton gauche seulement ; capture du pointeur ; position ramenée à 466 quelle que soit la taille ; menu contextuel supprimé. `badge.js:329-348`
- **WEB-083** OBLIGATOIRE : barre d'espace = PWR, sauf sur un bouton, un champ ou un lien ; la répétition n'agit pas et ne fait pas défiler. `badge.js:355-361`
- **WEB-084** OBLIGATOIRE : Entrée maintenue sur PWR, BOOT, micro ou une alerte ne répète pas. `badge.js:312-317`
- **WEB-085** OBLIGATOIRE : boucle `requestAnimationFrame` ; l'image n'est copiée que si elle a changé. `badge.js:286-289`, `408-459`

## 2.8 Micro et son

- **WEB-090** OBLIGATOIRE : bip : sinus 880 Hz, gain 0,05, 80 ms. Muet avant le premier geste. `badge.js:62-80`
- **WEB-091** OBLIGATOIRE : micro coupé avec le téléphone fictif : voix simulée toutes les 120 ms, 0,25 + 0,75 × |sin(t/370) · sin(t/910)|. `badge.js:438-441`
- **WEB-092** OBLIGATOIRE : niveau = min(1, valeur efficace × 5), envoyé seulement pendant l'écoute. `badge.js:94-99`
- **WEB-093** OBLIGATOIRE : capture mono, sans gain automatique ; à 16 kHz avec le relais. `badge.js:102-139`
- **WEB-094** OBLIGATOIRE : rien ne quitte le fil audio hors d'une prise ; blocs de 1 024 échantillons. `www/capture-worklet.js:5-53`
- **WEB-095** OBLIGATOIRE : fermeture avec vidage : dernier bloc partiel, puis `{turn, done: true}`. `capture-worklet.js:31-34`
- **WEB-096** OBLIGATOIRE : choisir le relais demande le micro aussitôt, sauf à une autre adresse. `badge.js:263-269`
- **WEB-097** OBLIGATOIRE : PWR sans micro en mode relais n'ouvre pas de prise et affiche « Active le micro pour parler au relais. ». `badge.js:213-221`
- **WEB-098** OBLIGATOIRE : couper le micro, ou le perdre, annule la prise en cours du relais. `badge.js:158-170`, `189`
- **WEB-099** OBLIGATOIRE : cacher la page en mode relais annule la prise aussitôt ; au retour : « La prise a été annulée, car la page était cachée. ». `badge.js:292-310`

## 2.9 Messages et stockage

- **WEB-110** OBLIGATOIRE : bandeau du relais : « Connexion au relais… », « Le relais est connecté. », « Relais non lancé. Tape cette commande dans un terminal : » avec la commande, « La page et le relais n'ont pas la même version. Mets-les à jour, puis reprends ici. », « Une autre page utilise maintenant le relais. », « Le relais n'accepte que l'adresse http://127.0.0.1:8765/. Ouvre la page à cette adresse. ». `badge.js:16-23`
- **WEB-111** OBLIGATOIRE : « Reprendre ici » pour version et remplacée seulement. `badge.js:223-232`
- **WEB-112** OBLIGATOIRE : micro : « Le micro n'a pas pu démarrer. », « Le navigateur a refusé le micro. », « Ce navigateur ne capte pas le micro à 16 kHz. Rien n'est envoyé. », suivis de l'état du micro. `badge.js:10-14`, `194-199`
- **WEB-113** OBLIGATOIRE : confidentialité : « Le son du micro n'est ni gardé ni envoyé. » ou « Avec le relais, ta voix part vers Open WebUI. La page ne l'enregistre pas. ». `badge.js:264-266`
- **WEB-114** OBLIGATOIRE : « Le badge simulé n'a pas démarré : … » et « Le badge simulé s'est arrêté : … » ; le second ferme le relais puis le micro. `badge.js:443-455`, `475-478`
- **WEB-115** OBLIGATOIRE : seul stockage : `localStorage["badge-sim-theme"]` (`light` ou `dark`, absent pour Système) ; un refus est toléré. `badge.js:7`, `44-59`

## 2.10 Construction et tests

- **WEB-120** INTERNE : `scripts/web.sh` compile, vérifie la version de wasm-bindgen, copie Stack UI dans `www/`, puis sert `http://127.0.0.1:8765`.
- **WEB-121** INTERNE : tests node : 17 pour le relais, 2 pour la capture. Lancés pendant cet inventaire : 19 réussis sur 19. Réutilisables tels quels si le JavaScript ne change pas.
- **WEB-122** INTERNE : tests Rust de la page : phone 35, alertes 23, relais 12, boucle 32, carte simulée 19, écran 1, soit 122. Non lancés ici.

---

# Partie 3 : synthèses

## 3.1 Primitives de dessin nécessaires

1. Remplissage uni d'un rectangle entier.
2. Rectangle arrondi plein, avec quatre rayons indépendants (0 ou 26 pour les rangées ; 5,5 à 26 ailleurs).
3. Bordure intérieure d'un rectangle arrondi : 1 px semi-transparente, 2 px et 6 px opaques, 120 px pour le masque.
4. Anneau et disque : cas particuliers des deux précédentes.
5. Masque circulaire : tout ce qui est hors du disque de rayon 233 prend la couleur du fond.
6. Mélange alpha d'une couleur (`…29` = 16 %, `ffffff1f` = 12 %).
7. Copie d'un glyphe alpha 8 bits teinté.
8. Découpe rectangulaire (zone défilante, aperçu d'autorisation, cadre de chaque texte).
9. Décalage vertical entier du contenu défilant.
10. Texte : mesure, retour à la ligne, `\n`, nombre maximal de lignes, ellipse, alignements gauche, centre et droite, centrage vertical, interligne, espacement de −1 px.

**Pas nécessaires** : dégradés, images, rotation, mise à l'échelle, opacité de groupe, ombres, tracés, découpe arrondie.

## 3.2 Fonctions de Slint réellement utilisées

- Composants avec héritage, `@children`, propriétés `in`/`out`/`in-out`, liaisons et `<=>`, rappels, enums, structs, global `Stack`.
- `if`, `for` sur un nombre, un tableau littéral ou un modèle ; ternaires, `min`, `max`, `abs`, `to-uppercase`, `length`.
- `HorizontalLayout` et `VerticalLayout` : marges, écart, alignement `start`, `center`, `end`, `stretch` ; `preferred-width`, `preferred-height`, `min-width`.
- `Rectangle` (rayon par coin, bordure, `clip`), `Text`, `TouchArea` (`clicked`, `pressed`), `Flickable` (`content-y`, `content-height`, `interactive`), `visible: false` pour mesurer.
- `import` d'une police, `default-font-family`, ressources `EmbedForSoftwareRenderer`.
- Côté Rust : `MinimalSoftwareWindow`, `SoftwareRenderer` avec tampon réutilisé, `VecModel`, événements de pointeur, horloge fournie par la plateforme.

Aucun widget standard, aucune traduction, aucun clavier système, aucun focus.

## 3.3 API du navigateur appelées

- DOM : `getElementById`, `querySelector(All)`, `closest`, `dataset`, attributs ARIA, `hidden`, `focus`, `addEventListener`.
- Canvas 2D : `getContext("2d")`, `ImageData`, `putImageData`. `getBoundingClientRect`.
- Pointeur et clavier : `PointerEvent`, `setPointerCapture`, `hasPointerCapture`, `KeyboardEvent.code` et `.repeat`.
- Son : `AudioContext` (`sampleRate`, `resume`, `close`), `createOscillator`, `createGain`, `createMediaStreamSource`, `audioWorklet.addModule`, `AudioWorkletNode`, `AudioWorkletProcessor`, `registerProcessor`, `MessagePort` avec transfert.
- Micro : `navigator.mediaDevices.getUserMedia`, pistes (`stop`, `onended`, `readyState`).
- Réseau : `WebSocket` ; `fetch` et `WebAssembly` par le code généré de wasm-bindgen.
- Temps : `requestAnimationFrame`, `performance.now`, `setTimeout`, `clearTimeout`.
- Divers : `localStorage`, `crypto.randomUUID`, `location.origin`, `visibilitychange` et `visibilityState`, `DataView`, tableaux typés, `WeakSet`, `Set`, `DOMException`.

## 3.4 Bugs apparents

Trouvés à la lecture, non reproduits dans un navigateur.

1. **Relais perdu après une mise à jour simulée.** `restart` crée un `RelayPhone` neuf, donc fermé et non lié (`runtime.rs` `restart`), alors que la socket JavaScript reste ouverte. `badge_relay_link(true)` n'est pas rappelé et l'UUID de session ne change pas, malgré le commentaire de `badge.js:238`. Le badge resterait hors ligne jusqu'à une reconnexion. Aucun test ne couvre ce cas.
2. **Panne oubliée après une mise à jour simulée.** Le même redémarrage crée un téléphone fictif sans panne, mais la liste de la page affiche toujours celle choisie. L'alimentation et la sortie sont, elles, retransmises.
3. **Inertie différente entre la page et la carte** : estimation de vitesse propre à la cible (UI-185).
4. **Contexte audio non fermé** en mode relais si le navigateur n'a ni AudioWorklet ni `getUserMedia` : l'erreur part avant le `try`. `badge.js:102-106`
5. **Liseré sombre** au bord du disque, dû à l'antialiasing du masque (UI-004). Peu visible.
6. **« Effacer » très serré** : 62 px de texte dans une touche de 64.
7. **Boutons gris encore cliquables** : « Connecter », « Refuser » et les choix verrouillés émettent leur action. Le modèle les filtre (`network.rs:490`, `alerts.rs:667-672`), donc sans effet visible, mais le portage doit garder ce filtre dans le modèle.
8. **Erreur non affichée** si `badge_phone` échoue : l'exception sort du gestionnaire de clic. `badge.js:255`

## 3.5 Découpage en modules

| Module actuel | Lignes | dont code hors tests |
|---|---|---|
| `ui/badge.slint` | 1 371 | 1 371 |
| `ui/stack_tokens.slint` | 44 | 44 |
| `model/build.rs` | 154 | 154 |
| `model/src/badge/app.rs` (lien scène-modèle) | 1 024 | 1 024 |
| `model/src/badge/gesture.rs` | 161 | 102 |
| `web/badge/mod.rs` (exports) | 131 | 131 |
| `web/badge/runtime.rs` | 325 | 325 |
| `web/badge/relay.rs` | 158 | 158 |
| `web/badge/phone.rs` | 1 269 | 698 |
| `web/badge/phone/alerts.rs` | 739 | 388 |
| `web/sim.rs` | 774 | 471 |
| `web/screen.rs`, `web/lib.rs` | 98 | 88 |
| tests Rust de la page (`runtime`, `relay`) | 1 015 | 0 |
| `www/badge.js` | 478 | 478 |
| `www/badge-relay.js` | 134 | 134 |
| `www/capture-worklet.js` | 53 | 53 |
| `www/index.html`, `www/badge.css` | 139 | 139 |
| tests node | 327 | 0 |

Découpage proposé pour le portage : jetons ; outil de génération des glyphes ; dessin (rectangles, bordures, glyphes, masque) ; mise en page du texte ; mise en page en colonnes et rangées ; écrans ; défilement et inertie ; tactile. La page garde son HTML, son CSS et son JavaScript ; seuls les 17 exports et le chargement du module changent.

## 3.6 Tolérance de pixels

**Faits.** Le rendu de Slint est entier et déterministe. Les glyphes sont des bitmaps alpha 8 bits, sans hinting, sans crénage, posés à l'entier.

**Mesure.** J'ai redessiné avec FreeType les 11 jeux de glyphes, hors `●`, et comparé leur alpha à celui de Slint :

| Réglage FreeType | Cadres identiques | Écart maximal sur 255 | Pixels à plus de 8 |
|---|---|---|---|
| sans hinting | tous | 13 | 0,00 % |
| avec hinting | 152 à 163 sur 163 | 89 à 200 | 0,6 à 1,4 % |

**Avis.**
- **Cible : 0 pixel différent** en RGB565 sur les 69 captures, en exportant les glyphes déjà générés et en recopiant les règles UI-200 à UI-207. C'est le critère le plus simple à juger, et il révèle tout décalage de mise en page.
- **Repli, si les glyphes ou les arrondis sont redessinés** (seuils estimés, sauf la mesure ci-dessus) : aucun décalage de position ni de coupure de ligne ; intérieurs identiques ; au plus 16/255 par canal sur les bords de texte ; au plus 48/255 sur les bords arrondis et le masque ; au plus 0,5 % de pixels différents par capture, soit environ 1 085.
- Comparer **après** conversion en RGB565 : un pas y vaut déjà 8, 4 et 8 sur 255.
- Désactiver le hinting de tout rastériseur : il suffit à lui seul à dépasser ces seuils.
- Un pourcentage global ne suffit pas : une ligne de texte décalée d'un pixel peut rester sous 0,5 %. D'où la règle séparée sur les positions.
