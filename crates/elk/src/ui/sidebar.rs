//! The workspace tree in the left island: workspaces, their repositories and
//! the directories of those. Categories and repositories can be dragged into
//! a new order; every change is persisted to `workspaces.toml` through
//! [`Data`].

use std::cell::Cell;
use std::path::{Path, PathBuf};

use cpui::{Bitmap, Color, FileDialog, FileDialogOutcome, IconName, Place, Rect, Response, Ui};
use cpui_icons::Shape;

use super::Node;
use super::chrome;
use super::metrics;
use super::parts::wordmark;
use crate::data::{self, Data};
use crate::i18n::Lang;
use crate::shortcuts::Command;

const NEW_CATEGORY: &str = "sidebar-category";
const RENAME_CATEGORY: &str = "sidebar-category-rename";
const CATEGORY_COLOR: &str = "sidebar-category-color";
const ADD_TO_CATEGORY: &str = "sidebar-add-repository";

/// Colors a category can take, also offered as presets in the custom picker.
const CATEGORY_COLORS: &[Color] = &[
    Color::hex(0x2563eb),
    Color::hex(0x7c3aed),
    Color::hex(0x16a34a),
    Color::hex(0xea580c),
    Color::hex(0xdc2626),
    Color::hex(0x0891b2),
    Color::hex(0xdb2777),
    Color::hex(0x64748b),
];
const CATEGORY_COLOR_NAMES: &[(&str, &str)] = &[
    ("蓝色", "Blue"),
    ("紫色", "Purple"),
    ("绿色", "Green"),
    ("橙色", "Orange"),
    ("红色", "Red"),
    ("青色", "Cyan"),
    ("粉色", "Pink"),
    ("灰色", "Gray"),
];

/// Icons offered in the category context menu, with their labels in both languages.
const CATEGORY_ICONS: &[IconName] = &[
    IconName::Folders,
    IconName::Folder,
    IconName::Home,
    IconName::Building,
    IconName::Code,
    IconName::GitBranch,
    IconName::Cloud,
    IconName::Flame,
    IconName::Heart,
    IconName::Star,
    IconName::Rocket,
    IconName::Worktree,
];
const CATEGORY_ICON_NAMES: &[(&str, &str)] = &[
    ("文件夹组", "Folders"),
    ("文件夹", "Folder"),
    ("家", "Home"),
    ("公司", "Building"),
    ("代码", "Code"),
    ("分支", "Git branch"),
    ("云端", "Cloud"),
    ("热门", "Flame"),
    ("收藏", "Heart"),
    ("星标", "Star"),
    ("发布", "Rocket"),
    ("工作树", "Worktree"),
];

/// What the sidebar tree asked for this frame.
#[derive(Clone)]
pub(super) enum Pick {
    Dashboard,
    Repo(PathBuf),
}

/// What the category dialogs are typing. Kept in the shell state so the
/// widgets can edit it every frame.
#[derive(Clone)]
pub(super) struct Drafts {
    /// The name being typed, shared by the new and rename dialogs.
    pub draft: String,
    /// The workspace whose name is being edited, if the rename dialog is open.
    pub renaming: Option<u64>,
    /// The workspace whose color is being edited, if the color dialog is open.
    pub editing_color: Option<u64>,
    pub draft_color: Color,
    /// The color to put back if the custom-picker dialog is cancelled.
    pub color_before: Color,
    adding_repo_to: Option<u64>,
}

impl Default for Drafts {
    fn default() -> Self {
        Drafts {
            draft: String::new(),
            renaming: None,
            editing_color: None,
            draft_color: CATEGORY_COLORS[0],
            color_before: CATEGORY_COLORS[0],
            adding_repo_to: None,
        }
    }
}

/// Draws a built-in icon's strokes in `color`, so the tree can show a colored
/// category icon without an overlay that would cover the row's pointer.
fn tinted_icon(icon: IconName, color: Color) -> Bitmap {
    const SIZE: u32 = cpui_icons::GRID as u32;
    let mut rgba = vec![0_u8; (SIZE * SIZE * 4) as usize];
    let shapes = icon.shapes();
    let to_px = |(x, y): (f32, f32)| (x + 0.5, y + 0.5);
    for y in 0..SIZE {
        for x in 0..SIZE {
            let point = to_px((x as f32, y as f32));
            let mut nearest = f32::INFINITY;
            for shape in shapes.iter() {
                let distance = match *shape {
                    Shape::Line { from, to } => distance_to_segment(point, from, to),
                    Shape::Circle { center, radius } => {
                        (distance_to_point(point, center) - radius).abs()
                    }
                    Shape::Arc {
                        center,
                        radius,
                        start,
                        end,
                    } => {
                        let mut best = f32::INFINITY;
                        const STEPS: usize = 24;
                        for step in 0..STEPS {
                            let a = start + (end - start) * step as f32 / STEPS as f32;
                            let b = start + (end - start) * (step + 1) as f32 / STEPS as f32;
                            let at = |angle: f32| {
                                let rad = angle.to_radians();
                                (center.0 + radius * rad.cos(), center.1 + radius * rad.sin())
                            };
                            best = best.min(distance_to_segment(point, at(a), at(b)));
                        }
                        best
                    }
                };
                nearest = nearest.min(distance);
            }
            // One grid unit is one pixel here; the stroke is two units wide,
            // with a half-pixel feather so the diagonal lines stay smooth.
            let alpha = ((1.5 - nearest).clamp(0.0, 1.0) * 255.0).round() as u8;
            let at = ((y * SIZE + x) * 4) as usize;
            rgba[at] = (color.r * 255.0).round() as u8;
            rgba[at + 1] = (color.g * 255.0).round() as u8;
            rgba[at + 2] = (color.b * 255.0).round() as u8;
            rgba[at + 3] = alpha;
        }
    }
    Bitmap::from_rgba(SIZE, SIZE, rgba).expect("the buffer matches the icon size")
}

fn distance_to_point(from: (f32, f32), to: (f32, f32)) -> f32 {
    (from.0 - to.0).hypot(from.1 - to.1)
}

fn distance_to_segment(point: (f32, f32), from: (f32, f32), to: (f32, f32)) -> f32 {
    let dx = to.0 - from.0;
    let dy = to.1 - from.1;
    let length = dx * dx + dy * dy;
    let t = if length == 0.0 {
        0.0
    } else {
        (((point.0 - from.0) * dx + (point.1 - from.1) * dy) / length).clamp(0.0, 1.0)
    };
    distance_to_point(point, (from.0 + t * dx, from.1 + t * dy))
}

/// The icon of one workspace, rebuilt only when its look changes.
fn category_bitmap(ui: &mut Ui<'_>, id: u64, icon: IconName, color: Color) -> Bitmap {
    type Cache = Vec<(u64, IconName, Color, Bitmap)>;
    ui.local_mut("sidebar-bitmaps", Cache::new, |cache: &mut Cache| {
        if let Some((_, _, _, bitmap)) = cache
            .iter()
            .find(|(at, cached, tint, _)| *at == id && *cached == icon && *tint == color)
        {
            return bitmap.clone();
        }
        let bitmap = tinted_icon(icon, color);
        cache.retain(|(at, _, _, _)| *at != id);
        cache.push((id, icon, color, bitmap.clone()));
        bitmap
    })
}

/// What is being dragged in the sidebar.
#[derive(Clone)]
enum Dragged {
    Category(u64),
    Repo(PathBuf),
}

/// A drop collected while the tree is built and applied afterwards.
#[derive(Clone)]
enum Drop {
    Category {
        from: u64,
        onto: u64,
        before: bool,
    },
    RepoInto {
        repo: PathBuf,
        category: u64,
        at_start: bool,
    },
    RepoBeside {
        repo: PathBuf,
        category: u64,
        anchor: PathBuf,
        before: bool,
    },
}

/// One workspace as the tree draws it, snapshotted before layout.
#[derive(Clone)]
struct Row {
    id: u64,
    name: String,
    icon: IconName,
    color: Color,
    bitmap: Option<Bitmap>,
    repos: Vec<RepoRow>,
}

#[derive(Clone)]
struct RepoRow {
    path: PathBuf,
    name: String,
    dirs: Vec<(String, Vec<String>)>,
    pinned: bool,
    dirty: bool,
    missing: bool,
}

/// The sidebar: the workspaces, the repositories in them and the directories
/// of those. Selecting anything of a repository opens it on its changes.
/// Categories and repositories can be dragged into a new order. The heading's
/// plus button and a right-click on empty space create a category. Tree nodes
/// have menus scoped to their category, repository, or subdirectory.
pub(super) fn sidebar(
    ui: &mut Ui<'_>,
    selected: &mut Option<Node>,
    picked: &Cell<Option<Pick>>,
    mut overview: bool,
    data: &mut Data,
    drafts: &mut Drafts,
    lang: Lang,
) {
    let insets = ui.title_bar_insets();
    let strip = chrome::strip_height(ui);
    // Snapshot the tree before layout: the drop application below needs the
    // data mutably while the rows are still on screen.
    let cache_key = format!(
        "{}|{}|{}|{}|{:?}",
        data.workspaces.len(),
        data.snapshots.len(),
        data.scan_errors.len(),
        data.hide_repo_dirs,
        data.last_refresh
    );
    let mut rows = ui.local_mut(
        ("sidebar-rows", cache_key.as_str()),
        || {
            data.workspaces
                .iter()
                .map(|workspace| Row {
                    id: workspace.id,
                    name: workspace.name.clone(),
                    icon: workspace.icon,
                    color: workspace.color,
                    bitmap: None,
                    repos: workspace
                        .repos
                        .iter()
                        .map(|path| RepoRow {
                            path: path.clone(),
                            name: data::repo_name(path),
                            dirs: Vec::new(),
                            pinned: data.pinned.contains(path),
                            dirty: data
                                .snapshots
                                .get(path)
                                .is_some_and(|snapshot| snapshot.counts.is_dirty()),
                            missing: data.scan_errors.contains_key(path),
                        })
                        .collect(),
                })
                .collect::<Vec<_>>()
        },
        |cached| cached.clone(),
    );
    for row in &mut rows {
        for repo in &mut row.repos {
            repo.dirs = if data.hide_repo_dirs {
                Vec::new()
            } else {
                data.repo_dirs(&repo.path)
                    .into_iter()
                    .map(|dir| {
                        let nested = if data.sample {
                            Vec::new()
                        } else {
                            data.nested_dirs(&repo.path, &dir)
                        };
                        (dir, nested)
                    })
                    .collect()
            };
        }
        row.bitmap = Some(category_bitmap(ui, row.id, row.icon, row.color));
    }

    ui.column().fill().children(|ui| {
        // The window buttons of macOS sit over this strip, which is all there
        // is to drag the window by; the button that hides the sidebar is at
        // its right end.
        ui.row()
            .w_fill()
            .h(strip)
            .min_h(strip)
            .pl(insets.left)
            .pr(7.0)
            .items_center()
            .drag_window()
            .children(|ui| {
                ui.spacer();
                ui.button(lang.pick("收起侧边栏", "Hide the sidebar"))
                    .icon(IconName::Sidebar)
                    .icon_only()
                    .small()
                    .ghost()
                    .tooltip(lang.pick("收起侧边栏", "Hide the sidebar"))
                    .action(Command::ToggleSidebar);
            });
        ui.column()
            .w_fill()
            .px(metrics::SIDEBAR_PAD_X)
            .pb(metrics::SIDEBAR_GAP)
            .gap(metrics::SIDEBAR_GAP)
            .children(|ui| {
                wordmark(ui, lang.pick("Git 工作台", "Git workbench"));
                if ui
                    .sidebar_item(&mut overview, true, lang.pick("仓库总览", "Overview"))
                    .icon(IconName::Table)
                    .changed()
                {
                    *selected = None;
                    picked.set(Some(Pick::Dashboard));
                }
            });
        // Keep the heading at the old text height: a full control-height plus
        // button would push every tree row down and change the tree's feel.
        let (add, heading) = ui
            .row()
            .w_fill()
            .h(metrics::SIDEBAR_HEADING_H)
            .min_h(metrics::SIDEBAR_HEADING_H)
            .items_center()
            .children_with_response(|ui| {
                ui.text(lang.pick("工作区", "WORKSPACES"))
                    .text_sm()
                    .font_semibold()
                    .muted()
                    .mx(14.0)
                    .mb(4.0);
                ui.spacer();
                let hide_label = if data.hide_repo_dirs {
                    lang.pick("显示仓库目录", "Show repository folders")
                } else {
                    lang.pick("隐藏仓库目录", "Hide repository folders")
                };
                if ui
                    .button(hide_label)
                    .icon(IconName::Folder)
                    .icon_only()
                    .small()
                    .w(metrics::SIDEBAR_HEADING_H)
                    .ghost()
                    .tooltip(hide_label)
                    .clicked()
                {
                    data.set_hide_repo_dirs(!data.hide_repo_dirs);
                }
                ui.button(lang.pick("添加分类", "Add category"))
                    .icon(IconName::Plus)
                    .icon_only()
                    .small()
                    .w(metrics::SIDEBAR_HEADING_H)
                    .ghost()
                    .mr(6.0)
                    .tooltip(lang.pick("添加分类", "Add category"))
                    .clicked()
            });
        offer_category_menu(ui, &heading, lang);
        if add {
            ui.open_dialog(NEW_CATEGORY);
        }
        let pending = Cell::new(None::<Drop>);
        let edits = Cell::new(None::<TreeAction>);
        let mark = Cell::new(None::<(Rect, bool)>);
        let (_, area) = ui
            .scroll()
            .fill()
            .min_h(0.0)
            .px(metrics::PAD_X)
            .pb(6.0)
            .children_with_response(|ui| {
                workspace_tree(ui, selected, picked, &rows, &pending, &edits, &mark, lang);
            });
        offer_category_menu(ui, &area, lang);
        if let Some((rect, before)) = mark.get() {
            drop_mark(ui, rect, before);
        }
        if let Some(drop) = pending.take() {
            apply_drop(data, drop);
        }
        if let Some(edit) = edits.take() {
            apply_tree_action(ui, data, drafts, edit, lang);
        }
        drag_preview(ui, data);
        category_dialog(ui, selected, picked, data, drafts, lang);
        rename_dialog(ui, data, drafts, lang);
        color_dialog(ui, data, drafts, lang);
    });
}

/// Menu actions that edit the data after the tree finishes rendering.
enum TreeAction {
    Rename(u64),
    Icon(u64, usize),
    Color(u64, usize),
    CustomColor(u64),
    AddRepo(u64),
    RefreshCategory(u64),
    FetchCategory(u64),
    PullCategory(u64),
    RefreshRepo(PathBuf),
    MoveRepo(PathBuf, u64),
    TogglePin(PathBuf),
    RemoveRepo(PathBuf),
    RelocateRepo(PathBuf),
    DeleteCategory(u64),
    OpenTerminal(PathBuf),
}

fn apply_tree_action(
    ui: &mut Ui<'_>,
    data: &mut Data,
    drafts: &mut Drafts,
    edit: TreeAction,
    lang: Lang,
) {
    match edit {
        TreeAction::Rename(id) => {
            drafts.draft = data.workspace_name(id).unwrap_or("").to_owned();
            drafts.renaming = Some(id);
            ui.open_dialog(RENAME_CATEGORY);
        }
        TreeAction::Icon(id, at) => {
            if let Some(&icon) = CATEGORY_ICONS.get(at) {
                data.set_icon(id, icon);
            }
        }
        TreeAction::Color(id, at) => {
            if let Some(&color) = CATEGORY_COLORS.get(at) {
                data.set_color(id, color);
            }
        }
        TreeAction::CustomColor(id) => {
            drafts.color_before = data.color_of(id);
            drafts.draft_color = drafts.color_before;
            drafts.editing_color = Some(id);
            ui.open_dialog(CATEGORY_COLOR);
        }
        TreeAction::AddRepo(id) => {
            drafts.adding_repo_to = Some(id);
            ui.show_file_dialog(ADD_TO_CATEGORY, FileDialog::open_folder());
        }
        TreeAction::FetchCategory(id) => {
            if let Some(index) = data.workspace_index(id) {
                let repos = data.workspaces[index].repos.clone();
                let _ = data.submit(elk_core::model::TaskKind::Fetch, repos);
            }
        }
        TreeAction::PullCategory(id) => {
            if let Some(index) = data.workspace_index(id) {
                let repos = data.workspaces[index].repos.clone();
                let _ = data.submit(elk_core::model::TaskKind::Pull, repos);
            }
        }
        TreeAction::RefreshCategory(id) => {
            if let Some(index) = data.workspace_index(id) {
                for path in data.workspaces[index].repos.clone() {
                    data.refresh_repo(&path);
                }
                ui.toast(lang.pick(
                    "正在刷新该分类的仓库",
                    "Refreshing repositories in this category",
                ));
            }
        }
        TreeAction::RefreshRepo(path) => {
            data.refresh_repo(&path);
            ui.toast(lang.pick("正在刷新仓库", "Refreshing repository"))
                .description(data::repo_name(&path));
        }
        TreeAction::MoveRepo(path, id) => data.place_repo(&path, id, usize::MAX),
        TreeAction::RemoveRepo(path) => {
            data.remove_repo(&path);
            ui.toast(lang.pick(
                "已从工作区移除仓库",
                "Repository removed from the workspace",
            ))
            .description(data::repo_name(&path));
        }
        TreeAction::RelocateRepo(path) => {
            drafts.adding_repo_to = None;
            drafts.draft = path.to_string_lossy().into_owned();
            ui.show_file_dialog("relocate-repo", FileDialog::open_folder());
        }
        TreeAction::DeleteCategory(id) => {
            data.delete_workspace(id);
        }
        TreeAction::OpenTerminal(path) => {
            if !data.open_in_terminal(&path) {
                ui.toast(lang.pick(
                    "还没有配置终端：设置 → 外部工具。",
                    "No terminal configured yet: Settings → External tools.",
                ))
                .warning();
            }
        }
        TreeAction::TogglePin(path) => {
            if let Err(err) = data.toggle_pin(&path) {
                tracing::warn!(path = %path.display(), "dashboard pin: {err}");
                ui.toast(lang.pick("无法保存仓库置顶状态", "Could not save repository pin"))
                    .warning();
            }
        }
    }
}

/// The result can arrive after the sidebar has been collapsed.
pub(super) fn finish_add_repo(ui: &mut Ui<'_>, data: &mut Data, drafts: &mut Drafts, lang: Lang) {
    if let Some(FileDialogOutcome::Chosen([path])) = ui.file_dialog_outcome("export-workspaces") {
        if let Err(err) = data.export_workspaces(path) {
            ui.toast(err).danger();
        }
        return;
    }
    if let Some(FileDialogOutcome::Chosen([path])) = ui.file_dialog_outcome("import-workspaces") {
        data.import_workspaces(path);
        return;
    }
    if let Some(FileDialogOutcome::Chosen([path])) = ui.file_dialog_outcome("relocate-repo") {
        let old = PathBuf::from(drafts.draft.clone());
        if elk_core::read::open_repo(path).is_ok() {
            data.relocate_repo(&old, path.clone());
        } else {
            ui.toast(lang.pick(
                "所选目录不是 Git 仓库",
                "The selected folder is not a Git repository",
            ))
            .warning();
        }
        drafts.draft.clear();
        return;
    }
    let Some(outcome) = ui.file_dialog_outcome(ADD_TO_CATEGORY) else {
        return;
    };
    let Some(id) = drafts.adding_repo_to.take() else {
        return;
    };
    match outcome {
        FileDialogOutcome::Chosen([path]) => {
            if elk_core::read::open_repo(path).is_ok() {
                data.add_repos_to(id, vec![path.clone()]);
            } else {
                ui.toast(lang.pick(
                    "所选目录不是 Git 仓库",
                    "The selected folder is not a Git repository",
                ))
                .warning();
            }
        }
        FileDialogOutcome::Unavailable => {
            ui.toast(lang.pick("无法打开目录选择框", "The folder picker is unavailable"))
                .warning();
        }
        _ => {}
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "the tree reports picks, drops and edits through cells"
)]
fn workspace_tree(
    ui: &mut Ui<'_>,
    selected: &mut Option<Node>,
    picked: &Cell<Option<Pick>>,
    rows: &[Row],
    pending: &Cell<Option<Drop>>,
    edits: &Cell<Option<TreeAction>>,
    mark: &Cell<Option<(Rect, bool)>>,
    lang: Lang,
) {
    ui.tree(selected).children(|tree| {
        for row in rows {
            let id = row.id;
            let icon = row.icon;
            let color = row.color;
            let bitmap = row
                .bitmap
                .clone()
                .unwrap_or_else(|| tinted_icon(icon, color));
            let title = format!("{} ({})", row.name, row.repos.len());
            let response = tree
                .item(Node::Workspace(id), title.as_str())
                .icon(&bitmap)
                .default_open(true)
                .children(|tree| {
                    for repo in &row.repos {
                        let path = &repo.path;
                        let icon = if repo.pinned {
                            IconName::Pin
                        } else {
                            IconName::Folder
                        };
                        let label = if repo.missing {
                            format!("{} !", repo.name)
                        } else if repo.dirty {
                            format!("{} •", repo.name)
                        } else {
                            repo.name.clone()
                        };
                        let response = tree
                            .item(Node::Repo(path.clone()), label.as_str())
                            .icon(icon)
                            .children(|tree| {
                                for (dir, nested) in &repo.dirs {
                                    let response = tree
                                        .item(Node::Dir(path.clone(), dir.clone()), dir.as_str())
                                        .icon(IconName::Folder)
                                        .children(|tree| {
                                            for child in nested {
                                                let nested_path = format!("{dir}/{child}");
                                                let nested_response = tree
                                                    .item(
                                                        Node::Dir(
                                                            path.clone(),
                                                            nested_path.clone(),
                                                        ),
                                                        child.as_str(),
                                                    )
                                                    .icon(IconName::Folder)
                                                    .show();
                                                if nested_response.changed() {
                                                    picked.set(Some(Pick::Repo(path.clone())));
                                                }
                                                directory_menu(
                                                    tree.ui(),
                                                    &nested_response,
                                                    path,
                                                    &nested_path,
                                                    lang,
                                                );
                                            }
                                        });
                                    if response.changed() {
                                        picked.set(Some(Pick::Repo(path.clone())));
                                    }
                                    directory_menu(tree.ui(), &response, path, dir, lang);
                                }
                            });
                        if response.changed() {
                            picked.set(Some(Pick::Repo(path.clone())));
                        }
                        bind_repo(tree.ui(), &response, path, id, pending, mark);
                        repository_menu(
                            tree.ui(),
                            &response,
                            repo,
                            row.id,
                            rows,
                            picked,
                            edits,
                            lang,
                        );
                    }
                });
            if response.changed() {
                picked.set(Some(Pick::Dashboard));
            }
            bind_category(tree.ui(), &response, id, pending, mark);
            category_menu(tree.ui(), &response, row, edits, lang);
        }
    });
}

fn bind_category(
    ui: &mut Ui<'_>,
    response: &Response,
    id: u64,
    pending: &Cell<Option<Drop>>,
    mark: &Cell<Option<(Rect, bool)>>,
) {
    ui.drag_source(response, || Dragged::Category(id));
    let (before, payload, accept, dropped) = {
        let mut target = ui.drop_target::<Dragged>(response);
        let before = target.pointer_relative().is_none_or(|(_, y)| y < 0.5);
        let payload = target.payload().cloned();
        let accept = match &payload {
            Some(Dragged::Category(from)) => *from != id,
            Some(Dragged::Repo(_)) => true,
            None => false,
        };
        let dropped = accept.then(|| target.drop()).flatten();
        (before, payload, accept, dropped)
    };
    if accept {
        mark.set(Some((response.rect(), before)));
    }
    match (payload, dropped) {
        (Some(Dragged::Category(from)), Some(_)) => {
            pending.set(Some(Drop::Category {
                from,
                onto: id,
                before,
            }));
        }
        (Some(Dragged::Repo(repo)), Some(_)) => {
            pending.set(Some(Drop::RepoInto {
                repo,
                category: id,
                at_start: before,
            }));
        }
        _ => {}
    }
}

fn bind_repo(
    ui: &mut Ui<'_>,
    response: &Response,
    repo: &Path,
    category: u64,
    pending: &Cell<Option<Drop>>,
    mark: &Cell<Option<(Rect, bool)>>,
) {
    let repo = repo.to_path_buf();
    ui.drag_source(response, || Dragged::Repo(repo.clone()));
    let (before, payload, accept, dropped) = {
        let mut target = ui.drop_target::<Dragged>(response);
        let before = target.pointer_relative().is_none_or(|(_, y)| y < 0.5);
        let payload = target.payload().cloned();
        let accept = matches!(payload, Some(Dragged::Repo(_)));
        let dropped = accept.then(|| target.drop()).flatten();
        (before, payload, accept, dropped)
    };
    if accept {
        mark.set(Some((response.rect(), before)));
    }
    if let (Some(Dragged::Repo(moved)), Some(_)) = (payload, dropped) {
        pending.set(Some(Drop::RepoBeside {
            repo: moved,
            category,
            anchor: repo,
            before,
        }));
    }
}

fn apply_drop(data: &mut Data, drop: Drop) {
    match drop {
        Drop::Category { from, onto, before } => data.move_workspace(from, onto, before),
        Drop::RepoInto {
            repo,
            category,
            at_start,
        } => {
            let index = if at_start {
                0
            } else {
                data.workspace_index(category)
                    .map(|at| data.workspaces[at].repos.len())
                    .unwrap_or(0)
            };
            data.place_repo(&repo, category, index);
        }
        Drop::RepoBeside {
            repo,
            category,
            anchor,
            before,
        } => {
            let Some(at) = data.workspace_index(category) else {
                return;
            };
            let Some(pos) = data.workspaces[at]
                .repos
                .iter()
                .position(|id| *id == anchor)
            else {
                return;
            };
            let index = if before { pos } else { pos + 1 };
            data.place_repo(&repo, category, index);
        }
    }
}

fn drop_mark(ui: &mut Ui<'_>, rect: Rect, before: bool) {
    if rect.w <= 0.0 || rect.h <= 0.0 {
        return;
    }
    let y = if before {
        rect.y
    } else {
        (rect.bottom() - 2.0).max(rect.y)
    };
    let accent = ui.theme().accent;
    ui.overlay(Place::At(rect.x + 8.0, y))
        .w((rect.w - 16.0).max(0.0))
        .h(2.0)
        .rounded_full()
        .bg(accent)
        .children(|_| {});
}

fn drag_preview(ui: &mut Ui<'_>, data: &Data) {
    let label = match ui.drag_payload::<Dragged>().cloned() {
        Some(Dragged::Category(id)) => data.workspace_name(id).map(str::to_owned),
        Some(Dragged::Repo(path)) => Some(data::repo_name(&path)),
        None => None,
    };
    if let Some(label) = label {
        ui.drag_preview(|ui| {
            ui.text(label);
        });
    }
}

fn offer_category_menu(ui: &mut Ui<'_>, response: &Response, lang: Lang) {
    ui.context_menu(response).children(|ui| {
        if ui
            .menu_item(lang.pick("新建分类", "New category"))
            .icon(IconName::FolderPlus)
            .clicked()
        {
            ui.open_dialog(NEW_CATEGORY);
        }
        if ui
            .menu_item(lang.pick("导出工作区…", "Export workspaces…"))
            .clicked()
        {
            ui.show_file_dialog("export-workspaces", FileDialog::save_file());
        }
        if ui
            .menu_item(lang.pick("导入工作区…", "Import workspaces…"))
            .clicked()
        {
            ui.show_file_dialog("import-workspaces", FileDialog::open_file());
        }
    });
}

/// The menu on a category row: everything that changes the category itself.
/// Choices are collected in `edits` and applied once the tree is built.
fn category_menu(
    ui: &mut Ui<'_>,
    response: &Response,
    row: &Row,
    edits: &Cell<Option<TreeAction>>,
    lang: Lang,
) {
    let id = row.id;
    ui.context_menu(response).children(|ui| {
        if ui
            .menu_item(lang.pick("添加仓库到此分类…", "Add repository to category…"))
            .icon(IconName::FolderPlus)
            .clicked()
        {
            edits.set(Some(TreeAction::AddRepo(id)));
        }
        if ui
            .menu_item(lang.pick("刷新分类仓库", "Refresh category repositories"))
            .icon(IconName::Refresh)
            .disabled(row.repos.is_empty())
            .clicked()
        {
            edits.set(Some(TreeAction::RefreshCategory(id)));
        }
        if ui
            .menu_item(lang.pick("获取分类仓库", "Fetch category repositories"))
            .disabled(row.repos.is_empty())
            .clicked()
        {
            edits.set(Some(TreeAction::FetchCategory(id)));
        }
        if ui
            .menu_item(lang.pick("拉取分类仓库", "Pull category repositories"))
            .disabled(row.repos.is_empty())
            .clicked()
        {
            edits.set(Some(TreeAction::PullCategory(id)));
        }
        if ui
            .menu_item(lang.pick("删除分类", "Delete category"))
            .icon(IconName::Close)
            .danger()
            .clicked()
        {
            edits.set(Some(TreeAction::DeleteCategory(id)));
        }
        ui.menu_separator();
        if ui
            .menu_item(lang.pick("重命名分类", "Rename category"))
            .icon(IconName::Edit)
            .clicked()
        {
            edits.set(Some(TreeAction::Rename(id)));
        }
        let _ = ui
            .submenu(lang.pick("更改图标", "Change icon"))
            .icon(IconName::Image)
            .children(|ui| {
                for (at, &icon) in CATEGORY_ICONS.iter().enumerate() {
                    let (zh, en) = CATEGORY_ICON_NAMES[at];
                    if ui
                        .menu_item(lang.text(zh, en))
                        .icon(icon)
                        .checked(icon == row.icon)
                        .clicked()
                    {
                        edits.set(Some(TreeAction::Icon(id, at)));
                    }
                }
            });
        let _ = ui
            .submenu(lang.pick("更改颜色", "Change color"))
            .icon(IconName::Palette)
            .children(|ui| {
                for (at, &color) in CATEGORY_COLORS.iter().enumerate() {
                    let (zh, en) = CATEGORY_COLOR_NAMES[at];
                    if ui
                        .menu_item(lang.text(zh, en))
                        .checked(color == row.color)
                        .clicked()
                    {
                        edits.set(Some(TreeAction::Color(id, at)));
                    }
                }
                ui.menu_separator();
                if ui
                    .menu_item(lang.pick("自定义颜色…", "Custom color…"))
                    .icon(IconName::Palette)
                    .clicked()
                {
                    edits.set(Some(TreeAction::CustomColor(id)));
                }
            });
    });
}

#[allow(
    clippy::too_many_arguments,
    reason = "the menu edits the live tree after rendering"
)]
fn repository_menu(
    ui: &mut Ui<'_>,
    response: &Response,
    repo: &RepoRow,
    category: u64,
    categories: &[Row],
    picked: &Cell<Option<Pick>>,
    edits: &Cell<Option<TreeAction>>,
    lang: Lang,
) {
    ui.context_menu(response).children(|ui| {
        if ui
            .menu_item(lang.pick("打开仓库", "Open repository"))
            .icon(IconName::GitBranch)
            .clicked()
        {
            picked.set(Some(Pick::Repo(repo.path.clone())));
        }
        folder_actions(ui, &repo.path, lang);
        ui.menu_separator();
        if ui
            .menu_item(lang.pick("刷新仓库", "Refresh repository"))
            .icon(IconName::Refresh)
            .clicked()
        {
            edits.set(Some(TreeAction::RefreshRepo(repo.path.clone())));
        }
        let pin = if repo.pinned {
            lang.pick("取消总览置顶", "Unpin from overview")
        } else {
            lang.pick("在总览置顶", "Pin in overview")
        };
        if ui
            .menu_item(pin)
            .icon(if repo.pinned {
                IconName::PinOff
            } else {
                IconName::Pin
            })
            .clicked()
        {
            edits.set(Some(TreeAction::TogglePin(repo.path.clone())));
        }
        if ui
            .menu_item(lang.pick("在终端中打开", "Open in terminal"))
            .icon(IconName::Terminal)
            .clicked()
        {
            edits.set(Some(TreeAction::OpenTerminal(repo.path.clone())));
        }
        if ui
            .menu_item(lang.pick("重新定位…", "Relocate…"))
            .icon(IconName::FolderOpen)
            .clicked()
        {
            edits.set(Some(TreeAction::RelocateRepo(repo.path.clone())));
        }
        ui.menu_separator();
        if ui
            .menu_item(lang.pick("从工作区移除", "Remove from workspace"))
            .icon(IconName::Close)
            .danger()
            .clicked()
        {
            edits.set(Some(TreeAction::RemoveRepo(repo.path.clone())));
        }
        if categories.len() > 1 {
            ui.submenu(lang.pick("移动到分类", "Move to category"))
                .icon(IconName::Move)
                .children(|ui| {
                    for row in categories.iter().filter(|row| row.id != category) {
                        if ui.menu_item(&row.name).icon(row.icon).clicked() {
                            edits.set(Some(TreeAction::MoveRepo(repo.path.clone(), row.id)));
                        }
                    }
                });
        }
    });
}

fn directory_menu(ui: &mut Ui<'_>, response: &Response, repo: &Path, dir: &str, lang: Lang) {
    ui.context_menu(response).children(|ui| {
        folder_actions(ui, &repo.join(dir), lang);
        if ui
            .menu_item(lang.pick("复制相对路径", "Copy relative path"))
            .icon(IconName::Copy)
            .clicked()
        {
            ui.copy_text(dir);
        }
    });
}

fn folder_actions(ui: &mut Ui<'_>, path: &Path, lang: Lang) {
    let absolute = elk_core::config::expand_path(&path.to_string_lossy());
    let absolute = std::path::absolute(&absolute).unwrap_or(absolute);
    if ui
        .menu_item(lang.pick("在文件管理器中打开", "Open in file manager"))
        .icon(IconName::FolderOpen)
        .clicked()
        && let Err(err) = data::open_folder(&absolute)
    {
        tracing::warn!(path = %absolute.display(), "open folder: {err}");
        ui.toast(lang.pick("无法打开目录", "Cannot open folder"))
            .description(absolute.display())
            .warning();
    }
    if ui
        .menu_item(lang.pick("复制绝对路径", "Copy absolute path"))
        .icon(IconName::Copy)
        .clicked()
    {
        ui.copy_text(absolute.display());
    }
}

fn category_dialog(
    ui: &mut Ui<'_>,
    selected: &mut Option<Node>,
    picked: &Cell<Option<Pick>>,
    data: &mut Data,
    drafts: &mut Drafts,
    lang: Lang,
) {
    ui.dialog(NEW_CATEGORY)
        .title(lang.pick("新建分类", "New category"))
        .children(|ui| {
            let submitted = ui
                .text_input(&mut drafts.draft)
                .placeholder(lang.pick("分类名称", "Category name"))
                .autofocus()
                .submitted();
            let ready = !drafts.draft.trim().is_empty();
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
                drafts.draft.clear();
                ui.close_dialog(NEW_CATEGORY);
            } else if (create || submitted) && ready {
                let name = std::mem::take(&mut drafts.draft);
                if let Some(id) = data.add_workspace(&name) {
                    *selected = Some(Node::Workspace(id));
                    picked.set(Some(Pick::Dashboard));
                    ui.close_dialog(NEW_CATEGORY);
                }
            }
        });
    if ui.dialog_dismissed(NEW_CATEGORY) {
        drafts.draft.clear();
    }
}

fn rename_dialog(ui: &mut Ui<'_>, data: &mut Data, drafts: &mut Drafts, lang: Lang) {
    let Some(id) = drafts.renaming else {
        return;
    };
    ui.dialog(RENAME_CATEGORY)
        .title(lang.pick("重命名分类", "Rename category"))
        .children(|ui| {
            let submitted = ui
                .text_input(&mut drafts.draft)
                .placeholder(lang.pick("分类名称", "Category name"))
                .autofocus()
                .submitted();
            let ready = !drafts.draft.trim().is_empty();
            let (cancel, save) = ui
                .row()
                .w_fill()
                .gap(metrics::GAP_BLOCK)
                .items_center()
                .justify_end()
                .children(|ui| {
                    let cancel = ui.button(lang.pick("取消", "Cancel")).ghost().clicked();
                    let save = ui
                        .button(lang.pick("保存", "Save"))
                        .primary()
                        .disabled(!ready)
                        .clicked();
                    (cancel, save)
                });
            if cancel {
                drafts.draft.clear();
                drafts.renaming = None;
                ui.close_dialog(RENAME_CATEGORY);
            } else if (save || submitted) && ready {
                let name = std::mem::take(&mut drafts.draft);
                data.rename_workspace(id, &name);
                drafts.renaming = None;
                ui.close_dialog(RENAME_CATEGORY);
            }
        });
    if ui.dialog_dismissed(RENAME_CATEGORY) {
        drafts.draft.clear();
        drafts.renaming = None;
    }
}

fn color_dialog(ui: &mut Ui<'_>, data: &mut Data, drafts: &mut Drafts, lang: Lang) {
    let Some(id) = drafts.editing_color else {
        return;
    };
    ui.dialog(CATEGORY_COLOR)
        .title(lang.pick("自定义分类颜色", "Custom category color"))
        .children(|ui| {
            let changed = ui
                .color_picker(&mut drafts.draft_color)
                .presets(CATEGORY_COLORS)
                .changed();
            if changed {
                data.set_color(id, drafts.draft_color);
            }
            let (cancel, done) = ui
                .row()
                .w_fill()
                .gap(metrics::GAP_BLOCK)
                .items_center()
                .justify_end()
                .children(|ui| {
                    let cancel = ui.button(lang.pick("取消", "Cancel")).ghost().clicked();
                    let done = ui.button(lang.pick("完成", "Done")).primary().clicked();
                    (cancel, done)
                });
            if cancel {
                data.set_color(id, drafts.color_before);
                drafts.editing_color = None;
                ui.close_dialog(CATEGORY_COLOR);
            } else if done {
                drafts.editing_color = None;
                ui.close_dialog(CATEGORY_COLOR);
            }
        });
    if ui.dialog_dismissed(CATEGORY_COLOR) {
        data.set_color(id, drafts.color_before);
        drafts.editing_color = None;
    }
}
