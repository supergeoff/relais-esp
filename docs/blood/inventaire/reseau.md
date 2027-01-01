# Inventaire réseau, OTA, heure, stockage et Bluetooth

Dépôt `board-esp`, commit 709e17f, version 1.2.0. Établi par lecture seule : aucun test ni aucune compilation n'a été lancé.

**Lecture.** `[O]` = OBLIGATOIRE (observable de l'extérieur ou nécessaire aux cartes déployées), `[I]` = INTERNE (choix d'implémentation, libre au portage). Les références sont `fichier:ligne`.

- `net.rs`, `ota.rs`, `ble.rs`, `https.rs`, `https_time.rs`, `http.rs`, `store.rs`, `records.rs`, `power.rs`, `times.rs` et `main/rest.rs` : dans `src/bin/main/`. `main.rs` : `src/bin/main.rs`.
- `net_state.rs`, `networks.rs`, `credentials.rs`, `rules.rs`, `ota_logic.rs`, `release.rs`, `clock.rs`, `digits.rs`, `persist_logic.rs`, `ble_logic.rs`, `power_logic.rs`, `adpcm.rs` : dans `model/src/`.
- `network.rs`, `wire.rs`, `session.rs`, `playback.rs`, `messages.rs`, `memory.rs`, `badge/rest.rs` : dans `model/src/badge/`.
- Entiers petit-boutistes sauf mention contraire.

---

# 1. Réseau, heure et OTA (NET)

## 1.1 Demandes et cycle de la radio

- **NET-001** [O] La radio Wi-Fi reste éteinte au démarrage. Elle est créée seulement si une page réseau est ouverte (`on`), si une commande arrive, ou si un autotest OTA attend. — `net.rs:262`, `net.rs:390`, `net.rs:490`
- **NET-002** [O] `off` (toutes les pages réseau quittées) arrête la session Wi-Fi : déconnexion, radio détruite, liste de réseaux effacée, état `Unconfigured`, journal `Wi-Fi: off, …`. Exception : la radio reste allumée tant qu'un autotest attend. — `net.rs:269`, `net.rs:552`, `net.rs:610`
- **NET-003** [O] Si la radio ne peut pas démarrer : état `Failed(Radio)`, balayage vide publié, et l'autotest n'est plus jugé, donc le chien de garde matériel redémarre la carte. — `net.rs:330`, `net.rs:458`
- **NET-004** [I] Économie d'énergie Wi-Fi `Minimum` (modem sleep minimal, partage avec le BLE). Un refus est journalisé sans suite. — `net.rs:341`
- **NET-005** [O] Mode station, IPv4 par DHCP seulement, 3 sockets. La pile IP est créée une fois par démarrage, même si la radio est recréée. — `net.rs:64`, `net.rs:355`
- **NET-006** [I] Graine de la pile IP : deux mots de 32 bits du générateur matériel. — `net.rs:390`
- **NET-007** [O] `request` accepte une seule commande à la fois. Refus (`false`) si la tâche ne tourne pas, si une commande est en cours, si l'état est `Connecting`, si le réseau n'est pas joignable (WPA3 seul, non pris en charge), ou si c'est une mise à jour sans état `Ready`. — `net.rs:184`, `rules.rs:45`
- **NET-008** [O] Une connexion tapée (`Connect`) est acceptée pendant une connexion automatique et la remplace ; toute autre commande est refusée. — `rules.rs:55`, `net_state.rs:119`, `net.rs:902`
- **NET-009** [O] `Scan` et `Forget` ne demandent pas l'heure ; `CheckUpdate` et `Install` exigent `Ready`. — `rules.rs:45`
- **NET-010** [O] Travail publié pendant une commande : `Connect`, `Rejoin`, `Forget` → `Join` ; `CheckUpdate`, `Install` → `Update` ; `Scan` → aucun. — `rules.rs:13`, `net.rs:222`
- **NET-011** [O] Bloquent la veille : `Join`, `Update`, et les états OTA Checking, Downloading, Verifying, Restarting. Une version seulement disponible ne la bloque pas. — `rules.rs:71`
- **NET-012** [I] File des commandes de profondeur 1 ; `BUSY` et `WORK` changent ensemble. — `net.rs:89`, `net.rs:190`, `net.rs:214`
- **NET-013** [O] `Connect` efface d'abord une annulation restée en attente : une vieille annulation n'arrête pas la nouvelle connexion. — `net.rs:186`
- **NET-014** [O] À l'ouverture d'une page, si la première commande est un balayage, il passe avant la connexion au réseau enregistré, et celui-ci n'est joint que s'il figure dans la liste. Une autre commande est servie d'abord ; sans commande, le réseau enregistré est joint. — `net.rs:490`, `net.rs:552`
- **NET-015** [O] Page ouverte alors que rien ne joint le réseau (`Unconfigured`, ou échec sans enregistrement) et réseau enregistré : connexion automatique. — `net_state.rs:211`, `net_state.rs:220`
- **NET-016** [I] `Rejoin` libère l'occupation avant la connexion, les autres commandes après. — `net.rs:700`

## 1.2 Machine d'état du réseau (`Phase::next`)

- **NET-017** [O] `Boot{saved:false}` : rien. `Boot{saved:true}` : `Connecting` automatique et connexion au réseau enregistré. — `net_state.rs:124`
- **NET-018** [O] En `Connecting`, toute commande est ignorée, sauf un `Connect` pendant une connexion automatique. — `net_state.rs:120`
- **NET-019** [O] `Scan` ne change pas l'état et lance un balayage. — `net_state.rs:129`
- **NET-020** [O] `Connect` → `Connecting{screen}` en gardant l'information « un réseau est enregistré ». — `net_state.rs:130`
- **NET-021** [O] `Rejoin` → connexion automatique si un réseau est enregistré, sinon rien. — `net_state.rs:137`
- **NET-022** [O] `Forget` → `Unconfigured` et effacement ; `Erased` → déconnexion. — `net_state.rs:142`, `net_state.rs:175`
- **NET-023** [O] Adresse IP obtenue après une connexion tapée : `Fetching` puis enregistrement, puis lecture de l'heure. Après une connexion automatique : lecture de l'heure directement. Les identifiants ne sont donc jamais enregistrés avant l'obtention d'une adresse. — `net_state.rs:143`, `net_state.rs:161`
- **NET-024** [O] Annulation d'une connexion tapée : retour au réseau enregistré s'il existe, sinon `Unconfigured`. Une connexion automatique n'est pas annulable. — `net_state.rs:150`
- **NET-025** [O] Échec (`Auth`, `Dhcp`, `Radio`) → `Failed`. Nouvel essai après **30 s** seulement si un réseau est enregistré. — `net_state.rs:109`, `net_state.rs:261`
- **NET-026** [O] Lien perdu en `Fetching`, `Ready` ou `Failed{saved}` : reconnexion automatique immédiate. — `net_state.rs:168`
- **NET-027** [O] Heure lue → `Ready`, nouvelle lecture dans **3600 s**. — `net_state.rs:111`, `net_state.rs:176`
- **NET-028** [O] Lecture de l'heure en échec → `Failed(Time)`, lien conservé, nouvel essai de l'heure dans 30 s. — `net_state.rs:180`
- **NET-029** [O] Minuterie : en `Ready` ou `Failed(Time)`, relit l'heure ; en `Failed` avec réseau enregistré, reconnecte. Un événement hors de sa phase est ignoré. — `net_state.rs:190`
- **NET-030** [O] État publié : `Unconfigured`, `Connecting`, `Fetching`, `Ready`, `Failed(cause)`. — `net_state.rs:229`, `net.rs:295`

## 1.3 Balayage et connexion

- **NET-031** [O] Balayage limité à **10 s**. Erreur ou dépassement : liste vide publiée. — `net.rs:62`, `net.rs:1034`
- **NET-032** [O] Au plus **8** réseaux, du plus fort au plus faible, ordre stable à égalité, un seul par SSID (le plus fort), SSID vides retirés. — `networks.rs:4`, `networks.rs:50`
- **NET-033** [O] SSID de 1 à 32 octets quelconques (UTF-8 non exigé), sinon refusé. — `networks.rs:27`, `networks.rs:41`
- **NET-034** [O] `take_scan` rend chaque résultat une seule fois. — `net.rs:306`
- **NET-035** [O] Sécurités : ouvert → `Open` ; WPA2 ou WPA/WPA2 → `Wpa2` ; WPA2/WPA3 → `Wpa2Wpa3` ; WPA3 → `Wpa3` ; le reste (WEP, entreprise, WPA seul…) → `Unsupported`. — `net.rs:1211`
- **NET-036** [O] Un réseau ouvert exige un mot de passe vide ; WPA2 et WPA2/WPA3 exigent au moins 8 octets et sont configurés en **WPA2-Personal**. WPA3 seul n'est jamais joint. — `net.rs:1149`
- **NET-037** [O] Réseau enregistré : mot de passe vide = ouvert, sinon WPA2 (la sécurité n'est pas stockée). — `net.rs:1167`
- **NET-038** [O] Mot de passe incompatible avec la sécurité → `Auth` sans essai radio. Configuration refusée ou autre erreur radio → `Radio`. — `net.rs:1081`
- **NET-039** [O] Pas d'association en **30 s** → déconnexion et `Dhcp`. — `net.rs:56`, `net.rs:1104`
- **NET-040** [O] Raisons traduites en `Auth` : AuthenticationFailed, FourWayHandshakeTimeout, HandshakeTimeout, MicFailure, IeIn4wayDiffers, 802_1xAuthenticationFailed. Toute autre raison → `Dhcp` (« Échec de connexion »). — `net.rs:1177`
- **NET-041** [O] Pas d'adresse DHCP en **30 s** après l'association → déconnexion et `Dhcp`. — `net.rs:57`, `net.rs:1127`
- **NET-042** [I] Déconnexion attendue 10 s au plus. — `net.rs:1143`
- **NET-043** [O] `off` interrompt une connexion en cours, sauf pendant un autotest. `cancel` n'agit que sur une connexion tapée. — `net.rs:275`, `net.rs:902`
- **NET-044** [O] Après IP, le réseau tapé est publié aussitôt comme enregistré, puis écrit en flash quand le badge est au calme. Un échec d'écriture est seulement journalisé : le réseau marche jusqu'au redémarrage. — `net.rs:1014`
- **NET-045** [O] `Forget` attend le calme, efface la clé Wi-Fi, puis publie « aucun réseau » même si l'effacement a échoué. — `net.rs:861`, `net.rs:872`
- **NET-046** [O] Au démarrage, le réseau lu en flash est publié avec RSSI 0. — `net.rs:280`, `net.rs:284`

## 1.4 Pages Wi-Fi et mise à jour

- **NET-047** [O] Entrer sur Réseaux, Mot de passe ou Mise à jour depuis une autre page allume la radio une fois et coupe la voix en cours ou attendue ; quitter ces trois pages l'éteint et oublie le balayage voulu. — `network.rs:302`
- **NET-048** [O] Quitter la page Mot de passe efface le mot de passe saisi (mise à zéro) et oublie l'essai. — `network.rs:304`, `credentials.rs:126`
- **NET-049** [O] Réglages → Wi-Fi ouvre la liste et balaie ; Réglages → Mise à jour ouvre la page, ou la liste s'il n'y a ni réseau enregistré ni lien ; la page Mise à jour peut mener à la liste. — `network.rs:342`, `network.rs:349`, `network.rs:362`
- **NET-050** [O] Un balayage refusé (radio occupée) est redemandé à chaque passage jusqu'à acceptation. — `network.rs:374`, `network.rs:560`
- **NET-051** [O] Toucher le réseau enregistré : rien s'il est déjà joint, sinon reconnexion sans clavier. S'il refuse le mot de passe, le clavier s'ouvre. — `network.rs:389`, `network.rs:430`, `network.rs:598`
- **NET-052** [O] Toucher un réseau ouvert le joint ; un réseau protégé ouvre le clavier ; WPA3 seul ou autre → « Réseau non pris en charge ». Pendant une connexion tapée, les touches de liste sont ignorées. — `network.rs:415`
- **NET-053** [O] Clavier : octets 0x20 à 0x7E, 63 au plus ; Connecter actif de 8 à 63 octets. Les touches sont ignorées pendant un essai. Annuler arrête l'essai et revient à la liste. — `network.rs:465`, `network.rs:475`, `network.rs:489`, `network.rs:503`, `credentials.rs:85`
- **NET-054** [O] Champ : 14 derniers caractères, en « • » sauf si l'affichage est demandé. — `network.rs:253`, `network.rs:482`, `network.rs:672`
- **NET-055** [O] Succès après un passage par `Connecting` : retour à la liste. Un échec n'est montré qu'après `Connecting` ou **1000 ms**. — `network.rs:21`, `network.rs:582`
- **NET-056** [O] Refus d'une commande Wi-Fi : « Occupé, réessaie ». En cours : « Connexion… ». Échecs : « Wi-Fi indisponible » (radio), « Mot de passe refusé », « Échec de connexion » ; rien pour un échec d'heure. — `network.rs:263`, `network.rs:445`, `network.rs:514`
- **NET-057** [O] Sous-titres de la liste, par priorité : « Connecté », « Enregistré », « Ouvert », « Protégé » (« Protégé, signal faible » sous −78 dBm), « Non pris en charge ». Note, par priorité : erreur, « Recherche… », « Connexion… », échec, « Aucun réseau trouvé ». Oublier n'apparaît qu'avec un réseau enregistré. — `network.rs:628`
- **NET-058** [O] Seuils du signal : ≥ −55 fort, ≥ −67 bon, ≥ −78 moyen, sinon faible (dBm). — `network.rs:285`
- **NET-059** [O] Ligne Wi-Fi des réglages : « Connecté à X », « Connexion… », l'échec, « Enregistré : X », « Aucun réseau enregistré ». Ligne Mise à jour : « Version X », « Version X, à jour », « Version X, Y disponible ». — `network.rs:771`, `network.rs:785`
- **NET-060** [O] Page Mise à jour : « Recherche… », « À jour », « Version X disponible », « Téléchargement N % », « Vérification », « Installée », « Version X annulée », « Pas encore recherchée », « Connexion au Wi-Fi… », ou l'échec. Détail : « Ne débranche pas le badge. », « Le badge redémarre. », « Dernière installation annulée ». — `network.rs:692`
- **NET-061** [O] Bouton : Installer si une version est disponible et installable, Réessayer après un échec, sinon Rechercher (lien présent, pas de recherche en cours). Aucun pendant l'installation. — `network.rs:700`, `ota_logic.rs:121`
- **NET-062** [O] Installer pendant un appel : refus « Attends la fin de l'appel », voix conservée. Sinon la voix est coupée. — `network.rs:529`
- **NET-063** [O] Commande de mise à jour refusée : « Occupé, réessaie » si `Ready`, sinon « Échec : pas encore prêt ». Le message disparaît quand l'état OTA change. — `network.rs:544`, `network.rs:749`
- **NET-064** [O] Dès l'acceptation de l'installation, et jusqu'au redémarrage ou à l'échec, la page ignore boutons et gestes. — `network.rs:323`, `network.rs:335`
- **NET-065** [O] Veille de l'écran après **120 s** sur une page réseau (15 s ailleurs, 120 s sans appairage). — `browse.rs:11`, `browse.rs:15`

## 1.5 HTTPS

- **NET-066** [O] Port 443, première adresse IPv4 (enregistrement A). Aucun essai IPv6 ni des adresses suivantes. — `https.rs:262`
- **NET-067** [O] TLS 1.3 seulement, suite TLS_AES_128_GCM_SHA256 seulement, échange P-256, SNI, vérification du nom d'hôte, sans ALPN. — `https.rs:177`
- **NET-068** [O] Requête exacte : `GET {chemin} HTTP/1.1\r\nHost: {hôte}\r\nUser-Agent: board-esp/{version}\r\nAccept: {accept}\r\nConnection: close\r\n\r\n`. — `https.rs:123`
- **NET-069** [O] Chemin de plus de 2048 octets, ou avec un octet hors 0x21–0x7E : refus `Http` sans rien envoyer. — `https.rs:124`
- **NET-070** [O] Racines épinglées, une seule par connexion. Une erreur de certificat fait essayer la suivante par une nouvelle connexion complète ; toute autre erreur arrête. La racine qui a marché est essayée d'abord la fois suivante (en RAM). Toutes refusées → `Tls`. — `https.rs:29`, `https.rs:88`, `https.rs:344`
- **NET-071** [O] Délais de **10 s** : connexion TCP et chaque lecture. Lecture muette → `Connect`. — `https.rs:39`, `https.rs:154`, `https.rs:291`
- **NET-072** [O] En-tête de réponse de plus de 8192 octets, ou connexion fermée dedans → `Http`. — `https.rs:224`
- **NET-073** [O] Le corps est lu jusqu'à la fermeture par le serveur, pas jusqu'à `Content-Length`. — `https.rs:252`
- **NET-074** [I] Tampons : TLS 16 640 en réception et 16 384 en émission, TCP 4096 + 4096, certificats 8192, lectures de 4096 octets. Échec de réponse : `abort` du socket. — `https.rs:39`, `https.rs:198`
- **NET-075** [O] Statut : la première ligne commence par `HTTP/` et le code a 3 chiffres. En-têtes sans casse, première occurrence, blancs retirés. — `http.rs:29`, `http.rs:45`
- **NET-076** [O] Corps en morceaux si le dernier codage est `chunked` ; extensions et suffixes ignorés ; fin complète exigée, sinon refus. `Content-Length` : décimal sur 32 bits. — `http.rs:59`, `http.rs:64`, `http.rs:74`
- **NET-077** [I] Fin d'en-tête : premier `\r\n\r\n`. — `http.rs:23`

## 1.6 Heure

- **NET-078** [O] Heure lue par `GET /cdn-cgi/trace` sur `www.cloudflare.com`, `Accept: */*`. Ni NTP, ni horloge RTC externe. — `https_time.rs:79`
- **NET-079** [O] Racines, dans l'ordre : ISRG Root X2, GTS Root R4, ISRG Root X1, GlobalSign Root CA. Cloudflare change d'autorité de lui-même ; l'ordre compte, car chaque refus coûte environ 8 s sur les 30 s de la demande. — `net/https_time.blood`
- **NET-080** [O] La réponse doit commencer par `HTTP/1.1 200 `. En-tête et corps limités ensemble à 4096 octets ; le surplus est ignoré. — `https_time.rs:107`, `https_time.rs:125`
- **NET-081** [O] Heure = partie entière de la première ligne `ts=` ; absente, vide ou trop grande → `NoTimestamp`. — `clock.rs:4`, `https_time.rs:93`
- **NET-082** [O] Délai total de **30 s**. Toute erreur mène à `Failed(Time)`. — `net.rs:59`, `net.rs:1058`
- **NET-083** [O] L'heure vit en RAM (valeur lue + horloge monotone) et se perd à chaque redémarrage ou veille profonde. — `https_time.rs:52`, `https_time.rs:57`
- **NET-084** [O] Tant que l'heure est inconnue, les dates des certificats ne sont pas vérifiées. Cela ne concerne que la première requête d'heure, car l'OTA exige l'heure. — `https_time.rs:67`, `ota.rs:783`
- **NET-085** [I] L'heure ne sert qu'aux certificats et à la garde de l'OTA. — `https_time.rs:57`

## 1.7 Recherche d'une version

- **NET-086** [O] `GET /repos/supergeoff/relais-esp/releases/latest` sur `api.github.com`, `Accept: application/vnd.github+json`, 30 s au total. — `ota.rs:53`, `ota.rs:510`
- **NET-087** [O] 200 exigé ; 404 → « release » ; autre code → « HTTP » ; délai → « réseau » ; plus de 65 536 octets → « release ». — `ota.rs:51`, `ota.rs:510`
- **NET-088** [O] Racines, dans l'ordre : ISRG Root X1, USERTrust ECC, ISRG Root X2, Sectigo E46, ISRG Root YR. Premier essai : API et téléchargement par X1, github.com par USERTrust. — `ota.rs:105`
- **NET-089** [O] JSON : `tag_name` à la racine, puis dans `assets[]` la première entrée nommée exactement `board-esp.bin`, avec `size` et `digest` = `sha256:` + 64 chiffres hexadécimaux. Erreurs dans l'ordre Json, NoTag, NoAsset, NoDigest. — `release.rs:10`, `release.rs:111`, `release.rs:124`
- **NET-090** [O] Profondeur JSON maximale 16 ; rien après l'objet ; textes comparés bruts, sans décoder les échappements ; dernière clé en double gagnante. — `release.rs:13`, `release.rs:124`
- **NET-091** [O] Version : `v` facultatif, trois champs décimaux de 16 bits, sans zéro initial ni quatrième champ. Affichage sans `v`. — `release.rs:26`, `release.rs:94`, `digits.rs:20`
- **NET-092** [O] Version proposée si elle est strictement supérieure à la version courante et différente de la version annulée. Annulée → « Version X annulée », sinon « À jour ». — `rules.rs:88`, `ota.rs:153`, `ota.rs:338`
- **NET-093** [O] Une recherche en échec garde la version proposée avant. — `net.rs:793`, `net.rs:300`
- **NET-094** [O] Recherche automatique dès que l'heure est connue, seulement avec une page réseau ouverte. Réussie : plus aucune avant le redémarrage. En échec : nouvel essai après **600 s**. — `net.rs:767`, `ota_logic.rs:22`
- **NET-095** [I] Le réveil suivant est le plus proche entre la minuterie réseau, le sondage du verdict (1 s) et la recherche. — `ota_logic.rs:206`, `ota_logic.rs:215`

## 1.8 Installation

- **NET-096** [O] Les données en attente sont écrites en flash avant l'installation. Sans version proposée, rien ne se passe. — `net.rs:809`
- **NET-097** [O] Refus « pas encore prêt » si un autotest attend ou si l'heure est inconnue ; « release » si la version n'est pas plus récente. — `ota.rs:408`, `ota_logic.rs:62`
- **NET-098** [O] `GET /supergeoff/relais-esp/releases/download/v{version}/board-esp.bin` sur `github.com`, 30 s : exactement **302** avec `Location`. Une autre redirection (301, 307, 308) échoue en « HTTP ». — `ota.rs:596`, `ota.rs:766`
- **NET-099** [O] `Location` : `https://`, hôte finissant par `.githubusercontent.com`, sans port ni identifiant, chemin en ASCII graphique. Le fragment `#` est retiré. Une seule redirection est suivie. — `http.rs:162`, `ota.rs:774`
- **NET-100** [O] Téléchargement : 200, non morcelé, `Content-Length` = `size` de l'API, sinon « HTTP ». — `ota.rs:733`
- **NET-101** [O] Avant le premier effacement, contrôle dans l'ordre : vide, trop grand (> 4 MiB), octet 0 = 0xE9, puce = 9 (octets 12–13). Échec → « image », flash intacte. — `ota.rs:676`, `ota_logic.rs:248`
- **NET-102** [O] Écriture dans l'emplacement inactif : effacement puis écriture par 4096 octets, dernier bloc complété à 4 octets par 0xFF ; ce complément n'entre pas dans l'empreinte. — `ota.rs:690`
- **NET-103** [O] Pourcentage arrondi vers le bas, publié à chaque changement. — `ota.rs:704`, `ota_logic.rs:315`
- **NET-104** [O] Fin : « Vérification », puis taille (« image »), puis SHA-256 (« empreinte »). — `ota.rs:713`
- **NET-105** [O] Succès : emplacement choisi dans otadata, puis état `New` (0). Si ce marquage échoue, l'ancien emplacement est choisi de nouveau et l'échec est « flash ». — `ota.rs:476`, `ota.rs:497`
- **NET-106** [O] Puis état Restarting, **500 ms**, redémarrage logiciel. — `ota.rs:55`, `ota.rs:371`
- **NET-107** [O] Textes d'échec : « Échec : pas encore prêt », « … réseau », « … TLS », « … HTTP », « … release », « … image », « … empreinte », « … flash ». — `ota_logic.rs:89`
- **NET-108** [O] DNS et connexion → « réseau » ; TLS → « TLS » ; HTTP → « HTTP ». — `ota.rs:793`

## 1.9 Démarrage, autotest et retour arrière

- **NET-109** [O] Emplacement choisi = démarré et état PendingVerify → autotest. Choisi ≠ démarré et état Invalid ou Aborted → retour arrière. Sinon normal. — `ota_logic.rs:52`, `ota.rs:213`, `ota.rs:250`
- **NET-110** [O] Après un retour arrière, la version annulée est lue dans l'emplacement choisi : mot 0xABCD5432 à 0x20, version à 0x30 (32 octets, jusqu'au NUL, format `x.y.z`). Illisible → aucune version refusée. — `ota.rs:276`, `ota_logic.rs:281`, `store.rs:135`
- **NET-111** [O] Autotest valide si première image affichée, puce tactile initialisée et heure réseau connue. Invalide à **90 s** après le démarrage. — `ota_logic.rs:19`, `ota_logic.rs:149`, `main.rs:493`, `main.rs:793`
- **NET-112** [O] L'autotest allume donc le Wi-Fi seul : une mise à jour installée sans réseau joignable au redémarrage est annulée. — `net.rs:390`, `ota_logic.rs:149`
- **NET-113** [O] Verdict sondé chaque seconde, écrit seulement au calme, mais jamais retardé au-delà de l'échéance. Un succès déjà constaté est retenu. — `net.rs:736`, `ota_logic.rs:176`
- **NET-114** [O] Valide : état 2 écrit, chien de garde coupé ; écriture en échec → nouvel essai. Invalide : état 3 et redémarrage immédiat, même si l'écriture échoue. — `ota.rs:298`
- **NET-115** [O] Pendant l'autotest, chien de garde RTC de **210 s** (90 + 120) qui réinitialise le système. — `ota.rs:69`, `ota.rs:176`, `ota.rs:159`
- **NET-116** [O] Le chien de garde est coupé avant la veille profonde et avant un redémarrage voulu. Le passage en veille a sa propre garde. — `ota.rs:195`, `ota.rs:206`, `main.rs:306`
- **NET-117** [I] Hors `ota_0` et `ota_1`, l'emplacement est noté 0. Table illisible → démarrage normal, sans autotest. — `ota.rs:213`, `ota.rs:250`
- **NET-118** [O] Avant la veille profonde, la tâche réseau s'arrête et écrit les données en attente, **15 s** au plus, puis ne fait plus rien. — `net.rs:82`, `net.rs:228`
- **NET-119** [O] La compilation `ota-broken` panique avant l'autotest. Toute panique redémarre la carte, ce qui déclenche le retour arrière. — `main.rs:273`, `main.rs:152`

## 1.10 Amorçage, partitions, publication

- **NET-120** [O] Table à 0x8000 : nvs 0x9000/0x6000 ; phy_init 0xF000/0x1000 ; otadata 0x10000/0x2000 ; ota_0 0x20000/0x400000 ; ota_1 0x420000/0x400000 ; storage (littlefs) 0x820000/0x400000. Pas de partition d'usine. `storage` n'est lue par aucun code du périmètre. — `partitions.csv:1`
- **NET-121** [O] Chargeur ESP-IDF v6.1 (21 680 octets, SHA-256 3d04d874…b0bd084, conforme au README), avec retour arrière et sans vérification d'image au réveil de veille profonde. Une OTA ne le remplace pas. — `bootloader/sdkconfig.defaults:1`
- **NET-122** [O] L'application laisse intacts les 16 derniers octets de la mémoire RTC rapide (à partir de 0x600FFFF0) et garde cette mémoire alimentée en veille. Sinon chaque réveil revérifie toute l'image (environ 0,8 s). — `power.rs:435`, `rtc_retain.x:1`
- **NET-123** [O] Image publiée : `board-esp.bin`, application seule, ≤ 4 MiB, étiquette `vX.Y.Z` = version Cargo, descripteur d'application présent. — `scripts/release.sh:1`, `main.rs:107`
- **NET-124** [O] Flash par câble : chargeur, table, effacement d'otadata, application dans ota_0. Le chargeur écrit ensuite otadata (séquence 1, état Valid). — `.cargo/config.toml:2`
- **NET-125** [I] Mesures journalisées seulement (`times.rs` : repères, tas, pile). — `times.rs:39`, `times.rs:50`, `times.rs:56`, `times.rs:64`

## 1.11 Certificats embarqués

| Racine | Clé | Expiration | Usage |
|---|---|---|---|
| GlobalSign Root CA | RSA 2048 | **28/01/2028** | heure |
| GTS Root R4 | P-384 | 22/06/2036 | heure |
| ISRG Root X1 | RSA 4096 | 04/06/2035 | heure, OTA |
| ISRG Root X2 | P-384 | 17/09/2040 | heure, OTA |
| ISRG Root YR | RSA 4096 | 02/09/2045 | OTA |
| Sectigo E46 | P-384 | 21/03/2046 | OTA |
| USERTrust ECC | P-384 | 18/01/2038 | OTA |

---

# 2. Bluetooth (BLE)

## 2.1 GATT

Service `6f1d0001-5b0e-4c55-9d0a-3f2b7c1e8a40`. Les caractéristiques ont le même UUID avec `6f1d0002` à `6f1d0005`.

| Handle | Attribut | Propriétés |
|---|---|---|
| 1 | Service GAP 0x1800 | |
| 2 / 3 | Device Name 0x2A00 = `RELAIS` | lecture |
| 4 / 5 | Appearance 0x2A01 = 0 | lecture |
| 6 | Service GATT 0x1801, **vide** | |
| 7 | Service Relais | |
| 8 / 9 / 10 | `voice` 6f1d0002 / valeur / CCCD | notification |
| 11 / 12 / 13 | `to_phone` 6f1d0003 / valeur / CCCD | notification |
| 14 / 15 | `to_badge` 6f1d0004 | écriture avec réponse, ≤ 244 octets |
| 16 / 17 | `speaker` 6f1d0005 | écriture sans réponse, 169 octets |

Les numéros viennent de la lecture de `trouble-host` 0.8.0 (`gap.rs:97-104`, `attribute.rs:430-449`), avec la feature `central` absente de `Cargo.toml`. Ils n'ont pas été relevés sur une carte.

- **BLE-001** [O] UUID, propriétés, ordre et handles du tableau. Un téléphone déjà appairé garde ces handles en cache, et le badge n'a pas de Service Changed. — `ble.rs:261`
- **BLE-002** [O] Accès aux quatre valeurs réservé à un lien chiffré et authentifié. Les CCCD restent accessibles sans chiffrement. — `ble.rs:269`
- **BLE-003** [O] Rôle périphérique, **une** seule connexion. — `ble.rs:389`
- **BLE-004** [O] Adresse aléatoire statique : MAC Bluetooth de l'eFuse inversée, deux bits de poids fort à 1 (`|= 0xC0` sur le dernier octet petit-boutiste). Elle est stable, et l'appairage du téléphone en dépend. — `ble.rs:353`, `ble_logic.rs:11`

## 2.2 Annonce

- **BLE-005** [O] Annonce connectable et balayable : `02 01 06 11 07` + UUID du service en petit-boutiste (21 octets). Réponse au balayage : `07 09` + `RELAIS`. — `ble.rs:441`
- **BLE-006** [O] Intervalle 20–30 ms éveillé, **1000 ms** au repos ; l'annonce repart au changement de rythme. — `ble.rs:459`
- **BLE-007** [O] Annonce en échec : nouvel essai après 1 s. Contrôleur indisponible : le badge fonctionne sans Bluetooth. — `ble.rs:384`, `ble.rs:430`
- **BLE-008** [O] Aucune annonce pendant une connexion ni après `close`. — `ble.rs:223`, `ble.rs:415`

## 2.3 Connexion

- **BLE-009** [O] À la connexion, demande de l'intervalle **15 ms**, latence 0, supervision 6 s, puis longueur de données 251 octets / 2120 µs. Refus sans suite. — `ble.rs:484`, `ble.rs:505`
- **BLE-010** [O] Le badge ne demande pas le PHY 2M mais l'accepte du téléphone. — `ble.rs:503`, `ble.rs:820`
- **BLE-011** [O] Au repos, demande de **500 ms**, jamais dans les 5 premières secondes du lien ; au réveil, de nouveau 15 ms. — `ble.rs:481`, `ble.rs:518`
- **BLE-012** [O] Au repos, à chaque réveil (60 s), nouvelle demande si l'intervalle n'est pas entre 400 et 600 ms. — `ble.rs:567`, `badge/rest.rs:24`
- **BLE-013** [I] RSSI lu toutes les 5 s (60 s au repos), pour le journal. — `ble.rs:562`
- **BLE-014** [O] Lien prêt seulement s'il est chiffré, authentifié, et si le téléphone a **écrit le CCCD de `to_phone` pendant cette connexion**. L'abonnement conservé d'une connexion antérieure ne compte pas. — `ble.rs:803`, `ble.rs:855`
- **BLE-015** [O] Lien coupé s'il n'est pas prêt en **30 s**, ou **90 s** tant qu'un code s'affiche. Le compte repart quand le code disparaît. — `ble.rs:722`, `ble_logic.rs:31`
- **BLE-016** [O] MTU ATT proposée par le badge : **247** (paquets de 251 octets moins 4), d'où des fragments de 244 octets au plus. La valeur négociée est lue au moment où le lien devient prêt. — `ble.rs:869`, crate `connection_manager.rs:668`
- **BLE-017** [O] `linked` vaut pour un téléphone admis à s'appairer, même avant que le lien soit prêt. `came_up` se lit une fois. — `ble.rs:198`, `ble.rs:203`

## 2.4 Appairage

- **BLE-018** [O] LE Secure Connections, code à 6 chiffres affiché par le badge (`DisplayOnly`) et saisi au téléphone. L'ancien appairage (legacy) n'est pas compilé. — `ble.rs:392`, `ble.rs:823`
- **BLE-019** [O] Le badge garde **un seul** téléphone. Sans appairage, tout téléphone peut s'appairer ; avec, seul le téléphone connu. — `ble_logic.rs:20`, `ble.rs:616`
- **BLE-020** [O] Un téléphone inconnu face à un badge appairé reste connecté **3 s** au plus sans pouvoir s'appairer, le temps que son chiffrement échoue, puis il est coupé. Aucun code ni événement. — `ble.rs:65`, `ble.rs:699`
- **BLE-021** [O] Téléphone connu : le badge demande la sécurité. Nouveau téléphone : il commence lui-même. — `ble.rs:645`
- **BLE-022** [O] Le lien est coupé si l'appairage échoue, si le niveau n'est pas « chiffré et authentifié », si une confirmation ou une saisie est demandée, ou si le téléphone ne garde pas l'appairage. — `ble.rs:828`, `ble.rs:832`, `ble.rs:853`
- **BLE-023** [O] Le code s'affiche dès sa création et disparaît à la réussite ou à la fin du lien. — `ble.rs:680`, `ble.rs:823`, `ble.rs:849`
- **BLE-024** [O] Un nouvel appairage remplace l'ancien et part en flash quand le badge est au calme. — `ble.rs:840`, `main.rs:616`
- **BLE-025** [O] Le téléphone est reconnu par son adresse d'identité ou par sa clé IRK. — `ble.rs:609`
- **BLE-026** [I] Avant chaque annonce, la liste de la pile est ramenée au seul appairage retenu. — `ble.rs:362`
- **BLE-027** [O] Oublier le téléphone : message `forget_phone` si le lien est prêt, coupure, appairage effacé en RAM, puis flash effacée. Le Wi-Fi et le réglage du bip sont gardés. — `ble.rs:232`, `main.rs:740`

## 2.5 Fin de lien

- **BLE-028** [O] `close` et `forget` envoient ce qui reste (**2 s** au plus, puis 200 ms), coupent, et attendent 100 ms. Limite totale d'attente : 2,2 s. — `ble.rs:60`, `ble.rs:240`, `ble.rs:743`
- **BLE-029** [I] `flush` : même vidage sans coupure ; rien sans lien. — `ble.rs:208`
- **BLE-030** [O] Fin de lien : voix vidée, code retiré, puis événement `Closed` avec la prise perdue. — `ble.rs:674`
- **BLE-031** [O] Avant la veille profonde, le badge enregistre, coupe le son, ferme le lien puis éteint l'écran. — `main.rs:305`
- **BLE-032** [O] Veille légère avec lien si un téléphone est appairé ; veille profonde sans appairage ou après **600 s** sans lien. Toute connexion remet le compte à zéro. — `badge/rest.rs:15`, `badge/rest.rs:36`, `badge/rest.rs:46`, `main.rs:805`
- **BLE-033** [O] Avant la veille profonde depuis le repos : garde de 5 s, 1,1 s pour réveiller le contrôleur, fermeture, 200 ms. — `main/rest.rs:80`

## 2.6 Fragmentation

- **BLE-034** [O] Un fragment = 1 octet d'en-tête + `max(MTU − 4, 1)` octets au plus. En-tête : 0x80 premier, 0x40 dernier, 6 bits de numéro à partir de 0, modulo 64. Coupure sur les octets, même au milieu d'un caractère. — `wire.rs:34`
- **BLE-035** [O] Réassemblage : numéro inattendu, fragment vide ou sans charge, ou message > **32 768** octets → message abandonné, en silence. Un premier fragment remplace toujours le message en cours, quel que soit son numéro. — `wire.rs:62`
- **BLE-036** [O] Message complet en UTF-8 invalide → ignoré. — `wire.rs:91`
- **BLE-037** [O] La réponse à l'écriture de `to_badge` part après la remise du message à l'écran (file de 8), ce qui freine le téléphone. — `ble.rs:89`, `ble.rs:902`
- **BLE-038** [O] Notification sans mémoire disponible : même paquet réessayé en premier après 5 ms. Autre erreur : paquet perdu, attente de 5 ms. — `ble.rs:781`, `session.rs:482`

## 2.7 Trames de voix

- **BLE-039** [O] Trame de **169 octets** : `[0..4]` tour (u32), `[4..6]` numéro (u16), `[6..8]` prédicteur (i16), `[8]` index, `[9..169]` ADPCM IMA. Elle porte 320 échantillons à 16 kHz mono (20 ms), quartet bas d'abord. — `wire.rs:101`, `adpcm.rs:27`
- **BLE-040** [O] Chaque trame porte l'état du codec avant le bloc et se décode donc seule. — `wire.rs:100`, `adpcm.rs:38`, `adpcm.rs:45`
- **BLE-041** [O] Haut-parleur : même format, le premier champ étant le flux. Un en-tête seul (9 octets) arrête ce flux. Toute autre longueur est ignorée. — `wire.rs:125`

## 2.8 Messages JSON

- **BLE-042** [O] Version du format : **1**. Le badge parle en premier : `{"session":"<16 hex>","type":"hello","version":1}`, session tirée au hasard à chaque démarrage. — `wire.rs:14`, `wire.rs:146`, `main.rs:603`
- **BLE-043** [O] Le téléphone répond `{"type":"hello","version":N}`. N = 1 ouvre l'échange ; N > 1 → « badge à mettre à jour » ; N < 1 → « téléphone à mettre à jour ». Rien d'autre ne passe avant. — `wire.rs:153`, `session.rs:266`
- **BLE-044** [O] Messages du badge, clés dans l'ordre alphabétique et sans espace. — `wire.rs:160`

| Type | Champs |
|---|---|
| `start`, `send`, `discard`, `mute` | `turn` |
| `replay`, `new_conversation`, `ask_messages`, `forget_phone` | aucun |
| `select`, `alert_received`, `open_alert` | `id` |
| `battery` | `percent` |
| `choose` | `choice`, `id`, `question` |
| `decide` | `allow`, `id` |
| `dictate` | `id`, `question`, `turn` |
| `awake` | `on` |

- **BLE-045** [O] Messages du téléphone. Champ absent ou de mauvais type → message entier ignoré ; champ ou type inconnu ignoré. — `wire.rs:313`

| Type | Champs |
|---|---|
| `link` | `on` |
| `phone` | `name`, `can_replay` |
| `current` | `id` (texte ou null), `title` |
| `conversations` | `items[]` : `id`, `title`, `when` |
| `messages` | `items[]` : `mine`, `text` |
| `understood` | `turn`, `text` |
| `answer` | `turn`, `text`, `cut` |
| `speaking` | `turn`, `on` |
| `approval`, `call_closed` | `turn` |
| `failed` | `turn`, `failure` : `phone_missing`, `no_network`, `link_lost`, `voice_unavailable`, `not_understood`, `model_failed`, `session_expired` |
| `pairing_code` | `code` (nombre ou null) |
| `settings` | `beep` |
| `alert` | `id`, `title`, `sound`, `ask` |
| `ask` / `question` | `index`, `count`, `text`, `choices[]` (`label`, `detail`), `other` |
| `ask` / `permission` | `tool`, `text`, `cut` |
| `ask` / `message` | `chat`, `text` |
| `alert_gone` | `id` |
| `waiting` | `items[]` : `id`, `kind`, `title`, `text` ; `count` (u16) |
| `alert_result` | `id`, `outcome` : `sent`, `allowed`, `refused`, `already_handled`, `choose`, `not_understood`, `no_network`, `session_expired`, `failed` |

- **BLE-046** [O] `conversations` coupé à 10 et `messages` à 6 ; seuls les éléments gardés sont contrôlés. Plus de 12 choix ou plus de 10 éléments en attente → message entier ignoré. — `wire.rs:28`, `wire.rs:205`, `wire.rs:238`
- **BLE-047** [O] `turn`, `version` et `code` : entiers de 0 à 2³²−1 ; `index` et `count` d'une question : 0 à 255. Un nombre à virgule est refusé. Un champ `id` ou `code` absent vaut `null`. — `wire.rs:188`, `wire.rs:197`, `wire.rs:242`

## 2.9 Session

- **BLE-048** [O] Un message lu sur un lien antérieur est ignoré : le numéro de lien change à l'ouverture et à la fermeture. — `session.rs:184`, `session.rs:258`
- **BLE-049** [O] Ordre d'envoi strict : paquet refusé, fragments en cours, puis file. La voix d'une prise part entre `start` et `send`. — `session.rs:442`
- **BLE-050** [O] La voix est acceptée seulement pour la prise ouverte. Numéros à partir de 0 à chaque prise, modulo 65 536. — `session.rs:345`, `session.rs:397`
- **BLE-051** [O] Réserve de **600 blocs (12 s)** ; pleine, elle perd le plus ancien bloc et le trou se voit dans les numéros. — `session.rs:411`
- **BLE-052** [O] Prise dont `start` est parti et pas la fin : perdue à la coupure. Le badge apprend `failed(link_lost)` puis `link(false)`, et le lien suivant commence par `discard`. — `session.rs:121`, `session.rs:207`
- **BLE-053** [O] Est perdue aussi une prise envoyée entière avant que le téléphone ait dit `link on`, ou dont le `send` était à moitié parti. — `session.rs:208`
- **BLE-054** [O] Une prise dont `start` n'est pas parti attend le lien suivant, sauf une dictée. — `session.rs:241`
- **BLE-055** [O] `decide`, `choose` et `dictate` : refusés hors d'un lien prêt et perdus avec lui, jamais rejoués. — `session.rs:295`
- **BLE-056** [O] `send` d'une prise non ouverte : ignoré. `discard` : envoyé seulement si `start` est parti ; sinon tout ce qui attend de la prise disparaît en silence. — `session.rs:306`, `session.rs:379`
- **BLE-057** [O] Une seule valeur en attente pour `awake` et `battery` (la dernière). Une seule demande `new_conversation` et `ask_messages` depuis la dernière prise ou sélection. — `session.rs:302`, `session.rs:334`, `session.rs:358`
- **BLE-058** [O] `battery` part seulement si la valeur change, et de nouveau à chaque lien. — `session.rs:422`, `main.rs:625`
- **BLE-059** [O] `forget_phone` vide la file et ferme l'écoute ; hors d'un lien prêt, il n'est pas envoyé, même plus tard. — `session.rs:321`
- **BLE-060** [I] `drained` : plus rien ne peut partir sur ce lien. La file est allouée une fois (616 places, en PSRAM). — `session.rs:161`, `session.rs:431`
- **BLE-061** [I] Le JSON est lu hors du verrou ; `hello` est essayé avant les autres messages. — `session.rs:113`, `main.rs:621`

## 2.10 Lecture de la réponse

- **BLE-062** [O] Réserve de 150 blocs (3 s). La lecture commence avec **10 blocs (200 ms)**, ou après 200 ms sans nouvelle trame. — `playback.rs:10`, `playback.rs:163`
- **BLE-063** [O] Réserve vide : attente, puis fin du flux après 200 ms. — `playback.rs:176`
- **BLE-064** [O] Trames perdues : silences de 20 ms, 10 au plus. Trame en retard ou répétée : ignorée. Numéros modulo 65 536. — `playback.rs:137`
- **BLE-065** [O] Un nouveau flux remplace l'ancien. Réserve pleine : la nouvelle trame est perdue. — `playback.rs:129`, `playback.rs:154`
- **BLE-066** [O] Arrêt au bouton : flux courant muet pour de bon, et tout flux qui commence dans la **seconde** suivante aussi. `release` lève cette attente (demande de réécoute). — `playback.rs:191`, `playback.rs:198`, `ble.rs:141`, `ble.rs:148`
- **BLE-067** [O] Pendant la fermeture du lien, aucune trame n'est prise ; à sa fin tout est oublié. — `playback.rs:212`, `playback.rs:225`, `ble.rs:169`
- **BLE-068** [I] Compteurs : reçues, perdues, manques, rejetées. — `playback.rs:106`, `ble.rs:158`
- **BLE-069** [I] `next_voice` donne son, attente (10 ms) ou fin ; une perte donne des zéros. — `ble.rs:123`, `ble.rs:153`

---

# 3. Données en flash (STO)

## 3.1 Disposition `sequential-storage` 8.0.2

Partition `nvs` : 6 pages de 4096 octets, mot de 4 octets. Lu dans la source de la crate (`lib.rs`, `item.rs`, `map.rs`).

- **STO-001** [O] Page : mot de début à 0x000, éléments, mot de fin à 0xFFC. Un marqueur est écrit `00 00 00 00` et se lit posé à partir de 4 bits à zéro. Aucun = libre, début seul = en cours, les deux = fermée, fin seule = corrompue. — `records.rs:45`
- **STO-002** [O] Élément : CRC des données (u32), longueur (u16), CRC de la longueur (u16), données, complétées à 4 octets par des zéros. Données = clé (1 octet) + valeur. En-tête écrit avant les données. — `records.rs:156`
- **STO-003** [O] CRC de longueur : initial 0xFFFF, polynôme réfléchi 0x1A2E, inversion finale, 0xFFFF remplacé par 0xFFFE. — crate `item.rs:430`
- **STO-004** [O] CRC de données : Castagnoli réfléchi 0x82F63B78, initial **0xEEEEEEEE**, inversion finale ; 0 devient 1 ; si l'octet bas vaut 0x00 ou 0xFF, le bit 0 est inversé. — crate `item.rs:450`
- **STO-005** [O] La valeur valable est la dernière de la clé dans la page en cours, sinon dans les pages fermées précédentes. Un élément effacé a un CRC de données à 0. — `records.rs:128`
- **STO-006** [O] Page pleine : elle est fermée, la suivante s'ouvre, et les valeurs encore valables de la page d'après y sont recopiées avant son effacement. Une page libre reste toujours en avance. — crate `map.rs:520`
- **STO-007** [O] Une recopie interrompue est refaite au prochain accès. — crate `map.rs:924`

Vecteurs calculés par une réécriture en Python de ces formules, non relevés sur une carte :
- Wi-Fi `abc` / `12345678` : `b5 9b 0c 84 0f 00 62 ea 01 01 03 61 62 63 08 31 32 33 34 35 36 37 38 00`
- Mémoire neuve (bip seul) : `1b 83 c5 2d 09 00 08 ef 03 9a 1c 37 79 01 02 00 00 00 00 00`

## 3.2 Clés et formats

- **STO-008** [O] Clé **1** : Wi-Fi. Clé **3** : mémoire du badge. Clé 2 (volume de l'ancienne démonstration) : ignorée. — `records.rs:57`, `records.rs:81`
- **STO-009** [O] Wi-Fi : `[0]` = 1, `[1]` longueur du SSID, SSID, longueur du mot de passe, mot de passe **en clair**. Seule la partie utile est écrite (98 octets au plus). — `credentials.rs:7`, `credentials.rs:50`, `records.rs:65`
- **STO-010** [O] Lecture Wi-Fi : version 1, SSID 1–32 octets, mot de passe vide ou de 8–63 octets 0x20–0x7E ; octets suivants ignorés. Sinon, aucun réseau. — `credentials.rs:22`, `credentials.rs:64`
- **STO-011** [O] Mémoire : `[0..4]` FNV-1a 32 bits du reste ; `[4]` = 1 ; `[5]` drapeaux (1 appairé, 2 bip) ; appairage de 40 octets si drapeau 1 ; nom du téléphone (longueur u8 + UTF-8) ; nombre de titres (u8) ; titres (longueur u8 + UTF-8). — `memory.rs:79`, `persist_logic.rs:10`
- **STO-012** [O] 10 titres au plus. Chaque texte est coupé à 60 caractères et 180 octets, sans couper un caractère. Enregistrement de 2038 octets au plus. — `memory.rs:9`, `memory.rs:45`
- **STO-013** [O] Mémoire altérée, coupée ou d'un autre format : valeurs par défaut (aucun appairage, bip actif, aucun titre). — `memory.rs:102`, `store.rs:92`
- **STO-014** [O] Appairage, 40 octets : `[0..16]` LTK, `[16]` type d'adresse, `[17..23]` adresse d'identité, `[23]` 1 si IRK, `[24..40]` IRK, tout en petit-boutiste. Relu comme authentifié. — `ble.rs:320`, `ble.rs:332`
- **STO-015** [O] Aucun mot de passe ni clé dans les journaux : seule la nature de l'erreur y figure. — `records.rs:209`, `credentials.rs:22`

## 3.3 Écriture et effacement

- **STO-016** [O] Enregistrement illisible : traité comme absent, sans effacer. Disposition étrangère ou corrompue : partition entière effacée ; à l'écriture, un second essai suit. Une erreur de flash n'efface rien. — `records.rs:128`, `records.rs:156`, `records.rs:205`
- **STO-017** [O] Coupure pendant une sauvegarde : l'ancienne ou la nouvelle mémoire est lue, jamais un mélange. — `records.rs:89`
- **STO-018** [O] Oubli du téléphone : lit Wi-Fi et bip, supprime mémoire puis Wi-Fi, efface toute la partition, réécrit Wi-Fi puis une mémoire sans appairage. Aucune trace du téléphone ne reste. — `records.rs:102`
- **STO-019** [O] Oubli du réseau : seule la clé 1 est supprimée. — `records.rs:76`
- **STO-020** [O] Les écritures attendent le calme du badge (sondage de 100 ms), sauf avant la veille et avant une installation. — `net.rs:98`, `net.rs:246`, `net.rs:254`, `main.rs:767`
- **STO-021** [O] Une seule mémoire attend : la plus récente. Un effacement annule la mémoire en attente ; une mémoire demandée après attend sa réussite. — `net.rs:130`, `net.rs:137`, `net.rs:150`
- **STO-022** [O] Écriture en échec : gardée, et réessayée à la demande suivante, avant la veille ou avant une installation. — `net.rs:170`
- **STO-023** [O] Pas de flash, de table ou de partition nvs : le badge démarre avec les valeurs par défaut, sans Wi-Fi ni mise à jour. — `store.rs:42`, `main.rs:243`
- **STO-024** [I] Aucun cache ; tampon de 2052 octets aligné sur 4 ; la mémoire est lue avant le Bluetooth. — `records.rs:33`, `records.rs:37`, `main.rs:207`
- **STO-025** [I] Accès de `Store` : `load`, `save`, `forget`, `load_memory`, `save_memory`, `erase_phone`, `updater`, `booted_slot`. — `store.rs:70`, `store.rs:76`, `store.rs:84`, `store.rs:100`, `store.rs:108`, `store.rs:116`, `store.rs:122`

---

# 4. Bugs apparents

Repérés à la lecture, aucun reproduit. « Prévu » = le code ou un test documente ce comportement.

1. **Une entrée otadata abîmée bloque les mises à jour.** `esp-bootloader-esp-idf` 0.7.0 refuse tout otadata dont une seule des deux entrées a un CRC faux (crate `ota.rs`, `OtaSelectEntry::read` et `get_slot_seq`), alors que le chargeur se sert de l'autre. Chaque installation finit alors en « Échec : flash » avant le téléchargement (`ota.rs:390`). Si cela arrive pendant un autotest, il n'est pas lancé et la bonne image est annulée au redémarrage suivant. Il faut une coupure pendant l'écriture des 32 octets, ce qui est rare.
2. **Téléchargement sans délai total.** La négociation TLS (`https.rs:181`) et le DNS n'ont pas de délai propre, et `download_image` n'a pas de limite globale (`ota.rs:460`). Un serveur qui se tait pendant la négociation peut figer « Téléchargement 0 % », page verrouillée et veille bloquée. Un serveur très lent (un octet toutes les 9 s) aussi.
3. **Wi-Fi perdu si l'oubli du téléphone échoue à mi-chemin.** `erase_phone` supprime la clé Wi-Fi avant l'effacement général. Si celui-ci échoue, le nouvel essai ne trouve plus le Wi-Fi à recopier (`records.rs:102`). La perte sur coupure de courant, elle, est admise par le test l. 219 de `host-tests/records/src/lib.rs`.
4. **Fenêtre sans autotest** : une coupure entre le choix de l'emplacement et le marquage `New` démarre la nouvelle image sans autotest (`ota.rs:484`, prévu). `esp_ota_set_boot_partition` écrit les deux en une fois et supprime le défaut.
5. **« Pas encore prêt » alors que l'heure est connue** : si la relecture horaire échoue, l'état passe à `Failed(Time)` et la mise à jour est refusée, bien que l'horloge soit bonne (`rules.rs:45`).
6. **Réseau oublié qui revient** : si l'effacement échoue, l'écran dit « aucun réseau », mais le réseau reparaît au redémarrage (`net.rs:872`).
7. **Heure tronquée acceptée** : une réponse coupée au milieu de `ts=` donne une heure fausse, sans contrôle de vraisemblance (`clock.rs:4`, `https_time.rs:117`).
8. **`flush` ignore la notification en cours**, contrairement à `dropping` (`ble.rs:208`, `ble.rs:746`). La marge de 200 ms le masque.
9. **Un `hello` de mauvaise version après un bon ne ferme pas l'échange** (`session.rs:275`) : l'écran signale l'incompatibilité, mais les messages passent encore.
10. **`Memory::decode` accepte plus de 10 titres** et ignore des octets en trop si la somme est juste (`memory.rs:102`). Sans effet avec les enregistrements du badge.

Limites voulues, à ne pas « corriger » sans décision : WPA3 seul non joint, 302 seul accepté, première requête d'heure sans contrôle des dates.

**Soupçon écarté** : après un retour arrière, l'installation suivante n'écrase pas l'image en cours. `next_ota_part` écarte l'emplacement démarré (crate `ota_updater.rs`).

**Échéance** : GlobalSign Root CA expire le 28/01/2028. Le badge ne contrôle pas la date des racines ; mbedTLS peut le faire.

---

# 5. Crates et équivalents ESP-IDF 6.1

Les points marqués ✔ ont été lus dans les sources (crates, ou ESP-IDF 6.1 présent sur la machine). Les autres sont à vérifier.

| Crate | Rôle ici | Équivalent | Divergences à craindre |
|---|---|---|---|
| `esp-radio` 1.0.0-rc.0 (wifi) | station, balayage, économie minimale | `esp_wifi`, `esp_netif`, `esp_event` | `esp_wifi` range ses réglages en NVS : imposer `WIFI_STORAGE_RAM` et ne pas appeler `nvs_flash_init` sur cette partition. Refaire la table des raisons (NET-040). |
| `esp-radio` (ble, coex), `bt-hci` | contrôleur BLE, partage radio | contrôleur `esp_bt`, coexistence | Ordre actuel : Bluetooth avant Wi-Fi. Régler la veille du modem. |
| `trouble-host` 0.8.0 | GAP, GATT, appairage, annonce | NimBLE | Voir 5.1. |
| `embassy-net` 0.9.1, `smoltcp` 0.13.1 | DHCP, DNS, TCP | lwIP, `esp_netif` | Plusieurs adresses et IPv6 possibles : garder IPv4 ou élargir sciemment. |
| `embedded-tls` 0.19.0 | TLS 1.3, racines épinglées | `esp-tls`, mbedTLS | Voir 5.3. |
| `sequential-storage` 8.0.2 | clés/valeurs dans `nvs` | aucun : à réécrire sur `esp_partition` | Voir 5.2. |
| `esp-bootloader-esp-idf` 0.7.0 | table, otadata, descripteur | `esp_ota_ops`, `esp_partition` | Voir 5.4. |
| `sha2` 0.10.9 | empreinte de l'image | PSA / mbedTLS | Aucune. |
| `serde_json` | messages Bluetooth | cJSON ou écriture à la main | cJSON garde l'ordre d'ajout : ajouter les clés par ordre alphabétique pour des octets identiques. Nombres en `double` : contrôler entiers et bornes. Refuser les octets en trop. Mêmes échappements. |
| `embassy-executor`, `-sync`, `-time`, `-futures`, `esp-rtos` | tâches, signaux, délais | FreeRTOS | Annulation d'une attente en cours sans équivalent direct (`off`, `cancel`, `Connect` qui remplace). |
| `embedded-storage-async`, `embassy-embedded-hal` | flash bloquante présentée en asynchrone | `esp_partition_*` | Aucune. |
| `heapless`, `static_cell`, `critical-section`, `log` | outils | natif | Ne jamais journaliser clés ni mots de passe : baisser le niveau du gestionnaire de sécurité NimBLE. |

`esp_http_client` ne permet pas simplement l'essai racine par racine, la redirection contrôlée ni les en-têtes exacts : `esp-tls` avec le petit lecteur HTTP actuel est plus sûr.

## 5.1 NimBLE

- ✔ **Handles.** Les services GAP et GATT de NimBLE ajoutent des caractéristiques : Service Changed, Server et Client Supported Features, et selon la configuration PPCP et Central Address Resolution. Les handles du service Relais glisseraient et un téléphone appairé écrirait au mauvais endroit. NimBLE numérote à partir de 1 dans l'ordre d'enregistrement : ne pas appeler `ble_svc_gap_init` ni `ble_svc_gatt_init`, déclarer soi-même ces deux services comme au tableau 2.1, puis contrôler les 17 handles.
- ✔ **Abonnement.** NimBLE restaure les CCCD enregistrés d'un téléphone appairé, et réécrire la même valeur n'émet **aucun** `BLE_GAP_EVENT_SUBSCRIBE`. Avec BLE-014, le lien ne deviendrait jamais prêt et serait coupé à 30 s. Ne pas enregistrer les CCCD : chaque connexion part de zéro.
- ✔ **MTU.** NimBLE propose 256 par défaut, le badge 247. Fixer 247, sinon des fragments de plus de 244 octets arrivent.
- ✔ **Appairage existant.** Les 40 octets doivent alimenter deux `ble_store_value_sec`, `our_sec` (recherche de la LTK) et `peer_sec` (identité et IRK) : `key_size` 16, `ediv` et `rand_num` à 0, `authenticated` et `sc` à 1. L'IRK doit aussi entrer dans la liste de résolution.
- **Ordre des octets** de la LTK et de l'IRK : probablement identique, à prouver avec un téléphone déjà appairé.
- **Magasin.** `BT_NIMBLE_NVS_PERSIST` est désactivé par défaut (✔) et doit le rester ; fournir ses propres fonctions de stockage. La limite d'un appairage est à refaire : NimBLE en garde 3 par défaut (✔).
- **Clés échangées.** Le badge n'envoie pas d'IRK (✔, `local_irk` nul) mais reçoit celle du téléphone. Adresse par `ble_hs_id_set_rnd`.
- **Refus d'un inconnu** pendant 3 s sans appairage, et réponse d'écriture différée (BLE-037) : à construire explicitement.

## 5.2 Stockage

- `nvs_flash_init` ne reconnaîtrait pas la partition. Le schéma courant « effacer puis réessayer » supprimerait le Wi-Fi et l'appairage. L'interdire tant que le format n'est pas migré.
- Garder le format d'origine au moins jusqu'à la validation de l'autotest. Sinon, un retour arrière vers le firmware Rust trouverait une partition illisible, l'effacerait, et l'appairage serait perdu.
- PHY : l'étalonnage d'ESP-IDF s'enregistre par défaut en NVS ; désactiver ce stockage.
- La bibliothèque doit relire les images produites par Rust, et inversement. `host-tests/records` donne la méthode (flash simulée, coupure à chaque écriture).

## 5.3 TLS

- ✔ `embedded-tls` contrôle les signatures, le nom et, si l'heure est connue, les dates des certificats envoyés. Il exige que le **dernier** certificat envoyé soit signé par la racine. Il ne contrôle ni les contraintes d'autorité, ni les usages de clé, ni la date de la racine.
- mbedTLS est plus strict sur ces points et plus souple sur la chaîne. Des serveurs acceptés aujourd'hui peuvent être refusés, et l'inverse.
- Heure inconnue : avec `MBEDTLS_HAVE_TIME_DATE`, la première requête échouerait (année 1970). Sans elle, les dates ne seraient jamais contrôlées. Il faut ignorer les seules erreurs de date tant que l'heure est inconnue.
- mbedTLS accepte plusieurs racines dans un seul essai : le résultat est équivalent, mais le nombre de connexions change.

## 5.4 OTA et chargeur déployé

- ✔ otadata : mêmes entrées de 32 octets (séquence, 20 octets, état, CRC de la séquence). Les deux firmwares se relisent.
- ✔ Après un retour arrière, Rust considère la plus haute séquence quel que soit son état ; ESP-IDF ignore les entrées Invalid et Aborted. Utiliser `esp_ota_get_last_invalid_partition` pour trouver la version annulée.
- ✔ `esp_ota_begin` refuse aussi une installation pendant l'autotest. `esp_ota_set_boot_partition` revérifie l'image, ce qui ajoute un délai.
- Le chargeur en place ne change pas par OTA. Le nouveau firmware doit garder la table, la puce 9, moins de 4 MiB, et réserver les 16 octets RTC (NET-122) avec les mêmes options.
- La première mise à jour vers le nouveau firmware est téléchargée par le firmware **Rust 1.2.0** : nom `board-esp.bin`, étiquette `vX.Y.Z` supérieure, `digest` présent dans l'API, 302 vers `*.githubusercontent.com`, version du descripteur sous la forme `x.y.z` sans `v`.
- Le nouveau firmware doit réussir l'autotest en 90 s, Wi-Fi compris, et armer lui-même le chien de garde de 210 s.
- Répéter sur carte : passage Rust → nouveau, retour arrière forcé, puis nouvelle installation.

---

# 6. Découpage en modules

Lignes totales, et lignes de tests incluses dans ce total. Lignes sources du projet Rust, commentaires compris.

## Logique pure (portable, testable sur ordinateur)

| Module proposé | Sources | Lignes | dont tests |
|---|---|---:|---:|
| État du réseau | `net_state.rs`, `rules.rs` | 874 | 512 |
| Réseaux et identifiants | `networks.rs`, `credentials.rs` | 432 | 202 |
| Pages réseau et mise à jour | `network.rs` | 1490 | 697 |
| Règles OTA et image | `ota_logic.rs`, `digits.rs` | 828 | 426 |
| Lecture de la release | `release.rs` | 699 | 284 |
| HTTP et heure | `http.rs`, `clock.rs` | 369 | 157 |
| Format Bluetooth | `wire.rs`, `messages.rs` | 982 | 437 |
| Session | `session.rs` | 1258 | 770 |
| Lecture de la voix | `playback.rs`, `adpcm.rs` | 703 | 371 |
| Mémoire du badge | `memory.rs`, `persist_logic.rs` | 226 | 85 |
| Règles du lien et du repos | `ble_logic.rs`, `badge/rest.rs` | 167 | 77 |
| Enregistrements (flash abstraite) | `records.rs` | 221 | 0 |
| **Total** | | **8249** | **4018** |

S'y ajoutent `host-tests/records` (231 lignes) et une réécriture de la partie utile de `sequential-storage`.

## Matériel et système

| Module proposé | Sources | Lignes |
|---|---|---:|
| Tâche réseau | `net.rs` | 1222 |
| Installation OTA | `ota.rs` | 814 |
| Client HTTPS et heure | `https.rs`, `https_time.rs` | 479 |
| Bluetooth | `ble.rs` | 921 |
| Accès à la flash | `store.rs` | 179 |
| **Total** | | **3615** |

Hors périmètre mais liés : `power.rs` (507), `main/rest.rs` (89), `times.rs` (96), `main.rs` (832), `power_logic.rs` (170).

**Banc d'équivalence.** Vecteurs communs avec l'application Android : `model/tests/data/link-vectors.txt`, `alert-messages.txt`, `adpcm-vectors.txt`. À ajouter : images de la partition nvs, entrées otadata, réponses HTTP enregistrées, relevé des handles.

---

# 7. Couverture

196 fonctions publiques et 239 tests, chacun suivi de sa ligne.

### `model/src/net_state.rs` → NET-017 à 030

Fonctions : `next` 118, `automatic_join` 206, `joins_on_request` 211, `rejoin_event` 220, `status` 229.

Tests : `save_only_after_ip` 277, `busy_rejects_command` 316, `retry_after_failure` 346, `forget_disconnects` 397, `boot_reads_record` 413, `lost_link_reconnects` 431, `time_failure_keeps_link` 448, `time_refreshes_hourly` 469, `timers_keep_their_step` 480, `status_line` 511, `a_page_joins_when_nothing_else_would` 534, `a_typed_join_replaces_the_automatic_one` 547, `a_cancelled_join_goes_back_to_the_saved_network` 567, `a_rejoin_joins_the_saved_network_again` 588, `a_rejoin_joins_a_saved_network_that_the_phase_does_not_know` 601.

### `model/src/networks.rs` → NET-032, 033

Fonctions : `new` 27, `ssid` 41, `rank` 50.

Tests : `rank_orders_and_dedups` 95, `rank_caps` 113, `rank_empty` 140, `rank_keeps_first_on_tie` 146, `rank_drops_empty` 163, `new_rejects` 178.

### `model/src/credentials.rs` → NET-053, STO-009, 010

Fonctions : `new` 22, `ssid` 40, `password` 44, `encode` 50, `decode` 64, `new` 85, `push` 94, `pop` 104, `as_bytes` 111, `can_connect` 117, `clear` 126.

Tests : `record_roundtrip` 151, `new_rejects_limits` 176, `decode_rejects_corrupt` 188, `entry_limits` 209, `entry_connect` 231.

### `model/src/rules.rs` → NET-007 à 011, 092

Fonctions : `work_of` 13, `command_accepted` 45, `judged_status` 55, `activity` 71, `update_offered` 88.

Tests : `work_of_maps_each_command` 127, `busy_or_connecting_refuses_a_command` 136, `stopped_radio_refuses_a_command` 145, `wpa3_connect_is_refused` 152, `update_needs_the_time` 167, `scan_and_forget_need_no_time` 182, `forget_blocks_sleep_as_a_join` 196, `available_update_does_not_block_sleep` 203, `each_running_update_step_blocks_sleep` 213, `a_newer_release_is_offered_unless_it_was_rolled_back` 241, `an_automatic_join_lets_a_typed_one_through` 251.

### `model/src/ota_logic.rs` → NET-061, 094, 095, 097, 101, 103, 104, 107, 109 à 113

Fonctions : `boot_report` 52, `install_allowed` 62, `failure_text` 89, `installable` 121, `verdict` 149, `self_test_step` 176, `wake_at` 215, `check_header` 248, `app_version` 281, `new` 315, `accept` 321, `percent` 333, `finish` 344.

Tests : `pending_verify_on_own_slot` 363, `rolled_back_is_reported` 371, `blank_otadata_is_normal` 387, `other_states_are_normal` 393, `failure_texts` 404, `failure_texts_are_distinct` 419, `verdict_rules` 439, `header_checks` 448, `writer_rejects_overflow` 477, `writer_rejects_short_and_digest` 486, `percent_rounds_down` 504, `install_refused_while_pending_verify` 516, `installable_rule` 523, `installable_refused_while_pending` 540, `self_test_step_rules` 548, `wake_at_rules` 622, `wake_at_includes_the_check_retry` 655, `check_retry_is_ten_minutes` 670, `check_waits_for_its_retry` 675, `percent_does_not_overflow` 708, `app_version_reads_the_descriptor` 723, `app_version_needs_the_magic_word` 732, `app_version_refuses_other_text` 743, `app_version_ends_at_the_nul` 760, `app_version_needs_the_whole_descriptor` 769, `rejected_release_is_not_offered` 776.

### `model/src/release.rs` → NET-089 à 091

Fonctions : `parse` 26, `parse_const` 40, `parse_release` 124.

Tests : `version_parse` 454, `release_parses` 480, `body_text_does_not_match` 495, `escaped_strings` 510, `digest_accepts_upper_case` 523, `nesting_is_bounded` 529, `skipped_values_keep_the_whole_depth` 550, `release_errors` 594, `entries_without_fields_are_skipped` 616, `bytes_after_the_object_are_refused` 625, `version_displays_without_v` 631, `version_with_a_fourth_field_is_refused` 636, `parse_const_agrees_with_parse` 641, `parse_const_runs_at_compile_time` 677, `leading_zero_is_refused` 683.

### `model/src/clock.rs` → NET-081

Fonctions : `trace_ts` 4.

Tests : `trace_parses_ts` 26, `trace_without_ts` 34.

### `model/src/digits.rs` → NET-076, 091

Fonctions : `number` 8, `version_triplet` 20, `hex_digit` 41.

### `model/src/persist_logic.rs` → STO-011

Fonctions : `checksum` 10.

Tests : `checksum_known_value` 21.

### `model/src/ble_logic.rs` → BLE-004, 015, 019

Fonctions : `static_address` 11, `may_pair` 20, `link_overdue` 31.

Tests : `a_phone_may_pair_when_none_is_bonded_or_when_it_is_the_bonded_one` 45, `a_link_that_never_gets_ready_is_closed_later_while_a_code_shows` 53, `address_is_static_random_little_endian` 62.

### `model/src/power_logic.rs` → NET-011 (blocage) ; le reste relève de l’alimentation

Fonctions : `step` 21, `armed` 29, `timer_wake_ms` 36, `wake_key` 50, `awaits_gauge` 64, `blocker` 85.

Tests : `the_sleep_arms_the_pins_that_rested` 100, `a_pin_that_does_not_rest_is_not_armed` 111, `a_timer_wakes_a_sleep_without_any_pin` 122, `only_a_sleep_or_a_press_at_shutdown_names_a_key` 129, `the_sleep_waits_two_minutes_for_the_first_reading` 144, `nothing_blocks_when_idle` 152, `first_blocker_wins` 157.

### `model/src/adpcm.rs` → BLE-039, 040

Fonctions : `encode` 27, `decode` 38, `decode_into` 45.

Tests : `matches_the_shared_vectors` 119, `a_sine_survives_the_round_trip` 156, `a_block_decodes_alone_from_its_own_state` 172, `the_low_nibble_comes_first` 185, `extremes_and_a_wild_index_do_not_overflow` 192.

### `model/src/badge/network.rs` → NET-047 à 064

Fonctions : `new` 181, `set_radio` 296, `browse` 302, `installing` 323, `open_wifi` 342, `open_update` 349, `open_networks` 362, `rescan` 374, `pick` 389, `key` 465, `erase` 475, `toggle_shown` 482, `connect` 489, `cancel` 503, `forget_network` 514, `check_update` 522, `install` 529, `follow_radio` 560, `network_view` 608.

Tests : `opening_wifi_turns_the_radio_on_once_and_scans` 961, `leaving_the_network_pages_turns_the_radio_off` 971, `a_swipe_does_not_leave_the_keyboard` 986, `pwr_leaves_the_network_pages_and_listens` 993, `an_install_ignores_the_buttons_and_delays_sleep` 1001, `without_a_saved_network_the_update_leads_to_the_list` 1020, `a_network_page_leaves_two_minutes_before_sleep` 1037, `a_refused_scan_is_asked_again` 1047, `an_accepted_password_returns_to_the_list` 1059, `a_refused_password_keeps_the_keyboard` 1073, `a_busy_radio_says_so` 1085, `a_failure_without_connecting_waits_one_second` 1093, `the_password_shows_only_when_asked` 1104, `open_and_unsupported_networks` 1115, `an_available_update_can_be_installed` 1125, `a_refused_update_command_says_why` 1140, `a_network_page_cuts_the_voice` 1151, `a_failed_install_does_not_lock_the_next_offer` 1162, `a_late_failure_stays_long_enough_to_be_read` 1178, `a_retried_install_says_so` 1191, `an_awaited_voice_is_muted_by_a_network_page` 1209, `an_install_refused_during_a_call_keeps_the_sound` 1221, `no_other_line_is_picked_while_a_network_is_joined` 1238, `a_radio_that_cannot_start_says_so` 1247, `cancelling_stops_the_join` 1257, `nothing_is_installed_without_a_link` 1271, `the_connected_network_ignores_a_tap` 1290, `the_saved_network_is_joined_without_the_keyboard` 1298, `a_refused_saved_password_opens_the_keyboard` 1313, `a_tap_waits_for_the_join_under_way` 1331, `another_network_is_picked_while_the_saved_one_is_joined` 1342, `the_settings_name_the_saved_network_while_the_radio_is_off` 1353, `nothing_is_listed_before_the_first_scan_returns` 1360, `leaving_the_keyboard_forgets_the_password_and_the_attempt` 1368, `a_page_button_counts_only_on_its_page` 1382, `keys_do_nothing_while_the_network_is_joined` 1392, `a_short_password_is_not_sent` 1402, `an_accepted_install_locks_the_page_before_the_download_starts` 1425, `a_refused_install_locks_nothing` 1433, `leaving_an_offer_locks_nothing_on_the_way_back` 1442, `only_the_saved_network_is_marked` 1452, `the_update_page_offers_the_networks_without_a_link` 1473, `an_install_says_not_to_unplug_until_the_restart` 1484.

### `model/src/badge/wire.rs` → BLE-034 à 047

Fonctions : `fragments` 34, `add` 64, `capacity` 95, `voice_frame` 101, `speaker_frame` 125, `encode_hello` 146, `decode_hello` 153, `encode` 160, `decode` 313.

Tests : `matches_the_shared_vectors` 397, `accents_survive_the_cut` 423, `a_link_without_room_still_cuts_by_one_byte` 433, `a_lost_fragment_drops_only_its_message` 441, `a_broken_fragment_drops_only_the_message_under_way` 453, `a_message_over_32_kib_is_dropped` 467, `the_battery_is_written_and_the_settings_are_read` 479, `the_hellos_are_written_and_read` 498, `every_message_for_the_phone_is_written` 510, `every_message_of_the_phone_is_read` 531, `every_failure_is_read` 592, `the_lists_are_read_and_bounded` 609, `every_alert_message_round_trips` 659, `an_alert_beyond_its_limits_is_ignored` 748, `an_alert_with_an_unknown_or_missing_part_is_ignored` 770, `a_malformed_message_is_not_read` 782.

### `model/src/badge/session.rs` → BLE-048 à 061

Fonctions : `parse` 113, `closing` 121, `new` 161, `number` 184, `subscribed` 189, `closed` 207, `received` 253, `accept_from` 258, `accept` 266, `push` 291, `voice` 397, `battery` 422, `drained` 431, `next` 442, `unsent` 482.

Tests : `nothing_leaves_before_the_hello_of_the_phone` 572, `a_message_is_cut_for_the_link_and_read_back` 597, `voice_of_a_take_leaves_between_its_start_and_its_send` 618, `the_frame_carries_the_state_and_the_data` 631, `the_blocks_of_a_closed_take_precede_its_send` 645, `a_decision_never_waits_for_the_next_link` 691, `a_dictated_take_is_lost_with_its_link` 727, `only_the_last_awake_waits` 782, `voice_needs_an_open_turn` 792, `a_take_given_up_before_the_link_sends_nothing` 802, `a_discard_after_its_start_drops_the_waiting_voice_and_is_sent` 821, `a_new_conversation_asked_offline_leaves_before_the_next_start` 831, `a_lost_link_drops_the_take_and_starts_again_with_hello` 843, `a_link_dropped_before_the_hellos_keeps_the_take` 866, `a_take_whose_start_has_not_left_survives_the_link` 882, `a_take_lost_before_the_badge_heard_of_the_link_is_shown_as_lost` 922, `the_discard_of_a_lost_take_leaves_first_on_the_next_link` 951, `a_take_fully_sent_is_not_lost_with_the_link` 967, `a_send_cut_by_the_link_loses_the_take` 982, `one_new_conversation_and_one_request_of_messages_wait` 995, `the_next_phone_is_told_the_battery` 1021, `a_phone_forgotten_offline_is_not_told_to_the_next_one` 1031, `a_forget_that_did_not_leave_is_not_told_to_the_next_phone` 1042, `a_take_handed_over_before_the_phone_said_linked_is_lost_with_the_link` 1051, `a_new_conversation_counts_again_after_a_chosen_one` 1071, `a_message_of_an_earlier_link_is_not_applied_to_the_new_one` 1088, `nothing_of_a_forgotten_phone_is_applied_and_nothing_of_its_take_is_kept` 1104, `the_session_is_drained_once_nothing_can_leave` 1118, `a_lost_link_tells_the_badge_the_take_before_the_link` 1136, `the_sequence_restarts_at_each_take_and_wraps` 1148, `a_full_reserve_drops_the_oldest_block_and_keeps_the_numbers` 1164, `another_version_gives_the_side_to_update_and_passes_nothing` 1179, `a_refused_notification_is_sent_again_first` 1196, `the_battery_is_sent_once_per_value` 1206, `a_dropped_message_gives_its_memory_back` 1228, `an_end_of_take_half_sent_is_lost_with_the_link` 1245.

### `model/src/badge/playback.rs` → BLE-062 à 068

Fonctions : `samples` 29, `new` 80, `pending` 102, `counters` 106, `push` 114, `pull` 163, `stop` 191, `release` 198, `close` 212, `clear` 225.

Tests : `nothing_is_over` 274, `it_starts_with_200_ms_in_reserve` 279, `a_stream_that_ended_short_starts_after_200_ms_of_nothing` 290, `an_empty_reserve_waits_then_is_over` 300, `a_reserve_that_ran_dry_before_more_frames_is_an_underrun` 311, `a_stream_resumed_after_it_was_over_gathers_a_reserve_again` 324, `a_lost_frame_is_silence_and_is_counted` 337, `a_long_hole_is_a_bounded_silence` 348, `a_late_or_repeated_frame_is_ignored` 360, `the_sequence_wraps` 371, `a_new_stream_replaces_the_old_one` 382, `a_frame_without_sound_stops_its_stream_only` 391, `a_stream_stopped_here_stays_silent_until_a_new_one` 404, `a_stream_that_was_on_its_way_at_a_local_stop_stays_silent` 414, `a_stop_of_the_phone_holds_no_other_stream` 427, `a_closed_reserve_takes_nothing_until_the_link_is_gone` 435, `it_tells_whether_something_waits` 448, `a_replay_is_heard_right_after_a_cut` 458, `a_cut_link_leaves_nothing_and_any_stream_may_follow` 469, `a_full_reserve_drops_what_arrives` 479, `a_frame_of_another_length_is_ignored` 492.

### `model/src/badge/memory.rs` → STO-011 à 013

Fonctions : `cut` 45, `encode` 79, `decode` 102.

Tests : `everything_comes_back` 147, `a_new_badge_beeps` 154, `a_damaged_record_is_not_read` 159, `a_long_title_is_cut_between_characters` 172, `the_largest_record_fits_with_ten_titles` 180, `a_record_without_a_phone_nor_a_beep_comes_back` 195.

### `model/src/badge/rest.rs` → BLE-012, 032

Fonctions : `mode` 15, `is_slow` 24, `observe` 36, `deadline_ms` 46.

Tests : `a_paired_badge_rests_lightly` 57, `ten_minutes_without_a_link_sleep_deeply` 63, `a_link_back_restarts_the_count` 69, `an_unpaired_badge_sleeps_deeply` 81, `a_link_off_the_slow_interval_is_asked_again` 87.

### `src/bin/main/net.rs` → NET-001 à 046, 094, 118, STO-020 à 022

Fonctions : `keep` 130, `erase_phone` 137, `request` 184, `work` 222, `prepare_sleep` 228, `set_quiet` 242, `on` 262, `off` 269, `cancel` 275, `saved` 280, `status` 295, `available` 300, `take_scan` 306, `start` 321.

### `src/bin/main/ota.rs` → NET-086 à 117

Fonctions : `status` 132, `awaiting_verdict` 142, `boot_info` 147, `is_rejected` 153, `keep_watchdog` 159, `guard_sleep` 195, `disarm_watchdog` 206, `read_boot` 213, `confirm` 298, `check` 338, `install` 371.

### `src/bin/main/ble.rs` → BLE-001 à 038, 066 à 069

Fonctions : `next_voice` 123, `stop_voice` 141, `release_voice` 148, `voice_pending` 153, `voice_counters` 158, `install` 182, `session` 187, `linked` 198, `came_up` 203, `flush` 208, `close` 223, `forget` 232, `start` 299.

### `src/bin/main/https.rs` → NET-066 à 074

Fonctions : `new` 29, `get` 88.

### `src/bin/main/https_time.rs` → NET-078 à 085

Fonctions : `set_clock` 52, `now_unix` 57, `fetch_unix` 79.

### `src/bin/main/http.rs` → NET-075 à 077, 099

Fonctions : `head_end` 23, `status` 29, `header` 45, `content_length` 59, `is_chunked` 64, `dechunk` 74, `asset_location` 162.

Tests : `head_end_finds_the_blank_line` 207, `status_line_is_not_a_header` 216, `status_and_headers` 224, `status_needs_a_three_digit_code` 233, `header_matches_whole_names_at_line_start` 242, `content_length_and_chunked` 256, `chunked_body` 273, `location_host_checked` 296, `location_path_is_plain` 318.

### `src/bin/main/store.rs` → NET-110, STO-013, 023, 025

Fonctions : `new` 42, `load` 70, `save` 76, `forget` 84, `load_memory` 92, `save_memory` 100, `erase_phone` 108, `updater` 116, `booted_slot` 122, `read_app_head` 135.

### `src/bin/main/records.rs` → STO-001 à 019, 024

Fonctions : `new` 33, `bytes` 37, `open` 45, `load_wifi` 57, `save_wifi` 65, `forget_wifi` 76, `load_memory` 81, `save_memory` 89, `erase_phone` 102.

### `src/bin/main/rest.rs` → BLE-033 ; le reste relève de l’écran et de l’alimentation

Fonctions : `enter` 25, `resume` 46, `sleep_out` 53, `display_on` 59, `wait` 67, `leave_for_deep_sleep` 80.

### `src/bin/main/times.rs` → NET-125

Fonctions : `mark` 39, `sample_heap` 50, `memory` 56, `report` 64.

### `host-tests/records/src/lib.rs` → STO-008, 016 à 019

Tests : `a_blank_partition_reads_as_nothing` 96, `the_records_come_back` 101, `a_wifi_record_of_the_demo_is_read_and_its_volume_ignored` 111, `a_forgotten_network_is_gone` 135, `forgetting_the_phone_leaves_no_trace_of_it` 147, `a_cut_save_gives_the_old_or_the_new_memory` 166, `a_cut_erase_never_brings_back_an_older_phone` 199.

