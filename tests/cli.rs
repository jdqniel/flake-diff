//! Runs the real binary on saved locks, in temporary Git repositories and
//! against a local stand-in for the GitHub API.

use std::{
    fs,
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    path::Path,
    process::{Command, Output},
    sync::{Arc, Mutex},
    thread,
};

use serde_json::{Value, json};
use tempfile::TempDir;

fn fixture(name: &str) -> String {
    format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"))
}

fn command(args: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_flake-diff"));
    command.args(args).env_remove("GITHUB_TOKEN");
    command
}

fn stdout(command: &mut Command) -> String {
    let output = command.output().unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    String::from_utf8(output.stdout).unwrap()
}

fn on_fixtures(flags: &[&str]) -> Command {
    let mut command = command(flags);
    command.args([fixture("old.lock"), fixture("new.lock")]);
    command
}

fn json_of(command: &mut Command) -> Value {
    serde_json::from_str(&stdout(command.args(["--format", "json"]))).unwrap()
}

fn change<'a>(report: &'a Value, input: &str) -> &'a Value {
    let changes = report["changes"].as_array().unwrap();
    changes.iter().find(|c| c["input"] == input).unwrap()
}

fn failure(output: &Output) -> String {
    assert_eq!(output.status.code(), Some(1));
    String::from_utf8(output.stderr.clone()).unwrap()
}

#[test]
fn json_reports_every_kind_of_change() {
    let report = json_of(&mut on_fixtures(&[]));
    assert_eq!(
        report["summary"],
        json!({"added": 2, "removed": 1, "updated": 7, "unchanged": 6})
    );
    let inputs: Vec<_> = report["changes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| (c["input"].as_str().unwrap(), c["status"].as_str().unwrap()))
        .collect();
    // sops-nix/nixpkgs only moved from node nixpkgs_2 to nixpkgs_3.
    assert_eq!(
        inputs,
        [
            ("channel", "updated"),
            ("disko", "added"),
            ("gnome-shell", "updated"),
            ("home-manager", "updated"),
            ("nix-darwin", "updated"),
            ("nixpkgs", "updated"),
            ("overlays", "updated"),
            ("private", "updated"),
            ("wiki", "removed"),
            ("disko/nixpkgs", "added"),
        ]
    );

    let nixpkgs = change(&report, "nixpkgs");
    assert_eq!(nixpkgs["delta_seconds"], 14 * 86_400);
    assert_eq!(nixpkgs["old"]["date"], "2026-11-13");
    assert_eq!(nixpkgs["new"]["ref"], "nixos-unstable");
    let short = |side: &str| nixpkgs[side]["rev"].as_str().unwrap()[..12].to_owned();
    assert_eq!(
        nixpkgs["compare_url"],
        format!(
            "https://github.com/NixOS/nixpkgs/compare/{}...{}",
            short("old"),
            short("new")
        )
    );
    assert_eq!(change(&report, "disko/nixpkgs")["direct"], false);
    assert_eq!(change(&report, "overlays")["new"]["rev"], Value::Null);
    for input in ["channel", "overlays", "private"] {
        assert_eq!(change(&report, input)["compare_url"], Value::Null);
    }
}

#[test]
fn markdown_is_a_table_with_links() {
    let report = stdout(&mut on_fixtures(&["--format", "markdown"]));
    let expected = fs::read_to_string(fixture("report.md")).unwrap();
    assert_eq!(report, expected);
}

#[test]
fn terminal_is_plain_when_piped() {
    let report = stdout(&mut on_fixtures(&[]));
    assert!(!report.contains('\x1b'));
    assert!(report.contains("7 updated, 2 added, 1 removed, 6 unchanged"));
    assert!(report.contains("\n~ nixpkgs  github:NixOS/nixpkgs\n"));
    assert!(report.contains("(2026-11-13) → "));
    assert!(report.contains("  +14 days\n"));
    assert!(report.contains("ref nix-darwin-26.05 → nix-darwin-26.11"));
}

#[test]
fn summary_only_prints_one_line() {
    let counts = "7 updated, 2 added, 1 removed, 6 unchanged";
    assert_eq!(
        stdout(&mut on_fixtures(&["--summary-only"])),
        format!("{counts}\n")
    );
    assert_eq!(
        stdout(&mut on_fixtures(&["--summary-only", "--format=markdown"])),
        format!("**Flake inputs:** {counts}\n")
    );
    let report = json_of(&mut on_fixtures(&["--summary-only"]));
    assert_eq!(report["summary"]["updated"], 7);
    assert_eq!(report.get("changes"), None);
}

#[test]
fn exit_codes() {
    let code = |command: &mut Command| command.output().unwrap().status.code();
    let old = fixture("old.lock");
    assert_eq!(code(&mut on_fixtures(&[])), Some(0));
    assert_eq!(code(&mut on_fixtures(&["--exit-code"])), Some(2));
    assert_eq!(code(&mut command(&["--exit-code", &old, &old])), Some(0));
    assert_eq!(code(&mut command(&["--no-such-flag"])), Some(1));
    assert_eq!(code(&mut command(&["--head", "HEAD"])), Some(1));
    assert_eq!(code(&mut command(&["--help"])), Some(0));
}

#[test]
fn unreadable_locks_are_errors() {
    let run = |args: &[&str]| failure(&command(args).output().unwrap());
    let old = fixture("old.lock");
    assert!(run(&["missing.lock", &old]).contains("cannot read missing.lock"));
    assert!(run(&[&fixture("report.md"), &old]).contains("is not a valid flake.lock"));
}

struct Repo(TempDir);

impl Repo {
    fn new() -> Self {
        let repo = Self(TempDir::new().unwrap());
        repo.git(&["init", "-q", "-b", "main"]);
        repo
    }

    fn path(&self) -> &Path {
        self.0.path()
    }

    fn isolate<'a>(&self, command: &'a mut Command) -> &'a mut Command {
        command
            .current_dir(self.path())
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .env_remove("GIT_INDEX_FILE")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
    }

    fn git(&self, args: &[&str]) {
        let mut git = Command::new("git");
        git.args(["-c", "user.name=t", "-c", "user.email=t@example.org"]);
        let status = self.isolate(git.args(args)).status().unwrap();
        assert!(status.success(), "git {args:?}");
    }

    fn write(&self, name: &str, path: &str) {
        fs::copy(fixture(name), self.path().join(path)).unwrap();
    }

    fn commit(&self, message: &str) {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-q", "--allow-empty", "-m", message]);
    }

    fn run(&self, args: &[&str]) -> Command {
        let mut command = command(args);
        self.isolate(&mut command);
        command
    }

    /// Labels and number of updates.
    fn compare(&self, args: &[&str]) -> (String, String, u64) {
        let report = json_of(&mut self.run(args));
        let label = |side: &str| report[side].as_str().unwrap().to_owned();
        let updated = report["summary"]["updated"].as_u64().unwrap();
        (label("old"), label("new"), updated)
    }
}

fn expected(old: &str, new: &str, updated: u64) -> (String, String, u64) {
    (old.into(), new.into(), updated)
}

#[test]
fn default_comparison_follows_the_working_tree() {
    let repo = Repo::new();
    repo.write("old.lock", "flake.lock");
    repo.commit("old");
    // The first commit has no parent, so every input is new.
    let report = json_of(&mut repo.run(&[]));
    assert_eq!(report["summary"]["added"], 14);

    repo.write("new.lock", "flake.lock");
    assert_eq!(repo.compare(&[]), expected("HEAD", "working tree", 7));
    repo.commit("new");
    assert_eq!(repo.compare(&[]), expected("HEAD~1", "HEAD", 7));
    repo.commit("unrelated");
    assert_eq!(repo.compare(&[]), expected("HEAD~1", "HEAD", 0));
}

#[test]
fn refs_can_be_compared() {
    let repo = Repo::new();
    repo.commit("no lock yet");
    repo.git(&["tag", "empty"]);
    repo.write("old.lock", "flake.lock");
    repo.commit("old");
    repo.git(&["switch", "-q", "-c", "update"]);
    repo.write("new.lock", "flake.lock");
    repo.commit("new");

    assert_eq!(
        repo.compare(&["--base", "main", "--head", "HEAD"]),
        expected("main", "HEAD", 7)
    );
    assert_eq!(
        repo.compare(&["--base", "main"]),
        expected("main", "working tree", 7)
    );
    let added = json_of(&mut repo.run(&["--base", "empty", "--head", "main"]));
    assert_eq!(added["summary"]["added"], 14);

    let error = |args: &[&str]| failure(&repo.run(args).output().unwrap());
    assert!(error(&["--base", "nope"]).contains("cannot resolve `nope`"));
    assert!(error(&["--base=--help"]).contains("cannot resolve `--help`"));
    assert!(error(&["--base", "empty", "--head", "empty"]).contains("exists in neither"));
}

#[test]
fn locks_in_subdirectories_are_found() {
    let repo = Repo::new();
    fs::create_dir(repo.path().join("sub")).unwrap();
    repo.write("old.lock", "sub/flake.lock");
    repo.commit("old");
    repo.write("new.lock", "sub/flake.lock");
    let labels = expected("HEAD", "working tree", 7);
    assert_eq!(repo.compare(&["--path", "sub/flake.lock"]), labels);
    let mut inside = repo.run(&[]);
    let report = json_of(inside.current_dir(repo.path().join("sub")));
    assert_eq!(report["summary"]["updated"], 7);
}

#[test]
fn shallow_clones_and_missing_repositories_are_explained() {
    let repo = Repo::new();
    repo.write("old.lock", "flake.lock");
    repo.commit("old");
    repo.write("new.lock", "flake.lock");
    repo.commit("new");
    let source = format!("file://{}", repo.path().display());
    repo.git(&["clone", "-q", "--depth", "1", &source, "clone"]);
    let mut shallow = repo.run(&[]);
    let output = shallow.current_dir(repo.path().join("clone")).output();
    assert!(failure(&output.unwrap()).contains("shallow clone"));

    let empty = TempDir::new().unwrap();
    let mut outside = repo.run(&[]);
    outside.current_dir(empty.path());
    assert!(failure(&outside.output().unwrap()).contains("not a git repository"));
}

/// Serves `respond(request line)` and records every request with its headers.
fn github(
    respond: impl Fn(&str) -> (&'static str, Value) + Send + 'static,
) -> (String, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let requests = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&requests);
    thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let request: Vec<String> = BufReader::new(&stream)
                .lines()
                .map(Result::unwrap)
                .take_while(|line| !line.is_empty())
                .collect();
            let (status, body) = respond(&request[0]);
            log.lock().unwrap().push(request.join("\n"));
            let body = body.to_string();
            write!(
                stream,
                "HTTP/1.1 {status}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
        }
    });
    (address, requests)
}

fn commit(number: usize) -> Value {
    json!({
        "sha": format!("{number:040x}"),
        "author": {"login": "octocat"},
        "commit": {"message": format!("change {number}\n\nbody"), "author": {"name": "Octo"}}
    })
}

#[test]
fn fetched_commits_are_the_newest_across_pages() {
    // 205 commits, served from oldest to newest like GitHub does.
    let (api, requests) = github(|request| {
        let first = if request.contains("page=3") {
            200
        } else if request.contains("page=2") {
            100
        } else {
            0
        };
        let commits: Vec<_> = (first..205).take(100).map(|n| commit(n + 1)).collect();
        (
            "200 OK",
            json!({"ahead_by": 205, "behind_by": 0, "commits": commits}),
        )
    });
    let mut run = on_fixtures(&["--fetch-commits", "--max-commits", "7"]);
    run.env("FLAKE_DIFF_GITHUB_API", api)
        .env("GITHUB_TOKEN", "secret");
    let report = json_of(&mut run);

    let commits = &change(&report, "nixpkgs")["commits"];
    assert_eq!(commits["ahead"], 205);
    let titles: Vec<_> = commits["latest"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["title"].as_str().unwrap())
        .collect();
    assert_eq!(
        titles,
        [205, 204, 203, 202, 201, 200, 199].map(|n| format!("change {n}"))
    );
    assert_eq!(commits["latest"][0]["author"], "octocat");
    // GitLab, git, path and tarball inputs are never looked up.
    assert_eq!(change(&report, "gnome-shell").get("commits"), None);
    let requests = requests.lock().unwrap();
    assert_eq!(requests.len(), 9);
    assert!(requests.iter().all(|request| {
        request
            .to_lowercase()
            .contains("authorization: bearer secret")
    }));
}

#[test]
fn a_rate_limit_stops_requests_but_not_the_report() {
    let (api, requests) = github(|_| ("429 Too Many Requests", json!({})));
    let mut run = on_fixtures(&["--fetch-commits", "--format", "markdown"]);
    let report = stdout(run.env("FLAKE_DIFF_GITHUB_API", api));
    assert_eq!(report.matches("GitHub rate limit reached").count(), 3);
    assert!(report.contains("[compare](https://github.com/NixOS/nixpkgs/compare/"));
    assert_eq!(requests.lock().unwrap().len(), 1);
}

#[test]
fn a_missing_range_only_affects_its_input() {
    let (api, _) = github(|request| {
        if request.contains("nixpkgs") {
            ("404 Not Found", json!({}))
        } else {
            (
                "200 OK",
                json!({"ahead_by": 1, "behind_by": 0, "commits": [commit(1)]}),
            )
        }
    });
    let mut run = on_fixtures(&["--fetch-commits"]);
    let report = json_of(run.env("FLAKE_DIFF_GITHUB_API", api));
    let nixpkgs = change(&report, "nixpkgs");
    assert!(
        nixpkgs["commits_error"]
            .as_str()
            .unwrap()
            .contains("does not know this range")
    );
    assert_eq!(change(&report, "home-manager")["commits"]["ahead"], 1);
}

#[test]
fn being_offline_does_not_stop_the_report() {
    // Bound and dropped, so nothing listens there.
    let address = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap();
    let mut run = on_fixtures(&["--fetch-commits"]);
    let report = stdout(run.env("FLAKE_DIFF_GITHUB_API", format!("http://{address}")));
    assert!(report.contains("commits unavailable: cannot reach GitHub"));
    assert!(report.contains("+14 days"));
}
