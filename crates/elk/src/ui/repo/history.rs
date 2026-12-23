use super::*;

// ---- history ----

/// The commit graph and the history under it. Clicking a commit opens its
/// detail beside the graph; clicking a changed file there shows that file's
/// diff for the commit.
pub(super) fn history(
    ui: &mut Ui<'_>,
    path: &Path,
    state: &mut RepoState,
    data: &mut Data,
    lang: Lang,
) {
    let show_branches = state.branch_panel == Some(RepoTab::History);
    let selected = state.selected_commit.clone();
    let selected_file = state.selected_commit_file.clone();
    let available = ui.available_width();
    let wide = available >= metrics::PANE_GRAPH_MIN + metrics::PANE_DETAIL_MIN + 12.0;
    let has_details = !show_branches && selected.is_some();
    let history_branch = state.history_branch.clone();
    let history_path = state.history_path.clone();
    let history_since = state.history_since.clone();
    let show_reflog = state.show_reflog;
    let RepoState {
        history_width,
        collapsed,
        commit_filter,
        diff_view,
        history_branch: history_branch_edit,
        history_path: history_path_edit,
        history_since: history_since_edit,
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
    data.load_history(
        path,
        history_branch.trim(),
        history_path.trim(),
        show_reflog,
    );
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
    let since = history_since.trim().to_owned();
    let owned: Vec<CommitEntry>;
    let visible: &[CommitEntry] = if needle.is_empty() && since.is_empty() {
        entries
    } else {
        owned = entries
            .iter()
            .filter(|entry| {
                let text_ok = needle.is_empty()
                    || entry.summary.to_lowercase().contains(&needle)
                    || entry.oid.contains(&needle)
                    || entry.author.to_lowercase().contains(&needle);
                let date_ok = since.is_empty() || {
                    let secs = entry
                        .time
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap_or_default()
                        .as_secs() as i64;
                    let (year, month, day, _, _) = elk_core::clock::local_date_time(secs);
                    format!("{year:04}-{month:02}-{day:02}").starts_with(&since)
                };
                text_ok && date_ok
            })
            .cloned()
            .collect();
        &owned
    };
    let layout_key = visible
        .iter()
        .map(|entry| entry.oid.as_str())
        .collect::<Vec<_>>()
        .join(",");
    let rows = ui.local_mut(
        ("graph-layout", path, layout_key.as_str()),
        || graph::layout_owned(visible),
        |cached| cached.clone(),
    );
    let lanes = graph::lanes_owned(&rows);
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
    let load_more = Cell::new(false);
    let toggle_reflog = Cell::new(false);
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
                        .placeholder(lang.pick(
                            "按说明、作者或提交号筛选",
                            "Filter by message, author or hash",
                        ))
                        .icon(IconName::Search)
                        .small()
                        .w_fill();
                    ui.text_input(history_branch_edit)
                        .placeholder(lang.pick("分支", "Branch"))
                        .small()
                        .w(90.0);
                    ui.text_input(history_path_edit)
                        .placeholder(lang.pick("文件路径", "File path"))
                        .small()
                        .w(110.0);
                    ui.text_input(history_since_edit)
                        .placeholder("YYYY-MM-DD")
                        .small()
                        .w(80.0);
                    if ui
                        .button(if show_reflog {
                            lang.pick("返回历史", "Back to history")
                        } else {
                            "Reflog"
                        })
                        .small()
                        .ghost()
                        .clicked()
                    {
                        toggle_reflog.set(true);
                    }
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
                ui.column()
                    .fill()
                    .center()
                    .children(|ui| match data.history_state(path) {
                        crate::data::LoadState::Loading | crate::data::LoadState::Idle => {
                            ui.empty(lang.pick("正在读取历史…", "Reading history…"))
                                .icon(IconName::History)
                                .children(|_| {});
                        }
                        crate::data::LoadState::Failed(err) => {
                            ui.empty(lang.pick("无法读取历史", "Could not read history"))
                                .icon(IconName::Alert)
                                .description(err)
                                .children(|_| {});
                        }
                        _ => {
                            ui.empty(
                                if entries.is_empty() && needle.is_empty() && since.is_empty() {
                                    lang.pick("还没有提交", "No commits yet")
                                } else {
                                    lang.pick("没有匹配的提交", "No matching commits")
                                },
                            )
                            .icon(IconName::History)
                            .children(|ui| {
                                if !data.history_exhausted.contains(path)
                                    && ui
                                        .button(lang.pick("加载更多提交", "Load more commits"))
                                        .small()
                                        .clicked()
                                {
                                    load_more.set(true);
                                }
                            });
                        }
                    });
                return;
            }
            let extra = usize::from(!data.history_exhausted.contains(path));
            ui.list(rows.len() + extra)
                .row_height(row_height)
                .fill()
                .show(|ui, index| {
                    if let (Some(row), Some(commit)) = (rows.get(index), visible.get(index)) {
                        commit_row(
                            ui,
                            commit,
                            row,
                            lanes,
                            head_oid.as_deref(),
                            selected.as_deref(),
                            compact,
                            row_height,
                            &picked,
                            lang,
                        );
                    } else if ui
                        .button(lang.pick("加载更多提交", "Load more commits"))
                        .small()
                        .ghost()
                        .clicked()
                    {
                        load_more.set(true);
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
        if let Some(target) = oid.strip_prefix("cherry:") {
            submit(
                ui,
                data,
                TaskKind::CherryPick {
                    oid: target.to_owned(),
                },
                path,
                lang.pick("拣选提交", "Cherry-pick"),
            );
        } else if let Some(target) = oid.strip_prefix("revert:") {
            submit(
                ui,
                data,
                TaskKind::Revert {
                    oid: target.to_owned(),
                },
                path,
                lang.pick("还原提交", "Revert"),
            );
        } else if let Some(target) = oid
            .strip_prefix("reset-soft:")
            .or_else(|| oid.strip_prefix("reset-mixed:"))
            .or_else(|| oid.strip_prefix("reset-hard:"))
            .or_else(|| oid.strip_prefix("reset:"))
        {
            let mode = if oid.starts_with("reset-soft:") {
                "soft"
            } else if oid.starts_with("reset-hard:") {
                "hard"
            } else {
                "mixed"
            };
            state.confirm = Some(ConfirmAction::Reset {
                oid: target.to_owned(),
                mode: mode.to_owned(),
            });
            ui.open_dialog("repo-confirm");
        } else if let Some(target) = oid.strip_prefix("compare:") {
            if let Some(base) = state.compare_base.clone() {
                data.load_compare(path, &base, target);
                state.compare_base = None;
            } else {
                state.compare_base = Some(target.to_owned());
                ui.toast(lang.pick("再选一次提交以比较", "Pick another commit to compare"));
            }
        } else if let Some(target) = oid.strip_prefix("blame:") {
            if let Some(file) = state.selected_commit_file.clone() {
                data.load_blame(path, &file);
            } else {
                ui.toast(lang.pick("先选择一个文件再查看 Blame", "Select a file first to blame"))
                    .warning();
            }
            let _ = target;
        } else if let Some(target) = oid.strip_prefix("branch:") {
            submit(
                ui,
                data,
                TaskKind::CreateBranch {
                    name: format!("commit-{}", &target[..target.len().min(7)]),
                    start: target.to_owned(),
                },
                path,
                lang.pick("新建分支", "New branch"),
            );
        } else if let Some(target) = oid.strip_prefix("tag:") {
            submit(
                ui,
                data,
                TaskKind::CreateTag {
                    name: format!("tag-{}", &target[..target.len().min(7)]),
                    message: None,
                    target: Some(target.to_owned()),
                },
                path,
                lang.pick("创建标签", "Create tag"),
            );
        } else {
            state.selected_commit = Some(oid);
            state.selected_commit_file = None;
            state.collapsed.clear();
            state.branch_panel = None;
        }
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
    if toggle_reflog.get() {
        state.show_reflog = !state.show_reflog;
    } else if load_more.get() {
        data.load_more_history(path);
    }
}

/// One commit: its place in the graph, its references, message and author.
/// Clicking the row opens the commit's detail.
#[allow(clippy::too_many_arguments, reason = "one value per column of the row")]
pub(super) fn commit_row(
    ui: &mut Ui<'_>,
    commit: &CommitEntry,
    row: &graph::OwnedRow,
    lanes: usize,
    head_oid: Option<&str>,
    selected: Option<&str>,
    compact: bool,
    row_height: f32,
    picked: &Cell<Option<String>>,
    lang: Lang,
) {
    let t = ui.theme();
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
            graph::draw_owned(ui, row, lanes, row_height);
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
    ui.context_menu(&response).children(|ui| {
        if ui
            .menu_item(lang.pick("复制哈希", "Copy hash"))
            .icon(IconName::Copy)
            .clicked()
        {
            ui.copy_text(&commit.oid);
        }
        if ui
            .menu_item(lang.pick("复制提交说明", "Copy message"))
            .icon(IconName::Copy)
            .clicked()
        {
            ui.copy_text(&commit.summary);
        }
        if ui
            .menu_item(lang.pick("从此提交新建分支", "Create branch from commit"))
            .clicked()
        {
            picked.set(Some(format!("branch:{}", commit.oid)));
        }
        if ui
            .menu_item(lang.pick("恢复到此提交", "Restore this commit"))
            .clicked()
        {
            picked.set(Some(format!("reset:{}", commit.oid)));
        }
    });
}

/// Splits "gsxhnd <gsxhnd@gmail.com>" into the name and the email.
pub(super) fn split_author(author: &str) -> (&str, &str) {
    match author.split_once(" <") {
        Some((name, email)) => (name, email.trim_end_matches('>')),
        None => (author, ""),
    }
}

/// A directory of the changed-file tree. A directory whose only content is one
/// subdirectory joins it in one row ("upstream / shanghai"), the way winc
/// compresses single-child chains.
#[derive(Clone)]
pub(super) struct DirNode {
    path: String,
    /// The path components shown on the directory's row.
    parts: Vec<String>,
    dirs: Vec<DirNode>,
    /// (full path, file name, additions, deletions).
    files: Vec<FileEntry>,
}

/// Builds the tree of the changed files.
pub(super) fn build_tree(files: &[FileChange], stats: &[FileStat]) -> DirNode {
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
pub(super) fn compress(dirs: &mut [DirNode]) {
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
pub(super) fn tree_rows(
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
#[derive(Clone)]
pub(super) struct FileEntry {
    path: String,
    name: String,
    kind: ChangeKind,
    additions: usize,
    deletions: usize,
}

/// One changed file: its kind letter, name, per-file stats and change bar.
pub(super) fn file_stat_row(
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
pub(super) fn commit_detail_panel(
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
                if ui
                    .button(lang.pick("拣选", "Cherry-pick"))
                    .small()
                    .ghost()
                    .clicked()
                {
                    picked_commit.set(Some(format!("cherry:{}", detail.oid)));
                }
                if ui
                    .button(lang.pick("还原", "Revert"))
                    .small()
                    .ghost()
                    .clicked()
                {
                    picked_commit.set(Some(format!("revert:{}", detail.oid)));
                }
                if ui
                    .button(lang.pick("软重置", "Soft reset"))
                    .small()
                    .ghost()
                    .clicked()
                {
                    picked_commit.set(Some(format!("reset-soft:{}", detail.oid)));
                }
                if ui
                    .button(lang.pick("混合重置", "Mixed reset"))
                    .small()
                    .ghost()
                    .clicked()
                {
                    picked_commit.set(Some(format!("reset-mixed:{}", detail.oid)));
                }
                if ui
                    .button(lang.pick("硬重置", "Hard reset"))
                    .small()
                    .danger()
                    .clicked()
                {
                    picked_commit.set(Some(format!("reset-hard:{}", detail.oid)));
                }
                if ui
                    .button(lang.pick("Blame", "Blame"))
                    .small()
                    .ghost()
                    .clicked()
                {
                    picked_commit.set(Some(format!("blame:{}", detail.oid)));
                }
                if ui
                    .button(lang.pick("比较", "Compare"))
                    .small()
                    .ghost()
                    .clicked()
                {
                    picked_commit.set(Some(format!("compare:{}", detail.oid)));
                }
                if ui
                    .button(lang.pick("从此创建标签", "Tag this commit"))
                    .small()
                    .ghost()
                    .clicked()
                {
                    picked_commit.set(Some(format!("tag:{}", detail.oid)));
                }
                if ui
                    .button(lang.pick("从此新建分支", "Branch from here"))
                    .small()
                    .ghost()
                    .clicked()
                {
                    picked_commit.set(Some(format!("branch:{}", detail.oid)));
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
                let root = ui.local_mut(
                    ("commit-tree", detail.oid.as_str()),
                    || build_tree(&detail.files, stats),
                    |cached| cached.clone(),
                );
                for file in &root.files {
                    file_stat_row(ui, file, 0, selected_file, picked_file);
                }
                tree_rows(ui, &root, 0, selected_file, collapsed, picked_file, lang);
            });
    });
}

/// How a decoration label is displayed.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum RefKind {
    Head,
    Branch,
    Tag,
}

/// Turns a git decoration into its label: `refs/heads/main` → `main`, and a
/// tag's bare name gets the `tag` prefix the color check expects.
pub(super) fn ref_label(name: &str) -> (String, RefKind) {
    if name == "HEAD" {
        return ("HEAD".to_owned(), RefKind::Head);
    }
    if let Some(short) = name.strip_prefix("heads:") {
        return (short.to_owned(), RefKind::Branch);
    }
    if let Some(short) = name.strip_prefix("remotes:") {
        return (short.to_owned(), RefKind::Branch);
    }
    if let Some(short) = name.strip_prefix("refs/heads/") {
        return (short.to_owned(), RefKind::Branch);
    }
    if let Some(short) = name.strip_prefix("refs/remotes/") {
        return (short.to_owned(), RefKind::Branch);
    }
    if let Some(short) = name.strip_prefix("tag:") {
        return (short.to_owned(), RefKind::Tag);
    }
    if let Some(short) = name.strip_prefix("tag ") {
        return (short.to_owned(), RefKind::Tag);
    }
    (name.to_owned(), RefKind::Branch)
}

/// The color of a branch or tag label.
pub(super) fn ref_color(t: &Theme, kind: RefKind) -> Color {
    match kind {
        RefKind::Head => t.accent,
        RefKind::Tag => theme::gold_text(t),
        RefKind::Branch => theme::info(t),
    }
}
