//! config.toml / workspaces.toml loading and persistence, plus path expansion.
//!
//! All user data lives in one directory (default `~/.config/elk`, override with
//! `ELK_HOME`): config.toml, workspaces.toml, state.json, cache/, logs/.

use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{CacheError, ConfigError};
use crate::model::Workspace;

/// Root directory for all Elk user data.
pub fn elk_home() -> Result<PathBuf, ConfigError> {
    if let Some(home) = std::env::var_os("ELK_HOME")
        && !home.is_empty()
    {
        let path = PathBuf::from(home);
        return match path.strip_prefix("~") {
            Ok(relative) => Ok(user_home()?.join(relative)),
            Err(_) => Ok(path),
        };
    }
    Ok(user_home()?.join(".config").join("elk"))
}

fn user_home() -> Result<PathBuf, ConfigError> {
    // On Windows this resolves the user profile even when a shell sets HOME.
    std::env::home_dir()
        .filter(|home| home.is_absolute())
        .ok_or(ConfigError::HomeUnavailable)
}

/// Expand a leading `~` to the user home directory; leave the rest untouched.
pub fn expand_path(p: &str) -> PathBuf {
    let path = Path::new(p);
    if let Ok(relative) = path.strip_prefix("~")
        && let Ok(home) = user_home()
    {
        return home.join(relative);
    }
    path.to_path_buf()
}

/// Normalized path used for dedup: expands `~`, resolves symlinks when
/// possible, and yields a stable absolute path.
pub fn normalize_path(p: &Path) -> PathBuf {
    let expanded = expand_path(&p.to_string_lossy());
    expanded.canonicalize().unwrap_or(expanded)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UiConfig {
    /// auto | zh-CN | en
    pub language: String,
    /// system | light | dark | ocean | lavender | paper | ink | dusk
    pub theme: String,
    /// auto | forest | gold | lake | violet | rose | teal | copper | custom
    pub accent: String,
    /// The accent color as `#RRGGBB`, used while `accent` is "custom".
    pub accent_color: String,
    /// Interface text and control scale; 1.0 follows the system's size.
    pub font_scale: f64,
    /// Corner radius of buttons, inputs and cards in pixels.
    pub corner_radius: f64,
    /// compact | default | spacious
    pub density: String,
    /// Turn the interface's animations off.
    pub reduce_motion: bool,
    /// Allow the main window to show the desktop through its gaps and translucent panes on macOS.
    pub window_transparency: bool,
    /// Opacity of the sidebar tint, from 0.0 (clear) to 1.0 (opaque).
    pub glass_opacity: f64,
    /// macOS backdrop material underneath the sidebar tint.
    pub glass_material: GlassMaterial,
    /// Opacity of the bottom status bar, from 0.0 (clear) to 1.0 (opaque).
    pub status_bar_opacity: f64,
    /// Gap between blocks (cards, panels) in logical pixels.
    pub block_gap: f64,
    /// Gap around the floating panes and between them, in logical pixels.
    pub pane_gap: f64,
}

impl Default for UiConfig {
    fn default() -> Self {
        UiConfig {
            language: "auto".to_string(),
            theme: "system".to_string(),
            accent: "auto".to_string(),
            accent_color: "#1F5F4A".to_string(),
            font_scale: 1.0,
            corner_radius: 9.0,
            density: "default".to_string(),
            reduce_motion: false,
            window_transparency: true,
            glass_opacity: 0.8,
            glass_material: GlassMaterial::default(),
            status_bar_opacity: 1.0,
            block_gap: 8.0,
            pane_gap: 4.0,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum GlassMaterial {
    Off,
    Sidebar,
    #[default]
    #[serde(other)]
    UnderWindowBackground,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GitConfig {
    /// Empty = auto-detect (ELK_GIT env, PATH, common locations).
    pub executable: String,
    pub scan_concurrency: usize,
    pub task_concurrency: usize,
}

impl Default for GitConfig {
    fn default() -> Self {
        GitConfig {
            executable: String::new(),
            scan_concurrency: 6,
            task_concurrency: 3,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RefreshConfig {
    pub interval_seconds: u64,
    pub watch: bool,
}

impl Default for RefreshConfig {
    fn default() -> Self {
        RefreshConfig {
            interval_seconds: 300,
            watch: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
#[derive(Default)]
pub struct ExternalConfig {
    /// Command template for "open in editor"; empty = not configured.
    pub editor: String,
    /// Command template for "open in terminal"; empty = not configured.
    pub terminal: String,
    /// External diff tool command (e.g. "delta", "difft"); empty = builtin.
    pub diff: String,
}

/// config.toml
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct AppConfig {
    pub ui: UiConfig,
    pub git: GitConfig,
    pub refresh: RefreshConfig,
    pub external: ExternalConfig,
    /// User overrides keyed by action name. Missing entries use the app defaults.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub shortcuts: BTreeMap<String, String>,
}

/// UI layout state persisted to `state.json` (docs/plan/02 数据目录:
/// 窗口尺寸、打开的标签、上次选择).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UiState {
    pub window_width: f64,
    pub window_height: f64,
    /// Repository tabs open at shutdown.
    pub open_tabs: Vec<PathBuf>,
    /// Active tab; None = dashboard.
    pub active_tab: Option<PathBuf>,
    pub dashboard_open: bool,
    /// Last selected repos on the dashboard.
    pub selection: Vec<PathBuf>,
    /// Repositories pinned to the top of the dashboard.
    pub pinned_repos: Vec<PathBuf>,
    pub task_panel_open: bool,
    /// "bottom" | "right" (docs/plan/04 任务面板可拖到右侧).
    pub task_panel_dock: String,
    /// Per-repository commit message drafts, keyed by repository path.
    #[serde(default)]
    pub commit_drafts: BTreeMap<String, CommitDraft>,
    /// Closed tabs, most recently closed last, for reopen.
    #[serde(default)]
    pub closed_tabs: Vec<PathBuf>,
    /// Scan depth used when discovering repositories under a folder.
    #[serde(default = "default_scan_depth")]
    pub scan_depth: usize,
    /// Tab rail order: `"dashboard"` or a repository path.
    #[serde(default)]
    pub tab_order: Vec<String>,
    /// Hide repository directory trees in the sidebar.
    #[serde(default)]
    pub hide_repo_dirs: bool,
}

fn default_scan_depth() -> usize {
    3
}

/// Unsent commit message for one repository.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct CommitDraft {
    pub title: String,
    pub body: String,
    pub amend: bool,
}

impl Default for UiState {
    fn default() -> Self {
        UiState {
            window_width: 1200.0,
            window_height: 800.0,
            open_tabs: Vec::new(),
            active_tab: None,
            dashboard_open: true,
            selection: Vec::new(),
            pinned_repos: Vec::new(),
            task_panel_open: true,
            task_panel_dock: "bottom".to_string(),
            commit_drafts: BTreeMap::new(),
            closed_tabs: Vec::new(),
            scan_depth: 3,
            tab_order: Vec::new(),
            hide_repo_dirs: false,
        }
    }
}
/// workspaces.toml
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct WorkspacesFile {
    #[serde(rename = "workspace")]
    pub workspaces: Vec<Workspace>,
}

#[derive(Clone)]
pub struct ConfigStore {
    pub dir: PathBuf,
}

impl ConfigStore {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        ConfigStore { dir: dir.into() }
    }

    /// Store rooted at the default / ELK_HOME location.
    pub fn default_store() -> Result<Self, ConfigError> {
        Ok(ConfigStore::new(elk_home()?))
    }

    pub fn config_path(&self) -> PathBuf {
        self.dir.join("config.toml")
    }

    pub fn workspaces_path(&self) -> PathBuf {
        self.dir.join("workspaces.toml")
    }

    pub fn workspaces_backup_path(&self) -> PathBuf {
        self.dir.join("workspaces.toml.bak")
    }

    pub fn cache_dir(&self) -> PathBuf {
        self.dir.join("cache")
    }

    pub fn logs_dir(&self) -> PathBuf {
        self.dir.join("logs")
    }

    pub fn ui_state_path(&self) -> PathBuf {
        self.dir.join("state.json")
    }

    /// Load state.json; missing / corrupt file yields defaults.
    pub fn load_ui_state(&self) -> UiState {
        match std::fs::read(self.ui_state_path()) {
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_default(),
            Err(_) => UiState::default(),
        }
    }

    pub fn save_ui_state(&self, state: &UiState) -> Result<(), CacheError> {
        write_atomic(&self.ui_state_path(), &serde_json::to_vec_pretty(state)?)?;
        Ok(())
    }

    /// Load config.toml; a missing file yields defaults.
    pub fn load_config(&self) -> Result<AppConfig, ConfigError> {
        load_toml(&self.config_path())
    }

    pub fn save_config(&self, config: &AppConfig) -> Result<(), ConfigError> {
        self.load_config()?;
        save_toml(&self.config_path(), config)
    }

    /// Load workspaces.toml; a missing file yields an empty list.
    pub fn load_workspaces(&self) -> Result<WorkspacesFile, ConfigError> {
        load_toml(&self.workspaces_path())
    }

    pub fn save_workspaces(&self, file: &WorkspacesFile) -> Result<(), ConfigError> {
        let path = self.workspaces_path();
        match fs::read_to_string(&path) {
            Ok(previous) => {
                parse_toml::<WorkspacesFile>(&path, &previous)?;
                let backup = self.workspaces_backup_path();
                write_atomic(&backup, previous.as_bytes()).map_err(|source| {
                    ConfigError::Write {
                        path: backup,
                        source,
                    }
                })?;
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(source) => return Err(ConfigError::Read { path, source }),
        }
        save_toml(&path, file)
    }

    /// Read an existing workspace file for import or recovery.
    pub fn read_workspaces_file(path: &Path) -> Result<WorkspacesFile, ConfigError> {
        let text = fs::read_to_string(path).map_err(|source| ConfigError::Read {
            path: path.to_path_buf(),
            source,
        })?;
        parse_toml(path, &text)
    }

    /// Restore `workspaces.toml` from the last successful backup.
    pub fn restore_workspaces_backup(&self) -> Result<WorkspacesFile, ConfigError> {
        let backup = self.workspaces_backup_path();
        let file = Self::read_workspaces_file(&backup)?;
        save_toml(&self.workspaces_path(), &file)?;
        Ok(file)
    }
}

fn load_toml<T: serde::de::DeserializeOwned + Default>(path: &Path) -> Result<T, ConfigError> {
    match std::fs::read_to_string(path) {
        Ok(text) => parse_toml(path, &text),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(T::default()),
        Err(source) => Err(ConfigError::Read {
            path: path.to_path_buf(),
            source,
        }),
    }
}

fn parse_toml<T: serde::de::DeserializeOwned>(path: &Path, text: &str) -> Result<T, ConfigError> {
    toml::from_str(text).map_err(|source| ConfigError::Parse {
        path: path.to_path_buf(),
        source,
    })
}

fn save_toml<T: serde::Serialize>(path: &Path, value: &T) -> Result<(), ConfigError> {
    let text = toml::to_string_pretty(value)?;
    write_atomic(path, text.as_bytes()).map_err(|source| ConfigError::Write {
        path: path.to_path_buf(),
        source,
    })
}

pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    // Keep dotfile symlinks intact when replacing a config file.
    let target = match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_symlink() => fs::canonicalize(path)?,
        Ok(_) => path.to_path_buf(),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => path.to_path_buf(),
        Err(err) => return Err(err),
    };
    let parent = target
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::create_dir_all(parent)?;
    let mut temporary = tempfile::NamedTempFile::new_in(parent)?;
    if let Ok(metadata) = fs::metadata(&target) {
        temporary
            .as_file()
            .set_permissions(metadata.permissions())?;
    }
    temporary.write_all(bytes)?;
    temporary.persist(&target).map_err(|err| err.error)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_workspace_backup_does_not_replace_existing_config() {
        let directory = tempfile::tempdir().unwrap();
        let store = ConfigStore::new(directory.path());
        let original = "[[workspace]]\nname = 'personal'\nrepos = []\n";
        fs::write(store.workspaces_path(), original).unwrap();

        assert!(store.restore_workspaces_backup().is_err());
        assert_eq!(
            fs::read_to_string(store.workspaces_path()).unwrap(),
            original
        );
    }

    #[test]
    fn invalid_config_is_preserved_when_settings_are_saved() {
        let directory = tempfile::tempdir().unwrap();
        let store = ConfigStore::new(directory.path());
        let original = "[ui\n";
        fs::write(store.config_path(), original).unwrap();

        assert!(store.save_config(&AppConfig::default()).is_err());
        assert_eq!(fs::read_to_string(store.config_path()).unwrap(), original);
    }

    #[test]
    fn expand_tilde() {
        let home = user_home().unwrap();
        assert_eq!(expand_path("~"), home);
        assert_eq!(expand_path("~/a/b"), home.join("a/b"));
        assert_eq!(expand_path("/abs/path"), PathBuf::from("/abs/path"));
    }

    #[test]
    fn roundtrip_config() {
        let tmp = tempfile::tempdir().unwrap();
        let store = ConfigStore::new(tmp.path());
        let mut config = AppConfig::default();
        config.ui.theme = "dark".to_string();
        config.ui.accent = "custom".to_string();
        config.ui.accent_color = "#2A6BC0".to_string();
        config.ui.font_scale = 1.15;
        config.ui.corner_radius = 4.0;
        config.ui.density = "compact".to_string();
        config.ui.reduce_motion = true;
        config.ui.window_transparency = false;
        config.ui.glass_opacity = 0.65;
        config.ui.glass_material = GlassMaterial::Sidebar;
        config.ui.status_bar_opacity = 0.55;
        config.ui.block_gap = 14.0;
        config.git.scan_concurrency = 4;
        config
            .shortcuts
            .insert("search".into(), "mod-shift-f".into());
        store.save_config(&config).unwrap();
        let loaded = store.load_config().unwrap();
        assert_eq!(loaded, config);
    }

    #[test]
    fn missing_files_yield_defaults() {
        let tmp = tempfile::tempdir().unwrap();
        let store = ConfigStore::new(tmp.path());
        assert_eq!(store.load_config().unwrap(), AppConfig::default());
        assert!(store.load_workspaces().unwrap().workspaces.is_empty());
    }

    #[test]
    fn config_without_shortcuts_preserves_existing_preferences() {
        let tmp = tempfile::tempdir().unwrap();
        let store = ConfigStore::new(tmp.path());
        fs::write(store.config_path(), "[ui]\ntheme = 'ocean'\n").unwrap();

        let loaded = store.load_config().unwrap();
        assert_eq!(loaded.ui.theme, "ocean");
        assert!(loaded.ui.window_transparency);
        assert!(loaded.shortcuts.is_empty());
    }

    #[test]
    fn old_sidebar_transparency_keeps_its_value_and_gets_the_default_material() {
        let config: AppConfig = toml::from_str("[ui]\nglass_opacity = 0.42\n").unwrap();
        assert_eq!(config.ui.glass_opacity, 0.42);
        assert_eq!(config.ui.status_bar_opacity, 1.0);
        assert_eq!(
            config.ui.glass_material,
            GlassMaterial::UnderWindowBackground
        );
    }

    #[cfg(unix)]
    #[test]
    fn saving_config_updates_the_target_of_a_dotfile_symlink() {
        let tmp = tempfile::tempdir().unwrap();
        let store = ConfigStore::new(tmp.path());
        let dotfile = tmp.path().join("dotfile.toml");
        fs::write(&dotfile, "[ui]\ntheme = 'ocean'\n").unwrap();
        std::os::unix::fs::symlink(&dotfile, store.config_path()).unwrap();

        store.save_config(&AppConfig::default()).unwrap();

        assert!(
            fs::symlink_metadata(store.config_path())
                .unwrap()
                .is_symlink()
        );
        assert_eq!(
            load_toml::<AppConfig>(&dotfile).unwrap(),
            AppConfig::default()
        );
    }

    #[test]
    fn roundtrip_ui_state() {
        let tmp = tempfile::tempdir().unwrap();
        let store = ConfigStore::new(tmp.path());
        let state = UiState {
            window_width: 1440.0,
            window_height: 900.0,
            open_tabs: vec![PathBuf::from("/repos/a"), PathBuf::from("/repos/b")],
            active_tab: Some(PathBuf::from("/repos/a")),
            dashboard_open: false,
            selection: vec![PathBuf::from("/repos/b")],
            pinned_repos: vec![PathBuf::from("/repos/a")],
            task_panel_open: false,
            task_panel_dock: "right".to_string(),
            commit_drafts: BTreeMap::new(),
            closed_tabs: Vec::new(),
            scan_depth: 3,
            tab_order: Vec::new(),
            hide_repo_dirs: false,
        };
        store.save_ui_state(&state).unwrap();
        assert_eq!(store.load_ui_state(), state);
        // state.json lives at the documented location.
        assert!(store.dir.join("state.json").exists());
    }

    #[test]
    fn missing_ui_state_yields_defaults() {
        let tmp = tempfile::tempdir().unwrap();
        let store = ConfigStore::new(tmp.path());
        assert_eq!(store.load_ui_state(), UiState::default());
        std::fs::write(store.ui_state_path(), b"not json").unwrap();
        assert_eq!(store.load_ui_state(), UiState::default());
    }

    #[test]
    fn roundtrip_workspaces() {
        let tmp = tempfile::tempdir().unwrap();
        let store = ConfigStore::new(tmp.path());
        let file = WorkspacesFile {
            workspaces: vec![Workspace {
                name: "personal".to_string(),
                repos: vec![PathBuf::from("/tmp/a"), PathBuf::from("/tmp/b")],
                icon: "home".to_string(),
                color: "#2563eb".to_string(),
            }],
        };
        store.save_workspaces(&file).unwrap();
        let loaded = store.load_workspaces().unwrap();
        assert_eq!(loaded, file);
        // Hand-editable format as required by docs/plan/02.
        let text = std::fs::read_to_string(store.workspaces_path()).unwrap();
        assert!(text.contains("name = \"personal\""));
    }
}
