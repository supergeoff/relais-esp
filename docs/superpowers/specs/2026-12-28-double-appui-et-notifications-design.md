# Double appui sur PWR et notifications du téléphone

## Intention

L'utilisateur veut ouvrir le micro du badge par deux appuis courts sur PWR au lieu d'un. Il veut aussi recevoir sur son téléphone les notifications du serveur de conversation que le badge annonce, car la PWA ne les affiche pas correctement. Il a approuvé ce design le 28 décembre 2026.

## Double appui

Deux appuis à 500 ms d'intervalle au plus ouvrent le micro.

| Situation | Un appui | Deux appuis |
| --- | --- | --- |
| Badge endormi | Allume l'écran | Ouvre le micro |
| Accueil ou réponse affichée | Aucun effet | Ouvre le micro, en coupant la voix si elle parle |
| Alerte (question ou message) | Aucun effet | Ouvre le micro pour répondre |
| Micro ouvert | Ferme le micro et envoie la phrase | Sans objet |

- BOOT ne change pas. Un appui sur BOOT entre deux appuis sur PWR annule le premier.
- Deux appuis suivent les règles de l'ancien appui simple dans les autres cas : ils n'autorisent rien, et ils redisent quel côté mettre à jour.
- L'intervalle se mesure à l'heure des appuis, pas à celle où l'écran les traite.
- En veille profonde, l'appui qui réveille la carte compte comme le premier. Le micro ne s'ouvre donc plus avant l'écran. Le second appui peut se perdre pendant le démarrage, et il faut alors refaire le geste.

## Notifications du téléphone

- RELAIS notifie en même temps que le badge, qu'il soit relié ou non. Les règles restent celles des [alertes](2026-12-27-alertes-badge-design.md) : toujours pour une question ou une autorisation, et pour une réponse finie si elle est non lue ou a pris plus d'une minute.
- La notification porte le titre de la conversation, puis le début de la réponse, la question ou le nom de l'outil. La toucher ouvre la conversation dans le serveur de conversation.
- Elle disparaît quand la conversation est lue ou la demande traitée. L'écarter ne retire rien du badge.
- Le délai de 30 secondes avant la notification de repli est supprimé.
- RELAIS relit désormais les réponses finies même sans badge, ce qui marque l'utilisateur comme actif pendant 3 minutes et peut retenir une autre notification du serveur.

## Approches

| Sujet | Retenue | Écartée |
| --- | --- | --- |
| Double appui | Le reconnaître dans l'état du badge, qui sait si le micro est ouvert | Le reconnaître à la lecture du bouton : l'envoi par un seul appui attendrait 500 ms |
| Notifications | La connexion directe de RELAIS, déjà en place | Un service de notification tiers, qui ne signale pas les demandes bloquantes |

## Validation sur le matériel

- Badge au repos, puis en veille légère : un appui allume l'écran et deux ouvrent le micro.
- Badge en veille profonde : relever si le second appui est vu.
- Téléphone verrouillé et badge éteint : une question, une autorisation et une réponse finie notifient, et disparaissent une fois traitées ou lues dans la PWA.
