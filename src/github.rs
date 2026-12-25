//! Commit titles from the GitHub compare API. Nothing else uses the network.

use std::{collections::HashMap, env, sync::Arc, time::Duration};

use serde::{Deserialize, Serialize};
use ureq::{Agent, config::RedirectAuthHeaders, http::StatusCode, tls::TlsConfig};

use crate::{diff::Diff, source::Comparison};

const API: &str = "https://api.github.com";
/// Overrides the API address, for proxies and tests.
const API_VARIABLE: &str = "FLAKE_DIFF_GITHUB_API";
const TIMEOUT: Duration = Duration::from_secs(20);
const PAGE_SIZE: usize = 100;
/// The first page also carries up to 300 file patches.
const MAX_RESPONSE_BYTES: u64 = 64 * 1024 * 1024;

#[derive(Debug, Clone, Serialize)]
pub struct Commits {
    /// Commits in the new revision that the old one lacks.
    pub ahead: usize,
    /// Commits in the old revision that the new one lacks. Not zero after a
    /// downgrade or a force push.
    pub behind: usize,
    /// The newest of the `ahead` commits, newest first.
    pub latest: Vec<Commit>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Commit {
    pub rev: String,
    pub title: String,
    pub author: String,
}

#[derive(Debug, Clone, thiserror::Error)]
enum FetchError {
    #[error("GitHub rate limit reached; set GITHUB_TOKEN to raise it")]
    RateLimited,
    #[error("GitHub rejected GITHUB_TOKEN")]
    BadToken,
    #[error("cannot reach GitHub: {0}")]
    Offline(String),
    #[error("GitHub does not know this range (private repository or rewritten history?)")]
    NotFound,
    #[error("GitHub answered {0}")]
    Status(StatusCode),
    #[error("unexpected answer from GitHub: {0}")]
    Format(String),
}

impl FetchError {
    /// Whether every other request would fail the same way.
    fn is_global(&self) -> bool {
        matches!(self, Self::RateLimited | Self::BadToken | Self::Offline(_))
    }
}

#[derive(Deserialize)]
struct Page {
    ahead_by: usize,
    behind_by: usize,
    commits: Vec<RawCommit>,
}

#[derive(Deserialize)]
struct RawCommit {
    sha: String,
    commit: RawDetails,
    author: Option<RawUser>,
}

#[derive(Deserialize)]
struct RawDetails {
    message: String,
    author: Option<RawAuthor>,
}

#[derive(Deserialize)]
struct RawAuthor {
    name: String,
}

#[derive(Deserialize)]
struct RawUser {
    /// Missing in the `{}` that GitHub sends for some deleted accounts.
    login: Option<String>,
}

impl From<RawCommit> for Commit {
    fn from(raw: RawCommit) -> Self {
        let login = raw.author.and_then(|user| user.login);
        let name = || raw.commit.author.map(|author| author.name);
        Self {
            rev: raw.sha,
            title: raw.commit.message.lines().next().unwrap_or("").into(),
            author: login.or_else(name).unwrap_or_else(|| "unknown".into()),
        }
    }
}

/// Adds commits to every change on github.com. A failure is recorded on the
/// change and never stops the report.
pub fn fetch_commits(diff: &mut Diff, max: usize) {
    let client = Client::from_env();
    let mut cache: HashMap<String, Result<Commits, FetchError>> = HashMap::new();
    let mut outage: Option<FetchError> = None;
    for change in &mut diff.changes {
        let Some(route) = change.comparison.as_ref().and_then(route) else {
            continue;
        };
        let result = match (cache.get(&route), &outage) {
            (Some(known), _) => known.clone(),
            (None, Some(error)) => Err(error.clone()),
            (None, None) => {
                let result = client.commits(&route, max);
                cache.insert(route, result.clone());
                result
            }
        };
        match result {
            Ok(commits) => change.commits = Some(commits),
            Err(error) => {
                change.commits_error = Some(error.to_string());
                if error.is_global() {
                    outage = Some(error);
                }
            }
        }
    }
}

fn route(comparison: &Comparison) -> Option<String> {
    let slug = comparison.forge.github_slug()?;
    let Comparison { old, new, .. } = comparison;
    Some(format!("/repos/{slug}/compare/{old}...{new}"))
}

struct Client {
    agent: Agent,
    api: String,
    token: Option<String>,
}

impl Client {
    fn from_env() -> Self {
        let variable = |name| env::var(name).ok().filter(|value| !value.is_empty());
        // Deprecated for lacking post-quantum key exchange. That protects
        // traffic worth storing for decades, unlike commit titles and
        // revocable tokens, and the alternative is a slow C build.
        #[allow(deprecated)]
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let tls = TlsConfig::builder()
            .unversioned_rustls_crypto_provider(provider)
            .build();
        Self {
            agent: Agent::config_builder()
                .tls_config(tls)
                .timeout_global(Some(TIMEOUT))
                .http_status_as_error(false)
                // Renamed repositories redirect within the API.
                .redirect_auth_headers(RedirectAuthHeaders::SameHost)
                .user_agent(concat!("flake-diff/", env!("CARGO_PKG_VERSION")))
                .build()
                .into(),
            api: variable(API_VARIABLE).unwrap_or_else(|| API.into()),
            token: variable("GITHUB_TOKEN"),
        }
    }

    fn commits(&self, route: &str, max: usize) -> Result<Commits, FetchError> {
        let first = self.page(route, 1)?;
        let wanted = max.min(first.ahead_by);
        // Pages run from oldest to newest, so read them from the end.
        let mut latest: Vec<Commit> = Vec::new();
        let mut number = first.ahead_by.div_ceil(PAGE_SIZE);
        while number > 1 && latest.len() < wanted {
            let page = self.page(route, number)?;
            latest.extend(page.commits.into_iter().rev().map(Commit::from));
            number -= 1;
        }
        if latest.len() < wanted {
            latest.extend(first.commits.into_iter().rev().map(Commit::from));
        }
        latest.truncate(wanted);
        Ok(Commits {
            ahead: first.ahead_by,
            behind: first.behind_by,
            latest,
        })
    }

    fn page(&self, route: &str, number: usize) -> Result<Page, FetchError> {
        let url = format!("{}{route}?per_page={PAGE_SIZE}&page={number}", self.api);
        let mut request = self
            .agent
            .get(url)
            .header("Accept", "application/vnd.github+json")
            .header("X-GitHub-Api-Version", "2022-11-28");
        if let Some(token) = &self.token {
            request = request.header("Authorization", format!("Bearer {token}"));
        }
        let mut response = request
            .call()
            .map_err(|error| FetchError::Offline(error.to_string()))?;
        let exhausted = response.headers().contains_key("retry-after")
            || response
                .headers()
                .get("x-ratelimit-remaining")
                .is_some_and(|left| left == "0");
        match response.status() {
            StatusCode::OK => response
                .body_mut()
                .with_config()
                .limit(MAX_RESPONSE_BYTES)
                .read_json()
                .map_err(|error| FetchError::Format(error.to_string())),
            StatusCode::TOO_MANY_REQUESTS => Err(FetchError::RateLimited),
            StatusCode::FORBIDDEN if exhausted => Err(FetchError::RateLimited),
            StatusCode::UNAUTHORIZED => Err(FetchError::BadToken),
            StatusCode::NOT_FOUND => Err(FetchError::NotFound),
            status => Err(FetchError::Status(status)),
        }
    }
}
