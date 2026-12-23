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

mod branches;
mod commit;
mod dialogs;
mod history;

use branches::branches;
use commit::commit_panel;
use dialogs::dialogs;
use history::history;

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
    /// Dangerous action waiting for confirmation.
    pub confirm: Option<ConfirmAction>,
    pub signoff: bool,
    pub pending_commit: Option<u64>,
    pub history_branch: String,
    pub history_path: String,
    pub history_since: String,
    pub show_reflog: bool,
    pub draft_loaded: bool,
    pub compare_base: Option<String>,
    pub tag_name: String,
    pub branch_rename_from: String,
}

/// A destructive action that needs a second click.
#[derive(Clone)]
pub enum ConfirmAction {
    Discard {
        path: String,
        untracked: bool,
        staged: bool,
    },
    DeleteBranch {
        name: String,
        summary: String,
    },
    DeleteTag {
        name: String,
    },
    DropStash {
        index: usize,
        message: String,
    },
    RemoveRemote {
        name: String,
    },
    Abort,
    Reset {
        oid: String,
        mode: String,
    },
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
            confirm: None,
            signoff: false,
            pending_commit: None,
            history_branch: String::new(),
            history_path: String::new(),
            history_since: String::new(),
            show_reflog: false,
            draft_loaded: false,
            compare_base: None,
            tag_name: String::new(),
            branch_rename_from: String::new(),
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
    signoff: &'a mut bool,
    pending_commit: &'a mut Option<u64>,
    confirm: &'a mut Option<ConfirmAction>,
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
    data.mark_opened(path);
    if !state.draft_loaded {
        let draft = data.load_draft(path);
        if state.commit_title.is_empty() && state.commit_body.is_empty() {
            state.commit_title = draft.title;
            state.commit_body = draft.body;
            state.amend = draft.amend;
        }
        state.draft_loaded = true;
    }
    if let Some(id) = state.pending_commit
        && let Some(committed) = data.commit_outcomes.remove(&id)
    {
        state.pending_commit = None;
        if committed {
            state.commit_title.clear();
            state.commit_body.clear();
            state.amend = false;
            state.signoff = false;
            data.save_draft(path, "", "", false);
        }
    }
    let before = (
        state.commit_title.clone(),
        state.commit_body.clone(),
        state.amend,
    );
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
    if (&state.commit_title, &state.commit_body, state.amend) != (&before.0, &before.1, before.2) {
        data.save_draft(path, &state.commit_title, &state.commit_body, state.amend);
    }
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
                let terminal = lang.pick("在终端中打开", "Open in terminal");
                if ui
                    .button(terminal)
                    .icon(IconName::Terminal)
                    .icon_only()
                    .small()
                    .ghost()
                    .tooltip(terminal)
                    .clicked()
                    && !data.open_in_terminal(path)
                {
                    ui.toast(lang.pick(
                        "还没有配置终端：设置 → 外部工具。",
                        "No terminal configured yet: Settings → External tools.",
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
    old_path: Option<String>,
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
        signoff,
        pending_commit,
        confirm,
        ..
    } = state;
    let mut view = ChangesState {
        diff_view,
        ignore_whitespace,
        selected,
        commit_title,
        commit_body,
        amend,
        signoff,
        pending_commit,
        confirm,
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
                old_path: file
                    .old_path
                    .as_ref()
                    .map(|path| path.to_string_lossy().into_owned()),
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
                    old_path: None,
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
                        *view.confirm = Some(ConfirmAction::Abort);
                        ui.open_dialog("repo-confirm");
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
        let mut paths: Vec<_> = group
            .files
            .iter()
            .map(|file| std::path::PathBuf::from(&file.path))
            .collect();
        if group.side == Side::Staged {
            for file in &group.files {
                if let Some(old) = &file.old_path {
                    paths.push(std::path::PathBuf::from(old));
                }
            }
        }
        if group.conflicts
            && paths
                .iter()
                .any(|file| elk_core::ops::has_conflict_markers(path, file))
        {
            ui.toast(lang.pick(
                "还有文件包含冲突标记，先解决再全部标记。",
                "Some files still contain conflict markers.",
            ))
            .warning();
        } else {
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
        .is_some_and(|(sel, side)| *sel == file.path && (*side == group.side || group.conflicts));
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
        if group.side == Side::Untracked
            && ui
                .menu_item(lang.pick("加入 .gitignore", "Add to .gitignore"))
                .icon(IconName::File)
                .clicked()
        {
            let pattern = format!("/{}", file.path.replace(['\r', '\n'], ""));
            match elk_core::ops::gitignore_add(path, &pattern) {
                Ok(()) => data.refresh_repo(path),
                Err(err) => {
                    ui.toast(err.to_string()).danger();
                }
            }
        }
    });
    if response.clicked() {
        *view.selected = Some((file.path.clone(), group.side));
    }
    if mark != before {
        // The checkbox flipped: stage, unstage or resolve this file.
        let mut paths = vec![std::path::PathBuf::from(&file.path)];
        if group.side == Side::Staged
            && let Some(old) = &file.old_path
        {
            paths.push(std::path::PathBuf::from(old));
        }
        if group.conflicts && elk_core::ops::has_conflict_markers(path, Path::new(&file.path)) {
            ui.toast(lang.pick(
                "文件里还有冲突标记，先解决再标记。",
                "Conflict markers are still in the file.",
            ))
            .warning();
        } else {
            let (kind, label) = if group.conflicts {
                (
                    TaskKind::MarkResolved { paths },
                    lang.pick("标记已解决", "Mark resolved"),
                )
            } else if group.side == Side::Staged {
                (
                    TaskKind::Unstage { paths },
                    lang.pick("取消暂存", "Unstage"),
                )
            } else {
                (TaskKind::Stage { paths }, lang.pick("暂存", "Stage"))
            };
            submit(ui, data, kind, path, label);
        }
    }
    if discard {
        *view.confirm = Some(ConfirmAction::Discard {
            path: file.path.clone(),
            untracked: group.side == Side::Untracked,
            staged: group.side == Side::Staged,
        });
        ui.open_dialog("repo-confirm");
        let _ = (path, data);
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
    if let Some(err) = data.diff_error(path, &selected, side) {
        ui.container(panel(&ui.theme())).fill().children(|ui| {
            ui.column().fill().center().children(|ui| {
                ui.empty(lang.pick("无法读取差异", "Could not read the diff"))
                    .icon(IconName::Alert)
                    .description(err)
                    .children(|_| {});
            });
        });
        return;
    }
    let diff = data.diff(path, &selected, side).cloned();
    let diff_tool = data.diff_tool.clone();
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
                    let (kind, label) = if side == Side::Staged {
                        let mut paths = vec![PathBuf::from(&selected)];
                        if let Some(old) = groups
                            .iter()
                            .filter(|group| group.side == side)
                            .flat_map(|group| &group.files)
                            .find(|file| file.path == selected)
                            .and_then(|file| file.old_path.as_ref())
                        {
                            paths.push(PathBuf::from(old));
                        }
                        (
                            TaskKind::Unstage { paths },
                            lang.pick("取消暂存此文件", "Unstage this file"),
                        )
                    } else {
                        (
                            TaskKind::Stage {
                                paths: vec![PathBuf::from(&selected)],
                            },
                            lang.pick("暂存此文件", "Stage this file"),
                        )
                    };
                    if ui.button(label).small().ghost().clicked() {
                        submit(ui, data, kind, path, label);
                    }
                    if !diff_tool.is_empty()
                        && ui
                            .button(lang.pick("外部差异", "External diff"))
                            .small()
                            .ghost()
                            .clicked()
                    {
                        let _ = data.open_diff_tool(&path.join(&selected), &diff_tool);
                    }
                });
            });
        ui.separator();
        ui.key((&selected, side), |ui| {
            diff_body(
                ui,
                diff.as_ref(),
                *view.diff_view,
                *view.ignore_whitespace,
                lang,
            );
        });
        if diff.as_ref().is_some_and(|diff| diff.too_large)
            && ui
                .button(lang.pick("仍要加载差异", "Load the diff anyway"))
                .small()
                .clicked()
        {
            data.force_load_diff(path, &selected, side);
        }
        if let Some(diff) = &diff
            && side != Side::Untracked
        {
            let hunks = elk_core::read::split_patch(&diff.text);
            if hunks.hunks.is_empty() {
                return;
            }
            // A selection belongs to this version of this patch, not its row numbers alone.
            use std::hash::{DefaultHasher, Hash, Hasher};
            let mut hash = DefaultHasher::new();
            diff.text.hash(&mut hash);
            let key = ("selected-hunks", selected.as_str(), side, hash.finish());
            let mut selected_hunks = ui.local_mut(key, HashSet::new, std::mem::take);
            let picker_key = ("hunk-picker", selected.as_str(), side);
            let mut expanded = ui.local_mut(picker_key, || false, |open| *open);
            ui.row()
                .w_fill()
                .items_center()
                .gap(metrics::GAP_ROW)
                .children(|ui| {
                    let label = if expanded {
                        lang.pick("收起差异块", "Hide hunks")
                    } else {
                        lang.pick("选择差异块", "Select hunks")
                    };
                    if ui.button(label).small().ghost().clicked() {
                        expanded = !expanded;
                    }
                    if ui
                        .button(if side == Side::Staged {
                            lang.pick("取消暂存选中块", "Unstage selected hunks")
                        } else {
                            lang.pick("暂存选中块", "Stage selected hunks")
                        })
                        .small()
                        .disabled(selected_hunks.is_empty())
                        .clicked()
                    {
                        let selected: Vec<_> = hunks
                            .hunks
                            .iter()
                            .enumerate()
                            .filter(|(index, _)| selected_hunks.contains(index))
                            .map(|(_, hunk)| hunk)
                            .collect();
                        submit(
                            ui,
                            data,
                            TaskKind::StageHunks {
                                patch: hunks.patch_of(selected),
                                reverse: side == Side::Staged,
                            },
                            path,
                            lang.pick("暂存块", "Stage hunks"),
                        );
                        selected_hunks.clear();
                    }
                });
            ui.local_mut(picker_key, || false, |open| *open = expanded);
            if expanded {
                ui.scroll().h(52.0).children(|ui| {
                    for (index, hunk) in hunks.hunks.iter().enumerate() {
                        let mut checked = selected_hunks.contains(&index);
                        ui.checkbox(&mut checked, hunk.header.as_str());
                        if checked {
                            selected_hunks.insert(index);
                        } else {
                            selected_hunks.remove(&index);
                        }
                    }
                });
            }
            ui.local_mut(key, HashSet::new, |saved| *saved = selected_hunks);
        }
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
    if diff.too_large {
        ui.column().fill().center().children(|ui| {
            ui.empty(lang.pick("文件过大", "File too large"))
                .icon(IconName::File)
                .description(lang.pick(
                    "超过 1 MB 的文件不会自动生成差异。",
                    "Files larger than 1 MB are not diffed automatically.",
                ))
                .children(|_| {});
        });
        return;
    }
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
    let rows = ui.local_mut(
        ("parsed-diff", diff.text.as_str(), ignore_whitespace),
        || diffview::parse(&diff.text, ignore_whitespace),
        |cached| cached.clone(),
    );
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
    let show_base = Cell::new(ui.local_mut(("conflict-base", path, file), || false, |flag| *flag));
    let (dir, name) = split_path(file);
    let rebase = data
        .snapshots
        .get(path)
        .is_some_and(|snapshot| snapshot.state == elk_core::model::RepoState::Rebase);
    let ours_label = if rebase {
        lang.pick("正在变基到的一方", "Onto / upstream")
    } else {
        lang.pick("当前一方", "Current side")
    };
    let theirs_label = if rebase {
        lang.pick("正在重放的提交", "Commit being replayed")
    } else {
        lang.pick("传入一方", "Incoming side")
    };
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
            if rebase {
                ui.text(lang.pick(
                    "变基时“我方”是正在变基到的分支，“对方”是正在重放的提交。",
                    "During rebase, ours is the branch you are rebasing onto; theirs is the commit being replayed.",
                ))
                .text_sm()
                .muted();
            }
            data.load_conflict_text(path, file);
            let parsed = data.conflict_text(path, file).unwrap_or("").to_owned();
            let blocks = elk_core::conflict::parse_conflict_markers(&parsed);
            if blocks.is_empty() {
                for line in parsed.lines().take(500) {
                    ui.text(line).mono().text_sm();
                }
            } else {
                ui.row().w_fill().gap(metrics::GAP_BLOCK).px(metrics::PAD_X).children(|ui| {
                    ui.column().w_fill().gap(2.0).children(|ui| {
                        ui.text(ours_label).text_sm().font_semibold();
                        for block in &blocks {
                            for line in &block.ours {
                                ui.text(line).mono().text_sm();
                            }
                        }
                    });
                    ui.column().w_fill().gap(2.0).children(|ui| {
                        ui.text(theirs_label).text_sm().font_semibold();
                        for block in &blocks {
                            for line in &block.theirs {
                                ui.text(line).mono().text_sm();
                            }
                        }
                    });
                });
                if blocks.iter().any(|block| !block.base.is_empty())
                    && ui
                        .button(lang.pick("查看共同祖先", "Show common ancestor"))
                        .small()
                        .ghost()
                        .clicked()
                {
                    let next = !show_base.get();
                    ui.local_mut(("conflict-base", path, file), || false, |flag| *flag = next);
                    show_base.set(next);
                }
                if show_base.get() {
                    ui.column()
                        .w_fill()
                        .px(metrics::PAD_X)
                        .gap(2.0)
                        .children(|ui| {
                            ui.text(lang.pick("共同祖先", "Common ancestor"))
                                .text_sm()
                                .font_semibold();
                            for block in &blocks {
                                for line in &block.base {
                                    ui.text(line).mono().text_sm();
                                }
                            }
                        });
                }
            }
            if ui
                .button(lang.pick("在编辑器中打开", "Open in editor"))
                .small()
                .ghost()
                .clicked()
            {
                let _ = data.open_in_editor(&path.join(file));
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
                        .button(ours_label)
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
                        .button(theirs_label)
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
                        if elk_core::ops::has_conflict_markers(path, Path::new(file)) {
                            ui.toast(lang.pick(
                                "文件里还有冲突标记，先解决再标记。",
                                "Conflict markers are still in the file.",
                            ))
                            .warning();
                        } else {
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
                    }
                });
        });
    });
}
