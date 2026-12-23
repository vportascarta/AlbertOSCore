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

/// Expression du visage, dans l'ordre de `BoopFace`, dont le nom suit.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum Mood {
    /// Au repos : le regard se promène et les yeux clignent. (`idle`)
    #[default]
    Idle,
    /// S'ennuie. (`bored`)
    Bored,
    /// Attend, les yeux en cercle, jusqu'à la prochaine humeur. (`waiting-spin`)
    Spinning,
    /// Attend, les yeux qui sortent d'un côté et rentrent de l'autre. (`waiting-wrap`)
    Wrapping,
    /// Curseur de texte qui clignote, pendant une saisie. (`input`)
    Typing,
    /// Approuve de la tête. (`affirm`)
    Agreeing,
    /// Se réjouit. (`success`)
    Happy,
    /// Déçu. (`failure`)
    Sad,
    /// Se méfie. (`wary`)
    Wary,
    /// Examine quelque chose. (`inspect`)
    Inspecting,
    /// Se fâche. (`angry`)
    Angry,
    /// Refuse. (`refuse`)
    Refusing,
    /// Surpris. (`surprise`)
    Surprised,
    /// Yeux en cœur. (`love`)
    Loving,
    /// Yeux de machine à sous. (`random`)
    Rolling,
    /// Yeux fermés jusqu'à la prochaine humeur. (`sleep`)
    Asleep,
    /// Se réveille. (`wake`)
    Awake,
    /// Attend, les yeux en vague. (`waiting-wave`)
    Waving,
    /// Observe autour. (`observe`)
    Observing,
    /// Pèse le pour et le contre. (`ponder`)
    Pondering,
    /// Songeur. (`think`)
    Musing,
    /// Réfléchit : deux ovales qui respirent et tournent. (`waiting-bloom`)
    Thinking,
    /// Réfléchit : deux ovales qui tournent par quarts. (`waiting-cross`)
    Crossing,
    /// Patiente en changeant de forme. (`shape-wait`)
    Morphing,
    /// Salue. (`bow`)
    Bowing,
    /// Fait non. (`shake`)
    Shaking,
    /// Content de soi. (`smug`)
    Smug,
    /// Clin d'œil. (`wink`)
    Winking,
    /// A le vertige. (`dizzy`)
    Dizzy,
    /// Rebondit. (`bounce`)
    Bouncing,
    /// Rebondit, content de soi. (`smug-bounce`)
    Strutting,
    /// Écoute : un seul œil qui grandit avec la voix. (`listening`)
    Listening,
    /// Parle : les yeux suivent la voix. (`speaking`)
    Speaking,
    /// Les yeux filent à gauche et reviennent. (`fly-left`)
    FlyingLeft,
    /// Les yeux filent à droite et reviennent. (`fly-right`)
    FlyingRight,
    /// Les yeux filent en haut et reviennent. (`fly-up`)
    FlyingUp,
    /// Les yeux filent en bas et reviennent. (`fly-down`)
    FlyingDown,
    /// Éternue. (`sneeze`)
    Sneezing,
    /// Yeux de chiot. (`puppy-eyes`)
    Pleading,
    /// Lutte contre le sommeil. (`doze`)
    Dozing,
    /// Suit un rythme. (`beat`)
    Grooving,
}

impl Mood {
    /// Toutes les expressions.
    pub const ALL: [Self; 41] = [
        Self::Idle,
        Self::Bored,
        Self::Spinning,
        Self::Wrapping,
        Self::Typing,
        Self::Agreeing,
        Self::Happy,
        Self::Sad,
        Self::Wary,
        Self::Inspecting,
        Self::Angry,
        Self::Refusing,
        Self::Surprised,
        Self::Loving,
        Self::Rolling,
        Self::Asleep,
        Self::Awake,
        Self::Waving,
        Self::Observing,
        Self::Pondering,
        Self::Musing,
        Self::Thinking,
        Self::Crossing,
        Self::Morphing,
        Self::Bowing,
        Self::Shaking,
        Self::Smug,
        Self::Winking,
        Self::Dizzy,
        Self::Bouncing,
        Self::Strutting,
        Self::Listening,
        Self::Speaking,
        Self::FlyingLeft,
        Self::FlyingRight,
        Self::FlyingUp,
        Self::FlyingDown,
        Self::Sneezing,
        Self::Pleading,
        Self::Dozing,
        Self::Grooving,
    ];

    /// Durée d'une humeur brève, qui revient seule au repos ; rien si elle dure.
    #[must_use]
    pub fn length(self) -> Option<Duration> {
        let millis = match self {
            Self::Idle
            | Self::Spinning
            | Self::Wrapping
            | Self::Typing
            | Self::Asleep
            | Self::Waving
            | Self::Thinking
            | Self::Crossing
            | Self::Listening
            | Self::Speaking => return None,
            // L'original coupe la fin immobile de ces enregistrements.
            Self::Bored => 4_000,
            Self::Agreeing => 1_360,
            Self::Happy => 2_000,
            Self::Sad => 2_720,
            Self::Wary => 3_850,
            Self::Inspecting => 6_870,
            Self::Angry => 1_980,
            Self::Refusing => 1_840,
            Self::Surprised => 1_770,
            Self::Loving => 3_190,
            Self::Rolling => 2_260,
            Self::Awake => 750,
            _ => return Some(Duration::from_millis(20 * self.clip().frames() as u64)),
        };
        Some(Duration::from_millis(millis))
    }

    fn clip(self) -> &'static Clip {
        clip::recorded(self as usize)
    }

    /// Une humeur que la conversation ou l'attente fait naître en fondu.
    fn always_fades(self) -> bool {
        matches!(
            self,
            Self::Waving | Self::Thinking | Self::Crossing | Self::Listening | Self::Speaking
        )
    }
}

/// Tracés SVG des yeux. La tête est un disque de rayon 108 centré en (80, 50).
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
            from: Mood::Idle.clip().pose(0.0),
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
        if mood == self.mood && mood.length().is_none() {
            return;
        }
        self.from = self.pose(now);
        // Un enregistrement part du repos : l'enchaîner depuis le repos ne demande un
        // fondu que si le regard était ailleurs.
        let cursor = self.from.iter().any(Eye::is_rounded);
        let turned = self.mood == Mood::Idle && self.look != (0.0, 0.0);
        self.fading = cursor
            || mood != Mood::Awake && (self.mood != Mood::Idle || mood.always_fades())
            || turned && mood != Mood::Idle;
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
        if let Some(length) = self.mood.length()
            && now - self.started >= millis(length)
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
            Mood::Crossing => cross(elapsed),
            Mood::Waving => wave(elapsed),
            Mood::Speaking => speaking(level),
            Mood::Idle => self.idle(elapsed),
            Mood::Spinning => self.mood.clip().pose(turn(elapsed, 3_200.0)),
            Mood::Wrapping => self.mood.clip().pose(turn(elapsed, 2_400.0)),
            Mood::Typing => {
                let mut pose = self.mood.clip().pose(elapsed);
                if pose[0].is_rounded() && now % 1_060.0 >= 530.0 {
                    pose[0].rx = 0.0;
                    pose[1].rx = 0.0;
                }
                pose
            }
            Mood::Morphing => {
                let mut pose = self.mood.clip().pose(elapsed);
                // La forme se centre sur les yeux, plus bas que dans l'original web.
                let merged = (1.0 - (pose[0].x - 80.0).abs() / 33.97).clamp(0.0, 1.0);
                for eye in &mut pose {
                    eye.y += 6.0 * merged;
                }
                pose
            }
            mood => mood.clip().pose(elapsed),
        };
        let fade = match self.mood {
            Mood::Listening | Mood::Thinking | Mood::Crossing => FADE_VOICE,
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
        let mut pose = Mood::Idle.clip().pose(0.0);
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

/// Deux ovales qui tournent par quarts, le plein et le mince s'échangeant.
fn cross(elapsed: f32) -> Pose {
    const LONG: f32 = 55.5;
    const STEP: f32 = 850.0;
    let (turns, part) = ((elapsed / STEP).floor(), elapsed % STEP / STEP);
    let eased = if part < 0.5 {
        4.0 * part.powi(3)
    } else {
        1.0 - (2.0 - 2.0 * part).powi(3) / 2.0
    };
    let slim = if turns % 2.0 >= 1.0 {
        1.0 - eased
    } else {
        eased
    };
    let short = LONG * (0.754 + (0.548 - 0.754) * slim);
    // Un ovale est le même après un demi-tour.
    let angle = (45.0 + 90.0 * (turns % 2.0) + 90.0 * eased) % 180.0;
    [
        Eye::ellipse(80.0, 50.0, LONG, short, angle),
        Eye::ellipse(80.0, 50.0, short, LONG, angle),
    ]
}

/// Deux yeux qui montent et descendent l'un après l'autre.
fn wave(elapsed: f32) -> Pose {
    let phase = elapsed % 1_400.0 * TAU / 1_400.0;
    [(46.0, 0.0), (114.0, 0.7)].map(|(x, delay): (f32, f32)| {
        Eye::ellipse(x, 50.0 + (phase + delay).sin() * 10.0, 27.0, 29.0, 0.0)
    })
}

/// Répète un enregistrement d'attente après ses 120 premières millisecondes.
fn turn(elapsed: f32, length: f32) -> f32 {
    if elapsed < 120.0 {
        elapsed
    } else {
        120.0 + (elapsed - 120.0) % length
    }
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
        let mut face = Face::new(3);
        let mut now = 0;
        for mood in Mood::ALL {
            face.set_mood(mood, at(now));
            for step in 0..250 {
                now += 33;
                face.set_level(if step % 2 == 0 { 1.0 } else { 0.0 }, at(now));
                let eyes = face.draw(at(now));
                for path in [&eyes.left, &eyes.right] {
                    for point in numbers(path).as_chunks::<2>().0 {
                        let far = (point[0] - 80.0).hypot(point[1] - 50.0);
                        assert!(far < 108.0, "{mood:?} {path}");
                    }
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
