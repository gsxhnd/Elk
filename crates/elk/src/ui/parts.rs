//! Small pieces shared by the pages: chips, dots and stat cards.

use std::fmt::Display;
use std::hash::Hash;

use super::metrics;
use cpui::{Color, IconName, LineCap, LineJoin, Motion, Path, Rect, StrokeStyle, Style, Theme, Ui};

use crate::theme;

pub const CHIP_HEIGHT: f32 = metrics::CHIP_H;

/// Spacing between blocks and at the page edges, derived from `block_gap`.
#[derive(Clone, Copy)]
pub struct Spacing {
    /// Gap between stacked blocks and cards.
    pub gap: f32,
    /// Inset from the page edges; keeps a little more air than `gap`.
    pub inset: f32,
}

impl Spacing {
    pub fn new(block_gap: f64) -> Self {
        let gap = (block_gap as f32).clamp(0.0, 32.0);
        Self {
            gap,
            inset: gap + 4.0,
        }
    }
}

/// Applies pane opacity only where the window has a native backdrop.
/// Other platforms keep the window opaque, so fading the fill would expose
/// an unrelated color behind it rather than the desktop.
pub fn pane_fill(color: Color, opacity: f32) -> Color {
    if cfg!(target_os = "macos") {
        color.alpha(opacity.clamp(0.0, 1.0))
    } else {
        color
    }
}

/// The sidebar as a floating island: a card with all four corners rounded.
/// The shell keeps a gap around it, so the macOS traffic lights still sit on
/// the pane. No outer shadow: the pane's clip would square it off behind the
/// rounded corners.
pub fn island(theme: &Theme, opacity: f32) -> Style {
    Style::column()
        .bg(pane_fill(theme.surface, opacity))
        .border(1.0, theme.border.alpha(0.72))
        .rounded(theme.radius_lg)
        .overflow_hidden()
}

/// The main column as a pane rounded on all four corners, like the sidebar
/// and the status bar.
pub fn canvas(theme: &Theme) -> Style {
    Style::column()
        .bg(theme.background)
        .border(1.0, theme.border.alpha(0.55))
        .rounded(theme.radius_lg)
        .overflow_hidden()
}

/// Ease a pane between its hidden and visible sizes without delaying input.
pub fn pane_progress(ui: &mut Ui<'_>, key: &'static str, open: bool) -> f32 {
    ui.animate_with(key, f32::from(open), Motion::new(0.18))
}

/// Eases 0 → 1 the first time `key` is drawn, then holds at 1.
///
/// CPUI starts a brand-new animation *at* its target, so the first frame is
/// drawn at 0 and a repaint is requested for the frame that eases it to 1.
/// With motion off (screenshots, "减少动画") it returns 1 at once, so nothing
/// ever flashes or stays hidden.
pub fn entrance(ui: &mut Ui<'_>, key: impl Hash + Clone, motion: Motion) -> f32 {
    if ui.theme().motion <= 0.0 {
        return 1.0;
    }
    let started = ui.local_mut(
        ("entrance", key.clone()),
        || false,
        |seen| {
            let was = *seen;
            *seen = true;
            was
        },
    );
    if !started {
        ui.request_repaint();
    }
    ui.animate_with(("entrance", key), f32::from(started), motion)
}

/// Maps a 0–1 reveal into staggered windows: item `index` of `count` starts
/// after `gap * index` of the reveal and finishes with the remaining span.
pub fn stagger(reveal: f32, index: usize, count: usize, gap: f32) -> f32 {
    let span = (1.0 - gap * count.saturating_sub(1) as f32).max(0.01);
    ((reveal - index as f32 * gap) / span).clamp(0.0, 1.0)
}

pub fn panel(theme: &Theme) -> Style {
    Style::column()
        .bg(theme.surface)
        .border(1.0, theme.border)
        .rounded(theme.radius_lg)
}

/// Whether `query` is empty or appears in one of `words`, ignoring case.
pub fn matches_query(query: &str, words: &[&str]) -> bool {
    let needle = query.trim().to_lowercase();
    needle.is_empty()
        || words
            .iter()
            .any(|word| word.to_lowercase().contains(&needle))
}

/// A muted group title in the settings window, such as “语言”.
pub fn settings_heading(ui: &mut Ui<'_>, title: &str) {
    ui.row().w_fill().pt(14.0).pb(2.0).children(|ui| {
        ui.text(title).text_sm().muted().font_medium();
    });
}

/// One settings row: the name and its explanation on the left, the control on the right.
pub fn settings_row(ui: &mut Ui<'_>, label: &str, hint: &str, control: impl FnOnce(&mut Ui<'_>)) {
    ui.column().w_fill().children(|ui| {
        ui.row()
            .w_fill()
            .py(12.0)
            .gap(20.0)
            .items_center()
            .children(|ui| {
                ui.column().fill().min_w(0.0).gap(3.0).children(|ui| {
                    ui.text(label).font_medium();
                    if !hint.is_empty() {
                        ui.text(hint).text_sm().muted();
                    }
                });
                ui.row()
                    .gap(metrics::GAP_BLOCK)
                    .items_center()
                    .children(control);
            });
        ui.separator();
    });
}

pub fn wordmark(ui: &mut Ui<'_>, caption: &str) {
    let t = ui.theme();
    ui.row().gap(7.0).items_center().children(|ui| {
        ui.column()
            .size(30.0, 30.0)
            .scale(30.0 / 36.0)
            .children(|ui| {
                ui.canvas(36.0, 36.0).paint(|p| {
                    p.rounded(
                        Rect::new(0.0, 0.0, 36.0, 36.0),
                        10.0,
                        theme::tint(&t, t.accent),
                    );
                    // The fork and commit nodes from assets/icons/elk.svg, fitted to the navigation mark.
                    let mut antler = Path::new();
                    antler
                        .move_to(10.0, 29.0)
                        .cubic_to(10.0, 24.0, 12.0, 21.0, 15.0, 18.0);
                    antler
                        .cubic_to(19.0, 15.0, 22.0, 13.0, 24.0, 10.0)
                        .line_to(24.0, 5.0);
                    antler
                        .move_to(15.0, 18.0)
                        .cubic_to(13.0, 14.0, 12.0, 11.0, 12.0, 9.0);
                    antler.move_to(24.0, 10.0).line_to(30.0, 7.5);
                    let stroke = StrokeStyle::new(2.0)
                        .cap(LineCap::Round)
                        .join(LineJoin::Round);
                    p.stroke_path(&antler, stroke, t.accent);
                    let gold = theme::gold_text(&t);
                    p.rounded(Rect::new(13.2, 16.2, 3.6, 3.6), 1.8, gold);
                    p.rounded(Rect::new(22.3, 8.3, 3.4, 3.4), 1.7, gold);
                })
            });
        ui.column().gap(1.0).children(|ui| {
            ui.text("Elk")
                .font_bold()
                .text_size(metrics::TEXT_WORDMARK)
                .line_height(metrics::LINE_WORDMARK);
            ui.text(caption).text_sm().muted();
        });
    });
}

/// The icon and title at the top of a panel; chips and buttons follow after a
/// spacer at the call site. Every panel header draws the same tile and weight.
pub fn panel_title(ui: &mut Ui<'_>, icon: IconName, title: &str) {
    let t = ui.theme();
    icon_tile(ui, icon, t.accent, metrics::TILE);
    ui.text(title).font_semibold();
}

/// The background of a selectable list row: the selection tint when selected,
/// transparent otherwise — hover draws its own layer on top.
pub fn row_fill(theme: &Theme, selected: bool) -> Color {
    if selected {
        theme::tint(theme, theme.accent)
    } else {
        theme.muted.alpha(0.0)
    }
}

/// A short label in a pill tinted with `color`.
pub fn chip(ui: &mut Ui<'_>, text: impl Display, color: Color) {
    let t = ui.theme();
    ui.row()
        .h(CHIP_HEIGHT * t.text_scale)
        .px(metrics::INSET_TIGHT_X)
        .items_center()
        .rounded_full()
        .bg(theme::tint(&t, color))
        .children(|ui| {
            ui.text(text)
                .text_sm()
                .font_medium()
                .text_color(theme::on_tint(&t, color));
        });
}

/// A status dot.
pub fn dot(ui: &mut Ui<'_>, color: Color) {
    ui.row()
        .size(metrics::DOT, metrics::DOT)
        .rounded_full()
        .bg(color)
        .children(|_| {});
}

/// A square icon on a tint of `color`.
pub fn icon_tile(ui: &mut Ui<'_>, icon: IconName, color: Color, side: f32) {
    let t = ui.theme();
    ui.row()
        .size(side, side)
        .rounded(side * 0.28)
        .bg(theme::tint(&t, color))
        .items_center()
        .justify_center()
        .children(|ui| {
            ui.icon(icon)
                .size(side * 0.5)
                .text_color(theme::on_tint(&t, color));
        });
}

/// One figure in the dashboard summary: a colored mark, the count, and a hint.
pub fn stat_card(
    ui: &mut Ui<'_>,
    icon: IconName,
    value: impl Display,
    label: &str,
    hint: impl Display,
    color: Color,
) {
    ui.column().w_fill().min_w(0.0).gap(1.0).children(|ui| {
        ui.row().gap(5.0).items_center().children(|ui| {
            ui.icon(icon).size(metrics::ICON_SM).text_color(color);
            ui.text(label).text_sm().font_medium().truncate();
        });
        ui.text(value)
            .font_bold()
            .text_size(metrics::TEXT_STAT)
            .line_height(metrics::LINE_STAT)
            .tabular_nums(true);
        ui.text(hint).text_sm().muted().truncate();
    });
}

/// A file path: the directory muted, the file name in full.
pub fn file_label(ui: &mut Ui<'_>, dir: &str, name: &str) {
    ui.row()
        .w_fill()
        .min_w(0.0)
        .overflow_hidden()
        .items_center()
        .children(|ui| {
            if !dir.is_empty() {
                ui.text(dir).text_sm().mono().muted();
            }
            ui.text(name).text_sm().mono().font_medium();
        });
}

/// Colors keyed to people for avatars: hues apart on the wheel so a list of
/// authors stays scannable (winc's badge palette idea).
const AVATAR_COLORS: [Color; 8] = [
    Color::hex(0xE9736B),
    Color::hex(0xE39B4B),
    Color::hex(0xC7B33F),
    Color::hex(0x6FB865),
    Color::hex(0x4FB6A8),
    Color::hex(0x5897D8),
    Color::hex(0x8E7BD8),
    Color::hex(0xD16BA6),
];

/// A round avatar with the first letter of `name` on a color keyed to the
/// name, so one person keeps one color everywhere.
pub fn avatar(ui: &mut Ui<'_>, name: &str, size: f32) {
    let t = ui.theme();
    let letter = name
        .trim()
        .chars()
        .next()
        .unwrap_or('?')
        .to_uppercase()
        .next()
        .unwrap_or('?');
    let hash = name.bytes().fold(0_u32, |acc, byte| {
        acc.wrapping_mul(31).wrapping_add(u32::from(byte))
    });
    let base = AVATAR_COLORS[(hash % AVATAR_COLORS.len() as u32) as usize];
    ui.row()
        .size(size, size)
        .rounded_full()
        .bg(theme::tint(&t, base))
        .center()
        .children(|ui| {
            ui.text(letter)
                .text_sm()
                .font_bold()
                .text_color(theme::on_tint(&t, base));
        });
}

/// The little stacked bar beside a file's stats in a change tree: one segment
/// per roughly the square root of the changed lines (1–6), green where the
/// file gained and the danger color where it lost.
pub fn change_bar(ui: &mut Ui<'_>, additions: usize, deletions: usize) {
    let t = ui.theme();
    let total = additions + deletions;
    if total == 0 {
        return;
    }
    let cells = ((total as f32).sqrt().round() as usize).clamp(1, 6);
    let green = (cells * additions + total / 2) / total;
    ui.row().gap(1.5).children(|ui| {
        for cell in 0..cells {
            let color = if cell < green { t.success } else { t.danger };
            ui.row()
                .size(4.0, 10.0)
                .rounded(1.0)
                .bg(color.alpha(0.8))
                .children(|_| {});
        }
    });
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use cpui::{App, Context, Motion, Offscreen, Ui};

    use super::{entrance, stagger};

    struct Probe {
        shown: Vec<f32>,
    }

    impl App for Probe {
        fn ui(&mut self, ui: &mut Ui<'_>) {
            let value = entrance(ui, "probe", Motion::new(0.1));
            self.shown.push(value);
        }
    }

    fn frames(motion: f32, count: usize) -> Vec<f32> {
        let mut theme = crate::theme::light();
        theme.motion = motion;
        let mut ctx = Context::new(theme);
        let mut target = Offscreen::new(120.0, 40.0, 1.0).unwrap();
        let mut app = Probe { shown: Vec::new() };
        let start = Instant::now();
        for frame in 0..count {
            ctx.input.time = Some(start + Duration::from_millis((frame * 20) as u64));
            ctx.frame(&mut target, &mut app);
        }
        app.shown
    }

    #[test]
    fn entrance_starts_hidden_then_eases_to_full() {
        let shown = frames(0.1, 12);
        assert_eq!(shown.first(), Some(&0.0), "first frame is hidden");
        assert!(shown.last().unwrap() > &0.99, "settles at full opacity");
        assert!(
            shown.windows(2).any(|pair| pair[0] > 0.0 && pair[0] < 1.0),
            "passes through intermediate values"
        );
    }

    #[test]
    fn entrance_is_instant_with_motion_off() {
        let shown = frames(0.0, 3);
        assert!(
            shown.iter().all(|&v| v == 1.0),
            "no entrance when motion off"
        );
    }

    #[test]
    fn stagger_spreads_siblings_across_the_reveal() {
        let (first, last) = (stagger(0.5, 0, 4, 0.14), stagger(0.5, 3, 4, 0.14));
        assert!(first > last, "earlier cards lead later ones");
        assert!((stagger(1.0, 0, 4, 0.14) - 1.0).abs() < f32::EPSILON);
        assert!(stagger(0.0, 3, 4, 0.14) >= 0.0);
    }
}
