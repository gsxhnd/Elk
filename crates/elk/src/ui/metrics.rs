//! Layout metrics: every fixed dimension of the interface, in logical pixels.
//!
//! The pages build their layouts from these names instead of raw numbers —
//! the way winc keeps its sizes in one documented place (the 字号、行高 and
//! 区域尺寸 of `winc-theme`, the row and pad constants of `winc-layout`).
//! Each constant carries the reason for its value so the next change is a
//! deliberate one.
//!
//! Heights marked "× text scale" are multiplied by `Theme::text_scale` at the
//! call site so the density setting and font scaling move them together.

// ---- type ----

/// The big figure of a summary card. Large enough to scan a column of cards,
/// small enough that four cards still sit on one row.
pub const TEXT_STAT: f32 = 22.0;
/// Line height paired with [`TEXT_STAT`].
pub const LINE_STAT: f32 = 26.0;
/// Page titles such as "仓库总览".
pub const TEXT_PAGE: f32 = 18.0;
/// The repository name in its page header: one step above the page title
/// because it names the page's subject.
pub const TEXT_REPO: f32 = 19.0;
/// The shared line height of the two titles above, matching their size.
pub const LINE_TITLE: f32 = 22.0;
/// The sidebar wordmark "Elk".
pub const TEXT_WORDMARK: f32 = 17.0;
/// Line height paired with [`TEXT_WORDMARK`].
pub const LINE_WORDMARK: f32 = 19.0;

// ---- rows ----

/// Dashboard table row: two lines (repository name and path) plus breathing
/// room, the tallest list row in the app.
pub const ROW_TABLE: f32 = 38.0;
/// Task panel row: name, detail and progress share one line. × text scale.
pub const ROW_TASK: f32 = 34.0;
/// One line of a diff: one line of mono text. × text scale.
pub const ROW_DIFF: f32 = 19.0;
/// The status bar: one small line of figures. × text scale.
pub const ROW_STATUS: f32 = 27.0;
/// The task panel's title row. × text scale.
pub const ROW_TASKS_TITLE: f32 = 31.0;
/// The chip / pill height shared by every page.
pub const CHIP_H: f32 = 18.0;

// ---- columns ----

/// The author and time columns of the commit list: "3 小时前 · Lin" fits
/// without wrapping.
pub const COL_AUTHOR: f32 = 74.0;
/// The short hash column: seven hex characters of mono text.
pub const COL_HASH: f32 = 60.0;
/// The label column of the commit detail's meta rows ("提交者").
pub const COL_LABEL: f32 = 52.0;
/// The done/total column of a task row ("12/12").
pub const COL_COUNT: f32 = 42.0;
/// The elapsed column of a task row ("4.2s").
pub const COL_ELAPSED: f32 = 40.0;
/// The line-number gutter of a diff row.
pub const COL_GUTTER: f32 = 30.0;
/// The right inset of the line numbers inside [`COL_GUTTER`].
pub const PAD_GUTTER: f32 = 5.0;
/// The +/- sign column of a diff row.
pub const COL_SIGN: f32 = 16.0;
/// Width of the connector band between the two sides of a split diff.
pub const BAND_W: f32 = 28.0;
/// Radius of the highlight behind changed characters.
pub const WORD_RADIUS: f32 = 3.0;
/// Width of a change mark in the line-number gutter.
pub const MARK_W: f32 = 2.0;
/// The change-kind letter column (A/M/D/R/?/U).
pub const COL_LETTER: f32 = 14.0;

// ---- icons ----

/// Small icons: status bar, chips, stat cards.
pub const ICON_SM: f32 = 13.0;
/// Row and toolbar icons.
pub const ICON_MD: f32 = 14.0;
/// Standalone marks such as the "synced" check.
pub const ICON_LG: f32 = 15.0;
/// Loading spinner of an empty / loading panel.
pub const SPINNER: f32 = 18.0;
/// The small spinner of a task row, beside the task's name.
pub const SPINNER_ROW: f32 = 14.0;
/// The square icon tile of panel headers.
pub const TILE: f32 = 22.0;
/// The icon tile of the task panel's title row.
pub const TILE_TASKS: f32 = 21.0;
/// The large icon tile of page headers (the repository view).
pub const TILE_PAGE: f32 = 32.0;
/// Status dot of a tab or a clean repository.
pub const DOT: f32 = 6.0;
/// The avatar beside a name in lists and detail rows.
pub const AVATAR: f32 = 16.0;

// ---- panes ----

/// Default width of the changed-file list.
pub const PANE_FILES: f32 = 230.0;
/// Default width of the commit detail pane beside the graph.
pub const PANE_COMMIT: f32 = 380.0;
/// Width of the docked branch and tag panel.
pub const PANE_BRANCHES: f32 = 240.0;
/// Default height of the commit message panel under the diff.
pub const PANE_MESSAGE: f32 = 150.0;
/// Narrowest the file list may be dragged: one path fragment stays readable.
pub const PANE_FILES_MIN: f32 = 182.0;
/// Widest the file list may be dragged.
pub const PANE_FILES_MAX: f32 = 440.0;
/// The diff always keeps this much room beside the file list.
pub const PANE_DIFF_MIN: f32 = 300.0;
/// Narrowest the commit message panel may be dragged.
pub const PANE_MESSAGE_MIN: f32 = 132.0;
/// The diff keeps at least this much height above the message panel.
pub const PANE_DIFF_MIN_V: f32 = 104.0;
/// Narrowest the commit detail pane may be dragged beside the graph.
pub const PANE_DETAIL_MIN: f32 = 280.0;
/// The graph always keeps this much room beside the commit detail.
pub const PANE_GRAPH_MIN: f32 = 360.0;
/// Widest the commit detail pane may be dragged.
pub const PANE_DETAIL_MAX: f32 = 560.0;

// ---- task progress bar ----

/// Length of a task's progress bar: enough for "12/12" to sit beside it.
pub const BAR_W: f32 = 120.0;
/// Thickness of the bar.
pub const BAR_H: f32 = 5.0;

// ---- shared spacing ----

/// Gap between the parts of one row (icons, labels, chips).
pub const GAP_ROW: f32 = 6.0;
/// Gap between blocks: panel headers, toolbars, form rows.
pub const GAP_BLOCK: f32 = 8.0;
/// Horizontal padding inside a panel.
pub const PAD_X: f32 = 8.0;
/// Vertical padding of a panel's title row.
pub const PAD_TITLE_Y: f32 = 5.0;
/// Vertical padding of a column-header row.
pub const PAD_HEAD_Y: f32 = 4.0;
/// The tight horizontal inset shared by selectable list rows and chips.
pub const INSET_TIGHT_X: f32 = 6.0;
/// Vertical padding of a selectable list row; half a text line so two-line
/// rows grow while one-line rows stay tight.
pub const PAD_LIST_Y: f32 = 2.5;

// ---- sidebar island ----

/// Horizontal padding inside the sidebar island.
pub const SIDEBAR_PAD_X: f32 = 9.0;
/// Gap between the blocks of the sidebar (wordmark, overview, tree).
pub const SIDEBAR_GAP: f32 = 7.0;
/// Height of the "WORKSPACES" heading row, kept at text height so the plus
/// button never pushes the tree down.
pub const SIDEBAR_HEADING_H: f32 = 16.0;

// ---- tab rail ----

/// Left padding of a tab card (icon side).
pub const TAB_PAD_L: f32 = 7.0;
/// Right padding of a tab card (close button side).
pub const TAB_PAD_R: f32 = 3.0;
/// Height of the spacer that keeps the trailing controls from overlapping the
/// horizontally scrolled tab strip.
pub const TAB_TRAILING_W: f32 = 18.0;
/// The icon stack of a tab, holding the icon, the shortcut digit and the
/// shortcut pulse in the same square.
pub const TAB_ICON: f32 = 16.0;
