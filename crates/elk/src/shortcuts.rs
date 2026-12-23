//! Default keyboard shortcuts and validated per-user overrides.

use std::collections::BTreeMap;

use cpui::{Action, Key, KeyCode, Keymap, Shortcut};

use crate::i18n::Lang;

cpui::actions! {
    pub enum Command {
        Settings = "settings",
        Shortcuts = "shortcuts",
        CycleTheme = "cycle-theme",
        ToggleSidebar = "toggle-sidebar",
        ToggleTasks = "toggle-tasks",
        Search = "search",
        CloseTab = "close-tab",
        ReopenTab = "reopen-tab",
        Commit = "commit",
        Inspect = "inspect",
        Tab1 = "tab-1",
        Tab2 = "tab-2",
        Tab3 = "tab-3",
        Tab4 = "tab-4",
        Tab5 = "tab-5",
        Tab6 = "tab-6",
        Tab7 = "tab-7",
        Tab8 = "tab-8",
        Tab9 = "tab-9",
    }
}

pub const SHORTCUTS: &[(Command, &str, &str, &str)] = &[
    (Command::Settings, "mod-,", "打开设置", "Open settings"),
    (Command::Shortcuts, "mod-k", "查看快捷键", "Show shortcuts"),
    (
        Command::CycleTheme,
        "mod-shift-t",
        "切换到下一主题",
        "Cycle to the next theme",
    ),
    (
        Command::ToggleSidebar,
        "mod-b",
        "显示或隐藏侧边栏",
        "Toggle the sidebar",
    ),
    (
        Command::ToggleTasks,
        "mod-j",
        "显示或隐藏任务面板",
        "Toggle the task panel",
    ),
    (
        Command::Search,
        "mod-f",
        "搜索看板仓库",
        "Search dashboard repositories",
    ),
    (
        Command::CloseTab,
        "mod-w",
        "关闭当前标签页或设置窗口",
        "Close the active tab or settings window",
    ),
    (
        Command::ReopenTab,
        "mod-shift-r",
        "重新打开关闭的标签",
        "Reopen the last closed tab",
    ),
    (
        Command::Commit,
        "mod-enter",
        "提交当前仓库",
        "Commit the current repository",
    ),
    (
        Command::Inspect,
        "mod-shift-i",
        "检查界面",
        "Inspect the interface",
    ),
];

pub const TAB_SHORTCUTS: [(Command, &str); 9] = [
    (Command::Tab1, "mod-1"),
    (Command::Tab2, "mod-2"),
    (Command::Tab3, "mod-3"),
    (Command::Tab4, "mod-4"),
    (Command::Tab5, "mod-5"),
    (Command::Tab6, "mod-6"),
    (Command::Tab7, "mod-7"),
    (Command::Tab8, "mod-8"),
    (Command::Tab9, "mod-9"),
];

impl Command {
    pub fn label(self, lang: Lang) -> String {
        if let Some(&(_, _, zh, en)) = SHORTCUTS
            .iter()
            .find(|&&(command, _, _, _)| command == self)
        {
            return lang.pick(zh, en).to_owned();
        }
        let Some(index) = TAB_SHORTCUTS
            .iter()
            .position(|&(command, _)| command == self)
        else {
            return self.name().to_owned();
        };
        let number = index + 1;
        lang.text(
            format_args!("切换到第 {number} 个标签页"),
            format_args!("Switch to tab {number}"),
        )
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum BindingError {
    Invalid,
    Conflict(Command),
}

struct Binding {
    command: Command,
    default: Shortcut,
    custom: Option<Shortcut>,
}

impl Binding {
    fn key(&self) -> Shortcut {
        self.custom.unwrap_or(self.default)
    }
}

fn bindings(overrides: &BTreeMap<String, String>) -> Vec<Binding> {
    SHORTCUTS
        .iter()
        .map(|&(command, key, _, _)| (command, key))
        .chain(TAB_SHORTCUTS)
        .filter_map(|(command, key)| {
            let default = Shortcut::parse(key)?;
            let custom = overrides
                .get(command.name())
                .and_then(|key| Shortcut::parse(key))
                .filter(|&key| assignable(key));
            Some(Binding {
                command,
                default,
                custom,
            })
        })
        .collect()
}

fn assignable(shortcut: Shortcut) -> bool {
    let apple = cfg!(target_vendor = "apple");
    let mods = shortcut.mods;
    if !apple && mods.cmd {
        return false;
    }
    let primary = mods.cmd || mods.ctrl;
    match shortcut.key {
        KeyCode::Named(
            Key::F1
            | Key::F2
            | Key::F3
            | Key::F4
            | Key::F5
            | Key::F6
            | Key::F7
            | Key::F8
            | Key::F9
            | Key::F10
            | Key::F11
            | Key::F12,
        ) => true,
        KeyCode::Char(char) => {
            let platform_modifier = if apple { mods.cmd } else { mods.ctrl };
            let edits_text = platform_modifier
                && (matches!(char, 'a' | 'c' | 'v' | 'x' | 'z') || (!apple && char == 'y'));
            primary && char.is_ascii_graphic() && !edits_text
        }
        KeyCode::Named(Key::Enter | Key::Space) => primary,
        _ => false,
    }
}

pub fn keymap(overrides: &BTreeMap<String, String>) -> Keymap {
    let mut bindings = bindings(overrides);
    // Hand-edited overrides may collide, including aliases for the platform modifier.
    // Restore the affected defaults until all commands have distinct keys again.
    while let Some((index, _)) = bindings.iter().enumerate().find(|&(index, binding)| {
        binding.custom.is_some()
            && bindings
                .iter()
                .enumerate()
                .any(|(other, candidate)| index != other && binding.key() == candidate.key())
    }) {
        bindings[index].custom = None;
    }
    bindings.into_iter().fold(Keymap::new(), |map, binding| {
        match binding.key().to_text() {
            Some(key) => map.bind(&key, binding.command),
            None => map,
        }
    })
}

/// Bind a key, or restore the default when `shortcut` is `None`.
pub fn rebind(
    overrides: &mut BTreeMap<String, String>,
    command: Command,
    shortcut: Option<Shortcut>,
) -> Result<(), BindingError> {
    let bindings = bindings(overrides);
    let default = bindings
        .iter()
        .find(|binding| binding.command == command)
        .ok_or(BindingError::Invalid)?
        .default;
    let shortcut = shortcut.unwrap_or(default);
    let text = shortcut
        .to_text()
        .filter(|_| assignable(shortcut))
        .ok_or(BindingError::Invalid)?;
    let active = keymap(overrides);
    for other in bindings.iter().filter(|binding| binding.command != command) {
        if other.custom == Some(shortcut) || active.keys(other.command).any(|key| key == shortcut) {
            return Err(BindingError::Conflict(other.command));
        }
    }
    if shortcut == default {
        overrides.remove(command.name());
    } else {
        overrides.insert(command.name().to_owned(), text);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_conflicting_hand_edited_override_keeps_both_defaults() {
        let overrides = BTreeMap::from([("search".to_owned(), "Mod-B".to_owned())]);
        let map = keymap(&overrides);

        assert_eq!(
            map.keys(Command::ToggleSidebar).next(),
            Some(Shortcut::command('b'))
        );
        assert_eq!(
            map.keys(Command::Search).next(),
            Some(Shortcut::command('f'))
        );
    }

    #[test]
    fn inspect_defaults_to_command_shift_i() {
        assert_eq!(
            keymap(&BTreeMap::new()).keys(Command::Inspect).next(),
            Some(Shortcut::command('i').shift())
        );
    }

    #[test]
    fn restoring_a_tab_shortcut_removes_only_its_override() {
        let mut overrides = BTreeMap::from([
            ("tab-2".to_owned(), "f2".to_owned()),
            ("search".to_owned(), "f3".to_owned()),
        ]);
        rebind(&mut overrides, Command::Tab2, None).unwrap();

        assert_eq!(
            overrides,
            BTreeMap::from([("search".to_owned(), "f3".to_owned())])
        );
        assert_eq!(
            keymap(&overrides).keys(Command::Tab2).next(),
            Some(Shortcut::command('2'))
        );
    }
}
