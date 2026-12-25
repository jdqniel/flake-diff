//! Changes between two locks, by input path.

use std::collections::BTreeSet;

use serde::Serialize;

use crate::{
    github::Commits,
    lock::{Input, InputPath, Lock, Node},
    source::Comparison,
    time,
};

#[derive(Debug, Serialize)]
pub struct Diff {
    /// What was compared, such as `HEAD` or a file name.
    pub old: String,
    pub new: String,
    pub summary: Summary,
    /// Direct inputs first, then transitive ones, each sorted by path.
    pub changes: Vec<Change>,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Serialize)]
pub struct Summary {
    pub added: usize,
    pub removed: usize,
    pub updated: usize,
    pub unchanged: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Added,
    Removed,
    Updated,
}

#[derive(Debug, Serialize)]
pub struct Change {
    /// Input names from the root, joined with `/`.
    pub input: String,
    /// Whether the root flake declares this input itself.
    pub direct: bool,
    pub status: Status,
    pub old: Option<State>,
    pub new: Option<State>,
    /// Seconds between the old and the new `lastModified`.
    pub delta_seconds: Option<i64>,
    pub compare_url: Option<String>,
    /// Only present after a successful fetch.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub commits: Option<Commits>,
    /// Why the commits could not be fetched.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub commits_error: Option<String>,
    #[serde(skip)]
    pub comparison: Option<Comparison>,
}

/// One side of a change.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum State {
    Follows {
        /// `None` if the input is disabled with an empty `follows`.
        target: Option<String>,
    },
    Locked {
        source: String,
        #[serde(rename = "ref")]
        reference: Option<String>,
        rev: Option<String>,
        nar_hash: Option<String>,
        last_modified: Option<i64>,
        date: Option<String>,
    },
}

impl From<&Input> for State {
    fn from(input: &Input) -> Self {
        match input {
            Input::Follows(path) => Self::Follows {
                target: (!path.is_empty()).then(|| path.join("/")),
            },
            Input::Locked(node) => Self::Locked {
                source: node.source(),
                reference: node.reference().map(Into::into),
                rev: node.rev().map(Into::into),
                nar_hash: node.nar_hash().map(Into::into),
                last_modified: node.last_modified(),
                date: node.last_modified().map(time::date),
            },
        }
    }
}

impl Diff {
    pub fn has_changes(&self) -> bool {
        !self.changes.is_empty()
    }
}

pub fn diff(old: &Lock, new: &Lock, old_label: &str, new_label: &str) -> Diff {
    let mut summary = Summary::default();
    let mut changes = Vec::new();
    let paths: BTreeSet<&InputPath> = old.inputs.keys().chain(new.inputs.keys()).collect();
    for path in paths {
        let (before, after) = (old.inputs.get(path), new.inputs.get(path));
        let (status, count) = match (before, after) {
            (Some(a), Some(b)) if same(a, b) => {
                summary.unchanged += 1;
                continue;
            }
            (Some(_), Some(_)) => (Status::Updated, &mut summary.updated),
            (None, _) => (Status::Added, &mut summary.added),
            (_, None) => (Status::Removed, &mut summary.removed),
        };
        *count += 1;
        changes.push(change(path, status, before, after));
    }
    changes.sort_by_key(|change| !change.direct);
    Diff {
        old: old_label.into(),
        new: new_label.into(),
        summary,
        changes,
    }
}

fn change(path: &InputPath, status: Status, old: Option<&Input>, new: Option<&Input>) -> Change {
    let nodes = match (old, new) {
        (Some(Input::Locked(old)), Some(Input::Locked(new))) => Some((old, new)),
        _ => None,
    };
    let comparison = nodes.and_then(|(old, new)| Comparison::between(old, new));
    Change {
        input: path.join("/"),
        direct: path.len() == 1,
        status,
        old: old.map(State::from),
        new: new.map(State::from),
        delta_seconds: nodes
            .and_then(|(old, new)| new.last_modified()?.checked_sub(old.last_modified()?)),
        compare_url: comparison.as_ref().and_then(Comparison::url),
        commits: None,
        commits_error: None,
        comparison,
    }
}

fn same(old: &Input, new: &Input) -> bool {
    match (old, new) {
        (Input::Locked(old), Input::Locked(new)) => {
            old.original == new.original && content(old) == content(new)
        }
        _ => old == new,
    }
}

/// The locked attributes that say what the input is. Nix versions disagree on
/// whether to write `lastModified` and internal `__` attributes, so a different
/// Nix alone must not count as an update.
fn content(node: &Node) -> Vec<(&String, &serde_json::Value)> {
    let relevant = |key: &str| key != "lastModified" && !key.starts_with("__");
    node.locked
        .iter()
        .filter(|(key, _)| relevant(key))
        .collect()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn locked(value: serde_json::Value) -> Input {
        Input::Locked(Node {
            locked: value.as_object().unwrap().clone(),
            original: serde_json::Map::new(),
        })
    }

    fn follows(target: &[&str]) -> Input {
        Input::Follows(target.iter().map(|&name| name.into()).collect())
    }

    fn compare(old: &[(&str, Input)], new: &[(&str, Input)]) -> Diff {
        let lock = |inputs: &[(&str, Input)]| Lock {
            inputs: inputs
                .iter()
                .map(|(path, input)| {
                    let path = path.split('/').map(Into::into).collect();
                    (path, input.clone())
                })
                .collect(),
        };
        diff(&lock(old), &lock(new), "old", "new")
    }

    #[test]
    fn nix_bookkeeping_is_not_an_update() {
        let diff = compare(
            &[("a", locked(json!({"rev": "1", "lastModified": 5})))],
            &[("a", locked(json!({"rev": "1", "__final": true})))],
        );
        assert!(!diff.has_changes());
        assert_eq!(diff.summary.unchanged, 1);
    }

    #[test]
    fn a_new_hash_for_the_same_revision_is_an_update() {
        let diff = compare(
            &[("a", locked(json!({"rev": "1", "narHash": "x"})))],
            &[("a", locked(json!({"rev": "1", "narHash": "y"})))],
        );
        assert_eq!(diff.summary.updated, 1);
        assert!(diff.changes[0].compare_url.is_none());
    }

    #[test]
    fn follows_changes_are_updates() {
        let diff = compare(
            &[
                ("a/x", follows(&["x"])),
                ("b/x", follows(&["x"])),
                ("c/x", locked(json!({"rev": "1"}))),
            ],
            &[
                ("a/x", follows(&["x"])),
                ("b/x", follows(&["y"])),
                ("c/x", follows(&[])),
            ],
        );
        assert_eq!((diff.summary.updated, diff.summary.unchanged), (2, 1));
        assert_eq!(diff.changes[1].new, Some(State::Follows { target: None }));
    }

    #[test]
    fn direct_inputs_come_first() {
        let node = || locked(json!({}));
        let diff = compare(&[], &[("a", node()), ("a/x", node()), ("b", node())]);
        let order: Vec<_> = diff.changes.iter().map(|c| c.input.as_str()).collect();
        assert_eq!(order, ["a", "b", "a/x"]);
        assert_eq!(diff.summary.added, 3);
    }
}
