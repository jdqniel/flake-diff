use std::{
    env,
    io::{self, IsTerminal, Write},
    path::{Path, PathBuf},
    process::ExitCode,
};

use clap::{Parser, ValueEnum};
use flake_diff::{
    Error, Result,
    diff::{self, Diff},
    git::{self, Pair},
    github, report,
};
use serde::Serialize;
use serde_json::json;

/// Exit code for changes with --exit-code. Usage errors exit with 1 so that the
/// two cannot be confused.
const CHANGED: u8 = 2;

/// Turn flake.lock diffs into readable changelogs.
///
/// Without arguments, compares the flake.lock of HEAD with the one on disk, or
/// HEAD~1 with HEAD if the file on disk has no changes.
#[derive(Parser)]
#[command(version)]
struct Cli {
    /// Old lock file
    old_lock: Option<PathBuf>,
    /// New lock file [default: the one at --path]
    new_lock: Option<PathBuf>,
    /// Git ref to compare from
    #[arg(long, value_name = "REF", conflicts_with = "old_lock")]
    base: Option<String>,
    /// Git ref to compare to [default: the file on disk]
    #[arg(long, value_name = "REF", requires = "base")]
    head: Option<String>,
    /// Lock file to read, relative to the current directory
    #[arg(long, value_name = "FILE", default_value = "flake.lock")]
    path: String,
    /// Output format
    #[arg(long, value_enum, default_value_t)]
    format: Format,
    /// List commits of github.com inputs, using GITHUB_TOKEN if it is set
    #[arg(long)]
    fetch_commits: bool,
    /// Maximum number of commits to list per input
    #[arg(long, value_name = "N", default_value_t = 10)]
    max_commits: usize,
    /// Only print how many inputs changed
    #[arg(long)]
    summary_only: bool,
    /// Exit with 2 if inputs changed, 0 if not and 1 on errors
    #[arg(long)]
    exit_code: bool,
}

#[derive(Clone, Copy, Default, ValueEnum)]
enum Format {
    #[default]
    Terminal,
    Markdown,
    Json,
}

fn main() -> ExitCode {
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(error) => {
            // Nothing is left to report to if this print fails.
            let _ = error.print();
            return ExitCode::from(u8::from(error.use_stderr()));
        }
    };
    let exit_code = cli.exit_code;
    let changed = match run(cli) {
        Ok(changed) => changed,
        Err(error) => {
            eprintln!("error: {error}");
            return ExitCode::FAILURE;
        }
    };
    if exit_code && changed {
        ExitCode::from(CHANGED)
    } else {
        ExitCode::SUCCESS
    }
}

fn run(cli: Cli) -> Result<bool> {
    let pair = load(&cli)?;
    let mut diff = diff::diff(&pair.old, &pair.new, &pair.old_label, &pair.new_label);
    if cli.fetch_commits && !cli.summary_only {
        github::fetch_commits(&mut diff, cli.max_commits);
    }
    match print(&cli, &diff, &mut io::stdout().lock()) {
        // The reader, such as `head`, has seen enough.
        Err(Error::Output(error)) if error.kind() == io::ErrorKind::BrokenPipe => {}
        result => result?,
    }
    Ok(diff.has_changes())
}

fn load(cli: &Cli) -> Result<Pair> {
    if let Some(old) = &cli.old_lock {
        let new = cli.new_lock.as_deref().unwrap_or(Path::new(&cli.path));
        return Ok(Pair {
            old: git::read_file(old)?,
            new: git::read_file(new)?,
            old_label: old.display().to_string(),
            new_label: new.display().to_string(),
        });
    }
    match (&cli.base, &cli.head) {
        (Some(base), Some(head)) => git::between_refs(base, head, &cli.path),
        (Some(base), None) => git::with_working_tree(base, &cli.path),
        (None, _) => git::latest(&cli.path),
    }
}

fn print(cli: &Cli, diff: &Diff, out: &mut impl Write) -> Result<()> {
    match (cli.format, cli.summary_only) {
        (Format::Json, true) => write_json(out, &json!({ "summary": diff.summary })),
        (Format::Json, false) => write_json(out, diff),
        (Format::Markdown, true) => Ok(writeln!(
            out,
            "**Flake inputs:** {}",
            report::summary(&diff.summary)
        )?),
        (Format::Terminal, true) => Ok(writeln!(out, "{}", report::summary(&diff.summary))?),
        (Format::Markdown, false) => Ok(report::markdown(out, diff)?),
        (Format::Terminal, false) => Ok(report::terminal(out, diff, use_color())?),
    }
}

/// Follows <https://no-color.org>.
fn use_color() -> bool {
    io::stdout().is_terminal() && env::var_os("NO_COLOR").is_none_or(|value| value.is_empty())
}

fn write_json(out: &mut impl Write, value: &impl Serialize) -> Result<()> {
    let json = serde_json::to_string_pretty(value).map_err(Error::Serialize)?;
    Ok(writeln!(out, "{json}")?)
}
