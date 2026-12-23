//! Visage animé de l'assistant : deux yeux qui changent d'expression.
//!
//! C'est un portage du moteur de [BoopFace Embedded] 0.2.3 (licence MIT, voir
//! `LICENSE-BoopFace`). Les expressions sont décrites par la géométrie des yeux
//! toutes les 20 ms ; l'original les dessine en noir et blanc, ici on rend des
//! tracés SVG que l'interface remplit, nets à toute taille.
//!
//! Le moteur ne lit pas l'heure : l'appelant la donne, et deux visages nés avec la
//! même graine s'animent pareil.
//!
//! ```
//! use std::time::Duration;
//! use albertos_face::{Face, Mood};
//!
//! let mut face = Face::new(7);
//! face.set_mood(Mood::Listening, Duration::from_secs(1));
//! let eyes = face.draw(Duration::from_millis(1_500));
//! assert!(eyes.left.starts_with('M'));
//! ```
//!
//! [BoopFace Embedded]: https://github.com/CX-ArtLab/boopface/tree/main/embedded

mod clip;
mod shape;

use std::f32::consts::TAU;
use std::time::Duration;

use clip::Clip;
use shape::Eye;

/// Fondu entre deux expressions, et ceux, plus longs, de la conversation.
const FADE: f32 = 240.0;
const FADE_VOICE: f32 = 420.0;
const FADE_SPEAK: f32 = 640.0;
/// Portée du regard au repos, dans le repère du visage.
const REACH: (f32, f32) = (20.0, 18.0);
/// Au-delà, un volume reçu ne vaut plus : la voix s'est tue.
const LEVEL_LIFE: f32 = 260.0;

/// Humeur montrée par le visage.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Mood {
    /// Regarde autour et cligne des yeux.
    #[default]
    Idle,
    /// Un seul œil rond qui suit la voix de la personne.
    Listening,
    /// Deux ovales qui tournent, en attendant une réponse.
    Thinking,
    /// Les yeux grandissent avec la voix de l'assistant.
    Speaking,
    /// Joie brève, puis repos.
    Happy,
    /// Tristesse brève, puis repos.
    Sad,
    /// Surprise brève, puis repos.
    Surprised,
    /// Clin d'œil, puis repos.
    Wink,
    /// Ennui bref, puis repos.
    Bored,
    /// Yeux fermés jusqu'à la prochaine humeur.
    Asleep,
    /// Réveil, puis repos.
    Awake,
}

impl Mood {
    fn clip(self) -> Option<&'static Clip> {
        Some(match self {
            Self::Listening | Self::Thinking | Self::Speaking => return None,
            Self::Idle => clip::idle(),
            Self::Happy => clip::success(),
            Self::Sad => clip::failure(),
            Self::Surprised => clip::surprise(),
            Self::Wink => clip::wink(),
            Self::Bored => clip::bored(),
            Self::Asleep => clip::sleep(),
            Self::Awake => clip::wake(),
        })
    }

    /// Une humeur brève revient seule au repos.
    fn is_brief(self) -> bool {
        matches!(
            self,
            Self::Happy | Self::Sad | Self::Surprised | Self::Wink | Self::Bored | Self::Awake
        )
    }
}

/// Tracés SVG des yeux, dans une boîte de 160 × 120 dont le haut est à −10.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Eyes {
    /// Œil à gauche de l'écran.
    pub left: String,
    /// Œil à droite de l'écran.
    pub right: String,
}

type Pose = [Eye; 2];

fn smooth(value: f32) -> f32 {
    let value = value.clamp(0.0, 1.0);
    value * value * (3.0 - 2.0 * value)
}

/// Visage et son animation en cours.
#[derive(Debug, Clone)]
pub struct Face {
    mood: Mood,
    started: f32,
    /// Pose au moment du changement d'humeur, point de départ du fondu.
    from: Pose,
    fading: bool,
    level: f32,
    level_at: f32,
    random: u32,
    look: (f32, f32),
    look_goal: (f32, f32),
    look_at: f32,
    next_look: f32,
}

fn millis(time: Duration) -> f32 {
    // Un f32 perd la milliseconde après quelques heures : le temps repart à zéro
    // toutes les heures, ce qui ne provoque qu'un clignement de plus.
    const HOUR: u128 = 3_600_000;
    let rest = u32::try_from(time.as_millis() % HOUR).unwrap_or(0);
    #[expect(clippy::cast_precision_loss, reason = "moins de 2^24")]
    let rest = rest as f32;
    rest
}

impl Face {
    /// Crée un visage au repos ; `seed` décide de ses regards.
    #[must_use]
    pub fn new(seed: u32) -> Self {
        Self {
            mood: Mood::Idle,
            started: 0.0,
            from: clip::idle().pose(0.0),
            fading: false,
            level: 0.0,
            level_at: f32::NEG_INFINITY,
            random: seed.max(1),
            look: (0.0, 0.0),
            look_goal: (0.0, 0.0),
            look_at: 0.0,
            next_look: 500.0,
        }
    }

    /// Humeur en cours ; une humeur brève devient [`Mood::Idle`] une fois jouée.
    #[must_use]
    pub fn mood(&self) -> Mood {
        self.mood
    }

    /// Change d'humeur, en fondu depuis la pose actuelle.
    ///
    /// Reprendre une humeur qui dure ne la recommence pas.
    pub fn set_mood(&mut self, mood: Mood, now: Duration) {
        let now = millis(now);
        if mood == self.mood && !mood.is_brief() {
            return;
        }
        self.from = self.pose(now);
        self.fading = true;
        self.mood = mood;
        self.started = now;
        self.look = (0.0, 0.0);
        self.look_goal = (0.0, 0.0);
        self.next_look = now + 900.0;
    }

    /// Donne le volume de la voix, entre 0 et 1, pour l'écoute et la réponse.
    pub fn set_level(&mut self, level: f32, now: Duration) {
        self.level = if level.is_finite() {
            level.clamp(0.0, 1.0)
        } else {
            0.0
        };
        self.level_at = millis(now);
    }

    /// Dessine les yeux à l'instant `now`, qui doit avancer d'un appel à l'autre.
    pub fn draw(&mut self, now: Duration) -> Eyes {
        let now = millis(now);
        // L'horloge est repartie à zéro, voir `millis`.
        if now < self.started {
            self.started = now;
            self.look_at = now;
            self.next_look = now;
            self.level_at = f32::NEG_INFINITY;
        }
        if self.mood.is_brief()
            && let Some(clip) = self.mood.clip()
            && now - self.started >= clip.length()
        {
            self.mood = Mood::Idle;
            self.started = now;
            self.fading = false;
            self.next_look = now + 900.0;
        }
        self.wander(now);
        let [left, right] = self.pose(now).map(|eye| eye.path());
        Eyes { left, right }
    }

    fn next_random(&mut self) -> f32 {
        self.random ^= self.random << 13;
        self.random ^= self.random >> 17;
        self.random ^= self.random << 5;
        f32::from(u16::try_from(self.random % 1_001).unwrap_or(0)) / 1_000.0
    }

    /// Au repos, le regard se pose ailleurs toutes les une à trois secondes.
    fn wander(&mut self, now: f32) {
        let elapsed = (now - self.look_at).clamp(0.0, 1_000.0);
        self.look_at = now;
        if self.mood != Mood::Idle {
            return;
        }
        if now >= self.next_look {
            let width = (12.0 + 13.0 * self.next_random()) / 48.0;
            let height = (5.0 + 9.0 * self.next_random()) / 34.0;
            self.look_goal = (
                (self.next_random() * 2.0 - 1.0) * width,
                (self.next_random() * 2.0 - 1.0) * height,
            );
            self.next_look = now + 1_150.0 + 1_900.0 * self.next_random();
        }
        let step = 1.0 - 0.84_f32.powf(elapsed / 16.67);
        let ease = |from: f32, to: f32| {
            let next = from + (to - from) * step;
            if (to - next).abs() < 0.001 { to } else { next }
        };
        self.look = (
            ease(self.look.0, self.look_goal.0),
            ease(self.look.1, self.look_goal.1),
        );
    }

    fn pose(&self, now: f32) -> Pose {
        let elapsed = (now - self.started).max(0.0);
        let level = if now - self.level_at < LEVEL_LIFE {
            self.level
        } else {
            0.0
        };
        let pose = match self.mood {
            Mood::Listening => {
                let radius = f32::midpoint(93.0, 19.0 * level);
                [Eye::ellipse(80.0, 50.0, radius, radius, 0.0); 2]
            }
            Mood::Thinking => bloom(elapsed),
            Mood::Speaking => speaking(level),
            Mood::Idle => self.idle(elapsed),
            mood => mood
                .clip()
                .map_or_else(|| self.idle(elapsed), |clip| clip.pose(elapsed)),
        };
        let fade = match self.mood {
            Mood::Listening | Mood::Thinking => FADE_VOICE,
            Mood::Speaking => FADE_SPEAK,
            _ => FADE,
        };
        if !self.fading || elapsed >= fade {
            return pose;
        }
        let share = smooth(elapsed / fade);
        [
            self.from[0].mix(&pose[0], share),
            self.from[1].mix(&pose[1], share),
        ]
    }

    fn idle(&self, elapsed: f32) -> Pose {
        let mut pose = clip::idle().pose(0.0);
        let (dx, dy) = (self.look.0 * REACH.0, self.look.1 * REACH.1);
        for (eye, outward) in pose.iter_mut().zip([-1.0_f32, 1.0]) {
            eye.y += dy;
            if dx.abs() > f32::EPSILON {
                eye.approach_edge(dx, outward);
            }
        }
        // Un clignement de 180 ms toutes les 4,2 s.
        let blink = elapsed % 4_200.0 - 3_800.0;
        if (0.0..180.0).contains(&blink) {
            let phase = blink / 180.0;
            let shut = 1.0 - (phase * 2.0 - 1.0).abs();
            for eye in &mut pose {
                eye.ry = (eye.ry * (1.0 - 0.92 * shut)).max(1.3);
                eye.y += (58.0 - 2.0 * eye.ry) * 0.02;
            }
        }
        pose
    }
}

/// Deux ovales qui respirent et tournent autour du centre.
fn bloom(elapsed: f32) -> Pose {
    const LONG: f32 = 55.5;
    let seconds = elapsed / 1_000.0;
    let phase = seconds * TAU / 4.0;
    // Un ovale est le même après un demi-tour.
    let angle = (seconds * 57.0) % 180.0;
    let short = |offset: f32| {
        let breath = (1.0 - (phase + offset.to_radians()).cos()) / 2.0;
        LONG * (54.8 + (75.4 - 54.8) * breath) / 100.0
    };
    [
        Eye::ellipse(80.0, 50.0, LONG, short(0.0), angle),
        Eye::ellipse(80.0, 50.0, short(38.0), LONG, angle),
    ]
}

/// Deux yeux arrondis qui grandissent avec la voix.
fn speaking(level: f32) -> Pose {
    let grow = |level: f32| 27.0 * (0.44 * (level * 1.65).tanh()).min(0.48);
    [
        Eye::rounded(46.03, 26.97, 28.99 + grow(level)),
        // Un peu moins à droite : deux yeux identiques paraissent mécaniques.
        Eye::rounded(113.97, 26.97, 28.99 + grow(level * 0.8)),
    ]
}

/// Interpole un angle par le plus court : un œil est le même après un demi-tour.
fn lerp_angle(from: f32, to: f32, share: f32) -> f32 {
    let turn = (to - from + 90.0).rem_euclid(180.0) - 90.0;
    from + turn * share
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(millis: u64) -> Duration {
        Duration::from_millis(millis)
    }

    /// Chaque nombre du tracé, pour vérifier qu'il reste dans la boîte.
    fn numbers(path: &str) -> Vec<f32> {
        path.split(|letter: char| !(letter.is_ascii_digit() || matches!(letter, '.' | '-')))
            .filter(|word| !word.is_empty())
            .map(|word| word.parse().unwrap())
            .collect()
    }

    #[test]
    fn toutes_les_humeurs_restent_dans_le_visage() {
        let moods = [
            Mood::Idle,
            Mood::Listening,
            Mood::Thinking,
            Mood::Speaking,
            Mood::Happy,
            Mood::Sad,
            Mood::Surprised,
            Mood::Wink,
            Mood::Bored,
            Mood::Asleep,
            Mood::Awake,
        ];
        let mut face = Face::new(3);
        let mut now = 0;
        for mood in moods {
            face.set_mood(mood, at(now));
            for step in 0..250 {
                now += 33;
                face.set_level(if step % 2 == 0 { 1.0 } else { 0.0 }, at(now));
                let eyes = face.draw(at(now));
                for path in [&eyes.left, &eyes.right] {
                    let points = numbers(path);
                    assert!(
                        points.iter().all(|n| (-12.0..=172.0).contains(n)),
                        "{mood:?} {path}"
                    );
                }
            }
        }
    }

    #[test]
    fn une_humeur_breve_revient_au_repos_sans_saut() {
        let mut face = Face::new(1);
        face.draw(at(1_000));
        face.set_mood(Mood::Happy, at(1_000));
        face.draw(at(1_500));
        assert_eq!(face.mood(), Mood::Happy);
        let before = numbers(&face.draw(at(2_960)).left)[1];
        let after = numbers(&face.draw(at(3_040)).left)[1];
        assert_eq!(face.mood(), Mood::Idle);
        assert!((before - after).abs() < 8.0, "{before} puis {after}");
    }

    #[test]
    fn le_volume_ouvre_les_yeux_puis_s_oublie() {
        let mut face = Face::new(1);
        face.set_mood(Mood::Listening, at(0));
        let quiet = face.draw(at(1_000));
        face.set_level(1.0, at(1_010));
        let loud = face.draw(at(1_020));
        assert_ne!(quiet, loud);
        assert_eq!(face.draw(at(2_000)), quiet);
    }

    #[test]
    fn dessine_encore_apres_des_heures() {
        let mut face = Face::new(9);
        for hour in 0..5 {
            for step in 0..20 {
                let eyes = face.draw(Duration::from_secs(hour * 3_599 + step));
                assert!(eyes.left.len() > 20);
            }
        }
    }
}
