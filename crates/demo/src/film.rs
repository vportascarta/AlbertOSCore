//! Film d'une conversation : la vraie interface, un doigt et des légendes.

use std::fmt::Write as _;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use albertos_core::reminder::{self, Action, Kind, State as Progress};
use albertos_core::{Event, Phase};
use albertos_ui::{Logic, Section, State, UpdateStep};
use anyhow::{Context, ensure};
use slint::{ComponentHandle, Rgb8Pixel};
use tokio::runtime::Runtime;

use crate::camera::{Camera, RATE, update};
use crate::music;
use crate::services::loudness;
use crate::stage::Stage;

/// Image du film et place de l'écran filmé.
const FILM: (usize, usize) = (1_920, 1_080);
const SCREEN: (usize, usize) = (1_600, 900);
const PLACE: (usize, usize) = (160, 40);
const SCALE: f32 = 1.25;
/// Cadre de l'appareil et arrondi de son écran.
const BEZEL: f32 = 14.0;
const CORNER: f32 = 22.0;
const BACK: [f32; 3] = [6.0, 9.0, 14.0];
const FRAME: [f32; 3] = [44.0, 52.0, 66.0];

/// Mots dits par seconde.
const PACE: f32 = 3.0;

// Boutons, en coordonnées de l'interface (1280 × 720).
const TALK: (f32, f32) = (186.0, 602.0);
const MEDIA: (f32, f32) = (146.0, 656.0);
const HISTORY: (f32, f32) = (225.0, 656.0);
const SETTINGS: (f32, f32) = (304.0, 656.0);
/// Premier favori de la page Média.
const FAVORITE: (f32, f32) = (900.0, 373.0);
const CLOSE: (f32, f32) = (1_198.0, 42.0);
const BACK_HOME: (f32, f32) = (75.0, 42.0);
const FACE: (f32, f32) = (186.0, 330.0);
/// Oreille sous le visage, qui coupe le mot de réveil.
const EAR: (f32, f32) = (314.0, 501.0);
// Salon de la page de repos : lampe du canapé et curseur du plafonnier.
const SOFA: (f32, f32) = (411.0, 361.0);
const DIMMER: ((f32, f32), (f32, f32)) = ((648.0, 244.0), (752.0, 244.0));
/// Doigt qui tourne la page.
const SWIPE: ((f32, f32), (f32, f32)) = ((1_130.0, 560.0), (560.0, 560.0));
const FIRST_PAGE: (f32, f32) = (778.0, 705.0);
// Menu des réglages : une seule section est dépliée à la fois, ce qui déplace les suivantes.
/// « Écran », quand « Assistant » est déplié.
const MENU_SCREEN: (f32, f32) = (100.0, 647.0);
/// La même, quand « Applications » est déplié, puis quand « Famille » l'est.
const MENU_SCREEN_LOW: (f32, f32) = (100.0, 595.0);
const MENU_SCREEN_MID: (f32, f32) = (100.0, 543.0);
/// La même, une fois dépliée : le doigt la replie.
const MENU_SCREEN_OPEN: (f32, f32) = (100.0, 380.0);
/// « Activité », puis « Appareil », quand « Écran » est déplié.
const MENU_FAMILY: (f32, f32) = (100.0, 328.0);
const MENU_DEVICE: (f32, f32) = (100.0, 484.0);
/// « Assistant », quand une autre section est dépliée.
const MENU_ASSISTANT: (f32, f32) = (100.0, 224.0);
// Pages, une fois leur section dépliée.
const MENU_APPS: (f32, f32) = (110.0, 276.0);
const NAV_APPS: (f32, f32) = (150.0, 328.0);
const NAV_WIDGETS: (f32, f32) = (150.0, 432.0);
const NAV_THEMES: (f32, f32) = (130.0, 484.0);
const NAV_NOTICES: (f32, f32) = (150.0, 484.0);
const NAV_SOUND: (f32, f32) = (130.0, 588.0);
const NAV_VOICE: (f32, f32) = (150.0, 328.0);
const NAV_UPDATE: (f32, f32) = (150.0, 588.0);
const THEME_AMETHYST: (f32, f32) = (1_110.0, 149.0);
const THEME_LIGHT: (f32, f32) = (1_110.0, 284.0);
const THEME_OCEAN: (f32, f32) = (480.0, 149.0);
/// « Déverrouiller », une fois la réponse affichée.
const CONFIRM: (f32, f32) = (818.0, 540.0);
const INSTALL: (f32, f32) = (1_175.0, 156.0);
/// Premier bouton d'une bannière, avec et sans texte sous le titre.
const BANNER_OK: (f32, f32) = (384.0, 132.0);
const BANNER_STOP: (f32, f32) = (392.0, 112.0);
const PILLS: (f32, f32) = (110.0, 96.0);
const SHADE_CLOSE: (f32, f32) = (883.0, 42.0);
const MOVE_WIDGETS: (f32, f32) = (1_129.0, 560.0);
const MOVED: ((f32, f32), (f32, f32)) = ((520.0, 170.0), (1_040.0, 330.0));
const MOVE_DONE: (f32, f32) = (1_198.0, 42.0);
const FIRST_TALK: (f32, f32) = (700.0, 181.0);

struct Film<'a> {
    camera: Camera<'a>,
    encoder: Child,
    /// Image fixe : fond et cadre.
    backdrop: Vec<u8>,
    /// Part visible de l'écran en chaque point, pour ses coins ronds.
    mask: Vec<f32>,
    picture: Vec<u8>,
    frames: u32,
    /// Visibilité de l'appareil, pour le fondu d'ouverture et de fin.
    light: f32,
    /// Doigt : place et force.
    finger: Option<((f32, f32), f32)>,
    /// Voix en cours : ce qui fait bouger l'onde et le visage.
    voice: bool,
    captions: Vec<(f32, String, String)>,
    /// Départ du minuteur, dans le temps du film.
    started: Option<f32>,
}

/// Filme la démonstration dans `target`.
pub fn shoot(runtime: &Runtime, stage: Stage, target: &Path) -> anyhow::Result<()> {
    let (width, height) = (u32::try_from(SCREEN.0)?, u32::try_from(SCREEN.1)?);
    let camera = Camera::new(runtime, stage, (width, height), SCALE)?;
    let raw = target.with_extension("brut.mp4");
    let encoder = Command::new("ffmpeg")
        .args([
            "-y",
            "-loglevel",
            "error",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "rgb24",
        ])
        .args([
            "-s",
            &format!("{}x{}", FILM.0, FILM.1),
            "-r",
            &RATE.to_string(),
        ])
        .args([
            "-i", "-", "-c:v", "libx264", "-preset", "veryfast", "-crf", "10",
        ])
        .arg(&raw)
        .stdin(Stdio::piped())
        .spawn()
        .context("ffmpeg est introuvable")?;
    let mut film = Film {
        camera,
        encoder,
        backdrop: backdrop(),
        mask: mask(),
        picture: Vec::new(),
        frames: 0,
        light: 0.0,
        finger: None,
        voice: false,
        captions: Vec::new(),
        started: None,
    };
    film.play()?;
    film.finish(&raw, target)
}

impl Film<'_> {
    fn play(&mut self) -> anyhow::Result<()> {
        // Laisse l'interface s'installer avant de filmer.
        self.camera.skip(Duration::from_secs(1));
        self.caption(
            "AlbertOS",
            "L’assistant vocal de la maison, sans nuage obligatoire",
        );
        self.wait(2.6)?;
        self.fade(1.0)?;
        self.caption(
            "Un écran au mur",
            "La maison pièce par pièce, et un visage qui t’attend",
        );
        self.wait(3.4)?;
        self.house()?;

        self.tap(TALK)?;
        self.caption(
            "Tu parles, il écoute",
            "Avec tes propres services, tout reste sur ton réseau",
        );
        self.converse("Quel temps fait-il ce matin ?")?;
        self.wait(1.6)?;
        self.tap(TALK)?;
        self.caption(
            "Tableaux, graphiques, images…",
            "Les valeurs affichées viennent de l’application, pas du modèle",
        );
        self.converse("Qui est à la porte ?")?;
        self.wait(1.8)?;
        self.tap(TALK)?;
        self.caption(
            "Rien de sensible sans ton accord",
            "Seul ton doigt peut confirmer, pas le modèle",
        );
        self.converse("Déverrouille la porte d’entrée.")?;
        self.wait(1.4)?;
        self.tap(CONFIRM)?;
        self.wait(2.4)?;
        self.tap(CLOSE)?;
        self.caption(
            "Retour au calme",
            "La porte est déverrouillée, la tuile le montre",
        );
        self.wait(2.6)?;

        self.listen()?;
        self.remember()?;
        self.arrange()?;

        // Repliée, la section laisse voir la dernière du menu.
        self.unfold(MENU_SCREEN_OPEN, "")?;
        self.unfold(MENU_DEVICE, "appareil")?;
        self.open(NAV_UPDATE, Section::Update)?;
        self.caption(
            "Des mises à jour prudentes",
            "Signées, installées à côté, et annulées si elles ne tiennent pas",
        );
        self.wait(1.4)?;
        let ui = self.camera.ui.as_weak();
        self.camera.ui.global::<Logic>().on_install_update(move || {
            if let Some(ui) = ui.upgrade() {
                update(&ui, UpdateStep::Downloading, 0.0);
            }
        });
        self.tap(INSTALL)?;
        ensure!(
            self.camera.ui.global::<State>().get_update().step == UpdateStep::Downloading,
            "le doigt n'a pas lancé l'installation : corrige INSTALL dans film.rs"
        );
        for step in 1..=60_u8 {
            update(
                &self.camera.ui,
                UpdateStep::Downloading,
                f32::from(step) / 60.0,
            );
            self.shot()?;
        }
        update(&self.camera.ui, UpdateStep::Installing, 1.0);
        self.wait(1.4)?;
        update(&self.camera.ui, UpdateStep::Ready, 1.0);
        self.wait(1.6)?;
        self.tap(BACK_HOME)?;

        self.caption(
            "Un toucher, et il n’écoute plus",
            "L’oreille coupe le mot de réveil : le micro reste fermé",
        );
        self.wait(0.8)?;
        self.tap(EAR)?;
        self.wait(2.2)?;
        self.tap(EAR)?;
        self.wait(0.8)?;

        self.caption(
            "Et il a du caractère",
            "Quarante et une expressions. Touche-le, tu verras.",
        );
        self.wait(1.0)?;
        self.tap(FACE)?;
        self.wait(2.8)?;
        self.tap(FACE)?;
        self.wait(2.8)?;
        self.fade(0.0)?;
        self.caption("AlbertOS", "Libre et écrit en Rust");
        self.wait(3.2)
    }

    /// La page Média : ses sources, un album, puis son rappel sur la page de repos.
    fn listen(&mut self) -> anyhow::Result<()> {
        self.caption(
            "Ta musique, tes radios, tes balados",
            "Et tes photos, tes vidéos et tes caméras, au même endroit",
        );
        self.tap(MEDIA)?;
        self.wait(2.6)?;
        self.caption(
            "Au doigt ou à la voix",
            "« Mets de la musique », « passe à la suivante »",
        );
        self.tap(FAVORITE)?;
        ensure!(
            self.camera.ui.global::<State>().get_media_open(),
            "le doigt n'a rien lancé : corrige FAVORITE dans film.rs"
        );
        for second in 0..5_u8 {
            music::play(&self.camera.ui, f64::from(second), false);
            self.wait(1.0)?;
        }
        self.tap(CLOSE)?;
        self.wait(2.2)?;
        music::stop(&self.camera.ui);
        self.wait(0.6)
    }

    /// Les appareils de la maison, sur plusieurs pages.
    fn house(&mut self) -> anyhow::Result<()> {
        self.caption(
            "Toute la maison sous le doigt",
            "Lampes, stores, chauffage et musique, avec Home Assistant",
        );
        self.tap(SOFA)?;
        self.wait(1.2)?;
        self.drag(DIMMER.0, DIMMER.1)?;
        self.wait(1.4)?;
        self.caption(
            "Jusqu’à huit pages",
            "Glisse du doigt, ou demande : « montre la page Énergie »",
        );
        self.drag(SWIPE.0, SWIPE.1)?;
        self.wait(2.2)?;
        self.drag(SWIPE.0, SWIPE.1)?;
        self.wait(2.0)?;
        self.tap(FIRST_PAGE)?;
        self.wait(1.2)
    }

    /// Mémoire, minuteur, tâche programmée et notifications des modules.
    fn remember(&mut self) -> anyhow::Result<()> {
        // Rien ne se retient dans une conversation qui contient un texte venu d'ailleurs.
        self.camera.stage.control.new_conversation();
        self.tap(TALK)?;
        self.caption(
            "Il retient ce que tu lui dis",
            "Pour la maison, ou pour toi seul avec ton profil",
        );
        self.converse("Retiens que les poubelles passent le mardi.")?;
        self.wait(1.8)?;
        self.tap(TALK)?;
        self.caption(
            "Il garde le temps pour toi",
            "Minuteurs et rappels suivent un redémarrage",
        );
        self.converse("Mets dix minutes pour les pâtes.")?;
        self.started = Some(self.time());
        self.wait(1.4)?;
        self.tap(TALK)?;
        self.caption(
            "Il veille en silence",
            "Et ne te prévient que s’il y a quelque chose à faire",
        );
        self.converse("Vérifie la maison toutes les heures.")?;
        self.wait(1.4)?;
        self.tap(CLOSE)?;
        self.wait(1.0)?;
        self.run_task()?;
        self.wait(4.0)?;
        self.tap(BANNER_OK)?;
        self.wait(0.8)?;

        self.caption(
            "Tes applications te préviennent",
            "Un rendez-vous approche, un courriel arrive…",
        );
        self.notify("meeting")?;
        self.wait(3.4)?;
        self.tap(BANNER_OK)?;
        self.wait(0.6)?;
        self.caption(
            "Et il trie à ta place",
            "Ta consigne : dire s’il faut agir, ignorer les publicités",
        );
        self.notify("mail")?;
        self.wait(4.2)?;

        self.caption(
            "Tout au même endroit",
            "Ce qui court, ce qui attend, ce qui viendra",
        );
        self.tap(PILLS)?;
        self.wait(3.4)?;
        self.tap(SHADE_CLOSE)?;
        self.wait(0.8)?;
        self.caption(
            "C’est prêt !",
            "La sonnerie tourne jusqu’à ce que tu l’arrêtes",
        );
        self.finish_timer();
        self.wait(2.8)?;
        self.tap(BANNER_STOP)?;
        self.started = None;
        self.wait(1.2)
    }

    /// Widgets déplacés, historique et réglages.
    fn arrange(&mut self) -> anyhow::Result<()> {
        self.tap(HISTORY)?;
        self.caption(
            "Rien ne se perd, sauf si tu veux",
            "Relis, cherche, efface une conversation ou toutes",
        );
        self.wait(1.8)?;
        self.search("porte")?;
        self.wait(1.4)?;
        self.tap(FIRST_TALK)?;
        self.wait(2.2)?;
        self.tap(CLOSE)?;
        self.wait(0.6)?;

        self.tap(SETTINGS)?;
        ensure!(
            self.camera.ui.global::<State>().get_section() == Section::Start,
            "les réglages ne s'ouvrent plus sur leur accueil"
        );
        self.caption(
            "Des réglages qui te guident",
            "L’accueil dit ce qui reste à faire, et t’y mène",
        );
        self.wait(3.0)?;
        self.unfold(MENU_APPS, "applications")?;
        self.open(NAV_APPS, Section::Modules)?;
        self.caption(
            "Ajoute ce qu’il te faut",
            "Chaque application montre son état et ce qu’elle peut faire",
        );
        self.wait(3.0)?;
        self.caption("À ta façon", "Glisse les widgets où tu veux");
        self.unfold(MENU_SCREEN_LOW, "ecran")?;
        self.open(NAV_WIDGETS, Section::Widgets)?;
        self.wait(1.0)?;
        self.tap(MOVE_WIDGETS)?;
        self.wait(1.0)?;
        self.drag(MOVED.0, MOVED.1)?;
        self.wait(1.0)?;
        self.tap(MOVE_DONE)?;
        self.wait(1.4)?;

        self.tap(SETTINGS)?;
        self.caption(
            "Tout se règle ici",
            "À l’écran ou depuis un navigateur, avec le même menu",
        );
        self.wait(0.6)?;
        self.unfold(MENU_FAMILY, "famille")?;
        self.open(NAV_NOTICES, Section::Notices)?;
        self.wait(2.8)?;
        self.unfold(MENU_SCREEN_MID, "ecran")?;
        self.open(NAV_SOUND, Section::Sound)?;
        self.wait(2.0)?;
        self.caption(
            "La voix peut rester chez toi",
            "Mot de réveil, compréhension et parole dans l’appareil, sans serveur",
        );
        self.unfold(MENU_ASSISTANT, "albert")?;
        self.open(NAV_VOICE, Section::Voice)?;
        self.wait(3.4)?;
        self.caption(
            "À ton goût",
            "Dix thèmes, cinq langues, du petit écran au grand",
        );
        self.unfold(MENU_SCREEN, "ecran")?;
        self.open(NAV_THEMES, Section::Themes)?;
        self.wait(0.8)?;
        self.tap(THEME_AMETHYST)?;
        self.wait(1.0)?;
        self.tap(THEME_LIGHT)?;
        self.wait(1.0)?;
        self.tap(THEME_OCEAN)?;
        self.wait(0.8)
    }

    /// Lance la tâche programmée, comme si son heure venait d'arriver.
    fn run_task(&mut self) -> anyhow::Result<()> {
        let reminders = self.camera.stage.control.alarms().clone();
        let tasks = reminders.list();
        let task = tasks.iter().find(|item| item.kind == Kind::Task);
        let task = task.context("tâche non programmée")?;
        reminders.act(task.id, Action::RunNow)?;
        self.until_notices(reminders.list().len() + 1)
    }

    /// Fait envoyer une notification au module de démonstration.
    fn notify(&mut self, id: &str) -> anyhow::Result<()> {
        let count = self.camera.stage.control.alarms().list().len();
        self.camera.stage.control.press("Maison", id);
        self.until_notices(count + 1)
    }

    /// Attend, dans le vrai temps, que l'appareil ait `count` notifications.
    fn until_notices(&mut self, count: usize) -> anyhow::Result<()> {
        let reminders = self.camera.stage.control.alarms().clone();
        for _ in 0..100 {
            if reminders.list().len() >= count {
                return self.wait(0.1);
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        anyhow::bail!("la notification n'arrive pas")
    }

    /// Le film ne dure pas dix minutes : le minuteur arrive tout de suite.
    fn finish_timer(&mut self) {
        let mut items = self.camera.stage.control.alarms().list();
        self.started = None;
        if let Some(timer) = items.iter_mut().find(|item| item.kind == Kind::Timer) {
            timer.state = Progress::Done;
            timer.due = reminder::wall();
            timer.ringing = true;
            let rang = timer.clone();
            self.camera.apply(Event::Reminders(items));
            self.camera.apply(Event::Rang(rang));
        }
    }

    /// Recale le compte à rebours sur le temps du film, plus lent ou plus rapide que le
    /// vrai.
    fn count_down(&mut self) {
        let Some(start) = self.started else {
            return;
        };
        let elapsed = Duration::from_secs_f32((self.time() - start).max(0.0));
        let mut items = self.camera.stage.control.alarms().list();
        for timer in items.iter_mut().filter(|item| item.kind == Kind::Timer) {
            let left = Duration::from_millis(timer.length).saturating_sub(elapsed);
            timer.due = reminder::wall() + u64::try_from(left.as_millis()).unwrap_or(0);
        }
        self.camera.apply(Event::Reminders(items));
    }

    /// Écrit une recherche, lettre après lettre.
    fn search(&mut self, text: &str) -> anyhow::Result<()> {
        for end in 1..=text.len() {
            let state = self.camera.ui.global::<State>();
            state.set_past_search(text[..end].into());
            self.wait(0.12)?;
        }
        Ok(())
    }

    /// Glisse un doigt d'un point à l'autre.
    fn drag(&mut self, from: (f32, f32), to: (f32, f32)) -> anyhow::Result<()> {
        self.finger = Some((from, 0.8));
        self.wait(0.3)?;
        self.camera.finger(from, true);
        for step in 0..=36_u8 {
            let share = f32::from(step) / 36.0;
            let share = share * share * (3.0 - 2.0 * share);
            let place = (
                from.0 + (to.0 - from.0) * share,
                from.1 + (to.1 - from.1) * share,
            );
            self.camera.slide(place);
            self.finger = Some((place, 1.0));
            self.shot()?;
        }
        self.wait(0.4)?;
        self.camera.finger(to, false);
        self.finger = None;
        Ok(())
    }

    /// Fait vivre une demande : écoute, réflexion, outils, réponse lue.
    fn converse(&mut self, ask: &str) -> anyhow::Result<()> {
        // Les événements sont ceux de l'appareil ; seul leur rythme est refait.
        let events = self.camera.ask(ask)?;
        self.camera.apply(Event::Phase(Phase::Listening));
        self.wait(0.4)?;
        self.voice = true;
        self.say_for(ask)?;
        self.voice = false;
        self.camera.apply(Event::Level(0.0));
        self.wait(0.5)?;
        self.camera.apply(Event::Phase(Phase::Thinking));
        self.wait(0.4)?;
        let mut answering = false;
        for event in events {
            match event {
                Event::Phase(Phase::Idle) => {
                    self.voice = false;
                    self.camera.apply(Event::Phase(Phase::Idle));
                }
                Event::Phase(_) | Event::Level(_) | Event::Tile { .. } | Event::Settings { .. } => {
                }
                Event::ReplyPart(word) => {
                    if !answering {
                        answering = true;
                        self.wait(0.5)?;
                        self.camera.apply(Event::Phase(Phase::Speaking));
                        self.voice = true;
                    }
                    self.camera.apply(Event::ReplyPart(word));
                    self.wait(1.0 / PACE)?;
                }
                Event::ToolStarted => {
                    self.wait(0.5)?;
                    self.camera.apply(Event::ToolStarted);
                    self.wait(1.5)?;
                }
                other => {
                    let request = matches!(other, Event::Request { .. });
                    self.camera.apply(other);
                    if request {
                        self.wait(0.5)?;
                    }
                }
            }
        }
        Ok(())
    }

    fn say_for(&mut self, text: &str) -> anyhow::Result<()> {
        let words = u8::try_from(text.split_whitespace().count()).unwrap_or(u8::MAX);
        self.wait(f32::from(words) / PACE)
    }

    fn time(&self) -> f32 {
        Duration::from_secs(u64::from(self.frames)).as_secs_f32()
            / Duration::from_secs(u64::from(RATE)).as_secs_f32()
    }

    fn caption(&mut self, title: &str, about: &str) {
        let time = self.time();
        self.captions
            .push((time, title.to_owned(), about.to_owned()));
    }

    fn wait(&mut self, seconds: f32) -> anyhow::Result<()> {
        let end = self.time() + seconds;
        while self.time() < end {
            self.shot()?;
        }
        Ok(())
    }

    fn fade(&mut self, light: f32) -> anyhow::Result<()> {
        let from = self.light;
        for step in 1..=20_u8 {
            let share = f32::from(step) / 20.0;
            self.light = from + (light - from) * share * share * (3.0 - 2.0 * share);
            self.shot()?;
        }
        Ok(())
    }

    /// Déplie une section du menu des réglages, et s'arrête si c'en est une autre.
    fn unfold(&mut self, place: (f32, f32), section: &str) -> anyhow::Result<()> {
        self.tap(place)?;
        let shown = self.camera.ui.global::<State>().get_menu_unfolded();
        ensure!(
            shown == section,
            "le doigt a déplié « {shown} » au lieu de « {section} » : corrige sa position dans film.rs"
        );
        self.wait(0.3)
    }

    /// Ouvre une page des réglages. Une entrée ajoutée au menu décale les suivantes : le
    /// film s'arrête plutôt que de montrer une autre page.
    fn open(&mut self, place: (f32, f32), section: Section) -> anyhow::Result<()> {
        self.tap(place)?;
        let shown = self.camera.ui.global::<State>().get_section();
        ensure!(
            shown == section,
            "le doigt a ouvert {shown:?} au lieu de {section:?} : corrige sa position dans film.rs"
        );
        Ok(())
    }

    /// Touche l'écran : le doigt arrive, appuie et repart.
    fn tap(&mut self, place: (f32, f32)) -> anyhow::Result<()> {
        for step in 1..=8_u8 {
            self.finger = Some((place, f32::from(step) / 8.0 * 0.6));
            self.shot()?;
        }
        self.camera.finger(place, true);
        self.finger = Some((place, 1.0));
        for _ in 0..4 {
            self.shot()?;
        }
        self.camera.finger(place, false);
        for step in (0..8_u8).rev() {
            self.finger = Some((place, f32::from(step) / 8.0 * 0.8));
            self.shot()?;
        }
        self.finger = None;
        Ok(())
    }

    fn shot(&mut self) -> anyhow::Result<()> {
        if self.voice {
            self.camera.apply(Event::Level(loudness(self.time())));
        }
        if self.frames.is_multiple_of(10) {
            self.count_down();
        }
        let screen = self.camera.frame();
        self.picture.clone_from(&self.backdrop);
        let light = self.light;
        for (row, line) in screen.chunks(SCREEN.0).enumerate() {
            let start = ((row + PLACE.1) * FILM.0 + PLACE.0) * 3;
            let mask = &self.mask[row * SCREEN.0..];
            let target = self.picture[start..].as_chunks_mut::<3>().0;
            for ((pixel, target), mask) in line.iter().zip(target).zip(mask) {
                let share = mask * light;
                let Rgb8Pixel { r, g, b } = *pixel;
                for (value, target) in [r, g, b].into_iter().zip(target) {
                    *target = blend(*target, value, share);
                }
            }
        }
        // Le cadre suit le fondu : un voile du fond par-dessus.
        if light < 1.0 {
            for pixel in self.picture.as_chunks_mut::<3>().0 {
                for (value, back) in pixel.iter_mut().zip(BACK) {
                    *value = byte(f32::from(*value) * light + back * (1.0 - light));
                }
            }
        }
        if let Some((place, force)) = self.finger {
            self.draw_finger(place, force);
        }
        let pipe = self.encoder.stdin.as_mut().context("ffmpeg fermé")?;
        pipe.write_all(&self.picture)?;
        self.frames += 1;
        Ok(())
    }

    fn draw_finger(&mut self, (x, y): (f32, f32), force: f32) {
        let place = |value: f32, offset: usize| value * SCALE + coordinate(offset);
        let (cx, cy) = (place(x, PLACE.0), place(y, PLACE.1));
        let radius = 44.0 - 10.0 * force;
        for (index, pixel) in self.picture.as_chunks_mut::<3>().0.iter_mut().enumerate() {
            let (dx, dy) = (
                coordinate(index % FILM.0) - cx,
                coordinate(index / FILM.0) - cy,
            );
            if dx.abs() > 50.0 || dy.abs() > 50.0 {
                continue;
            }
            let far = dx.hypot(dy);
            let inside = (radius - far + 0.5).clamp(0.0, 1.0);
            let ring = (1.0 - ((far - radius).abs() - 1.5).clamp(0.0, 1.0)) * 0.8;
            let share = (inside * 0.3).max(ring) * force;
            for value in pixel {
                *value = blend(*value, 255, share);
            }
        }
    }

    /// Ferme le film puis y incruste les légendes.
    fn finish(mut self, raw: &Path, target: &Path) -> anyhow::Result<()> {
        drop(self.encoder.stdin.take());
        ensure!(self.encoder.wait()?.success(), "ffmpeg a échoué");
        let captions = target.with_extension("ass");
        std::fs::write(&captions, self.subtitles())?;
        // Le même texte, pour que le site le traduise.
        std::fs::write(target.with_extension("vtt"), self.web_captions())?;
        let fonts = std::env::var_os("ALBERTOS_DEMO_POLICES").map(PathBuf::from);
        let mut filter = format!("subtitles={}", captions.display());
        if let Some(fonts) = fonts {
            write!(filter, ":fontsdir={}", fonts.display())?;
        }
        let done = Command::new("ffmpeg")
            .args(["-y", "-loglevel", "error", "-i"])
            .arg(raw)
            .args([
                "-vf", &filter, "-c:v", "libx264", "-preset", "slow", "-crf", "20",
            ])
            .args(["-pix_fmt", "yuv420p", "-movflags", "+faststart"])
            .arg(target)
            .status()?;
        ensure!(done.success(), "ffmpeg n'a pas incrusté les légendes");
        std::fs::remove_file(raw)?;
        std::fs::remove_file(&captions)?;
        println!("{} : {:.0} s", target.display(), self.time());
        Ok(())
    }

    /// Les légendes en `WebVTT` : titre, puis texte.
    fn web_captions(&self) -> String {
        let mut text = String::from("WEBVTT\n");
        let ends = self.captions.iter().skip(1).map(|caption| caption.0);
        let ends = ends.chain([self.time()]);
        for ((start, title, about), end) in self.captions.iter().zip(ends) {
            let (start, end) = (web_stamp(*start), web_stamp(end));
            writeln!(text, "\n{start} --> {end}\n{title}\n{about}")
                .expect("écrire dans une chaîne n'échoue pas");
        }
        text
    }

    fn subtitles(&self) -> String {
        let mut text = String::from(
            "[Script Info]\nPlayResX: 1920\nPlayResY: 1080\nWrapStyle: 2\n\n[V4+ Styles]\n\
             Format: Name, Fontname, Fontsize, PrimaryColour, Bold, Alignment, MarginL, MarginR, MarginV, BorderStyle, Outline, Shadow\n\
             Style: Titre,Inter SemiBold,40,&H00F5EEE9,0,8,80,80,968,1,0,0\n\
             Style: Texte,Inter,28,&H00C2B0A3,0,8,80,80,1020,1,0,0\n\
             Style: Ouverture,Inter SemiBold,120,&H00F5EEE9,0,8,80,80,420,1,0,0\n\
             Style: Accroche,Inter,42,&H00C2B0A3,0,8,80,80,580,1,0,0\n\n[Events]\n\
             Format: Layer, Start, End, Style, Text\n",
        );
        let ends = self.captions.iter().skip(1).map(|caption| caption.0);
        let ends = ends.chain([self.time()]);
        let last = self.captions.len() - 1;
        for (index, ((start, title, about), end)) in self.captions.iter().zip(ends).enumerate() {
            let (first, second) = if index == 0 || index == last {
                ("Ouverture", "Accroche")
            } else {
                ("Titre", "Texte")
            };
            for (style, text_line) in [(first, title), (second, about)] {
                let (start, end) = (stamp(*start), stamp(end));
                writeln!(
                    text,
                    "Dialogue: 0,{start},{end},{style},{{\\fad(300,250)}}{text_line}"
                )
                .expect("écrire dans une chaîne n'échoue pas");
            }
        }
        text
    }
}

fn web_stamp(time: f32) -> String {
    let time = Duration::from_secs_f32(time);
    let seconds = time.as_secs();
    format!(
        "{:02}:{:02}:{:02}.{:03}",
        seconds / 3_600,
        seconds / 60 % 60,
        seconds % 60,
        time.subsec_millis()
    )
}

fn stamp(time: f32) -> String {
    let time = Duration::from_secs_f32(time);
    let seconds = time.as_secs();
    format!(
        "{}:{:02}:{:02}.{:02}",
        seconds / 3_600,
        seconds / 60 % 60,
        seconds % 60,
        time.subsec_millis() / 10
    )
}

#[expect(clippy::cast_precision_loss, reason = "coordonnées d'une image")]
fn coordinate(value: usize) -> f32 {
    value as f32
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "borné à un octet"
)]
fn byte(value: f32) -> u8 {
    value.round().clamp(0.0, 255.0) as u8
}

fn blend(back: u8, front: u8, share: f32) -> u8 {
    byte(f32::from(back) * (1.0 - share) + f32::from(front) * share)
}

/// Part couverte, entre 0 et 1, d'un point par un rectangle arrondi.
fn cover((x, y): (f32, f32), (width, height): (f32, f32), corner: f32) -> f32 {
    let dx = (x + 0.5 - width / 2.0).abs() - (width / 2.0 - corner);
    let dy = (y + 0.5 - height / 2.0).abs() - (height / 2.0 - corner);
    let outside = dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0) - corner;
    (0.5 - outside).clamp(0.0, 1.0)
}

fn mask() -> Vec<f32> {
    let size = (coordinate(SCREEN.0), coordinate(SCREEN.1));
    (0..SCREEN.0 * SCREEN.1)
        .map(|index| {
            let point = (coordinate(index % SCREEN.0), coordinate(index / SCREEN.0));
            cover(point, size, CORNER)
        })
        .collect()
}

fn backdrop() -> Vec<u8> {
    let size = (
        coordinate(SCREEN.0) + 2.0 * BEZEL,
        coordinate(SCREEN.1) + 2.0 * BEZEL,
    );
    let place = (coordinate(PLACE.0) - BEZEL, coordinate(PLACE.1) - BEZEL);
    (0..FILM.0 * FILM.1)
        .flat_map(|index| {
            let (x, y) = (coordinate(index % FILM.0), coordinate(index / FILM.0));
            let share = cover((x - place.0, y - place.1), size, CORNER + BEZEL);
            // Le bord du cadre accroche un peu de lumière en haut.
            let glow = 1.0 - 0.45 * (y / coordinate(FILM.1));
            std::array::from_fn::<u8, 3, _>(|channel| {
                byte(BACK[channel] * (1.0 - share) + FRAME[channel] * glow * share)
            })
        })
        .collect()
}
