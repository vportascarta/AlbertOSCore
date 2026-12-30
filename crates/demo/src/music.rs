//! Page Média de la démonstration : des morceaux et des stations imaginaires, sans rien jouer.

use albertos::media::{Pixels, show};
use albertos::view::glyph;
use albertos_core::media::{Genre, Kind, Line, Now, Origin, Playing, State as Progress};
use albertos_ui::{Hearing, Logic, MainWindow, MediaRow, MediaSource, Page, State};
use slint::{ComponentHandle, ModelRc, Rgba8Pixel, SharedString};

/// Côté d'une pochette.
const SIDE: u32 = 720;
/// Morceau montré au début, en secondes.
const START: f64 = 74.0;
/// Morceaux de l'album.
const ALBUM: [&str; 6] = [
    "Premières lueurs",
    "Marée haute",
    "Le phare et la neige",
    "Sur le quai",
    "Vent du large",
    "Retour au port",
];

/// Prépare la page : ses sources, ses favoris, et ce que font ses boutons.
pub fn connect(ui: &MainWindow) {
    let state = ui.global::<State>();
    let sources = [
        ("Mes fichiers", "folder-open"),
        ("Radios", "radio"),
        ("Balados", "headphones"),
        ("Caméras", "cctv"),
    ];
    let sources = sources.map(|(title, icon)| MediaSource {
        id: title.into(),
        title: title.into(),
        glyph: glyph(icon),
    });
    state.set_media_sources(ModelRc::from(sources.as_slice()));
    state.set_media_searchable(true);
    state.set_media_favorites(rows(&[
        ("Marée haute", "Les Phares, Baie d’octobre", "disc-3"),
        ("Radio du Fleuve", "Québec", "radio"),
    ]));
    state.set_media_recent(rows(&[
        ("Le quart d’heure des étoiles", "Balado", "headphones"),
        ("Pique-nique au lac", "Vidéo", "clapperboard"),
        ("Le phare et la neige", "Les Phares", "disc-3"),
    ]));
    let logic = ui.global::<Logic>();
    let with = |work: fn(&MainWindow)| {
        let ui = ui.as_weak();
        move || {
            if let Some(ui) = ui.upgrade() {
                work(&ui);
            }
        }
    };
    logic.on_open_media(with(|ui| ui.global::<State>().set_page(Page::Media)));
    logic.on_leave_media(with(|ui| ui.global::<State>().set_page(Page::Home)));
    let play = with(|ui| play(ui, 0.0, true));
    logic.on_play_media(move |_source, _item| play());
}

/// Montre l'album après `seconds` d'écoute ; `new` l'ouvre et mène à la page.
pub fn play(ui: &MainWindow, seconds: f64, new: bool) {
    let queue = ALBUM.map(|title| Line {
        title: title.to_owned(),
        subtitle: "Les Phares".to_owned(),
    });
    let song = Now {
        id: 1,
        kind: Kind::Sound,
        genre: Genre::Song,
        title: ALBUM[1].to_owned(),
        subtitle: "Les Phares, Baie d’octobre".to_owned(),
        source: "Mes fichiers".to_owned(),
        picture: None,
        live: false,
        titled: false,
        state: Progress::Playing,
        position: START + seconds,
        length: Some(238.0),
        has_next: true,
        has_previous: true,
        has_sound: true,
        muted: false,
        origin: Some(Origin {
            source: "files".to_owned(),
            item: "maree".to_owned(),
        }),
        favorite: true,
        queue: queue.into(),
        place: 1,
        chapters: Vec::new().into(),
    };
    let playing = Playing {
        sound: Some(song),
        view: None,
    };
    show(ui, &playing, [Some(cover()), None], new);
}

/// Ferme tout.
pub fn stop(ui: &MainWindow) {
    show(ui, &Playing::default(), [None, None], false);
}

fn rows(all: &[(&str, &str, &str)]) -> ModelRc<MediaRow> {
    let rows = all.iter().map(|(title, subtitle, icon)| MediaRow {
        source: "files".into(),
        item: SharedString::from(*title),
        title: SharedString::from(*title),
        subtitle: SharedString::from(*subtitle),
        folder: false,
        available: true,
        removable: false,
        hearing: Hearing::default(),
        glyph: glyph(icon),
    });
    ModelRc::from(rows.collect::<Vec<_>>().as_slice())
}

/// Pochette imaginaire : un soleil couchant sur la mer.
#[expect(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "quelques centaines de points, et des couleurs bornées"
)]
fn cover() -> Pixels {
    let mix = |from: [f32; 3], to: [f32; 3], share: f32| {
        let share = share.clamp(0.0, 1.0);
        [0, 1, 2].map(|part| from[part] + (to[part] - from[part]) * share)
    };
    let mut pixels = Pixels::new(SIDE, SIDE);
    for (rank, pixel) in (0..).zip(pixels.make_mut_slice()) {
        let (x, y) = (
            (rank % SIDE) as f32 / SIDE as f32,
            (rank / SIDE) as f32 / SIDE as f32,
        );
        let sky = mix([38.0, 28.0, 84.0], [255.0, 138.0, 92.0], y / 0.62);
        let far = (x - 0.5).hypot(y - 0.5);
        // Un bord d'un point : sans lui, le cercle serait dentelé.
        let mut color = mix([255.0, 226.0, 160.0], sky, (far - 0.17) * SIDE as f32);
        for (level, depth) in [(0.60, 0.0), (0.70, 0.35), (0.80, 0.65), (0.90, 1.0)] {
            let wave = level + 0.018 * (x * 14.0 + level * 40.0).sin();
            let sea = mix([190.0, 84.0, 110.0], [22.0, 24.0, 66.0], depth);
            color = mix(color, sea, (y - wave) * SIDE as f32);
        }
        let [red, green, blue] = color.map(|part| part.clamp(0.0, 255.0) as u8);
        *pixel = Rgba8Pixel::new(red, green, blue, 255);
    }
    pixels
}
