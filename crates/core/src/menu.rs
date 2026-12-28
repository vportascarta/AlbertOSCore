//! Menu des réglages, le même à l'écran et dans l'administration.
//!
//! Il n'est décrit qu'ici : un nom, une icône ou un ordre ne peut donc pas différer d'un
//! côté à l'autre. Chaque côté dessine ensuite les pages, désignées par leur identifiant.

use albertos_i18n::{mark, translate};

use crate::database::fold;

/// Page de réglages.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Page {
    /// Identifiant, qui sert aussi d'adresse dans l'administration.
    pub id: &'static str,
    name: &'static str,
    /// Icône, par son nom dans [`crate::icon`].
    pub icon: &'static str,
    /// Vrai si la page règle le système : absente quand un ordinateur s'en charge.
    pub system: bool,
    /// Autres mots qui y mènent, en plus de son nom.
    words: &'static str,
}

impl Page {
    /// Nom affiché.
    #[must_use]
    pub fn title(&self) -> &'static str {
        translate(self.name)
    }

    /// Autres mots par lesquels on la cherche, séparés par des virgules.
    #[must_use]
    pub fn words(&self) -> &'static str {
        translate(self.words)
    }
}

/// Section du menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Section {
    /// Identifiant.
    pub id: &'static str,
    name: &'static str,
    /// Icône, par son nom dans [`crate::icon`].
    pub icon: &'static str,
    /// Pages, dans l'ordre.
    pub pages: &'static [Page],
}

impl Section {
    /// Nom affiché.
    #[must_use]
    pub fn title(&self) -> &'static str {
        translate(self.name)
    }

    /// Pages à montrer ; `system` est vrai dans l'image complète.
    pub fn shown(&self, system: bool) -> impl Iterator<Item = &'static Page> {
        self.pages.iter().filter(move |page| system || !page.system)
    }
}

const fn page(
    id: &'static str,
    name: &'static str,
    icon: &'static str,
    words: &'static str,
) -> Page {
    Page {
        id,
        name,
        icon,
        system: false,
        words,
    }
}

const fn system(page: Page) -> Page {
    Page {
        system: true,
        ..page
    }
}

/// Le menu entier.
pub const MENU: [Section; 7] = [
    Section {
        id: "assistant",
        name: mark!("Assistant"),
        icon: "bot",
        pages: &[
            page(
                "modele",
                mark!("Modèle"),
                "brain",
                mark!(
                    "fournisseur, Ollama, Claude, OpenAI, Gemini, OpenRouter, clé d’API, repli, consignes"
                ),
            ),
            page(
                "voix",
                mark!("Voix et réveil"),
                "audio-lines",
                mark!("mot de réveil, transcription, parole, synthèse, Wyoming, écouter"),
            ),
            page(
                "conversation",
                mark!("Conversation"),
                "messages-square",
                mark!("écouter de nouveau, historique, micro"),
            ),
        ],
    },
    Section {
        id: "ecran",
        name: mark!("Écran"),
        icon: "monitor",
        pages: &[
            page(
                "widgets",
                mark!("Pages et widgets"),
                "layout-grid",
                mark!("tuiles, page de repos, défiler, déplacer"),
            ),
            page(
                "themes",
                mark!("Thèmes"),
                "palette",
                mark!("couleurs, sombre, clair, animations"),
            ),
            page(
                "affichage",
                mark!("Affichage"),
                "sun",
                mark!("luminosité, taille, zoom"),
            ),
            page(
                "langue",
                mark!("Langue"),
                "globe",
                mark!("français, English, español, italiano, português"),
            ),
        ],
    },
    Section {
        id: "medias",
        name: mark!("Son et médias"),
        icon: "volume-2",
        pages: &[
            page(
                "son",
                mark!("Son"),
                "volume-2",
                mark!("volume, haut-parleur, micro, musique, entrée ligne, platine"),
            ),
            system(page(
                "bluetooth",
                mark!("Bluetooth"),
                "bluetooth",
                mark!("téléphone, enceinte, associer"),
            )),
            page(
                "fichiers",
                mark!("Mes fichiers"),
                "folder-open",
                mark!("dossier partagé, photos, vidéos, musique, réseau, place"),
            ),
            page(
                "complements",
                mark!("Compléments en ligne"),
                "sparkles",
                mark!("pochettes, Shazam, reconnaître un morceau"),
            ),
        ],
    },
    Section {
        id: "modules",
        name: mark!("Modules"),
        icon: "blocks",
        pages: &[
            page(
                "modules",
                mark!("Installés"),
                "blocks",
                mark!("outils, permissions, adresses, jeton, retirer"),
            ),
            page(
                "permissions",
                mark!("Permissions"),
                "shield-check",
                mark!("autoriser, refuser, position, fichiers, notifications, vie privée"),
            ),
            page(
                "identifiants",
                mark!("Identifiants"),
                "key-round",
                mark!("mot de passe, clé, jeton, compte, coffre"),
            ),
            page(
                "magasin",
                mark!("Magasin"),
                "store",
                mark!("installer un module, mettre à jour un module"),
            ),
        ],
    },
    Section {
        id: "activite",
        name: mark!("Activité"),
        icon: "activity",
        pages: &[
            page(
                "notifications",
                mark!("Notifications"),
                "bell",
                mark!("ne pas déranger, nuit, sons, lire à voix haute, éteindre l’écran"),
            ),
            page(
                "taches",
                mark!("Tâches"),
                "list-checks",
                mark!("rappels, minuteurs, tâches programmées"),
            ),
            page(
                "conversations",
                mark!("Conversations"),
                "message-circle",
                mark!("historique, relire, effacer"),
            ),
            page(
                "journal",
                mark!("Journal"),
                "scroll-text",
                mark!("messages, échanges, erreurs"),
            ),
        ],
    },
    Section {
        id: "maison",
        name: mark!("Maison"),
        icon: "house",
        pages: &[
            page(
                "position",
                mark!("Position"),
                "map-pin",
                mark!("ville, pays, latitude, longitude, où est la maison, météo"),
            ),
            page(
                "heure",
                mark!("Date et heure"),
                "clock",
                mark!("fuseau horaire, horloge"),
            ),
        ],
    },
    Section {
        id: "appareil",
        name: mark!("Appareil"),
        icon: "cpu",
        pages: &[
            system(page(
                "reseau",
                mark!("Réseau"),
                "wifi",
                mark!("Wi-Fi, nom de l’appareil, adresse IP, câble"),
            )),
            system(page(
                "mises-a-jour",
                mark!("Mises à jour"),
                "download",
                mark!("version, bêta, installer la nuit, adresse des versions"),
            )),
            page(
                "acces",
                mark!("Accès"),
                "lock",
                mark!("administration, code, SSH, certificat, empreinte"),
            ),
            page(
                "materiel",
                mark!("Matériel"),
                "hard-drive",
                mark!("processeur, mémoire, température, services, pilotes"),
            ),
            page(
                "a-propos",
                mark!("À propos"),
                "info",
                mark!("version, éteindre, redémarrer, réinitialiser, licence"),
            ),
        ],
    },
];

/// Page `id`, avec sa section.
#[must_use]
pub fn find(id: &str) -> Option<(&'static Section, &'static Page)> {
    MENU.iter().find_map(|section| {
        let page = section.pages.iter().find(|page| page.id == id)?;
        Some((section, page))
    })
}

/// Pages qui répondent à `text`, sans égard aux accents ni aux majuscules : celles dont le
/// nom convient d'abord. Rien pour un texte vide.
#[must_use]
pub fn search(text: &str, system: bool) -> Vec<(&'static Section, &'static Page)> {
    // « wifi » trouve « Wi-Fi ».
    let plain = |text: &str| fold(text).replace('-', "");
    let text = plain(text);
    let wanted: Vec<&str> = text.split_whitespace().collect();
    if wanted.is_empty() {
        return Vec::new();
    }
    let has = |content: String| wanted.iter().all(|word| content.contains(word));
    let (mut named, mut related) = (Vec::new(), Vec::new());
    for section in &MENU {
        for page in section.shown(system) {
            if has(plain(page.title())) {
                named.push((section, page));
            } else if has(plain(&format!(
                "{} {} {}",
                section.title(),
                page.title(),
                page.words()
            ))) {
                related.push((section, page));
            }
        }
    }
    named.extend(related);
    named
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;
    use crate::icon;

    #[test]
    fn chaque_page_est_unique_et_a_son_icone() {
        let mut seen = BTreeSet::new();
        for section in &MENU {
            assert!(icon::find(section.icon).is_some(), "{}", section.icon);
            // Aucune section ne reste vide sur un ordinateur.
            assert!(section.shown(false).count() > 0, "{}", section.id);
            for page in section.pages {
                assert!(icon::find(page.icon).is_some(), "{}", page.icon);
                assert!(seen.insert(page.id), "{} en double", page.id);
                assert_eq!(find(page.id).unwrap().1, page);
            }
        }
        assert_eq!(find("licorne"), None);
    }

    #[test]
    fn trouve_une_page_par_un_mot() {
        let ids = |text: &str, system| -> Vec<&str> {
            search(text, system)
                .iter()
                .map(|(_, page)| page.id)
                .collect()
        };
        assert_eq!(ids("reseau", true)[0], "reseau");
        assert_eq!(ids("WIFI", true), ["reseau"]);
        assert_eq!(ids("wi-fi", true), ["reseau"]);
        assert!(!ids("wi-fi", false).contains(&"reseau"));
        assert_eq!(ids("luminosite", true), ["affichage"]);
        // Le nom d'abord, puis les autres mots.
        assert_eq!(
            ids("conversation", true)[..2],
            ["conversation", "conversations"]
        );
        assert_eq!(ids("  ", true), Vec::<&str>::new());
    }
}
