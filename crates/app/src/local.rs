//! Voix dans l'appareil : modèles à choisir et à télécharger, à l'écran.

use std::sync::Arc;

use albertos_admin::Backend;
use albertos_core::Error;
use albertos_core::config::{Config, Local};
use albertos_core::reminder::{Post, Reminders};
use albertos_core::voice::Voice;
use albertos_i18n::tr;
use albertos_local::{Change, Engines, Entry, Kind, Library, State as Progress};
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
    state.set_wake_paused(config.wake.paused);
    let of = |kind| {
        let mut local = config.local.clone();
        let chosen = std::mem::take(slot(&mut local, kind));
        let entries = list.iter().filter(move |entry| entry.kind == kind);
        let rows = entries.map(move |entry| row(entry, entry.id == chosen));
        ModelRc::new(rows.collect::<VecModel<_>>())
    };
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
