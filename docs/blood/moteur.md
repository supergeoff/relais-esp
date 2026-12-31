# Moteur de rendu et de toucher à reproduire

Référence : Slint 1.19.1 (`i-slint-renderer-software`, `i-slint-core`), 466 × 466, RGB565, rotation nulle. `ui/badge.slint` n'emploie que des rectangles de couleur unie (coins arrondis, bordures), des glyphes en couverture 8 bits et des découpes rectangulaires. **Ni dégradé, ni image, ni ombre, ni opacité de groupe, ni découpe arrondie, ni rotation, ni glyphe mis à l'échelle** : l'enregistreur refuse de produire un cas s'il en rencontre un. La « transparence » n'existe que dans l'alpha d'une couleur.

Preuve : `recorder-ui` redessine chaque capture et chaque état depuis la liste d'affichage et `lettres.bin` seuls, avec les règles ci-dessous (`recorder-ui/src/engine.rs`), et exige zéro pixel différent de Slint. `dessin/*.jsonl` donne ces listes (entrée → image) : c'est le test du moteur sans la scène.

## Liste d'affichage

`{"fond": "#rrggbbaa", "ops": [...]}`, dans l'ordre de dessin.

- `["r", x, y, w, h, tl, tr, br, bl, bordure, "#couleur", "#couleur_bordure", cx, cy, cw, ch]` : géométrie flottante à l'écran, rayons, épaisseur de bordure, découpe entière.
- `["g", taille, graisse, "c", x, y, "#couleur", cx, cy, cw, ch]` : coin haut gauche du bitmap, en pixels entiers. Des bitmaps identiques (même dessin, mêmes dimensions) sont nommés par le premier style et le premier caractère qui les portent.

Les couleurs sont données non prémultipliées.

## Mélange

Toutes les opérations sont entières.

- Opaque vers 565, par troncature : `(r>>3)<<11 | (g>>2)<<5 | b>>3`. Le fond est rempli ainsi.
- Prémultiplication : `c' = c*a/255` (tronqué).
- Mélange d'un pixel prémultiplié `(r,g,b,a)` sur le 565 `p`, en `u32` modulo 2³² :
  ```
  k = (255 - a + 4) >> 3
  e = (p & 0xF81F) | ((p & 0x07E0) << 16)
  c = (r<<13 | g<<24 | b<<2) & 0xFC1F03E0
  s = e*k + c
  p = ((s>>21) & 0x07E0) | ((s>>5) & 0xF81F)
  ```
- Remplissage : alpha 255 → valeur opaque ; alpha 0 → rien ; sinon mélange.
- Pixel de glyphe : `couverture = donnée * alpha_couleur / 255` ; 0 → rien ; 255 → couleur opaque ; sinon mélange de la couleur prémultipliée par `couverture`.

## Rectangles

`arrondi(v) = floor(v + 0.5)`.

- Découpe en flottant : `[max(x, cx), max(y, cy), min(x+w, cx+cw), min(y+h, cy+ch)]` ; vide → rien.
- Épaisseur de bordure : 0 si l'alpha de bordure est 0, sinon tronquée. Les rayons sont tronqués.
- Bordure semi-transparente : précomposée une fois sur la couleur de fond du rectangle (prémultipliées) : `canal = fond*(255-ab)/255 + bordure` ; `alpha = af + ab - af*ab/255`.
- Sans rayon : extérieur = `arrondi` des deux coins de la géométrie **non découpée**, intérieur = extérieur rétréci de la bordure ; on remplit l'intérieur puis les quatre bandes (haut, bas, gauche, droite), chacune intersectée avec la découpe.
- Avec rayon : la zone est `arrondi` de la géométrie **découpée** ; les pixels retranchés de chaque côté sont `trunc(bord découpé - bord + 0.00001)`. Chaque ligne est tracée par le code ci-dessous (longueurs en 1/16 de pixel, `blend` = mélange ci-dessus, `put` = remplissage).

```rust
struct Shape {
    radius: [i32; 4],
    /// Pixels of the shape cut away on each side.
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
    border: i32,
    border_color: Pre,
    color: Pre,
}

/// Lengths in 1/16 pixel.
const ONE: i32 = 16;

/// The integer square root, rounded to the nearest.
fn sqrt(v: i32) -> i32 {
    let root = (v as u32).isqrt() as i32;
    if v - root * root > root { root + 1 } else { root }
}

/// A corner arc on one pixel line, as its tangent.
#[derive(Clone, Copy)]
struct Edge {
    center: i32,
    normal: i32,
    first: i32,
    end: i32,
}

impl Edge {
    fn tangent(center: i32, normal: i32, half_width: i32) -> Edge {
        let first = ((center - ONE / 2 - half_width) >> 4) + 1;
        let end = (center - ONE / 2 + half_width + ONE - 1) >> 4;
        Edge {
            center,
            normal,
            first: first.max(0),
            end: end.max(0),
        }
    }

    fn vertical(x: i32) -> Edge {
        Edge::tangent(x, 8192, ONE / 2)
    }

    fn arc(r: i32, circle: i32, y: i32) -> Edge {
        let center_y = y - ONE / 2;
        if center_y >= circle {
            return Edge::vertical(r);
        }
        let x = sqrt(circle * circle - center_y * center_y);
        Edge::tangent(r - x, x * 8192 / circle, ONE / 2 * circle / x)
    }

    /// Coverage of the pixel `x`, counted from the corner's vertical edge.
    fn coverage(&self, x: i32) -> i32 {
        let distance = x * ONE + ONE / 2 - self.center;
        (128 + ((distance * self.normal) >> 9)).clamp(0, 255)
    }
}

/// The color between two premultiplied colors: `a` is 0 for `from`, 255 for `to`.
fn between(a: i32, from: Pre, to: Pre) -> Pre {
    let (a, b) = (a as u32, 255 - a as u32);
    let m = a * u32::from(to[3]) + b * u32::from(from[3]);
    if m == 0 {
        return [0; 4];
    }
    let mix = |i: usize| ((b * u32::from(from[i]) + a * u32::from(to[i])) / 255) as u8;
    [mix(0), mix(1), mix(2), (m / 255) as u8]
}

/// `line` of `height`, both of the clipped shape, whose pixels `buffer` holds.
fn rounded_line(buffer: &mut [u16], line: i32, height: i32, s: &Shape) {
    let width = buffer.len() as i32;
    let y1 = line + s.top;
    let y2 = height - line + s.bottom - 1;
    let [tl, tr, br, bl] = s.radius;
    let pick = |top: i32, bottom: i32| {
        if y1 < top {
            (top, y1)
        } else if y2 < bottom {
            (bottom, y2)
        } else {
            (0, 0)
        }
    };
    let (left, right) = (pick(tl, bl), pick(tr, br));
    let border = s.border * ONE;
    // Coordinates of the whole shape from here; `end` is its right edge.
    let end = s.left + width + s.right;
    let corner = |(r, y): (i32, i32)| {
        if r == 0 {
            return (Edge::vertical(0), Edge::vertical(border));
        }
        let r = r * ONE;
        let y = r - y * ONE;
        let outer = Edge::arc(r, r, y);
        if border == 0 {
            (outer, outer)
        } else {
            (outer, Edge::arc(r, (r - border).max(0), y))
        }
    };
    let (outer_left, inner_left) = corner(left);
    let (outer_right, inner_right) = corner(right);
    let edge_color = if border == 0 { s.color } else { s.border_color };
    let soften = |coverage: i32| edge_color.map(|c| (u32::from(c) * coverage as u32 / 255) as u8);
    let range = |buffer: &mut [u16], from: i32, to: i32, color: Pre| {
        let from = (from - s.left).clamp(0, width);
        let to = (to - s.left).clamp(0, width);
        for x in from..to {
            put(&mut buffer[x as usize], color);
        }
    };
    // Pixels of a left edge, and of a right edge mirrored.
    let left_of = |e: &Edge| (e.first, e.end);
    let right_of = |e: &Edge| ((end - e.end).max(0), (end - e.first).max(0));
    let visible = |x: i32| x >= s.left && x < s.left + width;

    for x in outer_left.first..outer_left.end {
        if visible(x) {
            blend(&mut buffer[(x - s.left) as usize], soften(outer_left.coverage(x)));
        }
    }
    let outer_end = outer_left.end;
    let outer_start = right_of(&outer_right).0;
    if y1.min(y2) < s.border {
        range(buffer, outer_end, outer_start, s.border_color);
    } else {
        let lp = left_of(&inner_left);
        let rp = right_of(&inner_right);
        if lp.1 <= rp.0 {
            if border > 0 {
                range(buffer, outer_end, lp.0, s.border_color);
                for x in lp.0..lp.1 {
                    if visible(x) {
                        let color = between(inner_left.coverage(x), s.border_color, s.color);
                        blend(&mut buffer[(x - s.left) as usize], color);
                    }
                }
            }
            if s.color[3] > 0 {
                range(buffer, lp.1, rp.0, s.color);
            }
            if border > 0 {
                for x in rp.0..rp.1 {
                    if visible(x) {
                        let coverage = inner_right.coverage(end - 1 - x);
                        let color = between(coverage, s.border_color, s.color);
                        blend(&mut buffer[(x - s.left) as usize], color);
                    }
                }
                range(buffer, rp.1, outer_start, s.border_color);
            }
        } else {
            // A corner wider than half the shape: both inner edges cross the same pixels.
            let begin = lp.0.min(rp.0);
            let stop = lp.1.max(rp.1);
            range(buffer, outer_end, begin, s.border_color);
            for x in begin.max(s.left)..stop.min(s.left + width) {
                let a = if x < lp.0 {
                    0
                } else if x >= lp.1 {
                    255
                } else {
                    inner_left.coverage(x)
                };
                let b = if x < rp.0 {
                    255
                } else if x >= rp.1 {
                    0
                } else {
                    inner_right.coverage(end - 1 - x)
                };
                let color = between(a.min(b), s.border_color, s.color);
                blend(&mut buffer[(x - s.left) as usize], color);
            }
            range(buffer, stop, outer_start, s.border_color);
        }
    }
    let (from, to) = right_of(&outer_right);
    for x in from..to {
        if visible(x) {
            blend(&mut buffer[(x - s.left) as usize], soften(outer_right.coverage(end - 1 - x)));
        }
    }
}
```

## Texte

Mesures du style (dans `lettres.bin`) : montante, descendante et hauteur sont tronquées séparément depuis la police (`taille*950/1000`, `taille*-250/1000`, `taille*1200/1000`).

- Avance d'un caractère : `(avance64 + 32) / 64`, plus `letter-spacing` (converti en entier) sur chaque caractère. Un caractère absent de la police avance de `taille` pixels et ne dessine rien. Pas de crénage, pas de ligature.
- Texte dont `trim()` est vide : rien.
- Largeur et hauteur disponibles : celles de l'élément, tronquées.
- Hauteur de ligne : `arrondi(hauteur * facteur)`, sinon la hauteur de la police.
- Coupure (retour à la ligne) : seulement après un blanc ASCII, `\n`, U+2028 ou U+2029 ; les blancs de fin ne comptent pas dans la largeur ; un mot plus large que la ligne est coupé n'importe où. Portage exact : `recorder-ui/src/text.rs` (`Fragments`, `break_lines`).
- Nombre de lignes : `line-limit`, et avec `overflow: elide` au plus `max(1, hauteur / hauteur de ligne)`.
- Ellipse `…`, mesurée sans espacement : sans retour à la ligne, une ligne trop large ; avec, la dernière ligne montrée quand du texte reste et que `y + 2*hauteur de ligne > hauteur` ou que la limite de lignes est atteinte. Les blancs de fin sont retirés ; le premier glyphe qui dépasserait `largeur - ellipse` est remplacé, sinon `…` suit le dernier.
- Un glyphe dont le stylo dépasse la largeur est abandonné.
- Centrage horizontal : `x = largeur/2 - min(largeur, largeur de ligne)/2` (divisions entières). Vertical : `y = hauteur/2 - (hauteur de ligne * lignes)/2`, sinon 0.
- Ligne de base : `y + (hauteur de ligne - hauteur)/2 (vers zéro) + montante`.
- Glyphe : `gauche = x + stylo + glyphe.x`, `haut = base - glyphe.y - glyphe.hauteur`. La découpe des glyphes est l'élément ∩ la découpe courante.

`textes.jsonl` : sept mises en page (chaîne et cadre → position de chaque glyphe), prouvées égales à celles de Slint.

## Toucher et défilement

Une seule zone défile (`flick`, Flickable). Les événements sont ceux d'une souris : `press`, `move`, `release` (suivi d'une sortie), `cancel` (sortie seule). Comportement de `Flickable` 1.19.1 tel que la puce le compile (cible `none`, identique sur l'hôte Linux ; la page wasm, elle, estime autrement la vitesse, UI-185) :

- Contenu qui tient dans la vue et `content-y = 0` : l'appui va droit aux enfants.
- Sinon l'appui est retenu 100 ms ; relâché avant, appui puis relâchement sont livrés ensemble au relâchement (le clic a lieu).
- Capture quand `|dy| > 8` px, au plus 500 ms après l'appui. L'enfant appuyé reçoit alors une annulation. Au premier pas capturé le contenu bouge de tout l'écart depuis l'appui (aucun seuil retranché : ce ne sont pas des événements tactiles), puis de chaque écart suivant. Borné à `[-(contenu - vue), 0]`, sans rebond ni élan cumulé.
- Vitesse au relâchement : tampon de 4 échantillons (temps, écart), le premier à l'appui avec un écart nul, un par `move`. Plus de 40 ms depuis le dernier → pas d'inertie. Sinon `v = 0.6*s1 + 0.35*s2 + 0.05*s3`, `s1` le plus ancien des trois derniers segments, `s = écart / durée` (0 si durée nulle ou échantillon absent).
- Inertie si `|v| >= 50` px/s, spline d'Android :
  `P = 9.80665*39.37*160*0.84`, `f = 0.015`, `R = 2.3582017`, `l = ln(0.35*|v| / (f*P))` ; durée `trunc(1000*exp(l/(R-1)))` ms ; distance `trunc(f*P*exp(R/(R-1)*l))` signée. À `t = écoulé/durée`, position = distance × interpolation linéaire de la table `POSITION[101]` (`i-slint-core/animations/simulations/android/spline.rs` : pour `i` de 0 à 99, dichotomie sur `x` jusqu'à `|3x(1-x)((1-x)*0.175 + x*0.35) + x³ - i/100| < 1e-5`, valeur `3x(1-x)((1-x)*0.5 + x) + x³` ; `POSITION[100] = 1`). `content-y` avance des incréments de position (f32) et s'arrête à la butée.
- Un appui pendant l'inertie la fige. Dans le badge, ce toucher-là n'est pas un clic (UI-186, voir `app.jsonl`) ; la scène seule, elle, le livre.
- `TouchArea` : `clicked` si le relâchement est dans l'élément et qu'il est resté appuyé. Seules les touches du clavier changent d'aspect à l'appui.

Il n'y a aucune animation (UI-195) : hors inertie, l'image ne dépend que des propriétés.
