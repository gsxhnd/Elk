use super::*;

pub(super) const NEW_BRANCH: &str = "repo-new-branch";
pub(super) const RENAME_BRANCH: &str = "repo-rename-branch";
pub(super) const NEW_REMOTE: &str = "repo-new-remote";

pub(super) fn confirm_dialog(
    ui: &mut Ui<'_>,
    path: &Path,
    state: &mut RepoState,
    data: &mut Data,
    lang: Lang,
) {
    let Some(action) = state.confirm.clone() else {
        let _ = ui.alert_dialog("repo-confirm", lang.pick("确认操作", "Confirm"));
        return;
    };
    let (title, description, confirm) = match &action {
        ConfirmAction::Discard {
            path: file,
            untracked,
            staged,
        } => {
            if *untracked {
                (
                    lang.pick("删除未跟踪文件？", "Delete the untracked file?"),
                    lang.text(
                        format_args!("{file} 将移到废纸篓。"),
                        format_args!("{file} will be moved to the trash."),
                    ),
                    lang.pick("移到废纸篓", "Move to trash"),
                )
            } else if *staged {
                (
                    lang.pick("恢复工作区文件？", "Restore the working tree file?"),
                    lang.text(
                        format_args!("将丢弃 {file} 的工作区改动，暂存内容保留。"),
                        format_args!(
                            "Working tree changes to {file} will be discarded; the index is kept."
                        ),
                    ),
                    lang.pick("丢弃工作区改动", "Discard working tree changes"),
                )
            } else {
                (
                    lang.pick("丢弃更改？", "Discard changes?"),
                    lang.text(
                        format_args!("将恢复 {file}，未保存的编辑会丢失。"),
                        format_args!("{file} will be restored; unsaved edits will be lost."),
                    ),
                    lang.pick("丢弃更改", "Discard changes"),
                )
            }
        }
        ConfirmAction::DeleteBranch { name, summary } => (
            lang.pick("删除分支？", "Delete branch?"),
            lang.text(
                format_args!("{name}\n最后一次提交：{summary}"),
                format_args!("{name}\nLast commit: {summary}"),
            ),
            lang.pick("删除分支", "Delete branch"),
        ),
        ConfirmAction::DeleteTag { name } => (
            lang.pick("删除标签？", "Delete tag?"),
            name.clone(),
            lang.pick("删除标签", "Delete tag"),
        ),
        ConfirmAction::DropStash { message, .. } => (
            lang.pick("删除贮藏？", "Drop stash?"),
            message.clone(),
            lang.pick("删除贮藏", "Drop stash"),
        ),
        ConfirmAction::RemoveRemote { name } => (
            lang.pick("移除远端？", "Remove remote?"),
            name.clone(),
            lang.pick("移除远端", "Remove remote"),
        ),
        ConfirmAction::Abort => (
            lang.pick("中止当前操作？", "Abort?"),
            lang.pick(
                "冲突解决进度可能丢失。",
                "Conflict resolution progress may be lost.",
            )
            .to_owned(),
            lang.pick("中止", "Abort"),
        ),
        ConfirmAction::Reset { oid, mode } => (
            lang.pick("重置到该提交？", "Reset to this commit?"),
            format!("{oid} ({mode})"),
            lang.pick("重置", "Reset"),
        ),
    };
    if ui
        .alert_dialog("repo-confirm", title)
        .description(description)
        .confirm(confirm)
        .danger()
        .confirmed()
    {
        match action {
            ConfirmAction::Discard {
                path: file,
                untracked,
                ..
            } => {
                let target = PathBuf::from(&file);
                let (tracked, untracked) = if untracked {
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
            ConfirmAction::DeleteBranch { name, .. } => submit(
                ui,
                data,
                TaskKind::DeleteBranch { name, force: false },
                path,
                lang.pick("删除分支", "Delete branch"),
            ),
            ConfirmAction::DeleteTag { name } => submit(
                ui,
                data,
                TaskKind::DeleteTag { name },
                path,
                lang.pick("删除标签", "Delete tag"),
            ),
            ConfirmAction::DropStash { index, .. } => submit(
                ui,
                data,
                TaskKind::StashDrop { index },
                path,
                lang.pick("删除贮藏", "Drop stash"),
            ),
            ConfirmAction::RemoveRemote { name } => submit(
                ui,
                data,
                TaskKind::RemoteRemove { name },
                path,
                lang.pick("移除远端", "Remove remote"),
            ),
            ConfirmAction::Abort => submit(
                ui,
                data,
                TaskKind::ConflictAbort,
                path,
                lang.pick("中止", "Abort"),
            ),
            ConfirmAction::Reset { oid, mode } => submit(
                ui,
                data,
                TaskKind::Reset { oid, mode },
                path,
                lang.pick("重置", "Reset"),
            ),
        }
        state.confirm = None;
    } else if ui.dialog_dismissed("repo-confirm") {
        state.confirm = None;
    }
}

/// The dialogs of the branches page.
pub(super) fn dialogs(
    ui: &mut Ui<'_>,
    path: &Path,
    state: &mut RepoState,
    data: &mut Data,
    lang: Lang,
) {
    confirm_dialog(ui, path, state, data, lang);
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
                    TaskKind::CreateBranch { name, start },
                    path,
                    lang.pick("新建分支", "New branch"),
                );
                ui.close_dialog(NEW_BRANCH);
            }
        });
    ui.dialog(RENAME_BRANCH)
        .title(lang.pick("重命名分支", "Rename branch"))
        .children(|ui| {
            ui.text(state.branch_rename_from.as_str()).text_sm().muted();
            let submitted = ui
                .text_input(&mut state.branch_name)
                .placeholder(lang.pick("新分支名", "New branch name"))
                .autofocus()
                .submitted();
            let ready = !state.branch_name.trim().is_empty()
                && state.branch_name.trim() != state.branch_rename_from;
            let (cancel, rename) = ui
                .row()
                .w_fill()
                .gap(metrics::GAP_BLOCK)
                .items_center()
                .justify_end()
                .children(|ui| {
                    let cancel = ui.button(lang.pick("取消", "Cancel")).ghost().clicked();
                    let rename = ui
                        .button(lang.pick("重命名", "Rename"))
                        .primary()
                        .disabled(!ready)
                        .clicked();
                    (cancel, rename)
                });
            if cancel {
                ui.close_dialog(RENAME_BRANCH);
            } else if (rename || submitted) && ready {
                let old = state.branch_rename_from.clone();
                let new = state.branch_name.trim().to_owned();
                submit(
                    ui,
                    data,
                    TaskKind::RenameBranch { old, new },
                    path,
                    lang.pick("重命名", "Rename"),
                );
                ui.close_dialog(RENAME_BRANCH);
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
