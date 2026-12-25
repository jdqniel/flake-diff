//! Rendering only. Lock files and commit titles are untrusted, so every string
//! from them goes through `plain` or `code`.

use std::io::{Result, Write};

use crate::{
    diff::{Change, Diff, State, Status, Summary},
    github::Commits,
    source::prefix,
    time,
};

const REV_LEN: usize = 7;

/// One line, such as `2 updated, 1 added, 3 unchanged`.
pub fn summary(summary: &Summary) -> String {
    let counts = [
        (summary.updated, "updated"),
        (summary.added, "added"),
        (summary.removed, "removed"),
        (summary.unchanged, "unchanged"),
    ];
    let parts: Vec<_> = counts
        .iter()
        .filter(|(count, _)| *count > 0)
        .map(|(count, name)| format!("{count} {name}"))
        .collect();
    if parts.is_empty() {
        "no inputs".into()
    } else {
        parts.join(", ")
    }
}

/// Replaces control characters, which could drive the terminal or break out
/// of a Markdown line.
fn plain(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

/// What identifies a locked version: its revision, or its hash without one.
fn version(state: &State) -> Option<String> {
    let State::Locked { rev, nar_hash, .. } = state else {
        return None;
    };
    match (rev, nar_hash) {
        (Some(rev), _) => Some(prefix(rev, REV_LEN).into()),
        (None, Some(hash)) => {
            let digest = hash.strip_prefix("sha256-").unwrap_or(hash);
            Some(format!("sha256-{}", prefix(digest, REV_LEN)))
        }
        (None, None) => None,
    }
}

/// What a change means beyond its revisions, as text around quoted values.
fn notes(change: &Change, quote: &dyn Fn(&str) -> String) -> Vec<String> {
    let (
        Some(State::Locked {
            source: old_source,
            reference: old_ref,
            rev: old_rev,
            nar_hash: old_hash,
            ..
        }),
        Some(State::Locked {
            source: new_source,
            reference: new_ref,
            rev: new_rev,
            nar_hash: new_hash,
            ..
        }),
    ) = (&change.old, &change.new)
    else {
        return Vec::new();
    };
    let mut notes = Vec::new();
    if old_source != new_source {
        notes.push(format!(
            "source {} → {}",
            quote(old_source),
            quote(new_source)
        ));
    }
    if old_ref != new_ref {
        let name = |r: &Option<String>| r.as_deref().map_or_else(|| "default".into(), quote);
        notes.push(format!("ref {} → {}", name(old_ref), name(new_ref)));
    }
    if old_rev == new_rev {
        if old_rev.is_some() && old_hash != new_hash {
            notes.push("same revision, different narHash".into());
        } else if notes.is_empty() && old_hash == new_hash {
            notes.push("only lock metadata changed".into());
        }
    }
    notes
}

/// One side of a change, with its source unless the other side shows it.
fn side(state: &State, with_source: bool, quote: &dyn Fn(&str) -> String) -> String {
    match state {
        State::Follows { target: None } => "disabled by an empty follows".into(),
        State::Follows {
            target: Some(target),
        } => format!("follows {}", quote(target)),
        State::Locked { source, date, .. } => {
            let version = version(state).map(|version| quote(&version));
            let mut parts = Vec::new();
            if with_source || version.is_none() {
                parts.push(quote(source));
            }
            parts.extend(version);
            if let Some(date) = date {
                parts.push(format!("({date})"));
            }
            parts.join(" ")
        }
    }
}

fn description(change: &Change, quote: &dyn Fn(&str) -> String) -> String {
    match (&change.old, &change.new) {
        (Some(old), Some(new)) => {
            let mixed =
                matches!(old, State::Follows { .. }) != matches!(new, State::Follows { .. });
            format!("{} → {}", side(old, mixed, quote), side(new, mixed, quote))
        }
        (Some(only), None) | (None, Some(only)) => side(only, true, quote),
        (None, None) => String::new(),
    }
}

fn commit_count(commits: &Commits) -> String {
    let count = |n: usize| format!("{n} commit{}", if n == 1 { "" } else { "s" });
    match (commits.ahead, commits.behind) {
        (ahead, 0) => count(ahead),
        (0, behind) => format!("rolled back {}", count(behind)),
        (ahead, behind) => format!("{}, {behind} dropped", count(ahead)),
    }
}

struct Paint {
    enabled: bool,
}

impl Paint {
    fn apply(&self, code: &str, text: &str) -> String {
        if self.enabled {
            format!("\x1b[{code}m{text}\x1b[0m")
        } else {
            text.into()
        }
    }
}

pub fn terminal(out: &mut impl Write, diff: &Diff, color: bool) -> Result<()> {
    let paint = Paint { enabled: color };
    let range = format!("{} → {}", plain(&diff.old), plain(&diff.new));
    writeln!(out, "{}", paint.apply("2", &range))?;
    if !diff.has_changes() {
        return writeln!(out, "No input changes ({})", summary(&diff.summary));
    }
    writeln!(out, "{}", paint.apply("1", &summary(&diff.summary)))?;
    let mut transitive_heading = false;
    for change in &diff.changes {
        if !change.direct && !transitive_heading {
            transitive_heading = true;
            writeln!(out, "\n{}", paint.apply("1", "Transitive inputs"))?;
        }
        terminal_change(out, change, &paint)?;
    }
    Ok(())
}

fn terminal_change(out: &mut impl Write, change: &Change, paint: &Paint) -> Result<()> {
    let (mark, style) = match change.status {
        Status::Added => ("+", "32"),
        Status::Removed => ("-", "31"),
        Status::Updated => ("~", "33"),
    };
    let name = paint.apply("1", &plain(&change.input));
    let mark = paint.apply(style, mark);
    let source = match (change.status, &change.new) {
        (Status::Updated, Some(State::Locked { source, .. })) => {
            format!("  {}", paint.apply("2", &plain(source)))
        }
        _ => String::new(),
    };
    writeln!(out, "\n{mark} {name}{source}")?;
    let delta = change
        .delta_seconds
        .map(|seconds| format!("  {}", paint.apply("36", &time::delta(seconds))))
        .unwrap_or_default();
    writeln!(out, "    {}{delta}", description(change, &plain))?;
    for note in notes(change, &plain) {
        writeln!(out, "    {note}")?;
    }
    if let Some(url) = &change.compare_url {
        writeln!(out, "    {url}")?;
    }
    if let Some(error) = &change.commits_error {
        writeln!(out, "    commits unavailable: {}", plain(error))?;
    }
    if let Some(commits) = &change.commits {
        writeln!(out, "    {}", commit_count(commits))?;
        for commit in &commits.latest {
            writeln!(
                out,
                "      {} {} {}",
                paint.apply("33", prefix(&commit.rev, REV_LEN)),
                plain(&commit.title),
                paint.apply("2", &format!("({})", plain(&commit.author))),
            )?;
        }
        if let Some(more) = more(commits) {
            writeln!(out, "      {more}")?;
        }
    }
    Ok(())
}

fn more(commits: &Commits) -> Option<String> {
    let hidden = commits.ahead - commits.latest.len();
    (hidden > 0 && !commits.latest.is_empty()).then(|| format!("… and {hidden} older"))
}

/// A Markdown code span. GitHub does not turn mentions, issue numbers, links
/// or HTML inside one into anything.
fn code(text: &str) -> String {
    let text = plain(text);
    if text.trim().is_empty() {
        return "(empty)".into();
    }
    let longest_run = text.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    let fence = "`".repeat(longest_run + 1);
    let pad = if longest_run > 0 { " " } else { "" };
    format!("{fence}{pad}{text}{pad}{fence}")
}

/// A code span for a table cell, where `|` ends the cell even inside code.
fn cell(text: &str) -> String {
    code(text).replace('|', "\\|")
}

pub fn markdown(out: &mut impl Write, diff: &Diff) -> Result<()> {
    if !diff.has_changes() {
        return writeln!(out, "### Flake inputs: no changes");
    }
    writeln!(out, "### Flake inputs: {}\n", summary(&diff.summary))?;
    let split = diff.changes.partition_point(|change| change.direct);
    let (direct, transitive) = diff.changes.split_at(split);
    if !direct.is_empty() {
        markdown_table(out, direct)?;
    }
    if !transitive.is_empty() {
        let count = transitive.len();
        let plural = if count == 1 { "" } else { "s" };
        writeln!(
            out,
            "<details>\n<summary>{count} transitive change{plural}</summary>\n"
        )?;
        markdown_table(out, transitive)?;
        writeln!(out, "</details>\n")?;
    }
    for change in &diff.changes {
        markdown_commits(out, change)?;
    }
    Ok(())
}

fn markdown_table(out: &mut impl Write, changes: &[Change]) -> Result<()> {
    writeln!(out, "| Input | Status | Change | Age | Diff |")?;
    writeln!(out, "| --- | --- | --- | --- | --- |")?;
    for change in changes {
        let status = match change.status {
            Status::Added => "added",
            Status::Removed => "removed",
            Status::Updated => "updated",
        };
        let mut details = vec![description(change, &cell)];
        details.extend(notes(change, &cell));
        let link = match (&change.compare_url, &change.commits) {
            (Some(url), Some(commits)) => format!("[{}]({url})", commit_count(commits)),
            (Some(url), None) => format!("[compare]({url})"),
            (None, _) => String::new(),
        };
        writeln!(
            out,
            "| {} | {status} | {} | {} | {link} |",
            cell(&change.input),
            details.join("<br>"),
            change.delta_seconds.map(time::delta).unwrap_or_default(),
        )?;
    }
    writeln!(out)
}

fn markdown_commits(out: &mut impl Write, change: &Change) -> Result<()> {
    if let Some(error) = &change.commits_error {
        writeln!(
            out,
            "> Commits of {} unavailable: {}\n",
            code(&change.input),
            plain(error)
        )?;
    }
    let Some(commits) = &change.commits else {
        return Ok(());
    };
    if commits.latest.is_empty() {
        return Ok(());
    }
    // Markdown is not parsed inside <summary>, so the name needs HTML escaping.
    writeln!(
        out,
        "<details>\n<summary><code>{}</code>: {}</summary>\n",
        html(&change.input),
        commit_count(commits)
    )?;
    for commit in &commits.latest {
        writeln!(
            out,
            "- {} {} by {}",
            code(prefix(&commit.rev, REV_LEN)),
            code(&commit.title),
            code(&commit.author)
        )?;
    }
    if let Some(more) = more(commits) {
        writeln!(out, "- {more}")?;
    }
    writeln!(out, "\n</details>\n")
}

fn html(text: &str) -> String {
    plain(text)
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{diff::diff, github::Commit, lock::Lock};

    fn one_update(name: &str) -> Diff {
        let lock = |rev: &str| {
            let json = serde_json::json!({"version": 7, "root": "root", "nodes": {
                "root": {"inputs": {name: "n"}},
                "n": {"locked": {"type": "github", "owner": "o", "repo": "r", "rev": rev}}
            }});
            Lock::parse(json.to_string().as_bytes(), "test").unwrap()
        };
        diff(&lock(&"a".repeat(40)), &lock(&"b".repeat(40)), "old", "new")
    }

    fn render(diff: &Diff) -> (String, String) {
        let (mut text, mut md) = (Vec::new(), Vec::new());
        terminal(&mut text, diff, false).unwrap();
        markdown(&mut md, diff).unwrap();
        (
            String::from_utf8(text).unwrap(),
            String::from_utf8(md).unwrap(),
        )
    }

    fn commits(ahead: usize, behind: usize, titles: &[&str]) -> Commits {
        Commits {
            ahead,
            behind,
            latest: titles
                .iter()
                .map(|&title| Commit {
                    rev: "c".repeat(40),
                    title: title.into(),
                    author: "alice".into(),
                })
                .collect(),
        }
    }

    #[test]
    fn hostile_text_stays_inert() {
        let mut diff = one_update("a|b\n\x1b[31m<img>");
        diff.changes[0].commits = Some(commits(1, 0, &["ping `@nixos` <b> #1\x07"]));
        let (text, md) = render(&diff);
        assert!(!text.contains(['\x1b', '\x07']));
        assert!(md.contains("| `a\\|b  [31m<img>` | updated |"), "{md}");
        assert!(md.contains("`` ping `@nixos` <b> #1  ``"), "{md}");
        assert!(md.contains("<code>a|b  [31m&lt;img&gt;</code>"), "{md}");
    }

    #[test]
    fn commit_lists_say_what_they_leave_out() {
        let mut diff = one_update("x");
        diff.changes[0].commits = Some(commits(12, 0, &["one", "two"]));
        let (text, md) = render(&diff);
        assert!(text.contains("12 commits\n      ccccccc one (alice)"));
        assert!(text.contains("… and 10 older"));
        assert!(md.contains("[12 commits](https://github.com/o/r/compare/"));
        assert!(md.contains("- `ccccccc` `two` by `alice`\n- … and 10 older"));
    }

    #[test]
    fn rollbacks_and_forks_are_named() {
        assert_eq!(commit_count(&commits(1, 0, &[])), "1 commit");
        assert_eq!(commit_count(&commits(0, 3, &[])), "rolled back 3 commits");
        assert_eq!(commit_count(&commits(5, 2, &[])), "5 commits, 2 dropped");
    }

    #[test]
    fn color_is_optional() {
        let mut out = Vec::new();
        terminal(&mut out, &one_update("x"), true).unwrap();
        assert!(String::from_utf8(out).unwrap().contains("\x1b[33m~"));
    }
}
