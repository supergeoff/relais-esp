# Badge vocal relié au serveur de conversation

> La spécification [Double appui et notifications](2026-12-28-double-appui-et-notifications-design.md) remplace l'ouverture du micro (deux appuis sur PWR).

## Intention

L'utilisateur veut parler à son serveur de conversation dehors, sans sortir son téléphone. Il appuie sur un badge, parle et entend la réponse dans ses écouteurs. L'échange se retrouve dans son compte du serveur de conversation, qu'il consulte ensuite par la PWA (l'application web installée) comme il le fait déjà.

Le badge est la carte ESP32-S3-Touch-AMOLED-1.75C de ce dépôt. Il n'a d'intérêt que s'il est nettement plus rapide que le téléphone : un geste, sans déverrouillage ni recherche d'application. C'est le critère de réussite du produit.

Ce document décrit le produit qui suit le POC, terminé le 22 décembre 2026. Le mainteneur a choisi de commencer par le simulateur web, relié à son vrai serveur de conversation.

## Objectifs

- Enchaîner plusieurs questions à l'oral avec le mode conversation (Realtime) déjà configuré dans le serveur de conversation.
- Écrire chaque échange dans une conversation du compte, avec le même résultat qu'un appel passé depuis la PWA.
- Relire les derniers messages et changer de conversation depuis le badge.
- Utiliser une application Android minimale, qui sert seulement de relais et d'écran de configuration.

## Hors périmètre

- L'application n'affiche ni conversation, ni historique, ni champ de saisie. La PWA garde ce rôle.
- La première version n'envoie aucune alerte spontanée et ne permet pas d'approuver une action sur le badge. Les deux ont été ajoutés le 27 décembre 2026, voir [les alertes](2026-12-27-alertes-badge-design.md).
- Le badge ne se connecte pas au serveur de conversation par lui-même en Wi-Fi.
- Il n'y a ni mot d'éveil ni écoute permanente.
- iOS n'est pas visé.

## Ce que le produit ne doit pas devenir

- Un second client de chat à maintenir.
- Un objet qui enregistre sans un appui volontaire du mainteneur.
- Un badge qui oblige à sortir le téléphone pour un usage courant.

## Approches

| Approche | Avantage | Inconvénient |
| --- | --- | --- |
| **Application neuve, limitée au relais (retenue par le mainteneur)** | Elle est petite, elle lui appartient et elle ne double pas la PWA. | La partie cliente de l'appel Realtime est à écrire et à suivre, car le serveur de conversation ne documente pas cet accès. |
| Version modifiée de Conduit | L'appel, la connexion au compte et l'historique existent déjà. | C'est un client de chat complet en Flutter, dont l'essentiel ne servirait pas. |
| Extension de l'application dictee | Le Bluetooth et le service Android existent. | Elle mélangerait deux usages, les enregistrements longs et la conversation. |
| Partage de connexion Wi-Fi | Aucune application n'est à écrire. | Il faut activer le partage à chaque usage, et les accès au compte seraient sur le badge. |

## Vue d'ensemble

| Élément | Rôle |
| --- | --- |
| Badge | Capter la voix, afficher l'état et les textes, recevoir les gestes. Il ne contient aucun accès au compte. |
| Application Android | Tenir la liaison avec le badge, garder la session du compte, mener l'appel Realtime et jouer la réponse. |
| Serveur de conversation | Transcrire, répondre avec le modèle et ses outils, produire la voix, garder les conversations. |

La voix part du badge en Bluetooth. La réponse audio est jouée par le téléphone, ou renvoyée en Bluetooth au badge qui la dit par son haut-parleur, selon le réglage de l'application. Le badge reçoit aussi le texte et les états.

## Usage

### Gestes

Le mainteneur a choisi le bouton PWR pour parler, car BOOT est trop petit. Un appui ouvre le micro, un second l'arrête et envoie la phrase. L'écran tactile sert à consulter et n'ouvre jamais le micro.

| Geste | Badge endormi | Badge éveillé, micro fermé | Micro ouvert | Réponse en cours |
| --- | --- | --- | --- | --- |
| Appui court sur PWR | Réveille et ouvre le micro | Ouvre le micro | Ferme le micro et envoie | Interrompt la réponse et ouvre le micro |
| Appui court sur BOOT | Réveille l'écran | Prépare une nouvelle conversation | Ferme le micro et jette la phrase | Coupe la voix, le texte continue de s'afficher |
| Toucher ou glissement | Réveille l'écran | Consulte, choisit une conversation | Sans effet | Consulte, sans interrompre |

Le mainteneur a demandé que BOOT serve aussi. PWR parle et envoie, BOOT annule ou repart de zéro :

- Une phrase jetée n'est ni soumise au modèle ni enregistrée dans la conversation. Le badge affiche « Phrase annulée ». L'application ferme l'appel et en ouvre un neuf à l'appui suivant, pour que la voix ne garde pas la phrase en mémoire.
- Pendant la réflexion, BOOT rend la réponse muette d'avance : elle sera seulement écrite. Le travail du modèle n'est pas arrêté. Un second appui sur BOOT, une fois la voix coupée, prépare une nouvelle conversation.
- La nouvelle conversation n'est créée que lorsqu'une phrase est comprise. Un appui accidentel ne perd donc rien, et l'ancienne conversation reste dans la liste.
- Depuis un écran consulté, BOOT revient à l'écran principal avec la nouvelle conversation. Il est sans effet pendant l'association et la confirmation d'oubli.

Au démarrage de la carte, BOOT maintenu sert toujours au flash. L'appui long sur PWR n'est pas utilisé, car le circuit d'alimentation peut s'en servir pour éteindre la carte. Branché en USB, le badge ne dort pas.

### Parler

1. L'utilisateur appuie sur PWR. Un bip très court indique qu'il peut parler, sans attendre l'écran. Deux autres bips marquent l'envoi de la phrase et son annulation. L'application choisit où les entendre.
2. Le badge garde la voix en mémoire tant que le téléphone n'est pas joint, puis envoie le retard et continue en direct. L'application ouvre l'appel pendant ce temps.
3. L'utilisateur appuie de nouveau sur PWR quand il a fini. Il peut faire des pauses avant cet appui : aucune réponse ne part avant.
4. Le badge affiche la phrase comprise, l'état, puis le texte de la réponse. Elle est dite sur la sortie choisie.
5. Pour enchaîner, il appuie de nouveau sur PWR. L'appel est resté ouvert, donc il n'y a pas de nouvelle connexion à attendre.
6. L'appel se ferme après une inactivité dont la durée initiale est de 20 secondes. Le badge se rendort 15 secondes après la fermeture ou le dernier geste.

Le compte d'inactivité s'arrête pendant que le modèle travaille ou que la réponse est dite. Il court pendant l'attente d'une approbation.

Si l'utilisateur oublie le second appui, le micro se ferme après 20 secondes sans parole. La phrase est envoyée si une parole a été comprise. Sinon, rien n'est envoyé, ce qui couvre aussi un appui accidentel dans une poche.

Pendant l'écoute, l'écran montre toujours clairement que le micro est ouvert.

### Texte de la réponse

Quand le modèle de la conversation répond, sa réponse écrite s'affiche, car elle est plus complète que la version dite. Quand la voix répond seule, par exemple à un bonjour, ses paroles s'affichent. Un texte long est coupé et finit par « Suite dans Open WebUI ».

### Sortie du son

L'application a deux réglages indépendants, l'un pour les bips et l'autre pour la réponse.

| Réglage | Choix | Comportement |
| --- | --- | --- |
| Bip | Aucun | Aucun des trois bips n'est joué. |
| Bip | Badge | Le haut-parleur du badge les joue. |
| Bip | Téléphone | L'appareil choisi les joue. |
| Réponse | Silence (par défaut) | La réponse est seulement écrite sur le badge. Un appui long sur le texte la fait dire par le téléphone, qui en garde le son en mémoire vive jusqu'à la suivante. |
| Réponse | Badge | La voix revient au badge, qui la dit par son haut-parleur. Elle est seulement écrite quand le badge ne peut pas la recevoir. |
| Réponse | Téléphone | L'appareil choisi la dit. |

L'appareil choisi est le téléphone ou des écouteurs. Quand il est absent, le son n'est pas joué ailleurs. Le choix de l'appareil a été demandé le 24 décembre 2026.

Le micro est toujours celui du badge, pour que les écouteurs restent dans leur mode d'écoute normal. Le badge ne fait jamais fonctionner son micro et son haut-parleur en même temps.

### Changer de conversation et relire

- Un glissement horizontal ouvre la liste : « Nouvelle conversation », puis les dix conversations modifiées le plus récemment.
- Un toucher sur une ligne la choisit. Si un appel est en cours, l'application le ferme et en ouvre un autre dans la conversation choisie.
- Un glissement vers le haut ouvre les six derniers messages de la conversation courante, en texte simple. Un message long est coupé de la même façon.
- Au réveil, le badge reprend la conversation courante si le dernier échange date de moins de dix minutes. Sinon, il en prépare une nouvelle, créée seulement quand une phrase est comprise. Une conversation choisie dans la liste reste courante jusqu'à dix minutes après son dernier échange, ou après son choix si rien n'a été dit.
- La liste reçue lors de la dernière liaison reste lisible sans téléphone, avec la mention « Hors ligne ».

Le glissement inverse, ou un glissement horizontal, ferme l'écran consulté et revient à la question ou à la réponse en cours. Si une réponse arrive pendant la consultation, l'écran affiche « Réponse prête » sans changer de page.

### Réglages du badge

Un glissement vers le bas ouvre les réglages : batterie, téléphone associé, Wi-Fi, mise à jour et « Oublier le téléphone ».

La page Wi-Fi liste les réseaux, saisit le mot de passe au clavier et permet d'oublier le réseau. Toucher le réseau enregistré le rejoint avec son mot de passe, et le clavier ne s'ouvre que si ce mot de passe est refusé. La page « Mise à jour » recherche une version, l'installe, montre la progression et permet de réessayer après un échec. Le Wi-Fi s'allume à l'ouverture de ces pages et se coupe quand on les quitte, avec la connexion en cours et les nouveaux essais. Une installation va jusqu'au bout.

### Approbations

Une question du modèle ou une autorisation d'outil arrive sur le badge sous forme d'alerte, que l'utilisateur traite sur place : il choisit une réponse au toucher ou la dit, ou bien il autorise ou refuse l'action après l'avoir lue en entier. PWR n'autorise rien. Pendant un appel, le badge affiche « À valider dans Open WebUI » jusqu'à l'arrivée de l'alerte. Le téléphone n'affiche une notification que si le badge n'est pas joint dans les 30 secondes. La demande reste en attente dans le serveur de conversation même si l'appel se ferme ou si l'alerte est ignorée.

Les règles, les écrans et les gestes sont décrits dans [les alertes du serveur de conversation sur le badge](2026-12-27-alertes-badge-design.md).

### Fin d'appel pendant une réponse

Fermer l'appel n'annule pas le travail en cours : la réponse se termine dans la conversation et se lit dans la PWA ou sur le badge. Une nouvelle demande dite pendant ce travail remplace la précédente, comme dans la page web. Les actions déjà faites par les outils ne sont pas annulées.

## Style : Stack UI

L'utilisateur demande que les écrans du badge et la page du simulateur respectent Stack UI, le design system commun de ses outils. L'application Android le suit aussi, comme dictee.

| Surface | Application |
| --- | --- |
| Badge | Thème sombre uniquement. Les couleurs, les tailles de texte et les rayons viennent des jetons du design system. |
| Page du simulateur | `tokens.css` et `components/bundle.css` chargés tels quels, thèmes clair, sombre et système. |
| Application Android | Même méthode que dictee : jetons repris en Kotlin et comparés par un test. |

- La police est Figtree, embarquée partout. Le badge n'embarque que les graisses et les tailles utilisées.
- L'interface est neutre. Une couleur vive signale seulement un état, avec un mot à côté. Le micro ouvert se voit donc par sa forme et son libellé, pas seulement par une couleur.
- Aucune animation décorative n'est ajoutée. Le niveau du micro bouge parce qu'il montre que le badge entend.
- L'écran affiche environ 266 pixels par pouce. Toutes les mesures de Stack UI y sont donc multipliées par 1,6 : l'écran équivaut à un disque de 291 unités, le texte courant de 15 fait 24 pixels et une zone à toucher de 48 en fait 77.
- Aucun texte ni bouton n'est coupé par le bord rond de l'écran.
- Une copie de `tokens.json` et des feuilles de style est gardée dans le dépôt, avec le commit d'origine. Les couleurs Slint sont produites à partir de cette copie, et un test échoue si elles s'en écartent.
- Un besoin propre à l'écran rond, absent de Stack UI, est décrit ici et n'invente aucune couleur.

## Application Android

L'application est écrite en Kotlin, comme dictee, dans un nouveau dépôt sous licence GPLv3. Cette licence permet de reprendre du code de Conduit. Le nom de l'application reste à choisir par l'utilisateur avant la création du dépôt.

L'utilisateur préfère des pages courtes à un long écran qui défile. L'accueil résume l'état et mène à une page par sujet, selon la maquette `docs/2026-12-24-relais-maquette.html` du dépôt de l'application :

| Page | Contenu |
| --- | --- |
| Badge | Associer, oublier, état de la liaison, batterie. |
| Compte | Adresse du serveur de conversation, connexion, déconnexion, nom du compte. |
| Conversation | Modèle utilisé pour une nouvelle conversation, sortie des bips et de la réponse, appareil, durée d'inactivité avant fermeture. |
| Diagnostic | Dernière erreur, essai de la liaison, essai d'un appel avec le micro du téléphone. |
| Aide | Réglages du téléphone : ceux que l'application vérifie, et ceux qu'elle ne peut qu'expliquer. Un réglage vérifié qui n'est plus bon s'affiche aussi sur l'accueil. |

Un service de premier plan garde le lien Bluetooth prêt quand le téléphone est verrouillé. Sa notification permanente indique l'état et permet de l'arrêter.

### Session du compte

L'appel Realtime demande une session de compte et refuse les clés d'API. Le serveur de conversation (version 0.14.2) prévoit une connexion pour les applications : l'application crée une demande (`/api/v1/auths/sessions/requests`), l'utilisateur l'approuve dans une page du serveur, puis l'application échange le code reçu contre une session renouvelable (`/api/v1/auths/sessions/exchange`).

La page s'ouvre dans le navigateur du téléphone, et non dans une page intégrée, pour que les clés d'accès (passkeys) fonctionnent. Le retour se fait sur une adresse locale écoutée par l'application. L'application garde la session chiffrée et ne voit jamais le mot de passe.

L'accès utilisé par un appel dure 15 minutes par défaut, et le serveur coupe l'appel à son expiration. L'application renouvelle donc l'accès et rouvre l'appel d'elle-même pendant une pause, avant cette limite. La conversation continue, avec une courte coupure.

Si la session n'est plus renouvelable, le badge affiche « Reconnecte-toi sur le téléphone » et une notification ouvre l'écran du compte.

### Appel Realtime

L'application joue le rôle tenu par la page web du serveur de conversation :

- Elle ouvre `/api/v1/audio/realtime` avec la session, le modèle et la conversation choisie.
- Elle envoie l'audio en PCM 16 bits mono à 24 kHz, après conversion du 16 kHz du badge.
- Elle fournit l'extrait de la conversation que la voix doit connaître.
- Quand la voix délègue une demande, elle la soumet au modèle de la conversation, suit la réponse, puis la rend à la voix.
- Elle attend le second appui sur PWR avant de demander une réponse. Le serveur de conversation peut découper la prise de parole en plusieurs morceaux à chaque pause : l'application les réunit en une seule demande et un seul message.
- Au second appui, elle ajoute un court silence pour que le service termine le dernier morceau.
- Elle gère l'interruption par PWR et indique quelle part de la réponse a été entendue.
- Elle enregistre les phrases et les réponses dans la conversation, avec les mêmes données que la page web.

La référence est `src/lib/utils/realtime.ts` du serveur de conversation. L'implémentation de Conduit (`bridge_call_engine.dart` et ses tests) sert de second exemple. Une conversation existante garde son modèle. Le modèle réglé dans l'application ne sert qu'aux nouvelles.

Comme cet accès n'est pas documenté, l'application affiche la dernière version du serveur de conversation validée et signale, sans bloquer, un serveur plus récent. Un test rejoue le protocole contre un faux serveur, et la page Diagnostic permet l'essai réel après chaque mise à jour.

## Badge

Le firmware du badge remplace celui de démonstration dans ce dépôt. Le POC reste accessible par une étiquette Git. Le nouveau firmware reprend les pilotes, la veille, la mise à jour à distance et la saisie du Wi-Fi. Le disque d'inclinaison, l'enregistreur, l'essai de coexistence, le réglage du volume et la caractéristique Bluetooth Volume disparaissent. Le simulateur web montre les mêmes écrans. Le Wi-Fi reste éteint pendant l'usage, ce qui rend de la mémoire interne au Bluetooth et à l'audio. Il ne s'allume que sur les pages Wi-Fi et mise à jour, et au premier démarrage d'une version installée à distance, pour l'autotest.

La capture audio est un flux continu. Un seul des deux micros sert. La voix est captée à 16 kHz et compressée en ADPCM à 4 bits, soit environ 8 Ko/s au lieu de 32. Un bloc perdu ne doit pas dégrader les suivants : chaque paquet porte donc son numéro et l'état du décodeur.

### Liaison Bluetooth

- Le badge s'annonce au réveil et le téléphone s'y connecte. Une seule liaison est acceptée.
- L'association demande un code à six chiffres affiché sur le badge. Le lien est ensuite chiffré, et un téléphone non associé ne peut rien lire ni envoyer.
- Le service Bluetooth porte la voix du badge vers le téléphone, les messages dans chaque sens, et la voix de la réponse vers le badge.
- La voix de la réponse passe par la caractéristique `6f1d0005-5b0e-4c55-9d0a-3f2b7c1e8a40`, écrite sans réponse et réservée au lien chiffré et authentifié. Une trame de 169 octets porte `flux: u32, seq: u16, predictor: i16, index: u8` (petit-boutiste), puis 160 octets d'ADPCM, soit 20 ms à 16 kHz. Une trame réduite à son en-tête de 9 octets arrête le flux. Un badge sans cette caractéristique ne reçoit que du texte.
- Les échanges portent un numéro de version. En cas d'écart, les deux côtés indiquent lequel mettre à jour.

### Veille

Le badge s'endort après 15 secondes, ou 2 minutes sur les pages Wi-Fi et mise à jour et tant qu'aucun téléphone n'est associé. Branché en USB, il reste éveillé. PWR ouvre le micro, BOOT et le toucher allument seulement l'écran.

Un badge associé dort en veille légère : l'écran est éteint, la liaison Bluetooth reste ouverte avec un intervalle de 500 ms, et une [alerte](2026-12-27-alertes-badge-design.md) le réveille. Un badge sans téléphone associé, ou sans liaison depuis 10 minutes, passe en veille profonde avec les trois mêmes réveils.

## Pannes

| Situation | Ce que voit l'utilisateur |
| --- | --- |
| Téléphone injoignable | « Téléphone introuvable » après 10 secondes. La phrase déjà dite est abandonnée et le badge le dit clairement. |
| Pas de réseau mobile | « Pas de réseau ». Rien n'est envoyé plus tard. |
| Bluetooth coupé pendant l'appel | « Liaison Bluetooth coupée ». L'application attend 10 secondes le retour du badge, puis ferme l'appel. Ce qui est déjà enregistré reste dans la conversation. |
| Appel refusé | « Service vocal indisponible ». Le serveur de conversation ne distingue pas un service occupé d'une panne. Le service n'accepte qu'un appel à la fois, donc l'application réessaie pendant quelques secondes, surtout après un changement de conversation. |
| Phrase non comprise | « Je n'ai pas compris ». Un appui sur PWR permet de recommencer. |
| Réponse du modèle en échec | La voix le dit, et le badge affiche « Échec ». |

Une phrase perdue n'est jamais rejouée plus tard, car elle pourrait déclencher une action hors de son contexte.

## Confidentialité

- L'audio reste en mémoire vive et n'est jamais écrit dans un fichier, ni sur le badge ni sur le téléphone.
- La liste et les derniers messages gardés par le badge restent en mémoire vive et disparaissent avec la veille profonde, sauf les titres de la liste, gardés en mémoire flash avec l'association, le nom du téléphone et le réglage du bip. « Oublier le téléphone » les efface, et garde le réseau Wi-Fi.
- Les journaux ne contiennent ni texte de conversation, ni session.
- Les dépôts sont publics : aucune adresse de serveur ni donnée personnelle n'y figure.

## Ordre de réalisation

Chaque étape a son propre plan. Une étape commence quand la précédente est validée.

### Étape 1 : simulateur

**Écrans.** Le badge complet tourne dans la page, avec un téléphone fictif. Des réglages de la page déclenchent chaque situation du tableau « Pannes ». Les écrans vivent dans un nouveau fichier Slint et dans `model/`, à côté de ceux de la démonstration. Le firmware actuel n'est pas modifié et continue de compiler.

**Vraies réponses.** Un petit programme en Kotlin, le relais, tourne sur le Mac à la place du téléphone. La page lui envoie la voix du micro du Mac et reçoit les textes et les états. Le relais mène l'appel avec le serveur de conversation et joue la réponse sur le Mac.

```text
Étape 1 :  page du badge -> relais sur le Mac       -> serveur de conversation
Ensuite :  vrai badge    -> même relais sur Android -> serveur de conversation
```

- La logique du relais est un module Kotlin sans dépendance à Android. L'application le reprend tel quel. Il est créé dans le futur dépôt de l'application, d'abord local.
- La page et le relais échangent les mêmes messages que le badge et le téléphone. Seul le transport change.
- Le relais écoute uniquement sur l'adresse locale du Mac et refuse toute page autre que le simulateur, pour qu'un site ouvert dans le navigateur ne puisse pas s'en servir.
- L'adresse du serveur de conversation et la session restent dans un fichier du Mac lisible par l'utilisateur seul, hors des dépôts.
- La page permet toujours de choisir entre le téléphone fictif et le relais.

| Preuve | Si elle échoue |
| --- | --- |
| Le relais se connecte au compte et renouvelle la session. | Essayer le formulaire par courriel. |
| Un appel se déroule dans une conversation existante et s'affiche correctement dans la PWA. | Revoir le choix de Conduit avec l'utilisateur. |
| Une question coupée par une pause donne une seule réponse. | Garder la voix jusqu'au second appui, puis l'envoyer d'un bloc. |

### Étape 2 : essai jetable avec la carte

Cet essai précède la construction de l'application, car il porte le plus gros risque. Son code n'est pas conservé.

| Preuve | Méthode | Si elle échoue |
| --- | --- | --- |
| Le téléphone verrouillé rejoint le badge au réveil. | Réveils répétés, téléphone en poche, avec mesure du délai. | Garder le badge en veille légère avec une liaison ouverte, et mesurer son autonomie. |
| Le Bluetooth transporte la voix en direct. | Une minute de voix compressée, avec mesure du débit et des pertes. | Passer au codec Opus, plus lourd mais plus compact. |
| L'autonomie est acceptable. | Reportée au produit terminé : suivi du pourcentage de batterie en usage normal, sans multimètre. | Raccourcir le temps pendant lequel l'appel et le badge restent actifs après une réponse. |

Le mainteneur juge les délais et l'autonomie mesurés. Aucun seuil n'est fixé avant la mesure.

### Étape 3 : application Android

Elle ajoute au relais le Bluetooth, la connexion au compte, l'écran de configuration et le service en arrière-plan. La page Diagnostic permet de la valider avec le micro du téléphone. La liaison avec le vrai badge se valide au début de l'étape 4, car le firmware d'essai ne connaît pas le format définitif.

### Étape 4 : firmware du badge

Le firmware reprend les écrans du simulateur, puis ajoute la liaison et la voix. Il remplace alors la démonstration.

### Réglage de la fluidité

Le premier son de la réponse arrive aujourd'hui environ 2,8 secondes après la fin de la phrase, d'après la mesure du service vocal. Le modèle prend la plus grande part de ce délai. Le choix d'un modèle plus rapide pour la voix se fait dans le service vocal, en dehors de ce projet.

## Laissé au constructeur

- La forme des paquets Bluetooth et leurs identifiants.
- La bibliothèque réseau et l'organisation interne de l'application.
- Le découpage du code des écrans. Leur dessin est tenu à jour dans [`design/board-esp.bleed`](../../../design/board-esp.bleed).
- La méthode de réveil de l'application par Android, à choisir pendant l'essai.

## Validation

À l'étape 1, l'utilisateur pose deux questions dans le simulateur, change de conversation et retrouve les échanges dans la PWA. Le produit complet est validé ainsi :

- Depuis un téléphone verrouillé en poche, l'utilisateur appuie sur PWR, pose une question, appuie de nouveau, entend la réponse dans ses écouteurs et enchaîne avec une seconde question.
- La conversation apparaît dans la PWA avec les deux questions et leurs réponses.
- Il choisit une autre conversation sur le badge, et la question suivante s'y ajoute.
- Il fait une pause de quelques secondes au milieu d'une question, et une seule réponse arrive, après le second appui.
- Il interrompt une réponse par PWR et pose aussitôt une autre question.
- Un toucher réveille le badge sans ouvrir le micro.
- Une conversation de plus de 15 minutes continue après la reconnexion automatique.
- Sans écouteurs, le téléphone ne parle pas avec le réglage par défaut.
- Chaque situation du tableau « Pannes » affiche le message prévu.
