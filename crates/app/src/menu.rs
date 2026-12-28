//! Menu des réglages à l'écran, tiré de celui d'`albertos-core`.

use std::rc::Rc;

use albertos_core::menu::{self, MENU, Page};
use albertos_ui::{Logic, MainWindow, MenuGroup, MenuPage, Section, State};
use slint::{ComponentHandle, ModelRc, VecModel};

use crate::view::glyph;

/// Page de l'écran pour chaque identifiant du menu.
const PAGES: [(&str, Section); 26] = [
    ("modele", Section::Model),
    ("voix", Section::Voice),
    ("conversation", Section::Talk),
    ("widgets", Section::Widgets),
    ("themes", Section::Themes),
    ("affichage", Section::Screen),
    ("langue", Section::Language),
    ("son", Section::Sound),
    ("bluetooth", Section::Bluetooth),
    ("fichiers", Section::Files),
    ("complements", Section::Online),
    ("magasin", Section::Store),
    ("modules", Section::Modules),
    ("permissions", Section::Permissions),
    ("identifiants", Section::Credentials),
    ("notifications", Section::Notices),
    ("taches", Section::Tasks),
    ("conversations", Section::Talks),
    ("journal", Section::Journal),
    ("position", Section::Place),
    ("heure", Section::Time),
    ("reseau", Section::Network),
    ("mises-a-jour", Section::Update),
    ("acces", Section::Access),
    ("materiel", Section::Hardware),
    ("a-propos", Section::About),
];

fn page(page: &Page) -> Option<MenuPage> {
    let (_, section) = PAGES.iter().find(|(id, _)| *id == page.id)?;
    Some(MenuPage {
        section: *section,
        title: page.title().into(),
        glyph: glyph(page.icon),
    })
}

/// Page de l'écran pour l'identifiant `id` du menu.
pub(crate) fn section(id: &str) -> Option<Section> {
    let known = PAGES.iter().find(|(known, _)| *known == id);
    known.map(|(_, section)| *section)
}

fn model<T: Clone + 'static>(items: impl Iterator<Item = T>) -> ModelRc<T> {
    ModelRc::from(Rc::new(items.collect::<VecModel<T>>()))
}

/// Relie la recherche, et montre le menu.
pub fn connect(window: &MainWindow) {
    window.global::<Logic>().on_search_settings({
        let window = window.as_weak();
        move |text| {
            if let Some(window) = window.upgrade() {
                let state = window.global::<State>();
                let found = menu::search(&text, state.get_os());
                state.set_menu_found(model(
                    found.into_iter().filter_map(|(_, found)| page(found)),
                ));
            }
        }
    });
    show(window);
}

/// Écrit le menu dans la langue en vigueur, et le nom de la page ouverte.
pub fn show(window: &MainWindow) {
    let state = window.global::<State>();
    let os = state.get_os();
    state.set_menu(model(MENU.iter().map(|section| MenuGroup {
        id: section.id.into(),
        title: section.title().into(),
        glyph: glyph(section.icon),
        pages: model(section.shown(os).filter_map(page)),
    })));
    place(window, state.get_section());
}

/// Dit quelle page est ouverte, et déplie sa section.
pub fn place(window: &MainWindow, section: Section) {
    let state = window.global::<State>();
    let id = PAGES.iter().find(|(_, known)| *known == section);
    if let Some((group, page)) = id.and_then(|(id, _)| menu::find(id)) {
        state.set_section_title(page.title().into());
        state.set_section_group(group.title().into());
        state.set_menu_unfolded(group.id.into());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chaque_page_du_menu_existe_a_l_ecran() {
        let pages: Vec<&str> = MENU
            .iter()
            .flat_map(|section| section.pages.iter().map(|page| page.id))
            .collect();
        let known: Vec<&str> = PAGES.iter().map(|(id, _)| *id).collect();
        assert_eq!(pages, known);
    }
}
