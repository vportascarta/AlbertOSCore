//! Disposition des widgets de la page de repos, telle que la personne l'a glissée.

use albertos_admin::device::Offer;
use albertos_core::config::{Display, HomePage, Layout};

/// Identifiants d'un module et d'un de ses widgets.
pub type Place = [String; 2];

/// Disposition de `page` à montrer en `count` colonnes : celle choisie pour ce nombre,
/// sinon la dernière choisie.
#[must_use]
pub fn chosen(page: &HomePage, count: usize) -> &[Vec<Place>] {
    layouts(page)
        .find(|layout| layout.len() == count)
        .unwrap_or(&page.layout)
}

/// Garde `layout`, sans perdre celles choisies avec un autre nombre de colonnes.
pub fn keep(page: &mut HomePage, layout: Layout) {
    let count = layout.len();
    let before = std::mem::replace(&mut page.layout, layout);
    let others = &mut page.other_layouts;
    others.retain(|other| other.len() != count && other.len() != before.len());
    if !before.is_empty() && before.len() != count {
        others.push(before);
    }
}

fn layouts(page: &HomePage) -> impl Iterator<Item = &Layout> {
    std::iter::once(&page.layout).chain(&page.other_layouts)
}

fn layouts_mut(page: &mut HomePage) -> impl Iterator<Item = &mut Layout> {
    std::iter::once(&mut page.layout).chain(&mut page.other_layouts)
}

/// Rang de la page où se trouve `place` : la première, s'il n'a jamais été placé.
#[must_use]
pub fn page_of(pages: &[HomePage], place: &Place) -> usize {
    let holds = |page: &HomePage| {
        layouts(page)
            .flatten()
            .flatten()
            .any(|known| known == place)
    };
    pages.iter().position(holds).unwrap_or(0)
}

/// Emmène un widget en tête de la page `to`, montrée en `count` colonnes.
///
/// Rend faux si cette page n'existe pas.
pub fn send(pages: &mut [HomePage], place: &Place, to: usize, count: usize) -> bool {
    if to >= pages.len() {
        return false;
    }
    for layout in pages.iter_mut().flat_map(layouts_mut) {
        for column in layout {
            column.retain(|known| known != place);
        }
    }
    let page = &mut pages[to];
    if !layouts(page).any(|layout| layout.len() == count) {
        // Ce nombre de colonnes n'a pas encore sa disposition : elle part de l'autre.
        let known: Vec<Place> = chosen(page, count).iter().flatten().cloned().collect();
        let ranks = arrange(&page.layout, &known, count);
        let column = |ranks: Vec<usize>| ranks.into_iter().map(|rank| known[rank].clone());
        let layout = ranks.into_iter().map(|ranks| column(ranks).collect());
        keep(page, layout.collect());
    }
    for layout in layouts_mut(page) {
        if let Some(first) = layout.first_mut() {
            first.insert(0, place.clone());
        }
    }
    true
}

/// Répartit `shown` en `count` colonnes ; rend leur rang dans `shown`.
///
/// Un widget jamais placé va au bout de la colonne la plus courte. Sur un écran d'une
/// autre largeur, l'ordre de lecture est gardé.
#[must_use]
pub fn arrange(layout: &[Vec<Place>], shown: &[Place], count: usize) -> Vec<Vec<usize>> {
    let count = count.max(1);
    let mut columns = vec![Vec::new(); count];
    let mut left: Vec<usize> = (0..shown.len()).collect();
    let mut take = |place: &Place| {
        let position = left.iter().position(|index| shown[*index] == *place)?;
        Some(left.remove(position))
    };
    if layout.len() == count {
        for (column, places) in columns.iter_mut().zip(layout) {
            column.extend(places.iter().filter_map(&mut take));
        }
    } else {
        let rows = layout.iter().map(Vec::len).max().unwrap_or(0);
        let read =
            (0..rows).flat_map(|row| layout.iter().filter_map(move |column| column.get(row)));
        for (turn, index) in read.filter_map(&mut take).enumerate() {
            columns[turn % count].push(index);
        }
    }
    for index in left {
        if let Some(shortest) = columns.iter_mut().min_by_key(|column| column.len()) {
            shortest.push(index);
        }
    }
    columns
}

/// Déplace un widget, donné par colonne et rang, avant celui qui occupe `to`.
#[must_use]
pub fn moved(
    mut layout: Vec<Vec<Place>>,
    from: (usize, usize),
    to: (usize, usize),
) -> Vec<Vec<Place>> {
    if from.1 >= layout.get(from.0).map_or(0, Vec::len) || to.0 >= layout.len() {
        return layout;
    }
    let place = layout[from.0].remove(from.1);
    // Le retrait a décalé ce qui suivait dans la même colonne.
    let row = if from.0 == to.0 && from.1 < to.1 {
        to.1 - 1
    } else {
        to.1
    };
    let column = &mut layout[to.0];
    column.insert(row.min(column.len()), place);
    layout
}

/// Remplace, dans les choix de la personne, les noms affichés par les identifiants.
///
/// Une configuration d'avant les identifiants désigne tout par son nom. Rend vrai si
/// quelque chose a changé.
pub fn adopt(display: &mut Display, module: &str, offer: &Offer) -> bool {
    let key = |name: &mut String| {
        let known = |widget: &&albertos_admin::device::WidgetName| widget.key == *name;
        if offer.widgets.iter().any(|widget| known(&widget)) {
            return false;
        }
        let found = offer.widgets.iter().find(|widget| widget.name == *name);
        if let Some(widget) = found {
            name.clone_from(&widget.key);
        }
        found.is_some()
    };
    let mut changed = false;
    if offer.name != module
        && let Some(names) = display.hidden.remove(&offer.name)
    {
        let hidden = display.hidden.entry(module.to_owned()).or_default();
        hidden.extend(names);
        changed = true;
    }
    for name in display.hidden.get_mut(module).into_iter().flatten() {
        changed |= key(name);
    }
    // La disposition d'avant les pages suit aussi, tant qu'elle est montrée.
    let old = std::iter::once(&mut display.layout).chain(&mut display.other_layouts);
    let layouts = display.pages.iter_mut().flat_map(layouts_mut).chain(old);
    for [owner, name] in layouts.flatten().flatten() {
        if *owner == offer.name && offer.name != module {
            module.clone_into(owner);
            changed = true;
        }
        if owner == module {
            changed |= key(name);
        }
    }
    changed
}

#[cfg(test)]
mod tests {
    use albertos_admin::device::WidgetName;

    use super::*;

    #[test]
    fn reprend_les_choix_notes_par_nom() {
        let widget = |key: &str, name: &str| WidgetName {
            key: key.to_owned(),
            name: name.to_owned(),
        };
        let offer = Offer {
            name: "Météo".to_owned(),
            widgets: vec![widget("now", "Québec"), widget("Heures", "Heures")],
        };
        let pair = |module: &str, name: &str| [module.to_owned(), name.to_owned()];
        let mut display = Display {
            hidden: [("Météo".to_owned(), vec!["Québec".to_owned()])].into(),
            layout: vec![vec![pair("Météo", "Heures"), pair("Autre", "Québec")]],
            ..Display::default()
        };
        assert!(adopt(&mut display, "meteo", &offer));
        assert_eq!(display.hidden["meteo"], ["now"]);
        assert_eq!(display.hidden.len(), 1);
        assert_eq!(
            display.layout[0],
            [pair("meteo", "Heures"), pair("Autre", "Québec")]
        );
        // Une seconde fois, il n'y a plus rien à reprendre.
        assert!(!adopt(&mut display, "meteo", &offer));
    }

    fn place(name: &str) -> Place {
        ["M".to_owned(), name.to_owned()]
    }

    fn places(names: &str) -> Vec<Place> {
        names.split_terminator(' ').map(place).collect()
    }

    #[test]
    fn garde_la_disposition_choisie() {
        let shown = places("a b c d");
        assert_eq!(arrange(&[], &shown, 2), [[0, 2], [1, 3]]);
        let layout = [places("d a"), places("b")];
        // « c » n'a pas été placé, « z » a disparu.
        assert_eq!(arrange(&layout, &shown, 2), [vec![3, 0], vec![1, 2]]);
        let layout = [places("z d a"), places("b c")];
        assert_eq!(arrange(&layout, &shown, 2), [vec![3, 0], vec![1, 2]]);
        // Trois colonnes : lu ligne par ligne, puis distribué.
        assert_eq!(arrange(&layout, &shown, 3), [vec![1, 0], vec![3], vec![2]]);
        assert_eq!(arrange(&layout, &[], 2), [Vec::<usize>::new(), Vec::new()]);
    }

    #[test]
    fn retrouve_la_disposition_de_chaque_largeur() {
        let (two, three) = (
            vec![places("d a"), places("b c")],
            vec![places("a"), places("b"), places("c d")],
        );
        let mut page = HomePage::default();
        assert_eq!(chosen(&page, 2), [] as [Vec<Place>; 0]);
        keep(&mut page, two.clone());
        assert_eq!(chosen(&page, 3), two);
        keep(&mut page, three.clone());
        assert_eq!(chosen(&page, 2), two);
        assert_eq!(chosen(&page, 3), three);
        // Changée de nouveau, elle remplace l'ancienne au lieu de s'y ajouter.
        let again = vec![places("a b c"), places("d")];
        keep(&mut page, again.clone());
        assert_eq!(chosen(&page, 2), again);
        assert_eq!(chosen(&page, 3), three);
        assert_eq!(page.other_layouts.len(), 1);
    }

    #[test]
    fn emmene_un_widget_sur_une_autre_page() {
        let mut display = Display {
            layout: vec![places("a b"), places("c")],
            other_layouts: vec![vec![places("a b c")]],
            ..Display::default()
        };
        // Une configuration d'avant les pages en donne une, sans rien perdre.
        assert_eq!(display.home()[0].layout, display.layout);
        display.home_mut().push(HomePage::default());
        let old = display.layout.clone();
        let pages = display.home_mut();
        assert_eq!(page_of(pages, &place("b")), 0);
        assert!(send(pages, &place("b"), 1, 2));
        assert_eq!(page_of(pages, &place("b")), 1);
        assert_eq!(pages[0].layout, [places("a"), places("c")]);
        assert_eq!(pages[0].other_layouts, [[places("a c")]]);
        assert_eq!(pages[1].layout, [places("b"), vec![]]);
        // Vu en trois colonnes, puis de retour en deux : il y est toujours.
        assert!(send(pages, &place("c"), 1, 3));
        assert_eq!(chosen(&pages[1], 3), [places("c b"), vec![], vec![]]);
        assert_eq!(chosen(&pages[1], 2), [places("c b"), vec![]]);
        assert!(!send(pages, &place("a"), 5, 2));
        assert_eq!(page_of(pages, &place("jamais")), 0);
        assert_eq!(display.layout, old, "figée pour la version précédente");
    }

    #[test]
    fn deplace_dans_une_colonne_ou_une_autre() {
        let layout = || vec![places("a b c"), places("d")];
        assert_eq!(moved(layout(), (0, 0), (0, 2))[0], places("b a c"));
        assert_eq!(moved(layout(), (0, 2), (0, 0))[0], places("c a b"));
        assert_eq!(
            moved(layout(), (0, 1), (1, 1)),
            [places("a c"), places("d b")]
        );
        assert_eq!(moved(layout(), (0, 1), (0, 1)), layout());
        assert_eq!(moved(layout(), (3, 0), (0, 0)), layout());
        assert_eq!(moved(layout(), (1, 0), (0, 9))[0], places("a b c d"));
    }
}
