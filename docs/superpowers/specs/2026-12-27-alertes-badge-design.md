# Alertes du serveur de conversation sur le badge

> La spécification [Double appui et notifications](2026-12-28-double-appui-et-notifications-design.md) remplace l'ouverture du micro (deux appuis sur PWR) et la notification du téléphone.

## Intention

L'utilisateur veut savoir, sans sortir son téléphone, qu'une conversation du serveur de conversation attend quelque chose de lui ou vient de recevoir une réponse, et y réagir depuis le badge. L'alerte ouvre la vraie conversation : le badge, l'application RELAIS et le serveur de conversation montrent le même état, et aucun texte brut de notification n'est repris.

Ce document complète la [spécification du badge vocal](2026-12-22-badge-vocal-design.md). Il lève son exclusion des alertes spontanées et des approbations sur le badge, et remplace sa section « Approbations » ainsi que la veille profonde pour un badge associé.

## Objectifs

- Alerter pour une question du modèle (`ask_user`), une autorisation d'outil et une réponse finie.
- Répondre à une question par un choix tactile ou à la voix.
- Autoriser ou refuser une action par deux boutons, après avoir affiché l'action et son contenu.
- Répondre à la voix à un nouveau message, dans sa conversation.
- Recevoir l'alerte même quand le badge est endormi.

## Hors périmètre

- Les confirmations affichées par un plugin (`__event_call__`), que le serveur de conversation n'envoie qu'à l'onglet d'origine.
- Les messages des canaux, les alertes d'agenda et les automatisations.
- Les conversations temporaires, internes ou de sous-agents.
- L'autorisation à la voix.
- Une alerte quand le téléphone est hors de portée du badge ou sans réseau : elle arrive au retour de la liaison.

## Ce que la fonction ne doit pas devenir

- Un doublon de ce que l'utilisateur vient de lire dans la PWA.
- Un objet qui ouvre son micro tout seul : seul PWR l'ouvre.
- Un badge à recharger plusieurs fois par jour.

## Approches

| Approche | Avantage | Inconvénient |
| --- | --- | --- |
| **Connexion directe de RELAIS au serveur de conversation (retenue)** | Elle signale les blocages et les réponses finies, sans rien ajouter au serveur. | Le téléphone garde une connexion de plus, dont la consommation est à mesurer. |
| Service de notification tiers comme simple réveil | Les réponses finies peuvent déjà y être publiées. | Le serveur de conversation n'émet aucune notification pour un blocage : il faudrait un module sur le serveur. |
| Interrogation à intervalle régulier | Elle est simple. | Android la suspend quand le téléphone est verrouillé. |

La PWA ne convient pas pour recevoir ces alertes : c'est la page qui crée la notification, et sans service worker rien n'arrive quand Android suspend la page. La connexion directe ne dépend d'aucune page ouverte, et RELAIS rattrape les blocages et les alertes manqués pendant une coupure.

## Fonctionnement

### Ce que voit l'utilisateur

Les écrans sont dessinés dans [`design/board-esp.bleed`](../../../design/board-esp.bleed), page « 4 · Alertes ».

| Situation | Badge | Gestes |
| --- | --- | --- |
| Question | Bip et alerte, puis la question et ses choix | Toucher pour ouvrir et choisir, PWR pour répondre à la voix, BOOT pour ignorer |
| Autorisation | Bip et alerte, puis l'action et son contenu | Toucher pour ouvrir, puis « Refuser » ou « Autoriser », BOOT pour ignorer |
| Réponse finie | Bip et début du message | Toucher pour ouvrir la conversation, PWR pour y répondre, BOOT pour ignorer |
| Demandes en attente | L'accueil en donne le nombre, et elles sont en tête de la liste | Toucher pour les reprendre |

- Ignorer une alerte ferme l'écran. La demande reste en attente dans le serveur de conversation et dans la liste du badge.
- Une demande traitée ailleurs disparaît du badge. Si l'utilisateur répond au même moment, le badge affiche « Déjà traité ».
- Une alerte n'interrompt jamais une prise de parole ni une réponse dite. Elle attend la fin de l'échange.
- PWR n'autorise rien sur l'écran d'une autorisation : il y est sans effet.
- Une même demande ne sonne qu'une fois. Plusieurs alertes arrivées ensemble donnent un seul bip et la plus récente, blocages d'abord.
- L'alerte suit le réglage existant du bip. Le mode « Ne pas déranger » du téléphone la rend silencieuse.

### Quand alerter

- **Blocage** : toujours, même si l'utilisateur est actif dans le serveur de conversation.
- **Réponse finie** : si elle n'est pas lue, ou si le modèle a travaillé plus d'une minute (règle choisie par l'utilisateur le 27 décembre 2026). RELAIS attend 10 secondes, puis relit la conversation et la liste des conversations. La réponse est lue si le `last_read_at` donné par la liste (la conversation seule ne le porte pas) est au moins égal à la date de modification de la conversation. Une réponse demandée depuis le badge n'alerte pas pendant l'appel qui l'a demandée.

Le critère « lue » remplace « actif dans le serveur de conversation », pour deux raisons : toute lecture HTTP faite par RELAIS marque l'utilisateur comme actif, et une page ouverte envoie son signal d'activité même masquée.

Ce critère a lui aussi un défaut. Une conversation restée ouverte marque la réponse comme lue dès sa fin, même si personne n'est devant l'écran. La règle de la minute couvre ce cas : l'utilisateur lance un long travail, puis s'éloigne. En contrepartie, une longue réponse lue sur place alerte aussi.

### RELAIS et le serveur de conversation

1. RELAIS ouvre une connexion socket.io avec la session du compte dès que l'application a un badge associé et un compte connecté.
2. L'événement `events` signale un blocage (`chat:active` avec `pending_approval`) ou une fin de réponse (`chat:list` après la fin, `chat:completion` avec `done`, `chat:message:error`). Il sert de signal, et le contenu est toujours relu par HTTP. Les événements marqués `internal` sont ignorés. Une demande traitée ailleurs, ou la demande suivante d'un même message, n'est annoncée que par un `chat:completion` avec `output` et sans `done`. RELAIS relit donc aussi la conversation sur cet événement, mais seulement quand il y connaît une demande en attente.
3. À chaque connexion et reconnexion, RELAIS rattrape ce qui a manqué : `GET /api/v1/activity/waiting` pour les blocages, et la liste des conversations récentes pour les réponses finies depuis le dernier événement vu. Au tout premier démarrage, les anciennes réponses n'alertent pas.
4. RELAIS répond par `POST /api/v1/chats/{chat}/messages/{message}/resolve` avec `approve`, `reject` ou `answer`. Le serveur reprend seul la génération. Pour un agent de machine, la réponse est mise en file et c'est l'agent, encore en marche, qui la prend. Un code 409 signifie que la demande est déjà traitée.

**Maintien de la session.** Le serveur retire une session silencieuse après 120 secondes. L'événement `heartbeat` l'entretient, mais marque l'utilisateur comme actif en permanence, ce qui couperait ses autres notifications. RELAIS s'appuie donc sur les pings du serveur, qui le réveillent toutes les 25 secondes : au premier ping reçu plus de 60 secondes après la dernière annonce, soit toutes les 75 secondes, il renvoie `user-join` avec le jeton courant. La session est ainsi entretenue sans ce marquage, et le serveur reçoit aussi le jeton renouvelé.

**Limite connue.** Une relecture HTTP marque l'utilisateur comme actif pendant 3 minutes. Une autre réponse finie dans ce délai peut ne pas être notifiée par le serveur, mais elle arrive sur le badge.

### Autorisation affichée

Le serveur de conversation fournit le nom de l'outil et ses arguments, sans résumé lisible. Le badge affiche ce nom, puis chaque argument sous la forme « nom : valeur ». « Autoriser » ne s'active qu'une fois tout le texte affiché, au besoin après défilement. « Refuser » est toujours actif.

### Réponse à la voix

- **À une question** : la phrase est transcrite par l'appel Realtime sans demander de réponse à la voix, puis envoyée comme réponse libre à la question affichée. Si la question n'accepte pas de réponse libre, la phrase doit correspondre à un choix ; sinon le badge affiche « Choisis une réponse ».
- **À un message** : c'est l'échange actuel, dans la conversation de l'alerte.

Une demande peut contenir jusqu'à trois questions. Le badge les pose l'une après l'autre et RELAIS envoie les réponses ensemble.

### Liaison entre RELAIS et le badge

De nouveaux messages portent l'alerte, son retrait, le nombre de demandes en attente, le choix et la décision. Chaque demande a son identifiant, indépendant du numéro de prise de parole. Un ancien badge ignore les types inconnus, donc la version du protocole ne change pas. Les textes suivent les limites actuelles. Une autorisation dont le contenu est coupé le signale, et ne propose que « Refuser » : l'utilisateur n'autorise jamais ce qu'il n'a pas pu lire.

Une réussite qui arrive après la fin de l'attente du badge est tout de même affichée, alors qu'un échec tardif est ignoré.

Quand le téléphone envoie la liste entière des demandes en attente, le badge retire les alertes qui n'y figurent plus, après la fin d'une réponse en cours.

### Badge joignable

Un badge associé passe en veille légère, écran éteint et Bluetooth ouvert, au lieu de la veille profonde. L'intervalle de liaison s'allonge au repos et redevient court pendant un échange. Un badge sans téléphone associé, ou qui n'a plus de liaison depuis 10 minutes, garde la veille profonde et ses trois réveils.

Si le badge n'est pas joint dans les 30 secondes, le téléphone affiche une notification pour un blocage, comme il le fait déjà. Il n'en affiche pas pour une réponse finie, que les notifications du serveur couvrent. Tant que le badge n'est pas joint, RELAIS ne relit pas les réponses finies, pour ne pas marquer l'utilisateur comme actif et faire taire les notifications du serveur. Il les relit au retour du badge.

## Pannes

| Situation | Comportement |
| --- | --- |
| Connexion au serveur coupée | Nouvel essai à délai croissant et au retour du réseau, puis rattrapage. |
| Session expirée | « Reconnecte-toi sur le téléphone », comme aujourd'hui. |
| Réponse impossible à envoyer | Le badge affiche « Pas de réseau » et garde la demande. Rien n'est envoyé plus tard, car une autorisation ne doit pas partir hors de son contexte. |
| Phrase non comprise | « Je n'ai pas compris », et la question reste affichée. |

## Contraintes

- Les journaux ne contiennent ni texte de conversation, ni action, ni session. Les demandes restent en mémoire vive sur le badge et le téléphone.
- Le changement des échanges Bluetooth se fait dans les deux dépôts, avec un commit dans chacun.
- La version du serveur de conversation validée par RELAIS passe à 0.14.3 après l'essai réel.

## Ordre de réalisation

| Étape | Contenu | Critère de passage |
| --- | --- | --- |
| 1. Essai du serveur | Relais sur le Mac : connexion, blocage, réponse finie, `resolve`, maintien pendant 10 minutes, puis les mêmes essais avec un agent de machine | Chaque signal arrive, et la session reste ouverte sans marquer l'utilisateur actif. |
| 2. Essai jetable de la carte | Veille légère avec Bluetooth ouvert, puis baisse du pourcentage de batterie sur quelques heures | La liaison tient et un message allume l'écran. Le mainteneur juge l'autonomie. |
| 3. Simulateur | Écrans, messages et injection d'alertes dans le téléphone fictif, puis essai avec le relais du Mac | Les parcours des écrans d'alerte fonctionnent avec le vrai serveur de conversation. |
| 4. Application Android | Connexion permanente, rattrapage, notification de repli | Une alerte arrive avec le téléphone verrouillé. |
| 5. Firmware | Écrans, bip et veille retenue à l'étape 2 | La validation ci-dessous. |

L'étape 2 est réussie si le badge tient au moins une journée, au vu de la baisse mesurée. Sinon, le travail s'arrête avant l'étape 3 et le mainteneur décide de la suite. Le repli proposé est un réveil à intervalle régulier, avec une alerte retardée d'autant. Si un agent de machine n'annonce pas ses demandes à l'étape 1, RELAIS relit `/activity/waiting` pendant que le lien avec le badge est ouvert, à un intervalle fixé après cet essai.

La phase 16 avait écarté la veille légère, en partie faute de mémoire interne. L'étape 2 mesure donc aussi la mémoire libre.

Chaque flash de la carte demande l'accord du mainteneur.

## Validation

- Badge endormi et téléphone verrouillé, une question posée par le modèle allume l'écran. L'utilisateur choisit une réponse et le modèle reprend.
- Il répond à une autre question à la voix.
- Il refuse une action, puis en autorise une autre.
- Une réponse finie et non lue alerte ; une réponse lue dans la PWA n'alerte pas.
- Une demande traitée dans la PWA disparaît du badge.
- Un blocage survenu téléphone hors réseau alerte au retour du réseau.

## Laissé au constructeur

- La bibliothèque socket.io ou un client réduit au-dessus d'OkHttp, déjà présent.
- La forme des nouveaux messages, le son de l'alerte et les intervalles Bluetooth.
- Le découpage du code.
