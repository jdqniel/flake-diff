//! The `flake.lock` layout. Nothing else knows it.

use std::collections::BTreeMap;

use serde::Deserialize;
use serde_json::{Map, Value};

use crate::{Error, Result};

/// Input names from the root flake down, such as `["home-manager", "nixpkgs"]`.
pub type InputPath = Vec<String>;

/// Every input of a flake, keyed by its path from the root.
///
/// Node names such as `nixpkgs_2` are numbered by Nix and move around between
/// updates, so they are resolved here and never leave this module.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Lock {
    pub inputs: BTreeMap<InputPath, Input>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Input {
    /// Reuses the input at this path. An empty path means the input is disabled.
    Follows(InputPath),
    Locked(Node),
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Node {
    /// What the input resolved to.
    pub locked: Map<String, Value>,
    /// What `flake.nix` asked for.
    pub original: Map<String, Value>,
}

#[derive(Deserialize)]
struct Header {
    version: u64,
}

#[derive(Deserialize)]
struct RawLock {
    nodes: BTreeMap<String, RawNode>,
    root: String,
}

#[derive(Deserialize)]
struct RawNode {
    #[serde(default)]
    inputs: BTreeMap<String, Edge>,
    #[serde(default)]
    locked: Map<String, Value>,
    #[serde(default)]
    original: Map<String, Value>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Edge {
    Node(String),
    Follows(InputPath),
}

impl Lock {
    /// Parses a lock file. `origin` names it in error messages.
    pub fn parse(json: &[u8], origin: &str) -> Result<Self> {
        let invalid = |source| Error::Json {
            origin: origin.into(),
            source,
        };
        let Header { version } = serde_json::from_slice(json).map_err(invalid)?;
        if version != 7 {
            return Err(Error::Version {
                origin: origin.into(),
                version,
            });
        }
        let raw: RawLock = serde_json::from_slice(json).map_err(invalid)?;
        let mut lock = Self::default();
        lock.visit(&raw, &raw.root, &mut Vec::new(), &mut Vec::new(), origin)?;
        Ok(lock)
    }

    fn visit<'a>(
        &mut self,
        raw: &'a RawLock,
        name: &'a str,
        path: &mut InputPath,
        ancestors: &mut Vec<&'a str>,
        origin: &str,
    ) -> Result<()> {
        if ancestors.contains(&name) {
            return Err(Error::Cycle {
                origin: origin.into(),
                node: name.into(),
            });
        }
        let node = raw.nodes.get(name).ok_or_else(|| Error::MissingNode {
            origin: origin.into(),
            node: name.into(),
        })?;
        if !path.is_empty() {
            let input = Input::Locked(Node {
                locked: node.locked.clone(),
                original: node.original.clone(),
            });
            self.inputs.insert(path.clone(), input);
        }
        ancestors.push(name);
        for (input, edge) in &node.inputs {
            path.push(input.clone());
            match edge {
                Edge::Node(child) => self.visit(raw, child, path, ancestors, origin)?,
                Edge::Follows(target) => {
                    self.inputs
                        .insert(path.clone(), Input::Follows(target.clone()));
                }
            }
            path.pop();
        }
        ancestors.pop();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(json: &str) -> Result<Lock> {
        Lock::parse(json.as_bytes(), "test.lock")
    }

    fn path(names: &[&str]) -> InputPath {
        names.iter().map(|&name| name.into()).collect()
    }

    #[test]
    fn inputs_are_keyed_by_path_instead_of_node_name() {
        let lock = parse(
            r#"{"version": 7, "root": "root", "nodes": {
                "root": {"inputs": {"hm": "home-manager", "nixpkgs": "nixpkgs_2"}},
                "home-manager": {"inputs": {"nixpkgs": "nixpkgs", "utils": ["nixpkgs"]},
                                 "locked": {"type": "github"}},
                "nixpkgs": {"locked": {"rev": "a"}},
                "nixpkgs_2": {"locked": {"rev": "b"}}
            }}"#,
        )
        .unwrap();
        let rev = |names: &[&str]| match &lock.inputs[&path(names)] {
            Input::Locked(node) => node.locked["rev"].as_str().unwrap(),
            Input::Follows(_) => panic!("{names:?} follows"),
        };
        assert_eq!(rev(&["nixpkgs"]), "b");
        assert_eq!(rev(&["hm", "nixpkgs"]), "a");
        assert_eq!(
            lock.inputs[&path(&["hm", "utils"])],
            Input::Follows(path(&["nixpkgs"]))
        );
        assert_eq!(lock.inputs.len(), 4);
    }

    #[test]
    fn a_flake_without_inputs_is_empty() {
        let lock = parse(r#"{"version": 7, "root": "root", "nodes": {"root": {}}}"#);
        assert_eq!(lock.unwrap(), Lock::default());
    }

    #[test]
    fn bad_locks_are_errors() {
        let error = |json| parse(json).unwrap_err().to_string();
        assert!(error("<<<<<<< HEAD").contains("test.lock is not a valid flake.lock"));
        assert!(error(r#"{"version": 8}"#).contains("version 8"));
        assert!(
            error(
                r#"{"version": 7, "root": "root", "nodes": {"root": {"inputs": {"a": "gone"}}}}"#
            )
            .contains("`gone` is referenced but missing")
        );
        assert!(
            error(
                r#"{"version": 7, "root": "root", "nodes": {
                "root": {"inputs": {"a": "a"}}, "a": {"inputs": {"b": "a"}}}}"#
            )
            .contains("`a` depends on itself")
        );
    }
}
