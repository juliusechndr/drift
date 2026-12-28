//! Theme tokens, fonts and contrast rules for Drift's native UI.
//!
//! Desktop light/dark appearance and the desktop accent colour are inputs here.
//! Raw accents are never used directly for text or as a wash over content: the
//! palette derives contrast-safe accent text, edges, hover fills and on-accent
//! foregrounds so any desktop accent stays readable.

use std::sync::Arc;

use eframe::egui::{
    self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Stroke, TextStyle,
    Vec2,
};

pub const INTER_MEDIUM: &str = "Inter Medium";
pub const INTER_SEMIBOLD: &str = "Inter SemiBold";

const NEAR_BLACK: Color32 = Color32::BLACK;
const NEAR_WHITE: Color32 = Color32::WHITE;

/// Font id for regular UI copy.
pub fn regular(size: f32) -> FontId {
    FontId::new(size, FontFamily::Proportional)
}

/// Font id for medium-weight UI controls.
pub fn medium(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(Arc::from(INTER_MEDIUM)))
}

/// Font id for headings and emphasized labels.
pub fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(Arc::from(INTER_SEMIBOLD)))
}

/// Font id for paths, sizes, counts and other data.
pub fn mono(size: f32) -> FontId {
    FontId::new(size, FontFamily::Monospace)
}

/// Installs Drift's bundled fonts once at startup.
pub fn install_fonts(ctx: &egui::Context) {
    let defaults = FontDefinitions::default();
    let emoji_fallbacks: Vec<String> = defaults
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .filter(|name| name != "Ubuntu-Light")
        .collect();

    let mut fonts = FontDefinitions::default();
    fonts.font_data.insert(
        "drift-inter-regular".to_owned(),
        FontData::from_static(include_bytes!("../assets/fonts/Inter-Regular.ttf")).into(),
    );
    fonts.font_data.insert(
        "drift-inter-medium".to_owned(),
        FontData::from_static(include_bytes!("../assets/fonts/Inter-Medium.ttf")).into(),
    );
    fonts.font_data.insert(
        "drift-inter-semibold".to_owned(),
        FontData::from_static(include_bytes!("../assets/fonts/Inter-SemiBold.ttf")).into(),
    );
    fonts.font_data.insert(
        "drift-jetbrains-mono-medium".to_owned(),
        FontData::from_static(include_bytes!("../assets/fonts/JetBrainsMono-Medium.ttf")).into(),
    );

    let family = |primary: &str| -> Vec<String> {
        let mut list = Vec::with_capacity(1 + emoji_fallbacks.len());
        list.push(primary.to_owned());
        list.extend(emoji_fallbacks.iter().cloned());
        list
    };
    fonts
        .families
        .insert(FontFamily::Proportional, family("drift-inter-regular"));
    fonts.families.insert(
        FontFamily::Name(Arc::from(INTER_MEDIUM)),
        family("drift-inter-medium"),
    );
    fonts.families.insert(
        FontFamily::Name(Arc::from(INTER_SEMIBOLD)),
        family("drift-inter-semibold"),
    );
    let mut mono = family("drift-jetbrains-mono-medium");
    mono.push("drift-inter-regular".to_owned());
    fonts.families.insert(FontFamily::Monospace, mono);
    ctx.set_fonts(fonts);
}

#[derive(Clone, Copy, Debug)]
pub struct Palette {
    pub dark: bool,
    pub bg: Color32,
    pub surface: Color32,
    pub faint: Color32,
    pub selected: Color32,
    pub ink: Color32,
    pub muted: Color32,
    /// Hairline/decorative rules.
    pub line: Color32,
    /// Boundaries of interactive controls (≥ 3:1 against surfaces).
    pub control_border: Color32,
    /// Raw resolved accent (system accent or Drift brand), for swatches/fills.
    pub accent: Color32,
    /// Solid primary/active control fill.
    pub accent_fill: Color32,
    pub accent_hover: Color32,
    pub accent_pressed: Color32,
    /// Text/icon accent guaranteed ≥ 4.5:1 on Drift's surfaces.
    pub accent_text: Color32,
    /// Non-text accent for borders, bars and focus rings (≥ 3:1).
    pub accent_edge: Color32,
    /// Foreground on `accent_fill`/`accent_hover`/`accent_pressed`.
    pub on_accent: Color32,
    pub focus: Color32,
    pub sage: Color32,
    pub pale_sage: Color32,
    pub amber: Color32,
    pub pale_amber: Color32,
    pub rose: Color32,
    pub pale_rose: Color32,
    pub blue: Color32,
    pub pale_blue: Color32,
}

/// Builds a complete palette. `accent` is the resolved desktop accent (or the
/// Drift brand accent when the caller passes `None`).
pub fn palette(dark: bool, accent: Option<(u8, u8, u8)>) -> Palette {
    let base = Base::for_mode(dark);
    let raw_accent = accent
        .map(|(r, g, b)| Color32::from_rgb(r, g, b))
        .unwrap_or(base.brand);
    // Slightly tune the fill only when the desktop accent sits just below the
    // readable threshold for its natural foreground (e.g. #0078D7 on white).
    let (accent_fill, on_accent) = readable_fill(raw_accent);

    let surfaces = [base.bg, base.surface, base.faint, base.selected];
    let toward_text = if dark { NEAR_WHITE } else { NEAR_BLACK };
    let accent_text = ensure_contrast(accent_fill, &surfaces, 4.6, toward_text);
    let accent_edge = ensure_contrast(accent_fill, &surfaces, 3.1, toward_text);
    let hover_target = if on_accent == NEAR_WHITE {
        Color32::BLACK
    } else {
        Color32::WHITE
    };
    let accent_hover = mix(accent_fill, hover_target, 0.10);
    let accent_pressed = mix(accent_fill, hover_target, 0.20);

    Palette {
        dark,
        bg: base.bg,
        surface: base.surface,
        faint: base.faint,
        selected: base.selected,
        ink: base.ink,
        muted: base.muted,
        line: base.line,
        control_border: base.control_border,
        accent: raw_accent,
        accent_fill,
        accent_hover,
        accent_pressed,
        accent_text,
        accent_edge,
        on_accent,
        focus: accent_edge,
        sage: base.sage,
        pale_sage: base.pale_sage,
        amber: base.amber,
        pale_amber: base.pale_amber,
        rose: base.rose,
        pale_rose: base.pale_rose,
        blue: base.blue,
        pale_blue: base.pale_blue,
    }
}

struct Base {
    bg: Color32,
    surface: Color32,
    faint: Color32,
    selected: Color32,
    ink: Color32,
    muted: Color32,
    line: Color32,
    control_border: Color32,
    brand: Color32,
    sage: Color32,
    pale_sage: Color32,
    amber: Color32,
    pale_amber: Color32,
    rose: Color32,
    pale_rose: Color32,
    blue: Color32,
    pale_blue: Color32,
}

impl Base {
    fn for_mode(dark: bool) -> Self {
        if dark {
            Self {
                bg: Color32::from_rgb(16, 19, 17),
                surface: Color32::from_rgb(24, 28, 25),
                faint: Color32::from_rgb(33, 38, 34),
                selected: Color32::from_rgb(43, 51, 45),
                ink: Color32::from_rgb(243, 241, 234),
                muted: Color32::from_rgb(186, 194, 184),
                line: Color32::from_rgb(63, 72, 65),
                control_border: Color32::from_rgb(130, 140, 130),
                brand: Color32::from_rgb(217, 138, 95),
                sage: Color32::from_rgb(142, 224, 170),
                pale_sage: Color32::from_rgb(25, 58, 38),
                amber: Color32::from_rgb(248, 203, 110),
                pale_amber: Color32::from_rgb(62, 48, 20),
                rose: Color32::from_rgb(255, 168, 158),
                pale_rose: Color32::from_rgb(70, 31, 29),
                blue: Color32::from_rgb(150, 200, 247),
                pale_blue: Color32::from_rgb(24, 49, 72),
            }
        } else {
            Self {
                bg: Color32::from_rgb(244, 241, 234),
                surface: Color32::from_rgb(255, 254, 250),
                faint: Color32::from_rgb(236, 232, 222),
                selected: Color32::from_rgb(231, 225, 212),
                ink: Color32::from_rgb(24, 28, 25),
                muted: Color32::from_rgb(72, 80, 74),
                line: Color32::from_rgb(198, 192, 179),
                control_border: Color32::from_rgb(112, 116, 108),
                brand: Color32::from_rgb(179, 84, 46),
                sage: Color32::from_rgb(27, 105, 64),
                pale_sage: Color32::from_rgb(226, 242, 232),
                amber: Color32::from_rgb(122, 82, 0),
                pale_amber: Color32::from_rgb(251, 240, 212),
                rose: Color32::from_rgb(166, 43, 34),
                pale_rose: Color32::from_rgb(252, 232, 228),
                blue: Color32::from_rgb(30, 91, 143),
                pale_blue: Color32::from_rgb(230, 240, 250),
            }
        }
    }
}

/// Applies palette and typography to egui.
pub fn apply_theme(ctx: &egui::Context, palette: &Palette) {
    let theme = if palette.dark {
        egui::Theme::Dark
    } else {
        egui::Theme::Light
    };
    let mut visuals = if palette.dark {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };

    // Do not set `override_text_color`: widgets derive their foreground from
    // each interaction state so active accent-filled controls get readable text.
    visuals.override_text_color = None;
    visuals.panel_fill = palette.bg;
    visuals.window_fill = palette.bg;
    visuals.window_stroke = Stroke::new(1.0, palette.line);
    visuals.extreme_bg_color = palette.surface;
    visuals.faint_bg_color = palette.faint;
    visuals.selection.bg_fill = palette.selected;
    visuals.selection.stroke = Stroke::new(1.5, palette.accent_edge);
    visuals.hyperlink_color = palette.accent_text;
    visuals.warn_fg_color = palette.amber;
    visuals.error_fg_color = palette.rose;

    let widgets = &mut visuals.widgets;
    widgets.noninteractive.bg_fill = palette.surface;
    widgets.noninteractive.weak_bg_fill = palette.faint;
    widgets.noninteractive.bg_stroke = Stroke::new(1.0, palette.line);
    widgets.noninteractive.fg_stroke = Stroke::new(1.0, palette.ink);
    widgets.noninteractive.corner_radius = CornerRadius::same(6);
    widgets.noninteractive.expansion = 0.0;

    widgets.inactive.bg_fill = palette.surface;
    widgets.inactive.weak_bg_fill = palette.surface;
    widgets.inactive.bg_stroke = Stroke::new(1.0, palette.control_border);
    widgets.inactive.fg_stroke = Stroke::new(1.0, palette.ink);
    widgets.inactive.corner_radius = CornerRadius::same(6);
    widgets.inactive.expansion = 0.0;

    widgets.hovered.bg_fill = palette.selected;
    widgets.hovered.weak_bg_fill = palette.selected;
    widgets.hovered.bg_stroke = Stroke::new(1.5, palette.accent_edge);
    widgets.hovered.fg_stroke = Stroke::new(1.0, palette.ink);
    widgets.hovered.corner_radius = CornerRadius::same(6);
    widgets.hovered.expansion = 0.0;

    widgets.active.bg_fill = palette.accent_fill;
    widgets.active.weak_bg_fill = palette.accent_fill;
    widgets.active.bg_stroke = Stroke::new(1.5, palette.accent_edge);
    widgets.active.fg_stroke = Stroke::new(1.0, palette.on_accent);
    widgets.active.corner_radius = CornerRadius::same(6);
    widgets.active.expansion = 0.0;

    widgets.open.bg_fill = palette.selected;
    widgets.open.weak_bg_fill = palette.selected;
    widgets.open.bg_stroke = Stroke::new(1.5, palette.accent_edge);
    widgets.open.fg_stroke = Stroke::new(1.0, palette.ink);
    widgets.open.corner_radius = CornerRadius::same(6);
    widgets.open.expansion = 0.0;

    visuals.window_corner_radius = CornerRadius::same(8);
    visuals.menu_corner_radius = CornerRadius::same(6);
    ctx.set_visuals(visuals);

    let mut style = ctx.style_of(theme).as_ref().clone();
    style.spacing.item_spacing = Vec2::new(10.0, 8.0);
    style.spacing.button_padding = Vec2::new(14.0, 8.0);
    style.spacing.interact_size = Vec2::new(44.0, 36.0);
    // Solid, ink-coloured scroll bars appear whenever a view overflows. The
    // default floating bars are nearly invisible until the pointer is over
    // them, which hid the rest of Settings and long Inbox lists.
    let mut scroll = egui::style::ScrollStyle::solid();
    scroll.bar_width = 8.0;
    scroll.bar_inner_margin = 4.0;
    scroll.bar_outer_margin = 3.0;
    scroll.handle_min_length = 32.0;
    scroll.foreground_color = true;
    style.spacing.scroll = scroll;
    style.text_styles.insert(TextStyle::Body, regular(15.0));
    style.text_styles.insert(TextStyle::Button, medium(14.5));
    style.text_styles.insert(TextStyle::Small, regular(13.0));
    style.text_styles.insert(TextStyle::Heading, semibold(23.0));
    style.text_styles.insert(
        TextStyle::Monospace,
        FontId::new(13.5, FontFamily::Monospace),
    );
    ctx.set_style_of(theme, style);
    ctx.set_theme(theme);
}

/// WCAG 2.x relative luminance.
pub fn luminance(color: Color32) -> f32 {
    fn channel(value: u8) -> f32 {
        let value = f32::from(value) / 255.0;
        if value <= 0.04045 {
            value / 12.92
        } else {
            ((value + 0.055) / 1.055).powf(2.4)
        }
    }
    0.2126 * channel(color.r()) + 0.7152 * channel(color.g()) + 0.0722 * channel(color.b())
}

pub fn contrast_ratio(a: Color32, b: Color32) -> f32 {
    let a = luminance(a);
    let b = luminance(b);
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// Picks the lighter or darker foreground with the better contrast.
pub fn readable_on(background: Color32) -> Color32 {
    if contrast_ratio(NEAR_WHITE, background) >= contrast_ratio(NEAR_BLACK, background) {
        NEAR_WHITE
    } else {
        NEAR_BLACK
    }
}

/// Chooses a foreground and, if necessary, nudges the solid fill just enough
/// to keep that foreground at 4.6:1. Natural white-on-blue stays white instead
/// of flipping to black for a fraction of a contrast point.
fn readable_fill(raw: Color32) -> (Color32, Color32) {
    let white = contrast_ratio(NEAR_WHITE, raw);
    let black = contrast_ratio(NEAR_BLACK, raw);
    if white >= 4.5 {
        return (raw, NEAR_WHITE);
    }
    if white >= 4.2 && white + 0.35 >= black {
        let fill = ensure_contrast(raw, &[NEAR_WHITE], 4.6, NEAR_BLACK);
        return (fill, NEAR_WHITE);
    }
    if black >= white {
        let fill = ensure_contrast(raw, &[NEAR_BLACK], 4.6, NEAR_WHITE);
        (fill, NEAR_BLACK)
    } else {
        let fill = ensure_contrast(raw, &[NEAR_WHITE], 4.6, NEAR_BLACK);
        (fill, NEAR_WHITE)
    }
}

/// Blends `color` toward `toward` only as far as needed for `min_ratio`
/// against every background in `backgrounds`.
pub fn ensure_contrast(
    color: Color32,
    backgrounds: &[Color32],
    min_ratio: f32,
    toward: Color32,
) -> Color32 {
    let worst = |candidate: Color32| {
        backgrounds
            .iter()
            .map(|background| contrast_ratio(candidate, *background))
            .fold(f32::INFINITY, f32::min)
    };
    if worst(color) >= min_ratio {
        return color;
    }
    let (mut low, mut high) = (0.0_f32, 1.0_f32);
    for _ in 0..24 {
        let mid = (low + high) / 2.0;
        if worst(mix(color, toward, mid)) >= min_ratio {
            high = mid;
        } else {
            low = mid;
        }
    }
    mix(color, toward, high)
}

pub fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let channel = |x: u8, y: u8| -> u8 {
        (f32::from(x) + (f32::from(y) - f32::from(x)) * t)
            .round()
            .clamp(0.0, 255.0) as u8
    };
    Color32::from_rgb(
        channel(a.r(), b.r()),
        channel(a.g(), b.g()),
        channel(a.b(), b.b()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const ACCENTS: [Option<(u8, u8, u8)>; 9] = [
        None,
        Some((0, 120, 215)),   // Windows blue
        Some((255, 204, 2)),   // yellow
        Some((227, 0, 140)),   // magenta
        Some((16, 124, 16)),   // green
        Some((209, 52, 56)),   // red
        Some((142, 142, 147)), // gray
        Some((240, 240, 240)), // near-white
        Some((16, 16, 16)),    // near-black
    ];

    fn assert_palette(palette: &Palette, accent: Option<(u8, u8, u8)>) {
        let main = [palette.bg, palette.surface, palette.faint, palette.selected];
        for surface in main {
            assert!(
                contrast_ratio(palette.ink, surface) >= 7.0,
                "ink on {surface:?} for {accent:?} (dark={})",
                palette.dark
            );
            assert!(
                contrast_ratio(palette.muted, surface) >= 4.5,
                "muted on {surface:?} for {accent:?} (dark={})",
                palette.dark
            );
            assert!(
                contrast_ratio(palette.accent_text, surface) >= 4.5,
                "accent text on {surface:?} for {accent:?} (dark={})",
                palette.dark
            );
            assert!(
                contrast_ratio(palette.accent_edge, surface) >= 3.0,
                "accent edge on {surface:?} for {accent:?} (dark={})",
                palette.dark
            );
            assert!(
                contrast_ratio(palette.control_border, surface) >= 3.0,
                "control border on {surface:?} (dark={})",
                palette.dark
            );
        }
        assert!(
            contrast_ratio(palette.rose, palette.surface) >= 4.5,
            "danger text on surface for {accent:?} (dark={})",
            palette.dark
        );
        for fill in [
            palette.accent_fill,
            palette.accent_hover,
            palette.accent_pressed,
        ] {
            assert!(
                contrast_ratio(palette.on_accent, fill) >= 4.5,
                "on-accent on {fill:?} for {accent:?} (dark={})",
                palette.dark
            );
        }
        for (color, fill, label) in [
            (palette.sage, palette.pale_sage, "success"),
            (palette.amber, palette.pale_amber, "warning"),
            (palette.rose, palette.pale_rose, "error"),
            (palette.blue, palette.pale_blue, "info"),
        ] {
            assert!(
                contrast_ratio(color, fill) >= 4.5,
                "{label} text on pale fill (dark={})",
                palette.dark
            );
            assert!(
                contrast_ratio(palette.ink, fill) >= 4.5,
                "ink on {label} fill (dark={})",
                palette.dark
            );
        }
    }

    #[test]
    fn every_mode_and_accent_meets_contrast_targets() {
        for dark in [false, true] {
            for accent in ACCENTS {
                let palette = palette(dark, accent);
                assert_palette(&palette, accent);
            }
        }
    }

    #[test]
    fn accent_text_is_derived_from_desktop_colors_not_raw_washes() {
        let raw_blue = Color32::from_rgb(0, 120, 215);
        let light = palette(false, Some((0, 120, 215)));
        assert_eq!(
            light.accent, raw_blue,
            "the raw accent is kept for swatches"
        );
        assert_eq!(light.on_accent, Color32::WHITE);
        assert!(contrast_ratio(light.on_accent, light.accent_fill) >= 4.5);
        assert_ne!(light.accent_text, raw_blue);
        assert!(contrast_ratio(light.accent_text, light.selected) >= 4.5);

        let dark = palette(true, Some((255, 204, 2)));
        assert_eq!(dark.accent_fill, Color32::from_rgb(255, 204, 2));
        assert_eq!(dark.on_accent, Color32::BLACK);
        assert!(contrast_ratio(dark.on_accent, dark.accent_fill) >= 4.5);
    }

    #[test]
    fn brand_accent_is_used_when_no_desktop_accent_is_given() {
        let light = palette(false, None);
        assert_eq!(light.accent, Color32::from_rgb(179, 84, 46));
        let dark = palette(true, None);
        assert_eq!(dark.accent, Color32::from_rgb(217, 138, 95));
    }

    #[test]
    fn modes_have_distinct_neutral_surfaces() {
        let light = palette(false, Some((0, 120, 215)));
        let dark = palette(true, Some((0, 120, 215)));
        assert!(luminance(light.bg) > 0.8);
        assert!(luminance(dark.bg) < 0.05);
        assert_eq!(light.bg, palette(false, Some((255, 204, 2))).bg);
        assert_eq!(dark.bg, palette(true, Some((255, 204, 2))).bg);
    }
}
