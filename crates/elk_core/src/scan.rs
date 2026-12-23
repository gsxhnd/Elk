//! Scan scheduling: bounded worker pool, single-flight per repository,
//! light/full levels and priority for visible repos (docs/plan/02/03).
//!
//! Repeated requests for a repository that is queued or running merge into one
//! run (level upgraded to the maximum requested); a request arriving mid-scan
//! triggers exactly one follow-up scan afterwards.

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, mpsc::Sender};

use crate::model::{RepoSnapshot, RepoStatus};
use crate::read;

/// Scan depth (docs/plan/03 "两级扫描").
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ScanLevel {
    /// Dashboard snapshot: counts only, no rename detection.
    Light,
    /// Dashboard snapshot plus full file lists with renames and conflicts.
    Full,
}

/// Result of one scan, delivered to the UI thread via a channel.
#[derive(Debug)]
pub enum ScanEvent {
    Snapshot {
        path: PathBuf,
        result: Result<RepoSnapshot, String>,
    },
    Status {
        path: PathBuf,
        result: Result<RepoStatus, String>,
    },
}

#[derive(Debug, Clone)]
struct Job {
    path: PathBuf,
    level: ScanLevel,
}

struct QueueState {
    normal: VecDeque<Job>,
    priority: VecDeque<Job>,
    /// Queued or requested-but-not-started scans (single-flight merge target).
    pending: HashMap<PathBuf, ScanLevel>,
    /// Running scans; `Some(level)` means "re-scan once with this level after".
    running: HashMap<PathBuf, Option<ScanLevel>>,
    concurrency: usize,
    workers: usize,
}

struct Shared {
    state: Mutex<QueueState>,
    cond: Condvar,
    tx: Sender<ScanEvent>,
    shutdown: AtomicBool,
}

/// Handle used by the UI to request scans; cheap to clone.
#[derive(Clone)]
pub struct Scanner {
    shared: Arc<Shared>,
}

impl Scanner {
    /// Spawn `concurrency` workers (docs/plan/02: default `clamp(CPU/2, 2, 8)`).
    pub fn new(concurrency: usize, tx: Sender<ScanEvent>) -> Self {
        let shared = Arc::new(Shared {
            state: Mutex::new(QueueState {
                normal: VecDeque::new(),
                priority: VecDeque::new(),
                pending: HashMap::new(),
                running: HashMap::new(),
                concurrency: 0,
                workers: 0,
            }),
            cond: Condvar::new(),
            tx,
            shutdown: AtomicBool::new(false),
        });
        let scanner = Scanner { shared };
        scanner.set_concurrency(concurrency);
        scanner
    }

    pub fn set_concurrency(&self, concurrency: usize) {
        let mut state = self.shared.state.lock().unwrap();
        state.concurrency = concurrency.clamp(1, 64);
        while state.workers < state.concurrency {
            let shared = self.shared.clone();
            std::thread::Builder::new()
                .name(format!("elk-scan-{}", state.workers))
                .spawn(move || worker_loop(shared))
                .expect("spawn scan worker");
            state.workers += 1;
        }
        self.shared.cond.notify_all();
    }

    /// Sensible default pool size for this machine.
    pub fn default_concurrency() -> usize {
        let cpus = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4);
        (cpus / 2).clamp(2, 8)
    }

    /// Request a scan. `priority` puts the job in the fast lane (visible /
    /// selected repos). Duplicate requests merge; a request during a running
    /// scan queues exactly one follow-up scan.
    pub fn request(&self, path: PathBuf, level: ScanLevel, priority: bool) {
        let mut state = self.shared.state.lock().unwrap();
        if self.shared.shutdown.load(Ordering::SeqCst) {
            return;
        }
        if let Some(rerun) = state.running.get_mut(&path) {
            let merged = merge_level(rerun.unwrap_or(ScanLevel::Light), level);
            *rerun = Some(merged);
            return;
        }
        if let Some(existing) = state.pending.get_mut(&path) {
            *existing = merge_level(*existing, level);
            if priority
                && let Some(at) = state.normal.iter().position(|job| job.path == path)
                && let Some(job) = state.normal.remove(at)
            {
                state.priority.push_back(job);
            }
            return;
        }
        state.pending.insert(path.clone(), level);
        let job = Job { path, level };
        if priority {
            state.priority.push_back(job);
        } else {
            state.normal.push_back(job);
        }
        self.shared.cond.notify_one();
    }

    /// Stop all workers after their current scan.
    pub fn shutdown(&self) {
        self.shared.shutdown.store(true, Ordering::SeqCst);
        self.shared.cond.notify_all();
    }
}

fn merge_level(a: ScanLevel, b: ScanLevel) -> ScanLevel {
    a.max(b)
}

fn worker_loop(shared: Arc<Shared>) {
    loop {
        let job = {
            let mut state = shared.state.lock().unwrap();
            loop {
                if shared.shutdown.load(Ordering::SeqCst) {
                    return;
                }
                let job = if state.running.len() < state.concurrency {
                    state
                        .priority
                        .pop_front()
                        .or_else(|| state.normal.pop_front())
                } else {
                    None
                };
                match job {
                    Some(mut job) => {
                        job.level = state.pending.remove(&job.path).unwrap_or(job.level);
                        state.running.insert(job.path.clone(), None);
                        break job;
                    }
                    None => {
                        state = shared
                            .cond
                            .wait(state)
                            .unwrap_or_else(|poisoned| poisoned.into_inner());
                    }
                }
            }
        };

        let snapshot = ScanEvent::Snapshot {
            path: job.path.clone(),
            result: read::light_snapshot(&job.path).map_err(|e| e.to_string()),
        };
        if shared.tx.send(snapshot).is_err() {
            return;
        }
        if job.level == ScanLevel::Full {
            let status = ScanEvent::Status {
                path: job.path.clone(),
                result: read::full_status(&job.path).map_err(|e| e.to_string()),
            };
            if shared.tx.send(status).is_err() {
                return;
            }
        }
        tracing::debug!(path = %job.path.display(), level = ?job.level, "scan worker done");

        let mut state = shared.state.lock().unwrap();
        let rerun = state.running.remove(&job.path).flatten();
        if let Some(level) = rerun
            && !shared.shutdown.load(Ordering::SeqCst)
        {
            let merged = state
                .pending
                .get(&job.path)
                .copied()
                .map(|existing| merge_level(existing, level))
                .unwrap_or(level);
            state.pending.insert(job.path.clone(), merged);
            state.normal.push_back(Job {
                path: job.path.clone(),
                level: merged,
            });
        }
        shared.cond.notify_all();
    }
}

impl Drop for Scanner {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::Duration;

    #[test]
    fn full_scan_delivers_both_the_summary_and_the_file_status() {
        let directory = tempfile::tempdir().unwrap();
        git2::Repository::init(directory.path()).unwrap();
        let (tx, rx) = mpsc::channel();
        let scanner = Scanner::new(1, tx);
        scanner.request(directory.path().to_path_buf(), ScanLevel::Full, true);

        let wait = Duration::from_secs(5);
        assert!(matches!(
            rx.recv_timeout(wait),
            Ok(ScanEvent::Snapshot { result: Ok(_), .. })
        ));
        assert!(matches!(
            rx.recv_timeout(wait),
            Ok(ScanEvent::Status { result: Ok(_), .. })
        ));
    }

    #[test]
    fn upgrading_a_queued_light_scan_still_delivers_the_file_status() {
        let directory = tempfile::tempdir().unwrap();
        git2::Repository::init(directory.path()).unwrap();
        let (tx, rx) = mpsc::channel();
        let scanner = Scanner::new(1, tx);
        scanner.request(directory.path().to_path_buf(), ScanLevel::Light, false);
        scanner.request(directory.path().to_path_buf(), ScanLevel::Full, true);

        let wait = Duration::from_secs(5);
        assert!(matches!(
            rx.recv_timeout(wait),
            Ok(ScanEvent::Snapshot { result: Ok(_), .. })
        ));
        let next = rx.recv_timeout(wait);
        let status = if matches!(next, Ok(ScanEvent::Snapshot { .. })) {
            rx.recv_timeout(wait)
        } else {
            next
        };
        assert!(matches!(
            status,
            Ok(ScanEvent::Status { result: Ok(_), .. })
        ));
    }
}
