//! [v0.2] GitHub probes (github.pull, github.checks) over `ureq`, with an ETag cache.

use crate::git_probes::timed;
use crate::{cap, gitread, open, other, remaining, run_cmd};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;
use withsay_core::{
    Claim, ClaimType, Config, Cost, Env, Observation, Observed, Probe, ProbeCtx, ProbeError,
};

const DEFAULT_API: &str = "https://api.github.com";
const POLL: Duration = Duration::from_secs(20);

/// GET {base}{path} with the ETag cache. base = $WITHSAY_GITHUB_API or https://api.github.com.
/// 200, 304 (cached body) and 404 are returned; anything else is `ProbeError::Other`.
pub fn get(path: &str, ctx: &ProbeCtx, env: &Env) -> Result<(u16, Value, bool), ProbeError> {
    if ctx.offline {
        return Err(ProbeError::Offline);
    }
    let base = env.get("WITHSAY_GITHUB_API").unwrap_or(DEFAULT_API);
    let url = format!("{}{path}", base.trim_end_matches('/'));
    let t = remaining(ctx.deadline).min(Duration::from_secs(15));
    if t.is_zero() {
        return Err(ProbeError::Timeout);
    }
    let token = token_within(ctx.config, env, t.min(Duration::from_secs(5)));
    let cache_file = cache_path(ctx, &url);
    let cached: Option<Value> = cache_file
        .as_ref()
        .and_then(|p| std::fs::read(p).ok())
        .and_then(|b| serde_json::from_slice(&b).ok());
    let agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(t))
        .build()
        .new_agent();
    let mut req = agent
        .get(&url)
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .header("User-Agent", concat!("withsay/", env!("CARGO_PKG_VERSION")));
    if let Some(t) = &token {
        req = req.header("Authorization", format!("Bearer {t}"));
    }
    if let Some(etag) = cached.as_ref().and_then(|c| c["etag"].as_str()) {
        req = req.header("If-None-Match", etag);
    }
    let mut resp = req.call().map_err(|e| other(format!("github: {e}")))?;
    let status = resp.status().as_u16();
    let authenticated = token.is_some();
    match status {
        304 => match cached {
            Some(mut c) => Ok((200, c["body"].take(), authenticated)),
            None => Err(other("github: 304 without a cached body")),
        },
        200 | 404 => {
            let etag = resp
                .headers()
                .get("etag")
                .and_then(|v| v.to_str().ok())
                .map(str::to_string);
            let body: Value = match resp.body_mut().read_json() {
                Ok(b) => b,
                Err(_) if status == 404 => Value::Null,
                Err(e) => return Err(other(format!("github: {e}"))),
            };
            if let (200, Some(etag), Some(p)) = (status, etag, &cache_file) {
                // Best effort: a cache that cannot be written only costs a full response next time.
                let _ = std::fs::create_dir_all(p.parent().expect("cache dir")).and_then(|_| {
                    std::fs::write(p, json!({ "etag": etag, "body": body }).to_string())
                });
            }
            Ok((status, body, authenticated))
        }
        s => Err(other(format!("github: HTTP {s}"))),
    }
}

fn cache_path(ctx: &ProbeCtx, url: &str) -> Option<PathBuf> {
    let name = format!("{}.json", withsay_core::sha256_hex(url.as_bytes()));
    ctx.withsay_dir
        .map(|d| d.join("cache").join("github").join(name))
}

/// $GITHUB_TOKEN, else token_cmd, else `gh auth token`; None when all fail.
pub fn token(config: &Config, env: &Env) -> Option<String> {
    token_within(config, env, Duration::from_secs(5))
}

fn token_within(config: &Config, env: &Env, timeout: Duration) -> Option<String> {
    if let Some(t) = env
        .get("GITHUB_TOKEN")
        .map(str::trim)
        .filter(|t| !t.is_empty())
    {
        return Some(t.to_string());
    }
    let run = |argv: Vec<&str>| -> Option<String> {
        let (prog, args) = argv.split_first()?;
        let mut cmd = Command::new(prog);
        cmd.args(args);
        if let Some(p) = env.get("PATH") {
            cmd.env("PATH", p);
        } else if !prog.contains('/') {
            // Without an injected PATH, never search the real one (it would find a real `gh`).
            return None;
        }
        let (code, out) = run_cmd(&mut cmd, None, timeout).ok()?;
        let out = String::from_utf8_lossy(&out);
        let t = out.lines().next().unwrap_or("").trim().to_string();
        (code == Some(0) && !t.is_empty()).then_some(t)
    };
    config
        .probes
        .github
        .token_cmd
        .as_deref()
        .and_then(|c| run(c.split_whitespace().collect()))
        .or_else(|| run(vec!["gh", "auth", "token"]))
}

fn slug(ctx: &ProbeCtx) -> Result<String, ProbeError> {
    gitread::github_slug(ctx.repo_root)
        .ok_or_else(|| ProbeError::Unresolved("github remote".into()))
}

/// Percent-encode a query value (branch names may hold `#`, `&`, `+`, …).
fn encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'/' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

// ---------------------------------------------------------------- github.pull

/// Covers pr.open / pr.merge. Without a github.com `origin` it returns `Unresolved`
/// (the registry has no repository to check `github_slug` against).
pub struct GithubPull {
    pub env: Env,
}

impl Probe for GithubPull {
    fn kind(&self) -> &'static str {
        "github.pull"
    }
    fn covers(&self, claim: &Claim) -> bool {
        matches!(claim.claim_type, ClaimType::PrOpen | ClaimType::PrMerge)
    }
    fn cost(&self) -> Cost {
        Cost::Fast
    }
    fn observe(&self, claim: &Claim, ctx: &ProbeCtx) -> Result<Observation, ProbeError> {
        if ctx.offline {
            return Err(ProbeError::Offline);
        }
        timed(self.kind(), || {
            let slug = slug(ctx)?;
            let (path, list) = match claim.object.pr {
                Some(n) => (format!("/repos/{slug}/pulls/{n}"), false),
                None => {
                    let branch = gitread::current_branch(ctx.repo_root)
                        .ok_or_else(|| ProbeError::Unresolved("branch".into()))?;
                    let owner = slug.split('/').next().unwrap_or_default();
                    (
                        format!(
                            "/repos/{slug}/pulls?head={owner}:{}&state=all",
                            encode(&branch)
                        ),
                        true,
                    )
                }
            };
            let (status, body, authenticated) = get(&path, ctx, &self.env)?;
            let pull = match (status, list) {
                (404, _) => None,
                (_, true) => body.get(0).cloned(),
                (_, false) => Some(body),
            };
            // Only origin was asked; the PR may live on another remote (a fork's upstream).
            if pull.is_none() && open(ctx.repo_root)?.remote_names().len() > 1 {
                return Err(ProbeError::Unresolved(format!(
                    "no PR on {slug}; other remotes not checked"
                )));
            }
            let inputs = json!({ "slug": slug, "pr": claim.object.pr });
            Ok((
                inputs,
                pull_observed(claim.object.pr, pull.as_ref(), authenticated),
            ))
        })
    }
}

pub(crate) fn pull_observed(
    number: Option<u64>,
    pull: Option<&Value>,
    authenticated: bool,
) -> Observed {
    let Some(p) = pull else {
        return Observed::Pull {
            number,
            found: false,
            state: None,
            merged: None,
            head_sha: None,
            authenticated,
        };
    };
    Observed::Pull {
        number: p["number"].as_u64().or(number),
        found: true,
        state: p["state"].as_str().map(cap),
        // The list endpoint has no `merged`; `merged_at` says the same.
        merged: p["merged"]
            .as_bool()
            .or_else(|| p.get("merged_at").map(|m| !m.is_null())),
        head_sha: p["head"]["sha"].as_str().map(cap),
        authenticated,
    }
}

// ---------------------------------------------------------------- github.checks

/// Covers ci.pass; `Unresolved` without a github.com `origin` (see `GithubPull`).
pub struct GithubChecks {
    pub env: Env,
}

impl Probe for GithubChecks {
    fn kind(&self) -> &'static str {
        "github.checks"
    }
    fn covers(&self, claim: &Claim) -> bool {
        claim.claim_type == ClaimType::CiPass
    }
    fn cost(&self) -> Cost {
        Cost::Slow
    }
    fn observe(&self, _claim: &Claim, ctx: &ProbeCtx) -> Result<Observation, ProbeError> {
        if ctx.offline {
            return Err(ProbeError::Offline);
        }
        timed(self.kind(), || {
            let slug = slug(ctx)?;
            let sha = open(ctx.repo_root)?
                .head_id()
                .map_err(|_| ProbeError::Unresolved("HEAD".into()))?
                .to_string();
            let fetch = |path: String| -> Result<Value, ProbeError> {
                match get(&path, ctx, &self.env)? {
                    (404, ..) => Err(other("commit not on GitHub")),
                    (_, body, _) => Ok(body),
                }
            };
            loop {
                let runs = fetch(format!(
                    "/repos/{slug}/commits/{sha}/check-runs?per_page=100"
                ))?;
                let status = fetch(format!("/repos/{slug}/commits/{sha}/status"))?;
                let observed = ci_observed(&sha, &runs, &status);
                // shortcut: only the first page of check runs is read; unseen runs may have
                // failed, so a truncated list without a visible failure proves nothing.
                let listed = runs["check_runs"].as_array().map_or(0, Vec::len) as u64;
                let truncated = runs["total_count"].as_u64().unwrap_or(0) > listed;
                if truncated && matches!(observed, Observed::Ci { failed: 0, .. }) {
                    return Err(ProbeError::Unresolved(format!(
                        "only {listed} of {} check runs read",
                        runs["total_count"]
                    )));
                }
                let pending = matches!(observed, Observed::Ci { pending, .. } if pending > 0);
                if !pending || remaining(ctx.deadline) <= POLL {
                    return Ok((json!({ "slug": slug, "sha": sha }), observed));
                }
                std::thread::sleep(POLL);
            }
        })
    }
}

pub(crate) fn ci_observed(sha: &str, runs: &Value, status: &Value) -> Observed {
    let (mut succeeded, mut failed, mut pending) = (0, 0, 0);
    for run in runs["check_runs"].as_array().into_iter().flatten() {
        if run["status"].as_str() != Some("completed") {
            pending += 1;
            continue;
        }
        match run["conclusion"].as_str().unwrap_or("") {
            "success" | "neutral" | "skipped" => succeeded += 1,
            "failure" | "timed_out" | "cancelled" | "action_required" | "startup_failure" => {
                failed += 1
            }
            _ => {}
        }
    }
    let combined = (status["total_count"].as_u64().unwrap_or(0) > 0)
        .then(|| status["state"].as_str().map(cap))
        .flatten();
    Observed::Ci {
        sha: sha.to_string(),
        succeeded,
        failed,
        pending,
        combined,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pull_fields() {
        let single =
            json!({"number": 42, "state": "closed", "merged": true, "head": {"sha": "abc"}});
        assert_eq!(
            pull_observed(Some(42), Some(&single), true),
            Observed::Pull {
                number: Some(42),
                found: true,
                state: Some("closed".into()),
                merged: Some(true),
                head_sha: Some("abc".into()),
                authenticated: true
            }
        );
        let listed = json!({"number": 7, "state": "open", "merged_at": null, "head": {"sha": "d"}});
        let Observed::Pull { number, merged, .. } = pull_observed(None, Some(&listed), false)
        else {
            panic!()
        };
        assert_eq!((number, merged), (Some(7), Some(false)));
        let Observed::Pull {
            found,
            authenticated,
            ..
        } = pull_observed(Some(1), None, true)
        else {
            panic!()
        };
        assert!(!found && authenticated);
    }

    #[test]
    fn ci_counts() {
        let runs = json!({"total_count": 6, "check_runs": [
            {"status": "completed", "conclusion": "success"},
            {"status": "completed", "conclusion": "skipped"},
            {"status": "completed", "conclusion": "timed_out"},
            {"status": "completed", "conclusion": "failure"},
            {"status": "in_progress", "conclusion": null},
            {"status": "completed", "conclusion": "stale"}
        ]});
        let status = json!({"state": "failure", "total_count": 1});
        assert_eq!(
            ci_observed("s", &runs, &status),
            Observed::Ci {
                sha: "s".into(),
                succeeded: 2,
                failed: 2,
                pending: 1,
                combined: Some("failure".into())
            }
        );
        let empty = json!({"state": "pending", "total_count": 0});
        let Observed::Ci { combined, .. } = ci_observed("s", &json!({}), &empty) else {
            panic!()
        };
        assert_eq!(combined, None);
    }

    #[test]
    fn query_encoding() {
        assert_eq!(encode("feat/a-b_c.d"), "feat/a-b_c.d");
        assert_eq!(encode("a#b&c+d"), "a%23b%26c%2Bd");
    }

    #[test]
    fn token_sources() {
        let mut config = Config::default();
        let mut env = Env::default();
        assert_eq!(token(&config, &env), None, "no PATH in Env: no lookup");
        // An empty PATH keeps a real `gh` from answering.
        env.0.insert("PATH".into(), String::new());
        assert_eq!(token(&config, &env), None);
        let echo = if cfg!(windows) {
            r"C:\Windows\System32\cmd.exe /c echo tok123"
        } else {
            "/bin/echo tok123"
        };
        config.probes.github.token_cmd = Some(echo.into());
        assert_eq!(token(&config, &env).as_deref(), Some("tok123"));
        env.0.insert("GITHUB_TOKEN".into(), " envtok ".into());
        assert_eq!(token(&config, &env).as_deref(), Some("envtok"));
    }
}
