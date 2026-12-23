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

/// Quick filters driven by the summary cards.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Filter {
    #[default]
    All,
    Dirty,
    Ahead,
    Behind,
    Conflicts,
    NoUpstream,
    InProgress,
    Missing,
    Pinned,
    Workspace(u64),
}

/// The board of all repositories. Double-clicking a row (or Enter on it) opens
/// the repository; `open` reports it back to the shell.
#[allow(
    clippy::too_many_arguments,
    reason = "one parameter per part of the shell state"
)]
pub fn dashboard(
    ui: &mut Ui<'_>,
    rows: &mut BTreeSet<PathBuf>,
    sort: &mut Option<Sort>,
    search: &mut String,
    filter: &mut Filter,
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
            if data.workspaces_locked {
                ui.row().w_fill().gap(8.0).children(|ui| {
                    ui.text(lang.pick(
                        "工作区配置无法读取，已禁止覆盖原文件。",
                        "Workspace config could not be read; the original file will not be overwritten.",
                    ))
                    .text_sm();
                    if ui.button(lang.pick("重新加载", "Reload")).small().clicked() {
                        data.reload_workspaces();
                    }
                    if ui
                        .button(lang.pick("恢复备份", "Restore backup"))
                        .small()
                        .clicked()
                    {
                        data.restore_workspaces_backup();
                    }
                });
            }
            summary(ui, data, filter, width < 540.0, lang);
            ui.separator();
            toolbar(ui, data, sort, search, *filter, focus_search, lang);
            let visible = visible_repositories(data, search, *filter, *sort);
            rows.retain(|path| visible.contains(path));
            batch_bar(ui, data, rows, lang);
            table(ui, rows, sort, &visible, data, open, lang);
            clone_dialog(ui, data, lang);
            batch_dialogs(ui, data, rows, lang);
        });
}

fn clone_dialog(ui: &mut Ui<'_>, data: &mut Data, lang: Lang) {
    ui.dialog("clone-repo")
        .title(lang.pick("克隆仓库", "Clone repository"))
        .children(|ui| {
            ui.text_input(&mut data.clone_url)
                .placeholder(lang.pick("远程地址", "Remote URL"))
                .w_fill();
            ui.text_input(&mut data.clone_dest)
                .placeholder(lang.pick("目标目录", "Destination folder"))
                .w_fill();
            let ready = !data.clone_url.trim().is_empty() && !data.clone_dest.trim().is_empty();
            if ui
                .button(lang.pick("克隆", "Clone"))
                .primary()
                .disabled(!ready)
                .clicked()
            {
                let dest_path = elk_core::config::expand_path(data.clone_dest.trim());
                if data
                    .submit_one(
                        TaskKind::Clone {
                            url: data.clone_url.trim().to_owned(),
                            dest: dest_path.clone(),
                        },
                        &dest_path,
                    )
                    .is_some()
                {
                    data.clone_url.clear();
                    data.clone_dest.clear();
                    ui.close_dialog("clone-repo");
                }
            }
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
            if ui
                .button(lang.pick("初始化仓库", "Init repository"))
                .small()
                .ghost()
                .clicked()
            {
                ui.show_file_dialog("init-repo", FileDialog::open_folder());
            }
            if ui
                .button(lang.pick("克隆仓库", "Clone repository"))
                .small()
                .ghost()
                .clicked()
            {
                ui.open_dialog("clone-repo");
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
    filter: Filter,
    focus_search: bool,
    lang: Lang,
) {
    let title = lang.pick("全部仓库", "All repositories");
    let sort_label = lang.pick("排序", "Sort");
    let refresh = lang.pick("刷新", "Refresh");
    let fetch = lang.pick("Fetch 全部", "Fetch all");
    let search_key = ui.key_for(Command::Search);
    let compact = ui.available_width() < 640.0;
    ui.row()
        .w_fill()
        .gap(metrics::GAP_ROW)
        .items_center()
        .children(|ui| {
            ui.text(title).font_semibold().truncate();
            if !compact {
                ui.spacer();
            }
            ui.row()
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
            if (filter != Filter::All || !search.trim().is_empty())
                && ui
                    .button(lang.pick("获取筛选结果", "Fetch filtered"))
                    .small()
                    .ghost()
                    .clicked()
            {
                let repos = visible_repositories(data, search, filter, *sort);
                let _ = data.submit(TaskKind::Fetch, repos);
            }
            if (filter != Filter::All || !search.trim().is_empty())
                && ui
                    .button(lang.pick("拉取筛选结果", "Pull filtered"))
                    .small()
                    .ghost()
                    .clicked()
            {
                let repos = visible_repositories(data, search, filter, *sort);
                let _ = data.submit(TaskKind::Pull, repos);
            }
        });
}

/// Four figures over the table, counted from the repositories themselves.
fn summary(ui: &mut Ui<'_>, data: &Data, filter: &mut Filter, compact: bool, lang: Lang) {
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
            if filter_card(
                ui,
                stagger(reveal, 0, 4, 0.14),
                IconName::Folders,
                c.repos,
                lang.pick("全部", "All"),
                lang.text(
                    format_args!("{} 个工作区", c.workspaces),
                    format_args!("{} workspaces", c.workspaces),
                ),
                t.accent,
                *filter == Filter::All,
            ) {
                *filter = Filter::All;
            }
            if filter_card(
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
                *filter == Filter::Dirty,
            ) {
                *filter = Filter::Dirty;
            }
            if filter_card(
                ui,
                stagger(reveal, 2, 4, 0.14),
                IconName::GitCompare,
                c.ahead,
                lang.pick("待推送", "To push"),
                lang.text(
                    format_args!("{} 个待拉取 · {} 个无上游", c.behind, c.no_upstream),
                    format_args!("{} to pull · {} without upstream", c.behind, c.no_upstream),
                ),
                theme::info(&t),
                *filter == Filter::Ahead,
            ) {
                *filter = if *filter == Filter::Ahead {
                    Filter::Behind
                } else {
                    Filter::Ahead
                };
            }
            if filter_card(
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
                *filter == Filter::Conflicts,
            ) {
                *filter = Filter::Conflicts;
            }
        });
    ui.row().w_fill().gap(6.0).children(|ui| {
        for (value, label) in [
            (Filter::NoUpstream, lang.pick("无上游", "No upstream")),
            (Filter::InProgress, lang.pick("进行中", "In progress")),
            (Filter::Missing, lang.pick("路径失效", "Missing")),
            (Filter::Pinned, lang.pick("已置顶", "Pinned")),
            (Filter::Behind, lang.pick("待拉取", "To pull")),
        ] {
            if ui.button(label).small().ghost().clicked() {
                *filter = if *filter == value { Filter::All } else { value };
            }
        }
        for workspace in &data.workspaces {
            let value = Filter::Workspace(workspace.id);
            if ui.button(workspace.name.as_str()).small().ghost().clicked() {
                *filter = if *filter == value { Filter::All } else { value };
            }
        }
    });
}

#[expect(
    clippy::too_many_arguments,
    reason = "the card adds one filter state to the stat card inputs"
)]
fn filter_card(
    ui: &mut Ui<'_>,
    shown: f32,
    icon: IconName,
    value: impl Display,
    label: &str,
    hint: impl Display,
    color: Color,
    active: bool,
) -> bool {
    let mut clicked = false;
    ui.column()
        .w_fill()
        .min_w(0.0)
        .opacity(shown)
        .offset(0.0, (1.0 - shown) * 9.0)
        .children(|ui| {
            let (_, response) = ui.column().w_fill().children_with_response(|ui| {
                stat_card(ui, icon, value, label, hint, color);
            });
            if active {
                ui.text(label).text_sm().muted();
            }
            clicked = response.clicked();
        });
    clicked
}

fn batch_bar(ui: &mut Ui<'_>, data: &mut Data, rows: &mut BTreeSet<PathBuf>, lang: Lang) {
    if rows.is_empty() {
        return;
    }
    let selected: Vec<PathBuf> = rows.iter().cloned().collect();
    let count = selected.len();
    ui.row()
        .w_fill()
        .gap(metrics::GAP_ROW)
        .items_center()
        .children(|ui| {
            ui.text(lang.text(
                format_args!("已选择 {count} 个仓库"),
                format_args!("{count} repositories selected"),
            ))
            .text_sm()
            .font_semibold();
            if ui.button(lang.pick("获取", "Fetch")).small().clicked() {
                let _ = data.submit(TaskKind::Fetch, selected.clone());
            }
            if ui.button(lang.pick("拉取", "Pull")).small().clicked() {
                ui.open_dialog("batch-pull");
            }
            if ui
                .button(lang.pick("拉取全部", "Pull all"))
                .small()
                .ghost()
                .clicked()
            {
                let _ = data.submit(TaskKind::Pull, data.repo_paths());
            }
            if ui
                .button(lang.pick("切换分支", "Switch branch"))
                .small()
                .ghost()
                .clicked()
            {
                ui.open_dialog("batch-branch");
            }
            if ui
                .button(lang.pick("新建分支", "Create branch"))
                .small()
                .ghost()
                .clicked()
            {
                ui.open_dialog("batch-create");
            }
            if ui
                .button(lang.pick("创建标签", "Create tag"))
                .small()
                .ghost()
                .clicked()
            {
                ui.open_dialog("batch-tag");
            }
            ui.spacer();
            if ui
                .button(lang.pick("取消选择", "Clear selection"))
                .small()
                .ghost()
                .clicked()
            {
                rows.clear();
            }
        });
}

fn visible_repositories(
    data: &Data,
    search: &str,
    filter: Filter,
    sort: Option<Sort>,
) -> Vec<PathBuf> {
    let query = search.trim().to_lowercase();
    let mut visible = data.repo_paths();
    visible.retain(|path| {
        if !matches_filter(data, path, filter) {
            return false;
        }
        if query.is_empty() {
            return true;
        }
        let snapshot = data.snapshots.get(path);
        let branch = snapshot.map(|snapshot| snapshot.head.label());
        let commit = snapshot.and_then(|snapshot| {
            snapshot
                .last_commit
                .as_ref()
                .map(|commit| commit.summary.as_str())
        });
        [
            Some(data::repo_name(path).as_str()),
            Some(data::display_path(path).as_str()),
            branch.as_deref(),
            commit,
        ]
        .into_iter()
        .flatten()
        .any(|field| field.to_lowercase().contains(&query))
    });
    visible.sort_by(|a, b| {
        data.pinned
            .contains(b)
            .cmp(&data.pinned.contains(a))
            .then_with(|| {
                sort.map_or(std::cmp::Ordering::Equal, |sort| {
                    sort.order(compare(data, sort.column, a, b))
                })
            })
    });
    visible
}

fn table(
    ui: &mut Ui<'_>,
    rows: &mut BTreeSet<PathBuf>,
    sort: &mut Option<Sort>,
    visible: &[PathBuf],
    data: &Data,
    open: &Cell<Option<PathBuf>>,
    lang: Lang,
) {
    if data
        .workspaces
        .iter()
        .all(|workspace| workspace.repos.is_empty())
    {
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
    let mut index_sel: BTreeSet<usize> = visible
        .iter()
        .enumerate()
        .filter(|(_, path)| rows.contains(*path))
        .map(|(index, _)| index)
        .collect();
    let response = ui
        .table(&columns, visible.len())
        .row_height(metrics::ROW_TABLE)
        .scrollbar(Scrollbar::Auto)
        .h_fill()
        .selection(&mut index_sel)
        .sort(sort)
        .show(|row, index| {
            let path = &visible[index];
            let snapshot = data.snapshots.get(path);
            row.cell(|ui| repo_cell(ui, path, data));
            row.cell(|ui| branch_cell(ui, snapshot, lang));
            row.cell(|ui| changes_cell(ui, snapshot, lang));
            row.cell(|ui| sync_cell(ui, snapshot));
            row.cell(|ui| commit_cell(ui, snapshot, lang));
            row.cell(|ui| status_cell(ui, path, snapshot, data, lang));
        });
    rows.clear();
    for index in index_sel {
        if let Some(path) = visible.get(index) {
            rows.insert(path.clone());
        }
    }
    if let Some(index) = response.activated()
        && let Some(path) = visible.get(index)
    {
        open.set(Some(path.clone()));
    }
}

fn matches_filter(data: &Data, path: &Path, filter: Filter) -> bool {
    match filter {
        Filter::All => true,
        Filter::Dirty => data
            .snapshots
            .get(path)
            .is_some_and(|snapshot| snapshot.counts.is_dirty()),
        Filter::Ahead => data
            .snapshots
            .get(path)
            .is_some_and(|snapshot| snapshot.ahead.is_some_and(|n| n > 0)),
        Filter::Behind => data
            .snapshots
            .get(path)
            .is_some_and(|snapshot| snapshot.behind.is_some_and(|n| n > 0)),
        Filter::Conflicts => data
            .snapshots
            .get(path)
            .is_some_and(|snapshot| snapshot.counts.conflicted > 0),
        Filter::NoUpstream => data
            .snapshots
            .get(path)
            .is_some_and(|snapshot| snapshot.ahead.is_none()),
        Filter::InProgress => data
            .snapshots
            .get(path)
            .is_some_and(|snapshot| snapshot.state.marker().is_some()),
        Filter::Missing => data.scan_errors.contains_key(path),
        Filter::Pinned => data.pinned.contains(path),
        Filter::Workspace(id) => data
            .workspaces
            .iter()
            .find(|workspace| workspace.id == id)
            .is_some_and(|workspace| workspace.repos.iter().any(|repo| repo == path)),
    }
}

fn batch_dialogs(ui: &mut Ui<'_>, data: &mut Data, rows: &BTreeSet<PathBuf>, lang: Lang) {
    let selected: Vec<PathBuf> = rows.iter().cloned().collect();
    ui.dialog("batch-pull")
        .title(lang.pick("批量拉取", "Batch pull"))
        .children(|ui| {
            let mut ready = 0usize;
            let mut dirty = 0usize;
            let mut no_upstream = 0usize;
            for path in &selected {
                match data.snapshots.get(path) {
                    Some(snapshot)
                        if snapshot.counts.is_dirty() || snapshot.state.marker().is_some() =>
                    {
                        dirty += 1;
                    }
                    Some(snapshot) if snapshot.ahead.is_none() => no_upstream += 1,
                    Some(_) => ready += 1,
                    None => {}
                }
            }
            ui.text(lang.text(
                format_args!("可更新 {ready} · 有改动 {dirty} · 无上游 {no_upstream}"),
                format_args!("{ready} can update · {dirty} dirty · {no_upstream} without upstream"),
            ));
            if ui
                .button(lang.text(
                    format_args!("拉取 {ready} 个仓库"),
                    format_args!("Pull {ready} repositories"),
                ))
                .primary()
                .disabled(ready == 0)
                .clicked()
            {
                let targets: Vec<_> = selected
                    .iter()
                    .filter(|path| {
                        data.snapshots.get(*path).is_some_and(|snapshot| {
                            !snapshot.counts.is_dirty()
                                && snapshot.state.marker().is_none()
                                && snapshot.ahead.is_some()
                        })
                    })
                    .cloned()
                    .collect();
                let _ = data.submit(TaskKind::Pull, targets);
                ui.close_dialog("batch-pull");
            }
        });
    ui.dialog("batch-branch")
        .title(lang.pick("批量切换分支", "Switch branch in selected repositories"))
        .children(|ui| {
            ui.text_input(&mut data.batch_branch)
                .placeholder(lang.pick("分支名", "Branch name"))
                .w_fill();
            if ui
                .button(lang.pick("切换", "Switch"))
                .primary()
                .disabled(data.batch_branch.trim().is_empty())
                .clicked()
            {
                let _ = data.submit(
                    TaskKind::SwitchBranch {
                        name: data.batch_branch.trim().to_owned(),
                        create_from: None,
                    },
                    selected.clone(),
                );
                ui.close_dialog("batch-branch");
            }
        });
    ui.dialog("batch-create")
        .title(lang.pick("批量新建分支", "Create a branch in selected repositories"))
        .children(|ui| {
            ui.text_input(&mut data.batch_create)
                .placeholder(lang.pick("分支名", "Branch name"))
                .w_fill();
            if ui
                .button(lang.pick("创建", "Create"))
                .primary()
                .disabled(data.batch_create.trim().is_empty())
                .clicked()
            {
                let _ = data.submit(
                    TaskKind::CreateBranch {
                        name: data.batch_create.trim().to_owned(),
                        start: String::new(),
                    },
                    selected.clone(),
                );
                ui.close_dialog("batch-create");
            }
        });
    ui.dialog("batch-tag")
        .title(lang.pick("批量创建标签", "Create a tag in selected repositories"))
        .children(|ui| {
            ui.text_input(&mut data.batch_tag)
                .placeholder(lang.pick("标签名", "Tag name"))
                .w_fill();
            if ui
                .button(lang.pick("创建", "Create"))
                .primary()
                .disabled(data.batch_tag.trim().is_empty())
                .clicked()
            {
                let _ = data.submit(
                    TaskKind::CreateTag {
                        name: data.batch_tag.trim().to_owned(),
                        message: None,
                        target: None,
                    },
                    selected.clone(),
                );
                ui.close_dialog("batch-tag");
            }
        });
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
    if let Some(err) = data.scan_errors.get(path) {
        let label = if err.contains("does not exist") || err.contains("missing") {
            lang.pick("路径失效", "Path missing")
        } else if err.contains("not a git repository") {
            lang.pick("不是仓库", "Not a repository")
        } else if err.contains("Permission") || err.contains("permission") {
            lang.pick("无权限", "Permission denied")
        } else {
            lang.pick("读取失败", "Read failed")
        };
        chip(ui, label, t.danger);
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
