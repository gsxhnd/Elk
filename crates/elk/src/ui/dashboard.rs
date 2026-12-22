//! The dashboard: toolbar, summary cards and the table of repositories.

use std::cell::Cell;
use std::collections::BTreeSet;
use std::fmt::Display;
use std::path::{Path, PathBuf};

use cpui::{Align, Color, FileDialog, IconName, Motion, Scrollbar, Sizing, Sort, TableColumn, Ui};

use super::metrics;
use super::parts::{Spacing, chip, dot, entrance, icon_tile, stagger, stat_card};
use super::{ADD_REPO, SCAN_DIR};
use crate::data::{self, Data};
use crate::i18n::Lang;
use crate::shortcuts::Command;
use crate::theme;
use elk_core::model::{HeadState, RepoSnapshot, TaskKind};

/// Column widths of the repository table (wide / compact). The last commit
/// column takes the remaining width, with COL_COMMIT_MIN as its floor when the
/// table has to scroll sideways; the status column never shrinks.
const COL_REPO: [f32; 2] = [188.0, 148.0];
const COL_BRANCH: [f32; 2] = [155.0, 116.0];
const COL_CHANGES: [f32; 2] = [132.0, 122.0];
const COL_SYNC: [f32; 2] = [65.0, 56.0];
const COL_STATUS: f32 = 116.0;
const COL_COMMIT_MIN: f32 = 150.0;

/// The board of all repositories. Double-clicking a row (or Enter on it) opens
/// the repository; `open` reports it back to the shell.
#[allow(
    clippy::too_many_arguments,
    reason = "one parameter per part of the shell state"
)]
pub fn dashboard(
    ui: &mut Ui<'_>,
    rows: &mut BTreeSet<usize>,
    sort: &mut Option<Sort>,
    search: &mut String,
    focus_search: bool,
    data: &mut Data,
    open: &Cell<Option<PathBuf>>,
    spacing: Spacing,
    lang: Lang,
) {
    ui.column()
        .fill()
        .px(spacing.inset)
        .py(spacing.gap)
        .gap(spacing.gap)
        .children(|ui| {
            let width = ui.available_width();
            header(ui, lang);
            summary(ui, data, width < 540.0, lang);
            ui.separator();
            if toolbar(ui, data, sort, search, focus_search, lang) {
                rows.clear();
            }
            table(ui, rows, sort, search, data, open, lang);
        });
}

/// The heading with the "scan directory" and "add repository" buttons.
fn header(ui: &mut Ui<'_>, lang: Lang) {
    let add = lang.pick("添加仓库", "Add repository");
    let scan = lang.pick("扫描目录", "Scan directory");
    ui.row()
        .w_fill()
        .gap(metrics::GAP_BLOCK)
        .items_center()
        .children(|ui| {
            ui.text(lang.pick("仓库总览", "Repository overview"))
                .font_semibold()
                .text_size(metrics::TEXT_PAGE)
                .line_height(metrics::LINE_TITLE)
                .truncate();
            ui.spacer();
            if ui
                .button(scan)
                .icon(IconName::FolderOpen)
                .icon_only()
                .ghost()
                .tooltip(scan)
                .clicked()
            {
                ui.show_file_dialog(SCAN_DIR, FileDialog::open_folder());
            }
            if ui.button(add).icon(IconName::Plus).primary().clicked() {
                ui.show_file_dialog(ADD_REPO, FileDialog::open_folder());
            }
        });
}

/// The search box and the buttons that act on every repository. Reports
/// whether the search text changed.
fn toolbar(
    ui: &mut Ui<'_>,
    data: &mut Data,
    sort: &mut Option<Sort>,
    search: &mut String,
    focus_search: bool,
    lang: Lang,
) -> bool {
    let title = lang.pick("全部仓库", "All repositories");
    let sort_label = lang.pick("排序", "Sort");
    let refresh = lang.pick("刷新", "Refresh");
    let fetch = lang.pick("Fetch 全部", "Fetch all");
    let search_key = ui.key_for(Command::Search);
    let compact = ui.available_width() < 640.0;
    let mut search_changed = false;
    ui.row()
        .w_fill()
        .gap(metrics::GAP_ROW)
        .items_center()
        .children(|ui| {
            ui.text(title).font_semibold().truncate();
            if !compact {
                ui.spacer();
            }
            let changed = ui
                .row()
                .w_fill()
                .min_w(0.0)
                .max_w(270.0)
                .items_center()
                .gap(metrics::GAP_ROW)
                .children(|ui| {
                    let search = ui
                        .text_input(search)
                        .placeholder(lang.pick("搜索仓库、分支、提交…", "Search repositories…"))
                        .icon(IconName::Search)
                        .w_fill()
                        .response();
                    if focus_search {
                        ui.focus(&search);
                    }
                    if !compact && let Some(key) = search_key {
                        ui.kbd(key);
                    }
                    search.changed()
                });
            // The header's sort arrow drives the order; this button clears it.
            if ui
                .button(sort_label)
                .icon(IconName::Sort)
                .small()
                .icon_only()
                .ghost()
                .tooltip(sort_label)
                .clicked()
            {
                *sort = None;
            }
            if ui
                .button(refresh)
                .icon(IconName::Refresh)
                .small()
                .icon_only()
                .ghost()
                .tooltip(refresh)
                .clicked()
            {
                data.refresh_all();
            }
            ui.vertical_separator();
            if ui
                .button(fetch)
                .icon(IconName::Download)
                .small()
                .icon_only()
                .ghost()
                .tooltip(fetch)
                .clicked()
            {
                let repos = data.repo_paths();
                let count = repos.len();
                if data.submit(TaskKind::Fetch, repos).is_some() {
                    ui.toast(lang.text(
                        format_args!("获取 {count} 个仓库"),
                        format_args!("Fetching {count} repositories"),
                    ))
                    .key("fetch-all");
                }
            }
            search_changed = changed;
        });
    search_changed
}

/// Four figures over the table, counted from the repositories themselves.
fn summary(ui: &mut Ui<'_>, data: &Data, compact: bool, lang: Lang) {
    let t = ui.theme();
    let c = data.counts();
    // One reveal drives four cards that arrive in sequence, left to right.
    let reveal = entrance(
        ui,
        "summary-cards",
        Motion::new(0.42).cubic_bezier(0.16, 1.0, 0.3, 1.0),
    );
    ui.grid_cols(if compact { 2 } else { 4 })
        .w_fill()
        .gap(metrics::GAP_ROW)
        .children(|ui| {
            revealed_card(
                ui,
                stagger(reveal, 0, 4, 0.14),
                IconName::Folders,
                c.repos,
                lang.pick("仓库", "Repositories"),
                lang.text(
                    format_args!("{} 个工作区", c.workspaces),
                    format_args!("{} workspaces", c.workspaces),
                ),
                t.accent,
            );
            revealed_card(
                ui,
                stagger(reveal, 1, 4, 0.14),
                IconName::FileDiff,
                c.dirty,
                lang.pick("有改动", "With changes"),
                lang.text(
                    format_args!("共 {} 处变更", c.edits),
                    format_args!("{} changed files", c.edits),
                ),
                t.warning,
            );
            revealed_card(
                ui,
                stagger(reveal, 2, 4, 0.14),
                IconName::GitCompare,
                c.diverged,
                lang.pick("领先 / 落后", "Ahead / behind"),
                lang.text(
                    format_args!("{} 个无上游", c.no_upstream),
                    format_args!("{} without upstream", c.no_upstream),
                ),
                theme::info(&t),
            );
            revealed_card(
                ui,
                stagger(reveal, 3, 4, 0.14),
                IconName::Alert,
                c.conflicts,
                lang.pick("有冲突", "With conflicts"),
                c.first_conflict.as_ref().map_or_else(
                    || lang.pick("没有冲突", "No conflicts").to_owned(),
                    |path| data::repo_name(path),
                ),
                t.danger,
            );
        });
}

/// A stat card that fades and rises as its staggered reveal arrives.
fn revealed_card(
    ui: &mut Ui<'_>,
    shown: f32,
    icon: IconName,
    value: impl Display,
    label: &str,
    hint: impl Display,
    color: Color,
) {
    ui.column()
        .w_fill()
        .min_w(0.0)
        .opacity(shown)
        .offset(0.0, (1.0 - shown) * 9.0)
        .children(|ui| stat_card(ui, icon, value, label, hint, color));
}

/// The sortable, filterable table of every repository.
fn table(
    ui: &mut Ui<'_>,
    rows: &mut BTreeSet<usize>,
    sort: &mut Option<Sort>,
    search: &str,
    data: &Data,
    open: &Cell<Option<PathBuf>>,
    lang: Lang,
) {
    let query = search.trim().to_lowercase();
    let paths = data.repo_paths();
    let mut visible: Vec<&PathBuf> = paths
        .iter()
        .filter(|path| {
            if query.is_empty() {
                return true;
            }
            let snapshot = data.snapshots.get(*path);
            let branch = snapshot.map(|snapshot| snapshot.head.label());
            let commit = snapshot
                .and_then(|snapshot| snapshot.last_commit.as_ref())
                .map(|commit| commit.summary.clone());
            [
                Some(data::repo_name(path)),
                Some(data::display_path(path)),
                branch,
                commit,
            ]
            .into_iter()
            .flatten()
            .any(|field| field.to_lowercase().contains(&query))
        })
        .collect();
    // Pinned repositories lead; the column sort orders the rest.
    visible.sort_by(|a, b| {
        let pinned = data.pinned.contains(*b).cmp(&data.pinned.contains(*a));
        pinned.then_with(|| match sort {
            Some(sort) => sort.order(compare(data, sort.column, a, b)),
            None => std::cmp::Ordering::Equal,
        })
    });
    if data.workspaces.is_empty() || paths.is_empty() {
        ui.column().fill().center().children(|ui| {
            ui.empty(lang.pick("还没有仓库", "No repositories yet"))
                .icon(IconName::Folders)
                .description(lang.pick(
                    "添加一个仓库目录，或扫描目录自动发现。",
                    "Add a repository folder, or scan a directory to discover them.",
                ))
                .children(|ui| {
                    let add = lang.pick("添加仓库", "Add repository");
                    if ui.button(add).icon(IconName::Plus).primary().clicked() {
                        ui.show_file_dialog(ADD_REPO, FileDialog::open_folder());
                    }
                    let scan = lang.pick("扫描目录", "Scan directory");
                    if ui
                        .button(scan)
                        .icon(IconName::FolderOpen)
                        .outline()
                        .clicked()
                    {
                        ui.show_file_dialog(SCAN_DIR, FileDialog::open_folder());
                    }
                });
        });
        return;
    }
    if visible.is_empty() {
        ui.column().fill().center().children(|ui| {
            ui.empty(lang.pick("没有匹配的仓库", "No matching repositories"))
                .icon(IconName::Search)
                .description(lang.pick(
                    "试试仓库名、分支或提交信息中的其他关键词。",
                    "Try another repository name, branch or commit message.",
                ))
                .children(|_| {});
        });
        return;
    }
    let width = ui.available_width();
    let compact = width < 640.0;
    // Protect the commit column from shrinking to just a few characters.
    // CPUI scrolls the columns horizontally when the widths no longer fit.
    let commit_width = if width < 810.0 {
        Sizing::Fixed(COL_COMMIT_MIN)
    } else {
        Sizing::FILL
    };
    let columns = [
        TableColumn::new(lang.pick("仓库", "Repository"))
            .w(COL_REPO[usize::from(compact)])
            .resizable()
            .sortable(),
        TableColumn::new(lang.pick("分支", "Branch"))
            .w(COL_BRANCH[usize::from(compact)])
            .sortable(),
        TableColumn::new(lang.pick("变更", "Changes"))
            .w(COL_CHANGES[usize::from(compact)])
            .sortable(),
        TableColumn::new(lang.pick("同步", "Sync"))
            .w(COL_SYNC[usize::from(compact)])
            .align(Align::Center),
        TableColumn::new(lang.pick("最后提交", "Last commit"))
            .w(commit_width)
            .sortable(),
        TableColumn::new(lang.pick("状态", "Status")).w(COL_STATUS),
    ];
    let response = ui
        .table(&columns, visible.len())
        .row_height(metrics::ROW_TABLE)
        .scrollbar(Scrollbar::Auto)
        .h_fill()
        .selection(rows)
        .sort(sort)
        .show(|row, index| {
            let path = visible[index];
            let snapshot = data.snapshots.get(path);
            row.cell(|ui| repo_cell(ui, path, data));
            row.cell(|ui| branch_cell(ui, snapshot, lang));
            row.cell(|ui| changes_cell(ui, snapshot, lang));
            row.cell(|ui| sync_cell(ui, snapshot));
            row.cell(|ui| commit_cell(ui, snapshot, lang));
            row.cell(|ui| status_cell(ui, path, snapshot, data, lang));
        });
    if let Some(index) = response.activated()
        && let Some(path) = visible.get(index)
    {
        open.set(Some((*path).clone()));
    }
}

/// The sort of one column: 0 name, 1 branch, 2 changes, 4 last commit.
fn compare(data: &Data, column: usize, a: &Path, b: &Path) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    let (left, right) = (data.snapshots.get(a), data.snapshots.get(b));
    match column {
        0 => data::repo_name(a).cmp(&data::repo_name(b)),
        1 => left
            .map(|snapshot| snapshot.head.label())
            .cmp(&right.map(|snapshot| snapshot.head.label())),
        2 => left
            .map(|snapshot| snapshot.counts.total())
            .cmp(&right.map(|snapshot| snapshot.counts.total())),
        4 => left
            .and_then(|snapshot| snapshot.last_commit.as_ref().map(|commit| commit.time))
            .cmp(
                &right.and_then(|snapshot| snapshot.last_commit.as_ref().map(|commit| commit.time)),
            ),
        _ => Ordering::Equal,
    }
}

fn repo_cell(ui: &mut Ui<'_>, path: &Path, data: &Data) {
    let t = ui.theme();
    let pinned = data.pinned.contains(path);
    ui.row()
        .w_fill()
        .gap(metrics::GAP_ROW)
        .items_center()
        .children(|ui| {
            if pinned {
                icon_tile(ui, IconName::Pin, theme::gold_text(&t), metrics::TILE);
            } else {
                icon_tile(ui, IconName::Folder, t.accent, metrics::TILE);
            }
            ui.column().w_fill().min_w(0.0).children(|ui| {
                ui.text(data::repo_name(path)).font_semibold().truncate();
                ui.text(data::display_path(path))
                    .text_sm()
                    .mono()
                    .muted()
                    .truncate();
            });
        });
}

fn branch_cell(ui: &mut Ui<'_>, snapshot: Option<&RepoSnapshot>, lang: Lang) {
    let t = ui.theme();
    ui.row()
        .w_fill()
        .min_w(0.0)
        .gap(metrics::GAP_ROW)
        .items_center()
        .children(|ui| {
            ui.icon(IconName::GitBranch)
                .size(metrics::ICON_MD)
                .text_color(t.muted_foreground);
            match snapshot.map(|snapshot| &snapshot.head) {
                Some(HeadState::Branch { name, .. }) => {
                    ui.text(name.as_str()).text_sm().mono().truncate();
                }
                Some(HeadState::Detached(oid)) => {
                    ui.column().w_fill().min_w(0.0).children(|ui| {
                        ui.text(oid.chars().take(7).collect::<String>())
                            .text_sm()
                            .mono()
                            .font_semibold()
                            .text_color(theme::on_tint(&t, theme::info(&t)));
                        ui.text(lang.pick("分离 HEAD", "Detached HEAD"))
                            .text_sm()
                            .muted()
                            .truncate();
                    });
                }
                Some(HeadState::Unborn) | None => {
                    ui.text("—").text_sm().muted();
                }
            }
        });
}

fn changes_cell(ui: &mut Ui<'_>, snapshot: Option<&RepoSnapshot>, lang: Lang) {
    let t = ui.theme();
    let Some(counts) = snapshot.map(|snapshot| snapshot.counts) else {
        ui.text("—").muted();
        return;
    };
    if counts.total() == 0 {
        ui.row()
            .gap(metrics::GAP_ROW)
            .items_center()
            .children(|ui| {
                dot(ui, t.success);
                ui.text(lang.pick("干净", "Clean")).text_sm().muted();
            });
        return;
    }
    ui.row().gap(4.0).items_center().children(|ui| {
        if counts.staged > 0 {
            chip(ui, format_args!("S{}", counts.staged), t.success);
        }
        if counts.unstaged > 0 {
            chip(ui, format_args!("M{}", counts.unstaged), t.warning);
        }
        if counts.untracked > 0 {
            chip(
                ui,
                format_args!("?{}", counts.untracked),
                t.muted_foreground,
            );
        }
        if counts.conflicted > 0 {
            chip(ui, format_args!("!{}", counts.conflicted), t.danger);
        }
    });
}

fn sync_cell(ui: &mut Ui<'_>, snapshot: Option<&RepoSnapshot>) {
    let t = ui.theme();
    let (ahead, behind) = match snapshot {
        Some(snapshot) => (snapshot.ahead, snapshot.behind),
        None => (None, None),
    };
    ui.row()
        .gap(metrics::GAP_ROW)
        .items_center()
        .children(|ui| match (ahead, behind) {
            (None, _) => {
                ui.text("—").muted();
            }
            (Some(_), Some(_)) if ahead == Some(0) && behind == Some(0) => {
                ui.icon(IconName::Check)
                    .size(metrics::ICON_LG)
                    .text_color(t.success);
            }
            _ => {
                count(ui, IconName::ArrowUp, ahead.unwrap_or(0), t.success);
                count(ui, IconName::ArrowDown, behind.unwrap_or(0), t.warning);
            }
        });
}

/// An arrow and its count, dimmed at zero.
fn count(ui: &mut Ui<'_>, icon: IconName, value: usize, color: Color) {
    let t = ui.theme();
    let color = if value == 0 {
        t.muted_foreground
    } else {
        color
    };
    ui.row().gap(1.0).items_center().children(|ui| {
        ui.icon(icon).size(metrics::ICON_SM).text_color(color);
        ui.text(value).text_sm().mono().text_color(color);
    });
}

fn commit_cell(ui: &mut Ui<'_>, snapshot: Option<&RepoSnapshot>, lang: Lang) {
    match snapshot.and_then(|snapshot| snapshot.last_commit.as_ref()) {
        Some(commit) => ui.column().w_fill().min_w(0.0).gap(2.0).children(|ui| {
            ui.text(commit.summary.as_str()).text_sm().truncate();
            ui.text(format_args!(
                "{} · {}",
                data::when(commit.time, lang),
                commit.author
            ))
            .text_sm()
            .muted()
            .truncate();
        }),
        None => {
            ui.text(lang.pick("没有提交", "No commits"))
                .text_sm()
                .muted();
        }
    }
}

fn status_cell(
    ui: &mut Ui<'_>,
    path: &Path,
    snapshot: Option<&RepoSnapshot>,
    data: &Data,
    lang: Lang,
) {
    let t = ui.theme();
    if data.scan_errors.contains_key(path) {
        chip(ui, lang.pick("路径失效", "Path missing"), t.danger);
        return;
    }
    let Some(snapshot) = snapshot else {
        ui.text(lang.pick("扫描中…", "Scanning…")).text_sm().muted();
        return;
    };
    if let Some(marker) = snapshot.state.marker() {
        chip(ui, marker, t.warning);
    } else if snapshot.worktrees > 1 {
        chip(
            ui,
            lang.text(
                format_args!("{} 个工作树", snapshot.worktrees),
                format_args!("{} worktrees", snapshot.worktrees),
            ),
            t.accent,
        );
    } else {
        ui.text("—").muted();
    }
}
