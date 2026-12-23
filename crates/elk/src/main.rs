//! Elk binary: CPUI desktop entry.

mod app;
mod data;
mod glass;
mod i18n;
mod logging;
mod menu;
mod shortcuts;
mod theme;
mod ui;

use anyhow::Result;
use app::ElkApp;
use theme::ThemeChoice;

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--version" || a == "-V") {
        println!("elk {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }

    let store = elk_core::config::ConfigStore::default_store()?;
    logging::init(&store.logs_dir())?;
    let config = match store.load_config() {
        Ok(config) => config,
        Err(err) => {
            tracing::warn!("failed to load config: {err}");
            Default::default()
        }
    };
    tracing::info!(
        "elk {} starting; data dir {}",
        env!("CARGO_PKG_VERSION"),
        store.dir.display()
    );

    let theme = ThemeChoice::from_config(&config.ui.theme);
    let (light, dark) = theme::resolve(theme, &config.ui);
    let options = ui::chrome::options("Elk")
        .size(1180, 760)
        .transparent(cfg!(target_os = "macos"))
        .appearance(theme.appearance())
        .themes(light, dark)
        .keymap(shortcuts::keymap(&config.shortcuts));

    cpui::run(options, ElkApp::new(store, config))?;
    Ok(())
}
