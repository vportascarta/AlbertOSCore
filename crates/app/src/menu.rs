//! Menu des réglages à l'écran, tiré de celui d'`albertos-core`.

use std::rc::Rc;

use albertos_admin::Backend;
use albertos_core::menu::{self, MENU, Page};
use albertos_core::people::Who;
use albertos_ui::{Logic, MainWindow, MenuGroup, MenuPage, Section, State};
use slint::{ComponentHandle, ModelRc, VecModel};

use crate::control::Control;
use crate::view::glyph;

/// Page de l'écran pour chaque identifiant du menu.
const PAGES: [(&str, Section); 29] = [
    ("accueil", Section::Start),
    ("modele", Section::Model),
    ("voix", Section::Voice),
    ("conversation", Section::Talk),
    ("memoire", Section::Memory),
    ("conversations", Section::Talks),
    ("modules", Section::Modules),
    ("magasin", Section::Store),
    ("permissions", Section::Permissions),
    ("identifiants", Section::Credentials),
    ("profils", Section::Profiles),
    ("taches", Section::Tasks),
    ("notifications", Section::Notices),
    ("widgets", Section::Widgets),
    ("themes", Section::Themes),
    ("affichage", Section::Screen),
    ("son", Section::Sound),
    ("bluetooth", Section::Bluetooth),
    ("fichiers", Section::Files),
    ("complements", Section::Online),
    ("position", Section::Place),
    ("heure", Section::Time),
    ("langue", Section::Language),
    ("reseau", Section::Network),
    ("mises-a-jour", Section::Update),
    ("acces", Section::Access),
    ("materiel", Section::Hardware),
    ("journal", Section::Journal),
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

/// Page du menu que dessine `section`.
pub(crate) fn id(section: Section) -> Option<&'static Page> {
    let (id, _) = PAGES.iter().find(|(_, known)| *known == section)?;
    menu::find(id).map(|(_, page)| page)
}

fn model<T: Clone + 'static>(items: impl Iterator<Item = T>) -> ModelRc<T> {
    ModelRc::from(Rc::new(items.collect::<VecModel<T>>()))
}

/// Relie la recherche, et montre le menu.
pub fn connect(window: &MainWindow, control: &Control) {
    window.global::<Logic>().on_search_settings({
        let (window, control) = (window.as_weak(), control.clone());
        move |text| {
            if let Some(window) = window.upgrade() {
                let state = window.global::<State>();
                let found = menu::search(&text, state.get_os(), &control.who());
                state.set_menu_found(model(
                    found.into_iter().filter_map(|(_, found)| page(found)),
                ));
            }
        }
    });
    show(window, &control.who());
}

/// Écrit le menu de `who` dans la langue en vigueur, et le nom de la page ouverte.
pub fn show(window: &MainWindow, who: &Who) {
    let state = window.global::<State>();
    let os = state.get_os();
    let sections = MENU.iter();
    let sections = sections.filter(|section| section.shown(os, who).next().is_some());
    state.set_menu(model(sections.map(|section| MenuGroup {
        id: section.id.into(),
        title: section.title().into(),
        glyph: glyph(section.icon),
        pages: model(section.shown(os, who).filter_map(page)),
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
