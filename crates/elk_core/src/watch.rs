//! Filesystem watching with per-repo debounce (docs/plan/03 "文件监听").
//!
//! Watches every repository root recursively; `.git` internals like
//! `objects/` are noise (refs are what matter) and are filtered out. Events
//! are debounced 300ms per repository root before a refresh is requested.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};

/// Debounce window per docs/plan/03.
pub const DEBOUNCE: Duration = Duration::from_millis(300);

pub struct RepoWatcher {
    _watcher: RecommendedWatcher,
    stop: Arc<AtomicBool>,
}

impl RepoWatcher {
    /// Watch all `roots` recursively; debounced repo roots are sent to `tx`.
    /// Roots that fail to watch are skipped (permissions, inotify limits).
    pub fn new(
        roots: &[PathBuf],
        debounce: Duration,
        tx: mpsc::Sender<PathBuf>,
    ) -> notify::Result<Self> {
        let (raw_tx, raw_rx) = mpsc::channel::<PathBuf>();
        let mut watcher =
            notify::recommended_watcher(move |result: Result<notify::Event, notify::Error>| {
                if let Ok(event) = result {
                    if is_noise(&event) {
                        return;
                    }
                    for path in event.paths {
                        let _ = raw_tx.send(path);
                    }
                }
            })?;

        for root in roots {
            if watcher.watch(root, RecursiveMode::Recursive).is_err() {
                tracing::warn!(root = %root.display(), "watch failed; relying on focus/interval refresh");
            }
        }

        let stop = Arc::new(AtomicBool::new(false));
        let stop_flag = stop.clone();
        let watched: Vec<PathBuf> = roots.to_vec();
        std::thread::Builder::new()
            .name("elk-watch-debounce".to_string())
            .spawn(move || debounce_loop(raw_rx, tx, watched, debounce, stop_flag))
            .expect("spawn debounce thread");

        Ok(RepoWatcher {
            _watcher: watcher,
            stop,
        })
    }
}

impl Drop for RepoWatcher {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

fn debounce_loop(
    raw_rx: mpsc::Receiver<PathBuf>,
    tx: mpsc::Sender<PathBuf>,
    roots: Vec<PathBuf>,
    debounce: Duration,
    stop: Arc<AtomicBool>,
) {
    // root -> (last event time, scheduled emit)
    let mut dirty: HashMap<PathBuf, Instant> = HashMap::new();
    loop {
        if stop.load(Ordering::SeqCst) {
            return;
        }
        match raw_rx.recv_timeout(Duration::from_millis(50)) {
            Ok(path) => {
                if let Some(root) = root_for(&roots, &path) {
                    dirty.insert(root, Instant::now());
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                // Watcher dropped: flush remaining and exit.
                for root in dirty.keys() {
                    if tx.send(root.clone()).is_err() {
                        return;
                    }
                }
                return;
            }
        }
        let now = Instant::now();
        let ready: Vec<PathBuf> = dirty
            .iter()
            .filter(|(_, at)| now.duration_since(**at) >= debounce)
            .map(|(root, _)| root.clone())
            .collect();
        for root in ready {
            dirty.remove(&root);
            if tx.send(root).is_err() {
                return;
            }
        }
    }
}

/// Longest watched root that contains `path`.
fn root_for(roots: &[PathBuf], path: &Path) -> Option<PathBuf> {
    roots
        .iter()
        .filter(|root| path.starts_with(root))
        .max_by_key(|root| root.components().count())
        .cloned()
}

/// Filter event kinds and paths that never mean "user-visible change".
fn is_noise(event: &notify::Event) -> bool {
    match event.kind {
        EventKind::Access(_) | EventKind::Any | EventKind::Other => return true,
        _ => {}
    }
    event.paths.iter().all(|p| {
        let text = p.to_string_lossy();
        text.contains("/objects/")
            || text.contains("\\objects\\")
            || text.ends_with(".git/index.lock")
            || text.ends_with("COMMIT_EDITMSG")
    })
}
