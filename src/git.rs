//! Reading lock files from Git history. Nothing else spawns processes.

use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

use crate::{Error, Result, lock::Lock};

/// Two locks and what to call them.
#[derive(Debug)]
pub struct Pair {
    pub old: Lock,
    pub new: Lock,
    pub old_label: String,
    pub new_label: String,
}

const WORKING_TREE: &str = "working tree";

fn git(args: &[&str]) -> Result<Output> {
    Command::new("git")
        .args(args)
        .output()
        .map_err(Error::GitUnavailable)
}

fn checked(output: Output) -> Result<Vec<u8>> {
    if output.status.success() {
        Ok(output.stdout)
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr);
        Err(Error::Git(stderr.trim().into()))
    }
}

/// The commit a ref points to, or `None` if there is no such ref.
fn resolve(reference: &str) -> Result<Option<String>> {
    checked(git(&["rev-parse", "--git-dir"])?)?;
    let commit = format!("{reference}^{{commit}}");
    let output = git(&[
        "rev-parse",
        "--verify",
        "--quiet",
        "--end-of-options",
        &commit,
    ])?;
    let id = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    Ok(output.status.success().then_some(id))
}

/// The lock at a ref, or `None` if that commit has no such file.
fn lock_at(reference: &str, path: &str) -> Result<Option<Lock>> {
    let commit = resolve(reference)?.ok_or_else(|| Error::UnknownRef(reference.into()))?;
    let listed = checked(git(&["ls-tree", "--name-only", &commit, "--", path])?)?;
    if listed.is_empty() {
        return Ok(None);
    }
    // `./` makes the path relative to the current directory, not the repository.
    let blob = checked(git(&["cat-file", "blob", &format!("{commit}:./{path}")])?)?;
    Lock::parse(&blob, &format!("{path} at {reference}")).map(Some)
}

pub fn read_file(path: &Path) -> Result<Lock> {
    let json = fs::read(path).map_err(|source| Error::Read {
        path: path.into(),
        source,
    })?;
    Lock::parse(&json, &path.display().to_string())
}

/// Compares two refs. A side without the file counts as having no inputs.
pub fn between_refs(base: &str, head: &str, path: &str) -> Result<Pair> {
    pair(
        (lock_at(base, path)?, base),
        (lock_at(head, path)?, head),
        path,
    )
}

/// Compares a ref with the file on disk.
pub fn with_working_tree(base: &str, path: &str) -> Result<Pair> {
    let old = lock_at(base, path)?;
    let new = read_file(Path::new(path))?;
    pair((old, base), (Some(new), WORKING_TREE), path)
}

/// Compares `HEAD` with the file on disk, or the last commit with its parent
/// if the file on disk has nothing new.
pub fn latest(path: &str) -> Result<Pair> {
    let head = lock_at("HEAD", path)?;
    let on_disk = match fs::exists(path) {
        Ok(false) if head.is_none() => None,
        _ => Some(read_file(Path::new(path))?),
    };
    if head != on_disk {
        return pair((head, "HEAD"), (on_disk, WORKING_TREE), path);
    }
    let parent = if resolve("HEAD~1")?.is_some() {
        lock_at("HEAD~1", path)?
    } else if is_shallow()? {
        return Err(Error::Shallow);
    } else {
        None
    };
    pair((parent, "HEAD~1"), (head, "HEAD"), path)
}

fn is_shallow() -> Result<bool> {
    let output = checked(git(&["rev-parse", "--is-shallow-repository"])?)?;
    Ok(output.trim_ascii() == b"true")
}

fn pair(old: (Option<Lock>, &str), new: (Option<Lock>, &str), path: &str) -> Result<Pair> {
    if old.0.is_none() && new.0.is_none() {
        return Err(Error::NoLock {
            path: path.into(),
            old: old.1.into(),
            new: new.1.into(),
        });
    }
    Ok(Pair {
        old: old.0.unwrap_or_default(),
        new: new.0.unwrap_or_default(),
        old_label: old.1.into(),
        new_label: new.1.into(),
    })
}
