//! Caractère du visage : quelle expression montrer, et quand.
//!
//! L'écoute, la réflexion et la réponse suivent l'assistant. Le reste vient des
//! outils, des boutons, des touchers et du calme de la maison.

use std::time::Duration;

use albertos_core::Phase;
use albertos_face::{Eyes, Face, Mood};

/// Pendant qu'un outil travaille.
const WORK: [Mood; 8] = [
    Mood::Inspecting,
    Mood::Spinning,
    Mood::Observing,
    Mood::Wrapping,
    Mood::Pondering,
    Mood::Waving,
    Mood::Musing,
    Mood::Morphing,
];
/// Pendant que le modèle réfléchit.
const THINK: [Mood; 2] = [Mood::Thinking, Mood::Crossing];
/// Une fois la réponse donnée.
const DONE: [Mood; 5] = [
    Mood::Happy,
    Mood::Bowing,
    Mood::Bouncing,
    Mood::Winking,
    Mood::Smug,
];
/// Quand une chanson ou une radio joue.
const DANCE: [Mood; 3] = [Mood::Grooving, Mood::Strutting, Mood::Bouncing];
/// Pas d'une danse, après le premier.
const STEPS: u32 = 2;
/// De temps en temps, quand il ne se passe rien.
const FIDGET: [Mood; 14] = [
    Mood::Winking,
    Mood::Bored,
    Mood::Sneezing,
    Mood::Bouncing,
    Mood::Observing,
    Mood::FlyingLeft,
    Mood::Grooving,
    Mood::Strutting,
    Mood::FlyingRight,
    Mood::Rolling,
    Mood::FlyingUp,
    Mood::Musing,
    Mood::FlyingDown,
    Mood::Smug,
];
/// Quand on touche le visage.
const PET: [Mood; 3] = [Mood::Surprised, Mood::Loving, Mood::Pleading];
/// Tant que ça sonne.
const RING: [Mood; 4] = [
    Mood::Surprised,
    Mood::Bouncing,
    Mood::Waving,
    Mood::Grooving,
];
/// Temps laissé à chacune : certaines ne finissent pas d'elles-mêmes.
const RING_TURN: Duration = Duration::from_millis(1_800);
/// Échecs de suite, du premier au dernier.
const FAIL: [Mood; 3] = [Mood::Sad, Mood::Refusing, Mood::Angry];

/// Touchers rapprochés qui donnent le vertige, puis fâchent.
const DIZZY_AFTER: u32 = 4;
const ANGRY_AFTER: u32 = 7;
const PET_PAUSE: Duration = Duration::from_secs(2);
/// Calme avant de somnoler, puis de dormir : plus aucune animation ensuite.
const DOZE_AFTER: Duration = Duration::from_secs(280);
const SLEEP_AFTER: Duration = Duration::from_mins(5);
/// Sommeil d'au moins autant avant un sursaut ; le hasard en ajoute jusqu'à dix minutes.
const STARTLE_AFTER: Duration = Duration::from_mins(5);
/// Un outil rapide ne fait pas clignoter le visage.
const WORK_SHOWN: Duration = Duration::from_millis(1_200);

/// Où il en est de son sommeil, depuis le dernier geste.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Drowse {
    Fresh,
    /// A déjà lutté contre le sommeil.
    Dozed,
    /// Vient de sursauter en dormant, et va regarder autour de lui.
    Startled,
}

/// Visage et ce qu'il a vécu récemment.
#[derive(Debug)]
pub struct Avatar {
    face: Face,
    phase: Phase,
    random: u32,
    /// Début de l'humeur en cours.
    since: Duration,
    calm_since: Duration,
    next_fidget: Duration,
    drowse: Drowse,
    next_startle: Duration,
    working: bool,
    ringing: bool,
    /// De la musique joue.
    music: bool,
    /// Pas de danse encore à faire.
    steps: u32,
    /// Expression qui conclura la demande ; aucune tant que rien n'est compris.
    ending: Option<Mood>,
    failures: usize,
    pets: u32,
    last_pet: Duration,
    /// Dernière humeur dessinée sans mouvement.
    still: Option<Mood>,
}

impl Avatar {
    /// Crée un visage au repos ; `seed` décide de ses caprices.
    #[must_use]
    pub fn new(seed: u32) -> Self {
        Self {
            face: Face::new(seed),
            phase: Phase::Idle,
            random: seed.max(1),
            since: Duration::ZERO,
            calm_since: Duration::ZERO,
            next_fidget: Duration::from_secs(20),
            drowse: Drowse::Fresh,
            next_startle: Duration::ZERO,
            working: false,
            ringing: false,
            music: false,
            steps: 0,
            ending: None,
            failures: 0,
            pets: 0,
            last_pet: Duration::ZERO,
            still: None,
        }
    }

    /// Expression en cours.
    #[must_use]
    pub fn mood(&self) -> Mood {
        self.face.mood()
    }

    /// Suit l'assistant.
    pub fn set_phase(&mut self, phase: Phase, now: Duration) {
        let before = std::mem::replace(&mut self.phase, phase);
        self.stir(now);
        self.working = false;
        let mood = match phase {
            Phase::Listening => {
                self.ending = None;
                Mood::Listening
            }
            Phase::Thinking => self.pick(&THINK),
            Phase::Speaking => Mood::Speaking,
            Phase::Error => self.failed(),
            Phase::Idle if !matches!(before, Phase::Idle | Phase::Error) => {
                self.failures = 0;
                // Personne n'a parlé : il cherche autour de lui.
                self.ending.take().unwrap_or(Mood::Observing)
            }
            Phase::Idle => Mood::Idle,
        };
        self.show(mood, now);
    }

    /// Une demande vient d'être comprise.
    pub fn heard(&mut self) {
        self.ending = Some(self.pick(&DONE));
    }

    /// La personne interrompt l'écoute ou la réponse.
    pub fn dismiss(&mut self) {
        if !self.is_calm() {
            self.ending = Some(Mood::Shaking);
        }
    }

    /// La page de widgets change ; les yeux filent avec elle, vers la droite ou la gauche.
    pub fn turn(&mut self, right: bool, now: Duration) {
        if self.is_calm() && !self.ringing {
            self.stir(now);
            let mood = if right {
                Mood::FlyingRight
            } else {
                Mood::FlyingLeft
            };
            self.show(mood, now);
        }
    }

    /// Volume du micro ou de la voix, entre 0 et 1.
    pub fn set_level(&mut self, level: f32, now: Duration) {
        self.face.set_level(level, now);
    }

    /// Un outil commence.
    pub fn tool_started(&mut self, now: Duration) {
        if self.phase == Phase::Thinking {
            self.working = true;
            let mood = self.pick(&WORK);
            self.show(mood, now);
        }
    }

    /// Un outil se termine.
    pub fn tool_ended(&mut self, failed: bool, now: Duration) {
        self.working = false;
        if failed && self.phase == Phase::Thinking {
            self.show(Mood::Refusing, now);
        }
        // Une confirmation attendue compte plus que le succès de l'outil.
        if self.ending != Some(Mood::Wary) {
            self.ending = Some(if failed {
                self.pick(&DONE)
            } else {
                Mood::Agreeing
            });
        }
    }

    /// Une action attend l'accord de la personne.
    pub fn ask(&mut self, now: Duration) {
        if self.is_calm() {
            self.stir(now);
            self.show(Mood::Wary, now);
        } else {
            // La réponse en cours passe d'abord.
            self.ending = Some(Mood::Wary);
        }
    }

    /// Un module a fait ce qu'un bouton demandait.
    pub fn approve(&mut self, now: Duration) {
        self.failures = 0;
        // Un refus se voit jusqu'au bout, même s'il a réussi.
        if self.is_calm() && self.mood() != Mood::Shaking {
            self.show(Mood::Agreeing, now);
        }
    }

    /// La personne annule une action.
    pub fn cancel(&mut self, now: Duration) {
        if self.is_calm() {
            self.show(Mood::Shaking, now);
        }
    }

    /// Un problème hors de toute demande, comme un bouton sans effet.
    pub fn fail(&mut self, now: Duration) {
        if self.is_calm() {
            self.stir(now);
            let mood = self.failed();
            self.show(mood, now);
        }
    }

    /// Une sonnerie commence ou finit.
    pub fn set_ringing(&mut self, ringing: bool, now: Duration) {
        if std::mem::replace(&mut self.ringing, ringing) == ringing || !self.is_calm() {
            return;
        }
        self.stir(now);
        // Surpris d'abord, soulagé à la fin.
        let mood = if ringing {
            Mood::Surprised
        } else {
            Mood::Happy
        };
        self.show(mood, now);
    }

    /// De la musique commence ou s'arrête. Tant qu'elle joue, il danse de temps en temps au
    /// lieu de s'endormir.
    pub fn set_music(&mut self, music: bool, now: Duration) {
        if std::mem::replace(&mut self.music, music) == music {
            return;
        }
        self.steps = 0;
        self.touch(now);
    }

    /// On touche l'écran.
    pub fn touch(&mut self, now: Duration) {
        self.stir(now);
        if matches!(self.mood(), Mood::Asleep | Mood::Dozing) {
            self.show(Mood::Awake, now);
        }
    }

    /// On touche le visage lui-même.
    pub fn pet(&mut self, now: Duration) {
        let asleep = self.mood() == Mood::Asleep;
        self.touch(now);
        if asleep || !self.is_calm() {
            return;
        }
        let again = now.saturating_sub(self.last_pet) < PET_PAUSE;
        self.pets = if again { self.pets + 1 } else { 1 };
        self.last_pet = now;
        let mood = match self.pets {
            ANGRY_AFTER.. => Mood::Angry,
            DIZZY_AFTER.. => Mood::Dizzy,
            _ => self.pick(&PET),
        };
        // Le vertige et la colère se jouent en entier malgré d'autres touchers.
        if mood != self.mood() {
            self.show(mood, now);
        }
    }

    /// Fait avancer le visage et le dessine.
    ///
    /// Avec `still`, l'expression change sans bouger, et seulement quand il le faut :
    /// rien n'est rendu entre-temps.
    pub fn draw(&mut self, now: Duration, typing: bool, still: bool) -> Option<Eyes> {
        self.live(now, typing, still);
        let eyes = self.face.draw(now);
        if !still {
            self.still = None;
            return Some(eyes);
        }
        let mood = self.mood();
        if self.still.replace(mood) == Some(mood) {
            return None;
        }
        let mut face = Face::new(1);
        face.set_mood(mood, Duration::ZERO);
        Some(face.draw(still_at(mood)))
    }

    fn live(&mut self, now: Duration, typing: bool, still: bool) {
        let mood = self.mood();
        if self.phase == Phase::Thinking {
            let shown = now.saturating_sub(self.since) > WORK_SHOWN;
            if self.working && mood == Mood::Idle {
                let mood = self.pick(&WORK);
                self.show(mood, now);
            } else if !self.working && !THINK.contains(&mood) && (shown || mood == Mood::Idle) {
                let mood = self.pick(&THINK);
                self.show(mood, now);
            }
            return;
        }
        if !self.is_calm() {
            return;
        }
        if self.ringing {
            let over = now.saturating_sub(self.since) > RING_TURN || mood == Mood::Idle;
            // Sans mouvement, la surprise suffit : la bannière dit le reste.
            if over && !still {
                let mood = self.pick(&RING);
                self.show(mood, now);
            }
            return;
        }
        match mood {
            Mood::Idle if typing => self.show(Mood::Typing, now),
            Mood::Typing if !typing => self.show(Mood::Idle, now),
            Mood::Idle if self.music => {
                if still {
                    // Sans mouvement, il écoute.
                } else if self.steps > 0 {
                    self.steps -= 1;
                    let mood = self.pick(&DANCE);
                    self.show(mood, now);
                } else if now >= self.next_fidget {
                    self.steps = STEPS;
                    let mood = self.pick(&DANCE);
                    self.show(mood, now);
                    self.plan_fidget(now);
                }
            }
            Mood::Idle => {
                let calm = now.saturating_sub(self.calm_since);
                if calm > SLEEP_AFTER {
                    if self.drowse == Drowse::Startled {
                        self.drowse = Drowse::Dozed;
                        self.show(Mood::Observing, now);
                    } else {
                        self.plan_startle(now);
                        self.show(Mood::Asleep, now);
                    }
                } else if still {
                    // Sans mouvement, un caprice ne serait qu'un changement inexpliqué.
                } else if calm > DOZE_AFTER && self.drowse == Drowse::Fresh {
                    self.drowse = Drowse::Dozed;
                    self.show(Mood::Dozing, now);
                } else if now >= self.next_fidget {
                    let mood = self.pick(&FIDGET);
                    self.show(mood, now);
                    self.plan_fidget(now);
                }
            }
            // Un sursaut, un regard autour de lui, et il se rendort.
            Mood::Asleep if !still && now >= self.next_startle => {
                self.drowse = Drowse::Startled;
                self.show(Mood::Surprised, now);
            }
            _ => {}
        }
    }

    fn is_calm(&self) -> bool {
        matches!(self.phase, Phase::Idle | Phase::Error)
    }

    fn stir(&mut self, now: Duration) {
        self.calm_since = now;
        self.drowse = Drowse::Fresh;
        self.plan_fidget(now);
    }

    fn plan_startle(&mut self, now: Duration) {
        self.next_startle =
            now + STARTLE_AFTER + Duration::from_secs(u64::from(self.next_random() % 600));
    }

    /// Prochain caprice dans 20 à 45 secondes.
    fn plan_fidget(&mut self, now: Duration) {
        self.next_fidget = now + Duration::from_secs(20 + u64::from(self.next_random() % 26));
    }

    fn failed(&mut self) -> Mood {
        let mood = FAIL[self.failures.min(FAIL.len() - 1)];
        self.failures += 1;
        mood
    }

    fn show(&mut self, mood: Mood, now: Duration) {
        self.since = now;
        // Une même expression rejouée se voit aussi sans mouvement.
        self.still = None;
        self.face.set_mood(mood, now);
    }

    /// Choisit une humeur, différente de celle en cours.
    fn pick(&mut self, moods: &[Mood]) -> Mood {
        let start = usize::try_from(self.next_random()).unwrap_or(0) % moods.len();
        let current = self.mood();
        let mut turn = moods.iter().cycle().skip(start);
        turn.find(|mood| **mood != current)
            .copied()
            .unwrap_or_default()
    }

    fn next_random(&mut self) -> u32 {
        self.random ^= self.random << 13;
        self.random ^= self.random >> 17;
        self.random ^= self.random << 5;
        self.random
    }
}

/// Instant où une expression sans mouvement est la plus lisible.
fn still_at(mood: Mood) -> Duration {
    Duration::from_millis(match mood {
        // Le curseur est formé et allumé ; les yeux sont fermés.
        Mood::Typing => 1_100,
        Mood::Asleep => 3_400,
        _ => 700,
    })
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    const FRAME: Duration = Duration::from_millis(33);

    /// Laisse vivre le visage et rend les expressions vues.
    fn live(avatar: &mut Avatar, now: &mut Duration, length: Duration) -> HashSet<Mood> {
        let end = *now + length;
        let mut seen = HashSet::new();
        while *now < end {
            *now += FRAME;
            avatar.draw(*now, false, false);
            seen.insert(avatar.mood());
        }
        seen
    }

    #[test]
    fn s_agite_tant_que_ca_sonne() {
        let mut avatar = Avatar::new(3);
        let at = Duration::from_millis;
        avatar.set_ringing(true, at(0));
        assert_eq!(avatar.mood(), Mood::Surprised);
        let mut seen = HashSet::new();
        for step in 1..200 {
            avatar.draw(at(step * 100), false, false);
            // Au repos le temps d'une image, entre deux expressions.
            if avatar.mood() != Mood::Idle {
                seen.insert(avatar.mood());
            }
        }
        assert!(
            seen.len() >= 3 && seen.iter().all(|mood| RING.contains(mood)),
            "{seen:?}"
        );
        avatar.set_ringing(false, at(21_000));
        assert_eq!(avatar.mood(), Mood::Happy);
        // Une conversation passe avant.
        avatar.set_phase(Phase::Listening, at(22_000));
        avatar.set_ringing(true, at(22_100));
        assert_eq!(avatar.mood(), Mood::Listening);
    }

    #[test]
    fn chaque_expression_a_un_moment() {
        let mut seen: HashSet<Mood> = [WORK.as_slice(), &THINK, &DONE, &FIDGET, &PET, &FAIL]
            .concat()
            .into_iter()
            .collect();
        seen.extend([Mood::Idle, Mood::Listening, Mood::Speaking, Mood::Typing]);
        seen.extend([Mood::Agreeing, Mood::Shaking, Mood::Wary, Mood::Dizzy]);
        seen.extend([Mood::Dozing, Mood::Asleep, Mood::Awake]);
        let missing = Mood::ALL.into_iter().filter(|mood| !seen.contains(mood));
        assert_eq!(missing.collect::<Vec<_>>(), []);
    }

    #[test]
    fn danse_sur_la_musique_sans_s_endormir() {
        let (mut avatar, mut now) = (Avatar::new(5), Duration::ZERO);
        avatar.set_music(true, now);
        let seen = live(&mut avatar, &mut now, Duration::from_mins(12));
        let steps: HashSet<_> = DANCE.into_iter().chain([Mood::Idle]).collect();
        assert_eq!(seen, steps, "il danse, et se repose entre deux danses");
        // Une demande passe avant, puis la danse reprend.
        avatar.set_phase(Phase::Listening, now);
        avatar.draw(now, false, false);
        assert_eq!(avatar.mood(), Mood::Listening);
        avatar.set_phase(Phase::Idle, now);
        // Sans mouvement, il ne fait qu'écouter.
        avatar.show(Mood::Idle, now);
        for _ in 0..3_000 {
            now += FRAME;
            avatar.draw(now, false, true);
            assert_eq!(avatar.mood(), Mood::Idle);
        }
        avatar.set_music(false, now);
        let seen = live(&mut avatar, &mut now, Duration::from_mins(6));
        assert!(seen.contains(&Mood::Asleep));
        avatar.set_music(true, now);
        assert_eq!(avatar.mood(), Mood::Awake);
    }

    #[test]
    fn s_occupe_puis_s_endort() {
        let (mut avatar, mut now) = (Avatar::new(5), Duration::ZERO);
        let seen = live(&mut avatar, &mut now, Duration::from_secs(270));
        assert!(seen.len() > 4, "{seen:?}");
        assert!(!seen.contains(&Mood::Asleep));
        let seen = live(&mut avatar, &mut now, Duration::from_mins(1));
        assert!(seen.contains(&Mood::Dozing), "{seen:?}");
        assert_eq!(avatar.mood(), Mood::Asleep);
        avatar.pet(now);
        assert_eq!(avatar.mood(), Mood::Awake);
    }

    #[test]
    fn sursaute_puis_se_rendort() {
        let (mut avatar, mut now) = (Avatar::new(5), Duration::ZERO);
        live(&mut avatar, &mut now, SLEEP_AFTER + Duration::from_secs(10));
        assert_eq!(avatar.mood(), Mood::Asleep);
        let quiet = live(&mut avatar, &mut now, Duration::from_mins(4));
        assert_eq!(quiet, HashSet::from([Mood::Asleep]));
        let seen = live(&mut avatar, &mut now, Duration::from_mins(12));
        assert!(seen.contains(&Mood::Surprised) && seen.contains(&Mood::Observing));
        live(&mut avatar, &mut now, Duration::from_secs(20));
        assert_eq!(avatar.mood(), Mood::Asleep);
        // Sans mouvement, rien ne trouble son sommeil.
        for _ in 0..1_200 {
            now += Duration::from_secs(1);
            avatar.draw(now, false, true);
            assert_eq!(avatar.mood(), Mood::Asleep);
        }
    }

    #[test]
    fn reagit_a_une_ecoute_sans_suite() {
        let (mut avatar, now) = (Avatar::new(5), Duration::from_secs(1));
        avatar.set_phase(Phase::Listening, now);
        avatar.dismiss();
        avatar.set_phase(Phase::Idle, now);
        assert_eq!(avatar.mood(), Mood::Shaking);
        // Personne n'a parlé.
        avatar.set_phase(Phase::Listening, now);
        avatar.set_phase(Phase::Thinking, now);
        avatar.set_phase(Phase::Idle, now);
        assert_eq!(avatar.mood(), Mood::Observing);
        avatar.set_phase(Phase::Thinking, now);
        avatar.heard();
        avatar.set_phase(Phase::Idle, now);
        assert!(DONE.contains(&avatar.mood()));
        // Fermer une conversation finie n'annule rien.
        avatar.dismiss();
        avatar.turn(true, now);
        assert_eq!(avatar.mood(), Mood::FlyingRight);
        avatar.turn(false, now);
        assert_eq!(avatar.mood(), Mood::FlyingLeft);
    }

    #[test]
    fn suit_une_demande_avec_un_outil() {
        let (mut avatar, mut now) = (Avatar::new(5), Duration::ZERO);
        avatar.set_phase(Phase::Listening, now);
        avatar.set_phase(Phase::Thinking, now);
        avatar.tool_started(now);
        assert!(WORK.contains(&avatar.mood()));
        // Un outil long enchaîne les attentes.
        let seen = live(&mut avatar, &mut now, Duration::from_secs(30));
        assert!(
            seen.iter()
                .all(|mood| WORK.contains(mood) || *mood == Mood::Idle)
        );
        avatar.tool_ended(false, now);
        live(&mut avatar, &mut now, WORK_SHOWN);
        assert!(THINK.contains(&avatar.mood()));
        avatar.set_phase(Phase::Speaking, now);
        avatar.set_phase(Phase::Idle, now);
        assert_eq!(avatar.mood(), Mood::Agreeing);
    }

    #[test]
    fn se_mefie_refuse_et_s_agace() {
        let (mut avatar, mut now) = (Avatar::new(5), Duration::from_secs(10));
        avatar.set_phase(Phase::Thinking, now);
        avatar.ask(now);
        avatar.set_phase(Phase::Idle, now);
        assert_eq!(avatar.mood(), Mood::Wary);
        avatar.cancel(now);
        avatar.approve(now);
        assert_eq!(avatar.mood(), Mood::Shaking);
        let failures = [(); 4].map(|()| {
            avatar.fail(now);
            avatar.mood()
        });
        assert_eq!(
            failures,
            [Mood::Sad, Mood::Refusing, Mood::Angry, Mood::Angry]
        );
        live(&mut avatar, &mut now, Duration::from_secs(4));
        let pets = [(); 7].map(|()| {
            now += Duration::from_millis(300);
            avatar.pet(now);
            avatar.mood()
        });
        assert!(PET.contains(&pets[0]));
        assert_eq!(
            pets[3..],
            [Mood::Dizzy, Mood::Dizzy, Mood::Dizzy, Mood::Angry]
        );
        // Pendant une demande, le visage ne se laisse pas distraire.
        avatar.set_phase(Phase::Listening, now);
        avatar.pet(now);
        assert_eq!(avatar.mood(), Mood::Listening);
    }

    #[test]
    fn sans_mouvement_ne_redessine_que_les_changements() {
        let mut avatar = Avatar::new(5);
        let mut now = Duration::from_secs(1);
        assert!(avatar.draw(now, false, true).is_some());
        for _ in 0..1_800 {
            now += FRAME;
            assert!(avatar.draw(now, false, true).is_none());
        }
        let cursor = avatar
            .draw(now, true, true)
            .or(avatar.draw(now, true, true));
        assert_ne!(cursor.unwrap().left, "");
        avatar.set_phase(Phase::Listening, now);
        assert!(avatar.draw(now, false, true).is_some());
        assert!(avatar.draw(now + FRAME, false, true).is_none());
    }
}
