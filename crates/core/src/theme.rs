//! Couleurs des thèmes, pour l'interface et pour les modules qui les demandent.

use albertos_i18n::mark;
use serde_json::{Value, json};

/// Couleurs principales d'un thème ; les autres en découlent.
#[derive(Debug, Clone, Copy)]
pub struct Palette {
    /// Nom enregistré dans la configuration.
    pub id: &'static str,
    /// Nom affiché, à traduire.
    pub name: &'static str,
    /// Vrai si le fond est sombre.
    pub dark: bool,
    /// Fond de l'écran.
    pub canvas: u32,
    /// Fond d'une carte.
    pub surface: u32,
    /// Bordures et creux.
    pub line: u32,
    /// Texte.
    pub text: u32,
    /// Texte discret.
    pub muted: u32,
    /// Couleur principale.
    pub accent: u32,
    /// Texte posé sur la couleur principale.
    pub on_accent: u32,
}

/// Thèmes offerts ; le premier est celui d'un appareil neuf.
pub const PALETTES: [Palette; 10] = [
    Palette {
        id: "ocean",
        name: mark!("Océan"),
        dark: true,
        canvas: 0x0a_1018,
        surface: 0x14_1d2a,
        line: 0x2b_3a4f,
        text: 0xe9_eef5,
        muted: 0xa3_b0c2,
        accent: 0x63_a8ff,
        on_accent: 0x08_111d,
    },
    Palette {
        id: "foret",
        name: mark!("Forêt"),
        dark: true,
        canvas: 0x0a_130f,
        surface: 0x13_201a,
        line: 0x2b_4236,
        text: 0xe8_f3ec,
        muted: 0xa2_b8ab,
        accent: 0x4f_d69a,
        on_accent: 0x06_140d,
    },
    Palette {
        id: "amethyste",
        name: mark!("Améthyste"),
        dark: true,
        canvas: 0x11_0d19,
        surface: 0x1d_172a,
        line: 0x3d_3252,
        text: 0xf0_ebf8,
        muted: 0xb5_a9c9,
        accent: 0xb7_94ff,
        on_accent: 0x14_0b22,
    },
    Palette {
        id: "braise",
        name: mark!("Braise"),
        dark: true,
        canvas: 0x15_0e0a,
        surface: 0x23_1812,
        line: 0x4a_3527,
        text: 0xf7_ede5,
        muted: 0xc7_b0a0,
        accent: 0xff_9d5c,
        on_accent: 0x1c_0d04,
    },
    Palette {
        id: "framboise",
        name: mark!("Framboise"),
        dark: true,
        canvas: 0x16_0c11,
        surface: 0x25_151d,
        line: 0x4e_2f3f,
        text: 0xf8_eaf0,
        muted: 0xcb_a8b7,
        accent: 0xff_7ba5,
        on_accent: 0x1f_0710,
    },
    Palette {
        id: "clair",
        name: mark!("Plein jour"),
        dark: false,
        canvas: 0xf0_f3f7,
        surface: 0xff_ffff,
        line: 0xd2_dae4,
        text: 0x17_202c,
        muted: 0x50_5e74,
        accent: 0x1d_62d1,
        on_accent: 0xff_ffff,
    },
    Palette {
        id: "clairiere",
        name: mark!("Clairière"),
        dark: false,
        canvas: 0xee_f6f1,
        surface: 0xff_ffff,
        line: 0xcb_dfd3,
        text: 0x14_241b,
        muted: 0x4a_6254,
        accent: 0x0e_7848,
        on_accent: 0xff_ffff,
    },
    Palette {
        id: "lilas",
        name: mark!("Lilas"),
        dark: false,
        canvas: 0xf4_f1fb,
        surface: 0xff_ffff,
        line: 0xdb_d2ec,
        text: 0x22_1a33,
        muted: 0x60_557a,
        accent: 0x6b_42c6,
        on_accent: 0xff_ffff,
    },
    Palette {
        id: "abricot",
        name: mark!("Abricot"),
        dark: false,
        canvas: 0xfb_f3ec,
        surface: 0xff_ffff,
        line: 0xec_dacb,
        text: 0x2b_1c11,
        muted: 0x72_5747,
        accent: 0xad_480b,
        on_accent: 0xff_ffff,
    },
    Palette {
        id: "petale",
        name: mark!("Pétale"),
        dark: false,
        canvas: 0xfc_f1f5,
        surface: 0xff_ffff,
        line: 0xf0_d3dd,
        text: 0x2e_1620,
        muted: 0x78_5061,
        accent: 0xbd_245d,
        on_accent: 0xff_ffff,
    },
];

impl Palette {
    /// Couleurs données à un module, en `#rrggbb`.
    #[must_use]
    pub fn colors(&self) -> Value {
        let hex = |value: u32| format!("#{value:06x}");
        json!({
            "dark": self.dark,
            "canvas": hex(self.canvas),
            "surface": hex(self.surface),
            "line": hex(self.line),
            "text": hex(self.text),
            "muted": hex(self.muted),
            "accent": hex(self.accent),
        })
    }
}

/// Thème `id` ; un nom inconnu donne le premier.
#[must_use]
pub fn find(id: &str) -> &'static Palette {
    PALETTES
        .iter()
        .find(|palette| palette.id == id)
        .unwrap_or(&PALETTES[0])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn donne_ses_couleurs() {
        let colors = find("ocean").colors();
        assert_eq!(colors["canvas"], "#0a1018");
        assert_eq!(colors["dark"], true);
        assert_eq!(find("disparu").id, "ocean");
    }
}
