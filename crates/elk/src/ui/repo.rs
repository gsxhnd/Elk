//! The repository view: header, sub-tabs, changed files, diff, history and
//! commit. Every control runs through the task queue; the file lists, diffs
//! and history come from the scan pool's data (see [`crate::data`]).

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use cpui::{Color, IconName, Theme, Ui};
use elk_core::model::{
    ChangeKind, CommitDetail, CommitEntry, FileChange, RepoSnapshot, TagInfo, TaskKind,
};
use elk_core::read::FileDiff;

use super::diffview;
use super::graph;
use super::metrics;
use super::parts::{
    CHIP_HEIGHT, Spacing, avatar, change_bar, chip, file_label, icon_tile, panel, panel_title,
    row_fill,
};
use crate::data::{self, Data, FileStat, Side};
use crate::i18n::Lang;
use crate::theme;

/// The pages of a repository.
#[derive(Clone, Copy, PartialEq)]
pub enum RepoTab {
    Changes,
    History,
}

/// How the diff is laid out.
#[derive(Clone, Copy, PartialEq)]
pub enum DiffView {
    Unified,
    Split,
}

/// What the repository view keeps between frames.
pub struct RepoState {
    pub tab: RepoTab,
    pub diff_view: DiffView,
    /// Fold away changes that only move whitespace.
    pub ignore_whitespace: bool,
    /// The file the diff panel shows: its path and which side it is on.
    pub selected: Option<(String, Side)>,
    /// The commit the history page shows in its detail pane.
    pub selected_commit: Option<String>,
    /// The changed file whose diff the commit detail shows.
    pub selected_commit_file: Option<String>,
    /// Collapsed directories of the commit detail's file tree, by path.
    pub collapsed: HashSet<String>,
    /// The history page's commit filter ("按说明或提交号筛选").
    pub commit_filter: String,
    /// The page on which the branches pane is open.
    pub branch_panel: Option<RepoTab>,
    /// The branches pane's filter ("分支或标签").
    pub branch_filter: String,
    /// Width of the commit detail pane beside the graph.
    pub history_width: f32,
    pub file_list_width: f32,
    pub commit_panel_height: f32,
    pub commit_title: String,
    pub commit_body: String,
    pub amend: bool,
    /// Draft of the "new branch" dialog.
    pub branch_name: String,
    pub branch_start: String,
    /// Draft of the "add remote" dialog.
    pub remote_name: String,
    pub remote_url: String,
}

impl Default for RepoState {
    fn default() -> Self {
        Self {
            tab: RepoTab::History,
            diff_view: DiffView::Unified,
            ignore_whitespace: false,
            selected: None,
            selected_commit: None,
            selected_commit_file: None,
            collapsed: HashSet::new(),
            commit_filter: String::new(),
            branch_panel: None,
            branch_filter: String::new(),
            history_width: metrics::PANE_COMMIT,
            file_list_width: metrics::PANE_FILES,
            commit_panel_height: metrics::PANE_MESSAGE,
            commit_title: String::new(),
            commit_body: String::new(),
            amend: false,
            branch_name: String::new(),
            branch_start: String::new(),
            remote_name: String::new(),
            remote_url: String::new(),
        }
    }
}

/// The parts of RepoState the changes page edits, so the resizable split can
/// borrow the pane sizes while the panels edit the rest.
struct ChangesState<'a> {
    diff_view: &'a mut DiffView,
    ignore_whitespace: &'a mut bool,
    selected: &'a mut Option<(String, Side)>,
    commit_title: &'a mut String,
    commit_body: &'a mut String,
    amend: &'a mut bool,
}

/// The page of one repository.
pub fn repo_view(
    ui: &mut Ui<'_>,
    path: &Path,
    state: &mut RepoState,
    data: &mut Data,
    spacing: Spacing,
    lang: Lang,
) {
    // The full file lists arrive through the scan pool; ask once per repo.
    data.request_full(path);
    let snapshot = data.snapshots.get(path).cloned();
    let change_count = data.statuses.get(path).map_or(0, |status| {
        status.staged.len()
            + status.unstaged.len()
            + status.untracked.len()
            + status.conflicted.len()
    });
    let tabs = [
        (
            RepoTab::Changes,
            lang.text(
                format_args!("变更 {}", change_count),
                format_args!("Changes {}", change_count),
            ),
        ),
        (RepoTab::History, lang.pick("历史", "History").to_owned()),
    ];
    ui.column().fill().children(|ui| {
        ui.column()
            .w_fill()
            .px(spacing.inset)
            .pt(spacing.gap)
            .children(|ui| {
                header(ui, path, snapshot.as_ref(), data, lang);
                ui.row().w_fill().children(|ui| {
                    ui.tabs(&mut state.tab, &tabs).line();
                    ui.spacer();
                    let show = state.branch_panel == Some(state.tab);
                    let button = ui
                        .button(lang.pick("分支", "Branches"))
                        .icon(IconName::GitBranch)
                        .small();
                    let button = if show {
                        button.outline()
                    } else {
                        button.ghost()
                    };
                    if button.clicked() {
                        state.branch_panel = if show { None } else { Some(state.tab) };
                    }
                });
            });
        ui.column()
            .fill()
            .min_h(0.0)
            .px(spacing.inset)
            .pt(spacing.gap)
            .pb(spacing.gap)
            .children(|ui| {
                let width = ui.available_width();
                let minimum = match state.tab {
                    RepoTab::Changes => metrics::PANE_DIFF_MIN + metrics::PANE_FILES_MIN,
                    RepoTab::History => metrics::PANE_GRAPH_MIN,
                };
                let show_branches = state.branch_panel == Some(state.tab);
                if !show_branches {
                    repo_page(ui, path, snapshot.as_ref(), state, data, lang);
                } else if width >= minimum + metrics::PANE_BRANCHES + 24.0 {
                    ui.row().fill().gap(metrics::GAP_BLOCK).children(|ui| {
                        ui.column().fill().min_w(0.0).children(|ui| {
                            repo_page(ui, path, snapshot.as_ref(), state, data, lang);
                        });
                        ui.column()
                            .w(metrics::PANE_BRANCHES)
                            .h_fill()
                            .children(|ui| {
                                branches(ui, path, state, data, lang);
                            });
                    });
                } else {
                    branches(ui, path, state, data, lang);
                }
            });
        dialogs(ui, path, state, data, lang);
    });
}

fn repo_page(
    ui: &mut Ui<'_>,
    path: &Path,
    snapshot: Option<&RepoSnapshot>,
    state: &mut RepoState,
    data: &mut Data,
    lang: Lang,
) {
    match state.tab {
        RepoTab::Changes => changes(ui, path, snapshot, state, data, lang),
        RepoTab::History => history(ui, path, state, data, lang),
    }
}

// ---- header ----

fn header(
    ui: &mut Ui<'_>,
    path: &Path,
    snapshot: Option<&RepoSnapshot>,
    data: &mut Data,
    lang: Lang,
) {
    let t = ui.theme();
    ui.row()
        .w_fill()
        .py(metrics::PAD_HEAD_Y)
        .gap(metrics::GAP_BLOCK)
        .items_center()
        .children(|ui| {
            icon_tile(ui, IconName::Folder, t.accent, metrics::TILE_PAGE);
            ui.column().w_fill().gap(1.0).min_w(0.0).children(|ui| {
                ui.row()
                    .w_fill()
                    .gap(metrics::GAP_ROW)
                    .items_center()
                    .children(|ui| {
                        ui.text(data::repo_name(path))
                            .font_semibold()
                            .text_size(metrics::TEXT_REPO)
                            .line_height(metrics::LINE_TITLE)
                            .truncate();
                        branch_chip(ui, snapshot, lang);
                        status_chip(ui, snapshot);
                    });
                ui.text(data::display_path(path))
                    .text_sm()
                    .mono()
                    .muted()
                    .truncate();
            });
            ui.row().gap(2.0).items_center().children(|ui| {
                let mut pushed = None;
                for (label, icon, kind) in [
                    (
                        lang.pick("获取", "Fetch"),
                        IconName::Download,
                        TaskKind::Fetch,
                    ),
                    (
                        lang.pick("拉取", "Pull"),
                        IconName::ArrowDownLeft,
                        TaskKind::Pull,
                    ),
                    (
                        lang.pick("推送", "Push"),
                        IconName::Upload,
                        TaskKind::Push {
                            set_upstream: snapshot.is_none_or(|snapshot| snapshot.ahead.is_none()),
                        },
                    ),
                ] {
                    if ui
                        .button(label)
                        .icon(icon)
                        .icon_only()
                        .small()
                        .ghost()
                        .tooltip(label)
                        .clicked()
                    {
                        pushed = Some((label, kind));
                    }
                }
                if let Some((label, kind)) = pushed {
                    submit(ui, data, kind, path, label);
                }
                ui.vertical_separator();
                let editor = lang.pick("在编辑器中打开", "Open in editor");
                if ui
                    .button(editor)
                    .icon(IconName::ExternalLink)
                    .icon_only()
                    .small()
                    .ghost()
                    .tooltip(editor)
                    .clicked()
                    && !data.open_in_editor(path)
                {
                    ui.toast(lang.pick(
                        "还没有配置编辑器：设置 → 外部工具。",
                        "No editor configured yet: Settings → External tools.",
                    ))
                    .warning();
                }
            });
        });
}

/// The checked-out branch, in a pill.
fn branch_chip(ui: &mut Ui<'_>, snapshot: Option<&RepoSnapshot>, lang: Lang) {
    let t = ui.theme();
    ui.row()
        .h(CHIP_HEIGHT * t.text_scale)
        .px(metrics::INSET_TIGHT_X)
        .gap(5.0)
        .items_center()
        .rounded_full()
        .bg(t.muted)
        .children(|ui| {
            ui.icon(IconName::GitBranch)
                .size(metrics::ICON_SM)
                .text_color(t.muted_foreground);
            match snapshot.map(|snapshot| &snapshot.head) {
                Some(elk_core::model::HeadState::Branch { name, .. }) => {
                    ui.text(name.as_str()).text_sm().mono();
                }
                Some(elk_core::model::HeadState::Detached(oid)) => {
                    ui.text(oid.chars().take(7).collect::<String>())
                        .text_sm()
                        .mono();
                    ui.text(lang.pick("分离 HEAD", "Detached HEAD"))
                        .text_sm()
                        .muted();
                }
                _ => {
                    ui.text(lang.pick("没有提交", "No commits"))
                        .text_sm()
                        .muted();
                }
            }
        });
}

/// The operation in progress, if any.
fn status_chip(ui: &mut Ui<'_>, snapshot: Option<&RepoSnapshot>) {
    let t = ui.theme();
    let Some(Some(marker)) = snapshot.map(|snapshot| snapshot.state.marker()) else {
        return;
    };
    chip(ui, marker, t.warning);
}

/// Queues one operation and confirms it with a toast.
fn submit(ui: &mut Ui<'_>, data: &mut Data, kind: TaskKind, path: &Path, label: &str) {
    if data.submit_one(kind, path).is_some() {
        ui.toast(label.to_owned())
            .description(data::display_path(path))
            .key("repo-task");
    }
}

// ---- changes ----

/// One changed file as the list shows it.
struct FileRow {
    path: String,
    kind: ChangeKind,
    binary: bool,
}

/// One group of changed files, with the batch action above it.
struct Group {
    title_zh: &'static str,
    title_en: &'static str,
    action_zh: &'static str,
    action_en: &'static str,
    side: Side,
    files: Vec<FileRow>,
    conflicts: bool,
}

fn changes(
    ui: &mut Ui<'_>,
    path: &Path,
    snapshot: Option<&RepoSnapshot>,
    state: &mut RepoState,
    data: &mut Data,
    lang: Lang,
) {
    let Some(groups) = data.statuses.get(path).map(groups_of) else {
        let error = data.status_errors.get(path);
        ui.column().fill().center().children(|ui| match error {
            Some(err) => {
                ui.empty(err.as_str())
                    .icon(IconName::Alert)
                    .children(|_| {});
            }
            None => {
                ui.empty(lang.pick("正在读取改动…", "Reading changes…"))
                    .icon(IconName::Refresh)
                    .children(|ui| {
                        ui.spinner().size(metrics::SPINNER);
                    });
            }
        });
        return;
    };
    let RepoState {
        diff_view,
        ignore_whitespace,
        selected,
        file_list_width,
        commit_panel_height,
        commit_title,
        commit_body,
        amend,
        ..
    } = state;
    let mut view = ChangesState {
        diff_view,
        ignore_whitespace,
        selected,
        commit_title,
        commit_body,
        amend,
    };
    let compact = ui.available_width() < metrics::PANE_FILES + 510.0;
    if view.selected.as_ref().is_some_and(|(file, side)| {
        !groups
            .iter()
            .any(|group| group.side == *side && group.files.iter().any(|row| row.path == *file))
    }) {
        *view.selected = None;
    }
    let diff = |ui: &mut Ui<'_>, view: &mut ChangesState<'_>, data: &mut Data| {
        diff_panel(ui, path, &groups, view, data, lang);
    };
    let list = |ui: &mut Ui<'_>, view: &mut ChangesState<'_>, data: &mut Data| {
        file_list(ui, path, &groups, snapshot, view, data, lang);
    };
    if compact {
        let file_open = view.selected.is_some();
        ui.column().fill().min_h(0.0).children(|ui| {
            if file_open {
                ui.row().w_fill().children(|ui| {
                    if ui
                        .button(lang.pick("变更文件", "Changed files"))
                        .icon(IconName::ChevronLeft)
                        .small()
                        .ghost()
                        .clicked()
                    {
                        *view.selected = None;
                    }
                });
            }
            ui.resizable(commit_panel_height)
                .vertical()
                .size_second()
                .min(metrics::PANE_MESSAGE_MIN)
                .min_rest(metrics::PANE_DIFF_MIN_V)
                .first(|ui| {
                    if file_open && view.selected.is_some() {
                        diff(ui, &mut view, data);
                    } else {
                        list(ui, &mut view, data);
                    }
                })
                .second(|ui| commit_panel(ui, path, &mut view, data, lang));
        });
    } else {
        ui.resizable(file_list_width)
            .min(metrics::PANE_FILES_MIN)
            .min_rest(metrics::PANE_DIFF_MIN)
            .max(metrics::PANE_FILES_MAX)
            .first(|ui| list(ui, &mut view, data))
            .second(|ui| {
                ui.resizable(commit_panel_height)
                    .vertical()
                    .size_second()
                    .min(metrics::PANE_MESSAGE_MIN)
                    .min_rest(metrics::PANE_DIFF_MIN_V)
                    .first(|ui| diff(ui, &mut view, data))
                    .second(|ui| commit_panel(ui, path, &mut view, data, lang));
            });
    }
}

/// The four groups of the file list: staged, working tree, conflicts and
/// untracked files.
fn groups_of(status: &elk_core::model::RepoStatus) -> Vec<Group> {
    let rows = |files: &[elk_core::model::FileChange]| {
        files
            .iter()
            .map(|file| FileRow {
                path: file.path.to_string_lossy().into_owned(),
                kind: file.status,
                binary: file.binary,
            })
            .collect::<Vec<_>>()
    };
    let mut groups = Vec::new();
    if !status.staged.is_empty() {
        groups.push(Group {
            title_zh: "暂存区",
            title_en: "Staged",
            action_zh: "全部取消暂存",
            action_en: "Unstage all",
            side: Side::Staged,
            files: rows(&status.staged),
            conflicts: false,
        });
    }
    if !status.unstaged.is_empty() {
        groups.push(Group {
            title_zh: "工作区",
            title_en: "Working tree",
            action_zh: "全部暂存",
            action_en: "Stage all",
            side: Side::Unstaged,
            files: rows(&status.unstaged),
            conflicts: false,
        });
    }
    if !status.conflicted.is_empty() {
        groups.push(Group {
            title_zh: "冲突",
            title_en: "Conflicts",
            action_zh: "全部解决",
            action_en: "Resolve all",
            side: Side::Unstaged,
            files: status
                .conflicted
                .iter()
                .map(|file| FileRow {
                    path: file.to_string_lossy().into_owned(),
                    kind: ChangeKind::Conflicted,
                    binary: false,
                })
                .collect(),
            conflicts: true,
        });
    }
    if !status.untracked.is_empty() {
        groups.push(Group {
            title_zh: "未跟踪",
            title_en: "Untracked",
            action_zh: "全部暂存",
            action_en: "Stage all",
            side: Side::Untracked,
            files: rows(&status.untracked),
            conflicts: false,
        });
    }
    groups
}

fn file_list(
    ui: &mut Ui<'_>,
    path: &Path,
    groups: &[Group],
    snapshot: Option<&RepoSnapshot>,
    view: &mut ChangesState<'_>,
    data: &mut Data,
    lang: Lang,
) {
    let t = ui.theme();
    let total: usize = groups.iter().map(|group| group.files.len()).sum();
    ui.container(panel(&t)).fill().children(|ui| {
        ui.row()
            .w_fill()
            .px(metrics::PAD_X)
            .py(metrics::PAD_TITLE_Y)
            .gap(metrics::GAP_ROW)
            .items_center()
            .children(|ui| {
                panel_title(
                    ui,
                    IconName::FileDiff,
                    lang.pick("变更文件", "Changed files"),
                );
                ui.spacer();
                chip(ui, total, t.muted_foreground);
            });
        ui.separator();
        // The operation in progress keeps the merge going; offer its controls.
        if let Some(marker) = snapshot.and_then(|snapshot| snapshot.state.marker()) {
            ui.row()
                .w_fill()
                .px(metrics::INSET_TIGHT_X)
                .py(3.0)
                .gap(metrics::GAP_ROW)
                .items_center()
                .rounded_sm()
                .bg(theme::tint(&t, t.warning))
                .children(|ui| {
                    chip(ui, marker, t.warning);
                    ui.text(lang.pick("进行中", "in progress"))
                        .text_sm()
                        .text_color(theme::on_tint(&t, t.warning))
                        .truncate();
                    ui.spacer();
                    if ui
                        .button(lang.pick("继续", "Continue"))
                        .small()
                        .link()
                        .clicked()
                    {
                        submit(ui, data, TaskKind::ConflictContinue, path, "Continue");
                    }
                    if ui
                        .button(lang.pick("中止", "Abort"))
                        .small()
                        .link()
                        .clicked()
                    {
                        submit(ui, data, TaskKind::ConflictAbort, path, "Abort");
                    }
                    if elk_core::model::RepoState::Rebase.marker() == Some(marker)
                        && ui
                            .button(lang.pick("跳过", "Skip"))
                            .small()
                            .link()
                            .clicked()
                    {
                        submit(ui, data, TaskKind::ConflictSkip, path, "Skip");
                    }
                });
        }
        ui.scroll().fill().p(4.0).gap(2.0).children(|ui| {
            for group in groups {
                group_header(ui, path, group, data, lang);
                for file in &group.files {
                    file_row(ui, path, group, file, view, data, lang);
                }
            }
        });
    });
}

fn group_header(ui: &mut Ui<'_>, path: &Path, group: &Group, data: &mut Data, lang: Lang) {
    let t = ui.theme();
    let mut clicked = false;
    ui.row()
        .w_fill()
        .px(metrics::INSET_TIGHT_X)
        .py(1.0)
        .gap(metrics::GAP_ROW)
        .items_center()
        .rounded_sm()
        .bg(t.muted)
        .children(|ui| {
            ui.icon(IconName::ChevronDown)
                .size(metrics::ICON_SM)
                .text_color(t.muted_foreground);
            ui.text(lang.pick(group.title_zh, group.title_en))
                .text_sm()
                .font_semibold();
            ui.text(group.files.len())
                .text_sm()
                .muted()
                .tabular_nums(true);
            ui.spacer();
            clicked = ui
                .button(lang.pick(group.action_zh, group.action_en))
                .small()
                .link()
                .clicked();
        });
    if clicked {
        let paths: Vec<_> = group
            .files
            .iter()
            .map(|file| std::path::PathBuf::from(&file.path))
            .collect();
        let kind = if group.conflicts {
            TaskKind::MarkResolved { paths }
        } else if group.side == Side::Staged {
            TaskKind::Unstage { paths }
        } else {
            TaskKind::Stage { paths }
        };
        let label = lang.pick(group.action_zh, group.action_en);
        submit(ui, data, kind, path, label);
    }
}

fn file_row(
    ui: &mut Ui<'_>,
    path: &Path,
    group: &Group,
    file: &FileRow,
    view: &mut ChangesState<'_>,
    data: &mut Data,
    lang: Lang,
) {
    let t = ui.theme();
    let selected = view
        .selected
        .as_ref()
        .is_some_and(|(sel, side)| *sel == file.path && *side == group.side && !group.conflicts);
    let mut mark = group.side == Side::Staged;
    let before = mark;
    let mut discard = false;
    let (_, response) = ui
        .row()
        .w_fill()
        .px(metrics::INSET_TIGHT_X)
        .py(metrics::PAD_LIST_Y)
        .gap(metrics::GAP_ROW)
        .items_center()
        .rounded_sm()
        .bg(row_fill(&t, selected))
        .hover(|style| style.bg(t.muted))
        .children_with_response(|ui| {
            ui.checkbox(&mut mark, "")
                .aria_label(if group.side == Side::Staged {
                    lang.pick("取消暂存", "Unstage")
                } else {
                    lang.pick("暂存", "Stage")
                });
            ui.text(file.kind.letter().to_string())
                .mono()
                .font_semibold()
                .text_color(change_color(&t, file.kind))
                .w(metrics::COL_LETTER);
            let (dir, name) = split_path(&file.path);
            file_label(ui, dir, name);
            if file.binary {
                chip(ui, lang.pick("二进制", "Binary"), t.muted_foreground);
            }
        });
    ui.context_menu(&response).children(|ui| {
        discard = ui
            .menu_item(lang.pick("丢弃更改", "Discard changes"))
            .icon(IconName::Eraser)
            .danger()
            .clicked();
        if ui
            .menu_item(lang.pick("复制路径", "Copy path"))
            .icon(IconName::Copy)
            .clicked()
        {
            ui.copy_text(&file.path);
        }
    });
    if response.clicked() && !group.conflicts {
        *view.selected = Some((file.path.clone(), group.side));
    }
    if mark != before {
        // The checkbox flipped: stage, unstage or resolve this file.
        let target = std::path::PathBuf::from(&file.path);
        let (kind, label) = if group.conflicts {
            (
                TaskKind::MarkResolved {
                    paths: vec![target],
                },
                lang.pick("标记已解决", "Mark resolved"),
            )
        } else if group.side == Side::Staged {
            (
                TaskKind::Unstage {
                    paths: vec![target],
                },
                lang.pick("取消暂存", "Unstage"),
            )
        } else {
            (
                TaskKind::Stage {
                    paths: vec![target],
                },
                lang.pick("暂存", "Stage"),
            )
        };
        submit(ui, data, kind, path, label);
    }
    if discard {
        let target = std::path::PathBuf::from(&file.path);
        let (tracked, untracked) = if group.side == Side::Untracked {
            (Vec::new(), vec![target])
        } else {
            (vec![target], Vec::new())
        };
        submit(
            ui,
            data,
            TaskKind::Discard { tracked, untracked },
            path,
            lang.pick("丢弃更改", "Discard changes"),
        );
    }
}

/// The status color of a change.
fn change_color(t: &Theme, kind: ChangeKind) -> Color {
    match kind {
        ChangeKind::Added => t.success,
        ChangeKind::Modified => t.warning,
        ChangeKind::Deleted | ChangeKind::Conflicted => t.danger,
        ChangeKind::Renamed | ChangeKind::Copied => theme::info(t),
        ChangeKind::Typechange => t.muted_foreground,
        ChangeKind::Untracked => t.muted_foreground,
    }
}

/// Splits `src/main.rs` into (`src/`, `main.rs`) for [`file_label`].
fn split_path(path: &str) -> (&str, &str) {
    match path.rfind('/') {
        Some(at) => (&path[..=at], &path[at + 1..]),
        None => ("", path),
    }
}

// ---- diff ----

fn diff_panel(
    ui: &mut Ui<'_>,
    path: &Path,
    groups: &[Group],
    view: &mut ChangesState<'_>,
    data: &mut Data,
    lang: Lang,
) {
    let t = ui.theme();
    let Some((selected, side)) = view.selected.clone() else {
        ui.container(panel(&t)).fill().children(|ui| {
            ui.column().fill().center().children(|ui| {
                ui.empty(lang.pick("选择一个文件", "Choose a file"))
                    .icon(IconName::FileDiff)
                    .description(lang.pick(
                        "在左侧选择一个改动文件，这里会显示它的差异。",
                        "Pick a changed file on the left to see its diff here.",
                    ))
                    .children(|_| {});
            });
        });
        return;
    };
    // Conflicted files get resolution controls instead of a plain diff.
    if groups
        .iter()
        .any(|group| group.conflicts && group.files.iter().any(|file| file.path == selected))
    {
        conflict_panel(ui, path, &selected, data, lang);
        return;
    }
    data.load_diff(path, &selected, side);
    let diff = data.diff(path, &selected, side);
    let (dir, name) = split_path(&selected);
    ui.container(panel(&t)).fill().children(|ui| {
        let compact = ui.available_width() < 500.0;
        ui.row()
            .items_center()
            .w_fill()
            .px(metrics::PAD_X)
            .py(metrics::PAD_HEAD_Y)
            .gap(metrics::GAP_ROW)
            .children(|ui| {
                ui.row()
                    .w_fill()
                    .min_w(0.0)
                    .gap(metrics::GAP_ROW)
                    .items_center()
                    .children(|ui| {
                        if !compact {
                            icon_tile(ui, IconName::FileDiff, t.accent, metrics::TILE);
                        }
                        file_label(ui, dir, name);
                        if let Some(diff) = &diff {
                            chip(ui, format_args!("+{}", diff.additions), t.success);
                            chip(ui, format_args!("−{}", diff.deletions), t.danger);
                        }
                    });
                ui.row().gap(5.0).items_center().children(|ui| {
                    ui.segmented(&mut *view.diff_view)
                        .small()
                        .aria_label(lang.pick("差异视图", "Diff view"))
                        .children(|group| {
                            group.item(DiffView::Unified, lang.pick("统一", "Unified"));
                            group.item(DiffView::Split, lang.pick("分栏", "Split"));
                        });
                    let whitespace = lang.pick("忽略空白", "Ignore whitespace");
                    if ui
                        .button(whitespace)
                        .icon(IconName::Filter)
                        .icon_only()
                        .small()
                        .ghost()
                        .tooltip(whitespace)
                        .clicked()
                    {
                        *view.ignore_whitespace = !*view.ignore_whitespace;
                    }
                });
            });
        ui.separator();
        ui.key((&selected, side), |ui| {
            diff_body(ui, diff, *view.diff_view, *view.ignore_whitespace, lang);
        });
    });
}

fn diff_body(
    ui: &mut Ui<'_>,
    diff: Option<&FileDiff>,
    view: DiffView,
    ignore_whitespace: bool,
    lang: Lang,
) {
    let Some(diff) = diff else {
        ui.column().fill().center().children(|ui| {
            ui.empty(lang.pick("无法读取差异", "Diff unavailable"))
                .icon(IconName::FileDiff)
                .children(|_| {});
        });
        return;
    };
    if diff.binary {
        ui.column().fill().center().children(|ui| {
            ui.empty(lang.pick("二进制文件", "Binary file"))
                .icon(IconName::File)
                .description(lang.pick(
                    "二进制文件不显示差异。",
                    "Binary files have no textual diff.",
                ))
                .children(|_| {});
        });
        return;
    }
    let rows = diffview::parse(&diff.text, ignore_whitespace);
    if rows.is_empty() {
        ui.column().fill().center().children(|ui| {
            ui.empty(lang.pick("没有差异", "No differences"))
                .icon(IconName::FileDiff)
                .children(|_| {});
        });
        return;
    }
    if view == DiffView::Split {
        diffview::headings(ui, lang.pick("之前", "Before"), lang.pick("之后", "After"));
    }
    ui.scroll().fill().min_h(0.0).gap(0.0).children(|ui| {
        diffview::render(ui, &rows, view == DiffView::Split);
    });
}

fn history_diff(
    ui: &mut Ui<'_>,
    file: &str,
    diff: Option<&FileDiff>,
    view: &mut DiffView,
    back: &mut bool,
    lang: Lang,
) {
    let t = ui.theme();
    ui.container(panel(&t)).fill().min_w(0.0).children(|ui| {
        ui.row()
            .w_fill()
            .items_center()
            .gap(metrics::GAP_ROW)
            .p(metrics::PAD_X)
            .children(|ui| {
                let label = lang.pick("返回历史", "Back to history");
                *back = ui
                    .button(label)
                    .icon(IconName::ChevronLeft)
                    .small()
                    .ghost()
                    .icon_only()
                    .tooltip(label)
                    .clicked();
                let (dir, name) = split_path(file);
                ui.row()
                    .w_fill()
                    .min_w(0.0)
                    .overflow_hidden()
                    .children(|ui| file_label(ui, dir, name));
                ui.segmented(view)
                    .small()
                    .aria_label(lang.pick("差异视图", "Diff view"))
                    .children(|group| {
                        group.item(DiffView::Unified, lang.pick("统一", "Unified"));
                        group.item(DiffView::Split, lang.pick("分栏", "Split"));
                    });
            });
        ui.separator();
        diff_body(ui, diff, *view, false, lang);
    });
}

/// The resolution controls of a conflicted file.
fn conflict_panel(ui: &mut Ui<'_>, path: &Path, file: &str, data: &mut Data, lang: Lang) {
    let t = ui.theme();
    let (dir, name) = split_path(file);
    ui.container(panel(&t)).fill().children(|ui| {
        ui.row()
            .items_center()
            .w_fill()
            .px(metrics::PAD_X)
            .py(metrics::PAD_HEAD_Y)
            .gap(metrics::GAP_ROW)
            .children(|ui| {
                icon_tile(ui, IconName::Alert, t.danger, metrics::TILE);
                file_label(ui, dir, name);
                chip(ui, lang.pick("冲突", "Conflict"), t.danger);
            });
        ui.separator();
        ui.scroll().fill().min_h(0.0).children(|ui| {
            // The worktree copy carries the conflict markers; show it so the
            // user can edit before marking the file resolved.
            if let Ok(text) = std::fs::read_to_string(path.join(file)) {
                for line in text.lines().take(500) {
                    let marker = line.starts_with("<<<<<<<")
                        || line.starts_with("=======")
                        || line.starts_with(">>>>>>>")
                        || line.starts_with("|||||||");
                    ui.text(line).mono().text_sm().text_color(if marker {
                        t.danger
                    } else {
                        t.foreground
                    });
                }
            }
            ui.row()
                .w_fill()
                .gap(metrics::GAP_BLOCK)
                .px(metrics::PAD_X)
                .py(6.0)
                .children(|ui| {
                    ui.spacer();
                    let target = std::path::PathBuf::from(file);
                    if ui
                        .button(lang.pick("采用我方", "Use ours"))
                        .outline()
                        .small()
                        .clicked()
                    {
                        submit(
                            ui,
                            data,
                            TaskKind::ResolveOurs {
                                paths: vec![target.clone()],
                            },
                            path,
                            lang.pick("采用我方", "Use ours"),
                        );
                    }
                    if ui
                        .button(lang.pick("采用对方", "Use theirs"))
                        .outline()
                        .small()
                        .clicked()
                    {
                        submit(
                            ui,
                            data,
                            TaskKind::ResolveTheirs {
                                paths: vec![target.clone()],
                            },
                            path,
                            lang.pick("采用对方", "Use theirs"),
                        );
                    }
                    if ui
                        .button(lang.pick("标记已解决", "Mark resolved"))
                        .primary()
                        .small()
                        .clicked()
                    {
                        submit(
                            ui,
                            data,
                            TaskKind::MarkResolved {
                                paths: vec![target],
                            },
                            path,
                            lang.pick("标记已解决", "Mark resolved"),
                        );
                    }
                });
        });
    });
}

// ---- history ----

/// The commit graph and the history under it. Clicking a commit opens its
/// detail beside the graph; clicking a changed file there shows that file's
/// diff for the commit.
fn history(ui: &mut Ui<'_>, path: &Path, state: &mut RepoState, data: &mut Data, lang: Lang) {
    let show_branches = state.branch_panel == Some(RepoTab::History);
    let selected = state.selected_commit.clone();
    let selected_file = state.selected_commit_file.clone();
    let available = ui.available_width();
    let wide = available >= metrics::PANE_GRAPH_MIN + metrics::PANE_DETAIL_MIN + 12.0;
    let has_details = !show_branches && selected.is_some();
    let RepoState {
        history_width,
        collapsed,
        commit_filter,
        diff_view,
        ..
    } = state;
    // Fill the caches the detail pane reads before borrowing them below.
    if has_details && let Some(oid) = &selected {
        data.load_commit_detail(path, oid);
        data.load_commit_stats(path, oid);
        data.load_commit_branches(path, oid);
        if let Some(file) = &selected_file {
            data.load_commit_file_diff(path, oid, file);
        }
    }
    data.load_history(path);
    let entries = data.history(path);
    let detail = selected
        .as_deref()
        .filter(|_| has_details)
        .and_then(|oid| data.commit_detail(path, oid));
    let file_diff = match (&selected, &selected_file) {
        (Some(oid), Some(file)) => data.commit_file_diff(path, oid, file),
        _ => None,
    };
    let entry_refs: &[String] = selected
        .as_deref()
        .and_then(|oid| entries.iter().find(|entry| entry.oid == oid))
        .map_or(&[], |entry| entry.refs.as_slice());
    let stats: &[(PathBuf, usize, usize)] = selected
        .as_deref()
        .map_or(&[], |oid| data.commit_stats(path, oid));
    let containing: &[String] = selected
        .as_deref()
        .map_or(&[], |oid| data.commit_branches(path, oid));
    // The filter narrows the graph to matching commits (message, hash, author).
    let needle = commit_filter.trim().to_lowercase();
    let owned: Vec<CommitEntry>;
    let visible: &[CommitEntry] = if needle.is_empty() {
        entries
    } else {
        owned = entries
            .iter()
            .filter(|entry| {
                entry.summary.to_lowercase().contains(&needle)
                    || entry.oid.contains(&needle)
                    || entry.author.to_lowercase().contains(&needle)
            })
            .cloned()
            .collect();
        &owned
    };
    let rows = graph::layout(visible);
    let lanes = graph::lanes(&rows);
    let t = ui.theme();
    let head_oid = data
        .snapshots
        .get(path)
        .and_then(|snapshot| snapshot.last_commit.as_ref())
        .map(|commit| commit.oid.clone());

    // Clicks land in these and are applied once the borrows above end.
    let picked = Cell::new(None::<String>);
    let picked_file = Cell::new(None::<String>);
    let picked_commit = Cell::new(None::<String>);
    let mut closed = false;
    let mut back = false;
    let (active, preview) = (
        selected.as_deref(),
        selected_file.as_deref().filter(|_| has_details),
    );
    let mut graph_pane = |ui: &mut Ui<'_>| {
        if let Some(file) = preview {
            ui.key((active, file), |ui| {
                history_diff(ui, file, file_diff, diff_view, &mut back, lang)
            });
            return;
        }
        let compact = ui.available_width() < 540.0;
        let row_height = if compact { 30.0 } else { graph::ROW_H } * t.text_scale;
        ui.container(panel(&t)).fill().children(|ui| {
            ui.row()
                .w_fill()
                .px(metrics::PAD_X)
                .py(metrics::PAD_TITLE_Y)
                .gap(metrics::GAP_ROW)
                .items_center()
                .children(|ui| {
                    ui.text_input(commit_filter)
                        .placeholder(lang.pick("按说明或提交号筛选", "Filter by message or hash"))
                        .icon(IconName::Search)
                        .small()
                        .w_fill();
                    chip(
                        ui,
                        lang.text(
                            format_args!("{} 次提交", rows.len()),
                            format_args!("{} commits", rows.len()),
                        ),
                        t.accent,
                    );
                });
            ui.separator();
            ui.row()
                .w_fill()
                .px(metrics::PAD_X)
                .py(metrics::PAD_HEAD_Y)
                .gap(metrics::GAP_BLOCK)
                .bg(t.muted)
                .items_center()
                .children(|ui| {
                    ui.text(lang.pick("图谱", "Graph"))
                        .text_sm()
                        .font_medium()
                        .muted()
                        .w(graph::width(lanes));
                    ui.text(lang.pick("提交信息", "Commit message"))
                        .text_sm()
                        .font_medium()
                        .muted()
                        .w_fill()
                        .truncate();
                    ui.text(if compact {
                        lang.pick("作者 / 时间", "Author / time")
                    } else {
                        lang.pick("作者", "Author")
                    })
                    .text_sm()
                    .font_medium()
                    .muted()
                    .w(metrics::COL_AUTHOR)
                    .truncate();
                    if !compact {
                        ui.text(lang.pick("时间", "Time"))
                            .text_sm()
                            .font_medium()
                            .muted()
                            .w(metrics::COL_AUTHOR);
                    }
                    ui.text(lang.pick("哈希", "Hash"))
                        .text_sm()
                        .font_medium()
                        .muted()
                        .w(metrics::COL_HASH);
                });
            if rows.is_empty() {
                ui.column().fill().center().children(|ui| {
                    ui.empty(if needle.is_empty() {
                        lang.pick("还没有提交", "No commits yet")
                    } else {
                        lang.pick("没有匹配的提交", "No matching commits")
                    })
                    .icon(IconName::History)
                    .children(|_| {});
                });
                return;
            }
            ui.scroll().fill().min_h(0.0).children(|ui| {
                for row in &rows {
                    commit_row(
                        ui,
                        row,
                        lanes,
                        head_oid.as_deref(),
                        selected.as_deref(),
                        compact,
                        row_height,
                        &picked,
                        lang,
                    );
                }
            });
        });
    };

    if let Some(detail) = detail {
        let mut detail_pane = |ui: &mut Ui<'_>| {
            commit_detail_panel(
                ui,
                detail,
                entry_refs,
                containing,
                stats,
                selected_file.as_deref(),
                collapsed,
                &picked_file,
                &picked_commit,
                &mut closed,
                lang,
            );
        };
        if wide && (preview.is_none() || available >= metrics::PANE_DETAIL_MIN + 590.0) {
            ui.resizable(history_width)
                .size_second()
                .min(metrics::PANE_DETAIL_MIN)
                .min_rest(metrics::PANE_GRAPH_MIN)
                .max(metrics::PANE_DETAIL_MAX)
                .first(graph_pane)
                .second(detail_pane);
        } else if preview.is_some() {
            graph_pane(ui);
        } else {
            detail_pane(ui);
        }
    } else {
        graph_pane(ui);
    }

    if let Some(oid) = picked_commit.take().or_else(|| picked.take()) {
        state.selected_commit = Some(oid);
        state.selected_commit_file = None;
        state.collapsed.clear();
        state.branch_panel = None;
    }
    if let Some(file) = picked_file.take() {
        state.selected_commit_file = Some(file);
    }
    if closed {
        state.selected_commit = None;
    }
    if back || closed {
        state.selected_commit_file = None;
    }
}

/// One commit: its place in the graph, its references, message and author.
/// Clicking the row opens the commit's detail.
#[allow(clippy::too_many_arguments, reason = "one value per column of the row")]
fn commit_row(
    ui: &mut Ui<'_>,
    row: &graph::Row<'_>,
    lanes: usize,
    head_oid: Option<&str>,
    selected: Option<&str>,
    compact: bool,
    row_height: f32,
    picked: &Cell<Option<String>>,
    lang: Lang,
) {
    let t = ui.theme();
    let commit: &CommitEntry = row.commit;
    let active = selected == Some(commit.oid.as_str());
    let hover = t.muted.alpha(0.5);
    let (_, response) = ui
        .row()
        .w_fill()
        .h(row_height)
        .px(metrics::PAD_X)
        .gap(metrics::GAP_BLOCK)
        .items_center()
        .bg(row_fill(&t, active))
        .hover(|style| style.bg(hover))
        .children_with_response(|ui| {
            graph::draw(ui, row, lanes, row_height);
            ui.row()
                .w_fill()
                .min_w(0.0)
                .gap(4.0)
                .items_center()
                .overflow_hidden()
                .children(|ui| {
                    ui.text(commit.summary.as_str())
                        .text_sm()
                        .font_medium()
                        .w_fill()
                        .truncate();
                    let label = commit.refs.first().map(|name| ref_label(name)).or_else(|| {
                        (head_oid == Some(commit.oid.as_str()))
                            .then(|| ("HEAD".to_owned(), RefKind::Head))
                    });
                    if let Some((name, kind)) = label {
                        ui.row()
                            .max_w(if compact { 66.0 } else { 124.0 })
                            .overflow_hidden()
                            .children(|ui| chip(ui, name, ref_color(&t, kind)));
                    }
                });
            ui.column().w(metrics::COL_AUTHOR).gap(2.0).children(|ui| {
                ui.row().gap(4.0).items_center().children(|ui| {
                    avatar(ui, commit.author.as_str(), metrics::AVATAR);
                    ui.text(commit.author.as_str()).text_sm().muted().truncate();
                });
                if compact {
                    ui.text(data::when_abs(commit.time, lang))
                        .text_sm()
                        .muted()
                        .truncate();
                }
            });
            if !compact {
                ui.text(data::when_abs(commit.time, lang))
                    .text_sm()
                    .muted()
                    .w(metrics::COL_AUTHOR);
            }
            ui.text(commit.oid.chars().take(7).collect::<String>())
                .text_sm()
                .mono()
                .muted()
                .w(metrics::COL_HASH);
        });
    if response.clicked() {
        picked.set(Some(commit.oid.clone()));
    }
}

/// Splits "gsxhnd <gsxhnd@gmail.com>" into the name and the email.
fn split_author(author: &str) -> (&str, &str) {
    match author.split_once(" <") {
        Some((name, email)) => (name, email.trim_end_matches('>')),
        None => (author, ""),
    }
}

/// A directory of the changed-file tree. A directory whose only content is one
/// subdirectory joins it in one row ("upstream / shanghai"), the way winc
/// compresses single-child chains.
struct DirNode {
    path: String,
    /// The path components shown on the directory's row.
    parts: Vec<String>,
    dirs: Vec<DirNode>,
    /// (full path, file name, additions, deletions).
    files: Vec<FileEntry>,
}

/// Builds the tree of the changed files.
fn build_tree(files: &[FileChange], stats: &[FileStat]) -> DirNode {
    let counts: HashMap<_, _> = stats
        .iter()
        .map(|(path, add, del)| (path, (*add, *del)))
        .collect();
    let mut root = DirNode {
        path: String::new(),
        parts: Vec::new(),
        dirs: Vec::new(),
        files: Vec::new(),
    };
    for file in files {
        let text = file.path.to_string_lossy();
        let (parent, name) = match text.rsplit_once('/') {
            Some((dir, name)) => (dir.to_owned(), name.to_owned()),
            None => (String::new(), text.into_owned()),
        };
        let mut level = &mut root;
        if !parent.is_empty() {
            let mut prefix = String::new();
            for part in parent.split('/') {
                if !prefix.is_empty() {
                    prefix.push('/');
                }
                prefix.push_str(part);
                let at = match level.dirs.iter().position(|dir| dir.path == prefix) {
                    Some(at) => at,
                    None => {
                        level.dirs.push(DirNode {
                            path: prefix.clone(),
                            parts: vec![part.to_owned()],
                            dirs: Vec::new(),
                            files: Vec::new(),
                        });
                        level.dirs.len() - 1
                    }
                };
                level = &mut level.dirs[at];
            }
        }
        let (additions, deletions) = counts.get(&file.path).copied().unwrap_or_default();
        level.files.push(FileEntry {
            path: file.path.to_string_lossy().into_owned(),
            name,
            kind: file.status,
            additions,
            deletions,
        });
    }
    compress(&mut root.dirs);
    root
}

/// Merges single-child directory chains into one row, deepest first.
fn compress(dirs: &mut [DirNode]) {
    for dir in dirs.iter_mut() {
        compress(&mut dir.dirs);
        while dir.files.is_empty() && dir.dirs.len() == 1 {
            let child = dir.dirs.remove(0);
            dir.path = child.path;
            dir.parts.extend(child.parts);
            dir.dirs = child.dirs;
            dir.files = child.files;
        }
    }
}

/// The rows of the changed-file tree: directories with a collapse chevron and
/// files with their per-file stats and change bar.
fn tree_rows(
    ui: &mut Ui<'_>,
    node: &DirNode,
    depth: usize,
    selected_file: Option<&str>,
    collapsed: &mut HashSet<String>,
    picked_file: &Cell<Option<String>>,
    lang: Lang,
) {
    let t = ui.theme();
    for dir in &node.dirs {
        let open = !collapsed.contains(&dir.path);
        let mut toggle = false;
        ui.row()
            .w_fill()
            .px(metrics::INSET_TIGHT_X)
            .py(1.5)
            .gap(4.0)
            .items_center()
            .rounded_sm()
            .hover(|style| style.bg(t.muted))
            .children(|ui| {
                ui.row().w(depth as f32 * 12.0).children(|_| {});
                let expand = lang.pick("展开或收起目录", "Expand or collapse");
                toggle = ui
                    .button("")
                    .icon(if open {
                        IconName::ChevronDown
                    } else {
                        IconName::ChevronRight
                    })
                    .icon_only()
                    .small()
                    .ghost()
                    .tooltip(expand)
                    .clicked();
                ui.icon(IconName::Folder)
                    .size(metrics::ICON_SM)
                    .text_color(t.muted_foreground);
                ui.text(dir.parts.join(" / "))
                    .text_sm()
                    .muted()
                    .w_fill()
                    .truncate();
            });
        if toggle {
            if open {
                collapsed.insert(dir.path.clone());
            } else {
                collapsed.remove(&dir.path);
            }
        }
        if open {
            for file in &dir.files {
                file_stat_row(ui, file, depth + 1, selected_file, picked_file);
            }
            tree_rows(
                ui,
                dir,
                depth + 1,
                selected_file,
                collapsed,
                picked_file,
                lang,
            );
        }
    }
}

/// One changed file of the tree, with its Git status and line counts.
struct FileEntry {
    path: String,
    name: String,
    kind: ChangeKind,
    additions: usize,
    deletions: usize,
}

/// One changed file: its kind letter, name, per-file stats and change bar.
fn file_stat_row(
    ui: &mut Ui<'_>,
    file: &FileEntry,
    depth: usize,
    selected_file: Option<&str>,
    picked_file: &Cell<Option<String>>,
) {
    let FileEntry {
        path,
        name,
        kind,
        additions,
        deletions,
    } = file;
    let t = ui.theme();
    let active = selected_file == Some(path.as_str());
    let (_, response) = ui
        .row()
        .w_fill()
        .px(metrics::INSET_TIGHT_X)
        .py(1.5)
        .gap(5.0)
        .items_center()
        .rounded_sm()
        .bg(row_fill(&t, active))
        .hover(|style| style.bg(t.muted))
        .children_with_response(|ui| {
            ui.row().w(depth as f32 * 12.0).children(|_| {});
            let ext = name.rsplit_once('.').map_or("", |(_, ext)| ext);
            let (glyph, color) = match ext {
                "rs" => ("Rs", theme::info(&t)),
                "ts" | "tsx" | "js" | "jsx" => ("TS", theme::info(&t)),
                "java" => ("Jv", t.warning),
                "go" => ("Go", theme::info(&t)),
                "py" => ("Py", t.warning),
                _ => ("", t.muted_foreground),
            };
            if glyph.is_empty() {
                ui.icon(IconName::File)
                    .size(metrics::ICON_SM)
                    .text_color(t.muted_foreground);
            } else {
                ui.text(glyph)
                    .text_sm()
                    .font_bold()
                    .text_color(color)
                    .w(16.0);
            }
            ui.text(kind.letter())
                .text_sm()
                .mono()
                .text_color(change_color(&t, *kind));
            ui.text(name).text_sm().mono().w_fill().truncate();
            if *additions > 0 {
                ui.text(format_args!("+{additions}"))
                    .text_sm()
                    .mono()
                    .text_color(t.success);
            }
            if *deletions > 0 {
                ui.text(format_args!("−{deletions}"))
                    .text_sm()
                    .mono()
                    .text_color(t.danger);
            }
            change_bar(ui, *additions, *deletions);
        });
    if response.clicked() {
        picked_file.set(Some(path.clone()));
    }
}

/// The detail beside the graph, in the shape winc's commit panel takes:
/// summary, branches, author, dates, parents, containing branches, and the
/// changed files as a tree with per-file statistics and change bars.
#[allow(
    clippy::too_many_arguments,
    reason = "one value per part of the detail"
)]
fn commit_detail_panel(
    ui: &mut Ui<'_>,
    detail: &CommitDetail,
    refs: &[String],
    containing: &[String],
    stats: &[(PathBuf, usize, usize)],
    selected_file: Option<&str>,
    collapsed: &mut HashSet<String>,
    picked_file: &Cell<Option<String>>,
    picked_commit: &Cell<Option<String>>,
    closed: &mut bool,
    lang: Lang,
) {
    let t = ui.theme();
    ui.container(panel(&t)).fill().children(|ui| {
        ui.row()
            .w_fill()
            .px(metrics::PAD_X)
            .py(metrics::PAD_TITLE_Y)
            .gap(metrics::GAP_ROW)
            .items_center()
            .children(|ui| {
                icon_tile(ui, IconName::History, t.accent, metrics::TILE);
                ui.text(detail.oid.chars().take(7).collect::<String>())
                    .font_semibold()
                    .mono()
                    .truncate();
                let copy = lang.pick("复制哈希", "Copy hash");
                if ui
                    .button("")
                    .icon(IconName::Copy)
                    .icon_only()
                    .small()
                    .ghost()
                    .tooltip(copy)
                    .clicked()
                {
                    ui.copy_text(&detail.oid);
                }
                ui.spacer();
                let close = lang.pick("关闭详情", "Close details");
                if ui
                    .button("")
                    .icon(IconName::Close)
                    .icon_only()
                    .small()
                    .ghost()
                    .tooltip(close)
                    .clicked()
                {
                    *closed = true;
                }
            });
        ui.separator();
        ui.scroll()
            .fill()
            .min_h(0.0)
            .p(metrics::PAD_X)
            .gap(6.0)
            .children(|ui| {
                ui.text(detail.summary.as_str()).font_semibold().w_fill();
                let body = detail
                    .message
                    .trim()
                    .strip_prefix(detail.summary.as_str())
                    .map_or(detail.message.trim(), str::trim);
                if !body.is_empty() {
                    ui.text(body).text_sm().w_fill();
                }
                // Branch chips: the decorations of the commit (winc's "main · origin").
                if !refs.is_empty() {
                    ui.row().w_fill().gap(4.0).overflow_hidden().children(|ui| {
                        for name in refs {
                            let (label, kind) = ref_label(name);
                            chip(ui, label, ref_color(&t, kind));
                        }
                    });
                }
                // Author with avatar, then the mail address.
                let (author, email) = split_author(&detail.author);
                ui.row()
                    .w_fill()
                    .gap(metrics::GAP_ROW)
                    .items_center()
                    .children(|ui| {
                        avatar(ui, author, 22.0);
                        ui.text(author).text_sm().font_medium().truncate();
                        if !email.is_empty() {
                            ui.text(email).text_sm().muted().truncate();
                        }
                    });
                if detail.committer != detail.author {
                    ui.text(format!(
                        "{}: {}",
                        lang.pick("提交者", "Committer"),
                        detail.committer
                    ))
                    .text_sm()
                    .muted()
                    .w_fill();
                }
                ui.row()
                    .w_fill()
                    .gap(metrics::GAP_ROW)
                    .items_center()
                    .children(|ui| {
                        ui.text(data::when_abs(detail.time, lang)).text_sm();
                        ui.text(data::when(detail.time, lang)).text_sm().muted();
                    });
                // Parents jump to their commit.
                if !detail.parents.is_empty() {
                    ui.row()
                        .w_fill()
                        .gap(metrics::GAP_ROW)
                        .items_center()
                        .children(|ui| {
                            ui.text(lang.pick("父提交", "Parents"))
                                .text_sm()
                                .muted()
                                .w(metrics::COL_LABEL);
                            for oid in &detail.parents {
                                let short: String = oid.chars().take(7).collect();
                                if ui.button(short.as_str()).small().link().clicked() {
                                    picked_commit.set(Some(oid.clone()));
                                }
                            }
                        });
                }
                // Branches that contain the commit.
                if !containing.is_empty() {
                    ui.row()
                        .w_fill()
                        .gap(metrics::GAP_ROW)
                        .items_center()
                        .children(|ui| {
                            ui.text(lang.pick("所在分支", "On branches"))
                                .text_sm()
                                .muted()
                                .w(metrics::COL_LABEL);
                            ui.text(containing.join(" · ")).text_sm().w_fill();
                        });
                }
                ui.separator();
                // Totals over the change set.
                let (additions, deletions) = stats
                    .iter()
                    .fold((0, 0), |(a, d), (_, add, del)| (a + add, d + del));
                ui.row().w_fill().gap(6.0).items_center().children(|ui| {
                    ui.text(lang.text(
                        format_args!("改变了 {} 个文件", detail.files.len()),
                        format_args!("{} files changed", detail.files.len()),
                    ))
                    .text_sm()
                    .font_semibold();
                    ui.text(format_args!("+{additions}"))
                        .text_sm()
                        .mono()
                        .text_color(t.success);
                    ui.text(format_args!("−{deletions}"))
                        .text_sm()
                        .mono()
                        .text_color(t.danger);
                });
                // The change tree, then the diff of the selected file.
                let root = build_tree(&detail.files, stats);
                for file in &root.files {
                    file_stat_row(ui, file, 0, selected_file, picked_file);
                }
                tree_rows(ui, &root, 0, selected_file, collapsed, picked_file, lang);
            });
    });
}

/// How a decoration label is displayed.
#[derive(Clone, Copy, PartialEq)]
enum RefKind {
    Head,
    Branch,
    Tag,
}

/// Turns a git decoration into its label: `refs/heads/main` → `main`, and a
/// tag's bare name gets the `tag` prefix the color check expects.
fn ref_label(name: &str) -> (String, RefKind) {
    if name == "HEAD" {
        return ("HEAD".to_owned(), RefKind::Head);
    }
    if let Some(short) = name.strip_prefix("refs/heads/") {
        return (short.to_owned(), RefKind::Branch);
    }
    if let Some(short) = name.strip_prefix("refs/remotes/") {
        return (short.to_owned(), RefKind::Branch);
    }
    if let Some(short) = name.strip_prefix("tag ") {
        return (short.to_owned(), RefKind::Tag);
    }
    (name.to_owned(), RefKind::Tag)
}

/// The color of a branch or tag label.
fn ref_color(t: &Theme, kind: RefKind) -> Color {
    match kind {
        RefKind::Head => t.accent,
        RefKind::Tag => theme::gold_text(t),
        RefKind::Branch => theme::info(t),
    }
}

// ---- branches ----

/// Branches, tags, remotes and stashes, with the actions that change them.
fn branches(ui: &mut Ui<'_>, path: &Path, state: &mut RepoState, data: &mut Data, lang: Lang) {
    data.load_refs(path);
    let mut actions: Vec<(TaskKind, String)> = Vec::new();
    let Some(refs) = data.refs(path) else {
        return;
    };
    let t = ui.theme();
    let filter = state.branch_filter.trim().to_lowercase();
    let keep = |text: &str| filter.is_empty() || text.to_lowercase().contains(&filter);
    ui.container(panel(&t)).fill().min_w(0.0).children(|ui| {
        ui.row()
            .w_fill()
            .p(metrics::PAD_X)
            .gap(metrics::GAP_ROW)
            .items_center()
            .children(|ui| {
                ui.text_input(&mut state.branch_filter)
                    .placeholder(lang.pick("分支或标签", "Branch or tag"))
                    .icon(IconName::Search)
                    .small()
                    .w_fill();
                let new_branch = lang.pick("新建分支", "New branch");
                if ui
                    .button(new_branch)
                    .icon(IconName::Plus)
                    .icon_only()
                    .small()
                    .ghost()
                    .tooltip(new_branch)
                    .clicked()
                {
                    state.branch_name.clear();
                    state.branch_start.clear();
                    ui.open_dialog(NEW_BRANCH);
                }
            });
        ui.separator();
        ui.scroll()
            .fill()
            .min_h(0.0)
            .p(2.0)
            .gap(2.0)
            .children(|ui| {
                let locals: Vec<_> = refs
                    .local_branches
                    .iter()
                    .filter(|branch| keep(&branch.name) || keep(&branch.summary))
                    .collect();
                section(
                    ui,
                    lang.pick("本地分支", "Local branches"),
                    locals.len(),
                    lang,
                );
                for branch in &locals {
                    let name = branch.name.clone();
                    let is_head = branch.is_head;
                    ui.row()
                        .w_fill()
                        .px(metrics::PAD_X)
                        .py(metrics::PAD_HEAD_Y)
                        .gap(metrics::GAP_BLOCK)
                        .items_center()
                        .rounded_sm()
                        .hover(|style| style.bg(t.muted))
                        .children(|ui| {
                            ui.icon(IconName::GitBranch)
                                .size(metrics::ICON_MD)
                                .text_color(if is_head {
                                    t.accent
                                } else {
                                    t.muted_foreground
                                });
                            ui.text(name.as_str())
                                .text_sm()
                                .font_medium()
                                .w_fill()
                                .truncate();
                            if is_head {
                                ui.icon(IconName::Check)
                                    .size(metrics::ICON_SM)
                                    .text_color(t.accent);
                            }
                            if !is_head
                                && ui
                                    .button(lang.pick("检出", "Check out"))
                                    .small()
                                    .link()
                                    .clicked()
                            {
                                actions.push((
                                    TaskKind::SwitchBranch {
                                        name: name.clone(),
                                        create_from: None,
                                    },
                                    name.to_owned(),
                                ));
                            }
                            if !is_head
                                && ui
                                    .button(lang.pick("删除", "Delete"))
                                    .small()
                                    .link()
                                    .clicked()
                            {
                                actions.push((
                                    TaskKind::DeleteBranch {
                                        name: name.clone(),
                                        force: false,
                                    },
                                    name.to_owned(),
                                ));
                            }
                        });
                }

                let remote_branches: Vec<_> = refs
                    .remote_branches
                    .iter()
                    .filter(|branch| keep(&branch.name) || keep(&branch.summary))
                    .collect();
                section(
                    ui,
                    lang.pick("远程分支", "Remote branches"),
                    remote_branches.len(),
                    lang,
                );
                for branch in remote_branches.iter() {
                    let name = branch.name.clone();
                    ui.row()
                        .w_fill()
                        .px(metrics::PAD_X)
                        .py(metrics::PAD_HEAD_Y)
                        .gap(metrics::GAP_BLOCK)
                        .items_center()
                        .rounded_sm()
                        .hover(|style| style.bg(t.muted))
                        .children(|ui| {
                            ui.icon(IconName::Cloud)
                                .size(metrics::ICON_MD)
                                .text_color(t.muted_foreground);
                            ui.text(name.as_str()).text_sm().w_fill().truncate();
                            if ui
                                .button(lang.pick("检出", "Check out"))
                                .small()
                                .link()
                                .clicked()
                            {
                                // A remote branch checks out into a local branch of the
                                // same short name, created from the remote when missing.
                                let short = name.rsplit('/').next().unwrap_or(&name).to_owned();
                                actions.push((
                                    TaskKind::SwitchBranch {
                                        name: short,
                                        create_from: Some(name.clone()),
                                    },
                                    name.to_owned(),
                                ));
                            }
                        });
                }

                let tag_list: Vec<_> = refs.tags.iter().filter(|tag| keep(&tag.name)).collect();
                section(ui, lang.pick("标签", "Tags"), tag_list.len(), lang);
                for tag in tag_list.iter() {
                    let TagInfo { name, target, .. } = tag;
                    ui.row()
                        .w_fill()
                        .px(metrics::PAD_X)
                        .py(metrics::PAD_HEAD_Y)
                        .gap(metrics::GAP_BLOCK)
                        .items_center()
                        .rounded_sm()
                        .hover(|style| style.bg(t.muted))
                        .children(|ui| {
                            ui.icon(IconName::Tag)
                                .size(metrics::ICON_MD)
                                .text_color(theme::gold_text(&t));
                            ui.text(name.as_str()).text_sm().w_fill().truncate();
                            ui.text(target.chars().take(7).collect::<String>())
                                .text_sm()
                                .mono()
                                .muted();
                            if ui
                                .button(lang.pick("删除", "Delete"))
                                .small()
                                .link()
                                .clicked()
                            {
                                actions.push((
                                    TaskKind::DeleteTag { name: name.clone() },
                                    (name).to_owned(),
                                ));
                            }
                        });
                }

                let add_remote = lang.pick("添加远端", "Add remote");
                let remote_list: Vec<_> = refs
                    .remotes
                    .iter()
                    .filter(|remote| keep(&remote.name) || remote.url.as_deref().is_some_and(&keep))
                    .collect();
                section(ui, lang.pick("远端", "Remotes"), remote_list.len(), lang);
                for remote in &remote_list {
                    ui.row()
                        .w_fill()
                        .px(metrics::PAD_X)
                        .py(metrics::PAD_HEAD_Y)
                        .gap(metrics::GAP_BLOCK)
                        .items_center()
                        .rounded_sm()
                        .hover(|style| style.bg(t.muted))
                        .children(|ui| {
                            ui.icon(IconName::Cloud)
                                .size(metrics::ICON_MD)
                                .text_color(t.accent);
                            ui.text(remote.name.as_str()).mono().truncate();
                            ui.text(remote.url.as_deref().unwrap_or_default())
                                .text_sm()
                                .muted()
                                .w_fill()
                                .truncate();
                            if ui
                                .button(lang.pick("删除", "Delete"))
                                .small()
                                .link()
                                .clicked()
                            {
                                actions.push((
                                    TaskKind::RemoteRemove {
                                        name: remote.name.clone(),
                                    },
                                    remote.name.to_owned(),
                                ));
                            }
                        });
                }
                ui.row().w_fill().px(metrics::PAD_X).children(|ui| {
                    if ui
                        .button(add_remote)
                        .icon(IconName::Plus)
                        .small()
                        .ghost()
                        .clicked()
                    {
                        state.remote_name.clear();
                        state.remote_url.clear();
                        ui.open_dialog(NEW_REMOTE);
                    }
                });

                let stash_list: Vec<_> = refs
                    .stashes
                    .iter()
                    .filter(|stash| keep(&stash.message))
                    .collect();
                section(ui, lang.pick("贮藏", "Stashes"), stash_list.len(), lang);
                for stash in &stash_list {
                    ui.row()
                        .w_fill()
                        .px(metrics::PAD_X)
                        .py(metrics::PAD_HEAD_Y)
                        .gap(metrics::GAP_BLOCK)
                        .items_center()
                        .rounded_sm()
                        .hover(|style| style.bg(t.muted))
                        .children(|ui| {
                            ui.icon(IconName::Archive)
                                .size(metrics::ICON_MD)
                                .text_color(t.muted_foreground);
                            ui.text(format_args!("stash@{{{}}}", stash.index))
                                .mono()
                                .text_sm();
                            ui.text(stash.message.as_str())
                                .text_sm()
                                .muted()
                                .w_fill()
                                .truncate();
                            if ui.button(lang.pick("恢复", "Pop")).small().link().clicked() {
                                actions.push((
                                    TaskKind::StashPop { index: stash.index },
                                    stash.message.to_owned(),
                                ));
                            }
                            if ui
                                .button(lang.pick("删除", "Drop"))
                                .small()
                                .link()
                                .clicked()
                            {
                                actions.push((
                                    TaskKind::StashDrop { index: stash.index },
                                    stash.message.to_owned(),
                                ));
                            }
                        });
                }
            });
    });
    for (kind, label) in actions {
        submit(ui, data, kind, path, &label);
    }
}

/// A muted group heading with its count as a badge on the right, the way the
/// winc branch panel labels 本地 and 远程.
fn section(ui: &mut Ui<'_>, title: &str, count: usize, lang: Lang) {
    let t = ui.theme();
    ui.row()
        .w_fill()
        .px(metrics::PAD_X)
        .pt(8.0)
        .pb(2.0)
        .gap(metrics::GAP_ROW)
        .items_center()
        .children(|ui| {
            ui.text(title).text_sm().font_semibold().muted();
            if count == 0 {
                ui.text(lang.pick("（无）", "(none)")).text_sm().muted();
            }
            ui.spacer();
            chip(ui, count, t.muted_foreground);
        });
    ui.separator();
}

const NEW_BRANCH: &str = "repo-new-branch";
const NEW_REMOTE: &str = "repo-new-remote";

/// The dialogs of the branches page.
fn dialogs(ui: &mut Ui<'_>, path: &Path, state: &mut RepoState, data: &mut Data, lang: Lang) {
    ui.dialog(NEW_BRANCH)
        .title(lang.pick("新建分支", "New branch"))
        .children(|ui| {
            let submitted = ui
                .text_input(&mut state.branch_name)
                .placeholder(lang.pick("分支名称", "Branch name"))
                .autofocus()
                .submitted();
            ui.text_input(&mut state.branch_start)
                .placeholder(lang.pick("起点（留空为 HEAD）", "Start point (empty = HEAD)"));
            let ready = !state.branch_name.trim().is_empty();
            let (cancel, create) = ui
                .row()
                .w_fill()
                .gap(metrics::GAP_BLOCK)
                .items_center()
                .justify_end()
                .children(|ui| {
                    let cancel = ui.button(lang.pick("取消", "Cancel")).ghost().clicked();
                    let create = ui
                        .button(lang.pick("创建", "Create"))
                        .primary()
                        .disabled(!ready)
                        .clicked();
                    (cancel, create)
                });
            if cancel {
                ui.close_dialog(NEW_BRANCH);
            } else if (create || submitted) && ready {
                let name = std::mem::take(&mut state.branch_name).trim().to_owned();
                let start = state.branch_start.trim().to_owned();
                submit(
                    ui,
                    data,
                    TaskKind::SwitchBranch {
                        name,
                        create_from: Some(start),
                    },
                    path,
                    lang.pick("新建分支", "New branch"),
                );
                ui.close_dialog(NEW_BRANCH);
            }
        });
    ui.dialog(NEW_REMOTE)
        .title(lang.pick("添加远端", "Add remote"))
        .children(|ui| {
            let submitted = ui
                .text_input(&mut state.remote_name)
                .placeholder(lang.pick("远端名称，如 origin", "Remote name, e.g. origin"))
                .autofocus()
                .submitted();
            ui.text_input(&mut state.remote_url)
                .placeholder(lang.pick("仓库地址", "Repository URL"));
            let ready = !state.remote_name.trim().is_empty() && !state.remote_url.trim().is_empty();
            let (cancel, add) = ui
                .row()
                .w_fill()
                .gap(metrics::GAP_BLOCK)
                .items_center()
                .justify_end()
                .children(|ui| {
                    let cancel = ui.button(lang.pick("取消", "Cancel")).ghost().clicked();
                    let add = ui
                        .button(lang.pick("添加", "Add"))
                        .primary()
                        .disabled(!ready)
                        .clicked();
                    (cancel, add)
                });
            if cancel {
                ui.close_dialog(NEW_REMOTE);
            } else if (add || submitted) && ready {
                let name = std::mem::take(&mut state.remote_name).trim().to_owned();
                let url = std::mem::take(&mut state.remote_url).trim().to_owned();
                submit(
                    ui,
                    data,
                    TaskKind::RemoteAdd { name, url },
                    path,
                    lang.pick("添加远端", "Add remote"),
                );
                ui.close_dialog(NEW_REMOTE);
            }
        });
}

// ---- commit ----

/// Message inputs, amend checkbox and commit actions.
fn commit_panel(
    ui: &mut Ui<'_>,
    path: &Path,
    view: &mut ChangesState<'_>,
    data: &mut Data,
    lang: Lang,
) {
    let t = ui.theme();
    let ChangesState {
        commit_title,
        commit_body,
        amend,
        ..
    } = view;
    let (commit_title, commit_body, amend) =
        (&mut **commit_title, &mut **commit_body, &mut **amend);
    ui.container(panel(&t))
        .fill()
        .px(metrics::PAD_X)
        .py(6.0)
        .gap(5.0)
        .children(|ui| {
            let compact = ui.available_width() < 475.0;
            ui.row().w_fill().gap(7.0).items_center().children(|ui| {
                ui.icon(IconName::Edit)
                    .size(metrics::ICON_MD)
                    .text_color(t.accent);
                ui.text(lang.pick("提交信息", "Commit message"))
                    .font_semibold();
            });
            ui.text_input(commit_title)
                .placeholder(lang.pick("提交标题…", "Commit title…"))
                .w_fill();
            ui.textarea(commit_body)
                .multiline(2)
                .placeholder(lang.pick("提交说明…", "Commit message…"))
                .w_fill()
                .h_fill();
            let mut actions = None;
            ui.row()
                .w_fill()
                .gap(metrics::GAP_BLOCK)
                .items_center()
                .children(|ui| {
                    let amend_label = lang.pick("修补上次提交", "Amend the last commit");
                    let label = if compact {
                        lang.pick("修补", "Amend")
                    } else {
                        amend_label
                    };
                    ui.checkbox(amend, label)
                        .aria_label(amend_label)
                        .tooltip(amend_label);
                    ui.spacer();
                    if ui
                        .button(lang.pick("提交并推送", "Commit and push"))
                        .icon(IconName::Upload)
                        .small()
                        .outline()
                        .disabled(commit_title.trim().is_empty())
                        .clicked()
                    {
                        actions = Some(true);
                    }
                    if ui
                        .button(lang.pick("提交", "Commit"))
                        .icon(IconName::Check)
                        .small()
                        .primary()
                        .disabled(commit_title.trim().is_empty())
                        .clicked()
                    {
                        actions = Some(false);
                    }
                });
            if let Some(push) = actions {
                let mut message = commit_title.trim().to_owned();
                if !commit_body.trim().is_empty() {
                    message.push_str("\n\n");
                    message.push_str(commit_body.trim());
                }
                let label = if push {
                    lang.pick("提交并推送", "Commit and push")
                } else {
                    lang.pick("提交", "Commit")
                };
                submit(
                    ui,
                    data,
                    TaskKind::Commit {
                        message,
                        amend: *amend,
                        push,
                    },
                    path,
                    label,
                );
                commit_title.clear();
                commit_body.clear();
            }
        });
}
