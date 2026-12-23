//! elk_core: domain model, git engine (libgit2 read / git cli write), config,
//! discovery, scanning, watching and the task queue.
//!
//! This crate has no UI dependencies. All APIs are synchronous and blocking;
//! the caller decides where they run (docs/plan/02 "依赖规则").

pub mod cache;
pub mod cli;
pub mod clock;
pub mod config;
pub mod conflict;
pub mod discover;
pub mod error;
pub mod graph;
pub mod model;
pub mod ops;
pub mod read;
pub mod scan;
pub mod task;
pub mod trash;
pub mod watch;

pub use model::*;
