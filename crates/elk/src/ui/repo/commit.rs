use super::*;

// ---- commit ----

/// Message inputs, amend checkbox and commit actions.
pub(super) fn commit_panel(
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
        signoff,
        pending_commit,
        ..
    } = view;
    let (commit_title, commit_body, amend, signoff) = (
        &mut **commit_title,
        &mut **commit_body,
        &mut **amend,
        &mut **signoff,
    );
    let busy = pending_commit.is_some();
    data.load_refs(path);
    ui.container(panel(&t))
        .fill()
        .px(metrics::PAD_X)
        .py(6.0)
        .gap(5.0)
        .disabled(busy)
        .children(|ui| {
            let compact = ui.available_width() < 475.0;
            ui.row().w_fill().gap(7.0).items_center().children(|ui| {
                ui.icon(IconName::Edit)
                    .size(metrics::ICON_MD)
                    .text_color(t.accent);
                ui.text(lang.pick("提交信息", "Commit message"))
                    .font_semibold();
            });
            ui.scroll().fill().min_h(0.0).gap(4.0).children(|ui| {
                ui.text_input(commit_title)
                    .placeholder(lang.pick("提交标题…", "Commit title…"))
                    .w_fill();
                ui.textarea(commit_body)
                    .multiline(2)
                    .placeholder(lang.pick("提交说明…", "Commit message…"))
                    .w_fill();
                ui.row().gap(4.0).children(|ui| {
                    for prefix in ["feat: ", "fix: ", "docs: ", "chore: "] {
                        if ui.button(prefix.trim()).small().ghost().clicked()
                            && !commit_title.starts_with(prefix)
                        {
                            commit_title.insert_str(0, prefix);
                        }
                    }
                });
                let recent: Vec<String> = data
                    .history(path)
                    .iter()
                    .take(5)
                    .map(|entry| entry.summary.clone())
                    .collect();
                if !recent.is_empty() {
                    ui.scroll().both_axes().w_fill().h(28.0).children(|ui| {
                        ui.row().gap(4.0).children(|ui| {
                            ui.text(lang.pick("历史", "History")).text_sm().muted();
                            for summary in &recent {
                                if ui.button(summary.as_str()).small().ghost().clicked() {
                                    *commit_title = summary.clone();
                                }
                            }
                        })
                    });
                }
                if *amend && commit_title.trim().is_empty() && commit_body.trim().is_empty() {
                    data.load_last_message(path);
                    if let Some(message) = data.last_message(path) {
                        let mut lines = message.lines();
                        *commit_title = lines.next().unwrap_or("").to_owned();
                        *commit_body = lines.collect::<Vec<_>>().join("\n").trim().to_owned();
                    }
                }
                let identity = data.identity(path).to_owned();
                if !identity.is_empty() {
                    ui.text(identity).text_sm().muted();
                }
                if let Some(task) = data.tasks.iter().rev().find(|task| {
                    matches!(task.kind, TaskKind::Commit { .. })
                        && task.subtasks.iter().any(|sub| sub.repo == path)
                        && matches!(task.state(), elk_core::model::TaskState::Failed(_))
                }) {
                    for sub in &task.subtasks {
                        if let elk_core::model::TaskState::Failed(reason) = &sub.state {
                            ui.text(reason.as_str())
                                .text_sm()
                                .text_color(theme::on_tint(&t, t.danger));
                        }
                        for line in sub.log.iter().rev().take(8).rev() {
                            ui.text(line.as_str()).text_sm().muted();
                        }
                    }
                }
                let no_upstream = data
                    .snapshots
                    .get(path)
                    .is_some_and(|snapshot| snapshot.ahead.is_none());
                if no_upstream {
                    let remotes: Vec<String> = data
                        .refs(path)
                        .map(|refs| {
                            refs.remotes
                                .iter()
                                .map(|remote| remote.name.clone())
                                .collect()
                        })
                        .unwrap_or_default();
                    if remotes.is_empty() {
                        ui.text(lang.pick(
                            "当前分支还没有上游，推送时会设置。",
                            "This branch has no upstream yet; push will set one.",
                        ))
                        .text_sm()
                        .muted();
                    } else {
                        ui.row().gap(4.0).items_center().children(|ui| {
                            ui.text(lang.pick("设置上游到", "Set upstream to"))
                                .text_sm()
                                .muted();
                            for remote in remotes {
                                if ui.button(remote.as_str()).small().ghost().clicked() {
                                    let branch = data
                                        .snapshots
                                        .get(path)
                                        .and_then(|snapshot| match &snapshot.head {
                                            elk_core::model::HeadState::Branch { name, .. } => {
                                                Some(name.clone())
                                            }
                                            _ => None,
                                        })
                                        .unwrap_or_else(|| "HEAD".to_owned());
                                    let _ = data.submit_one(
                                        TaskKind::SetUpstream {
                                            upstream: format!("{remote}/{branch}"),
                                            branch,
                                        },
                                        path,
                                    );
                                }
                            }
                        });
                    }
                }
            });
            let mut actions = None;
            let mut branch = None;
            if ui.action(crate::shortcuts::Command::Commit)
                && !busy
                && (!commit_title.trim().is_empty() || *amend)
            {
                actions = Some(false);
            }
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
                    ui.checkbox(signoff, lang.pick("Sign-off", "Sign-off"));
                    ui.spacer();
                    ui.text(format_args!("{}/72", commit_title.chars().count()))
                        .text_sm()
                        .muted();
                    if ui
                        .button(lang.pick("提交并推送", "Commit and push"))
                        .icon(IconName::Upload)
                        .small()
                        .outline()
                        .disabled(busy || (commit_title.trim().is_empty() && !*amend))
                        .clicked()
                    {
                        actions = Some(true);
                    }
                    if ui
                        .button(lang.pick("提交", "Commit"))
                        .icon(IconName::Check)
                        .small()
                        .primary()
                        .disabled(busy || (commit_title.trim().is_empty() && !*amend))
                        .clicked()
                    {
                        actions = Some(false);
                    }
                    if ui
                        .button(lang.pick("提交到新分支", "Commit on new branch"))
                        .icon(IconName::GitBranch)
                        .icon_only()
                        .tooltip(lang.pick("提交到新分支", "Commit on new branch"))
                        .small()
                        .ghost()
                        .disabled(busy || *amend || commit_title.trim().is_empty())
                        .clicked()
                    {
                        let slug: String = commit_title
                            .chars()
                            .map(|ch| {
                                if ch.is_ascii_alphanumeric() {
                                    ch.to_ascii_lowercase()
                                } else {
                                    '-'
                                }
                            })
                            .collect();
                        branch = Some(
                            format!("commit-{slug}")
                                .trim_matches('-')
                                .chars()
                                .take(40)
                                .collect(),
                        );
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
                if let Some(id) = data.submit_one(
                    TaskKind::Commit {
                        message,
                        amend: *amend,
                        push,
                        signoff: *signoff,
                        branch,
                    },
                    path,
                ) {
                    ui.toast(label.to_owned())
                        .description(data::display_path(path))
                        .key("repo-task");
                    **pending_commit = Some(id);
                }
            }
        });
}
