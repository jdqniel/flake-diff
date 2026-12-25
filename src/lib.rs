//! Readable changelogs for `flake.lock` updates.

pub mod diff;
mod error;
pub mod git;
pub mod github;
pub mod lock;
pub mod report;
pub mod source;
pub mod time;

pub use error::{Error, Result};
