//! Disposition des widgets de la page de repos, telle que la personne l'a glissée.

use albertos_admin::device::Offer;
use albertos_core::config::Display;

/// Identifiants d'un module et d'un de ses widgets.
pub type Place = [String; 2];

/// Disposition à montrer en `count` colonnes : celle choisie pour ce nombre, sinon la
/// dernière choisie.
#[must_use]
pub fn chosen(display: &Display, count: usize) -> &[Vec<Place>] {
    let all = std::iter::once(&display.layout).chain(&display.other_layouts);
    all.into_iter()
        .find(|layout| layout.len() == count)
        .unwrap_or(&display.layout)
}

/// Garde `layout`, sans perdre celles choisies avec un autre nombre de colonnes.
pub fn keep(display: &mut Display, layout: Vec<Vec<Place>>) {
    let count = layout.len();
    let before = std::mem::replace(&mut display.layout, layout);
    let others = &mut display.other_layouts;
    others.retain(|other| other.len() != count && other.len() != before.len());
    if !before.is_empty() && before.len() != count {
        others.push(before);
    }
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
    let layouts = std::iter::once(&mut display.layout).chain(&mut display.other_layouts);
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
        let mut display = Display::default();
        assert_eq!(chosen(&display, 2), [] as [Vec<Place>; 0]);
        keep(&mut display, two.clone());
        assert_eq!(chosen(&display, 3), two);
        keep(&mut display, three.clone());
        assert_eq!(chosen(&display, 2), two);
        assert_eq!(chosen(&display, 3), three);
        // Changée de nouveau, elle remplace l'ancienne au lieu de s'y ajouter.
        let again = vec![places("a b c"), places("d")];
        keep(&mut display, again.clone());
        assert_eq!(chosen(&display, 2), again);
        assert_eq!(chosen(&display, 3), three);
        assert_eq!(display.other_layouts.len(), 1);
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
