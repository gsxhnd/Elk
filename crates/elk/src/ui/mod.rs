//! Window shell: the sidebar with the project tree on the left, the open
//! repositories and the active page on the right, the task panel under it and
//! the status bar along the bottom. The pages render the repository data the
//! scan pool returns; see [`crate::data`].

pub(crate) mod chrome;
mod dashboard;
mod diffview;
mod graph;
pub(crate) mod metrics;
#[allow(
    dead_code,
    reason = "the sample dataset feeds the screenshot binary and the tests"
)]
pub(crate) mod mock;
mod parts;
mod repo;
pub mod settings;
mod shortcut_settings;
mod sidebar;
mod status;
mod tabs;
mod tasks;

use std::cell::Cell;
use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;

use cpui::{CursorIcon, IconName, Motion, Rect, Sizing, Sort, Style, Ui};
use elk_core::config::UiConfig;
use elk_core::model::TaskKind;

use crate::data::Data;
use crate::i18n::Lang;
use crate::shortcuts::Command;
use crate::theme;
use dashboard::dashboard;
use parts::{Spacing, canvas, entrance, island, pane_progress};
use repo::{RepoState, repo_view};
use sidebar::{Pick, sidebar};
use status::status_bar;
use tabs::workspace_tabs;
use tasks::task_panel;

/// Key of the settings window opened from the status bar and with ⌘, / Ctrl+,.
pub const SETTINGS: &str = "settings";
/// Key of the folder dialog that adds repositories from the dashboard and the
/// tab rail.
pub const ADD_REPO: &str = "add-repo";
/// Key of the folder dialog that scans a directory for repositories.
pub const SCAN_DIR: &str = "scan-dir";
const SIDEBAR_MIN: f32 = 180.0;
const SIDEBAR_MAX: f32 = 320.0;
// CPUI includes this divider in the split in addition to the sidebar width.
const SPLIT_HANDLE: f32 = 5.0;
/// The widest gap the pane spacing setting allows between the panes.
const PANE_GAP_MAX: f32 = 16.0;

/// Which page of a repository the sample shell opens on.
#[allow(dead_code, reason = "the screenshot binary picks the page")]
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SamplePage {
    Changes,
    History,
    HistoryDiff,
    BranchPanel,
}

/// The pages of the main column.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub enum MainTab {
    #[default]
    Dashboard,
    /// The repository at this path.
    Repo(PathBuf),
}

/// A node of the sidebar tree.
#[derive(Clone, PartialEq, Eq, Hash)]
pub enum Node {
    /// The workspace with this stable id in [`Data::workspaces`].
    Workspace(u64),
    /// The repository at this path.
    Repo(PathBuf),
    /// A directory of that repository.
    Dir(PathBuf, String),
}

/// State of the shell: which pane is open and the few sizes worth keeping.
#[derive(Default)]
pub struct ShellState {
    /// The node selected in the sidebar tree.
    selected: Option<Node>,
    main_tab: MainTab,
    /// Whether the dashboard has a tab of its own.
    dashboard_open: bool,
    /// The repositories open in tabs, by path.
    open_tabs: Vec<PathBuf>,
    search: String,
    dashboard_rows: BTreeSet<PathBuf>,
    dashboard_filter: dashboard::Filter,
    closed_tabs: Vec<PathBuf>,
    tab_order: Vec<MainTab>,
    pinned_tabs: Vec<PathBuf>,
    scan_preview: Vec<PathBuf>,
    scan_selected: BTreeSet<PathBuf>,
    scan_workspace: Option<u64>,
    dashboard_sort: Option<Sort>,
    task_panel_open: bool,
    task_panel_height: f32,
    /// Whether the sidebar is shown.
    sidebar_open: bool,
    sidebar_width: f32,
    /// Drafts of the sidebar's category dialogs.
    sidebar_drafts: sidebar::Drafts,
    repositories: HashMap<PathBuf, RepoState>,
}

impl ShellState {
    /// The shell on the dashboard, with no repository tab open.
    pub fn new() -> Self {
        Self {
            dashboard_open: true,
            sidebar_open: true,
            sidebar_width: 204.0,
            ..Self::default()
        }
    }

    pub fn restore_tabs_ordered(
        &mut self,
        tabs: &[PathBuf],
        active: Option<PathBuf>,
        closed: &[PathBuf],
        order: &[String],
        dashboard_open: bool,
    ) {
        self.open_tabs = tabs.to_vec();
        self.closed_tabs = closed.to_vec();
        self.dashboard_open = dashboard_open;
        if order.is_empty() {
            self.tab_order = dashboard_open
                .then_some(MainTab::Dashboard)
                .into_iter()
                .chain(tabs.iter().cloned().map(MainTab::Repo))
                .collect();
        } else {
            self.tab_order = order
                .iter()
                .filter_map(|item| {
                    if item == "dashboard" {
                        dashboard_open.then_some(MainTab::Dashboard)
                    } else {
                        let path = PathBuf::from(item);
                        tabs.contains(&path).then_some(MainTab::Repo(path))
                    }
                })
                .collect();
            if dashboard_open && !self.tab_order.contains(&MainTab::Dashboard) {
                self.tab_order.insert(0, MainTab::Dashboard);
            }
            for path in tabs {
                if !self
                    .tab_order
                    .iter()
                    .any(|tab| tab == &MainTab::Repo(path.clone()))
                {
                    self.tab_order.push(MainTab::Repo(path.clone()));
                }
            }
        }
        self.main_tab = match active {
            Some(path) if self.open_tabs.contains(&path) => MainTab::Repo(path),
            _ if dashboard_open => MainTab::Dashboard,
            _ => tabs
                .first()
                .cloned()
                .map(MainTab::Repo)
                .unwrap_or(MainTab::Dashboard),
        };
    }

    pub fn focused_repo(&self) -> Option<PathBuf> {
        match &self.main_tab {
            MainTab::Repo(path) => Some(path.clone()),
            MainTab::Dashboard => None,
        }
    }

    pub fn tab_session(&self) -> crate::data::TabSession {
        let order = self
            .tab_order
            .iter()
            .filter_map(|tab| match tab {
                MainTab::Dashboard => self.dashboard_open.then(|| "dashboard".to_owned()),
                MainTab::Repo(path) => self
                    .open_tabs
                    .contains(path)
                    .then(|| path.to_string_lossy().into_owned()),
            })
            .collect();
        let active = self
            .focused_repo()
            .filter(|repo| self.open_tabs.contains(repo));
        crate::data::TabSession {
            open: self.open_tabs.clone(),
            active,
            closed: self.closed_tabs.clone(),
            order,
            dashboard_open: self.dashboard_open,
        }
    }

    /// The shell as the sample dataset shows it: the dashboard plus three
    /// repository tabs. The screenshot binary and the interaction tests use it.
    #[allow(
        dead_code,
        reason = "the screenshot binary and the tests open this shell"
    )]
    pub fn sample() -> Self {
        let open_tabs = [0, 2, 7]
            .iter()
            .map(|&index| PathBuf::from(mock::REPOS[index].path))
            .collect();
        Self {
            open_tabs,
            ..Self::new()
        }
    }

    /// The sample shell on the repository at `index` of the sample dataset.
    #[allow(dead_code, reason = "the screenshot binary opens this page")]
    pub fn sample_repo(index: usize) -> Self {
        Self::sample_repo_on(index, SamplePage::Changes)
    }

    /// The sample shell on the repository at `index`, opened on one of its
    /// pages. The changes page starts with a file selected, so the screenshot
    /// binary can show the diff panel at work.
    #[allow(dead_code, reason = "the screenshot binary opens this page")]
    pub fn sample_repo_on(index: usize, page: SamplePage) -> Self {
        let path = PathBuf::from(mock::REPOS[index].path);
        let mut state = Self::sample();
        if !state.open_tabs.contains(&path) {
            state.open_tabs.push(path.clone());
        }
        state.main_tab = MainTab::Repo(path.clone());
        let repository = state.repositories.entry(path).or_default();
        match page {
            SamplePage::Changes => {
                repository.tab = repo::RepoTab::Changes;
                repository.selected = Some(("src/main.rs".to_owned(), crate::data::Side::Staged));
                // The screenshots show the side-by-side diff at its best.
                repository.diff_view = repo::DiffView::Split;
            }
            SamplePage::History | SamplePage::HistoryDiff => {
                repository.branch_panel = None;
                repository.selected_commit = Some("a41f9c2".to_owned());
                if page == SamplePage::HistoryDiff {
                    repository.selected_commit_file = Some("src/main.rs".to_owned());
                    repository.diff_view = repo::DiffView::Split;
                }
            }
            SamplePage::BranchPanel => repository.branch_panel = Some(repo::RepoTab::History),
        }
        state
    }

    /// The shell with the task panel open or closed.
    #[allow(dead_code, reason = "the screenshot binary shows the panel")]
    pub fn tasks_open(mut self, open: bool) -> Self {
        self.task_panel_open = open;
        self
    }

    pub fn open_tasks(&mut self) {
        self.task_panel_open = true;
    }
}

/// Opens the repository at `path` in a tab and shows its changes.
fn open_repo(open_tabs: &mut Vec<PathBuf>, main_tab: &mut MainTab, path: PathBuf) {
    if !open_tabs.contains(&path) {
        open_tabs.push(path.clone());
    }
    *main_tab = MainTab::Repo(path);
}

/// The parts of the state the main column reads and writes.
pub(super) struct Main<'a> {
    pub(super) main_tab: &'a mut MainTab,
    pub(super) open_tabs: &'a mut Vec<PathBuf>,
    pub(super) dashboard_open: &'a mut bool,
    search: &'a mut String,
    rows: &'a mut BTreeSet<PathBuf>,
    filter: &'a mut dashboard::Filter,
    closed_tabs: &'a mut Vec<PathBuf>,
    tab_order: &'a mut Vec<MainTab>,
    pinned_tabs: &'a mut Vec<PathBuf>,
    scan_preview: &'a mut Vec<PathBuf>,
    scan_selected: &'a mut BTreeSet<PathBuf>,
    scan_workspace: &'a mut Option<u64>,
    sort: &'a mut Option<Sort>,
    repositories: &'a mut HashMap<PathBuf, RepoState>,
    data: &'a mut Data,
    task_panel_open: bool,
    task_panel_height: &'a mut f32,
    task_panel_progress: f32,
}

impl Main<'_> {
    pub(super) fn close_tab(&mut self, tab: MainTab) {
        match tab {
            MainTab::Dashboard => *self.dashboard_open = false,
            MainTab::Repo(path) => {
                self.open_tabs.retain(|open| open != &path);
                self.closed_tabs.push(path.clone());
                self.data.mark_closed(&path);
            }
        }
    }
}

/// Builds the window, returning the visible bounds and reveal progress of the
/// sidebar's native backdrop.
pub fn shell(
    ui: &mut Ui<'_>,
    state: &mut ShellState,
    data: &mut Data,
    config: &UiConfig,
    lang: Lang,
) -> Option<(Rect, f32)> {
    if ui.action(Command::ToggleSidebar) {
        state.sidebar_open = !state.sidebar_open;
    }
    if ui.action(Command::ToggleTasks) {
        state.task_panel_open = !state.task_panel_open;
    }
    // Keep the task animation in the shell's scope while the sidebar changes the split.
    let task_panel_progress = pane_progress(ui, "tasks", state.task_panel_open);
    let t = ui.theme();
    let spacing = Spacing::new(config.block_gap);
    let ShellState {
        selected,
        main_tab,
        dashboard_open,
        open_tabs,
        search,
        dashboard_rows,
        dashboard_filter,
        dashboard_sort,
        closed_tabs,
        tab_order,
        pinned_tabs,
        scan_preview,
        scan_selected,
        scan_workspace,
        task_panel_open,
        task_panel_height,
        sidebar_open,
        sidebar_width,
        sidebar_drafts,
        repositories,
    } = state;
    sidebar::finish_add_repo(ui, data, sidebar_drafts, lang);
    let mut main = Main {
        main_tab,
        open_tabs,
        dashboard_open,
        search,
        rows: dashboard_rows,
        filter: dashboard_filter,
        closed_tabs,
        tab_order,
        pinned_tabs,
        scan_preview,
        scan_selected,
        scan_workspace,
        sort: dashboard_sort,
        repositories,
        data,
        task_panel_open: *task_panel_open,
        task_panel_height,
        task_panel_progress,
    };
    // The tree reports what was selected while it is built.
    let picked = Cell::new(None::<Pick>);

    let chrome_fill = theme::chrome(&t);
    let transparent = cfg!(target_os = "macos") && config.window_transparency;
    let (sidebar_opacity, status_opacity) = if transparent {
        (
            config.glass_opacity as f32,
            config.status_bar_opacity as f32,
        )
    } else {
        (1.0, 1.0)
    };
    // One gap around the window and between the panes, so the sidebar, the
    // main column and the status bar can each round all four corners.
    let gap = (config.pane_gap as f32).clamp(0.0, PANE_GAP_MAX);
    let shell = ui.column().fill().p(gap).gap(gap);
    let shell = if transparent {
        shell
    } else if cfg!(target_os = "macos") {
        // Keep the seams visible against the status bar, which is chrome-colored.
        shell.bg(chrome_fill.mix(t.border, 0.5))
    } else {
        shell.bg(chrome_fill)
    };
    shell.children(|ui| {
        let backdrop = ui.stack().fill().min_h(0.0).children(|ui| {
            let progress = pane_progress(ui, "sidebar", *sidebar_open);
            let limit =
                (ui.window_size().0 - SIDEBAR_MIN - SPLIT_HANDLE).clamp(SIDEBAR_MIN, SIDEBAR_MAX);
            let full_width = (*sidebar_width).clamp(SIDEBAR_MIN, limit);
            let settled = progress == 1.0;
            // The width the sidebar shows this frame. The divider is drawn last
            // and may change `sidebar_width` for the next one.
            let visible = if progress <= 0.0 {
                0.0
            } else if settled {
                full_width
            } else {
                ((full_width + SPLIT_HANDLE) * progress - SPLIT_HANDLE).max(0.0)
            };
            let overview = *main.dashboard_open && *main.main_tab == MainTab::Dashboard;
            if visible > 0.0 {
                ui.with_theme(t, |ui| {
                    // The pane keeps the sidebar's preferred width while it
                    // animates; the clip stops its rows from reflowing.
                    ui.container(
                        Style::column()
                            .w(Sizing::Fixed(visible))
                            .h_fill()
                            .overflow_hidden(),
                    )
                    .children(|ui| {
                        ui.container(island(&t, sidebar_opacity))
                            .w(if settled {
                                Sizing::FILL
                            } else {
                                Sizing::Fixed(full_width)
                            })
                            .h_fill()
                            .opacity(progress)
                            .disabled(!*sidebar_open)
                            .children(|ui| {
                                sidebar(
                                    ui,
                                    selected,
                                    &picked,
                                    overview,
                                    main.data,
                                    sidebar_drafts,
                                    lang,
                                )
                            });
                    });
                });
            }
            // The main column starts one gap right of the sidebar, leaving the
            // sidebar itself transparent to its native backdrop.
            let canvas_x = gap + visible + gap;
            ui.key("workbench-content", |ui| {
                ui.column()
                    .fill()
                    .min_w(0.0)
                    .ml(visible)
                    .pl(gap)
                    .children(|ui| {
                        ui.container(canvas(&t)).fill().children(|ui| {
                            main_column(ui, &mut main, canvas_x, visible > 0.0, spacing, lang);
                        });
                    });
            });
            // The divider over both panes, so its grab area stays free however
            // narrow the gap is.
            if settled && *sidebar_open {
                divider(
                    ui,
                    sidebar_width,
                    SIDEBAR_MIN,
                    limit,
                    visible + gap / 2.0 - SPLIT_HANDLE / 2.0,
                );
            }
            // The sidebar's own rectangle: inset by the shell's padding, and as
            // tall as the stack above the status bar and its gap.
            let height = ui.window_size().1 - metrics::ROW_STATUS * t.text_scale - gap * 3.0;
            (transparent && visible > 0.0 && height > 0.0)
                .then(|| (Rect::new(gap, gap, visible, height), progress))
        });
        if let Some(pick) = picked.take() {
            match pick {
                Pick::Dashboard => {
                    *main.dashboard_open = true;
                    *main.main_tab = MainTab::Dashboard;
                }
                Pick::Repo(path) => {
                    open_repo(&mut *main.open_tabs, &mut *main.main_tab, path);
                }
            }
        }
        if !main.data.workspaces_locked {
            let registered = main.data.repo_paths();
            main.open_tabs.retain(|repo| registered.contains(repo));
            main.closed_tabs.retain(|repo| registered.contains(repo));
            main.repositories
                .retain(|repo, _| registered.contains(repo));
            page_of(&mut main);
        }
        status_bar(ui, main.data, spacing, status_opacity, lang);
        backdrop
    })
}

/// The divider between the sidebar and the main column: an invisible strip as
/// wide as the grab area, centered on the gap and drawn over both panes.
/// Dragging it moves the sidebar's width; both panes take the new width on the
/// next frame, so the gap between them never wobbles while dragging.
fn divider(ui: &mut Ui<'_>, width: &mut f32, min: f32, max: f32, x: f32) {
    let (_, strip) = ui
        .column()
        .ml(x)
        .w(SPLIT_HANDLE)
        .h_fill()
        .children_with_response(|_| {});
    let pointer = ui.input().pointer.map(|at| at.0);
    let pressed = ui.input().pressed;
    let down = ui.input().down;
    if strip.hovered() {
        ui.set_cursor(CursorIcon::ResizeHorizontal);
    }
    ui.local_mut(
        "sidebar-divider",
        || None::<(f32, f32)>,
        |drag| {
            // `pressed` on the response stays true while the button is held, so
            // the drag starts on the frame the press itself arrives.
            if pressed && strip.pressed() {
                if let Some(at) = pointer {
                    *drag = Some((at, *width));
                }
            } else if let Some((start, from)) = *drag {
                match (down, pointer) {
                    (true, Some(at)) => *width = (from + (at - start)).clamp(min, max),
                    (false, _) => *drag = None,
                    _ => {}
                }
            }
        },
    );
}

/// The title rail, page canvas and docked tasks. The rail reserves space for
/// the window buttons when the sidebar is hidden.
fn main_column(
    ui: &mut Ui<'_>,
    main: &mut Main<'_>,
    canvas_x: f32,
    sidebar_shown: bool,
    spacing: Spacing,
    lang: Lang,
) {
    if ui.action(Command::CloseTab)
        && let Some(tab) = page_of(main)
    {
        main.close_tab(tab);
    }
    if ui.action(Command::ReopenTab)
        && let Some(path) = main.closed_tabs.pop()
    {
        open_repo(&mut *main.open_tabs, &mut *main.main_tab, path);
    }
    let focus_search = ui.action(Command::Search);
    if focus_search {
        *main.dashboard_open = true;
        *main.main_tab = MainTab::Dashboard;
    }
    // The folder dialogs opened from the dashboard and the tab rail land here,
    // where the workspace to add into is known.
    handle_folder_dialogs(ui, main, lang);
    // A row of the dashboard table reports the repository to open.
    let open = Cell::new(None::<PathBuf>);
    let t = ui.theme();
    ui.column().fill().bg(t.background).children(|ui| {
        workspace_tabs(ui, main, canvas_x, sidebar_shown, lang);
        ui.separator();
        let page = page_of(main);
        // A page fades and rises into place whenever the active tab changes. Keyed
        // on the page so switching back to a previous one replays the transition.
        let reveal = entrance(
            ui,
            ("page", page.clone()),
            Motion::new(0.26).cubic_bezier(0.16, 1.0, 0.3, 1.0),
        );
        ui.column()
            .fill()
            .min_h(0.0)
            .opacity(reveal)
            .offset(0.0, (1.0 - reveal) * 8.0)
            .children(|ui| match page {
                Some(MainTab::Dashboard) => {
                    dashboard(
                        ui,
                        &mut *main.rows,
                        &mut *main.sort,
                        &mut *main.search,
                        &mut *main.filter,
                        focus_search,
                        main.data,
                        &open,
                        spacing,
                        lang,
                    );
                }
                Some(MainTab::Repo(path)) => {
                    let state = main.repositories.entry(path.clone()).or_default();
                    ui.key(&path, |ui| {
                        repo_view(ui, &path, state, main.data, spacing, lang)
                    });
                }
                None => {
                    ui.column().fill().center().children(|ui| {
                        ui.empty(lang.pick("没有打开的页面", "Nothing open"))
                            .icon(IconName::Folders)
                            .description(lang.pick(
                                "打开仓库总览，或从侧栏选择一个仓库。",
                                "Open the overview or choose a repository from the sidebar.",
                            ))
                            .children(|ui| {
                                if ui
                                    .button(lang.pick("打开总览", "Open overview"))
                                    .icon(IconName::Table)
                                    .outline()
                                    .clicked()
                                {
                                    *main.dashboard_open = true;
                                    *main.main_tab = MainTab::Dashboard;
                                }
                            });
                    });
                }
            });
        task_panel(
            ui,
            main.data,
            main.task_panel_open,
            main.task_panel_progress,
            spacing,
            lang,
            main.task_panel_height,
        );
    });
    if let Some(path) = open.take() {
        open_repo(&mut *main.open_tabs, &mut *main.main_tab, path);
    }
}

/// Applies the results of the "add repository" and "scan directory" dialogs.
fn handle_folder_dialogs(ui: &mut Ui<'_>, main: &mut Main<'_>, lang: Lang) {
    let dropped = ui.dropped_files().to_vec();
    for path in dropped {
        add_and_open_repo(ui, main, &path, lang);
    }
    if let Some([path]) = ui.file_dialog_result(ADD_REPO) {
        add_and_open_repo(ui, main, &path.clone(), lang);
    } else if matches!(
        ui.file_dialog_outcome(ADD_REPO),
        Some(cpui::FileDialogOutcome::Unavailable)
    ) {
        ui.toast(lang.pick(
            "这个系统无法打开目录选择框，请用拖放添加仓库。",
            "This system cannot show a folder dialog; drag repositories in instead.",
        ))
        .warning();
    }
    if let Some([path]) = ui.file_dialog_result(SCAN_DIR) {
        let path = path.clone();
        let found = main.data.preview_discover(path);
        *main.scan_workspace = Some(main.data.default_workspace());
        main.scan_selected.clear();
        main.scan_selected.extend(found.iter().cloned());
        *main.scan_preview = found;
        ui.open_dialog("scan-preview");
    }
    scan_preview_dialog(ui, main, lang);
    if let Some([path]) = ui.file_dialog_result("init-repo") {
        let path = path.clone();
        let _ = main.data.submit_one(TaskKind::InitRepo, &path);
    }
}

fn add_and_open_repo(ui: &mut Ui<'_>, main: &mut Main<'_>, path: &std::path::Path, lang: Lang) {
    let normalized = elk_core::config::normalize_path(path);
    let registered = main
        .data
        .repo_paths()
        .into_iter()
        .find(|repo| elk_core::config::normalize_path(repo) == normalized);
    if let Some(repo) = registered {
        open_repo(&mut *main.open_tabs, &mut *main.main_tab, repo);
    } else if elk_core::read::open_repo(&normalized).is_ok() {
        let workspace = main.data.default_workspace();
        main.data.add_repos_to(workspace, vec![normalized.clone()]);
        open_repo(&mut *main.open_tabs, &mut *main.main_tab, normalized);
    } else {
        ui.toast(lang.pick(
            "所选目录不是 Git 仓库",
            "The selected folder is not a Git repository",
        ))
        .warning();
    }
}

fn scan_preview_dialog(ui: &mut Ui<'_>, main: &mut Main<'_>, lang: Lang) {
    ui.dialog("scan-preview")
        .title(lang.pick("扫描结果", "Scan results"))
        .children(|ui| {
            if main.scan_preview.is_empty() {
                ui.text(lang.pick("没有发现仓库", "No repositories found"));
            }
            ui.scroll().h(240.0).children(|ui| {
                for path in main.scan_preview.iter() {
                    let mut checked = main.scan_selected.contains(path);
                    ui.checkbox(&mut checked, data_label(path));
                    if checked {
                        main.scan_selected.insert(path.clone());
                    } else {
                        main.scan_selected.remove(path);
                    }
                }
            });
            let count = main.scan_selected.len();
            if ui
                .button(lang.text(
                    format_args!("添加 {count} 个仓库"),
                    format_args!("Add {count} repositories"),
                ))
                .primary()
                .disabled(count == 0)
                .clicked()
            {
                let workspace = main
                    .scan_workspace
                    .unwrap_or_else(|| main.data.default_workspace());
                let selected: Vec<_> = main.scan_selected.iter().cloned().collect();
                main.data.add_repos_to(workspace, selected);
                main.scan_preview.clear();
                main.scan_selected.clear();
                ui.close_dialog("scan-preview");
            }
        });
}

fn data_label(path: &std::path::Path) -> String {
    crate::data::display_path(path)
}

/// The page to show: the selected tab while it is open, else the one that
/// takes its place. `None` once every tab is closed.
fn page_of(main: &mut Main<'_>) -> Option<MainTab> {
    let open = match &*main.main_tab {
        MainTab::Dashboard => *main.dashboard_open,
        MainTab::Repo(path) => main.open_tabs.contains(path),
    };
    if open {
        return Some(main.main_tab.clone());
    }
    let fallback = if *main.dashboard_open {
        Some(MainTab::Dashboard)
    } else {
        main.open_tabs
            .first()
            .map(|path| MainTab::Repo(path.clone()))
    };
    if let Some(tab) = &fallback {
        *main.main_tab = tab.clone();
    }
    fallback
}

#[cfg(test)]
mod interaction {
    use cpui::{App, Context, FrameOutput, Key, Offscreen, Ui};

    use super::{ShellState, UiConfig, shell};
    use crate::data::Data;
    use crate::i18n::Lang;

    struct Harness {
        state: ShellState,
        data: Data,
        config: UiConfig,
    }

    impl App for Harness {
        fn ui(&mut self, ui: &mut Ui<'_>) {
            shell(ui, &mut self.state, &mut self.data, &self.config, Lang::Zh);
        }
    }

    fn names(data: &Data) -> Vec<String> {
        data.workspaces
            .iter()
            .map(|workspace| workspace.name.clone())
            .collect()
    }

    fn repos(data: &Data) -> Vec<Vec<String>> {
        data.workspaces
            .iter()
            .map(|workspace| {
                workspace
                    .repos
                    .iter()
                    .map(|repo| crate::data::repo_name(repo))
                    .collect()
            })
            .collect()
    }

    /// Presses, moves, and releases across frames, the way a drag arrives.
    fn drag(
        ctx: &mut Context,
        target: &mut Offscreen,
        app: &mut Harness,
        from: (f32, f32),
        to: (f32, f32),
    ) {
        ctx.input.pointer = Some(from);
        ctx.input.pressed = true;
        ctx.input.down = true;
        ctx.frame(target, app);
        ctx.input.pointer = Some(((from.0 + to.0) / 2.0, (from.1 + to.1) / 2.0));
        ctx.input.down = true;
        ctx.frame(target, app);
        ctx.input.pointer = Some(to);
        ctx.input.down = true;
        ctx.frame(target, app);
        ctx.input.released = true;
        ctx.input.down = false;
        ctx.frame(target, app);
    }

    fn fresh() -> (Context, Offscreen, Harness) {
        let mut app = Harness {
            state: ShellState::sample(),
            data: Data::sample(),
            config: UiConfig::default(),
        };
        let mut ctx = Context::new(crate::theme::light());
        let mut target = Offscreen::new(1180.0, 760.0, 1.0).unwrap();
        ctx.frame(&mut target, &mut app);
        (ctx, target, app)
    }

    /// The three panes float over the window's backdrop: one gap around the
    /// window and between them, and all four corners of each pane rounded.
    fn panes_at_gap(pane_gap: f64) {
        let config = UiConfig {
            pane_gap,
            ..UiConfig::default()
        };
        let mut app = Harness {
            state: ShellState::sample(),
            data: Data::sample(),
            config,
        };
        let mut theme = crate::theme::light();
        theme.motion = 0.0;
        let mut ctx = Context::new(theme);
        let mut target = Offscreen::new_transparent(1180.0, 760.0, 1.0).unwrap();
        ctx.frame(&mut target, &mut app);
        let snapshot = target.snapshot();
        let alpha = |x: usize, y: usize| snapshot.pixels[y * snapshot.width as usize + x] >> 24;
        let sidebar = alpha(100, 300);

        // Where the panes sit, from the gap and the sidebar's width.
        let gap = pane_gap as usize;
        let (left, right) = (gap, 1180 - gap);
        let island_right = gap + 204;
        let canvas_left = island_right + gap;
        let stack_bottom = 760 - gap * 2 - super::metrics::ROW_STATUS as usize;
        let status_top = stack_bottom + gap;
        let status_bottom = 760 - gap;

        // Inside each pane, away from its corners.
        assert_eq!(alpha(600, 300), 255, "the main column is opaque");
        assert_eq!(alpha(600, status_top + 13), 255, "the status bar is opaque");
        assert!(sidebar > 150, "the sidebar shows its tint");
        // All four corners of the sidebar, the main column and the status bar.
        for (x, y) in [
            (left, gap),
            (island_right - 1, gap),
            (left, stack_bottom - 1),
            (island_right - 1, stack_bottom - 1),
            (canvas_left, gap),
            (right - 1, gap),
            (canvas_left, stack_bottom - 1),
            (right - 1, stack_bottom - 1),
            (left, status_top),
            (right - 1, status_top),
            (left, status_bottom - 1),
            (right - 1, status_bottom - 1),
        ] {
            assert!(alpha(x, y) < 16, "the corner at ({x}, {y}) is rounded");
        }
        if cfg!(target_os = "macos") {
            // The gap around the window and between the panes.
            for (x, y) in [
                (1, 1),
                (1178, 1),
                (1, 758),
                (1178, 758),
                (island_right, 300),
                (600, stack_bottom),
            ] {
                assert_eq!(alpha(x, y), 0, "the gap at ({x}, {y}) shows the backdrop");
            }
            // The status bar's opacity tints the whole bar alike.
            app.config.status_bar_opacity = 0.5;
            ctx.frame(&mut target, &mut app);
            let snapshot = target.snapshot();
            let alpha = |x: usize, y: usize| snapshot.pixels[y * snapshot.width as usize + x] >> 24;
            assert!((127..=128).contains(&alpha(600, status_top + 13)));
            assert_eq!(alpha(600, status_top + 13), alpha(600, status_top + 1));
            assert_eq!(alpha(100, 300), sidebar);
        }
    }

    #[test]
    fn every_pane_rounds_all_four_corners_over_the_backdrop() {
        panes_at_gap(UiConfig::default().pane_gap);
    }

    #[test]
    fn a_narrow_pane_gap_keeps_the_panes_apart() {
        // Below the divider's 5 px grab area the panes still do not touch.
        panes_at_gap(2.0);
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn switching_window_transparency_fills_the_gaps_and_restores_the_backdrop() {
        let mut app = Harness {
            state: ShellState::sample(),
            data: Data::sample(),
            config: UiConfig {
                glass_opacity: 0.5,
                status_bar_opacity: 0.5,
                ..UiConfig::default()
            },
        };
        let mut theme = crate::theme::light();
        theme.motion = 0.0;
        let mut ctx = Context::new(theme);
        let mut target = Offscreen::new_transparent(1180.0, 760.0, 1.0).unwrap();
        let pixel = |snapshot: &cpui::Snapshot, x: usize, y: usize| {
            snapshot.pixels[y * snapshot.width as usize + x]
        };
        let gaps = [(1, 1), (209, 300), (600, 726)];

        ctx.frame(&mut target, &mut app);
        let transparent = target.snapshot();
        for (x, y) in gaps {
            assert_eq!(pixel(transparent, x, y) >> 24, 0);
        }
        let pane_pixels = [(100, 300), (600, 742)];
        let before = pane_pixels.map(|(x, y)| pixel(transparent, x, y));

        app.config.window_transparency = false;
        ctx.frame(&mut target, &mut app);
        let opaque = target.snapshot();
        assert!(opaque.pixels.iter().all(|pixel| pixel >> 24 == 255));
        for (x, y) in gaps {
            assert_eq!(pixel(opaque, x, y), pixel(opaque, 1, 1));
        }
        assert_ne!(pixel(opaque, 600, 742), pixel(opaque, 1, 1));

        app.config.window_transparency = true;
        ctx.frame(&mut target, &mut app);
        let restored = target.snapshot();
        for (x, y) in gaps {
            assert_eq!(pixel(restored, x, y) >> 24, 0);
        }
        assert_eq!(pane_pixels.map(|(x, y)| pixel(restored, x, y)), before);
    }

    #[test]
    fn dragging_the_divider_resizes_the_sidebar() {
        let mut app = Harness {
            state: ShellState::sample(),
            data: Data::sample(),
            config: UiConfig::default(),
        };
        let mut theme = crate::theme::light();
        theme.motion = 0.0;
        let mut ctx = Context::new(theme);
        let mut target = Offscreen::new(1180.0, 760.0, 1.0).unwrap();
        ctx.frame(&mut target, &mut app);
        let before = app.state.sidebar_width;
        // The divider's grab area is centered on the gap right of the sidebar.
        let x = 4.0 + before + 2.0;
        drag(
            &mut ctx,
            &mut target,
            &mut app,
            (x, 300.0),
            (x + 40.0, 300.0),
        );
        assert!(
            (app.state.sidebar_width - (before + 40.0)).abs() < 1.0,
            "the sidebar follows the divider: {}",
            app.state.sidebar_width
        );
    }

    /// Presses and releases the left button where the pointer stands.
    fn click(ctx: &mut Context, target: &mut Offscreen, app: &mut Harness, at: (f32, f32)) {
        ctx.input.pointer = Some(at);
        ctx.input.pressed = true;
        ctx.input.down = true;
        ctx.frame(target, app);
        ctx.input.pressed = false;
        ctx.input.released = true;
        ctx.input.down = false;
        ctx.frame(target, app);
    }

    /// Presses and releases the middle button over a tab, as a browser does.
    fn middle_click(ctx: &mut Context, target: &mut Offscreen, app: &mut Harness, at: (f32, f32)) {
        ctx.input.pointer = Some(at);
        ctx.input.middle_pressed = true;
        ctx.input.middle_down = true;
        ctx.frame(target, app);
        ctx.input.middle_pressed = false;
        ctx.input.middle_released = true;
        ctx.input.middle_down = false;
        ctx.frame(target, app);
    }

    fn choose_context_item(
        ctx: &mut Context,
        target: &mut Offscreen,
        app: &mut Harness,
        at: (f32, f32),
        index: usize,
    ) -> FrameOutput {
        ctx.input.pointer = Some(at);
        ctx.input.secondary = true;
        ctx.frame(target, app);
        for _ in 0..=index {
            ctx.input.push_key(Key::Down);
            ctx.frame(target, app);
        }
        ctx.input.push_key(Key::Enter);
        ctx.frame(target, app)
    }

    #[test]
    fn repository_menu_copies_the_pointed_repository_without_selecting_it() {
        let (mut ctx, mut target, mut app) = fresh();
        let result = choose_context_item(&mut ctx, &mut target, &mut app, (110.0, 190.0), 2);
        let path = elk_core::config::expand_path("~/demo/elk-ui");
        assert_eq!(result.clipboard.as_deref(), path.to_str());
        assert_eq!(app.state.main_tab, super::MainTab::Dashboard);
    }

    #[test]
    fn subdirectory_menu_copies_a_path_relative_to_its_repository() {
        let (mut ctx, mut target, mut app) = fresh();
        // Expand elk-ui to reveal its first directory, src.
        click(&mut ctx, &mut target, &mut app, (40.0, 190.0));
        ctx.frame(&mut target, &mut app);
        let result = choose_context_item(&mut ctx, &mut target, &mut app, (117.0, 220.0), 2);
        assert_eq!(result.clipboard.as_deref(), Some("src"));
    }

    #[test]
    fn category_menu_opens_a_folder_picker_for_that_category() {
        let (mut ctx, mut target, mut app) = fresh();
        let result = choose_context_item(&mut ctx, &mut target, &mut app, (110.0, 268.0), 0);
        let (id, _) = result
            .file_dialog
            .expect("add repository opens a folder picker");
        let folder = tempfile::tempdir().unwrap();
        assert!(
            std::process::Command::new("git")
                .arg("init")
                .arg(folder.path())
                .output()
                .unwrap()
                .status
                .success()
        );
        ctx.input.file_dialog = Some((id, vec![folder.path().to_path_buf()]));
        ctx.frame(&mut target, &mut app);

        assert!(
            app.data.workspaces[1]
                .repos
                .iter()
                .any(|path| path == folder.path())
        );
        assert!(
            !app.data.workspaces[0]
                .repos
                .iter()
                .any(|path| path == folder.path())
        );
    }

    #[test]
    fn middle_clicking_a_tab_closes_it() {
        let (mut ctx, mut target, mut app) = fresh();
        assert!(app.state.dashboard_open);
        // The first tab in the rail is the dashboard, at the top of the main column.
        middle_click(&mut ctx, &mut target, &mut app, (260.0, 18.0));
        assert!(!app.state.dashboard_open);
    }

    #[test]
    fn middle_clicking_an_inactive_tab_closes_without_selecting_it() {
        let (mut ctx, mut target, mut app) = fresh();
        assert_eq!(app.state.open_tabs.len(), 3);
        // The second tab in the rail is the first repository, not the active page.
        middle_click(&mut ctx, &mut target, &mut app, (400.0, 18.0));
        assert_eq!(app.state.open_tabs.len(), 2);
        assert!(
            !app.state
                .open_tabs
                .contains(&std::path::PathBuf::from("~/demo/api-gateway"))
        );
        assert_eq!(app.state.main_tab, super::MainTab::Dashboard);
    }

    #[test]
    fn clicking_a_commit_in_the_graph_opens_its_detail() {
        let mut app = Harness {
            state: ShellState::sample_repo(2),
            data: Data::sample(),
            config: UiConfig::default(),
        };
        let super::MainTab::Repo(path) = app.state.main_tab.clone() else {
            unreachable!()
        };
        app.state.repositories.get_mut(&path).unwrap().tab = super::repo::RepoTab::History;
        let mut ctx = Context::new(crate::theme::light());
        let mut target = Offscreen::new(1180.0, 760.0, 1.0).unwrap();
        ctx.frame(&mut target, &mut app);
        assert_eq!(app.state.repositories[&path].selected_commit, None);

        // The first commit row of the graph, below the panel, filters and column rows.
        click(&mut ctx, &mut target, &mut app, (404.0, 204.0));
        ctx.frame(&mut target, &mut app);

        assert_eq!(
            app.state.repositories[&path].selected_commit,
            Some("a41f9c2".to_owned()),
            "the clicked row becomes the selected commit"
        );
    }

    #[test]
    fn toggling_the_branch_panel_keeps_the_history_page_selected() {
        let mut app = Harness {
            state: ShellState::sample_repo_on(2, super::SamplePage::BranchPanel),
            data: Data::sample(),
            config: UiConfig::default(),
        };
        let super::MainTab::Repo(path) = app.state.main_tab.clone() else {
            unreachable!()
        };
        let mut ctx = Context::new(crate::theme::light());
        let mut target = Offscreen::new(1280.0, 820.0, 1.0).unwrap();
        ctx.frame(&mut target, &mut app);

        click(&mut ctx, &mut target, &mut app, (1238.0, 104.0));
        assert!(app.state.repositories[&path].branch_panel.is_none());
        assert!(app.state.repositories[&path].tab == super::repo::RepoTab::History);

        click(&mut ctx, &mut target, &mut app, (1238.0, 104.0));
        assert!(app.state.repositories[&path].branch_panel == Some(super::repo::RepoTab::History));
    }

    #[test]
    fn closing_a_commit_file_diff_keeps_the_commit_selected() {
        let mut app = Harness {
            state: ShellState::sample_repo_on(2, super::SamplePage::HistoryDiff),
            data: Data::sample(),
            config: UiConfig::default(),
        };
        let super::MainTab::Repo(path) = app.state.main_tab.clone() else {
            unreachable!()
        };
        let mut ctx = Context::new(crate::theme::light());
        let mut target = Offscreen::new(900.0, 720.0, 1.0).unwrap();
        ctx.frame(&mut target, &mut app);

        click(&mut ctx, &mut target, &mut app, (241.0, 145.0));
        assert!(app.state.repositories[&path].selected_commit_file.is_none());
        assert_eq!(
            app.state.repositories[&path].selected_commit.as_deref(),
            Some("a41f9c2")
        );
    }

    #[test]
    fn dragging_a_tab_moves_it_to_the_end_of_the_rail() {
        let (mut ctx, mut target, mut app) = fresh();
        let first = app.state.open_tabs[0].clone();
        assert_eq!(app.state.open_tabs.len(), 3);
        // The first repository tab, dragged past the last one.
        drag(
            &mut ctx,
            &mut target,
            &mut app,
            (400.0, 18.0),
            (700.0, 18.0),
        );
        assert_eq!(
            app.state.open_tabs.last(),
            Some(&first),
            "the dragged tab is now the last one"
        );
        assert_eq!(app.state.open_tabs.len(), 3);
        assert!(app.state.dashboard_open, "the dashboard tab stays open");
        assert_eq!(
            app.state.main_tab,
            super::MainTab::Dashboard,
            "a drag does not select the tab"
        );
    }

    #[test]
    fn restoring_tabs_respects_a_closed_dashboard() {
        let mut state = ShellState::new();
        let page = std::path::PathBuf::from("/repos/example");
        state.restore_tabs_ordered(
            std::slice::from_ref(&page),
            Some(page.clone()),
            &[],
            &[],
            false,
        );

        let restored = state.tab_session();
        assert!(!restored.dashboard_open);
        assert_eq!(restored.active, Some(page));
        assert!(restored.order.iter().all(|tab| tab != "dashboard"));
    }

    #[test]
    fn clicking_a_tab_selects_it_without_moving_it() {
        let (mut ctx, mut target, mut app) = fresh();
        let second = app.state.open_tabs[1].clone();
        // The second repository tab in the rail.
        click(&mut ctx, &mut target, &mut app, (480.0, 18.0));
        assert_eq!(app.state.main_tab, super::MainTab::Repo(second));
        assert_eq!(app.state.open_tabs.len(), 3);
    }

    #[test]
    fn dragging_a_repository_onto_another_category_moves_it() {
        let (mut ctx, mut target, mut app) = fresh();
        // elk-ui sits under 个人; the lower half of 公司 appends into that category.
        drag(
            &mut ctx,
            &mut target,
            &mut app,
            (114.0, 194.0),
            (114.0, 274.0),
        );
        assert_eq!(names(&app.data), ["个人", "公司"]);
        assert_eq!(
            repos(&app.data),
            [
                vec!["dotfiles", "notes", "ripgrep"],
                vec![
                    "api-gateway",
                    "gpui",
                    "mobile-app",
                    "web-console",
                    "legacy-tools",
                    "elk-ui"
                ]
            ]
        );
    }

    #[test]
    fn dragging_a_category_above_another_reorders_them() {
        let (mut ctx, mut target, mut app) = fresh();
        // 公司, dropped on the upper half of 个人, moves in front of it.
        drag(
            &mut ctx,
            &mut target,
            &mut app,
            (110.0, 270.0),
            (110.0, 130.0),
        );
        assert_eq!(names(&app.data), ["公司", "个人"]);
        assert_eq!(
            repos(&app.data),
            [
                vec![
                    "api-gateway",
                    "gpui",
                    "mobile-app",
                    "web-console",
                    "legacy-tools"
                ],
                vec!["dotfiles", "elk-ui", "notes", "ripgrep"]
            ]
        );
    }
}
