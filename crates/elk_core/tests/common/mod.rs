//! Shared fixture helpers: build throwaway git repositories with the system
//! git, covering the edge-case matrix from docs/plan/03.
#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::process::Command;

pub struct Fixture {
    pub dir: tempfile::TempDir,
}

impl Fixture {
    pub fn new() -> Self {
        Fixture {
            dir: tempfile::tempdir().expect("tempdir"),
        }
    }

    pub fn root(&self) -> &Path {
        self.dir.path()
    }

    pub fn path(&self, rel: &str) -> PathBuf {
        self.root().join(rel)
    }

    /// Initialize a repo at `rel` with identity configured; returns its path.
    pub fn init_repo(&self, rel: &str) -> PathBuf {
        let repo = self.path(rel);
        std::fs::create_dir_all(&repo).unwrap();
        self.git_in(&repo, &["init", "-q", "-b", "main"]);
        self.git_in(&repo, &["config", "user.name", "Elk Test"]);
        self.git_in(&repo, &["config", "user.email", "elk@test.local"]);
        self.git_in(&repo, &["config", "commit.gpgsign", "false"]);
        self.git_in(&repo, &["config", "core.autocrlf", "false"]);
        repo
    }

    pub fn git_in(&self, repo: &Path, args: &[&str]) -> String {
        let (ok, out) = self.git_in_allow_fail(repo, args);
        assert!(ok, "git {args:?} failed:\n{out}");
        out
    }

    pub fn git_in_allow_fail(&self, repo: &Path, args: &[&str]) -> (bool, String) {
        let out = Command::new("git")
            .args(args)
            .current_dir(repo)
            .env("GIT_TERMINAL_PROMPT", "0")
            .output()
            .expect("run git");
        let mut text = String::from_utf8_lossy(&out.stdout).to_string();
        text.push_str(&String::from_utf8_lossy(&out.stderr));
        (out.status.success(), text)
    }

    pub fn write(&self, repo: &Path, rel: &str, content: &str) {
        let file = repo.join(rel);
        if let Some(parent) = file.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(file, content).unwrap();
    }

    /// Create a commit with `message` from the current state.
    pub fn commit(&self, repo: &Path, message: &str) {
        self.git_in(repo, &["add", "-A"]);
        self.git_in(repo, &["commit", "-q", "-m", message]);
    }

    /// A local bare repository usable as `origin` (fetch/push without network).
    pub fn init_remote(&self, rel: &str) -> PathBuf {
        let remote = self.path(rel);
        std::fs::create_dir_all(&remote).unwrap();
        self.git_in(&remote, &["init", "-q", "--bare", "-b", "main"]);
        remote
    }
}

/// Standard repo with two commits and a clean worktree.
pub fn clean_repo(fixture: &Fixture, rel: &str) -> PathBuf {
    let repo = fixture.init_repo(rel);
    fixture.write(&repo, "README.md", "hello\n");
    fixture.commit(&repo, "init");
    fixture.write(&repo, "src/main.rs", "fn main() {}\n");
    fixture.commit(&repo, "add main");
    repo
}
