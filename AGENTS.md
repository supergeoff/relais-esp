# Sources du projet

- Ce dépôt porte le code, le plan dans `docs/plan.md` et les spécifications de phases dans `docs/phases/`. Une phase validée sur la carte est fusionnée dans `main`. Ne pas créer de fichier d'état dans le dépôt.
- `.local/`, ignoré par Git, garde les mesures, firmwares de test et sauvegardes de la carte, qui ne sont jamais publiés.
- L'application Android du badge, l'application relais, vit dans un dépôt à part. Un changement des échanges Bluetooth se fait des deux côtés à la fois, avec un commit dans chacun.

## Règle des tests

- Pendant le développement : `blood test <fichier ou paquet>` sur ce qui change, puis `blood test --skip-tag verify` pour toute la suite rapide.
- Tout test qui utilise le paquet `verify` porte `@tag("verify")`. Il se joue pendant le développement, quand on touche au code qu'il protège : `blood test --tag verify --timeout 180 <fichier ou paquet>`.
- Avant la production, un seul rejeu automatique : le tag `v*` que pousse `blood run tool.main -- release` lance le workflow `release`, qui joue les tests rapides, compile et publie. Un échec arrête la publication.
- Un essai à la main (vrai matériel, vrais modèles, navigateur, Android simulé) reste facultatif : il ne fait pas partie des tests.
- Sur une pull request, seul le contrôle de sécurité `securite` tourne (https://github.com/supergeoff/ci). Aucun test n'y est rejoué, ni ailleurs.
