//! Brand tokens from docs/plan/07-branding.md: forest green and antler gold on
//! warm neutrals, with the status colors of docs/plan/04-ui.md.
//!
//! The workbench layers chrome, canvas and raised surfaces across every palette.

use cpui::{Appearance, Color, Theme, Ui};
use elk_core::config::UiConfig;

use crate::i18n::Lang;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ThemeChoice {
    #[default]
    System,
    Light,
    Dark,
    Ocean,
    Lavender,
    Paper,
    Ink,
    Dusk,
    Frost,
    Graphite,
}

impl ThemeChoice {
    /// The new palettes are appended, never inserted: `next()` still walks
    /// light → dark → ocean, which the theme-cycling shortcut relies on.
    pub const ALL: [Self; 10] = [
        Self::System,
        Self::Light,
        Self::Dark,
        Self::Ocean,
        Self::Lavender,
        Self::Paper,
        Self::Ink,
        Self::Dusk,
        Self::Frost,
        Self::Graphite,
    ];

    pub fn from_config(value: &str) -> Self {
        Self::ALL
            .into_iter()
            .find(|choice| choice.config() == value)
            .unwrap_or(Self::System)
    }

    pub fn config(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Light => "light",
            Self::Dark => "dark",
            Self::Ocean => "ocean",
            Self::Lavender => "lavender",
            Self::Paper => "paper",
            Self::Ink => "ink",
            Self::Dusk => "dusk",
            Self::Frost => "frost",
            Self::Graphite => "graphite",
        }
    }

    pub fn label(self, lang: Lang) -> &'static str {
        match self {
            Self::System => lang.pick("跟随系统", "System"),
            Self::Light => lang.pick("浅色", "Light"),
            Self::Dark => lang.pick("深色", "Dark"),
            Self::Ocean => lang.pick("海洋蓝", "Ocean"),
            Self::Lavender => lang.pick("雾紫", "Lavender"),
            Self::Paper => lang.pick("纸色", "Paper"),
            Self::Ink => lang.pick("墨色", "Ink"),
            Self::Dusk => lang.pick("暮色", "Dusk"),
            Self::Frost => lang.pick("霜白", "Frost"),
            Self::Graphite => lang.pick("石墨", "Graphite"),
        }
    }

    pub fn next(self) -> Self {
        Self::ALL
            .windows(2)
            .find(|pair| pair[0] == self)
            .map_or(Self::System, |pair| pair[1])
    }

    pub fn appearance(self) -> Appearance {
        match self {
            Self::System => Appearance::System,
            Self::Light | Self::Lavender | Self::Paper | Self::Frost => Appearance::Light,
            Self::Dark | Self::Ocean | Self::Ink | Self::Dusk | Self::Graphite => Appearance::Dark,
        }
    }

    pub fn themes(self) -> (Theme, Theme) {
        match self {
            Self::Ocean => (light(), ocean()),
            Self::Lavender => (lavender(), dark()),
            Self::Paper => (paper(), dark()),
            Self::Ink => (light(), ink()),
            Self::Dusk => (light(), dusk()),
            // Frost and Graphite are one design language in two keys: a cool
            // neutral skeleton with a slate-blue accent. They pair with each
            // other so following the system stays coherent.
            Self::Frost | Self::Graphite => (frost(), graphite()),
            _ => (light(), dark()),
        }
    }

    pub fn apply(self, ui: &mut Ui<'_>, config: &UiConfig) {
        let (light, dark) = resolve(self, config);
        ui.set_themes(light, dark);
        ui.set_appearance(self.appearance());
    }
}

/// The two palettes of `choice`, with the accent, text size, corners, density
/// and motion of the “外观” settings.
pub fn resolve(choice: ThemeChoice, config: &UiConfig) -> (Theme, Theme) {
    let (light, dark) = choice.themes();
    (tune(light, config), tune(dark, config))
}

/// The palette as the “外观” settings ask for it.
fn tune(mut theme: Theme, config: &UiConfig) -> Theme {
    if let Some(accent) = Accent::from_config(&config.accent).color(&config.accent_color) {
        theme = theme.with_accent(readable(theme, accent));
    }
    theme = theme.with_text_scale((config.font_scale as f32).clamp(0.8, 1.5));
    theme = corners(theme, config.corner_radius);
    theme = Density::from_config(&config.density).apply(theme);
    if config.reduce_motion {
        theme.motion = 0.0;
    }
    theme
}

/// The radii of [`metrics`], scaled around their default base of 9 px. The
/// settings slider stops at 10 px; a config beyond that is clamped here.
fn corners(mut theme: Theme, radius: f64) -> Theme {
    let radius = (radius as f32).clamp(0.0, 10.0);
    theme.radius_sm = (radius * 7.0 / 9.0).round();
    theme.radius = radius;
    theme.radius_lg = (radius * 13.0 / 9.0).round();
    theme
}

/// The accent, lifted or dropped so that it reads on the palette's background.
fn readable(theme: Theme, accent: Color) -> Color {
    let lightness = luminance(accent);
    if theme.is_dark() && lightness < 0.35 {
        accent.mix(hex(0xFFFFFF), 0.30)
    } else if !theme.is_dark() && lightness > 0.72 {
        accent.mix(hex(0x000000), 0.25)
    } else {
        accent
    }
}

/// How bright a color is, as ITU-R BT.709 luma.
fn luminance(color: Color) -> f32 {
    0.2126 * color.r + 0.7152 * color.g + 0.0722 * color.b
}

/// The accent of the interface: the palette's own, one of the brand colors, or
/// a color of the user's own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Accent {
    /// Every palette keeps its own accent.
    Auto,
    Forest,
    Gold,
    Lake,
    Violet,
    Rose,
    Teal,
    Copper,
    /// `config.accent_color`, whatever it holds.
    Custom,
}

impl Accent {
    pub const ALL: [Self; 9] = [
        Self::Auto,
        Self::Forest,
        Self::Gold,
        Self::Lake,
        Self::Violet,
        Self::Rose,
        Self::Teal,
        Self::Copper,
        Self::Custom,
    ];

    pub fn from_config(value: &str) -> Self {
        Self::ALL
            .into_iter()
            .find(|accent| accent.config() == value)
            .unwrap_or(Self::Auto)
    }

    pub fn config(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Forest => "forest",
            Self::Gold => "gold",
            Self::Lake => "lake",
            Self::Violet => "violet",
            Self::Rose => "rose",
            Self::Teal => "teal",
            Self::Copper => "copper",
            Self::Custom => "custom",
        }
    }

    pub fn label(self, lang: Lang) -> &'static str {
        match self {
            Self::Auto => lang.pick("跟随主题", "Theme default"),
            Self::Forest => lang.pick("深林绿", "Forest green"),
            Self::Gold => lang.pick("鹿角金", "Antler gold"),
            Self::Lake => lang.pick("湖蓝", "Lake blue"),
            Self::Violet => lang.pick("雾紫", "Violet"),
            Self::Rose => lang.pick("玫瑰红", "Rose"),
            Self::Teal => lang.pick("青碧", "Teal"),
            Self::Copper => lang.pick("铜橙", "Copper"),
            Self::Custom => lang.pick("自定义", "Custom"),
        }
    }

    /// The color it stands for, or None while it follows the palette.
    pub fn color(self, custom: &str) -> Option<Color> {
        match self {
            Self::Auto => None,
            Self::Forest => Some(hex(FOREST)),
            Self::Gold => Some(hex(GOLD)),
            Self::Lake => Some(hex(0x2A6BC0)),
            Self::Violet => Some(hex(0x75469A)),
            Self::Rose => Some(hex(0xC2415A)),
            Self::Teal => Some(hex(0x0F766E)),
            Self::Copper => Some(hex(0xB45F2C)),
            Self::Custom => Some(parse_hex(custom).unwrap_or(hex(FOREST))),
        }
    }
}

/// How much fits on the screen: the height of controls and rows and the gaps.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Density {
    Compact,
    #[default]
    Default,
    Spacious,
}

impl Density {
    pub const ALL: [Self; 3] = [Self::Compact, Self::Default, Self::Spacious];

    pub fn from_config(value: &str) -> Self {
        match value {
            "compact" => Self::Compact,
            "spacious" => Self::Spacious,
            _ => Self::Default,
        }
    }

    pub fn config(self) -> &'static str {
        match self {
            Self::Compact => "compact",
            Self::Default => "default",
            Self::Spacious => "spacious",
        }
    }

    pub fn label(self, lang: Lang) -> &'static str {
        match self {
            Self::Compact => lang.pick("紧凑", "Compact"),
            Self::Default => lang.pick("标准", "Standard"),
            Self::Spacious => lang.pick("宽松", "Roomy"),
        }
    }

    fn apply(self, theme: Theme) -> Theme {
        match self {
            Self::Compact => theme.compact(),
            Self::Default => theme,
            Self::Spacious => Theme {
                control_height_sm: (theme.control_height_sm * 1.125).round(),
                control_height: (theme.control_height * 1.125).round(),
                control_height_lg: (theme.control_height_lg * 1.125).round(),
                row_height: (theme.row_height * 1.125).round(),
                spacing: (theme.spacing * 1.25).round(),
                ..theme
            },
        }
    }
}

/// A color as `#RRGGBB`, the way `config.toml` keeps it.
pub fn hex_string(color: Color) -> String {
    let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u32;
    format!(
        "#{:02X}{:02X}{:02X}",
        byte(color.r),
        byte(color.g),
        byte(color.b)
    )
}

/// The color `value` stands for, `#RRGGBB` with or without the `#`.
pub fn parse_hex(value: &str) -> Option<Color> {
    let digits = value.trim().trim_start_matches('#');
    let rgb = u32::from_str_radix(digits, 16).ok()?;
    (digits.len() == 6).then(|| hex(rgb))
}

/// Deep forest green: the primary color.
pub const FOREST: u32 = 0x1F5F4A;
/// Antler gold: the accent for highlights, never for status.
pub const GOLD: u32 = 0xD9A441;

pub const fn hex(rgb: u32) -> Color {
    Color::hex(rgb)
}

fn metrics(mut theme: Theme) -> Theme {
    theme.radius_sm = 7.0;
    theme.radius = 9.0;
    theme.radius_lg = 13.0;
    theme.control_height_sm = 24.0;
    theme.control_height = 28.0;
    theme.control_height_lg = 34.0;
    theme.row_height = 26.0;
    theme.spacing = 6.0;
    theme
}

/// The light theme: white, softened so that the canvas never glares.
pub fn light() -> Theme {
    metrics(Theme {
        background: hex(0xFAFAF7),
        foreground: hex(0x18251F),
        surface: hex(0xFEFDFB),
        muted: hex(0xECEFE7),
        muted_foreground: hex(0x55645B),
        border: hex(0xE2E6DC),
        border_strong: hex(0xBEC7B9),
        secondary: hex(0xE9EDE4),
        secondary_foreground: hex(0x18251F),
        danger: hex(0xC93A2E),
        danger_hover: hex(0xB22F25),
        danger_active: hex(0x9A261D),
        danger_foreground: hex(0xFFFFFF),
        success: hex(0x2A8A5B),
        success_foreground: hex(0xFFFFFF),
        warning: hex(0xC77D0A),
        warning_foreground: hex(0xFFFFFF),
        shadow: hex(0x18251F).alpha(0.07),
        scrim: hex(0x1C1F1E).alpha(0.36),
        tooltip: hex(0x1C1F1E),
        tooltip_foreground: hex(0xF5F3EE),
        ..Theme::light().with_accent(hex(FOREST))
    })
}

/// The dark theme.
pub fn dark() -> Theme {
    metrics(Theme {
        background: hex(0x141A17),
        foreground: hex(0xE8EFE9),
        surface: hex(0x1C2520),
        muted: hex(0x26332C),
        muted_foreground: hex(0xA2B4A8),
        border: hex(0x303E36),
        border_strong: hex(0x48594F),
        secondary: hex(0x2A3830),
        secondary_foreground: hex(0xE8EFE9),
        danger: hex(0xE5584C),
        danger_hover: hex(0xEC6B60),
        danger_active: hex(0xD9443A),
        danger_foreground: hex(0x1A0B09),
        success: hex(0x3FB37C),
        success_foreground: hex(0x06211A),
        warning: hex(0xE0A030),
        warning_foreground: hex(0x2A1B03),
        shadow: hex(0x000000).alpha(0.30),
        scrim: hex(0x000000).alpha(0.55),
        tooltip: hex(0x2B312F),
        tooltip_foreground: hex(0xECEAE4),
        ..Theme::dark().with_accent(hex(0x6AC7A3))
    })
}

fn ocean() -> Theme {
    let foreground = hex(0xE3EDF8);
    let secondary = hex(0x25384C);
    Theme {
        background: hex(0x101B2A),
        surface: hex(0x192638),
        foreground,
        muted: hex(0x203045),
        muted_foreground: hex(0xA0B3C8),
        border: hex(0x2B3F56),
        border_strong: hex(0x445B74),
        secondary,
        secondary_foreground: foreground,
        tooltip: secondary,
        tooltip_foreground: foreground,
        ..dark().with_accent(hex(0x68BFD5))
    }
}

/// The layered colors of one kind of diff change, the way winc builds its
/// `DiffShade`: one base color mixed over the card at fixed ratios, so the
/// whole-line fill, the deeper fill of the changed characters, the
/// connector band's hairlines and the gutter change mark stay
/// distinguishable in every palette.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DiffShade {
    /// Fill of the changed line.
    pub line: Color,
    /// Fill of the characters that actually changed, one layer deeper.
    pub word: Color,
    /// Hairlines: the connector band's edges and insertion lines.
    pub edge: Color,
    /// The change mark in the line-number gutter.
    pub mark: Color,
}

/// Builds the shades of one change color: `base` mixed over the card at the
/// ratios winc calibrated (dark themes mix slightly heavier on the line, light
/// themes heavier on the word layer, so both read alike).
pub fn diff_shade(theme: &Theme, base: Color) -> DiffShade {
    let card = theme.surface;
    let t = if theme.is_dark() {
        [0.21, 0.36, 0.46, 0.75]
    } else {
        [0.16, 0.40, 0.48, 0.62]
    };
    DiffShade {
        line: card.mix(base, t[0]),
        word: card.mix(base, t[1]),
        edge: card.mix(base, t[2]),
        mark: card.mix(base, t[3]),
    }
}

/// The shades of a changed region: green for lines only one side has, the
/// neutral gray winc uses for deletes, and blue when both sides have lines.
pub fn diff_added(theme: &Theme) -> DiffShade {
    diff_shade(theme, theme.success)
}

/// Deletes read as neutral gray rather than red: the line is gone, not wrong.
pub fn diff_deleted(theme: &Theme) -> DiffShade {
    diff_shade(
        theme,
        if theme.is_dark() {
            hex(0x9DA1A8)
        } else {
            hex(0x70737D)
        },
    )
}

/// A modification keeps both sides, so it takes the cool "both changed" blue.
pub fn diff_modified(theme: &Theme) -> DiffShade {
    diff_shade(theme, info(theme))
}

/// A quiet layer for persistent navigation, distinct from the page canvas.
pub fn chrome(theme: &Theme) -> Color {
    theme
        .background
        .mix(theme.secondary, if theme.is_dark() { 0.12 } else { 0.45 })
}

/// Warm paper and ink, with a deep blue accent.
fn paper() -> Theme {
    let foreground = hex(0x1C1916);
    Theme {
        background: hex(0xF6F1E8),
        surface: hex(0xFCF9F4),
        foreground,
        muted: hex(0xEBE4D6),
        muted_foreground: hex(0x6A6156),
        border: hex(0xE0D7C8),
        border_strong: hex(0xC9BDAA),
        secondary: hex(0xE8E0D0),
        secondary_foreground: foreground,
        tooltip: hex(0x2A241C),
        tooltip_foreground: hex(0xF8F3EA),
        shadow: hex(0x1C1916).alpha(0.08),
        ..light().with_accent(hex(0x1E4E78))
    }
}

/// Near-black ink with ivory text and a coral accent.
fn ink() -> Theme {
    let foreground = hex(0xF3ECE3);
    let secondary = hex(0x26231E);
    Theme {
        background: hex(0x12110E),
        surface: hex(0x1C1A16),
        foreground,
        muted: hex(0x2A2722),
        muted_foreground: hex(0xB4A89A),
        border: hex(0x34302A),
        border_strong: hex(0x524C43),
        secondary,
        secondary_foreground: foreground,
        tooltip: hex(0x2C2823),
        tooltip_foreground: foreground,
        ..dark().with_accent(hex(0xE08A6A))
    }
}

/// Cool night blue with a pale periwinkle accent.
fn dusk() -> Theme {
    let foreground = hex(0xE8EAF3);
    let secondary = hex(0x1E2533);
    Theme {
        background: hex(0x10141C),
        surface: hex(0x181E2A),
        foreground,
        muted: hex(0x222938),
        muted_foreground: hex(0xA8B1C4),
        border: hex(0x2C3548),
        border_strong: hex(0x46516A),
        secondary,
        secondary_foreground: foreground,
        tooltip: secondary,
        tooltip_foreground: foreground,
        ..dark().with_accent(hex(0xA9B8FF))
    }
}

/// Frost — a light palette of cool neutrals with a steel-blue accent.
///
/// Simple on the surface, considered underneath: the greys carry a faint
/// blue cast, the surfaces step up in three quiet levels, and the accent is
/// muted enough to read as structure rather than decoration.
fn frost() -> Theme {
    let foreground = hex(0x1B2733);
    let secondary = hex(0xE5ECF2);
    Theme {
        background: hex(0xF4F7FA),
        surface: hex(0xFFFFFF),
        foreground,
        muted: hex(0xEAF0F5),
        muted_foreground: hex(0x5C6E7E),
        border: hex(0xDCE5ED),
        border_strong: hex(0xB8C8D5),
        secondary,
        secondary_foreground: foreground,
        tooltip: hex(0x1B2733),
        tooltip_foreground: hex(0xF4F7FA),
        shadow: hex(0x1B2733).alpha(0.08),
        scrim: hex(0x101820).alpha(0.34),
        ..light().with_accent(hex(0x3B6EA5))
    }
}

/// Graphite — a dark palette of neutral charcoals with a soft steel-blue accent.
///
/// The companion to Frost: same cool skeleton and accent family, flipped into
/// a key that stays easy on the eyes without losing the layered surfaces.
fn graphite() -> Theme {
    let foreground = hex(0xE7EEF4);
    let secondary = hex(0x2A343E);
    Theme {
        background: hex(0x161C22),
        surface: hex(0x1E262E),
        foreground,
        muted: hex(0x253039),
        muted_foreground: hex(0x9FB0BE),
        border: hex(0x313D48),
        border_strong: hex(0x4A5B69),
        secondary,
        secondary_foreground: foreground,
        tooltip: secondary,
        tooltip_foreground: foreground,
        shadow: hex(0x000000).alpha(0.32),
        scrim: hex(0x000000).alpha(0.55),
        ..dark().with_accent(hex(0x7FB0D9))
    }
}

fn lavender() -> Theme {
    let foreground = hex(0x2D2437);
    Theme {
        background: hex(0xF0EBF6),
        surface: hex(0xFCF9FE),
        foreground,
        muted: hex(0xEBE4F2),
        muted_foreground: hex(0x685971),
        border: hex(0xDFD4E9),
        border_strong: hex(0xC7B7D5),
        secondary: hex(0xE7DDEF),
        secondary_foreground: foreground,
        tooltip: foreground,
        tooltip_foreground: hex(0xF7F2FA),
        ..light().with_accent(hex(0x75469A))
    }
}

/// Antler gold as text or an icon on the theme's background: pinned
/// repositories and other highlights.
pub fn gold_text(theme: &Theme) -> Color {
    if theme.is_dark() {
        hex(GOLD)
    } else {
        hex(0x8F6512)
    }
}

/// Remote and in-progress blue: a status color that is not the brand green.
pub fn info(theme: &Theme) -> Color {
    if theme.is_dark() {
        hex(0x5B9BF0)
    } else {
        hex(0x2A6BC0)
    }
}

/// The tint behind a status color: the color at a low strength over the surface.
pub fn tint(theme: &Theme, color: Color) -> Color {
    theme.surface.mix(color.alpha(1.0), 0.14).alpha(1.0)
}

/// The fill of the row chosen in a navigation list: the accent washed towards
/// the surface, clear of the list's own background in light and dark alike.
pub fn selected_fill(theme: &Theme) -> Color {
    theme
        .accent
        .mix(theme.surface, if theme.is_dark() { 0.72 } else { 0.66 })
}

/// Text and icons on [`selected_fill`].
pub fn on_selected(theme: &Theme) -> Color {
    theme
        .accent
        .mix(theme.foreground, if theme.is_dark() { 0.45 } else { 0.55 })
}

/// A status color as text or an icon on its own [`tint`], pulled towards the
/// text color far enough to stay readable.
pub fn on_tint(theme: &Theme, color: Color) -> Color {
    let pull = if theme.is_dark() { 0.12 } else { 0.36 };
    color.mix(theme.foreground, pull)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_palettes_round_trip_and_keep_their_appearance() {
        assert_eq!(ThemeChoice::from_config("paper"), ThemeChoice::Paper);
        assert_eq!(ThemeChoice::Paper.appearance(), Appearance::Light);
        assert_eq!(ThemeChoice::Ink.appearance(), Appearance::Dark);
        assert_eq!(ThemeChoice::Dusk.appearance(), Appearance::Dark);
        assert!(ThemeChoice::Paper.themes().0.background != light().background);
        assert!(ThemeChoice::Ink.themes().1.is_dark());
        assert!(ThemeChoice::Dusk.themes().1.is_dark());
    }

    #[test]
    fn frost_and_graphite_round_trip_and_form_a_pair() {
        assert_eq!(ThemeChoice::from_config("frost"), ThemeChoice::Frost);
        assert_eq!(ThemeChoice::from_config("graphite"), ThemeChoice::Graphite);
        assert_eq!(ThemeChoice::Frost.appearance(), Appearance::Light);
        assert_eq!(ThemeChoice::Graphite.appearance(), Appearance::Dark);
        assert_eq!(ThemeChoice::Frost.label(Lang::En), "Frost");
        assert_eq!(ThemeChoice::Graphite.label(Lang::Zh), "石墨");

        // Selecting either key yields the same two palettes, so following the
        // system never breaks the pairing.
        assert_eq!(ThemeChoice::Frost.themes(), ThemeChoice::Graphite.themes());
        let (frost, graphite) = ThemeChoice::Frost.themes();
        assert!(!frost.is_dark());
        assert!(graphite.is_dark());
    }

    #[test]
    fn the_new_palettes_have_layered_surfaces_and_readable_text() {
        let (frost, graphite) = ThemeChoice::Frost.themes();

        // Surfaces step up from the canvas in both keys; text stays legible.
        assert!(luminance(frost.surface) > luminance(frost.background));
        assert!(luminance(frost.background) > luminance(frost.foreground));
        assert!(luminance(graphite.surface) > luminance(graphite.background));
        assert!(luminance(graphite.foreground) > luminance(graphite.background));

        // The cool skeleton: backgrounds lean blue (B > R), unlike the warm
        // forest/paper palettes.
        assert!(frost.background.b > frost.background.r);
        assert!(graphite.background.b > graphite.background.r);

        // Accents sit in the same steel-blue family across the pair.
        assert!(frost.accent.b > frost.accent.r);
        assert!(graphite.accent.b > graphite.accent.r);
        assert!(luminance(graphite.accent) > luminance(frost.accent));
    }

    #[test]
    fn appended_themes_do_not_disturb_the_cycling_shortcut() {
        // mod-shift-t relies on these exact successors; new palettes must be
        // appended, never inserted, to keep the cycle stable.
        assert_eq!(ThemeChoice::Light.next(), ThemeChoice::Dark);
        assert_eq!(ThemeChoice::Dark.next(), ThemeChoice::Ocean);
        assert_eq!(ThemeChoice::Dusk.next(), ThemeChoice::Frost);
        assert_eq!(ThemeChoice::Frost.next(), ThemeChoice::Graphite);
        assert_eq!(ThemeChoice::Graphite.next(), ThemeChoice::System);
        assert_eq!(ThemeChoice::ALL.len(), 10);
    }

    #[test]
    fn light_is_white_without_being_pure_white() {
        let background = light().background;
        assert!(luminance(background) > 0.95, "{background:?} is not white");
        assert_ne!(background, hex(0xFFFFFF));
        assert!(luminance(light().surface) >= luminance(background));
    }

    #[test]
    fn appearance_settings_tune_the_palette() {
        let config = UiConfig {
            accent: "rose".to_owned(),
            font_scale: 1.2,
            corner_radius: 0.0,
            density: "compact".to_owned(),
            reduce_motion: true,
            ..UiConfig::default()
        };
        let (light_theme, dark_theme) = resolve(ThemeChoice::Ink, &config);

        assert_eq!(light_theme.accent, hex(0xC2415A));
        assert!(
            luminance(dark_theme.accent) > 0.35,
            "readable on the dark ink"
        );
        assert!(light_theme.font_size > light().font_size);
        assert_eq!(
            (
                light_theme.radius_sm,
                light_theme.radius,
                light_theme.radius_lg
            ),
            (0.0, 0.0, 0.0)
        );
        assert!(light_theme.control_height < light().control_height);
        assert_eq!(light_theme.motion, 0.0);
    }

    #[test]
    fn the_default_settings_keep_the_palette_as_it_is() {
        let (light_theme, dark_theme) = resolve(ThemeChoice::Light, &UiConfig::default());
        assert_eq!(light_theme, light());
        assert_eq!(dark_theme, dark());
    }

    #[test]
    fn custom_accents_round_trip_through_hex() {
        assert_eq!(Accent::from_config("teal"), Accent::Teal);
        assert_eq!(Accent::Teal.config(), "teal");
        assert_eq!(Accent::from_config("nope"), Accent::Auto);
        assert_eq!(Accent::Auto.color("#123456"), None);
        let custom = "#2A6BC0";
        assert_eq!(
            Accent::Custom.color(custom),
            Some(parse_hex(custom).unwrap())
        );
        let color = parse_hex("#c2415a").unwrap();
        assert_eq!(parse_hex(&hex_string(color)), Some(color));
        assert_eq!(parse_hex("blue"), None);
    }
}
