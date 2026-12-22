//! Shortcut list and the keyboard recorder in Settings.

use cpui::{Action, Key, KeyCode, Shortcut, Ui};
use elk_core::config::{AppConfig, ConfigStore};

use super::parts::{matches_query, settings_heading, settings_row};
use crate::i18n::Lang;
use crate::shortcuts::{self, BindingError, Command, SHORTCUTS, TAB_SHORTCUTS};

const RECORDER: &str = "record-shortcut";

pub struct Editor {
    command: Command,
    issue: Option<Issue>,
}

enum Issue {
    Binding(BindingError),
    Save,
}

impl Issue {
    fn message(&self, lang: Lang) -> String {
        match self {
            Self::Binding(BindingError::Invalid) => lang
                .pick(
                    "请选择带 ⌘ 或 Ctrl 的组合键，或 F1–F12。文字编辑快捷键不能覆盖。",
                    "Use a Command or Ctrl combination, or F1–F12. Editing shortcuts are reserved.",
                )
                .to_owned(),
            Self::Binding(BindingError::Conflict(command)) => {
                let label = command.label(lang);
                lang.text(
                    format_args!("「{label}」已使用这个快捷键。"),
                    format_args!("This shortcut is already assigned to “{label}”."),
                )
            }
            Self::Save => lang
                .pick(
                    "无法保存快捷键。请检查配置目录是否可写。",
                    "Could not save the shortcut. Check that the config directory is writable.",
                )
                .to_owned(),
        }
    }
}

/// Draws the shortcut groups that match `query`. Returns whether any row was shown.
pub fn list(ui: &mut Ui<'_>, editing: &mut Option<Editor>, lang: Lang, query: &str) -> bool {
    let section = matches_query(query, &["快捷键", "Shortcuts", "键盘", "Keyboard"]);
    let application = shown_commands(
        SHORTCUTS.iter().map(|&(command, _, _, _)| command),
        query,
        section,
    );
    let tabs = shown_commands(
        TAB_SHORTCUTS.into_iter().map(|(command, _)| command),
        query,
        section,
    );
    if application.is_empty() && tabs.is_empty() {
        return false;
    }
    settings_heading(ui, lang.pick("快捷键", "Shortcuts"));
    ui.text(lang.pick(
        "点击快捷键即可修改，修改后自动保存。",
        "Click a shortcut to edit. Changes save automatically.",
    ))
    .text_sm()
    .muted();
    shortcut_group(
        ui,
        editing,
        lang.pick("应用操作", "Application"),
        &application,
        lang,
    );
    shortcut_group(
        ui,
        editing,
        lang.pick("切换标签页", "Switch tabs"),
        &tabs,
        lang,
    );
    true
}

fn shown_commands(
    commands: impl Iterator<Item = Command>,
    query: &str,
    section: bool,
) -> Vec<Command> {
    commands
        .filter(|&command| {
            let zh = command.label(Lang::Zh);
            let en = command.label(Lang::En);
            section || matches_query(query, &[&zh, &en])
        })
        .collect()
}

fn shortcut_group(
    ui: &mut Ui<'_>,
    editing: &mut Option<Editor>,
    title: &str,
    commands: &[Command],
    lang: Lang,
) {
    if commands.is_empty() {
        return;
    }
    settings_heading(ui, title);
    for &command in commands {
        let label = command.label(lang);
        let key = ui.key_for(command).map_or_else(
            || lang.pick("设置", "Set shortcut").to_owned(),
            |key| key.to_string(),
        );
        settings_row(ui, &label, "", |ui| {
            if ui
                .button(key)
                .small()
                .outline()
                .aria_label(lang.text(
                    format_args!("修改快捷键：{label}"),
                    format_args!("Edit shortcut: {label}"),
                ))
                .clicked()
            {
                *editing = Some(Editor {
                    command,
                    issue: None,
                });
                ui.open_dialog(RECORDER);
            }
        });
    }
}

pub fn recorder(
    ui: &mut Ui<'_>,
    editing: &mut Option<Editor>,
    ready: bool,
    config: &mut AppConfig,
    store: &ConfigStore,
    lang: Lang,
) {
    let Some(editor) = editing.as_mut() else {
        return;
    };
    let captured = if ready {
        ui.input().shortcuts.iter().copied().rev().find(|key| {
            key.mods.ctrl
                || key.mods.cmd
                || !matches!(
                    key.key,
                    KeyCode::Named(Key::Tab | Key::Enter | Key::Space | Key::Escape)
                )
        })
    } else {
        None
    };
    if let Some(Shortcut {
        key: KeyCode::Named(key @ (Key::Enter | Key::Space)),
        ..
    }) = captured
    {
        ui.take_key(key);
    }

    let finished = ui
        .dialog(RECORDER)
        .title(lang.pick("修改快捷键", "Edit shortcut"))
        .children(|ui| {
            if let Some(key) = captured
                && ui.is_dialog_open(RECORDER)
                && editor.apply(ui, Some(key), config, store)
            {
                return true;
            }
            ui.row().w_fill().gap(8.0).items_center().children(|ui| {
                ui.text(editor.command.label(lang)).font_semibold().w_fill();
                if let Some(key) = ui.key_for(editor.command) {
                    ui.kbd(key);
                }
            });
            ui.text(lang.pick(
                "按下新的组合键，或按 Esc 取消。",
                "Press a new shortcut, or press Esc to cancel.",
            ))
            .muted();
            let (cancel, reset) = ui
                .row()
                .w_fill()
                .gap(8.0)
                .items_center()
                .justify_end()
                .children(|ui| {
                    let reset = ui
                        .button(lang.pick("恢复默认", "Restore default"))
                        .outline()
                        .disabled(!config.shortcuts.contains_key(editor.command.name()))
                        .clicked();
                    let cancel = ui.button(lang.pick("取消", "Cancel")).ghost().response();
                    ui.focus_on_open(&cancel);
                    (cancel.clicked(), reset)
                });
            let finished = cancel || (reset && editor.apply(ui, None, config, store));
            if let Some(issue) = &editor.issue {
                ui.alert(issue.message(lang)).danger();
            }
            finished
        });
    if finished == Some(true) || !ui.is_dialog_open(RECORDER) {
        ui.close_dialog(RECORDER);
        *editing = None;
    }
}

impl Editor {
    fn apply(
        &mut self,
        ui: &mut Ui<'_>,
        key: Option<Shortcut>,
        config: &mut AppConfig,
        store: &ConfigStore,
    ) -> bool {
        let mut revised = config.clone();
        if let Err(err) = shortcuts::rebind(&mut revised.shortcuts, self.command, key) {
            self.issue = Some(Issue::Binding(err));
            return false;
        }
        if revised.shortcuts != config.shortcuts {
            if let Err(err) = store.save_config(&revised) {
                tracing::warn!("failed to save shortcut: {err}");
                self.issue = Some(Issue::Save);
                return false;
            }
            ui.set_keymap(shortcuts::keymap(&revised.shortcuts));
            *config = revised;
        }
        true
    }
}
