//! Icônes que les modules peuvent montrer : tout [Lucide](https://lucide.dev/icons), par nom.
//!
//! `icons.tsv` et la liste de `docs/icones.md` viennent de `scripts/icones.py`.

use std::sync::OnceLock;

/// Une ligne par icône, triée par nom : nom, traits, remplissage.
const DATA: &str = include_str!("icons.tsv");

/// Dessin d'une icône, en tracés SVG sur une grille de 24.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Icon {
    /// Tracés dessinés au trait.
    pub stroke: &'static str,
    /// Tracés remplis ; souvent vide.
    pub fill: &'static str,
}

/// Cherche une icône par son nom exact.
#[must_use]
pub fn find(name: &str) -> Option<Icon> {
    static ICONS: OnceLock<Vec<(&str, Icon)>> = OnceLock::new();
    let icons = ICONS.get_or_init(|| DATA.lines().filter_map(read).collect());
    let index = icons.binary_search_by_key(&name, |(name, _)| *name).ok()?;
    icons.get(index).map(|(_, icon)| *icon)
}

fn read(line: &'static str) -> Option<(&'static str, Icon)> {
    let mut parts = line.split('\t');
    let (name, stroke, fill) = (parts.next()?, parts.next()?, parts.next()?);
    Some((name, Icon { stroke, fill }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trouve_chaque_icone() {
        assert!(DATA.lines().count() > 1_900);
        for line in DATA.lines() {
            let (name, icon) = read(line).unwrap();
            assert_eq!(find(name), Some(icon), "{name}");
            assert!(!icon.stroke.is_empty() || !icon.fill.is_empty(), "{name}");
        }
        assert_eq!(find("licorne"), None);
        assert_eq!(find(""), None);
    }
}
