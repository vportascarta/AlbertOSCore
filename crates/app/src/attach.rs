//! Joindre un fichier, ou ce que l'on regarde, à une demande écrite.

use std::cell::RefCell;
use std::rc::Rc;

use albertos_core::Error;
use albertos_core::attachment::Attachment;
use albertos_core::media::Kind;
use albertos_core::voice::Command;
use albertos_i18n::tr;
use albertos_media::catalog::{Entry, kind_of};
use albertos_media::folder::is_text;
use albertos_ui::{Logic, MainWindow, MediaRow, Page, State};
use slint::{ComponentHandle, ModelRc};
use tokio::sync::mpsc;

use crate::control::Control;
use crate::view::glyph;

/// Demande le dossier au-dessus de celui que l'on voit.
const UP: &str = "..";

/// Ce qui attend d'être envoyé.
enum Held {
    /// Fichier du dossier partagé, préparé à l'envoi.
    File(String),
    /// Image vue à l'écran, telle qu'elle était quand on l'a choisie.
    Image(Attachment),
}

fn row(entry: Entry) -> MediaRow {
    let icon = match kind_of(&entry.id) {
        _ if entry.folder => "folder",
        Some(Kind::Photo) => "image",
        Some(Kind::Film) => "film",
        Some(Kind::Sound) => "music",
        None if is_text(&entry.id) => "file-text",
        None => "file",
    };
    MediaRow {
        item: entry.id.into(),
        title: entry.title.into(),
        folder: entry.folder,
        available: true,
        glyph: glyph(icon),
        ..MediaRow::default()
    }
}

/// Montre `folder`, vide pour le premier.
fn browse(window: &MainWindow, control: &Control, folder: String) {
    let (weak, control) = (window.as_weak(), control.clone());
    let state = window.global::<State>();
    state.set_picking(true);
    state.set_piece_folder(folder.as_str().into());
    tokio::spawn(async move {
        let found = control.pieces().list(&folder).await;
        // La fenêtre a pu se fermer.
        drop(weak.upgrade_in_event_loop(move |window| {
            let state = window.global::<State>();
            // La personne a pu ouvrir un autre dossier entre-temps.
            if state.get_piece_folder() != folder.as_str() {
                return;
            }
            let (rows, message) = match found {
                Ok(found) if found.is_empty() => (
                    Vec::new(),
                    tr!("Rien à joindre ici. Dépose des fichiers dans le dossier partagé.").into(),
                ),
                Ok(found) => (found.into_iter().map(row).collect(), String::new()),
                Err(error) => (Vec::new(), error.message().to_owned()),
            };
            state.set_pieces(ModelRc::from(Rc::new(slint::VecModel::from(rows))));
            state.set_piece_message(message.into());
        }));
    });
}

/// Relie la saisie d'une demande et ses pièces.
pub fn connect(window: &MainWindow, control: &Control, commands: &mpsc::Sender<Command>) {
    let held: Rc<RefCell<Option<Held>>> = Rc::default();
    let logic = window.global::<Logic>();
    let choose = {
        let (weak, held) = (window.as_weak(), Rc::clone(&held));
        move |piece: Option<(String, Held)>| {
            if let Some(window) = weak.upgrade() {
                let state = window.global::<State>();
                state.set_picking(false);
                let (name, piece) = piece.unzip();
                state.set_attached(name.unwrap_or_default().into());
                *held.borrow_mut() = piece;
            }
        }
    };
    logic.on_open_pieces({
        let (weak, control) = (window.as_weak(), control.clone());
        move |folder| {
            if let Some(window) = weak.upgrade() {
                let mut folder = String::from(folder);
                if folder == UP {
                    folder = window.global::<State>().get_piece_folder().into();
                    folder.truncate(folder.rfind('/').unwrap_or(0));
                }
                browse(&window, &control, folder);
            }
        }
    });
    logic.on_attach({
        let choose = choose.clone();
        move |item| {
            let name = item.rsplit('/').next().unwrap_or_default().to_owned();
            choose(Some((name, Held::File(item.into()))));
        }
    });
    logic.on_detach({
        let choose = choose.clone();
        move || choose(None)
    });
    logic.on_ask_about_view({
        let (weak, control, choose) = (window.as_weak(), control.clone(), choose.clone());
        move || {
            let Some(image) = control.pieces().seen() else {
                let gone = Error::tool(tr!("aucune image n’est ouverte"));
                return control.report(&gone);
            };
            if let Some(window) = weak.upgrade() {
                let state = window.global::<State>();
                state.set_media_full(false);
                state.set_typing(true);
                state.set_page(Page::Talk);
            }
            choose(Some((image.name.clone(), Held::Image(image))));
        }
    });
    logic.on_ask({
        let (window, commands, control) = (window.as_weak(), commands.clone(), control.clone());
        move |text| {
            let text = String::from(text);
            let shown = window.upgrade().is_some_and(|window| {
                let state = window.global::<State>();
                !state.get_attached().is_empty()
            });
            // Une conversation quittée emporte sa pièce : rien ne part sans se voir.
            let piece = held.borrow_mut().take().filter(|_| shown);
            choose(None);
            // Pleine, la file contient déjà de quoi interrompre l'échange en cours.
            let send = |command| drop(commands.try_send(command));
            match piece {
                None => send(Command::Ask(text)),
                Some(Held::Image(image)) => send(Command::AskAbout(text, vec![image])),
                Some(Held::File(item)) => {
                    let (commands, control) = (commands.clone(), control.clone());
                    tokio::spawn(async move {
                        match control.pieces().load(&item).await {
                            Ok(files) => {
                                drop(commands.try_send(Command::AskAbout(text, files)));
                            }
                            Err(error) => control.report(&error),
                        }
                    });
                }
            }
        }
    });
}
