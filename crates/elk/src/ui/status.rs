//! Thin status line: counts, refresh time, git version, settings and shortcuts.

use cpui::{IconName, Style, Ui};

use super::metrics;
use super::parts::{Spacing, pane_fill};
use crate::data::{self, Data};
use crate::i18n::Lang;
use crate::shortcuts::Command;
use crate::theme;

pub(super) fn status_bar(ui: &mut Ui<'_>, data: &Data, spacing: Spacing, opacity: f32, lang: Lang) {
    let t = ui.theme();
    let c = data.counts();
    let row_height = metrics::ROW_STATUS * t.text_scale;
    let fill = pane_fill(theme::chrome(&t), opacity);
    // One fill for the whole bar: layering another background inside would
    // make the sections differ in opacity and square off the corners.
    ui.container(
        Style::column()
            .w_fill()
            .h(row_height)
            .min_h(row_height)
            .bg(fill)
            .rounded(t.radius_lg)
            .overflow_hidden(),
    )
    .children(|ui| {
        ui.row()
            .w_fill()
            .h(row_height)
            .px(spacing.inset)
            .gap(metrics::GAP_ROW)
            .items_center()
            .children(|ui| {
                ui.icon(IconName::Folders)
                    .size(metrics::ICON_SM)
                    .text_color(t.muted_foreground);
                ui.text(lang.text(
                    format_args!("{} 个仓库 · {} 个工作区", c.repos, c.workspaces),
                    format_args!("{} repositories · {} workspaces", c.repos, c.workspaces),
                ))
                .text_sm()
                .muted();
                if ui.available_width() > 720.0 {
                    if let Some(at) = data.last_refresh {
                        ui.text("·").muted();
                        ui.text(lang.text(
                            format_args!("上次刷新 {}", data::when(at, lang)),
                            format_args!("Refreshed {}", data::when(at, lang)),
                        ))
                        .text_sm()
                        .muted();
                    }
                    if let Some(fetched) = data
                        .snapshots
                        .values()
                        .filter_map(|snapshot| snapshot.last_fetched)
                        .max()
                    {
                        ui.text("·").muted();
                        ui.text(lang.text(
                            format_args!("上次获取 {}", data::when(fetched, lang)),
                            format_args!("Fetched {}", data::when(fetched, lang)),
                        ))
                        .text_sm()
                        .muted();
                    }
                    if !data.git_version.is_empty() {
                        ui.text("·").muted();
                        ui.text(data.git_version.as_str()).text_sm().mono().muted();
                    }
                }
                ui.spacer();
                ui.vertical_separator();
                // The label is the accessible name. Tooltip first, then the action,
                // so the button keeps ⌘, / Ctrl+, on the tooltip.
                let settings = lang.pick("设置", "Settings");
                ui.button(settings)
                    .icon(IconName::Gear)
                    .icon_only()
                    .small()
                    .ghost()
                    .tooltip(settings)
                    .action(Command::Settings);
                let shortcuts = lang.pick("快捷键", "Shortcuts");
                ui.button(shortcuts)
                    .icon(IconName::Keyboard)
                    .icon_only()
                    .small()
                    .ghost()
                    .tooltip(shortcuts)
                    .action(Command::Shortcuts);
            });
    });
}
