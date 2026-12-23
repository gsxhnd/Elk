//! Collapsible task center along the bottom of the main column: the batches
//! running on the task queue, their progress, and the way to stop or retry
//! them.

use std::time::SystemTime;

use cpui::{Color, IconName, Motion, Scrollbar, Ui};
use elk_core::model::{Task, TaskState};

use super::metrics;
use super::parts::{Spacing, chip, entrance, icon_tile, stagger};
use crate::data::{self, Data};
use crate::i18n::Lang;
use crate::shortcuts::Command;
use crate::theme;

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum TaskFilter {
    #[default]
    All,
    Running,
    Failed,
    Done,
}

pub(super) fn task_panel(
    ui: &mut Ui<'_>,
    data: &mut Data,
    open: bool,
    progress: f32,
    spacing: Spacing,
    lang: Lang,
    panel_height: &mut f32,
) {
    let t = ui.theme();
    let toggle_label = if open {
        lang.pick("收起任务面板", "Collapse the task panel")
    } else {
        lang.pick("展开任务面板", "Expand the task panel")
    };
    let running = data
        .tasks
        .iter()
        .filter(|task| matches!(task.state(), TaskState::Running | TaskState::Queued))
        .count();
    let done = data
        .tasks
        .iter()
        .filter(|task| matches!(task.state(), TaskState::Success))
        .count();
    let (_, height) = ui.window_size();
    let row_height = metrics::ROW_TASK * t.text_scale;
    let max_body = (height * 0.35).max(row_height * 2.0);
    if *panel_height <= 0.0 {
        *panel_height = max_body;
    }
    let body_height = (*panel_height).clamp(row_height * 2.0, height * 0.6);
    let mut clear = false;
    let filter = ui.local_mut("task-filter", || TaskFilter::All, |filter| *filter);
    ui.column()
        .w_fill()
        .px(spacing.inset)
        .pb((spacing.gap - 2.0).max(0.0))
        .children(|ui| {
            ui.separator();
            ui.column().w_fill().children(|ui| {
                ui.row()
                    .w_fill()
                    .h(metrics::ROW_TASKS_TITLE * t.text_scale)
                    .px(metrics::PAD_X)
                    .gap(metrics::GAP_ROW)
                    .items_center()
                    .children(|ui| {
                        icon_tile(ui, IconName::Checklist, t.accent, metrics::TILE_TASKS);
                        ui.text(lang.pick("任务", "Tasks")).font_semibold();
                        chip(
                            ui,
                            lang.text(
                                format_args!("{running} 进行中"),
                                format_args!("{running} running"),
                            ),
                            theme::info(&t),
                        );
                        ui.text(
                            lang.text(format_args!("{done} 完成"), format_args!("{done} done")),
                        )
                        .text_sm()
                        .muted();
                        ui.spacer();
                        for (value, label) in [
                            (TaskFilter::All, lang.pick("全部", "All")),
                            (TaskFilter::Running, lang.pick("进行中", "Running")),
                            (TaskFilter::Failed, lang.pick("失败", "Failed")),
                            (TaskFilter::Done, lang.pick("完成", "Done")),
                        ] {
                            if ui.button(label).small().ghost().clicked() {
                                ui.local_mut(
                                    "task-filter",
                                    || TaskFilter::All,
                                    |slot| *slot = value,
                                );
                            }
                        }
                        clear = ui
                            .button(lang.pick("清除已完成", "Clear finished"))
                            .icon(IconName::Eraser)
                            .icon_only()
                            .small()
                            .ghost()
                            .tooltip(lang.pick("清除已完成", "Clear finished"))
                            .disabled(!data.tasks.iter().any(|task| task.state().is_finished()))
                            .clicked();
                        ui.button(toggle_label)
                            .icon(if open {
                                IconName::PanelBottom
                            } else {
                                IconName::PanelBottomCollapsed
                            })
                            .icon_only()
                            .small()
                            .ghost()
                            .tooltip(toggle_label)
                            .action(Command::ToggleTasks);
                    });
                if progress > 0.0 && body_height > 0.0 {
                    ui.separator();
                    ui.scroll()
                        .w_fill()
                        .h(body_height * progress)
                        .opacity(progress)
                        .disabled(!open)
                        .scrollbar(if progress == 1.0 {
                            Scrollbar::Auto
                        } else {
                            Scrollbar::Never
                        })
                        .children(|ui| task_list(ui, data, row_height, lang, filter));
                }
                if open {
                    let (_, handle) = ui.row().w_fill().h(6.0).children_with_response(|_| {});
                    let hovered = handle.hovered();
                    let pressed = handle.pressed();
                    if hovered {
                        ui.set_cursor(cpui::CursorIcon::ResizeVertical);
                    }
                    let pointer = ui.input().pointer.map(|at| at.1);
                    let input_pressed = ui.input().pressed;
                    let input_down = ui.input().down;
                    ui.local_mut(
                        "task-resize",
                        || None::<(f32, f32)>,
                        |drag| {
                            if input_pressed && pressed {
                                if let Some(at) = pointer {
                                    *drag = Some((at, body_height));
                                }
                            } else if let Some((start, from)) = *drag {
                                match (input_down, pointer) {
                                    (true, Some(at)) => {
                                        *panel_height = (from + (start - at))
                                            .clamp(row_height * 2.0, height * 0.6);
                                    }
                                    (false, _) => *drag = None,
                                    _ => {}
                                }
                            }
                        },
                    );
                }
            });
        });
    if clear {
        data.clear_finished();
    }
    // Keep the bars moving while anything runs.
    if running > 0 {
        ui.request_repaint_after(std::time::Duration::from_millis(400));
    }
}

fn task_list(ui: &mut Ui<'_>, data: &mut Data, height: f32, lang: Lang, filter: TaskFilter) {
    // Bars fill in one after another as the panel opens.
    let reveal = entrance(
        ui,
        "task-bars",
        Motion::new(0.5).cubic_bezier(0.16, 1.0, 0.3, 1.0),
    );
    let total = data.tasks.len();
    // Newest first: the batch just submitted leads.
    for (index, task) in data.tasks.iter().rev().enumerate() {
        let state = task.state();
        let keep = match filter {
            TaskFilter::All => true,
            TaskFilter::Running => matches!(
                state,
                TaskState::Running | TaskState::Queued | TaskState::Canceling
            ),
            TaskFilter::Failed => matches!(state, TaskState::Failed(_) | TaskState::Skipped(_)),
            TaskFilter::Done => matches!(state, TaskState::Success | TaskState::Canceled),
        };
        if !keep {
            continue;
        }
        if index != 0 {
            ui.separator();
        }
        let row = task_row(ui, task, stagger(reveal, index, total, 0.1), height, lang);
        match row {
            RowAction::Cancel => data.cancel(task.id, None),
            RowAction::Retry => {
                data.retry_failed(task.id);
            }
            RowAction::CopyLog => {
                let log = task
                    .subtasks
                    .iter()
                    .flat_map(|sub| sub.log.iter().cloned())
                    .collect::<Vec<_>>()
                    .join("\n");
                ui.copy_text(&log);
            }
            RowAction::None => {}
        }
        if task.subtasks.len() > 1 && !matches!(task.state(), TaskState::Success) {
            for sub in &task.subtasks {
                ui.row()
                    .w_fill()
                    .px(metrics::PAD_X)
                    .gap(6.0)
                    .items_center()
                    .children(|ui| {
                        ui.text(data::repo_name(&sub.repo))
                            .text_sm()
                            .w_fill()
                            .truncate();
                        ui.text(format!("{:?}", sub.state)).text_sm().muted();
                        if !sub.state.is_finished()
                            && ui
                                .button(lang.pick("取消", "Cancel"))
                                .small()
                                .ghost()
                                .clicked()
                        {
                            data.cancel(task.id, Some(&sub.repo));
                        }
                    });
            }
        }
    }
}

enum RowAction {
    None,
    Cancel,
    Retry,
    CopyLog,
}

/// One task: state, name, progress, elapsed time and the way to stop it.
fn task_row(ui: &mut Ui<'_>, task: &Task, reveal: f32, height: f32, lang: Lang) -> RowAction {
    let t = ui.theme();
    let state = task.state();
    let mut action = RowAction::None;
    ui.row()
        .w_fill()
        .h(height)
        .px(metrics::PAD_X)
        .gap(metrics::GAP_BLOCK)
        .items_center()
        .children(|ui| {
            match state {
                TaskState::Running | TaskState::Queued | TaskState::Canceling => {
                    ui.row()
                        .size(metrics::TILE, metrics::TILE)
                        .center()
                        .children(|ui| {
                            ui.spinner().size(metrics::SPINNER_ROW);
                        });
                }
                TaskState::Success => {
                    icon_tile(ui, IconName::Success, t.success, metrics::TILE);
                }
                TaskState::Failed(_) | TaskState::Skipped(_) => {
                    icon_tile(ui, IconName::Error, t.danger, metrics::TILE);
                }
                TaskState::Canceled => {
                    icon_tile(ui, IconName::Close, t.muted_foreground, metrics::TILE);
                }
            }
            let label = data::task_label(&task.kind, lang);
            ui.column().w_fill().min_w(0.0).gap(1.0).children(|ui| {
                ui.text(lang.text(
                    format_args!("{} · {} 个仓库", label, task.subtasks.len()),
                    format_args!("{} · {} repositories", label, task.subtasks.len()),
                ))
                .text_sm()
                .font_semibold()
                .truncate();
                ui.text(detail(task, &label, lang))
                    .text_sm()
                    .text_color(match state {
                        TaskState::Failed(_) => theme::on_tint(&t, t.danger),
                        _ => t.muted_foreground,
                    })
                    .truncate();
                if let Some(sub) = task.subtasks.iter().find(|sub| !sub.log.is_empty()) {
                    ui.text(sub.log.last().cloned().unwrap_or_default())
                        .text_sm()
                        .muted()
                        .truncate();
                }
                for sub in &task.subtasks {
                    if let TaskState::Failed(reason) = &sub.state {
                        ui.text(format!("{}: {reason}", data::repo_name(&sub.repo)))
                            .text_sm()
                            .text_color(theme::on_tint(&t, t.danger))
                            .truncate();
                    }
                    for step in &sub.steps {
                        ui.text(format!("{} {}", step.key, step.detail))
                            .text_sm()
                            .muted();
                    }
                }
            });
            let counts = task.counts();
            let finished = counts.success + counts.failed + counts.skipped + counts.canceled;
            let fraction = if task.subtasks.is_empty() {
                0.0
            } else {
                finished as f32 / task.subtasks.len() as f32
            };
            let color = match state {
                TaskState::Running | TaskState::Queued | TaskState::Canceling => t.accent,
                TaskState::Success => t.success,
                TaskState::Failed(_) | TaskState::Skipped(_) => t.danger,
                TaskState::Canceled => t.muted_foreground,
            };
            bar(ui, fraction * reveal, color);
            ui.text(format_args!("{}/{}", finished, task.subtasks.len()))
                .text_sm()
                .mono()
                .muted()
                .tabular_nums(true)
                .w(metrics::COL_COUNT);
            ui.text(elapsed(task))
                .text_sm()
                .mono()
                .muted()
                .w(metrics::COL_ELAPSED);
            if ui
                .button("")
                .icon(IconName::Copy)
                .icon_only()
                .small()
                .ghost()
                .tooltip(lang.pick("复制日志", "Copy log"))
                .clicked()
            {
                action = RowAction::CopyLog;
            }
            if matches!(
                state,
                TaskState::Running | TaskState::Queued | TaskState::Canceling
            ) {
                if ui
                    .button("")
                    .icon(IconName::Close)
                    .icon_only()
                    .small()
                    .ghost()
                    .aria_label(lang.pick("取消任务", "Cancel the task"))
                    .tooltip(lang.pick("取消任务", "Cancel the task"))
                    .clicked()
                {
                    action = RowAction::Cancel;
                }
            } else if elk_core::task::can_retry(task) {
                let retry = lang.pick("重试", "Retry");
                if ui
                    .button("")
                    .icon(IconName::Refresh)
                    .icon_only()
                    .small()
                    .ghost()
                    .aria_label(retry)
                    .tooltip(retry)
                    .clicked()
                {
                    action = RowAction::Retry;
                }
            } else {
                ui.row()
                    .size(t.control_height_sm, t.control_height_sm)
                    .children(|_| {});
            }
        });
    action
}

/// The one line under the name: the running repository, or the tally.
fn detail(task: &Task, label: &str, lang: Lang) -> String {
    if let Some(sub) = task
        .subtasks
        .iter()
        .find(|sub| matches!(sub.state, TaskState::Running))
    {
        return lang.text(
            format_args!("正在{} {}", label, data::repo_name(&sub.repo)),
            format_args!("{} {}", label, data::repo_name(&sub.repo)),
        );
    }
    let counts = task.counts();
    let mut parts = Vec::new();
    if counts.success > 0 {
        parts.push(lang.text(
            format_args!("{} 成功", counts.success),
            format_args!("{} ok", counts.success),
        ));
    }
    if counts.failed > 0 {
        parts.push(lang.text(
            format_args!("{} 失败", counts.failed),
            format_args!("{} failed", counts.failed),
        ));
    }
    if counts.skipped > 0 {
        parts.push(lang.text(
            format_args!("{} 跳过", counts.skipped),
            format_args!("{} skipped", counts.skipped),
        ));
    }
    if counts.canceled > 0 {
        parts.push(lang.pick("已取消", "canceled").to_owned());
    }
    if parts.is_empty() {
        if let TaskState::Failed(reason) = task.state() {
            return reason;
        }
        return lang.pick("排队中", "Queued").to_owned();
    }
    parts.join(" · ")
}

/// How long the task has been or was running.
fn elapsed(task: &Task) -> String {
    let Some(started) = task.started_at else {
        return "—".to_owned();
    };
    let end = task.finished_at.unwrap_or_else(SystemTime::now);
    let secs = end
        .duration_since(started)
        .unwrap_or_default()
        .as_secs_f64();
    if secs < 60.0 {
        format!("{secs:.1}s")
    } else {
        format!("{}m{}s", (secs / 60.0) as u64, (secs % 60.0) as u64)
    }
}

/// A progress bar: `fraction` of the track, in `color`.
fn bar(ui: &mut Ui<'_>, fraction: f32, color: Color) {
    let t = ui.theme();
    ui.row()
        .w(metrics::BAR_W)
        .h(metrics::BAR_H)
        .rounded_full()
        .bg(t.muted)
        .children(|ui| {
            ui.row()
                .w(120.0 * fraction.clamp(0.0, 1.0))
                .h_fill()
                .rounded_full()
                .bg(color)
                .children(|_| {});
        });
}
