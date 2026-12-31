# Lettres

Glyphes tels que `slint-build` les embarque dans la scène compilée (`EmbedForSoftwareRenderer`, `model/build.rs`), extraits une fois dans `../scene/lettres.bin`. Toutes les tailles et graisses que `ui/badge.slint` emploie y sont. `●` est absent (UI-013).

## `lettres.bin` (petit-boutiste)

| Champ | Type |
|---|---|
| magie `"LTTR"` | 4 octets |
| version = 1 | u16 |
| nombre de caractères `n` | u16 |
| points de code, croissants | n × u32 |
| nombre de styles | u16 |
| par style (triés par taille puis graisse) : taille, graisse | u16, u16 |
| montante, descendante, hauteur (px) | i16 × 3 |
| par caractère, dans l'ordre des points de code : x, y | i16, i16 |
| largeur, hauteur du bitmap | u16, u16 |
| avance en 1/64 px | u16 |
| position du bitmap dans le bloc | u32 |
| longueur du bloc | u32 |
| bloc : bitmaps de couverture 8 bits, ligne par ligne, sans marge | octets |

`x` : de la plume au bord gauche du bitmap. `y` : de la ligne de base au bas du bitmap, vers le haut. Avance en pixels : `(avance64 + 32) / 64`. Placement et mélange : `../scene/MOTEUR.md`.

## `glyphes.jsonl`

Un cas par style : `out` donne montante, descendante, hauteur et, par caractère, `[c, x, y, largeur, hauteur, avance_px, fnv1a64(bitmap)]`.

## La puce et la page

La scène est compilée par le même `model/build.rs` pour la puce et pour la page. Contrôle fait à l'écriture du banc : les 1826 glyphes (métriques et bitmaps) du `badge.rs` compilé pour `xtensa-esp32s3-none-elf` sont identiques à ceux du `badge.rs` de l'hôte d'où vient `lettres.bin`.
