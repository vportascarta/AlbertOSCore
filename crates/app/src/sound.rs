//! Choix et essai du micro et du haut-parleur.

use albertos_admin::Backend;
use albertos_core::config::Audio;
use albertos_core::voice::{Command, Lane};
use albertos_core::volume::{Change, Target};
use albertos_core::{Event, MicrophoneTest};
use albertos_i18n::tr;
use albertos_ui::{Logic, MainWindow, SoundLevel, SoundPort, SoundStep, State};
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};
use tokio::sync::mpsc;

use crate::audio::{Direction, devices, renamed};
use crate::control::Control;

/// Relie la page du son à `control` ; l'essai du micro passe par `commands`, qui le lui
/// réserve.
pub fn connect(window: &MainWindow, control: &Control, commands: &mpsc::Sender<Command>) {
    let logic = window.global::<Logic>();
    logic.on_list_sound({
        let (window, control) = (window.as_weak(), control.clone());
        move || list(&window, &control)
    });
    connect_choices(&logic, window, control);
    logic.on_music_apart({
        let (window, control) = (window.as_weak(), control.clone());
        move |apart| {
            let mut audio = control.config().audio;
            audio.music_apart = apart;
            // Le premier choix est celui qui est montré.
            if audio.music_output.is_empty() {
                "default".clone_into(&mut audio.music_output);
            }
            if let Err(error) = control.choose_audio(audio) {
                control.report(&error);
            }
            list(&window, &control);
        }
    });
    logic.on_choose_volume({
        let (window, control) = (window.as_weak(), control.clone());
        move |level, value| {
            let value = u8::try_from(value.clamp(0, 100)).unwrap_or(100);
            let result = if let Some((target, _)) = lane(level) {
                control.set_volume(target, Change::To(value)).map(drop)
            } else {
                let mut audio = control.config().audio;
                if level == SoundLevel::Line {
                    audio.line_volume = value;
                } else {
                    audio.input_volume = value;
                }
                control.choose_audio(audio)
            };
            if let Err(error) = result {
                control.report(&error);
            }
            if let Some(window) = window.upgrade() {
                show_volumes(&window, &control);
            }
        }
    });
    logic.on_test_speaker({
        let (window, control) = (window.as_weak(), control.clone());
        // L'interface tourne dans le contexte de tokio.
        move |level| {
            // Le micro n'a rien à faire entendre.
            let Some((_, lane)) = lane(level) else {
                return;
            };
            step(&window, SoundStep::Playing, "");
            let (window, session) = (window.clone(), control.session().clone());
            tokio::spawn(async move {
                match session.sample(lane).await {
                    Ok(()) => step(&window, SoundStep::Played, ""),
                    Err(error) => step(&window, SoundStep::Failed, error.message()),
                }
            });
        }
    });
    logic.on_test_microphone({
        let (window, commands) = (window.as_weak(), commands.clone());
        move || {
            step(&window, SoundStep::Listening, "");
            // Pleine, la file contient déjà de quoi occuper le micro.
            drop(commands.try_send(Command::TestMicrophone));
        }
    });
}

/// Choix du micro, des haut-parleurs et de l'entrée ligne.
fn connect_choices(logic: &Logic<'_>, window: &MainWindow, control: &Control) {
    logic.on_choose_sound({
        let (window, control) = (window.as_weak(), control.clone());
        move |port, index| {
            let Some(window) = window.upgrade() else {
                return;
            };
            let state = window.global::<State>();
            let ids = match port {
                SoundPort::Microphone => state.get_sound_input_ids(),
                SoundPort::Line => state.get_sound_line_ids(),
                SoundPort::Speaker | SoundPort::Music => state.get_sound_output_ids(),
            };
            let id = usize::try_from(index)
                .ok()
                .and_then(|row| ids.row_data(row));
            let Some(id) = id else {
                return;
            };
            let mut audio = control.config().audio;
            match port {
                SoundPort::Microphone => {
                    audio.input = id.into();
                    state.set_sound_input(index);
                }
                SoundPort::Speaker => {
                    audio.output = id.into();
                    state.set_sound_output(index);
                }
                SoundPort::Music => {
                    audio.music_output = id.into();
                    state.set_sound_music_output(index);
                }
                SoundPort::Line => {
                    audio.line_input = id.into();
                    state.set_sound_line(index);
                }
            }
            state.set_sound_step(SoundStep::Idle);
            if let Err(error) = control.choose_audio(audio) {
                control.report(&error);
            }
        }
    });
}

/// Montre l'avancement d'un essai du micro.
pub fn show(window: &MainWindow, event: &Event) {
    let Event::Microphone(test) = event else {
        return;
    };
    let state = window.global::<State>();
    let (step, message) = match test {
        MicrophoneTest::Level(level) => {
            state.set_sound_level(*level);
            (SoundStep::Listening, "")
        }
        MicrophoneTest::Replaying => (SoundStep::Replaying, ""),
        MicrophoneTest::Done => (SoundStep::Heard, ""),
        MicrophoneTest::Silent => (SoundStep::Silent, ""),
        MicrophoneTest::Failed(message) => (SoundStep::Failed, message.as_str()),
    };
    if step != SoundStep::Listening {
        state.set_sound_level(0.0);
    }
    state.set_sound_step(step);
    state.set_sound_message(message.into());
}

fn step(window: &slint::Weak<MainWindow>, step: SoundStep, message: &str) {
    let message = message.to_owned();
    // L'interface a pu se fermer pendant le son.
    drop(window.upgrade_in_event_loop(move |window| {
        let state = window.global::<State>();
        state.set_sound_level(0.0);
        state.set_sound_step(step);
        state.set_sound_message(message.into());
    }));
}

/// Volume réglé par un curseur, et la voie qui le fait entendre ; rien pour le micro.
fn lane(level: SoundLevel) -> Option<(Target, Lane)> {
    match level {
        SoundLevel::General => Some((Target::General, Lane::Test)),
        SoundLevel::Voice => Some((Target::Voice, Lane::Voice)),
        SoundLevel::Notices => Some((Target::Notices, Lane::Notice)),
        SoundLevel::Music => Some((Target::Music, Lane::Music)),
        SoundLevel::Microphone | SoundLevel::Line => None,
    }
}

/// Montre les volumes enregistrés.
pub fn show_volumes(window: &MainWindow, control: &Control) {
    let audio = control.config().audio;
    let state = window.global::<State>();
    state.set_sound_input_volume(audio.input_volume.into());
    state.set_sound_output_volume(audio.output_volume.into());
    state.set_sound_voice_volume(audio.voice_volume.into());
    state.set_sound_notice_volume(audio.notice_volume.into());
    state.set_sound_music_volume(audio.music_volume.into());
    state.set_sound_line_volume(audio.line_volume.into());
    state.set_sound_apart(audio.music_apart);
}

/// Relit les périphériques sur un autre fil : interroger ALSA prend du temps.
fn list(window: &slint::Weak<MainWindow>, control: &Control) {
    if let Some(window) = window.upgrade() {
        show_volumes(&window, control);
    }
    let (window, audio) = (window.clone(), control.config().audio);
    std::thread::spawn(move || {
        let known = devices(Direction::Input);
        let lines = lines(&known, &audio);
        let inputs = offered(known, &audio.input);
        let outputs = devices(Direction::Output);
        let music = offered(outputs.clone(), &audio.music_output);
        let outputs = offered(outputs, &audio.output);
        drop(window.upgrade_in_event_loop(move |window| {
            let state = window.global::<State>();
            let (ids, names, chosen) = inputs;
            state.set_sound_input_ids(model(ids));
            state.set_sound_inputs(model(names));
            state.set_sound_input(chosen);
            // La liste est la même pour les deux ; un choix débranché n'est que dans la sienne.
            let (mut ids, mut names, chosen) = outputs;
            let (others, labels, music) = music;
            let wanted = usize::try_from(music)
                .ok()
                .and_then(|rank| others.get(rank));
            let place = ids.iter().position(|id| Some(id) == wanted);
            let place = place.unwrap_or_else(|| {
                ids.extend(others.last().cloned());
                names.extend(labels.last().cloned());
                ids.len() - 1
            });
            state.set_sound_output_ids(model(ids));
            state.set_sound_outputs(model(names));
            state.set_sound_output(chosen);
            state.set_sound_music_output(i32::try_from(place).unwrap_or(0));
            let (ids, names, chosen) = lines;
            state.set_sound_line_ids(model(ids));
            state.set_sound_lines(model(names));
            state.set_sound_line(chosen);
            state.set_sound_step(SoundStep::Idle);
        }));
    });
}

/// Prises proposées comme entrée ligne : aucune, puis celles dont Albert ne se sert pas. Une
/// carte n'accepte qu'un programme, et le choix du système peut être le micro.
fn lines(known: &[(String, String)], audio: &Audio) -> (Vec<String>, Vec<String>, i32) {
    let mut free: Vec<(String, String)> = known.to_vec();
    free.retain(|(id, _)| *id != "default" && *id != audio.input);
    free.insert(0, (String::new(), tr!("Aucune").to_owned()));
    if !audio.line_input.is_empty() {
        return offered(free, &audio.line_input);
    }
    let (ids, names) = free.into_iter().unzip();
    (ids, names, 0)
}

/// Identifiants, noms et rang du choix actuel, qui reste proposé même débranché.
fn offered(mut devices: Vec<(String, String)>, current: &str) -> (Vec<String>, Vec<String>, i32) {
    let current = &renamed(current, &devices);
    let current = if current.is_empty() {
        "default"
    } else {
        current
    };
    let rank = devices
        .iter()
        .position(|(id, _)| id == current)
        .unwrap_or_else(|| {
            devices.push((current.to_owned(), tr!("{current} (absent)", current)));
            devices.len() - 1
        });
    let (ids, names) = devices.into_iter().unzip();
    (ids, names, i32::try_from(rank).unwrap_or(0))
}

fn model(texts: Vec<String>) -> ModelRc<SharedString> {
    let texts = texts.into_iter().map(SharedString::from);
    ModelRc::new(texts.collect::<VecModel<_>>())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn garde_un_choix_debranche() {
        let known = || vec![("default".to_owned(), "Choix du système".to_owned())];
        assert_eq!(offered(known(), "").2, 0);
        let (ids, names, rank) = offered(known(), "plughw:CARD=USB,DEV=0");
        assert_eq!((ids.len(), rank), (2, 1));
        assert!(names[1].contains("absent"));
        assert_eq!(offered(Vec::new(), "").0, ["default"]);
    }
}
