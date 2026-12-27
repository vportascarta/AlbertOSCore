//! Thèmes de couleurs de l'interface.
//!
//! Un thème part d'un thème de slint-kit et n'en change que les couleurs et les
//! tailles : boutons, champs et bulles suivent donc sans code à part. Les couples
//! de couleurs sont vérifiés par un test de contraste.

use albertos_core::theme::{PALETTES, find};
use albertos_i18n::translate;
use albertos_ui::{
    ButtonContentLayout, ChartTheme, KitThemeContext, KitThemes, Look, MainWindow, State,
    ThemeChoice,
};
use slint::{Color, ComponentHandle, ModelRc, VecModel};

/// Couleurs des états : lumière, chaleur, froid, en ordre, à surveiller, problème.
const TINTS_DARK: [u32; 6] = [
    0xff_c857, 0xff_8f66, 0x6c_c4ff, 0x4a_de80, 0xf0_a83c, 0xf8_7171,
];
const TINTS_LIGHT: [u32; 6] = [0x9a_5b00, 0xc2_410c, 0x03_69a1, GREEN, 0x92_4c0e, 0xb9_1c1c];
const INK: u32 = 0x02_0617;

/// Bouton vert des thèmes clairs, et son texte.
const GREEN: u32 = 0x15_803d;
const WHITE: u32 = 0xff_ffff;

fn color(value: u32) -> Color {
    let [_, red, green, blue] = value.to_be_bytes();
    Color::from_rgb_u8(red, green, blue)
}

/// Propose les thèmes dans les paramètres.
pub fn offer(window: &MainWindow) {
    let choices = PALETTES.iter().map(|palette| ThemeChoice {
        id: palette.id.into(),
        name: translate(palette.name).into(),
        canvas: color(palette.canvas),
        surface: color(palette.surface),
        accent: color(palette.accent),
        text: color(palette.text),
    });
    window
        .global::<State>()
        .set_themes(ModelRc::new(choices.collect::<VecModel<_>>()));
}

fn show_states(look: &Look<'_>, dark: bool) {
    let tints = if dark { TINTS_DARK } else { TINTS_LIGHT };
    let [light, heat, cool, good, warning, danger] = tints.map(color);
    look.set_light(light);
    look.set_heat(heat);
    look.set_cool(cool);
    look.set_good(good);
    look.set_warning(warning);
    look.set_danger(danger);
    look.set_on_tint(color(if dark { INK } else { WHITE }));
}

/// Applique le thème `id` ; un nom inconnu donne le premier.
pub fn apply(window: &MainWindow, id: &str, reduce_motion: bool) {
    let palette = find(id);
    let kit = window.global::<KitThemes>();
    let mut theme = if palette.dark {
        kit.get_dark()
    } else {
        kit.get_light()
    };
    let (canvas, surface, line) = (
        color(palette.canvas),
        color(palette.surface),
        color(palette.line),
    );
    let (text, muted, accent) = (
        color(palette.text),
        color(palette.muted),
        color(palette.accent),
    );
    let on_accent = color(palette.on_accent);
    theme.canvas = canvas;
    theme.surface = surface;
    theme.surface_raised = surface;
    theme.surface_inset = line.mix(&surface, 0.45);
    theme.text_primary = text;
    theme.text_secondary = muted;
    theme.placeholder = muted;
    theme.accent = accent;
    theme.on_accent = on_accent;
    theme.accent_hover = accent.mix(&text, 0.88);
    theme.accent_pressed = accent.mix(&canvas, 0.82);
    theme.accent_subtle = accent.mix(&surface, 0.18);
    theme.accent_ink = accent;
    theme.selection = accent.mix(&surface, 0.4);
    theme.on_selection = text;
    theme.border_subtle = line;
    theme.border_strong = muted;
    theme.control_fill = line.mix(&surface, 0.6);
    theme.control_border = line;
    theme.choice_fill = accent;
    theme.on_choice_fill = on_accent;
    theme.choice_thumb = surface;
    theme.switch_thumb_on = on_accent;
    theme.field_background = canvas;
    theme.field_border = muted;
    theme.progress_track = line;
    theme.hover = line.mix(&surface, 0.8);
    theme.pressed = line;
    theme.disabled_fill = line.mix(&surface, 0.5);
    theme.disabled_text = muted.mix(&surface, 0.75);
    theme.focus.color = text;
    if !palette.dark {
        // Le vert du kit est trop clair pour un texte blanc.
        theme.success = color(GREEN);
        theme.on_success = color(WHITE);
        theme.success_hover = color(GREEN).mix(&text, 0.88);
        theme.success_pressed = color(GREEN).mix(&text, 0.76);
    }
    // Icône et libellé côte à côte : un libellé court tient dans un bouton étroit.
    theme.button_content = ButtonContentLayout::Grouped;
    theme.reduced_motion = reduce_motion;

    // Un écran mural se lit de loin et se touche du doigt : tout est plus grand
    // que les tailles de bureau du kit.
    theme.typography.size_caption = 14.0;
    theme.typography.size_control = 17.0;
    theme.typography.size_body = 17.0;
    theme.typography.line_height_control = 24.0;
    theme.shape.radius_control = 14.0;
    theme.shape.radius_container = 16.0;
    theme.spacing.comfortable.height = 52.0;
    theme.spacing.comfortable.padding_inline = 16.0;
    theme.spacing.comfortable.field_padding_inline = 16.0;
    theme.geometry.icon_medium = 20.0;
    theme.geometry.icon_comfortable = 22.0;
    theme.geometry.switch_width = 46.0;
    theme.geometry.switch_height = 26.0;
    theme.geometry.switch_thumb = 22.0;
    window.global::<KitThemeContext>().set_current(theme);

    let look = window.global::<Look>();
    let phases = if palette.dark {
        [0x43_d99b, 0xae_92ff, 0xff_b060, 0xff_7b7b]
    } else {
        [0x2f_c088, 0x9a_7bf5, 0xf5_9a3d, 0xf0_6a6a]
    };
    look.set_listening(color(phases[0]));
    look.set_thinking(color(phases[1]));
    look.set_speaking(color(phases[2]));
    look.set_error(color(phases[3]));
    show_states(&look, palette.dark);
    look.set_reduce_motion(reduce_motion);

    let charts = window.global::<ChartTheme>();
    charts.set_dark(palette.dark);
    charts.set_text_color(muted);
    charts.set_grid_color(line.with_alpha(0.7));
    charts.set_axis_color(line);
    charts.set_background(surface.into());
    charts.set_font_size(13.0);
    charts.set_line_width(3.0);
    charts.set_fill_opacity(0.18);

    window.global::<State>().set_theme(palette.id.into());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn luminance(value: u32) -> f64 {
        let [_, red, green, blue] = value.to_be_bytes();
        let linear = |channel: u8| {
            let channel = f64::from(channel) / 255.0;
            if channel <= 0.040_45 {
                channel / 12.92
            } else {
                ((channel + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(red) + 0.7152 * linear(green) + 0.0722 * linear(blue)
    }

    fn contrast(first: u32, second: u32) -> f64 {
        let (first, second) = (luminance(first), luminance(second));
        (first.max(second) + 0.05) / (first.min(second) + 0.05)
    }

    #[test]
    fn chaque_theme_reste_lisible() {
        for palette in PALETTES {
            for (name, front, back) in [
                ("texte", palette.text, palette.surface),
                ("texte sur le fond", palette.text, palette.canvas),
                ("texte discret", palette.muted, palette.surface),
                ("texte discret sur le fond", palette.muted, palette.canvas),
                ("bouton", palette.on_accent, palette.accent),
                ("accent", palette.accent, palette.surface),
            ] {
                let ratio = contrast(front, back);
                assert!(ratio >= 4.5, "{} : {name} à {ratio:.2}", palette.id);
            }
        }
    }

    #[test]
    fn chaque_etat_se_voit() {
        let mix = |front: u32, back: u32| {
            let channel = |shift: u32| {
                let part = |value: u32| (value >> shift) & 0xff;
                ((part(front) * 20 + part(back) * 80) / 100) << shift
            };
            channel(16) | channel(8) | channel(0)
        };
        for palette in PALETTES {
            let (tints, ink) = if palette.dark {
                (TINTS_DARK, INK)
            } else {
                (TINTS_LIGHT, WHITE)
            };
            for tint in tints {
                let name = format!("{} : {tint:06x}", palette.id);
                assert!(contrast(ink, tint) >= 4.5, "texte, {name}");
                // Barre d'un curseur, et icône sur sa propre teinte pâle.
                assert!(contrast(tint, palette.surface) >= 3.0, "barre, {name}");
                let halo = mix(tint, palette.surface);
                assert!(contrast(tint, halo) >= 3.0, "icône, {name}");
            }
        }
    }

    #[test]
    fn le_bouton_vert_reste_lisible_en_blanc() {
        assert!(contrast(WHITE, GREEN) >= 4.5);
    }

    #[test]
    fn un_theme_inconnu_donne_le_premier() {
        assert_eq!(find("disparu").id, "ocean");
        assert_eq!(find("clair").id, "clair");
    }
}
