use super::dialogs::{NEW_BRANCH, NEW_REMOTE, RENAME_BRANCH};
use super::*;

// ---- branches ----

/// Branches, tags, remotes and stashes, with the actions that change them.
pub(super) fn branches(
    ui: &mut Ui<'_>,
    path: &Path,
    state: &mut RepoState,
    data: &mut Data,
    lang: Lang,
) {
    data.load_refs(path);
    let mut actions: Vec<(TaskKind, String)> = Vec::new();
    let compare_branch = Cell::new(None::<String>);
    let Some(refs) = data.refs(path).cloned() else {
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
        ui.scroll().both_axes().w_fill().h(30.0).children(|ui| {
            ui.row().gap(4.0).items_center().children(|ui| {
                if ui
                    .button(lang.pick("贮藏", "Stash"))
                    .small()
                    .ghost()
                    .clicked()
                {
                    submit(
                        ui,
                        data,
                        TaskKind::StashPush { message: None },
                        path,
                        lang.pick("贮藏", "Stash"),
                    );
                }
                if ui
                    .button(lang.pick("更新子模块", "Update submodules"))
                    .small()
                    .ghost()
                    .clicked()
                {
                    submit(
                        ui,
                        data,
                        TaskKind::SubmoduleUpdate,
                        path,
                        lang.pick("更新子模块", "Update submodules"),
                    );
                }
                if ui
                    .button(lang.pick("清理工作树", "Prune worktrees"))
                    .small()
                    .ghost()
                    .clicked()
                {
                    submit(
                        ui,
                        data,
                        TaskKind::WorktreePrune,
                        path,
                        lang.pick("清理工作树", "Prune worktrees"),
                    );
                }
                if ui
                    .button(lang.pick("新建工作树", "Add worktree"))
                    .small()
                    .ghost()
                    .clicked()
                {
                    let dest = path.join("..").join(format!(
                        "{}-worktree",
                        path.file_name()
                            .map(|name| name.to_string_lossy())
                            .unwrap_or_default()
                    ));
                    submit(
                        ui,
                        data,
                        TaskKind::WorktreeAdd {
                            path: dest,
                            branch: None,
                        },
                        path,
                        lang.pick("新建工作树", "Add worktree"),
                    );
                }
                let trees = data.worktrees(path).to_vec();
                {
                    for tree in trees.into_iter().skip(1) {
                        ui.row().gap(6.0).items_center().children(|ui| {
                            ui.text(data::display_path(&tree.path)).text_sm().truncate();
                            if ui
                                .button(lang.pick("移除工作树", "Remove worktree"))
                                .small()
                                .ghost()
                                .clicked()
                            {
                                submit(
                                    ui,
                                    data,
                                    TaskKind::WorktreeRemove {
                                        path: tree.path.clone(),
                                    },
                                    path,
                                    lang.pick("移除工作树", "Remove worktree"),
                                );
                            }
                        });
                    }
                }
                if ui
                    .button(lang.pick("交互式变基", "Interactive rebase"))
                    .small()
                    .ghost()
                    .clicked()
                    && !data.open_in_terminal(path)
                {
                    ui.toast(elk_core::ops::interactive_rebase_command("HEAD~5"));
                }
            });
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
                    let (_, response) = ui
                        .row()
                        .w_fill()
                        .px(metrics::PAD_X)
                        .py(metrics::PAD_HEAD_Y)
                        .gap(metrics::GAP_BLOCK)
                        .items_center()
                        .rounded_sm()
                        .hover(|style| style.bg(t.muted))
                        .children_with_response(|ui| {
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
                        });
                    ui.context_menu(&response).children(|ui| {
                        if !is_head
                            && ui
                                .menu_item(lang.pick("切换到此分支", "Check out this branch"))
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
                        if ui
                            .menu_item(lang.pick("从此分支新建", "Create branch from here"))
                            .clicked()
                        {
                            state.branch_name.clear();
                            state.branch_start = name.clone();
                            ui.open_dialog(NEW_BRANCH);
                        }
                        if ui.menu_item(lang.pick("重命名", "Rename")).clicked() {
                            state.branch_rename_from = name.clone();
                            state.branch_name = name.clone();
                            ui.open_dialog(RENAME_BRANCH);
                        }
                        if ui
                            .menu_item(lang.pick("与当前分支比较", "Compare with current"))
                            .clicked()
                        {
                            compare_branch.set(Some(name.clone()));
                        }
                        if !is_head
                            && ui
                                .menu_item(lang.pick("合并到当前分支", "Merge into current"))
                                .clicked()
                        {
                            actions.push((
                                TaskKind::Merge {
                                    branch: name.clone(),
                                },
                                name.to_owned(),
                            ));
                        }
                        if !is_head
                            && ui
                                .menu_item(
                                    lang.pick("将当前分支变基到此处", "Rebase current onto this"),
                                )
                                .clicked()
                        {
                            actions.push((
                                TaskKind::Rebase {
                                    upstream: name.clone(),
                                },
                                name.to_owned(),
                            ));
                        }
                        if ui
                            .menu_item(lang.pick("设置上游", "Set upstream"))
                            .clicked()
                        {
                            let upstream = branch
                                .upstream
                                .clone()
                                .unwrap_or_else(|| format!("origin/{name}"));
                            actions.push((
                                TaskKind::SetUpstream {
                                    branch: name.clone(),
                                    upstream,
                                },
                                name.to_owned(),
                            ));
                        }
                        if ui
                            .menu_item(lang.pick("复制分支名", "Copy branch name"))
                            .clicked()
                        {
                            ui.copy_text(&name);
                        }
                        if !is_head {
                            ui.menu_separator();
                            if ui
                                .menu_item(lang.pick("删除分支", "Delete branch"))
                                .clicked()
                            {
                                state.confirm = Some(ConfirmAction::DeleteBranch {
                                    name: name.clone(),
                                    summary: branch.summary.clone(),
                                });
                                ui.open_dialog("repo-confirm");
                            }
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
                                let short = elk_core::ops::local_name_from_remote(&name);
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
                ui.row()
                    .w_fill()
                    .px(metrics::PAD_X)
                    .gap(6.0)
                    .items_center()
                    .children(|ui| {
                        ui.text_input(&mut state.tag_name)
                            .placeholder(lang.pick("新标签名", "New tag name"))
                            .w_fill();
                        if ui
                            .button(lang.pick("创建标签", "Create tag"))
                            .small()
                            .disabled(state.tag_name.trim().is_empty())
                            .clicked()
                        {
                            submit(
                                ui,
                                data,
                                TaskKind::CreateTag {
                                    name: state.tag_name.trim().to_owned(),
                                    message: None,
                                    target: None,
                                },
                                path,
                                lang.pick("创建标签", "Create tag"),
                            );
                            state.tag_name.clear();
                        }
                    });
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
                                state.confirm =
                                    Some(ConfirmAction::DeleteTag { name: name.clone() });
                                ui.open_dialog("repo-confirm");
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
                                state.confirm = Some(ConfirmAction::RemoveRemote {
                                    name: remote.name.clone(),
                                });
                                ui.open_dialog("repo-confirm");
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
                                state.confirm = Some(ConfirmAction::DropStash {
                                    index: stash.index,
                                    message: stash.message.clone(),
                                });
                                ui.open_dialog("repo-confirm");
                            }
                        });
                }
            });
    });
    if let Some(name) = compare_branch.take() {
        data.load_compare(path, "HEAD", &name);
        if let Some(info) = data.compare(path, "HEAD", &name) {
            ui.toast(format!("{} ↑{} ↓{}", name, info.ahead, info.behind));
        }
    }
    for (kind, label) in actions {
        submit(ui, data, kind, path, &label);
    }
}

/// A muted group heading with its count as a badge on the right, the way the
/// winc branch panel labels 本地 and 远程.
pub(super) fn section(ui: &mut Ui<'_>, title: &str, count: usize, lang: Lang) {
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
