//! Typed errors for the core engine.

use std::path::PathBuf;

use thiserror::Error;

#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("cannot locate the user home directory; set ELK_HOME to an absolute path")]
    HomeUnavailable,
    #[error("cannot read config file {path}: {source}")]
    Read {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("cannot parse config file {path}: {source}")]
    Parse {
        path: PathBuf,
        source: toml::de::Error,
    },
    #[error("cannot write config file {path}: {source}")]
    Write {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("cannot serialize config: {source}")]
    Serialize {
        #[from]
        source: toml::ser::Error,
    },
}

#[derive(Debug, Error)]
pub enum RepoError {
    #[error("not a git repository: {path}")]
    NotARepo { path: PathBuf },
    #[error("repository path does not exist: {path}")]
    MissingPath { path: PathBuf },
    #[error("git error for {path}: {source}")]
    Git {
        path: PathBuf,
        source: Box<git2::Error>,
    },
    #[error("io error for {path}: {source}")]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
}

impl RepoError {
    pub fn git(path: impl Into<PathBuf>, source: git2::Error) -> Self {
        RepoError::Git {
            path: path.into(),
            source: Box::new(source),
        }
    }
}

#[derive(Debug, Error)]
pub enum GitCliError {
    #[error("git executable not found (set [git] executable in config or ELK_GIT)")]
    NotFound,
    #[error("failed to start git: {source}")]
    Spawn {
        #[from]
        source: std::io::Error,
    },
    #[error("git exited with code {code}: {stderr}")]
    Exit { code: i32, stderr: String },
    #[error("git command canceled")]
    Canceled,
}

#[derive(Debug, Error)]
pub enum TaskError {
    #[error("task {0} not found")]
    NotFound(u64),
    #[error("git cli error: {source}")]
    GitCli {
        #[from]
        source: GitCliError,
    },
    #[error("repo error: {source}")]
    Repo {
        #[from]
        source: Box<RepoError>,
    },
    #[error("operation skipped: {0}")]
    Skipped(String),
}

impl From<RepoError> for TaskError {
    fn from(value: RepoError) -> Self {
        TaskError::Repo {
            source: Box::new(value),
        }
    }
}

/// Top-level cache error for the snapshot store.
#[derive(Debug, Error)]
pub enum CacheError {
    #[error("cache io error: {source}")]
    Io {
        #[from]
        source: std::io::Error,
    },
    #[error("cache parse error: {source}")]
    Parse {
        #[from]
        source: serde_json::Error,
    },
}
