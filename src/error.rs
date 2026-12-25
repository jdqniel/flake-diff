use std::{io, path::PathBuf};

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("cannot read {}: {source}", path.display())]
    Read { path: PathBuf, source: io::Error },
    #[error("{origin} is not a valid flake.lock: {source}")]
    Json {
        origin: String,
        source: serde_json::Error,
    },
    #[error("{origin} has lock file version {version}, only version 7 is supported")]
    Version { origin: String, version: u64 },
    #[error("{origin} is inconsistent: node `{node}` is referenced but missing")]
    MissingNode { origin: String, node: String },
    #[error("{origin} is inconsistent: node `{node}` depends on itself")]
    Cycle { origin: String, node: String },
    #[error("cannot run `git`: {0}")]
    GitUnavailable(#[source] io::Error),
    #[error("git failed: {0}")]
    Git(String),
    #[error("cannot resolve `{0}` to a commit")]
    UnknownRef(String),
    #[error("HEAD~1 is missing because this is a shallow clone; fetch more history or pass --base")]
    Shallow,
    #[error("{path} exists in neither {old} nor {new}")]
    NoLock {
        path: String,
        old: String,
        new: String,
    },
    #[error("cannot serialize the report: {0}")]
    Serialize(#[source] serde_json::Error),
    #[error(transparent)]
    Output(#[from] io::Error),
}
