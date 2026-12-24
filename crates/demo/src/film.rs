//! Film d'une conversation : la vraie interface, un doigt et des légendes.

use std::fmt::Write as _;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use albertos_core::{Event, Phase};
use albertos_ui::{Logic, UpdateStep};
use anyhow::{Context, ensure};
use slint::{ComponentHandle, Rgb8Pixel};
use tokio::runtime::Runtime;

use crate::camera::{Camera, RATE, update};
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
const SETTINGS: (f32, f32) = (260.0, 662.0);
const CLOSE: (f32, f32) = (1_198.0, 42.0);
const BACK_HOME: (f32, f32) = (75.0, 42.0);
const FACE: (f32, f32) = (186.0, 320.0);
const HIDE_ROOMS: (f32, f32) = (1_221.0, 534.0);
const NAV_THEMES: (f32, f32) = (150.0, 312.0);
const NAV_UPDATE: (f32, f32) = (150.0, 510.0);
const THEME_AMETHYST: (f32, f32) = (1_110.0, 128.0);
const THEME_LIGHT: (f32, f32) = (1_110.0, 272.0);
const THEME_OCEAN: (f32, f32) = (485.0, 128.0);
/// « Déverrouiller », une fois la réponse affichée.
const CONFIRM: (f32, f32) = (818.0, 540.0);
const INSTALL: (f32, f32) = (420.0, 182.0);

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
            "Les widgets que tu choisis, et un visage qui t’attend",
        );
        self.wait(4.0)?;

        self.tap(TALK)?;
        self.caption(
            "Tu parles, il écoute",
            "Avec tes propres services, tout reste sur ton réseau",
        );
        self.converse("Quel temps fait-il ce matin ?")?;
        self.wait(1.6)?;
        self.tap(TALK)?;
        self.caption(
            "Tes modules répondent",
            "Leurs widgets prennent place dans la conversation",
        );
        self.converse("Qu’est-ce que j’ai aujourd’hui ?")?;
        self.wait(1.6)?;
        self.tap(TALK)?;
        self.caption(
            "Tableaux, graphiques, images…",
            "Les valeurs affichées viennent du module, pas du modèle",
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

        self.tap(SETTINGS)?;
        self.caption("Des réglages simples", "À l’écran ou depuis un navigateur");
        self.wait(1.4)?;
        self.tap(HIDE_ROOMS)?;
        self.wait(0.9)?;
        self.tap(NAV_THEMES)?;
        self.wait(0.8)?;
        self.tap(THEME_AMETHYST)?;
        self.wait(1.1)?;
        self.tap(THEME_LIGHT)?;
        self.wait(1.1)?;
        self.tap(THEME_OCEAN)?;
        self.wait(0.9)?;
        self.tap(NAV_UPDATE)?;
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
                    let request = matches!(other, Event::Request(_));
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
