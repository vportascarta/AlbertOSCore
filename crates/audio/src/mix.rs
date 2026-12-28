//! Mélange : additionne les sons, chacun à la force de sa voie.

use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use albertos_core::config::Audio;
use albertos_core::voice::Lane;
use tokio::sync::Notify;

/// Fréquence de la sortie ; toutes les cartes la connaissent.
pub const RATE: u32 = 48_000;
/// Gauche et droite, entre -1 et 1.
pub type Frame = [f32; 2];

/// Avance de lecture gardée pour chaque son : un cinquième de seconde.
const AHEAD: usize = 9_600;
/// Un volume passe de rien à plein en dix millièmes de seconde : ni saut, ni claquement.
const STEP: f32 = 1.0 / 480.0;
/// Force laissée à la musique quand l'assistant écoute ou parle.
const DUCKED: f32 = 0.2;
/// La musique s'efface en un tiers de seconde, et revient plus doucement.
const DUCK: f32 = 1.0 / 16_000.0;
const RISE: f32 = 1.0 / 48_000.0;
/// Au-delà, le son est arrondi plutôt que coupé net.
const KNEE: f32 = 0.8;

/// Avancement d'un son.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Progress {
    /// Il reste de la place pour la suite.
    Ready,
    /// L'avance suffit : attendre avant d'en donner plus.
    Full,
    /// Tout a été joué.
    Done,
    /// La sortie ne répond plus.
    Failed(String),
}

#[derive(Debug)]
struct Source {
    id: u64,
    lane: Lane,
    queue: VecDeque<Frame>,
    /// Plus rien ne viendra.
    ended: bool,
    /// Abandonné : il s'éteint tout de suite.
    cut: bool,
    /// Force du moment ; rien avant la première trame.
    gain: Option<f32>,
    /// Prévient celui qui donne le son.
    moved: Arc<Notify>,
}

/// Sons en cours et volumes.
#[derive(Debug)]
pub struct Mix {
    volumes: Audio,
    sources: Vec<Source>,
    next: u64,
    /// L'assistant écoute, réfléchit ou parle.
    attentive: bool,
    /// Force de la musique, qui glisse.
    duck: f32,
    /// Dernière panne, pour les sons qu'elle a arrêtés.
    failure: Option<(u64, String)>,
    /// Vrai si quelqu'un parle ou si un minuteur sonne, sur l'une ou l'autre des sorties.
    spoken: Arc<AtomicBool>,
    /// Vrai pour la sortie qui porte la voix.
    leads: bool,
}

impl Mix {
    /// Commence sans aucun son.
    ///
    /// `spoken` est partagé par les deux sorties : la musique baisse sur l'une quand Albert
    /// parle sur l'autre. Seule celle qui `leads` porte la voix, et le dit.
    pub fn new(volumes: Audio, spoken: Arc<AtomicBool>, leads: bool) -> Self {
        Self {
            volumes,
            sources: Vec::new(),
            next: 0,
            attentive: false,
            duck: 1.0,
            failure: None,
            spoken,
            leads,
        }
    }

    /// Dit aux deux sorties si quelqu'un parle ou si un minuteur sonne.
    fn announce(&self) {
        if self.leads {
            let speaks =
                |source: &Source| !source.cut && matches!(source.lane, Lane::Voice | Lane::Alarm);
            let spoken = self.sources.iter().any(speaks);
            self.spoken.store(spoken, Ordering::Relaxed);
        }
    }

    /// Change les volumes, dès la prochaine trame.
    pub fn set_volumes(&mut self, volumes: Audio) {
        self.volumes = volumes;
    }

    /// Haut-parleur choisi.
    pub fn device(&self) -> &str {
        if self.leads {
            &self.volumes.output
        } else {
            &self.volumes.music_output
        }
    }

    /// Dit si l'assistant est occupé avec quelqu'un.
    pub fn set_attentive(&mut self, attentive: bool) {
        self.attentive = attentive;
    }

    /// Vrai si rien ne joue.
    pub fn is_empty(&self) -> bool {
        self.sources.is_empty()
    }

    /// Ajoute un son vide et rend son numéro ; `moved` signale son avancement.
    pub fn add(&mut self, lane: Lane, moved: Arc<Notify>) -> u64 {
        self.next += 1;
        self.sources.push(Source {
            id: self.next,
            lane,
            queue: VecDeque::with_capacity(AHEAD),
            ended: false,
            cut: false,
            gain: None,
            moved,
        });
        self.announce();
        self.next
    }

    fn source(&mut self, id: u64) -> Option<&mut Source> {
        self.sources.iter_mut().find(|source| source.id == id)
    }

    /// Donne la suite du son `id`.
    pub fn push(&mut self, id: u64, frames: &[Frame]) {
        if let Some(source) = self.source(id) {
            source.queue.extend(frames);
        }
    }

    /// Dit que le son `id` est complet.
    pub fn end(&mut self, id: u64) {
        if let Some(source) = self.source(id) {
            source.ended = true;
        }
    }

    /// Coupe le son `id`.
    pub fn cut(&mut self, id: u64) {
        if let Some(source) = self.source(id) {
            source.cut = true;
        }
        // Celui que personne n'a encore entendu n'a pas à s'éteindre.
        self.sources
            .retain(|source| !(source.cut && source.gain.is_none()));
        self.announce();
    }

    /// Avancement du son `id`.
    pub fn progress(&self, id: u64) -> Progress {
        match self.sources.iter().find(|source| source.id == id) {
            Some(source) if source.queue.len() >= AHEAD => Progress::Full,
            Some(_) => Progress::Ready,
            None => match &self.failure {
                Some((last, message)) if id <= *last => Progress::Failed(message.clone()),
                _ => Progress::Done,
            },
        }
    }

    /// Arrête tous les sons : la sortie ne répond plus.
    pub fn fail(&mut self, message: &str) {
        self.failure = Some((self.next, message.to_owned()));
        for source in self.sources.drain(..) {
            source.moved.notify_one();
        }
        self.announce();
    }

    /// Remplit `out`, gauche et droite alternées.
    pub fn render(&mut self, out: &mut [i16]) {
        for pair in out.as_chunks_mut::<2>().0 {
            let hidden = self.attentive || self.spoken.load(Ordering::Relaxed);
            self.duck = if hidden {
                (self.duck - DUCK).max(DUCKED)
            } else {
                (self.duck + RISE).min(1.0)
            };
            let mut sum = [0.0_f32; 2];
            for source in &mut self.sources {
                let target = if source.cut {
                    0.0
                } else {
                    force(&self.volumes, source.lane)
                };
                let gain = source
                    .gain
                    .map_or(target, |gain| gain + (target - gain).clamp(-STEP, STEP));
                source.gain = Some(gain);
                // À court de son, il attend la suite en silence.
                if let Some([left, right]) = source.queue.pop_front() {
                    let duck = if source.lane == Lane::Music {
                        self.duck
                    } else {
                        1.0
                    };
                    sum[0] += left * gain * duck;
                    sum[1] += right * gain * duck;
                }
            }
            *pair = sum.map(sample);
        }
        self.sources.retain(|source| {
            let silent = source.cut && source.gain.is_none_or(|gain| gain <= 0.0);
            let over = source.queue.is_empty() && (source.ended || source.cut);
            if over || silent || source.queue.len() < AHEAD {
                source.moved.notify_one();
            }
            !over && !silent
        });
        self.announce();
    }
}

/// Force d'une voie. L'oreille entend mieux les petits écarts : le carré les étale.
fn force(volumes: &Audio, lane: Lane) -> f32 {
    let square = |volume: u8| (f32::from(volume.min(100)) / 100.0).powi(2);
    let general = square(volumes.output_volume.max(Audio::QUIETEST));
    match lane {
        Lane::Voice => general * square(volumes.voice_volume),
        Lane::Notice => general * square(volumes.notice_volume),
        Lane::Alarm => (general * square(volumes.notice_volume)).max(square(Audio::QUIETEST)),
        Lane::Music => general * square(volumes.music_volume),
        Lane::Test => general,
    }
}

/// Échantillon de sortie ; plusieurs sons forts s'arrondissent au lieu de grésiller.
fn sample(value: f32) -> i16 {
    let level = value.abs();
    let level = if level > KNEE {
        KNEE + (1.0 - KNEE) * ((level - KNEE) / (1.0 - KNEE)).tanh()
    } else {
        level
    };
    #[expect(clippy::cast_possible_truncation, reason = "borné par l'arrondi")]
    let sample = (level.copysign(value) * 32_767.0).round() as i16;
    sample
}

#[cfg(test)]
mod tests {
    use super::*;

    fn volumes() -> Audio {
        Audio {
            output_volume: 100,
            ..Audio::default()
        }
    }

    /// Joue `value` sans fin sur `lane`.
    fn hold(mix: &mut Mix, lane: Lane, value: f32) -> u64 {
        let id = mix.add(lane, Arc::new(Notify::new()));
        mix.push(id, &vec![[value; 2]; 400_000]);
        id
    }

    /// Dernier échantillon après `frames` trames, entre -1 et 1.
    fn after(mix: &mut Mix, frames: usize) -> f32 {
        let mut out = vec![0; frames * 2];
        mix.render(&mut out);
        f32::from(out[out.len() - 1]) / 32_767.0
    }

    fn close(left: f32, right: f32) -> bool {
        (left - right).abs() < 0.001
    }

    #[test]
    fn les_sons_se_superposent() {
        let mut mix = Mix::new(volumes(), Arc::default(), true);
        hold(&mut mix, Lane::Test, 0.25);
        assert!(close(after(&mut mix, 100), 0.25));
        hold(&mut mix, Lane::Notice, 0.5);
        assert!(close(after(&mut mix, 100), 0.75));
        // Trop forts ensemble, ils restent sous le maximum.
        hold(&mut mix, Lane::Voice, 0.9);
        let loud = after(&mut mix, 100);
        assert!(loud > 0.9 && loud <= 1.0, "{loud}");
    }

    #[test]
    fn chaque_voie_a_son_volume() {
        let mut quiet = volumes();
        quiet.voice_volume = 50;
        quiet.notice_volume = 0;
        for (lane, expected) in [
            (Lane::Test, 0.5),
            (Lane::Voice, 0.125),
            (Lane::Notice, 0.0),
            (Lane::Music, 0.5),
        ] {
            let mut mix = Mix::new(quiet.clone(), Arc::default(), true);
            hold(&mut mix, lane, 0.5);
            let heard = after(&mut mix, 100);
            assert!(close(heard, expected), "{lane:?} : {heard}");
        }
    }

    #[test]
    fn un_minuteur_s_entend_toujours() {
        let mut quiet = volumes();
        quiet.notice_volume = 0;
        // Le fichier de configuration s'écrit aussi à la main.
        quiet.output_volume = 0;
        let mut mix = Mix::new(quiet, Arc::default(), true);
        hold(&mut mix, Lane::Alarm, 1.0);
        assert!(close(after(&mut mix, 100), 0.04));
    }

    #[test]
    fn la_musique_s_efface_puis_revient() {
        let mut mix = Mix::new(volumes(), Arc::default(), true);
        hold(&mut mix, Lane::Music, 0.5);
        assert!(close(after(&mut mix, 100), 0.5));
        mix.set_attentive(true);
        assert!(after(&mut mix, 100) > 0.45, "elle ne tombe pas d'un coup");
        assert!(close(after(&mut mix, 24_000), 0.1));
        mix.set_attentive(false);
        assert!(close(after(&mut mix, 48_000), 0.5));
        // Une phrase lue sans échange, comme un rappel, suffit.
        let voice = hold(&mut mix, Lane::Voice, 0.0);
        assert!(close(after(&mut mix, 24_000), 0.1));
        mix.cut(voice);
        assert!(close(after(&mut mix, 60_000), 0.5));
        // Une simple notification passe par-dessus.
        hold(&mut mix, Lane::Notice, 0.0);
        assert!(close(after(&mut mix, 24_000), 0.5));
    }

    #[test]
    fn un_volume_change_sans_saut() {
        let mut mix = Mix::new(volumes(), Arc::default(), true);
        hold(&mut mix, Lane::Test, 0.5);
        after(&mut mix, 10);
        mix.set_volumes(Audio {
            output_volume: 20,
            ..volumes()
        });
        assert!(after(&mut mix, 1) > 0.49);
        assert!(close(after(&mut mix, 1_000), 0.02));
    }

    #[test]
    fn un_son_coupe_s_eteint_vite() {
        let mut mix = Mix::new(volumes(), Arc::default(), true);
        let id = hold(&mut mix, Lane::Voice, 0.5);
        after(&mut mix, 10);
        mix.cut(id);
        assert!(after(&mut mix, 1) > 0.4, "sans claquement");
        after(&mut mix, 480);
        assert!(mix.is_empty());
        assert_eq!(mix.progress(id), Progress::Done);
        // Jamais entendu, il disparaît sans attendre la sortie.
        let id = hold(&mut mix, Lane::Voice, 0.5);
        mix.cut(id);
        assert!(mix.is_empty());
    }

    #[test]
    fn suit_l_avancement() {
        let mut mix = Mix::new(volumes(), Arc::default(), true);
        let id = mix.add(Lane::Voice, Arc::new(Notify::new()));
        assert_eq!(mix.progress(id), Progress::Ready);
        mix.push(id, &vec![[0.1; 2]; AHEAD]);
        assert_eq!(mix.progress(id), Progress::Full);
        after(&mut mix, 1);
        assert_eq!(mix.progress(id), Progress::Ready);
        after(&mut mix, AHEAD);
        assert_eq!(mix.progress(id), Progress::Ready, "la suite peut venir");
        mix.end(id);
        after(&mut mix, 1);
        assert_eq!(mix.progress(id), Progress::Done);
        let id = hold(&mut mix, Lane::Voice, 0.1);
        mix.fail("débranché");
        assert_eq!(mix.progress(id), Progress::Failed("débranché".to_owned()));
        let id = hold(&mut mix, Lane::Voice, 0.1);
        assert_ne!(mix.progress(id), Progress::Failed("débranché".to_owned()));
    }
}
