//! gix-based helpers the CLI also needs.

use crate::{open, other};
use std::path::Path;
use withsay_core::ProbeError;

/// Short name of the current branch; None when detached (or not a repository).
pub fn current_branch(repo_root: &Path) -> Option<String> {
    let name = open(repo_root).ok()?.head_name().ok()??;
    name.as_bstr()
        .to_string()
        .strip_prefix("refs/heads/")
        .map(str::to_string)
}

/// [v0.3] (sha, full message, committer time RFC 3339), newest first, for commits in
/// from..=HEAD (all of HEAD's history if `from` is None, max 500).
pub fn commit_messages(
    repo_root: &Path,
    from: Option<&str>,
) -> Result<Vec<(String, String, String)>, ProbeError> {
    let repo = open(repo_root)?;
    let head = repo
        .head_id()
        .map_err(|_| ProbeError::Unresolved("HEAD".into()))?;
    // `from` itself is included, so hide its parents.
    let hidden: Vec<gix::ObjectId> = match from {
        Some(spec) => {
            let id = repo
                .rev_parse_single(spec)
                .map_err(|_| ProbeError::Unresolved(crate::cap(spec)))?;
            let commit = repo.find_commit(id).map_err(other)?;
            commit.parent_ids().map(|p| p.detach()).collect()
        }
        None => Vec::new(),
    };
    let walk = repo
        .rev_walk([head.detach()])
        .with_hidden(hidden)
        .sorting(gix::revision::walk::Sorting::ByCommitTime(
            Default::default(),
        ))
        .all()
        .map_err(other)?;
    let mut out = Vec::new();
    for info in walk.take(500) {
        let commit = info.map_err(other)?.object().map_err(other)?;
        let message = commit.message_raw_sloppy().to_string();
        let seconds = commit.time().map_err(other)?.seconds;
        let time = time::OffsetDateTime::from_unix_timestamp(seconds)
            .ok()
            .and_then(|t| {
                t.format(&time::format_description::well_known::Rfc3339)
                    .ok()
            })
            .unwrap_or_default();
        out.push((commit.id.to_string(), message, time));
    }
    Ok(out)
}

/// "owner/repo" from the `origin` URL when it is a github.com remote.
pub fn github_slug(repo_root: &Path) -> Option<String> {
    let repo = open(repo_root).ok()?;
    let url = repo.config_snapshot().string("remote.origin.url")?;
    slug_from_url(&url.to_string())
}

/// Accepts `https://github.com/o/r(.git)`, `git@github.com:o/r(.git)`, `ssh://git@github.com/o/r`.
pub(crate) fn slug_from_url(url: &str) -> Option<String> {
    let rest = url.strip_prefix("git@github.com:").or_else(|| {
        let after_scheme = url.split_once("://")?.1;
        let (host, path) = after_scheme.split_once('/')?;
        let host = host.rsplit('@').next()?;
        (host == "github.com" || host == "www.github.com").then_some(path)
    })?;
    let rest = rest.trim_end_matches('/');
    let rest = rest.strip_suffix(".git").unwrap_or(rest);
    let (owner, name) = rest.split_once('/')?;
    let ok = |s: &str| {
        !s.is_empty()
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
    };
    (ok(owner) && ok(name)).then(|| format!("{owner}/{name}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugs() {
        for u in [
            "https://github.com/acme/app.git",
            "https://github.com/acme/app",
            "https://token@github.com/acme/app/",
            "git@github.com:acme/app.git",
            "ssh://git@github.com/acme/app.git",
        ] {
            assert_eq!(slug_from_url(u).as_deref(), Some("acme/app"), "{u}");
        }
        for u in [
            "https://gitlab.com/acme/app.git",
            "/tmp/origin.git",
            "https://github.com/acme",
            "https://github.com/acme/app/extra",
            "https://evilgithub.com/a/b",
        ] {
            assert_eq!(slug_from_url(u), None, "{u}");
        }
    }
}
