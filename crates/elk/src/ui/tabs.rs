//! Closable page tabs across the top of the main column.

use std::cell::Cell;
use std::path::PathBuf;

use cpui::{FileDialog, IconName, Motion, Response, Scrollbar, Ui};

use super::chrome;
use super::metrics;
use super::parts::dot;
use super::{ADD_REPO, Main, MainTab};
use crate::data;
use crate::i18n::Lang;
use crate::shortcuts::{Command, TAB_SHORTCUTS};
use crate::theme;

/// What the rail tells every tab it draws: which page is selected, which
/// shortcut fired this frame, and where the clicks are collected.
struct Rail<'a> {
    selected: &'a MainTab,
    shortcut_index: Option<usize>,
    chosen: &'a Cell<Option<MainTab>>,
    closed: &'a Cell<Option<MainTab>>,
    close_others: &'a Cell<Option<MainTab>>,
    close_left: &'a Cell<Option<MainTab>>,
    close_right: &'a Cell<Option<MainTab>>,
    pin_tab: &'a Cell<Option<PathBuf>>,
    branch_of: &'a std::collections::HashMap<PathBuf, String>,
    lang: Lang,
}

/// What one tab shows and which page it opens.
struct TabItem {
    value: MainTab,
    label: String,
    icon: IconName,
    dirty: bool,
    /// 1-based place in the rail, the digit ⌘1–⌘9 flashes.
    number: usize,
}

/// The open pages, as tabs across the top of the main column. Every tab can be
/// closed; the dashboard comes back with the sidebar.
///
/// These are drawn by hand rather than with [`Ui::tabs`](cpui::Ui::tabs) so a
/// tab can carry an icon, a dirty marker and a close button on a tinted card.
/// [`Ui::reorderable`](cpui::Ui::reorderable) lays them out, so a drag moves a
/// tab and Alt with an arrow moves the focused one. Clicks are applied after
/// the rail is built, so cells stay stable during layout.
pub(super) fn workspace_tabs(
    ui: &mut Ui<'_>,
    main: &mut Main<'_>,
    canvas_x: f32,
    sidebar_shown: bool,
    lang: Lang,
) {
    let insets = ui.title_bar_insets();
    let strip = chrome::strip_height(ui);
    let t = ui.theme();
    if main.tab_order.is_empty() {
        if *main.dashboard_open {
            main.tab_order.push(MainTab::Dashboard);
        }
        for path in main.open_tabs.iter() {
            main.tab_order.push(MainTab::Repo(path.clone()));
        }
    }
    main.tab_order.retain(|tab| match tab {
        MainTab::Dashboard => *main.dashboard_open,
        MainTab::Repo(path) => main.open_tabs.contains(path),
    });
    if *main.dashboard_open && !main.tab_order.contains(&MainTab::Dashboard) {
        main.tab_order.insert(0, MainTab::Dashboard);
    }
    for path in main.open_tabs.iter() {
        if !main
            .tab_order
            .iter()
            .any(|tab| tab == &MainTab::Repo(path.clone()))
        {
            main.tab_order.push(MainTab::Repo(path.clone()));
        }
    }
    let mut tabs: Vec<TabItem> = Vec::with_capacity(main.tab_order.len());
    for value in main.tab_order.iter() {
        match value {
            MainTab::Dashboard => tabs.push(TabItem {
                value: MainTab::Dashboard,
                label: lang.pick("看板", "Dashboard").to_owned(),
                icon: IconName::Table,
                dirty: false,
                number: tabs.len() + 1,
            }),
            MainTab::Repo(path) => {
                let dirty = main
                    .data
                    .snapshots
                    .get(path)
                    .is_some_and(|snapshot| snapshot.counts.is_dirty());
                let name = data::repo_name(path);
                let duplicate = main
                    .open_tabs
                    .iter()
                    .filter(|other| data::repo_name(other) == name)
                    .count()
                    > 1;
                let label = if duplicate {
                    path.parent()
                        .and_then(|parent| parent.file_name())
                        .map(|parent| format!("{}/{}", parent.to_string_lossy(), name))
                        .unwrap_or(name)
                } else {
                    name
                };
                tabs.push(TabItem {
                    value: MainTab::Repo(path.clone()),
                    label,
                    icon: if main.pinned_tabs.contains(path) {
                        IconName::Pin
                    } else {
                        IconName::Folder
                    },
                    dirty,
                    number: tabs.len() + 1,
                });
            }
        }
    }

    let shortcut_tab =
        tabs.iter()
            .enumerate()
            .zip(TAB_SHORTCUTS)
            .find_map(|((index, item), (command, _))| {
                ui.action(command).then(|| (index, item.value.clone()))
            });
    if let Some((_, value)) = &shortcut_tab {
        *main.main_tab = value.clone();
    }
    let shortcut_index = shortcut_tab.map(|(index, _)| index);
    let selected = main.main_tab.clone();
    let selection_changed = ui.local_mut(
        "selected-tab",
        || None::<MainTab>,
        |last| last.replace(selected.clone()) != Some(selected.clone()),
    );
    let chosen = Cell::new(None::<MainTab>);
    let closed = Cell::new(None::<MainTab>);
    let close_others = Cell::new(None::<MainTab>);
    let close_left = Cell::new(None::<MainTab>);
    let close_right = Cell::new(None::<MainTab>);
    let pin_tab = Cell::new(None::<PathBuf>);
    let branch_of: std::collections::HashMap<PathBuf, String> = main
        .open_tabs
        .iter()
        .filter_map(|path| {
            main.data
                .snapshots
                .get(path)
                .and_then(|snapshot| match &snapshot.head {
                    elk_core::model::HeadState::Branch { name, .. } => {
                        Some((path.clone(), name.clone()))
                    }
                    _ => None,
                })
        })
        .collect();
    let rail = Rail {
        selected: &selected,
        shortcut_index,
        chosen: &chosen,
        closed: &closed,
        close_others: &close_others,
        close_left: &close_left,
        close_right: &close_right,
        pin_tab: &pin_tab,
        branch_of: &branch_of,
        lang,
    };
    // The rail's own order after a drag or an Alt+arrow move.
    let mut moved = None;
    ui.row()
        .w_fill()
        .h(strip)
        .min_h(strip)
        .pl((insets.left - canvas_x).max(8.0))
        .pr(8.0)
        .gap(4.0)
        .bg(theme::chrome(&t))
        .items_center()
        .drag_window()
        .children(|ui| {
            if !sidebar_shown {
                let show = lang.pick("展开侧边栏", "Show the sidebar");
                ui.button(show)
                    .icon(IconName::SidebarCollapsed)
                    .icon_only()
                    .small()
                    .ghost()
                    .tooltip(show)
                    .action(Command::ToggleSidebar);
            }
            ui.scroll()
                .both_axes()
                .scrollbar(Scrollbar::Auto)
                .w_fill()
                .h(strip)
                .children(|ui| {
                    ui.row().h(strip).items_center().children(|ui| {
                        // A drag lifts a tab and its neighbours slide aside; letting go
                        // reorders `tabs`, which is written back below.
                        moved = ui
                            .reorderable(&mut tabs, |item| item.value.clone())
                            .row()
                            .gap(4.0)
                            .show(|ui, item, response| {
                                ui.key(item.value.clone(), |ui| {
                                    let active = item.value == *rail.selected;
                                    tab_button(ui, item, &rail, response);
                                    if active && selection_changed {
                                        ui.scroll_into_view(response);
                                    }
                                });
                            });
                    });
                });
            ui.row()
                .w(metrics::TAB_TRAILING_W)
                .h(strip)
                .children(|_| {});
            let open = lang.pick("打开仓库", "Open a repository");
            if ui
                .button(open)
                .icon(IconName::Plus)
                .icon_only()
                .small()
                .ghost()
                .tooltip(open)
                .clicked()
            {
                ui.show_file_dialog(ADD_REPO, FileDialog::open_folder());
            }
            chrome::controls(ui, lang);
        });
    if moved.is_some() {
        // The rail moved a tab: keep the shell's pages in the order it shows.
        *main.dashboard_open = tabs.iter().any(|item| item.value == MainTab::Dashboard);
        *main.tab_order = tabs.iter().map(|item| item.value.clone()).collect();
        main.open_tabs.clear();
        main.open_tabs
            .extend(tabs.iter().filter_map(|item| match &item.value {
                MainTab::Repo(path) => Some(path.clone()),
                MainTab::Dashboard => None,
            }));
    }
    if let Some(tab) = chosen.take() {
        *main.main_tab = tab;
    }
    if let Some(tab) = closed.take() {
        main.close_tab(tab);
    }
    if let Some(keep) = close_others.take() {
        let others: Vec<_> = main
            .open_tabs
            .iter()
            .filter(|path| keep != MainTab::Repo((*path).clone()))
            .cloned()
            .collect();
        for path in others {
            if !main.pinned_tabs.contains(&path) {
                main.close_tab(MainTab::Repo(path));
            }
        }
        if keep != MainTab::Dashboard {
            *main.dashboard_open = false;
        }
        *main.main_tab = keep;
    }
    if let Some(keep) = close_left.take() {
        close_tabs_beside(main, &keep, true);
    }
    if let Some(keep) = close_right.take() {
        close_tabs_beside(main, &keep, false);
    }
    if let Some(path) = pin_tab.take() {
        if let Some(at) = main.pinned_tabs.iter().position(|pinned| pinned == &path) {
            main.pinned_tabs.remove(at);
        } else {
            main.pinned_tabs.push(path);
        }
    }
}

/// The active tab reads as a raised surface; the others sit flush in the rail.
///
/// `response` is the rail item's own response: the tab answers as one control,
/// so a press on its body both clicks it and can lift it into a drag. Only the
/// close button is a control of its own.
fn tab_button(ui: &mut Ui<'_>, item: &TabItem, rail: &Rail<'_>, response: &Response) {
    let t = ui.theme();
    let lang = rail.lang;
    let chosen = rail.chosen;
    let closed = rail.closed;
    let active = item.value == *rail.selected;
    let shortcut = rail.shortcut_index == Some(item.number - 1);
    let TabItem {
        value: tab,
        label,
        icon,
        dirty,
        number,
    } = item;
    let (tab, label, icon, dirty, number) = (tab.clone(), label.as_str(), *icon, *dirty, *number);
    let selected = ui.animate_with("selected", f32::from(active), Motion::new(0.12));
    // While Command (Control elsewhere) is held, the icon is the shortcut digit.
    let numbered = ui.input().command && number <= TAB_SHORTCUTS.len();
    let held = ui.animate_with("command-hold", f32::from(numbered), Motion::new(0.12));
    // Jump in on the shortcut frame, then fade so ⌘1–⌘9 leaves a number on the tab.
    let pulse = ui.animate_with(
        "shortcut-number",
        if shortcut { 1.0 } else { 0.0 },
        if shortcut {
            Motion::new(0.0)
        } else {
            Motion::new(0.42)
        },
    );
    let fill = if response.hovered() {
        t.secondary.mix(t.surface, selected)
    } else {
        t.surface.alpha(selected)
    };
    ui.column()
        .h(t.control_height_sm + 4.0)
        .pl(metrics::TAB_PAD_L)
        .pr(metrics::TAB_PAD_R)
        .items_center()
        .justify_center()
        .rounded(t.radius_sm)
        .bg(fill)
        .border(1.0, t.border.alpha(selected))
        .children(|ui| {
            ui.row().gap(5.0).items_center().children(|ui| {
                let icon_color = t
                    .muted_foreground
                    .mix(theme::on_tint(&t, t.accent), selected);
                ui.stack()
                    .size(metrics::TAB_ICON, metrics::TAB_ICON)
                    .children(|ui| {
                        let icon_left = (1.0 - held) * (1.0 - pulse);
                        if icon_left > 0.01 {
                            ui.row().fill().center().opacity(icon_left).children(|ui| {
                                ui.icon(icon).size(metrics::ICON_SM).text_color(icon_color);
                            });
                        }
                        let steady = held * (1.0 - pulse);
                        if steady > 0.01 {
                            ui.row()
                                .fill()
                                .center()
                                .opacity(steady)
                                .scale(0.82 + 0.18 * held)
                                .children(|ui| {
                                    ui.text(number)
                                        .font_bold()
                                        .text_sm()
                                        .tabular_nums(true)
                                        .text_color(icon_color);
                                });
                        }
                        if pulse > 0.01 {
                            ui.row()
                                .fill()
                                .center()
                                .rounded_full()
                                .bg(t.accent)
                                .opacity(pulse)
                                .scale(0.72 + 0.28 * pulse)
                                .children(|ui| {
                                    ui.text(number)
                                        .font_bold()
                                        .text_sm()
                                        .text_color(t.accent_foreground);
                                });
                        }
                    });
                ui.text(label)
                    .text_sm()
                    .font_semibold()
                    .text_color(t.muted_foreground.mix(t.foreground, selected))
                    .truncate();
                if dirty {
                    dot(ui, t.warning);
                }
                let close_label = lang.pick("关闭标签", "Close tab");
                let close = ui
                    .button(close_label)
                    .icon(IconName::Close)
                    .icon_only()
                    .small()
                    .ghost()
                    .tooltip(close_label)
                    .response();
                if close.clicked() || close.middle_clicked() {
                    closed.set(Some(tab.clone()));
                }
            });
        });
    if response.clicked() {
        chosen.set(Some(tab.clone()));
    }
    if let MainTab::Repo(path) = &tab {
        let branch = rail.branch_of.get(path).cloned().unwrap_or_default();
        let tip = if branch.is_empty() {
            path.display().to_string()
        } else {
            format!("{} · {branch}", path.display())
        };
        ui.tooltip(response, tip);
    }
    // Browser-style: middle-clicking the tab body closes it. The close button
    // above handles its own clicks, so a middle click there never reaches here.
    if response.middle_clicked() {
        rail.closed.set(Some(tab.clone()));
    }
    ui.context_menu(response).children(|ui| {
        if ui.menu_item(lang.pick("关闭标签", "Close tab")).clicked() {
            rail.closed.set(Some(tab.clone()));
        }
        if ui
            .menu_item(lang.pick("关闭其他标签", "Close other tabs"))
            .clicked()
        {
            rail.close_others.set(Some(tab.clone()));
        }
        if ui
            .menu_item(lang.pick("关闭左侧标签", "Close tabs to the left"))
            .clicked()
        {
            rail.close_left.set(Some(tab.clone()));
        }
        if ui
            .menu_item(lang.pick("关闭右侧标签", "Close tabs to the right"))
            .clicked()
        {
            rail.close_right.set(Some(tab.clone()));
        }
        if let MainTab::Repo(path) = &tab
            && ui.menu_item(lang.pick("固定标签", "Pin tab")).clicked()
        {
            rail.pin_tab.set(Some(path.clone()));
        }
    });
}

fn close_tabs_beside(main: &mut Main<'_>, keep: &MainTab, left: bool) {
    let order = main.tab_order.clone();
    let Some(at) = order.iter().position(|tab| tab == keep) else {
        return;
    };
    let victims: Vec<MainTab> = if left {
        order[..at].to_vec()
    } else {
        order[at + 1..].to_vec()
    };
    for tab in victims {
        match &tab {
            MainTab::Repo(path) if main.pinned_tabs.contains(path) => {}
            _ => main.close_tab(tab),
        }
    }
    *main.main_tab = keep.clone();
}
