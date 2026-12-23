//! The settings window: every preference of the application in one place, so
//! that the main window holds nothing but the repositories.

use cpui::{Appearance, IconName, Options, Scrollbar, Theme, Ui, Window};
use elk_core::config::{AppConfig, ConfigStore, GlassMaterial};

use super::chrome;
use super::parts::{chip, matches_query, panel, settings_heading, settings_row, wordmark};
use super::shortcut_settings::{self, Editor};
use crate::i18n::Lang;
use crate::theme::{self, ThemeChoice};

const SIDEBAR: f32 = 216.0;

/// The pages of the settings window.
#[derive(Clone, Copy, PartialEq, Default)]
pub enum Section {
    #[default]
    Appearance,
    Language,
    Git,
    Refresh,
    External,
    Shortcuts,
    About,
}

impl Section {
    fn title(self, lang: Lang) -> &'static str {
        match self {
            Self::Appearance => lang.pick("外观", "Appearance"),
            Self::Language => lang.pick("语言", "Language"),
            Self::Git => "Git",
            Self::Refresh => lang.pick("刷新", "Refresh"),
            Self::External => lang.pick("外部工具", "External tools"),
            Self::Shortcuts => lang.pick("快捷键", "Shortcuts"),
            Self::About => lang.pick("关于", "About"),
        }
    }
}

/// What the settings window keeps between frames.
#[derive(Default)]
pub struct SettingsState {
    section: Section,
    query: String,
    // CPUI groups radio buttons by the bound value's address across frames.
    theme_choice: ThemeChoice,
    editing_shortcut: Option<Editor>,
}

impl SettingsState {
    pub fn show_shortcuts(&mut self) {
        self.section = Section::Shortcuts;
        self.query.clear();
    }

    pub fn show_about(&mut self) {
        self.section = Section::About;
        self.query.clear();
    }

    pub fn recording_shortcut(&self) -> bool {
        self.editing_shortcut.is_some()
    }

    pub fn cancel_shortcut_edit(&mut self) {
        self.editing_shortcut = None;
    }
}

/// The settings window's options, shared by the UI and system menu actions.
pub fn options(lang: Lang) -> Options {
    chrome::options(lang.pick("设置", "Settings"))
        .size(880.0, 640.0)
        .min_size(600.0, 420.0)
}

/// Opens the settings window, or raises it when it is already open.
pub fn open(ui: &mut Ui<'_>, lang: Lang) {
    ui.open_window(Window::named(super::SETTINGS), options(lang));
}

/// Builds the settings window; returns whether a setting changed.
pub fn window(
    ui: &mut Ui<'_>,
    config: &mut AppConfig,
    state: &mut SettingsState,
    store: &ConfigStore,
    lang: Lang,
) -> bool {
    let t = ui.theme();
    let insets = ui.title_bar_insets();
    let bar = insets.height.max(36.0);
    let recording = state.recording_shortcut();
    let mut changed = false;
    ui.column().fill().bg(t.background).children(|ui| {
        ui.row().fill().min_h(0.0).children(|ui| {
            ui.column()
                .w(SIDEBAR)
                .h_fill()
                .bg(theme::chrome(&t))
                .children(|ui| {
                    ui.row()
                        .w_fill()
                        .h(bar)
                        .min_h(bar)
                        .pl(insets.left.max(12.0))
                        .drag_window()
                        .children(|_| {});
                    ui.column()
                        .w_fill()
                        .px(10.0)
                        .pb(12.0)
                        .gap(2.0)
                        .children(|ui| {
                            ui.text_input(&mut state.query)
                                .placeholder(lang.pick("搜索设置", "Search settings"))
                                .icon(IconName::Search)
                                .clearable()
                                .small();
                            nav(ui, state, lang);
                        });
                });
            ui.column().fill().min_w(0.0).children(|ui| {
                let searching = !state.query.trim().is_empty();
                let crumb = if searching {
                    lang.pick("搜索", "Search")
                } else {
                    state.section.title(lang)
                };
                ui.row()
                    .w_fill()
                    .h(bar)
                    .min_h(bar)
                    .pl(28.0)
                    .pr(12.0)
                    .gap(6.0)
                    .items_center()
                    .drag_window()
                    .children(|ui| {
                        ui.text(lang.pick("设置", "Settings")).text_sm().muted();
                        ui.text(">").text_sm().muted();
                        ui.text(crumb).text_sm().font_medium();
                        ui.spacer();
                        chrome::controls(ui, lang);
                    });
                let query = state.query.clone();
                changed = ui
                    .scroll()
                    .fill()
                    .px(28.0)
                    .pb(20.0)
                    .gap(2.0)
                    .scrollbar(Scrollbar::Auto)
                    .children(|ui| page(ui, config, state, store, lang, &query, searching));
            });
        });
    });
    shortcut_settings::recorder(
        ui,
        &mut state.editing_shortcut,
        recording,
        config,
        store,
        lang,
    );
    changed
}

fn nav(ui: &mut Ui<'_>, state: &mut SettingsState, lang: Lang) {
    let items = [
        (Section::Appearance, IconName::Palette),
        (Section::Language, IconName::Globe),
        (Section::Git, IconName::GitBranch),
        (Section::Refresh, IconName::Refresh),
        (Section::External, IconName::Terminal),
        (Section::Shortcuts, IconName::Keyboard),
        (Section::About, IconName::Info),
    ];
    let t = ui.theme();
    let wash = theme::selected_fill(&t);
    for (section, icon) in items {
        let selected = state.section == section;
        // The link fills itself from `muted`: the accent wash in full on the
        // current page and in half under the pointer. The row behind deepens
        // the wash under the pointer, so that hovering and the current page
        // both stand out from the rest of the list.
        let link = Theme {
            muted: wash,
            foreground: if selected {
                theme::on_selected(&t)
            } else {
                t.foreground
            },
            ..t
        };
        let (clicked, row) = ui
            .row()
            .w_fill()
            .rounded(t.radius)
            .hover(|style| style.bg(wash.alpha(0.35)))
            .active(|style| style.bg(wash.alpha(0.5)))
            .focus_within(|style| style.bg(wash.alpha(0.35)))
            .children_with_response(|ui| {
                ui.with_theme(link, |ui| {
                    ui.sidebar_item(&mut state.section, section, section.title(lang))
                        .icon(icon)
                        .clicked()
                })
            });
        if clicked || row.clicked() {
            state.section = section;
            state.query.clear();
        }
    }
}

fn page(
    ui: &mut Ui<'_>,
    config: &mut AppConfig,
    state: &mut SettingsState,
    store: &ConfigStore,
    lang: Lang,
    query: &str,
    searching: bool,
) -> bool {
    let mut changed = false;
    let mut drawn = false;
    if searching || state.section == Section::Appearance {
        let (shown, dirty) = appearance(ui, config, &mut state.theme_choice, lang, query);
        drawn |= shown;
        changed |= dirty;
    }
    if searching || state.section == Section::Language {
        let (shown, dirty) = language(ui, config, lang, query);
        drawn |= shown;
        changed |= dirty;
    }
    if searching || state.section == Section::Git {
        let (shown, dirty) = git(ui, config, store, lang, query);
        drawn |= shown;
        changed |= dirty;
    }
    if searching || state.section == Section::Refresh {
        let (shown, dirty) = refresh(ui, config, lang, query);
        drawn |= shown;
        changed |= dirty;
    }
    if searching || state.section == Section::External {
        let (shown, dirty) = external(ui, config, lang, query);
        drawn |= shown;
        changed |= dirty;
    }
    if searching || state.section == Section::Shortcuts {
        drawn |= shortcut_settings::list(ui, &mut state.editing_shortcut, lang, query);
    }
    if searching || state.section == Section::About {
        let (shown, dirty) = about(ui, config, store, lang, query);
        drawn |= shown;
        changed |= dirty;
    }
    if searching && !drawn {
        ui.row().w_fill().pt(28.0).children(|ui| {
            ui.text(lang.pick("没有匹配的设置", "No matching settings"))
                .muted();
        });
    }
    changed
}

/// What Elk is, and which build is running.
fn about(
    ui: &mut Ui<'_>,
    config: &mut AppConfig,
    store: &ConfigStore,
    lang: Lang,
    query: &str,
) -> (bool, bool) {
    let words = [
        "关于",
        "About",
        "版本",
        "Version",
        "Elk",
        "软件",
        "Software",
        "介绍",
        "Introduction",
        "构建",
        "Build",
        "许可",
        "License",
    ];
    if !matches_query(query, &words) {
        return (false, false);
    }

    settings_heading(ui, lang.pick("关于", "About"));
    let mut changed = false;
    let t = ui.theme();
    ui.container(panel(&t))
        .w_fill()
        .p(18.0)
        .gap(8.0)
        .children(|ui| {
            wordmark(
                ui,
                lang.pick("多仓库 Git 工作台", "A multi-repository Git workbench"),
            );
            ui.text(lang.pick(
                "Elk 把分散在多个仓库里的工作收进同一个窗口：总览、提交历史、改动和任务一目了然。",
                "Elk brings work scattered across many repositories into one window: overview, history, changes and tasks at a glance.",
            ))
            .text_sm()
            .muted();
            ui.row().gap(8.0).children(|ui| {
                if ui
                    .button(lang.pick("打开配置目录", "Open config folder"))
                    .small()
                    .clicked()
                {
                    let _ = crate::data::open_folder(store.dir.as_path());
                }
                if ui
                    .button(lang.pick("打开配置文件", "Open config file"))
                    .small()
                    .clicked()
                {
                    let path = store.config_path();
                    if !path.exists() {
                        let _ = std::fs::write(&path, "");
                    }
                    let _ = crate::data::open_path(&path);
                }
                if ui
                    .button(lang.pick("打开日志目录", "Open logs folder"))
                    .small()
                    .clicked()
                {
                    let _ = crate::data::open_folder(&store.logs_dir());
                }
                if ui
                    .button(lang.pick("恢复默认设置", "Restore default settings"))
                    .small()
                    .clicked()
                {
                    ui.open_dialog("reset-settings");
                }
            });
            if ui
                .alert_dialog(
                    "reset-settings",
                    lang.pick("恢复默认设置？", "Restore default settings?"),
                )
                .confirm(lang.pick("恢复", "Restore"))
                .confirmed()
            {
                *config = AppConfig::default();
                changed = true;
            }
        });

    settings_heading(ui, lang.pick("构建信息", "Build"));
    settings_row(
        ui,
        lang.pick("版本", "Version"),
        lang.pick(
            "当前运行的 Elk 版本。",
            "The version of Elk currently running.",
        ),
        |ui| chip(ui, env!("CARGO_PKG_VERSION"), t.accent),
    );
    settings_row(
        ui,
        lang.pick("界面", "Interface"),
        lang.pick(
            "使用 CPUI 构建的桌面界面。",
            "A desktop interface built with CPUI.",
        ),
        |ui| chip(ui, "CPUI 0.4.0", t.accent),
    );
    settings_row(
        ui,
        lang.pick("许可", "License"),
        lang.pick(
            "开源软件，遵循 MIT 许可。",
            "Open source under the MIT license.",
        ),
        |ui| chip(ui, "MIT", t.accent),
    );
    (true, changed)
}

fn appearance(
    ui: &mut Ui<'_>,
    config: &mut AppConfig,
    choice: &mut ThemeChoice,
    lang: Lang,
    query: &str,
) -> (bool, bool) {
    let query = if matches_query(query, &["外观", "Appearance"]) {
        ""
    } else {
        query
    };
    let mut shown = false;
    let mut changed = false;
    for (group_shown, group_changed) in [
        appearance_colors(ui, config, choice, lang, query),
        appearance_window(ui, config, lang, query),
        appearance_layout(ui, config, lang, query),
        appearance_motion(ui, config, lang, query),
    ] {
        shown |= group_shown;
        changed |= group_changed;
    }
    (shown, changed)
}

fn appearance_colors(
    ui: &mut Ui<'_>,
    config: &mut AppConfig,
    choice: &mut ThemeChoice,
    lang: Lang,
    query: &str,
) -> (bool, bool) {
    let all = matches_query(query, &["主题与颜色", "Theme and colors"]);
    let show_theme = all
        || matches_query(query, &["主题", "Color theme"])
        || ThemeChoice::ALL
            .into_iter()
            .any(|option| matches_query(query, &[option.label(Lang::Zh), option.label(Lang::En)]));
    let show_accent = all
        || matches_query(
            query,
            &[
                "强调色",
                "Accent color",
                "主题色",
                "高亮色",
                "自定义颜色",
                "Custom color",
            ],
        );
    if !show_theme && !show_accent {
        return (false, false);
    }

    settings_heading(ui, lang.pick("主题与颜色", "Theme and colors"));
    let mut changed = false;
    if show_theme {
        let previous = ThemeChoice::from_config(&config.ui.theme);
        *choice = previous;
        let columns = if ui.available_width() >= 480.0 { 4 } else { 3 };
        let t = ui.theme();
        ui.column()
            .w_fill()
            .gap(8.0)
            .pt(6.0)
            .pb(8.0)
            .children(|ui| {
                ui.text(lang.pick("主题", "Color theme")).font_medium();
                ui.text(lang.pick("选择界面配色。", "Choose a palette for the interface."))
                    .text_sm()
                    .muted();
                ui.grid_cols(columns).w_fill().gap(6.0).children(|ui| {
                    for option in ThemeChoice::ALL {
                        let selected = *choice == option;
                        let border = if selected { t.accent } else { t.border };
                        let (radio, hit) = ui
                            .column()
                            .w_fill()
                            .min_w(0.0)
                            .p(5.0)
                            .gap(4.0)
                            .rounded(t.radius)
                            .bg(if selected {
                                theme::tint(&t, t.accent)
                            } else {
                                t.surface
                            })
                            .border(1.0, border)
                            .hover(|style| style.border(1.0, t.accent))
                            .children_with_response(|ui| {
                                let (light, dark) = theme::resolve(option, &config.ui);
                                ui.row()
                                    .w_fill()
                                    .h(38.0)
                                    .gap(2.0)
                                    .rounded_sm()
                                    .overflow_hidden()
                                    .children(|ui| {
                                        if option == ThemeChoice::System {
                                            palette_preview(ui, &light);
                                            palette_preview(ui, &dark);
                                        } else if option.appearance() == Appearance::Dark {
                                            palette_preview(ui, &dark);
                                        } else {
                                            palette_preview(ui, &light);
                                        }
                                    });
                                ui.radio(choice, option, option.label(lang)).response()
                            });
                        if hit.clicked() {
                            *choice = option;
                            ui.focus(&radio);
                        }
                    }
                });
            });
        ui.separator();
        changed = *choice != previous;
        if changed {
            config.ui.theme = choice.config().to_owned();
        }
    }
    if show_accent {
        settings_row(
            ui,
            lang.pick("强调色", "Accent color"),
            lang.pick(
                "按钮、选中与高亮使用的颜色。",
                "The color of buttons, selection and highlights.",
            ),
            |ui| {
                let mut accent = theme::Accent::from_config(&config.ui.accent);
                let options: Vec<(theme::Accent, &str)> = theme::Accent::ALL
                    .into_iter()
                    .map(|option| (option, option.label(lang)))
                    .collect();
                if ui.select(&mut accent, &options).w(148.0).changed() {
                    config.ui.accent = accent.config().to_owned();
                    changed = true;
                }
            },
        );
        settings_row(
            ui,
            lang.pick("自定义颜色", "Custom color"),
            lang.pick(
                "自定义的强调色：挑一个预设，或输入十六进制色值。",
                "The custom accent: pick a preset or type a hex code.",
            ),
            |ui| {
                let mut color =
                    theme::parse_hex(&config.ui.accent_color).unwrap_or(theme::hex(theme::FOREST));
                let presets = [
                    theme::hex(theme::FOREST),
                    theme::hex(theme::GOLD),
                    theme::hex(0x2A6BC0),
                    theme::hex(0x75469A),
                    theme::hex(0xC2415A),
                    theme::hex(0x0F766E),
                    theme::hex(0xB45F2C),
                ];
                if ui.color_picker(&mut color).presets(&presets).changed() {
                    config.ui.accent_color = theme::hex_string(color);
                    config.ui.accent = theme::Accent::Custom.config().to_owned();
                    changed = true;
                }
            },
        );
    }
    (true, changed)
}

fn appearance_window(
    ui: &mut Ui<'_>,
    config: &mut AppConfig,
    lang: Lang,
    query: &str,
) -> (bool, bool) {
    let all = matches_query(query, &["窗口与透明度", "Window and transparency"]);
    let show_transparency = all
        || matches_query(
            query,
            &[
                "窗口透明效果",
                "Window transparency",
                "不透明",
                "Opaque",
                "缝隙",
                "Gap",
            ],
        );
    let show_tint = all
        || matches_query(
            query,
            &[
                "侧栏底色不透明度",
                "Sidebar tint opacity",
                "毛玻璃透明度",
                "Frosted glass",
            ],
        );
    let mac = cfg!(target_os = "macos");
    let show_blur = mac
        && (all
            || matches_query(
                query,
                &[
                    "侧栏背景模糊",
                    "Sidebar backdrop blur",
                    "毛玻璃",
                    "Frosted glass",
                ],
            ));
    let show_status_opacity = all
        || matches_query(
            query,
            &[
                "底部状态栏不透明度",
                "底部透明度",
                "Status bar opacity",
                "Footer opacity",
            ],
        );
    if !show_transparency && !show_tint && !show_blur && !show_status_opacity {
        return (false, false);
    }

    settings_heading(ui, lang.pick("窗口与透明度", "Window and transparency"));
    let mut changed = false;
    let opaque_platform = lang.pick(
        "当前平台使用不透明的窗口背景。",
        "This platform uses an opaque window background.",
    );
    if show_transparency {
        let label = lang.pick("窗口透明效果", "Window transparency");
        settings_row(
            ui,
            label,
            if mac {
                lang.pick(
                    "关闭后，面板与缝隙使用实色背景。",
                    "Turn off for solid panes and gaps.",
                )
            } else {
                opaque_platform
            },
            |ui| {
                let mut transparent = mac && config.ui.window_transparency;
                if ui
                    .switch(&mut transparent, "")
                    .aria_label(label)
                    .disabled(!mac)
                    .changed()
                {
                    config.ui.window_transparency = transparent;
                    changed = true;
                }
            },
        );
    }
    let transparent = mac && config.ui.window_transparency;
    if show_blur {
        settings_row(
            ui,
            lang.pick("侧栏背景模糊", "Sidebar backdrop blur"),
            lang.pick(
                "选择 macOS 系统材质，模糊程度由系统控制。",
                "Choose a macOS material. The system controls its blur radius.",
            ),
            |ui| {
                let options = [
                    (GlassMaterial::Off, lang.pick("关闭", "Off")),
                    (
                        GlassMaterial::Sidebar,
                        lang.pick("系统侧边栏", "System sidebar"),
                    ),
                    (
                        GlassMaterial::UnderWindowBackground,
                        lang.pick("窗口底层（默认）", "Under window (default)"),
                    ),
                ];
                changed |= ui
                    .select(&mut config.ui.glass_material, &options)
                    .w(172.0)
                    .disabled(!transparent)
                    .changed();
            },
        );
    }
    if show_tint {
        settings_row(
            ui,
            lang.pick("侧栏底色不透明度", "Sidebar tint opacity"),
            if mac {
                lang.pick(
                    "0% 不加底色，100% 完全遮住背后的模糊。",
                    "0% shows only the backdrop; 100% gives an opaque tint.",
                )
            } else {
                opaque_platform
            },
            |ui| changed |= opacity_slider(ui, &mut config.ui.glass_opacity, transparent),
        );
    }
    if show_status_opacity {
        settings_row(
            ui,
            lang.pick("状态栏不透明度", "Status bar opacity"),
            if mac {
                lang.pick(
                    "只调整底部背景。0% 透明，100% 不透明。",
                    "Changes only the status bar background. 0% clear, 100% opaque.",
                )
            } else {
                opaque_platform
            },
            |ui| changed |= opacity_slider(ui, &mut config.ui.status_bar_opacity, transparent),
        );
    }
    (true, changed)
}

fn appearance_layout(
    ui: &mut Ui<'_>,
    config: &mut AppConfig,
    lang: Lang,
    query: &str,
) -> (bool, bool) {
    let all = matches_query(query, &["布局与排版", "Layout and text"]);
    let show_font = all || matches_query(query, &["字体大小", "Text size", "字体", "Font", "字号"]);
    let show_density = all
        || matches_query(
            query,
            &["界面密度", "Density", "紧凑", "Compact", "宽松", "Roomy"],
        );
    let show_radius = all || matches_query(query, &["圆角", "Corner radius", "圆角半径"]);
    let show_pane_gap = all || matches_query(query, &["面板间距", "Pane spacing", "缝隙", "Gap"]);
    let show_gap = all || matches_query(query, &["块间距", "Block spacing"]);
    if !show_font && !show_density && !show_radius && !show_pane_gap && !show_gap {
        return (false, false);
    }

    settings_heading(ui, lang.pick("布局与排版", "Layout and text"));
    let mut changed = false;
    if show_font {
        settings_row(
            ui,
            lang.pick("字体大小", "Text size"),
            lang.pick(
                "80% 到 150%；100% 为系统默认大小。",
                "80% to 150%; 100% is the system size.",
            ),
            |ui| {
                let scale = &mut config.ui.font_scale;
                changed |= ui.slider(scale, 0.8..=1.5).step(0.05).w(148.0).changed();
                ui.text(format_args!("{:.0}%", *scale * 100.0))
                    .text_sm()
                    .mono()
                    .muted()
                    .w(44.0);
            },
        );
    }
    if show_density {
        settings_row(
            ui,
            lang.pick("界面密度", "Density"),
            lang.pick(
                "控件与行的高度，以及它们之间的留白。",
                "The height of controls and rows, and the whitespace around them.",
            ),
            |ui| {
                let mut density = theme::Density::from_config(&config.ui.density);
                let options: Vec<(theme::Density, &str)> = theme::Density::ALL
                    .into_iter()
                    .map(|option| (option, option.label(lang)))
                    .collect();
                if ui.select(&mut density, &options).w(148.0).changed() {
                    config.ui.density = density.config().to_owned();
                    changed = true;
                }
            },
        );
    }
    if show_radius {
        settings_row(
            ui,
            lang.pick("圆角", "Corner radius"),
            lang.pick(
                "按钮、输入框、卡片与窗口面板的圆角大小，0 到 10 像素。",
                "How round buttons, inputs, cards and window panes are, 0 to 10 px.",
            ),
            |ui| {
                let radius = &mut config.ui.corner_radius;
                changed |= ui.slider(radius, 0.0..=10.0).step(1.0).w(148.0).changed();
                ui.text(format_args!("{:.0} px", *radius))
                    .text_sm()
                    .mono()
                    .muted()
                    .w(44.0);
            },
        );
    }
    if show_pane_gap {
        settings_row(
            ui,
            lang.pick("面板间距", "Pane spacing"),
            lang.pick(
                "侧边栏、主内容与底部状态栏之间，以及窗口边缘的留白。",
                "Whitespace between the sidebar, the main column and the status bar, and around the window.",
            ),
            |ui| {
                let gap = &mut config.ui.pane_gap;
                changed |= ui.slider(gap, 0.0..=16.0).step(1.0).w(148.0).changed();
                ui.text(format_args!("{:.0} px", *gap))
                    .text_sm()
                    .mono()
                    .muted()
                    .w(40.0);
            },
        );
    }
    if show_gap {
        settings_row(
            ui,
            lang.pick("块间距", "Block spacing"),
            lang.pick(
                "页面内卡片与区块之间的留白。",
                "Whitespace between cards and blocks within a page.",
            ),
            |ui| {
                let gap = &mut config.ui.block_gap;
                changed |= ui.slider(gap, 0.0..=32.0).step(1.0).w(148.0).changed();
                ui.text(format_args!("{:.0} px", *gap))
                    .text_sm()
                    .mono()
                    .muted()
                    .w(40.0);
            },
        );
    }
    (true, changed)
}

fn appearance_motion(
    ui: &mut Ui<'_>,
    config: &mut AppConfig,
    lang: Lang,
    query: &str,
) -> (bool, bool) {
    if !matches_query(query, &["减少动画", "Reduce motion", "动画", "Motion"]) {
        return (false, false);
    }
    settings_heading(ui, lang.pick("动画", "Motion"));
    let mut changed = false;
    let label = lang.pick("减少动画", "Reduce motion");
    settings_row(
        ui,
        label,
        lang.pick(
            "关闭界面里的过渡动画。",
            "Turns off the transitions of the interface.",
        ),
        |ui| {
            changed |= ui
                .switch(&mut config.ui.reduce_motion, "")
                .aria_label(label)
                .changed();
        },
    );
    (true, changed)
}

fn opacity_slider(ui: &mut Ui<'_>, opacity: &mut f64, enabled: bool) -> bool {
    let changed = ui
        .slider(opacity, 0.0..=1.0)
        .step(0.01)
        .w(148.0)
        .disabled(!enabled)
        .changed();
    ui.text(format_args!("{:.0}%", *opacity * 100.0))
        .text_sm()
        .mono()
        .muted()
        .w(40.0);
    changed
}

fn palette_preview(ui: &mut Ui<'_>, palette: &Theme) {
    ui.row()
        .fill()
        .min_w(0.0)
        .gap(3.0)
        .p(3.0)
        .bg(palette.background)
        .children(|ui| {
            ui.column()
                .w(10.0)
                .h_fill()
                .p(2.0)
                .gap(3.0)
                .rounded(3.0)
                .bg(theme::chrome(palette))
                .children(|ui| {
                    ui.row()
                        .size(5.0, 5.0)
                        .rounded_full()
                        .bg(palette.accent)
                        .children(|_| {});
                });
            ui.column()
                .fill()
                .min_w(0.0)
                .p(3.0)
                .gap(3.0)
                .rounded(4.0)
                .bg(palette.surface)
                .children(|ui| {
                    ui.row()
                        .w_fill()
                        .max_w(32.0)
                        .h(3.0)
                        .rounded_full()
                        .bg(palette.foreground)
                        .children(|_| {});
                    ui.row()
                        .w_fill()
                        .h(4.0)
                        .rounded_full()
                        .bg(theme::tint(palette, palette.accent))
                        .children(|_| {});
                    ui.row()
                        .w_fill()
                        .h(4.0)
                        .rounded_full()
                        .bg(palette.muted)
                        .children(|_| {});
                    ui.row()
                        .w_fill()
                        .max_w(28.0)
                        .h(5.0)
                        .rounded_full()
                        .bg(palette.accent)
                        .children(|_| {});
                });
        });
}

/// The language of the interface.
fn language(ui: &mut Ui<'_>, config: &mut AppConfig, lang: Lang, query: &str) -> (bool, bool) {
    if !matches_query(
        query,
        &[
            "界面语言",
            "Interface language",
            "语言",
            "Language",
            "跟随系统",
            "简体中文",
            "English",
        ],
    ) {
        return (false, false);
    }
    settings_heading(ui, lang.pick("语言", "Language"));
    let mut changed = false;
    settings_row(
        ui,
        lang.pick("界面语言", "Interface language"),
        lang.pick(
            "切换后立即生效；仓库名与提交信息保持原样。",
            "Applies at once; repository names and commits stay as they are.",
        ),
        |ui| {
            let mut choice = LanguageChoice::from_config(&config.ui.language);
            let options = [
                (LanguageChoice::Auto, lang.pick("跟随系统", "System")),
                (LanguageChoice::Zh, "简体中文"),
                (LanguageChoice::En, "English"),
            ];
            if ui.select(&mut choice, &options).w(148.0).changed() {
                config.ui.language = choice.config().to_owned();
                changed = true;
            }
        },
    );
    (true, changed)
}

/// The Git command and how much of it runs at once.
fn git(
    ui: &mut Ui<'_>,
    config: &mut AppConfig,
    store: &ConfigStore,
    lang: Lang,
    query: &str,
) -> (bool, bool) {
    let show_exe = matches_query(query, &["Git 可执行文件", "Git executable", "Git", "git"]);
    let show_scan = matches_query(query, &["扫描并发", "Scan concurrency", "Git"]);
    let show_task = matches_query(query, &["任务并发", "Task concurrency", "Git"]);
    if !show_exe && !show_scan && !show_task {
        return (false, false);
    }
    settings_heading(ui, "Git");
    ui.text(lang.pick(
        "Git 路径、并发和文件监听会立即生效，无需重启。",
        "Git path, concurrency and file watching apply immediately.",
    ))
    .text_sm()
    .muted();
    let mut changed = false;
    if show_exe {
        settings_row(
            ui,
            lang.pick("Git 可执行文件", "Git executable"),
            lang.pick("留空则自动探测。", "Leave empty to detect it."),
            |ui| {
                changed |= ui
                    .text_input(&mut config.git.executable)
                    .placeholder("git")
                    .w(220.0)
                    .changed();
                if ui.button(lang.pick("检测", "Detect")).small().clicked() {
                    match elk_core::cli::GitCli::detect(&config.git.executable) {
                        Ok(cli) => {
                            ui.toast(format!(
                                "{} (git {}.{}.{})",
                                cli.path.display(),
                                cli.version.major,
                                cli.version.minor,
                                cli.version.patch
                            ))
                            .success();
                        }
                        Err(err) => {
                            ui.toast(err.to_string()).danger();
                        }
                    }
                }
            },
        );
        if let Ok(cli) = elk_core::cli::GitCli::detect(&config.git.executable) {
            settings_row(
                ui,
                lang.pick("当前 Git", "Git in use"),
                lang.pick(
                    "实际调用的 Git 路径和版本。",
                    "The Git binary and version Elk will run.",
                ),
                |ui| {
                    ui.text(format!(
                        "{} · {}.{}.{}",
                        cli.path.display(),
                        cli.version.major,
                        cli.version.minor,
                        cli.version.patch
                    ))
                    .text_sm()
                    .muted();
                },
            );
        }
    }
    if show_scan {
        settings_row(
            ui,
            lang.pick("扫描并发", "Scan concurrency"),
            lang.pick("同时扫描的仓库数。", "Repositories scanned at once."),
            |ui| {
                changed |= ui
                    .number_input(&mut config.git.scan_concurrency, 1..=32)
                    .w(96.0)
                    .changed();
            },
        );
    }
    if show_task {
        settings_row(
            ui,
            lang.pick("扫描深度", "Scan depth"),
            lang.pick(
                "扫描目录时向下查找的层数。",
                "How many folder levels a directory scan walks.",
            ),
            |ui| {
                let mut depth = store.load_ui_state().scan_depth.max(1);
                if ui.number_input(&mut depth, 1..=8).w(96.0).changed() {
                    let mut state = store.load_ui_state();
                    state.scan_depth = depth;
                    let _ = store.save_ui_state(&state);
                    changed = true;
                }
            },
        );
        settings_row(
            ui,
            lang.pick("任务并发", "Task concurrency"),
            lang.pick(
                "同时运行的 Fetch / Pull 任务数。",
                "Fetch and pull tasks running at once.",
            ),
            |ui| {
                changed |= ui
                    .number_input(&mut config.git.task_concurrency, 1..=16)
                    .w(96.0)
                    .changed();
            },
        );
    }
    (true, changed)
}

/// How often the repositories are read again.
fn refresh(ui: &mut Ui<'_>, config: &mut AppConfig, lang: Lang, query: &str) -> (bool, bool) {
    let show_interval = matches_query(query, &["刷新间隔", "Refresh interval", "刷新", "Refresh"]);
    let show_watch = matches_query(
        query,
        &["监听文件变化", "Watch for changes", "刷新", "Refresh"],
    );
    if !show_interval && !show_watch {
        return (false, false);
    }
    settings_heading(ui, lang.pick("刷新", "Refresh"));
    let mut changed = false;
    if show_interval {
        settings_row(
            ui,
            lang.pick("刷新间隔", "Refresh interval"),
            lang.pick(
                "秒；0 表示只手动刷新。",
                "Seconds; 0 refreshes only by hand.",
            ),
            |ui| {
                changed |= ui
                    .number_input(&mut config.refresh.interval_seconds, 0..=86_400)
                    .w(96.0)
                    .changed();
            },
        );
    }
    if show_watch {
        let label = lang.pick("监听文件变化", "Watch for changes");
        settings_row(
            ui,
            label,
            lang.pick(
                "工作区有改动时立即刷新。",
                "Refresh as soon as the working tree changes.",
            ),
            |ui| {
                changed |= ui
                    .switch(&mut config.refresh.watch, "")
                    .aria_label(label)
                    .changed();
            },
        );
    }
    (true, changed)
}

/// The programs the repositories open in.
fn external(ui: &mut Ui<'_>, config: &mut AppConfig, lang: Lang, query: &str) -> (bool, bool) {
    let show_editor = matches_query(query, &["编辑器", "Editor", "外部工具", "External tools"]);
    let show_terminal = matches_query(query, &["终端", "Terminal", "外部工具", "External tools"]);
    let show_diff = matches_query(
        query,
        &["差异工具", "Diff tool", "外部工具", "External tools"],
    );
    if !show_editor && !show_terminal && !show_diff {
        return (false, false);
    }
    settings_heading(ui, lang.pick("外部工具", "External tools"));
    let mut changed = false;
    if show_editor {
        settings_row(
            ui,
            lang.pick("编辑器", "Editor"),
            lang.pick(
                "留空则不提供“在编辑器中打开”。",
                "Empty hides “Open in editor”.",
            ),
            |ui| {
                changed |= ui
                    .text_input(&mut config.external.editor)
                    .placeholder("code -g")
                    .w(220.0)
                    .changed();
            },
        );
    }
    if show_terminal {
        settings_row(
            ui,
            lang.pick("终端", "Terminal"),
            lang.pick(
                "留空则不提供“在终端中打开”。",
                "Empty hides “Open in terminal”.",
            ),
            |ui| {
                changed |= ui
                    .text_input(&mut config.external.terminal)
                    .placeholder("open -a Terminal")
                    .w(220.0)
                    .changed();
            },
        );
    }
    if show_diff {
        settings_row(
            ui,
            lang.pick("差异工具", "Diff tool"),
            lang.pick(
                "留空则使用内置的差异视图。",
                "Empty uses the built-in diff.",
            ),
            |ui| {
                changed |= ui
                    .text_input(&mut config.external.diff)
                    .placeholder("delta")
                    .w(220.0)
                    .changed();
            },
        );
    }
    (true, changed)
}

/// What `config.toml` can ask the language to be.
#[derive(Clone, Copy, PartialEq)]
enum LanguageChoice {
    Auto,
    Zh,
    En,
}

impl LanguageChoice {
    fn from_config(value: &str) -> Self {
        match value {
            "zh-CN" | "zh" => LanguageChoice::Zh,
            "en" => LanguageChoice::En,
            _ => LanguageChoice::Auto,
        }
    }

    fn config(self) -> &'static str {
        match self {
            LanguageChoice::Auto => "auto",
            LanguageChoice::Zh => "zh-CN",
            LanguageChoice::En => "en",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_matches_a_setting_in_either_language() {
        assert!(matches_query("毛玻璃", &["毛玻璃透明度", "Frosted glass"]));
        assert!(matches_query("glass", &["毛玻璃透明度", "Frosted glass"]));
        assert!(!matches_query("终端", &["毛玻璃透明度", "Frosted glass"]));
        assert!(matches_query("  ", &["Git"]));
    }

    #[test]
    fn about_page_can_be_shown_and_found_by_search() {
        let mut state = SettingsState::default();
        state.show_about();
        assert!(state.section == Section::About);
        assert!(state.query.is_empty());
        assert_eq!(Section::About.title(Lang::Zh), "关于");
        assert_eq!(Section::About.title(Lang::En), "About");

        let words = ["关于", "About", "版本", "Version", "Elk"];
        assert!(matches_query("版本", &words));
        assert!(matches_query("version", &words));
        assert!(!matches_query("无关", &words));
    }
}
