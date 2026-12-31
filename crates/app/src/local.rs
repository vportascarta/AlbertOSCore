//! Voix dans l'appareil : modèles à choisir et à télécharger, à l'écran.

use std::sync::Arc;

use albertos_admin::Backend;
use albertos_core::Error;
use albertos_core::config::{Config, Local};
use albertos_core::reminder::{Post, Reminders};
use albertos_core::voice::Voice;
use albertos_i18n::tr;
use albertos_local::{Change, Engines, Entry, Kind, Library, State as Progress, first_of};
use albertos_ui::{LocalModel, Logic, MainWindow, State};
use slint::{ComponentHandle, ModelRc, VecModel};

use crate::control::Control;

/// Modèle choisi pour un usage.
fn slot(local: &mut Local, kind: Kind) -> &mut String {
    match kind {
        Kind::Speech => &mut local.speech,
        Kind::Voice => &mut local.voice,
        Kind::Word => &mut local.word,
    }
}

/// Remplace par les moteurs de l'appareil chaque usage dont le modèle choisi est prêt, et
/// garde ces modèles en mémoire.
pub fn complete(voice: &mut Voice, config: &Config, library: &Library, engines: &Engines) {
    let (chosen, models) = (&config.local, library.models(&config.local));
    if models.speech.is_some() {
        voice.stt = Some(Arc::new(engines.speech(&chosen.speech)));
    }
    if models.voices.contains_key(&chosen.voice) {
        voice.tts = Some(Arc::new(engines.speech(&chosen.voice)));
    }
    if models.wake.is_some() {
        voice.wake = Some(Arc::new(engines.wake()));
    }
    engines.choose(models);
}

/// Même configuration, sans les serveurs que l'appareil remplace.
#[must_use]
pub fn without_replaced(config: &Config, library: &Library) -> Config {
    let mut config = config.clone();
    let models = library.models(&config.local);
    if models.speech.is_some() {
        config.stt.address.clear();
    }
    if !models.voices.is_empty() {
        config.tts.address.clear();
    }
    config
}

/// La voix de l'appareil suit la langue de l'interface, sauf si la personne vient d'en
/// choisir une autre. La transcription reconnaît la langue seule, et le mot de réveil ne
/// change pas.
pub fn follow_language(before: &Config, after: &mut Config) {
    let voice = &mut after.local.voice;
    if voice.is_empty() || before.language == after.language || *voice != before.local.voice {
        return;
    }
    if let Some(next) = albertos_local::voice_for(&after.language, voice) {
        next.clone_into(voice);
    }
}

/// Télécharge les modèles choisis qui manquent.
pub fn fetch_chosen(config: &Config, library: &Library) {
    let chosen = &config.local;
    for id in [&chosen.speech, &chosen.voice, &chosen.word] {
        if !id.is_empty()
            && !library.has(id)
            && let Err(error) = library.install(id)
        {
            tracing::warn!(%error, id, "{}", tr!("modèle vocal introuvable"));
        }
    }
}

/// Choisit `id` pour son usage, et le télécharge s'il manque.
///
/// # Errors
///
/// Échoue si ce modèle n'est pas proposé ou si l'écriture échoue.
pub fn choose(control: &Control, id: &str) -> Result<(), Error> {
    let texts = control.config().local.texts;
    let entry = control.library().list(&texts).into_iter();
    let entry = entry.into_iter().find(|entry| entry.id == id);
    let entry = entry.ok_or_else(|| Error::config(tr!("Ce modèle n’est pas proposé")))?;
    control.change(|config| slot(&mut config.local, entry.kind).clone_from(&entry.id))?;
    if entry.state != Progress::Installed {
        control.library().install(id)?;
    }
    control.refresh_voice()
}

/// Où se fait la voix entière.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
    /// Par les modèles de l'appareil.
    Device,
    /// Par les serveurs réglés.
    Server,
    /// Nulle part : tout s'écrit.
    Off,
    /// Chaque usage à sa façon, réglé sous « Avancé ».
    Mixed,
}

fn place(config: &Config) -> Place {
    let local = &config.local;
    match (!local.speech.is_empty(), !local.voice.is_empty()) {
        (true, true) => return Place::Device,
        (false, false) => {}
        _ => return Place::Mixed,
    }
    match (
        !config.stt.address.is_empty(),
        !config.tts.address.is_empty(),
    ) {
        (true, true) => Place::Server,
        (false, false) if local.word.is_empty() && config.wake.address.is_empty() => Place::Off,
        _ => Place::Mixed,
    }
}

/// Règle toute la voix pour `place`. Dans l'appareil, chaque usage sans modèle prend le premier
/// proposé, et la voix celui de la langue.
fn arrange(config: &mut Config, place: Place) {
    let (language, local) = (config.language.clone(), &mut config.local);
    match place {
        Place::Device => {
            for kind in [Kind::Speech, Kind::Word] {
                let chosen = slot(local, kind);
                if let Some(model) = first_of(kind).filter(|_| chosen.is_empty()) {
                    model.clone_into(chosen);
                }
            }
            if local.voice.is_empty() {
                let voice = albertos_local::voice_for(&language, "");
                let voice = voice.or_else(|| first_of(Kind::Voice));
                voice.unwrap_or_default().clone_into(&mut local.voice);
            }
        }
        Place::Server => {
            local.speech.clear();
            local.voice.clear();
            // Sans serveur pour lui, le réveil reste dans l'appareil.
            if !config.wake.address.is_empty() {
                local.word.clear();
            }
        }
        Place::Off => {
            for kind in [Kind::Speech, Kind::Voice, Kind::Word] {
                slot(local, kind).clear();
            }
            config.stt.address.clear();
            config.tts.address.clear();
            config.wake.address.clear();
        }
        Place::Mixed => {}
    }
}

/// Règle toute la voix, et télécharge ce qui manque.
///
/// # Errors
///
/// Échoue si l'écriture échoue.
fn settle(control: &Control, place: Place) -> Result<(), Error> {
    control.change(|config| arrange(config, place))?;
    fetch_chosen(&control.config(), control.library());
    control.refresh_voice()
}

/// Où en est l'installation des modèles choisis : un texte et une part, négative si rien
/// n'avance.
fn installing(list: &[Entry], local: &Local) -> (String, f32) {
    let chosen = [&local.speech, &local.voice, &local.word];
    let chosen = list.iter().filter(|entry| chosen.contains(&&entry.id));
    let (mut all, mut done, mut running) = (0.0, 0.0, false);
    for entry in chosen {
        #[expect(clippy::cast_precision_loss, reason = "une barre, pas un compte")]
        let size = entry.size as f64;
        all += size;
        match &entry.state {
            Progress::Installed => done += size,
            Progress::Downloading { progress } => {
                running = true;
                done += size * f64::from(*progress);
            }
            Progress::Failed { message } => return (message.clone(), -1.0),
            Progress::Absent => {}
        }
    }
    if !running || all <= 0.0 {
        return (String::new(), -1.0);
    }
    #[expect(clippy::cast_possible_truncation, reason = "entre 0 et 1")]
    let part = (done / all) as f32;
    let size = tr!("{size} Mo", size = (all / 1e6).ceil());
    (downloading(part, &size), part)
}

/// Efface un modèle ; s'il était choisi, son usage revient au serveur.
///
/// # Errors
///
/// Échoue si le disque ou l'écriture refusent.
pub fn remove(control: &Control, id: &str) -> Result<(), Error> {
    control.change(|config| {
        for kind in [Kind::Speech, Kind::Voice, Kind::Word] {
            let chosen = slot(&mut config.local, kind);
            if chosen == id {
                chosen.clear();
            }
        }
        config.local.texts.remove(id);
    })?;
    // Les moteurs lâchent le fichier avant qu'il ne disparaisse.
    control.refresh_voice()?;
    control.library().remove(id)
}

/// Dit dans une notification qu'un modèle est prêt, ou n'a pas pu l'être : la personne n'a
/// pas à attendre devant la page.
pub fn announce(reminders: &Reminders, change: &Change) {
    let (id, title, body) = match change {
        Change::Ready { id, name } => (
            *id,
            tr!("{name} est prêt", name),
            tr!("Le modèle est installé et sert dès maintenant s’il est choisi.").to_owned(),
        ),
        Change::Failed { id, name, message } => (
            *id,
            tr!("{name} n’a pas pu être installé", name),
            tr!(
                "{message}. Touche-le dans Réglages > Voix et réveil pour reprendre.",
                message
            ),
        ),
        Change::Other => return,
    };
    let post = Post {
        module: "albertos".to_owned(),
        source: "AlbertOS".to_owned(),
        channel: "voice".to_owned(),
        topic: String::new(),
        id: id.to_owned(),
        title,
        body,
        ..Post::default()
    };
    if let Err(error) = reminders.display(&post, None, false) {
        tracing::warn!(%error, "{}", tr!("notification perdue"));
    }
}

/// Relie la page de la voix.
pub fn connect(window: &MainWindow, control: &Control) {
    let logic = window.global::<Logic>();
    // Fait le geste, montre une erreur, puis redessine la liste.
    let then = |work: fn(&Control, &str) -> Result<(), Error>| {
        let (window, control) = (window.as_weak(), control.clone());
        move |id: slint::SharedString| {
            if let Err(error) = work(&control, &id) {
                control.report(&error);
            }
            if let Some(window) = window.upgrade() {
                show(&window, &control);
            }
        }
    };
    logic.on_choose_local(then(choose));
    logic.on_remove_local(then(remove));
    logic.on_stop_local(then(|control, id| {
        control.library().stop(id);
        Ok(())
    }));
    logic.on_drop_local({
        let (window, control) = (window.as_weak(), control.clone());
        move |kind| {
            let kind = [Kind::Speech, Kind::Voice, Kind::Word]
                .get(usize::try_from(kind).unwrap_or(usize::MAX))
                .copied();
            let Some(kind) = kind else {
                return;
            };
            let result = control
                .change(|config| slot(&mut config.local, kind).clear())
                .and_then(|()| control.refresh_voice());
            if let Err(error) = result {
                control.report(&error);
            }
            if let Some(window) = window.upgrade() {
                show(&window, &control);
            }
        }
    });
    logic.on_place_voice({
        let (window, control) = (window.as_weak(), control.clone());
        move |index| {
            let place = match index {
                0 => Place::Device,
                1 => Place::Server,
                _ => Place::Off,
            };
            if let Err(error) = settle(&control, place) {
                control.report(&error);
            }
            if let Some(window) = window.upgrade() {
                show(&window, &control);
            }
        }
    });
    logic.on_pause_wake({
        let control = control.clone();
        move |paused| {
            if let Err(error) = control.pause_wake(paused) {
                control.report(&error);
            }
        }
    });
    logic.on_try_voice({
        let control = control.clone();
        move || {
            let control = control.clone();
            tokio::spawn(async move {
                let text = tr!("Bonjour, voici ma voix.");
                if let Err(error) = control.session().say(text).await {
                    control.report(&error);
                }
            });
        }
    });
}

/// Montre les modèles, et le mot à dire pour réveiller l'assistant.
pub fn show(window: &MainWindow, control: &Control) {
    let (config, state) = (control.config(), window.global::<State>());
    let mut list = control.library().list(&config.local.texts);
    // Les voix de la langue de l'appareil d'abord.
    let language = config.language.get(..2).unwrap_or_default();
    list.sort_by_key(|entry| entry.kind == Kind::Voice && entry.language != language);
    let word = list
        .iter()
        .find(|entry| entry.id == config.local.word && entry.state == Progress::Installed);
    state.set_wake_word(word.map_or_default(|entry| entry.name.clone()).into());
    let wakes = word.is_some() || !config.wake.address.is_empty();
    state.set_wake_possible(wakes);
    state.set_wake_paused(config.wake.paused || control.is_resting_deaf());
    let of = |kind| {
        let mut local = config.local.clone();
        let chosen = std::mem::take(slot(&mut local, kind));
        let entries = list.iter().filter(move |entry| entry.kind == kind);
        let rows = entries.map(move |entry| row(entry, entry.id == chosen));
        ModelRc::new(rows.collect::<VecModel<_>>())
    };
    state.set_voice_place(match place(&config) {
        Place::Device => 0,
        Place::Server => 1,
        Place::Off => 2,
        Place::Mixed => -1,
    });
    let (status, part) = installing(&list, &config.local);
    state.set_voice_status(status.into());
    state.set_voice_progress(part);
    state.set_local_speech(of(Kind::Speech));
    state.set_local_voices(of(Kind::Voice));
    state.set_local_words(of(Kind::Word));
    state.set_speech_served(!config.stt.address.is_empty());
    state.set_voice_served(!config.tts.address.is_empty());
    state.set_word_served(!config.wake.address.is_empty());
    state.set_speech_local(!config.local.speech.is_empty());
    state.set_voice_local(!config.local.voice.is_empty());
    state.set_word_local(!config.local.word.is_empty());
}

/// Message montré pendant l'installation.
fn downloading(progress: f32, size: &str) -> String {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "entre 0 et 100"
    )]
    let percent = (progress.clamp(0.0, 1.0) * 100.0) as u8;
    if percent == 100 {
        tr!("Vérification du fichier, encore un instant").to_owned()
    } else {
        tr!(
            "Téléchargement : {percent} % de {size}. Tu peux quitter cette page.",
            percent,
            size
        )
    }
}

fn row(entry: &Entry, chosen: bool) -> LocalModel {
    let size = tr!("{size} Mo", size = entry.size.div_ceil(1_000_000));
    let language = match entry.language.as_str() {
        "" => "",
        "fr" => tr!("français"),
        "en" => tr!("anglais"),
        "es" => tr!("espagnol"),
        "it" => tr!("italien"),
        "pt" => tr!("portugais"),
        other => other,
    };
    let own = if entry.own {
        tr!("ajouté par toi")
    } else {
        ""
    };
    let parts = [language, own, &size, &entry.license];
    let parts: Vec<&str> = parts.into_iter().filter(|part| !part.is_empty()).collect();
    let mut status = String::new();
    let (progress, message) = match &entry.state {
        Progress::Downloading { progress } => {
            status = downloading(*progress, &size);
            (*progress, String::new())
        }
        Progress::Failed { message } => (-1.0, message.clone()),
        Progress::Absent | Progress::Installed => (-1.0, String::new()),
    };
    LocalModel {
        id: entry.id.as_str().into(),
        name: entry.name.as_str().into(),
        about: parts.join(" · ").into(),
        chosen,
        installed: entry.state == Progress::Installed,
        progress,
        status: status.into(),
        message: message.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn un_seul_choix_regle_toute_la_voix() {
        for (language, voice) in [("fr", "fr_"), ("en", "en_"), ("pt", "pt_"), ("de", "")] {
            let mut config = Config::default();
            language.clone_into(&mut config.language);
            arrange(&mut config, Place::Device);
            assert_eq!(place(&config), Place::Device);
            assert!(config.local.voice.starts_with(voice) && !config.local.word.is_empty());
            // Ce qui était déjà choisi reste.
            "autre".clone_into(&mut config.local.voice);
            arrange(&mut config, Place::Device);
            assert_eq!(config.local.voice, "autre");
            "serveur:10300".clone_into(&mut config.stt.address);
            "serveur:10200".clone_into(&mut config.tts.address);
            arrange(&mut config, Place::Server);
            assert_eq!(place(&config), Place::Server);
            assert_ne!(config.local.word, "");
            arrange(&mut config, Place::Off);
            assert_eq!(place(&config), Place::Off);
        }
    }

    #[test]
    fn la_voix_suit_la_langue() {
        let config = |language: &str, voice: &str| Config {
            language: language.to_owned(),
            local: Local {
                voice: voice.to_owned(),
                word: "own_ok_albert".to_owned(),
                ..Local::default()
            },
            ..Config::default()
        };
        let (french, italian) = ("fr_FR-siwis-medium", "it_IT-paola-medium");
        for (language, voice, expected) in [
            ("it", french, italian),
            // Sans voix dans cette langue, celle d'avant reste.
            ("de", french, french),
            ("fr", french, french),
            // Choisie en même temps que la langue, elle est respectée.
            ("it", "es_ES-davefx-medium", "es_ES-davefx-medium"),
            ("it", "", ""),
        ] {
            let mut after = config(language, voice);
            follow_language(&config("fr", french), &mut after);
            assert_eq!(after.local.voice, expected, "{language}");
            assert_eq!(after.local.word, "own_ok_albert");
        }
    }
}
