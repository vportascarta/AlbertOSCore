use std::f32::consts::TAU;
use std::fmt::Write;

use crate::lerp_angle;

/// Points d'un contour : assez pour paraître rond à 400 pixels.
const POINTS: u16 = 40;
/// Arrondi des coins que fait une paupière en coupant l'œil.
const LID_CORNER: f32 = 4.0;
/// Bord de la tête : au-delà, un œil est passé derrière.
const HEAD: f32 = 107.0;
/// Côtés du polygone qui suit ce bord.
const HEAD_SIDES: u16 = 48;

type Point = (f32, f32);

/// Forme d'un œil : ovale ou rectangle arrondi, tourné, coupé par deux paupières.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Eye {
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) rx: f32,
    pub(crate) ry: f32,
    /// En degrés.
    angle: f32,
    /// Hauteur des paupières au centre, et leur pente.
    top: f32,
    bottom: f32,
    top_slope: f32,
    bottom_slope: f32,
    /// Rayons des coins ; absents, l'œil est un ovale.
    corner: Option<Point>,
}

fn lerp(from: f32, to: f32, share: f32) -> f32 {
    from + (to - from) * share
}

impl Eye {
    pub(crate) fn ellipse(x: f32, y: f32, rx: f32, ry: f32, angle: f32) -> Self {
        Self {
            x,
            y,
            rx,
            ry,
            angle,
            top: -100.0,
            bottom: 100.0,
            top_slope: 0.0,
            bottom_slope: 0.0,
            corner: None,
        }
    }

    /// Œil droit aux bouts ronds, à mi-hauteur du visage.
    pub(crate) fn rounded(x: f32, rx: f32, ry: f32) -> Self {
        Self {
            corner: Some((rx, ry.min(28.99))),
            ..Self::ellipse(x, 50.0, rx, ry, 0.0)
        }
    }

    /// Lit les dix nombres d'un œil, tels que `BoopFace` les enregistre.
    pub(crate) fn decode(numbers: &[f32]) -> Self {
        let unit = |index: usize| numbers[index] / 100.0;
        let slope = |index: usize| numbers[index] / 4_096.0;
        let (rx, ry, corner) = (unit(2), unit(3), unit(9));
        Self {
            x: unit(0),
            y: unit(1),
            rx,
            ry,
            angle: unit(4),
            top: unit(5),
            bottom: unit(6),
            top_slope: slope(7),
            bottom_slope: slope(8),
            corner: (corner >= 0.0).then(|| {
                let corner = corner.min(rx).min(ry);
                (corner, corner)
            }),
        }
    }

    /// Vrai pour un rectangle arrondi, comme le curseur de texte.
    pub(crate) fn is_rounded(&self) -> bool {
        self.corner.is_some()
    }

    pub(crate) fn mix(&self, other: &Self, share: f32) -> Self {
        // Un ovale est un rectangle aux coins complets : on passe de l'un à l'autre
        // en douceur.
        let corner = (self.corner.is_some() || other.corner.is_some()).then(|| {
            let of = |eye: &Self| eye.corner.unwrap_or((eye.rx, eye.ry));
            let (from, to) = (of(self), of(other));
            (lerp(from.0, to.0, share), lerp(from.1, to.1, share))
        });
        Self {
            x: lerp(self.x, other.x, share),
            y: lerp(self.y, other.y, share),
            rx: lerp(self.rx, other.rx, share),
            ry: lerp(self.ry, other.ry, share),
            angle: lerp_angle(self.angle, other.angle, share),
            top: lerp(self.top, other.top, share),
            bottom: lerp(self.bottom, other.bottom, share),
            top_slope: lerp(self.top_slope, other.top_slope, share),
            bottom_slope: lerp(self.bottom_slope, other.bottom_slope, share),
            corner,
        }
    }

    /// Déplace l'œil de `dx` ; il s'aplatit près du bord, comme sur une boule.
    pub(crate) fn approach_edge(&mut self, dx: f32, outward: f32) {
        let edge = if outward > 0.0 { 168.0 } else { -8.0 };
        let squash = |x: f32| (1.0 - outward * (edge - x) / 58.0).clamp(0.0, 1.0).powi(2);
        let (rest, now) = (squash(self.x), squash(self.x + dx));
        let rx = self.rx / (1.0 - 0.22 * rest) * (1.0 - 0.22 * now);
        self.x += dx - outward * 2.0 * (self.rx - rx) * 0.58;
        self.rx = rx;
        self.ry = self.ry / (1.0 - 0.08 * rest) * (1.0 - 0.08 * now);
    }

    /// Tracé SVG fermé ; vide si l'œil est invisible.
    pub(crate) fn path(&self) -> String {
        if self.rx < 0.05 || self.ry < 0.05 {
            return String::new();
        }
        let outline = self.outline();
        let open = cut(&outline, |(x, y)| y - self.top - self.top_slope * x);
        let open = cut(&open, |(x, y)| self.bottom + self.bottom_slope * x - y);
        let shape = if open.len() == outline.len() {
            open
        } else {
            soften(&open)
        };
        let (sin, cos) = self.angle.to_radians().sin_cos();
        let place = |(x, y)| (self.x + cos * x - sin * y, self.y + sin * x + cos * y);
        let shape = inside_head(shape.into_iter().map(place).collect());
        let mut path = String::with_capacity(shape.len() * 14);
        for (index, (x, y)) in shape.into_iter().enumerate() {
            let command = if index == 0 { 'M' } else { 'L' };
            write!(path, "{command}{x:.1} {y:.1}").expect("écrire dans une chaîne n'échoue pas");
        }
        if !path.is_empty() {
            path.push('Z');
        }
        path
    }

    /// Contour autour de l'origine, avant rotation.
    fn outline(&self) -> Vec<Point> {
        let (cx, cy) = self.corner.unwrap_or((self.rx, self.ry));
        let (cx, cy) = (cx.min(self.rx), cy.min(self.ry));
        // Le décalage de chaque quart de tour écarte les coins d'un rectangle.
        let (dx, dy) = (self.rx - cx, self.ry - cy);
        (0..POINTS)
            .map(|index| {
                let turn = TAU * (f32::from(index) + 0.5) / f32::from(POINTS);
                let (sin, cos) = turn.sin_cos();
                (dx.copysign(cos) + cx * cos, dy.copysign(sin) + cy * sin)
            })
            .collect()
    }
}

/// Cache la partie d'un œil qui dépasse de la tête.
fn inside_head(shape: Vec<Point>) -> Vec<Point> {
    if shape
        .iter()
        .all(|(x, y)| (x - 80.0).hypot(y - 50.0) <= HEAD)
    {
        return shape;
    }
    // La distance au côté, et non au centre, pour que le bord soit bien rond.
    let apothem = HEAD * (TAU / 2.0 / f32::from(HEAD_SIDES)).cos();
    (0..HEAD_SIDES).fold(shape, |shape, side| {
        let (sin, cos) = (TAU * f32::from(side) / f32::from(HEAD_SIDES)).sin_cos();
        cut(&shape, |(x, y)| {
            apothem - (x - 80.0) * cos - (y - 50.0) * sin
        })
    })
}

/// Garde la partie du contour où `inside` est positif.
fn cut(shape: &[Point], inside: impl Fn(Point) -> f32) -> Vec<Point> {
    let mut kept = Vec::with_capacity(shape.len() + 2);
    let previous = shape.iter().cycle().skip(shape.len().saturating_sub(1));
    for (&from, &to) in previous.zip(shape) {
        let (a, b) = (inside(from), inside(to));
        if (a >= 0.0) != (b >= 0.0) {
            let part = a / (a - b);
            kept.push((lerp(from.0, to.0, part), lerp(from.1, to.1, part)));
        }
        if b >= 0.0 {
            kept.push(to);
        }
    }
    kept
}

/// Arrondit les coins vifs laissés par les paupières.
fn soften(shape: &[Point]) -> Vec<Point> {
    let count = shape.len();
    if count < 3 {
        return shape.to_vec();
    }
    let toward = |from: Point, to: Point| {
        let (dx, dy) = (to.0 - from.0, to.1 - from.1);
        let length = dx.hypot(dy).max(f32::EPSILON);
        (dx / length, dy / length, length)
    };
    let mut softened = Vec::with_capacity(count + 6);
    for index in 0..count {
        let here = shape[index];
        let back = toward(here, shape[(index + count - 1) % count]);
        let ahead = toward(here, shape[(index + 1) % count]);
        // Deux côtés presque alignés appartiennent à la courbe : rien à arrondir.
        if back.0 * ahead.0 + back.1 * ahead.1 < -0.8 {
            softened.push(here);
            continue;
        }
        let start = LID_CORNER.min(back.2 / 2.0);
        let end = LID_CORNER.min(ahead.2 / 2.0);
        let from = (here.0 + back.0 * start, here.1 + back.1 * start);
        let to = (here.0 + ahead.0 * end, here.1 + ahead.1 * end);
        let middle = (
            (from.0 + 2.0 * here.0 + to.0) / 4.0,
            (from.1 + 2.0 * here.1 + to.1) / 4.0,
        );
        softened.extend([from, middle, to]);
    }
    softened
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn une_paupiere_coupe_l_oeil() {
        let open = Eye::ellipse(80.0, 50.0, 20.0, 20.0, 0.0);
        let half = Eye { top: 0.0, ..open };
        let height = |eye: &Eye| {
            let points = cut(&eye.outline(), |(x, y)| y - eye.top - eye.top_slope * x);
            points
                .iter()
                .map(|point| point.1)
                .fold(f32::INFINITY, f32::min)
        };
        assert!(height(&open) < -19.0);
        assert!(height(&half).abs() < 0.01);
        assert_ne!(open.path(), half.path());
        assert_eq!(Eye { rx: 0.0, ..open }.path(), "");
        // Entièrement fermé : plus rien à dessiner.
        assert_eq!(Eye { top: 50.0, ..open }.path(), "");
    }
}
