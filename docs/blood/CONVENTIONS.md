# Portage en Blood : conventions des porteurs

À lire avec `SPEC.md`. Ces règles permettent à plusieurs porteurs de travailler en parallèle sans se concerter.

## Contrat d'interface

Le squelette est l'API de l'original, traduite sans choix personnel :

- `model/src/badge/session.rs` devient `badge/session.blood`, espace de noms `badge.session`. `model/src/adpcm.rs` devient `badge/adpcm.blood`, `badge.adpcm`. Un fichier Rust de plus de 1 000 lignes peut être coupé en plusieurs fichiers du même espace de noms.
- Types, variantes, champs, constantes et fonctions gardent leur nom. Une méthode `Type::f` devient `Type.f`. `new` reste `new`.
- `Option`, `Result` et `Vec` : `Option`, `fails { Error }`, `Vec`. `&str` et `String` : `str`. `&[u8]` : `[u8]`. Les entiers gardent leur largeur ; `usize` devient `u64`.
- Les capacités fixes de `heapless` restent : une insertion refusée par l'original est refusée ici.
- L'arithmétique `wrapping_*` et `saturating_*` est reproduite, jamais supposée inutile.
- Un module qui dépend d'un autre pas encore porté se cale sur ce contrat, et porte le minimum dont il a besoin dans le fichier définitif, jamais dans une copie.

Le matériel et le système sont vus par des services Blood, déclarés dans le paquet qui les consomme et fournis par `chip` (vrai matériel), `sim` ou les tests (mémoire).

## Banc

Le banc d'équivalence avec la version Rust a servi au portage. Il est retiré depuis le 31 décembre 2026 et reste dans l'historique Git. Les phrases ci-dessous qui le citent décrivent le portage, pas les tests actuels (voir `README.md`).

## Code

- Commentaires, messages d'interface : langue de l'original. Un commentaire dit pourquoi, en une ligne.
- Aucun `TODO`, aucune fonction factice, aucun test affaibli ou sauté. Un raccourci à limite connue s'écrit `// shortcut: limite, quand le lever`.
- Tests unitaires dans `<fichier>_tests.blood` : les tests Rust du module sont tous portés.
- Le code destiné à la puce (tous les paquets sauf `sim`, `web`, `tool`, `bench`) se compile aussi pour `wasm32-unknown-unknown` : pas de fichier, de réseau ni d'horloge du système.
- Un porteur ne modifie que les fichiers de son module, plus la ligne d'enregistrement de son module dans `bench/main.blood`. Tout autre besoin est signalé dans son rapport.

## Outils

- Blood 0.0.28. Référence de la langue : `share/skill/` de la chaîne d'outils (`SKILL.md`, `references/language.md`, `references/traps.md`), `blood guide <sujet>`, `blood map --sig`.
- Boucle : `blood test -k <module>`. Fin : `blood check`, `blood lint`, `blood test`, banc du module.
