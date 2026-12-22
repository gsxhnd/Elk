//! git executable detection and the streaming command runner
//! (docs/plan/03-git-engine.md "命令行运行器").
//!
//! Every command is built from an argument array, never a shell string.
//! Cancellation kills the whole process group (Unix) or tree (Windows) so no
//! ssh / credential child processes are left behind.

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};

use crate::error::GitCliError;

/// Parsed `git --version` output.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GitVersion {
    pub major: u32,
    pub minor: u32,
    pub patch: u32,
}

impl GitVersion {
    /// Parse "git version 2.54.0 (Apple Git-157)" style output.
    pub fn parse(text: &str) -> Option<Self> {
        let after = text.trim().strip_prefix("git version")?.trim();
        let numeric: String = after
            .chars()
            .take_while(|c| c.is_ascii_digit() || *c == '.')
            .collect();
        let mut parts = numeric.split('.');
        let major = parts.next()?.parse().ok()?;
        let minor = parts.next().and_then(|p| p.parse().ok()).unwrap_or(0);
        let patch = parts.next().and_then(|p| p.parse().ok()).unwrap_or(0);
        Some(GitVersion {
            major,
            minor,
            patch,
        })
    }

    pub fn at_least(&self, major: u32, minor: u32) -> bool {
        (self.major, self.minor) >= (major, minor)
    }

    /// `git add --pathspec-from-file` needs 2.25+ (docs/plan/03).
    pub fn supports_pathspec_from_file(&self) -> bool {
        self.at_least(2, 25)
    }
}

/// Located git executable plus its version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitCli {
    pub path: PathBuf,
    pub version: GitVersion,
}

impl GitCli {
    /// Detection order (docs/plan/03): `ELK_GIT` env -> configured executable
    /// -> `PATH` -> platform common locations.
    pub fn detect(configured: &str) -> Result<GitCli, GitCliError> {
        let mut candidates: Vec<PathBuf> = Vec::new();
        if let Ok(env) = std::env::var("ELK_GIT")
            && !env.is_empty()
        {
            candidates.push(PathBuf::from(env));
        }
        if !configured.is_empty() {
            candidates.push(PathBuf::from(configured));
        }
        if let Some(path) = which_git() {
            candidates.push(path);
        }
        candidates.extend(common_git_locations());
        for candidate in &candidates {
            if let Some(cli) = Self::probe(candidate) {
                return Ok(cli);
            }
        }
        Err(GitCliError::NotFound)
    }

    fn probe(path: &Path) -> Option<GitCli> {
        let out = Command::new(path)
            .arg("--version")
            .stdin(Stdio::null())
            .output()
            .ok()?;
        if !out.status.success() {
            return None;
        }
        let text = String::from_utf8_lossy(&out.stdout);
        let version = GitVersion::parse(&text)?;
        Some(GitCli {
            path: path.to_path_buf(),
            version,
        })
    }

    /// Run a command to completion, forwarding output lines to `sink`.
    pub fn run(
        &self,
        cmd: &GitCommand,
        cancel: &CancelToken,
        sink: &mut dyn FnMut(OutputLine),
    ) -> Result<CommandResult, GitCliError> {
        if cancel.is_canceled() {
            return Err(GitCliError::Canceled);
        }
        let mut command = Command::new(&self.path);
        command
            .args(&cmd.args)
            .current_dir(&cmd.cwd)
            .stdin(if cmd.stdin_data.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        // docs/plan/03: never block on terminal prompts, stable output locale.
        command.env("LC_ALL", "C");
        command.env("GIT_TERMINAL_PROMPT", "0");
        command.env("GIT_EDITOR", "true");
        if cmd.read_only {
            command.env("GIT_OPTIONAL_LOCKS", "0");
        }
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            // Own process group so cancel can kill ssh / credential helpers too.
            command.process_group(0);
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(CREATE_NO_WINDOW);
        }

        let mut child = command.spawn()?;
        if let Some(data) = &cmd.stdin_data {
            let mut stdin = child.stdin.take().expect("stdin piped");
            stdin.write_all(data.as_bytes())?;
            drop(stdin);
        }

        let finished = Arc::new(AtomicBool::new(false));
        cancel.install(killer_for(&child, finished.clone()));

        let (tx, rx) = mpsc::channel::<OutputLine>();
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        let reader_tx = tx.clone();
        let out_thread = std::thread::spawn(move || {
            if let Some(out) = stdout {
                for line in BufReader::new(out).lines().map_while(Result::ok) {
                    if reader_tx
                        .send(OutputLine {
                            stream: Stream::Stdout,
                            text: line,
                        })
                        .is_err()
                    {
                        return;
                    }
                }
            }
        });
        let err_tx = tx.clone();
        let err_thread = std::thread::spawn(move || {
            if let Some(err) = stderr {
                for line in BufReader::new(err).lines().map_while(Result::ok) {
                    if err_tx
                        .send(OutputLine {
                            stream: Stream::Stderr,
                            text: line,
                        })
                        .is_err()
                    {
                        return;
                    }
                }
            }
        });
        drop(tx);

        let mut stdout_all = String::new();
        let mut stderr_all = String::new();
        for line in rx {
            match line.stream {
                Stream::Stdout => {
                    stdout_all.push_str(&line.text);
                    stdout_all.push('\n');
                }
                Stream::Stderr => {
                    stderr_all.push_str(&line.text);
                    stderr_all.push('\n');
                }
            }
            sink(line);
        }
        let _ = out_thread.join();
        let _ = err_thread.join();
        let status = child.wait()?;
        finished.store(true, Ordering::SeqCst);

        if cancel.is_canceled() {
            return Err(GitCliError::Canceled);
        }
        let code = status.code().unwrap_or(-1);
        if code != 0 {
            return Err(GitCliError::Exit {
                code,
                stderr: stderr_all,
            });
        }
        Ok(CommandResult {
            code,
            stdout: stdout_all,
            stderr: stderr_all,
        })
    }

    /// Convenience for small read-only invocations (e.g. `git --version`).
    pub fn run_capture(&self, cmd: &GitCommand) -> Result<CommandResult, GitCliError> {
        self.run(cmd, &CancelToken::new(), &mut |_| {})
    }
}

/// A fully-specified git invocation: argument array + cwd + optional stdin.
#[derive(Debug, Clone)]
pub struct GitCommand {
    pub args: Vec<String>,
    pub cwd: PathBuf,
    pub stdin_data: Option<String>,
    pub read_only: bool,
}

impl GitCommand {
    pub fn new(cwd: impl Into<PathBuf>, args: &[&str]) -> Self {
        GitCommand {
            args: args.iter().map(|s| (*s).to_string()).collect(),
            cwd: cwd.into(),
            stdin_data: None,
            read_only: false,
        }
    }

    pub fn with_stdin(mut self, data: impl Into<String>) -> Self {
        self.stdin_data = Some(data.into());
        self
    }

    pub fn read_only(mut self) -> Self {
        self.read_only = true;
        self
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stream {
    Stdout,
    Stderr,
}

#[derive(Debug, Clone)]
pub struct OutputLine {
    pub stream: Stream,
    pub text: String,
}

#[derive(Debug, Clone)]
pub struct CommandResult {
    pub code: i32,
    pub stdout: String,
    pub stderr: String,
}

/// Cooperative + forced cancellation. `cancel()` marks the flag and kills the
/// installed process killer (idempotent).
#[derive(Clone)]
pub struct CancelToken(Arc<CancelInner>);

struct CancelInner {
    canceled: AtomicBool,
    killer: Mutex<Option<Box<dyn FnOnce() + Send>>>,
}

impl CancelToken {
    pub fn new() -> Self {
        CancelToken(Arc::new(CancelInner {
            canceled: AtomicBool::new(false),
            killer: Mutex::new(None),
        }))
    }

    pub fn is_canceled(&self) -> bool {
        self.0.canceled.load(Ordering::SeqCst)
    }

    pub fn cancel(&self) {
        self.0.canceled.store(true, Ordering::SeqCst);
        if let Some(killer) = self.0.killer.lock().unwrap().take() {
            killer();
        }
    }

    fn install(&self, killer: Box<dyn FnOnce() + Send>) {
        let already_canceled = self.0.canceled.load(Ordering::SeqCst);
        let mut slot = self.0.killer.lock().unwrap();
        if already_canceled {
            drop(slot);
            killer();
        } else {
            *slot = Some(killer);
        }
    }
}

impl Default for CancelToken {
    fn default() -> Self {
        Self::new()
    }
}

fn killer_for(child: &std::process::Child, finished: Arc<AtomicBool>) -> Box<dyn FnOnce() + Send> {
    let pid = child.id();
    Box::new(move || {
        if finished.load(Ordering::SeqCst) {
            return;
        }
        kill_process_tree(pid);
    })
}

#[cfg(unix)]
fn kill_process_tree(pid: u32) {
    // The child was started in its own process group (pgid == pid).
    unsafe {
        libc::killpg(pid as i32, libc::SIGKILL);
    }
}

#[cfg(windows)]
fn kill_process_tree(pid: u32) {
    let _ = Command::new("taskkill")
        .args(["/T", "/F", "/PID", &pid.to_string()])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

#[cfg(not(any(unix, windows)))]
fn kill_process_tree(_pid: u32) {}

/// Spawn a detached process (terminal handoff for interactive rebase,
/// external diff tool). Returns the child pid.
pub fn spawn_detached(program: &str, args: &[String], cwd: &Path) -> std::io::Result<u32> {
    let mut command = Command::new(program);
    command
        .args(args)
        .current_dir(cwd)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let child = command.spawn()?;
    Ok(child.id())
}

/// Open `command` in the user's terminal at `repo`, using the configured
/// terminal template (docs/plan/05 交互式 rebase 移交). The template runs via
/// the system shell with the repository as working directory; a `{cmd}`
/// placeholder is replaced with the command to run.
pub fn open_in_terminal(terminal: &str, repo: &Path, command: &str) -> std::io::Result<u32> {
    if terminal.trim().is_empty() {
        return Err(std::io::Error::other("no terminal configured"));
    }
    let full = if terminal.contains("{cmd}") {
        terminal.replace("{cmd}", command)
    } else {
        terminal.to_string()
    };
    #[cfg(unix)]
    {
        spawn_detached("sh", &["-c".to_string(), full], repo)
    }
    #[cfg(windows)]
    {
        spawn_detached("cmd", &["/C".to_string(), full], repo)
    }
}
fn which_git() -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path) {
        for name in ["git", "git.exe"] {
            let candidate = dir.join(name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

fn common_git_locations() -> Vec<PathBuf> {
    #[cfg(target_os = "macos")]
    return vec![
        PathBuf::from("/usr/bin/git"),
        PathBuf::from("/opt/homebrew/bin/git"),
        PathBuf::from("/usr/local/bin/git"),
    ];
    #[cfg(target_os = "windows")]
    return vec![
        PathBuf::from("C:\\Program Files\\Git\\cmd\\git.exe"),
        PathBuf::from("C:\\Program Files (x86)\\Git\\cmd\\git.exe"),
    ];
    #[cfg(all(unix, not(target_os = "macos")))]
    return vec![
        PathBuf::from("/usr/bin/git"),
        PathBuf::from("/usr/local/bin/git"),
    ];
    #[allow(unreachable_code)]
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_version_output() {
        assert_eq!(
            GitVersion::parse("git version 2.54.0 (Apple Git-157)"),
            Some(GitVersion {
                major: 2,
                minor: 54,
                patch: 0
            })
        );
        assert_eq!(
            GitVersion::parse("git version 2.39.2.windows.1"),
            Some(GitVersion {
                major: 2,
                minor: 39,
                patch: 2
            })
        );
        assert_eq!(GitVersion::parse("nonsense"), None);
    }

    #[test]
    fn feature_detection() {
        let old = GitVersion {
            major: 2,
            minor: 24,
            patch: 0,
        };
        assert!(!old.supports_pathspec_from_file());
        let new = GitVersion {
            major: 2,
            minor: 25,
            patch: 0,
        };
        assert!(new.supports_pathspec_from_file());
    }

    #[test]
    fn detects_system_git() {
        let cli = GitCli::detect("").expect("git must be on PATH for tests");
        assert!(cli.version.major >= 2);
    }

    #[test]
    fn streams_output_lines() {
        let cli = GitCli::detect("").unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let cmd = GitCommand::new(tmp.path(), &["--version"]).read_only();
        let mut lines = Vec::new();
        let result = cli
            .run(&cmd, &CancelToken::new(), &mut |l| lines.push(l.text))
            .unwrap();
        assert_eq!(result.code, 0);
        assert!(lines.iter().any(|l| l.contains("git version")));
    }

    #[test]
    fn reports_failure_with_stderr() {
        let cli = GitCli::detect("").unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let cmd = GitCommand::new(tmp.path(), &["definitely-not-a-command"]).read_only();
        let err = cli.run(&cmd, &CancelToken::new(), &mut |_| {}).unwrap_err();
        match err {
            GitCliError::Exit { code, stderr } => {
                assert_ne!(code, 0);
                assert!(!stderr.is_empty());
            }
            other => panic!("unexpected error: {other}"),
        }
    }
}
