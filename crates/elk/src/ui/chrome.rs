//! Shared window chrome for the workbench and settings.

use cpui::{IconName, Options, Ui};

use crate::i18n::Lang;

pub fn strip_height(ui: &Ui<'_>) -> f32 {
    36.0_f32
        .max(ui.theme().control_height_sm + 8.0)
        .max(ui.title_bar_insets().height)
}

pub fn options(title: &str) -> Options {
    let native_buttons = cfg!(target_os = "macos");
    Options::new(title)
        .decorations(native_buttons)
        .integrated_title_bar(native_buttons)
}

pub fn controls(ui: &mut Ui<'_>, lang: Lang) {
    if cfg!(target_os = "macos") {
        return;
    }
    let minimize = lang.pick("最小化窗口", "Minimize window");
    let maximized = ui.window_maximized();
    let (icon, maximize) = if maximized {
        (
            IconName::WindowRestore,
            lang.pick("还原窗口", "Restore window"),
        )
    } else {
        (
            IconName::WindowMaximize,
            lang.pick("最大化窗口", "Maximize window"),
        )
    };
    let close = lang.pick("关闭窗口", "Close window");

    if ui
        .button(minimize)
        .icon(IconName::Minus)
        .small()
        .icon_only()
        .ghost()
        .tooltip(minimize)
        .clicked()
    {
        ui.minimize_window();
    }
    if ui
        .button(maximize)
        .icon(icon)
        .small()
        .icon_only()
        .ghost()
        .tooltip(maximize)
        .maximize_button()
        .clicked()
    {
        ui.set_window_maximized(!maximized);
    }
    if ui
        .button(close)
        .icon(IconName::Close)
        .small()
        .icon_only()
        .ghost()
        .tooltip(close)
        .clicked()
    {
        ui.request_close();
    }
}
