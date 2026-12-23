//! Renders the Elk shell off-screen into PNG files, so the interface can be
//! checked without opening a window: `cargo run -p elk --bin elk-shot -- <dir>`.
//!
//! Each scene is drawn into a transparent target and composited over a soft
//! backdrop, the way the real window sits on the frosted glass. `--gap`,
//! `--pane-gap` and `--radius` preview the block spacing, pane spacing and
//! corner radius settings. `--opaque` previews the solid window background.

#[allow(
    dead_code,
    reason = "the sample dataset fills only what the shell reads"
)]
#[path = "../data.rs"]
mod data;
#[allow(dead_code, reason = "the shell renders in one language here")]
#[path = "../i18n.rs"]
mod i18n;
#[allow(dead_code, reason = "the screenshot binary uses the default bindings")]
#[path = "../shortcuts.rs"]
mod shortcuts;
#[allow(dead_code, reason = "theme selection is handled by the desktop binary")]
#[path = "../theme.rs"]
mod theme;
#[allow(dead_code, reason = "the shell builds pages this binary does not open")]
#[path = "../ui/mod.rs"]
mod ui;

use std::fs;
use std::path::{Path, PathBuf};

use cpui::{App, Color, Context, Offscreen, Ui};
use elk_core::config::{AppConfig, ConfigStore, UiConfig};

use data::Data;
use i18n::Lang;
use ui::settings::{self, SettingsState};
use ui::{SamplePage, ShellState, shell};

/// One page of the shell or of the settings window, in one appearance.
struct Scene {
    name: &'static str,
    dark: bool,
    settings: bool,
    state: ShellState,
}

struct Shot {
    state: ShellState,
    data: Data,
    settings: Option<SettingsState>,
    config: AppConfig,
    store: ConfigStore,
}

impl App for Shot {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        if let Some(state) = &mut self.settings {
            settings::window(ui, &mut self.config, state, &self.store, Lang::Zh);
        } else {
            shell(
                ui,
                &mut self.state,
                &mut self.data,
                &self.config.ui,
                Lang::Zh,
            );
        }
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut dir = PathBuf::from("docs/screenshots");
    let mut size = (1280.0_f32, 820.0_f32);
    let mut scale = 2.0_f32;
    let mut block_gap = 8.0_f64;
    let mut corner_radius = 9.0_f64;
    let mut pane_gap = 4.0_f64;
    let mut window_transparency = true;
    let mut only: Option<String> = None;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--size" => {
                let value = args.next().ok_or("--size needs WxH")?;
                let (w, h) = value.split_once('x').ok_or("--size needs WxH")?;
                size = (w.parse()?, h.parse()?);
            }
            "--scale" => scale = args.next().ok_or("--scale needs a number")?.parse()?,
            "--gap" => block_gap = args.next().ok_or("--gap needs a number")?.parse()?,
            "--radius" => corner_radius = args.next().ok_or("--radius needs a number")?.parse()?,
            "--pane-gap" => pane_gap = args.next().ok_or("--pane-gap needs a number")?.parse()?,
            "--opaque" => window_transparency = false,
            "--only" => only = Some(args.next().ok_or("--only needs a scene name")?),
            other => dir = PathBuf::from(other),
        }
    }
    fs::create_dir_all(&dir)?;

    let scenes = [
        Scene {
            name: "dashboard-dark",
            dark: true,
            settings: false,
            state: ShellState::sample(),
        },
        Scene {
            name: "dashboard-light",
            dark: false,
            settings: false,
            state: ShellState::sample(),
        },
        Scene {
            name: "tasks-dark",
            dark: true,
            settings: false,
            state: ShellState::sample().tasks_open(true),
        },
        Scene {
            name: "repo-dark",
            dark: true,
            settings: false,
            state: ShellState::sample_repo(2),
        },
        Scene {
            name: "repo-light",
            dark: false,
            settings: false,
            state: ShellState::sample_repo(2),
        },
        Scene {
            name: "repo-history-dark",
            dark: true,
            settings: false,
            state: ShellState::sample_repo_on(2, SamplePage::History),
        },
        Scene {
            name: "repo-history-diff-dark",
            dark: true,
            settings: false,
            state: ShellState::sample_repo_on(2, SamplePage::HistoryDiff),
        },
        Scene {
            name: "repo-branches-dark",
            dark: true,
            settings: false,
            state: ShellState::sample_repo_on(2, SamplePage::BranchPanel),
        },
        Scene {
            name: "settings-dark",
            dark: true,
            settings: true,
            state: ShellState::sample(),
        },
        Scene {
            name: "settings-light",
            dark: false,
            settings: true,
            state: ShellState::sample(),
        },
    ];

    for scene in scenes {
        if only.as_deref().is_some_and(|name| name != scene.name) {
            continue;
        }
        let mut target = Offscreen::new_transparent(size.0, size.1, scale)?;
        let ui = UiConfig {
            block_gap,
            corner_radius,
            pane_gap,
            window_transparency,
            ..UiConfig::default()
        };
        // The palette as the settings tune it, so the panes round as configured.
        let (light, dark) = theme::resolve(theme::ThemeChoice::Light, &ui);
        let mut still = if scene.dark { dark } else { light };
        still.motion = 0.0;
        let mut ctx = Context::new(still);
        ctx.set_keymap(shortcuts::keymap(&Default::default()));
        let mut app = Shot {
            state: scene.state,
            data: Data::sample(),
            settings: scene.settings.then(SettingsState::default),
            config: AppConfig {
                ui,
                ..AppConfig::default()
            },
            store: ConfigStore::new(&dir),
        };
        ctx.frame(&mut target, &mut app);
        let snapshot = target.snapshot();
        let pixels = composite(snapshot, scene.dark);
        let path = dir.join(format!("{}.png", scene.name));
        write_png(&path, snapshot.width, snapshot.height, &pixels)?;
        println!("{}", path.display());
    }
    Ok(())
}

/// Blends the premultiplied frame over a soft backdrop standing in for the
/// desktop behind the frosted glass.
fn composite(snapshot: &cpui::Snapshot, dark: bool) -> Vec<u8> {
    let (width, height) = (snapshot.width as usize, snapshot.height as usize);
    let mut out = Vec::with_capacity(width * height * 3);
    for y in 0..height {
        let v = y as f32 / height as f32;
        for x in 0..width {
            let u = x as f32 / width as f32;
            let pixel = snapshot.pixels[y * width + x];
            let alpha = (pixel >> 24) as f32 / 255.0;
            let (r, g, b) = backdrop(u, v, dark);
            let over = |channel: u32, back: f32| {
                let premultiplied = channel as f32 / 255.0;
                (premultiplied + back * (1.0 - alpha)).clamp(0.0, 1.0)
            };
            out.push((over((pixel >> 16) & 0xff, r) * 255.0 + 0.5) as u8);
            out.push((over((pixel >> 8) & 0xff, g) * 255.0 + 0.5) as u8);
            out.push((over(pixel & 0xff, b) * 255.0 + 0.5) as u8);
        }
    }
    out
}

/// A blurred desktop: two wide colour washes over a neutral base.
fn backdrop(u: f32, v: f32, dark: bool) -> (f32, f32, f32) {
    let base = if dark {
        Color::hex(0x1b2530)
    } else {
        Color::hex(0xcfd8e2)
    };
    let warm = if dark {
        Color::hex(0x4a3a2a)
    } else {
        Color::hex(0xe9d2b0)
    };
    let cool = if dark {
        Color::hex(0x1f3b34)
    } else {
        Color::hex(0xa9c9bd)
    };
    let near = |cx: f32, cy: f32, reach: f32| {
        let (dx, dy) = (u - cx, v - cy);
        (1.0 - (dx * dx + dy * dy) / (reach * reach)).clamp(0.0, 1.0)
    };
    let a = near(0.18, 0.2, 0.9);
    let b = near(0.85, 0.75, 0.95);
    let c = base.mix(warm, a * 0.85).mix(cool, b * 0.85);
    (c.r, c.g, c.b)
}

/// Writes 8-bit RGB pixels as a PNG with stored (uncompressed) deflate blocks.
fn write_png(path: &Path, width: u32, height: u32, rgb: &[u8]) -> std::io::Result<()> {
    let mut raw = Vec::with_capacity((width as usize * 3 + 1) * height as usize);
    for row in rgb.chunks(width as usize * 3) {
        raw.push(0); // Filter: none.
        raw.extend_from_slice(row);
    }

    let mut png = Vec::new();
    png.extend_from_slice(&[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]);
    let mut header = Vec::new();
    header.extend_from_slice(&width.to_be_bytes());
    header.extend_from_slice(&height.to_be_bytes());
    header.extend_from_slice(&[8, 2, 0, 0, 0]); // 8-bit RGB.
    chunk(&mut png, b"IHDR", &header);
    chunk(&mut png, b"IDAT", &zlib_stored(&raw));
    chunk(&mut png, b"IEND", &[]);
    fs::write(path, png)
}

fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let mut crc = Vec::with_capacity(4 + data.len());
    crc.extend_from_slice(kind);
    crc.extend_from_slice(data);
    out.extend_from_slice(&crc32(&crc).to_be_bytes());
}

fn zlib_stored(data: &[u8]) -> Vec<u8> {
    let mut out = vec![0x78, 0x01];
    let mut blocks = data.chunks(0xffff).peekable();
    if blocks.peek().is_none() {
        out.extend_from_slice(&[0x01, 0x00, 0x00, 0xff, 0xff]);
    }
    while let Some(block) = blocks.next() {
        let last = blocks.peek().is_none();
        let len = block.len() as u16;
        out.push(u8::from(last));
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(&(!len).to_le_bytes());
        out.extend_from_slice(block);
    }
    out.extend_from_slice(&adler32(data).to_be_bytes());
    out
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xffff_ffff_u32;
    for &byte in data {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xedb8_8320 & mask);
        }
    }
    !crc
}

fn adler32(data: &[u8]) -> u32 {
    let (mut a, mut b) = (1_u32, 0_u32);
    for &byte in data {
        a = (a + u32::from(byte)) % 65521;
        b = (b + a) % 65521;
    }
    (b << 16) | a
}
