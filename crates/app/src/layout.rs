//! Disposition des widgets de la page de repos, telle que la personne l'a glissée.

/// Module et nom d'un widget.
pub type Place = [String; 2];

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

#[cfg(test)]
mod tests {
    use super::*;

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
