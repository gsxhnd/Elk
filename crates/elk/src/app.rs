//! Elk application: the main window and the settings window.

use std::time::Duration;

use cpui::{App, AppControl, FocusVia, Locale, Place, Ui, Window};
use elk_core::config::{AppConfig, ConfigStore};

use crate::data::Data;
use crate::glass::FrostedGlass;
use crate::i18n::Lang;
use crate::menu::{self, Action};
use crate::shortcuts::Command;
use crate::theme::ThemeChoice;
use crate::ui::settings::{self, SettingsState};
use crate::ui::{self, SETTINGS, ShellState};

pub struct ElkApp {
    store: ConfigStore,
    config: AppConfig,
    glass: FrostedGlass,
    state: ShellState,
    data: Data,
    settings: SettingsState,
    /// Focus outline and frame timings, toggled with ⌘⇧I / Ctrl+Shift+I.
    inspect: bool,
    /// The macOS system menu is installed once the event loop is running.
    menu_installed: bool,
    /// The scan pool and the task queue start with the first update pass.
    engine_started: bool,
    window_was_focused: bool,
    config_error: Option<String>,
}

impl ElkApp {
    pub fn new(store: ConfigStore, config: AppConfig) -> Self {
        let data = Data::load(&store);
        let config_error = store.load_config().err().map(|err| err.to_string());
        let mut state = ShellState::new();
        let ui_state = store.load_ui_state();
        state.restore_tabs_ordered(
            &ui_state.open_tabs,
            ui_state.active_tab,
            &ui_state.closed_tabs,
            &ui_state.tab_order,
            ui_state.dashboard_open,
        );
        Self {
            store,
            config,
            glass: FrostedGlass::new(),
            state,
            data,
            settings: SettingsState::default(),
            inspect: false,
            menu_installed: false,
            engine_started: false,
            window_was_focused: true,
            config_error,
        }
    }

    /// Writes the settings back to `config.toml`.
    fn save(&mut self) {
        if let Err(err) = self.store.save_config(&self.config) {
            tracing::warn!("failed to save config: {err}");
            self.config_error = Some(err.to_string());
        }
    }

    /// Once per frame of the main window: hands the external tool settings to
    /// the data layer, refreshes on the configured interval, and surfaces the
    /// engine's notices as toasts.
    fn tick(&mut self, ui: &mut Ui<'_>, lang: Lang) {
        self.data.editor = self.config.external.editor.clone();
        self.data.diff_tool = self.config.external.diff.clone();
        self.data.terminal = self.config.external.terminal.clone();
        self.data.sync_scan_depth();
        if let Some(err) = self.config_error.take() {
            ui.toast(format!("config.toml: {err}"))
                .danger()
                .persistent();
        }
        if let Some(err) = self.data.workspaces_error.clone() {
            ui.toast(err).danger().persistent();
        }
        if let Some(alert) = self.data.task_alert.take() {
            ui.toast(alert).danger();
            self.state.open_tasks();
        }
        if let Some(alert) = self.data.compare_alert.take() {
            ui.toast(alert);
        }
        if let Some(preview) = self.data.blame_preview.take() {
            ui.toast(preview).persistent();
        }
        let focused = ui.window_focused();
        if focused && !self.window_was_focused {
            let current = self.state.focused_repo();
            self.data.refresh_focused(current.as_deref());
        }
        self.window_was_focused = focused;
        let interval = self.config.refresh.interval_seconds;
        if interval > 0
            && self
                .data
                .last_refresh
                .is_some_and(|at| at.elapsed().is_ok_and(|age| age.as_secs() >= interval))
        {
            self.data.refresh_all();
        }
        if interval > 0 {
            ui.request_repaint_after(Duration::from_secs(interval.clamp(5, 300)));
        }
        for notice in std::mem::take(&mut self.data.notices) {
            let text = notice.text(lang);
            if notice.error() {
                ui.toast(text).danger().persistent();
            } else {
                ui.toast(text).success();
            }
        }
    }
}

impl App for ElkApp {
    fn update(&mut self, app: &mut AppControl<'_>) {
        // The macOS menu can only be replaced after NSApplication has launched.
        if !self.menu_installed {
            menu::install(app.waker());
            self.menu_installed = true;
        }
        // The engine needs the waker to bring its events back to this thread.
        if !self.engine_started {
            self.data.start(
                app.waker(),
                self.config.git.scan_concurrency,
                self.config.git.task_concurrency,
                &self.config.git.executable,
                self.config.refresh.watch,
            );
            self.engine_started = true;
        }
        self.data.drain();
        let lang = Lang::from_config(&self.config.ui.language);
        for action in menu::take_pending() {
            match action {
                Action::Settings => {}
                Action::About => self.settings.show_about(),
            }
            app.open_window(Window::named(SETTINGS), settings::options(lang));
        }
        if app.windows().is_empty() {
            app.quit();
        }
    }

    fn close_requested(&mut self, window: Window) -> bool {
        if window == Window::named(SETTINGS) {
            self.settings.cancel_shortcut_edit();
        }
        true
    }

    fn ui(&mut self, ui: &mut Ui<'_>) {
        let lang = Lang::from_config(&self.config.ui.language);
        ui.set_locale(match lang {
            Lang::Zh => Locale::zh_cn(),
            Lang::En => Locale::en(),
        });

        let in_settings = ui.window() == Window::named(SETTINGS);
        let recording = in_settings && self.settings.recording_shortcut();
        if !recording && ui.action(Command::Shortcuts) {
            self.settings.show_shortcuts();
            if !in_settings {
                settings::open(ui, lang);
            }
        }

        if !recording && ui.action(Command::Inspect) {
            self.inspect = !self.inspect;
        }
        ui.inspect_focus(self.inspect);
        ui.profile_frames(self.inspect);

        let before = self.config.ui.clone();
        let previous_theme = ThemeChoice::from_config(&self.config.ui.theme);
        let cycle_theme = !recording && ui.action(Command::CycleTheme);
        if cycle_theme {
            self.config.ui.theme = previous_theme.next().config().to_owned();
        }
        if in_settings && !recording && ui.action(Command::CloseTab) {
            ui.close_window();
        }

        let settings_changed = if in_settings {
            settings::window(ui, &mut self.config, &mut self.settings, &self.store, lang)
        } else {
            if ui.action(Command::Settings) {
                settings::open(ui, lang);
            }
            self.tick(ui, lang);
            let before = self.state.tab_session();
            let backdrop = ui::shell(ui, &mut self.state, &mut self.data, &self.config.ui, lang);
            let after = self.state.tab_session();
            if before != after {
                self.data.persist_tabs(&after);
            }
            self.glass
                .apply(ui, backdrop, self.config.ui.glass_material);
            false
        };

        // The palette, or anything the “外观” settings tune it with, changed.
        let theme = ThemeChoice::from_config(&self.config.ui.theme);
        let appearance_changed = self.config.ui != before || theme != previous_theme;
        if appearance_changed {
            theme.apply(ui, &self.config.ui);
        }
        if cycle_theme || settings_changed || appearance_changed {
            self.save();
            if self.engine_started {
                self.data.reconfigure(
                    self.config.git.scan_concurrency,
                    self.config.git.task_concurrency,
                    &self.config.git.executable,
                    self.config.refresh.watch,
                );
            }
        }
        if self.inspect {
            inspector(ui, lang);
        }
    }
}

/// The development readout: the latest frame, split by phase, and the last
/// focus move. The focused widget's outline is drawn by CPUI itself.
fn inspector(ui: &mut Ui<'_>, lang: Lang) {
    let timing = ui.frame_times().last().copied();
    let focus = ui.focus_history().last().copied();
    let t = ui.theme();
    let (_, height) = ui.window_size();
    let y = (height - 27.0 * t.text_scale - 56.0).max(8.0);
    ui.overlay(Place::At(8.0, y))
        .p(8.0)
        .gap(2.0)
        .rounded(t.radius)
        .bg(t.surface)
        .border(1.0, t.border)
        .children(|ui| {
            let line = match timing {
                Some(time) => {
                    let ms = |phase: std::time::Duration| phase.as_secs_f64() * 1000.0;
                    lang.text(
                        format_args!(
                            "{:.1} ms · 输入 {:.1} · 布局 {:.1} · 绘制 {:.1}",
                            ms(time.total),
                            ms(time.input),
                            ms(time.layout),
                            ms(time.paint)
                        ),
                        format_args!(
                            "{:.1} ms · input {:.1} · layout {:.1} · paint {:.1}",
                            ms(time.total),
                            ms(time.input),
                            ms(time.layout),
                            ms(time.paint)
                        ),
                    )
                }
                None => lang.pick("正在计时…", "Timing…").to_owned(),
            };
            ui.text(line).text_sm().font_medium();
            if let Some(change) = focus {
                let via = match change.via {
                    FocusVia::Tab => "Tab",
                    FocusVia::BackTab => "Shift+Tab",
                    FocusVia::Other => lang.pick("点击或程序", "Click or app"),
                };
                ui.text(lang.text(
                    format_args!("焦点 {:?} · {via}", change.id),
                    format_args!("Focus {:?} · {via}", change.id),
                ))
                .text_sm()
                .mono()
                .muted();
            }
        });
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use cpui::{Context, Key, Offscreen, Shortcut};

    use super::*;
    use crate::shortcuts;

    #[test]
    fn cycling_theme_in_settings_applies_and_persists_the_next_palette() {
        let dir = tempfile::tempdir().unwrap();
        let store = ConfigStore::new(dir.path());
        let mut config = AppConfig::default();
        config.ui.theme = "dark".to_owned();
        let mut app = ElkApp::new(store, config);
        let settings = Window::named(SETTINGS);
        let mut ctx = Context::new(crate::theme::dark());
        ctx.set_windows(settings, &[Window::MAIN, settings]);
        ctx.set_keymap(shortcuts::keymap(&Default::default()));
        let mut target = Offscreen::new(780.0, 560.0, 1.0).unwrap();

        ctx.input
            .push_shortcut(Shortcut::parse("mod-shift-t").unwrap());
        ctx.frame(&mut target, &mut app);

        let (_, ocean) = ThemeChoice::Ocean.themes();
        assert_eq!(ctx.theme().background, ocean.background);
        assert_eq!(app.store.load_config().unwrap().ui.theme, "ocean");
    }

    #[test]
    fn theme_cards_keep_arrow_key_navigation_after_focus_crosses_frames() {
        let dir = tempfile::tempdir().unwrap();
        let store = ConfigStore::new(dir.path());
        let mut config = AppConfig::default();
        config.ui.theme = "light".to_owned();
        let mut app = ElkApp::new(store, config);
        let settings = Window::named(SETTINGS);
        let mut ctx = Context::new(crate::theme::light());
        ctx.set_windows(settings, &[Window::MAIN, settings]);
        let mut target = Offscreen::new(600.0, 420.0, 1.0).unwrap();

        ctx.frame(&mut target, &mut app);
        // Search, seven settings links, and on non-macOS the three window controls,
        // precede the single tab stop for the theme picker.
        let steps = if cfg!(target_os = "macos") { 9 } else { 12 };
        for _ in 0..steps {
            ctx.input.push_key(Key::Tab);
            ctx.frame(&mut target, &mut app);
        }
        ctx.input.push_key(Key::Right);
        ctx.frame(&mut target, &mut app);

        assert_eq!(app.store.load_config().unwrap().ui.theme, "dark");
    }

    #[test]
    fn inspect_shortcut_toggles_the_inspector() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = ElkApp::new(ConfigStore::new(dir.path()), AppConfig::default());
        let mut ctx = Context::new(crate::theme::light());
        ctx.set_keymap(shortcuts::keymap(&Default::default()));
        let mut target = Offscreen::new(1180.0, 760.0, 1.0).unwrap();

        ctx.frame(&mut target, &mut app);
        assert!(!app.inspect);
        ctx.input
            .push_shortcut(Shortcut::parse("mod-shift-i").unwrap());
        ctx.frame(&mut target, &mut app);
        assert!(app.inspect);
        ctx.input
            .push_shortcut(Shortcut::parse("mod-shift-i").unwrap());
        ctx.frame(&mut target, &mut app);
        assert!(!app.inspect);
    }

    #[test]
    fn settings_shortcut_opens_the_settings_window() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = ElkApp::new(ConfigStore::new(dir.path()), AppConfig::default());
        let mut ctx = Context::new(crate::theme::light());
        ctx.set_keymap(shortcuts::keymap(&Default::default()));
        let mut target = Offscreen::new(1180.0, 760.0, 1.0).unwrap();
        let settings = Window::named(SETTINGS);

        ctx.frame(&mut target, &mut app);
        ctx.input.push_shortcut(Shortcut::command('f'));
        ctx.frame(&mut target, &mut app);
        ctx.input.push_shortcut(Shortcut::command(','));
        assert_eq!(ctx.frame(&mut target, &mut app).open_windows[0].0, settings);
    }

    #[test]
    fn search_shortcut_reopens_the_dashboard_and_focuses_search() {
        let dir = tempfile::tempdir().unwrap();
        let store = ConfigStore::new(dir.path());
        let mut app = ElkApp::new(store, AppConfig::default());
        let mut ctx = Context::new(crate::theme::light());
        ctx.set_keymap(shortcuts::keymap(&Default::default()));
        let mut target = Offscreen::new(1180.0, 760.0, 1.0).unwrap();

        ctx.input.push_shortcut(Shortcut::parse("mod-w").unwrap());
        assert!(!ctx.frame(&mut target, &mut app).close_window);
        ctx.input.push_shortcut(Shortcut::parse("mod-f").unwrap());

        assert!(ctx.frame(&mut target, &mut app).ime);
    }

    #[test]
    fn collapsing_the_sidebar_keeps_keyboard_focus_in_the_dashboard_search() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = ElkApp::new(ConfigStore::new(dir.path()), AppConfig::default());
        let mut ctx = Context::new(crate::theme::light());
        ctx.set_keymap(shortcuts::keymap(&Default::default()));
        let mut target = Offscreen::new(820.0, 620.0, 1.0).unwrap();
        let start = Instant::now();

        ctx.input.time = Some(start);
        ctx.input.push_shortcut(Shortcut::command('f'));
        assert!(ctx.frame(&mut target, &mut app).ime);
        ctx.input.push_shortcut(Shortcut::command('b'));
        for frame in 1..=14 {
            ctx.input.time = Some(start + Duration::from_millis(frame * 16));
            assert!(ctx.frame(&mut target, &mut app).ime);
        }
    }

    #[test]
    fn recording_blocks_conflicting_commands_then_saves_the_new_binding() {
        let dir = tempfile::tempdir().unwrap();
        let store = ConfigStore::new(dir.path());
        let mut app = ElkApp::new(store, AppConfig::default());
        let mut theme = crate::theme::light();
        theme.motion = 0.0;
        let mut ctx = Context::new(theme);
        let settings = Window::named(SETTINGS);
        ctx.set_windows(settings, &[Window::MAIN, settings]);
        ctx.set_keymap(shortcuts::keymap(&Default::default()));
        let mut target = Offscreen::new(780.0, 560.0, 1.0).unwrap();

        ctx.input.push_shortcut(Shortcut::command('k'));
        ctx.frame(&mut target, &mut app);
        // Step past search, seven settings links, and window controls to the first edit button.
        let steps = if cfg!(target_os = "macos") { 9 } else { 12 };
        for _ in 0..steps {
            ctx.input.push_key(Key::Tab);
            ctx.frame(&mut target, &mut app);
        }
        ctx.input.push_key(Key::Enter);
        ctx.frame(&mut target, &mut app);
        assert!(app.settings.recording_shortcut());

        ctx.input.push_shortcut(Shortcut::command('w'));
        assert!(!ctx.frame(&mut target, &mut app).close_window);
        assert!(app.settings.recording_shortcut());
        assert!(app.store.load_config().unwrap().shortcuts.is_empty());

        let replacement = Shortcut::command(',').shift();
        ctx.input.push_shortcut(replacement);
        ctx.frame(&mut target, &mut app);
        assert!(!app.settings.recording_shortcut());
        assert_eq!(
            ctx.keymap().keys(Command::Settings).next(),
            Some(replacement)
        );
        let saved = app.store.load_config().unwrap();
        assert_eq!(
            shortcuts::keymap(&saved.shortcuts)
                .keys(Command::Settings)
                .next(),
            Some(replacement)
        );

        ctx.set_windows(Window::MAIN, &[Window::MAIN]);
        ctx.input.push_shortcut(Shortcut::command(','));
        assert!(ctx.frame(&mut target, &mut app).open_windows.is_empty());
        ctx.input.push_shortcut(replacement);
        assert_eq!(ctx.frame(&mut target, &mut app).open_windows[0].0, settings);
    }
}
