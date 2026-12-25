//! Where a locked input comes from, and how to link to it.

use serde_json::{Map, Value};

use crate::lock::Node;

/// Long enough to stay unambiguous in a repository the size of nixpkgs, where
/// GitHub can reject a 7-digit prefix.
const LINK_REV_LEN: usize = 12;

const GITHUB: &str = "github.com";

/// A repository on a host that can compare two revisions.
#[derive(Debug, Clone)]
pub enum Forge {
    GitHub {
        host: String,
        owner: String,
        repo: String,
    },
    GitLab {
        host: String,
        project: String,
    },
}

fn text<'a>(attrs: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    attrs.get(key)?.as_str()
}

impl Node {
    pub fn rev(&self) -> Option<&str> {
        text(&self.locked, "rev")
    }

    pub fn nar_hash(&self) -> Option<&str> {
        text(&self.locked, "narHash")
    }

    pub fn last_modified(&self) -> Option<i64> {
        self.locked.get("lastModified")?.as_i64()
    }

    /// Branch or tag the input tracks.
    pub fn reference(&self) -> Option<&str> {
        text(&self.original, "ref").or_else(|| text(&self.locked, "ref"))
    }

    /// The input without its revision, close to flake URL syntax.
    pub fn source(&self) -> String {
        let locked = |key| text(&self.locked, key).unwrap_or("?");
        let kind = locked("type");
        match kind {
            "github" | "gitlab" | "sourcehut" => {
                let owner = locked("owner").replace("%2F", "/");
                let host = match text(&self.locked, "host") {
                    Some(host) => format!("?host={host}"),
                    None => String::new(),
                };
                format!("{kind}:{owner}/{}{host}", locked("repo"))
            }
            "git" | "hg" => {
                let url = locked("url");
                if url.starts_with(&format!("{kind}+")) {
                    url.into()
                } else {
                    format!("{kind}+{url}")
                }
            }
            "path" => format!("path:{}", locked("path")),
            // The locked URL often carries the version, so the requested URL
            // is the one that identifies the input.
            "tarball" | "file" => text(&self.original, "url")
                .unwrap_or_else(|| locked("url"))
                .into(),
            _ => kind.into(),
        }
    }

    pub fn forge(&self) -> Option<Forge> {
        let locked = |key| text(&self.locked, key);
        let host = |default: &str| locked("host").unwrap_or(default).to_owned();
        match locked("type")? {
            "github" => Some(Forge::GitHub {
                host: host(GITHUB),
                owner: locked("owner")?.into(),
                repo: locked("repo")?.into(),
            }),
            "gitlab" => Some(Forge::GitLab {
                host: host("gitlab.com"),
                project: format!(
                    "{}/{}",
                    locked("owner")?.replace("%2F", "/"),
                    locked("repo")?
                ),
            }),
            "git" => Forge::from_git_url(locked("url")?),
            _ => None,
        }
    }
}

impl Forge {
    /// Recognizes `git` inputs that live on github.com or gitlab.com.
    fn from_git_url(url: &str) -> Option<Self> {
        let url = url.strip_prefix("git+").unwrap_or(url);
        let (_, rest) = url.split_once("://")?;
        let rest = rest.split(['?', '#']).next()?;
        let (authority, path) = rest.split_once('/')?;
        let host = authority.rsplit('@').next()?;
        let path = path.trim_end_matches('/');
        let path = path.strip_suffix(".git").unwrap_or(path);
        let (owner, repo) = path.split_once('/')?;
        match host {
            GITHUB if !repo.contains('/') => Some(Self::GitHub {
                host: host.into(),
                owner: owner.into(),
                repo: repo.into(),
            }),
            "gitlab.com" => Some(Self::GitLab {
                host: host.into(),
                project: path.into(),
            }),
            _ => None,
        }
    }

    fn base_url(&self) -> Option<String> {
        let (host, path) = match self {
            Self::GitHub { host, owner, repo } => (host, format!("{owner}/{repo}")),
            Self::GitLab { host, project } => (host, project.clone()),
        };
        let valid = !host.is_empty()
            && host
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || ".-:".contains(c));
        valid.then(|| format!("https://{host}/{}", encode_path(&path)))
    }

    fn same_repository(&self, other: &Self) -> bool {
        // Both hosts ignore case in repository names.
        match (self.base_url(), other.base_url()) {
            (Some(a), Some(b)) => a.eq_ignore_ascii_case(&b),
            _ => false,
        }
    }

    /// `owner/repo` if this is a public GitHub repository. Never true for
    /// other hosts, which must not receive the user's GitHub token.
    pub fn github_slug(&self) -> Option<String> {
        match self {
            Self::GitHub { host, owner, repo } if host == GITHUB => {
                Some(encode_path(&format!("{owner}/{repo}")))
            }
            _ => None,
        }
    }
}

/// Two revisions of one repository.
#[derive(Debug, Clone)]
pub struct Comparison {
    pub forge: Forge,
    pub old: String,
    pub new: String,
}

impl Comparison {
    pub fn between(old: &Node, new: &Node) -> Option<Self> {
        let (old_rev, new_rev) = (hex(old.rev()?)?, hex(new.rev()?)?);
        let forge = new.forge()?;
        (old_rev != new_rev && old.forge()?.same_repository(&forge)).then(|| Self {
            forge,
            old: old_rev.into(),
            new: new_rev.into(),
        })
    }

    pub fn url(&self) -> Option<String> {
        let base = self.forge.base_url()?;
        let route = match self.forge {
            Forge::GitHub { .. } => "compare",
            Forge::GitLab { .. } => "-/compare",
        };
        let (old, new) = (
            prefix(&self.old, LINK_REV_LEN),
            prefix(&self.new, LINK_REV_LEN),
        );
        Some(format!("{base}/{route}/{old}...{new}"))
    }
}

fn hex(rev: &str) -> Option<&str> {
    (!rev.is_empty() && rev.bytes().all(|b| b.is_ascii_hexdigit())).then_some(rev)
}

/// The first `len` characters.
pub fn prefix(text: &str, len: usize) -> &str {
    text.char_indices()
        .nth(len)
        .map_or(text, |(end, _)| &text[..end])
}

/// Lock files are untrusted: nothing in a name may end the link early.
fn encode_path(path: &str) -> String {
    let mut encoded = String::new();
    for byte in path.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~/".contains(&byte) {
            encoded.push(char::from(byte));
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    encoded
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const OLD: &str = "1111111111111111111111111111111111111111";
    const NEW: &str = "2222222222222222222222222222222222222222";

    fn node(mut locked: Value, rev: &str) -> Node {
        locked["rev"] = rev.into();
        Node {
            locked: locked.as_object().unwrap().clone(),
            original: Map::new(),
        }
    }

    fn url(locked: Value) -> Option<String> {
        Comparison::between(&node(locked.clone(), OLD), &node(locked, NEW))?.url()
    }

    #[test]
    fn compare_urls_per_source() {
        let range = "111111111111...222222222222";
        for (locked, base) in [
            (
                json!({"type": "github", "owner": "NixOS", "repo": "nixpkgs"}),
                "https://github.com/NixOS/nixpkgs/compare",
            ),
            (
                json!({"type": "github", "owner": "a", "repo": "b", "host": "git.corp.example"}),
                "https://git.corp.example/a/b/compare",
            ),
            (
                json!({"type": "gitlab", "owner": "group%2Fsub", "repo": "b"}),
                "https://gitlab.com/group/sub/b/-/compare",
            ),
            (
                json!({"type": "gitlab", "owner": "a", "repo": "b", "host": "gitlab.gnome.org"}),
                "https://gitlab.gnome.org/a/b/-/compare",
            ),
            (
                json!({"type": "git", "url": "ssh://git@github.com/a/b.git"}),
                "https://github.com/a/b/compare",
            ),
            (
                json!({"type": "git", "url": "https://gitlab.com/a/sub/b.git?ref=x"}),
                "https://gitlab.com/a/sub/b/-/compare",
            ),
        ] {
            assert_eq!(url(locked), Some(format!("{base}/{range}")));
        }
    }

    #[test]
    fn sources_that_cannot_compare_have_no_url() {
        for locked in [
            json!({"type": "sourcehut", "owner": "~a", "repo": "b"}),
            json!({"type": "git", "url": "https://git.example.org/a/b"}),
            json!({"type": "git", "url": "file:///srv/a/b"}),
            json!({"type": "path", "path": "/srv/a"}),
            json!({"type": "tarball", "url": "https://github.com/a/b.tar.gz"}),
            json!({"type": "github", "owner": "a", "repo": "b", "host": "evil)/x"}),
        ] {
            assert_eq!(url(locked.clone()), None, "{locked}");
        }
    }

    #[test]
    fn different_repositories_are_not_compared() {
        let github = |owner: &str| json!({"type": "github", "owner": owner, "repo": "nixpkgs"});
        let between = |a: &str, b: &str, rev| {
            Comparison::between(&node(github(a), OLD), &node(github(b), rev)).is_some()
        };
        assert!(between("NixOS", "nixos", NEW));
        assert!(!between("NixOS", "fork", NEW));
        assert!(!between("NixOS", "NixOS", OLD));
        assert!(!between("NixOS", "NixOS", "main)"));
    }

    #[test]
    fn hostile_names_are_encoded() {
        let locked = json!({"type": "github", "owner": "a) [x](http://evil", "repo": "b"});
        let url = url(locked).unwrap();
        assert!(!url.contains([')', '(', ' ', '[']), "{url}");
    }

    #[test]
    fn only_github_com_gets_a_slug() {
        let slug = |host: &str| {
            let locked = json!({"type": "github", "owner": "a", "repo": "b", "host": host});
            node(locked, OLD).forge().unwrap().github_slug()
        };
        assert_eq!(slug("github.com"), Some("a/b".into()));
        assert_eq!(slug("evil.example"), None);
    }

    #[test]
    fn source_labels() {
        let label = |locked| node(locked, OLD).source();
        assert_eq!(
            label(json!({"type": "sourcehut", "owner": "~a", "repo": "b"})),
            "sourcehut:~a/b"
        );
        assert_eq!(
            label(json!({"type": "git", "url": "https://x.org/a"})),
            "git+https://x.org/a"
        );
        assert_eq!(
            label(json!({"type": "path", "path": "./sub"})),
            "path:./sub"
        );
        assert_eq!(label(json!({"type": "future"})), "future");
    }

    #[test]
    fn prefixes_respect_character_boundaries() {
        assert_eq!(prefix("abc", 7), "abc");
        assert_eq!(prefix("ñandú", 2), "ña");
    }
}
