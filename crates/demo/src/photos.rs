//! Photographies de chaque écran, pour les plaquettes.

use std::path::Path;
use std::time::Duration;

use albertos_core::reminder::{Action, Repeat};
use albertos_core::{Event, Phase, clock};
use albertos_face::{Face, Mood};
use albertos_ui::{Logic, Page, Section, State, UpdateStep, WelcomeStep};
use anyhow::{Context, ensure};
use jiff::ToSpan;
use slint::{ComponentHandle, Rgb8Pixel};
use tokio::runtime::Runtime;

use crate::camera::{Camera, update};
use crate::music;
use crate::scenario::CASES;
use crate::stage::Stage;

/// Écran courant et plus petit écran, deux points par unité pour l'impression.
const NORMAL: (u32, u32) = (2_560, 1_440);
const SMALL: (u32, u32) = (1_600, 960);
/// Petit écran allongé, où une réponse entière tient sans défiler.
const TALL: (u32, u32) = (1_600, 1_900);
const SCALE: f32 = 2.0;
/// Colonne de la conversation sur l'écran allongé.
const THREAD: (usize, usize, usize, usize) = (590, 206, 980, 1_690);
/// Milieu du panneau de la voix sur l'écran courant, où se trouve la tête.
const AXIS: usize = 372;

/// Photographie tout dans `folder`.
pub fn shoot(runtime: &Runtime, stage: Stage, folder: &Path) -> anyhow::Result<()> {
    std::fs::create_dir_all(folder)?;
    let mut camera = Camera::new(runtime, stage, NORMAL, SCALE)?;
    let mut album = Album { folder };
    album.take(&mut camera, "repos")?;
    for (rank, name) in [(1, "energie"), (2, "journee")] {
        camera.ui.global::<Logic>().invoke_show_board(rank);
        album.take(&mut camera, &format!("page-{name}"))?;
    }
    camera.ui.global::<Logic>().invoke_show_board(0);
    camera.skip(Duration::from_secs(1));

    let shown = [
        ("meteo", CASES[0].ask),
        ("energie", CASES[1].ask),
        ("pieces", CASES[2].ask),
        ("agenda", CASES[3].ask),
        ("camera", CASES[4].ask),
        ("boutons", CASES[5].ask),
        ("ambiance", CASES[6].ask),
        ("accord", CASES[7].ask),
        ("recette", CASES[8].ask),
    ];
    for (name, ask) in shown {
        let events = camera.ask(ask)?;
        camera.apply(Event::Phase(Phase::Listening));
        camera.apply(Event::Phase(Phase::Thinking));
        for event in events {
            match event {
                Event::Phase(Phase::Idle) => {
                    // La réponse est photographiée pendant qu'elle est dite.
                    camera.apply(Event::Phase(Phase::Speaking));
                    camera.apply(Event::Level(0.8));
                    camera.skip(Duration::from_millis(200));
                    camera.apply(Event::Level(0.8));
                    album.take(&mut camera, &format!("conversation-{name}"))?;
                    camera.apply(Event::Phase(Phase::Idle));
                }
                Event::Phase(_) | Event::Level(_) => {}
                other => camera.apply(other),
            }
        }
        let ui = camera.ui.as_weak().unwrap();
        camera.view.borrow_mut().leave_talk(&ui);
        camera.stage.control.leave_talk();
        camera.skip(Duration::from_secs(1));
    }

    let ui = camera.ui.as_weak().unwrap();
    ui.global::<Logic>().invoke_open_media();
    album.take(&mut camera, "media-sources")?;
    music::play(&ui, 0.0, true);
    album.take(&mut camera, "media-lecteur")?;
    ui.global::<Logic>().invoke_leave_media();
    album.take(&mut camera, "media-rappel")?;
    music::stop(&ui);

    settings(&mut camera, &mut album)?;
    for theme in [
        "foret",
        "amethyste",
        "braise",
        "framboise",
        "clair",
        "clairiere",
        "petale",
        "ocean",
    ] {
        camera
            .stage
            .control
            .change(|config| theme.clone_into(&mut config.display.theme))?;
        album.take(&mut camera, &format!("theme-{theme}"))?;
    }
    notices(&mut camera, &mut album)?;
    faces(&mut camera, &album)?;

    camera.resize(SMALL, SCALE);
    album.take(&mut camera, "petit-repos")?;
    let events = camera.ask(CASES[3].ask)?;
    for event in events {
        if !matches!(event, Event::Phase(_) | Event::Level(_)) {
            camera.apply(event);
        }
    }
    album.take(&mut camera, "petit-conversation")?;
    camera.view.borrow_mut().leave_talk(&ui);
    welcome(&mut camera, &mut album)?;

    // Les blocs seuls, dans une colonne étroite : lisibles une fois imprimés.
    camera.resize(TALL, SCALE);
    for (name, ask) in shown {
        camera.view.borrow_mut().leave_talk(&ui);
        camera.skip(Duration::from_secs(1));
        for event in camera.ask(ask)? {
            if matches!(event, Event::Widgets { .. }) {
                camera.apply(event);
            }
        }
        album.crop(&mut camera, &format!("bloc-{name}"), THREAD)?;
    }
    Ok(())
}

/// Chaque page de réglages que montrent les documents.
fn settings(camera: &mut Camera, album: &mut Album) -> anyhow::Result<()> {
    let ui = camera.ui.as_weak().unwrap();
    let screen = ui.global::<State>();
    screen.set_page(Page::Settings);
    for (name, section) in [
        ("accueil", Section::Start),
        ("applications", Section::Modules),
        ("widgets", Section::Widgets),
        ("notifications", Section::Notices),
        ("son", Section::Sound),
        ("voix", Section::Voice),
        ("themes", Section::Themes),
        ("reseau", Section::Network),
        ("mise-a-jour", Section::Update),
        ("a-propos", Section::About),
    ] {
        screen.set_section(section);
        ui.global::<Logic>().invoke_opened(section);
        if section == Section::Update {
            update(&ui, UpdateStep::Downloading, 0.62);
        }
        album.take(camera, &format!("reglages-{name}"))?;
    }
    screen.set_page(Page::Home);
    Ok(())
}

/// Minuteur, notifications et widgets que l'on déplace.
fn notices(camera: &mut Camera, album: &mut Album) -> anyhow::Result<()> {
    let ui = camera.ui.as_weak().unwrap();
    let state = ui.global::<State>();
    let control = camera.stage.control.clone();
    let reminders = control.alarms().clone();
    // La porte photographiée plus tôt attend encore une réponse.
    control.press("Maison", "cancel");
    reminders.start_timer("Pâtes", Duration::from_secs(8 * 60 + 40))?;
    let due = clock::now().checked_add(14.hours())?;
    reminders.remind("Sortir les poubelles", &due, Repeat::Weekly)?;
    let due = clock::now().checked_add(1.hours())?;
    let request = "Portes, fenêtres et températures";
    reminders.schedule("Vérifier la maison", request, &due, Repeat::Every(60))?;
    for (id, count) in [("meeting", 4), ("mail", 5)] {
        control.modules().action("Maison", id);
        for _ in 0..100 {
            if reminders.list().len() >= count {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    camera.skip(Duration::from_millis(500));
    let list = reminders.list();
    camera.apply(Event::Reminders(list.clone()));
    let mail = list.iter().find(|item| item.title.contains("Contrat"));
    camera.apply(Event::Rang(mail.context("courriel absent")?.clone()));
    album.take(camera, "notif-banniere")?;
    state.set_shade(true);
    album.take(camera, "notif-volet")?;
    state.set_shade(false);
    for item in list {
        reminders.act(item.id, Action::Dismiss)?;
    }
    camera.skip(Duration::from_millis(500));

    ui.global::<Logic>().invoke_edit_home(true);
    album.take(camera, "edition")?;
    ui.global::<Logic>().invoke_edit_home(false);
    ui.global::<Logic>().invoke_open_history();
    album.take(camera, "historique")?;
    state.set_page(Page::Home);
    Ok(())
}

/// Étapes du premier démarrage.
fn welcome(camera: &mut Camera, album: &mut Album) -> anyhow::Result<()> {
    let ui = camera.ui.as_weak().unwrap();
    let state = ui.global::<State>();
    state.set_page(Page::Welcome);
    for (name, step) in [
        ("langue", WelcomeStep::Language),
        ("profil", WelcomeStep::Person),
        ("fin", WelcomeStep::Finish),
    ] {
        state.set_welcome_step(step);
        if step == WelcomeStep::Person {
            state.set_section(Section::Profiles);
            ui.global::<Logic>().invoke_opened(Section::Profiles);
        }
        if step == WelcomeStep::Finish {
            albertos::welcome::show_pairing(&ui, "https://192.168.1.42:8080");
            state.set_admin_ready(true);
        }
        album.take(camera, &format!("accueil-{name}"))?;
    }
    state.set_page(Page::Home);
    Ok(())
}

/// Carré qui entoure la tête, halo compris, mesuré sur l'image : la disposition de
/// l'écran peut changer.
fn head(pixels: &[Rgb8Pixel], width: usize) -> anyhow::Result<(usize, usize, usize, usize)> {
    let column: Vec<Rgb8Pixel> = pixels.chunks(width).map(|line| line[AXIS]).collect();
    // Le fond du panneau sépare l'heure, la tête, l'état et les boutons.
    let mut top = 0;
    let mut runs = Vec::new();
    for part in column.chunk_by(|first, second| {
        let panel = column[column.len() / 8];
        (*first == panel) == (*second == panel)
    }) {
        if part[0] != column[column.len() / 8] {
            runs.push((part.len(), top));
        }
        top += part.len();
    }
    let (side, top) = runs.into_iter().max().unwrap_or_default();
    ensure!(
        (300..700).contains(&side) && side / 2 <= AXIS,
        "tête introuvable dans l'image : {side} pixels"
    );
    Ok((AXIS - side / 2, top, side, side))
}

/// Un visage par moment de la vie de l'assistant.
fn faces(camera: &mut Camera, album: &Album) -> anyhow::Result<()> {
    let ui = camera.ui.as_weak().unwrap();
    let (width, _) = camera.size();
    let place = head(camera.frame(), width)?;
    for (mood, phase, millis) in [
        (Mood::Idle, Phase::Idle, 700),
        (Mood::Listening, Phase::Listening, 900),
        (Mood::Thinking, Phase::Thinking, 1_300),
        (Mood::Speaking, Phase::Speaking, 900),
        (Mood::Happy, Phase::Idle, 900),
        (Mood::Wary, Phase::Idle, 1_500),
        (Mood::Loving, Phase::Idle, 1_500),
        (Mood::Winking, Phase::Idle, 750),
        (Mood::Dizzy, Phase::Idle, 1_200),
        (Mood::Smug, Phase::Idle, 1_600),
        (Mood::Asleep, Phase::Idle, 3_400),
        (Mood::Sad, Phase::Error, 900),
    ] {
        if phase == Phase::Error {
            // Sans message à lire, une erreur se referme aussitôt.
            camera.apply(Event::Failure(String::new()));
        }
        camera.apply(Event::Phase(phase));
        camera.skip(Duration::from_secs(1));
        let mut face = Face::new(1);
        face.set_mood(mood, Duration::ZERO);
        let eyes = face.draw(Duration::from_millis(millis));
        let screen = ui.global::<State>();
        screen.set_page(Page::Home);
        let pixels = camera.still(|| {
            screen.set_eye_left(eyes.left.as_str().into());
            screen.set_eye_right(eyes.right.as_str().into());
        });
        let name = format!("visage-{mood:?}").to_lowercase();
        album.save(&name, pixels, place)?;
        let view = std::rc::Rc::clone(&camera.view);
        view.borrow_mut().leave_talk(&ui);
    }
    camera.apply(Event::Phase(Phase::Idle));
    Ok(())
}

struct Album<'a> {
    folder: &'a Path,
}

impl Album<'_> {
    fn take(&mut self, camera: &mut Camera, name: &str) -> anyhow::Result<()> {
        camera.skip(Duration::from_millis(1_500));
        let (width, height) = camera.size();
        self.save(name, camera.frame(), (0, 0, width, height))
    }

    fn crop(
        &mut self,
        camera: &mut Camera,
        name: &str,
        place: (usize, usize, usize, usize),
    ) -> anyhow::Result<()> {
        camera.skip(Duration::from_millis(1_500));
        self.save(name, camera.frame(), place)
    }

    /// Enregistre la partie `x, y, largeur, hauteur` de l'image, sans le vide du bas.
    fn save(
        &self,
        name: &str,
        pixels: &[Rgb8Pixel],
        (x, y, width, height): (usize, usize, usize, usize),
    ) -> anyhow::Result<()> {
        let row = usize::try_from(match pixels.len() {
            3_686_400 => NORMAL.0,
            _ => SMALL.0,
        })?;
        let lines = pixels.chunks(row).skip(y).take(height);
        let mut lines: Vec<&[Rgb8Pixel]> = lines.map(|line| &line[x..x + width]).collect();
        if name.starts_with("bloc-") {
            let empty = |line: &&[Rgb8Pixel]| line.iter().all(|pixel| *pixel == line[0]);
            let end = lines.iter().rposition(|line| !empty(line));
            lines.truncate(end.map_or(1, |end| end + 1));
        }
        let height = lines.len();
        let bytes: Vec<u8> = lines
            .into_iter()
            .flatten()
            .flat_map(|pixel| [pixel.r, pixel.g, pixel.b])
            .collect();
        let path = self.folder.join(format!("{name}.png"));
        let (width, height) = (u32::try_from(width)?, u32::try_from(height)?);
        image::save_buffer(path, &bytes, width, height, image::ColorType::Rgb8)?;
        Ok(())
    }
}
