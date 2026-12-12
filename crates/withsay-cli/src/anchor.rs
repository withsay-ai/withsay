//! `withsay anchor`, `verify --against` and the Stop hook's detached spawn (frameworks.md §18, A2–A6).
//!
//! (u) Rekor: the SHA-512 digest with `PKIX_ED25519_PH`, and acceptance by the public instance, are
//! not confirmed against a real Rekor.
use crate::AnchorCmd;
use crate::cmd::{Ctx, Fail, Out, internal, load, usage};
use crate::pipeline::withsay_dir;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::time::Duration;
use withsay_core::git::{self, GitCmd};
use withsay_core::{Anchor, Flags, Paths, exit};
use withsay_ledger::anchor::{
    ANCHOR_REF, check_rekor, check_remote, newest_rekor_entry, parse_rekor_key, rekor_entry_path,
    rekor_request,
};
use withsay_ledger::readback::{self, Check, Input, Status};
use withsay_ledger::{Checkpoint, PublicKey, Signer, VerifyReport};

const LOCAL: Duration = Duration::from_secs(10);
const NETWORK: Duration = Duration::from_secs(60);
const REKOR_TIMEOUT: Duration = Duration::from_secs(30);

/// Runs git; a non-zero exit is exit 1 with git's message.
fn git_bytes(repo: &Path, cmd: GitCmd<'_>, timeout: Duration) -> Result<Vec<u8>, Fail> {
    let out = git::run(repo, cmd, timeout).map_err(|e| internal(format!("git: {e}")))?;
    if out.status != 0 {
        return Err(internal(String::from_utf8_lossy(&out.stderr).trim()));
    }
    Ok(out.stdout)
}

fn git(repo: &Path, cmd: GitCmd<'_>, timeout: Duration) -> Result<String, Fail> {
    git_bytes(repo, cmd, timeout).map(|b| String::from_utf8_lossy(&b).trim().to_string())
}

/// The repository that holds `.withsay/`.
fn repo_of(dir: &Path) -> &Path {
    dir.parent().unwrap_or(dir)
}

// ---------------------------------------------------------------- withsay anchor

pub(crate) fn run(ctx: &Ctx) -> Out {
    let paths = ctx.paths()?;
    let dir =
        withsay_dir(&paths).ok_or_else(|| usage("no .withsay here: run withsay init first"))?;
    let cfg = load(&paths, &ctx.env, &Flags::default())?.config.ledger;
    if cfg.anchor == Anchor::None {
        return Err(usage(
            "anchoring is off: set ledger.anchor to \"git-remote\" or \"rekor\"",
        ));
    }
    let path = dir.join("log").join("checkpoints.txt");
    let bytes = std::fs::read(&path).map_err(|e| internal(format!("{}: {e}", path.display())))?;
    let text = String::from_utf8(bytes).map_err(|_| internal("checkpoints.txt is not UTF-8"))?;
    let cps = Checkpoint::parse_all(&text).map_err(internal)?;
    let Some((latest, _, _)) = cps.last() else {
        ctx.say("nothing to anchor: no checkpoint yet");
        return Ok(exit::OK);
    };
    let repo = repo_of(&dir);
    let new = anchor_commit(repo, &dir, &text, latest.size)?;
    git(
        repo,
        GitCmd::PushCheckpoints {
            remote: &cfg.anchor_remote,
        },
        NETWORK,
    )?;
    ctx.say(&format!(
        "{} · size {} · pushed to {}",
        if new { "anchored" } else { "already anchored" },
        latest.size,
        cfg.anchor_remote
    ));
    if cfg.anchor == Anchor::Rekor {
        rekor(ctx, &paths, &dir, &cfg, latest)?;
    }
    Ok(exit::OK)
}

/// A3: commits `text` as the single file `checkpoints` on refs/withsay/checkpoints. Returns false
/// when the ref already holds exactly `text`.
fn anchor_commit(repo: &Path, dir: &Path, text: &str, size: u64) -> Result<bool, Fail> {
    let tip = git::run(
        repo,
        GitCmd::RevParse {
            args: &["--verify", &format!("{ANCHOR_REF}^{{commit}}")],
        },
        LOCAL,
    )
    .map_err(|e| internal(format!("git: {e}")))?;
    let parent = (tip.status == 0).then(|| String::from_utf8_lossy(&tip.stdout).trim().to_string());
    if parent.is_some() {
        let anchored = git_bytes(
            repo,
            GitCmd::CatFileBlob {
                object: &format!("{ANCHOR_REF}:checkpoints"),
            },
            LOCAL,
        )?;
        if anchored == text.as_bytes() {
            return Ok(false);
        }
        if !text.as_bytes().starts_with(&anchored) {
            return Err(internal(format!(
                "the local checkpoints do not extend the copy in {ANCHOR_REF}; nothing anchored"
            )));
        }
    }
    // The bytes just parsed, not the live file: a writer may be appending.
    let tmp = dir.join("anchors").join("checkpoints.tmp");
    std::fs::create_dir_all(dir.join("anchors")).map_err(internal)?;
    std::fs::write(&tmp, text).map_err(internal)?;
    let blob = git(repo, GitCmd::HashObject { path: &tmp }, LOCAL);
    let _ = std::fs::remove_file(&tmp);
    let blob = blob?;
    let tree = git(
        repo,
        GitCmd::MkTree {
            input: &format!("100644 blob {blob}\tcheckpoints\n"),
        },
        LOCAL,
    )?;
    let commit = git(
        repo,
        GitCmd::CommitTree {
            tree: &tree,
            parent: parent.as_deref(),
            message: &format!("withsay checkpoints, size {size}"),
        },
        LOCAL,
    )?;
    // Compare-and-swap, creation included (all-zero old = "must not exist"): of two concurrent
    // anchors (a stop and a `stop --slow`), the second fails instead of forking the history.
    let zero = "0".repeat(commit.len());
    git(
        repo,
        GitCmd::UpdateRef {
            name: ANCHOR_REF,
            new: &commit,
            old: Some(parent.as_deref().unwrap_or(&zero)),
        },
        LOCAL,
    )?;
    Ok(true)
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(REKOR_TIMEOUT))
        .http_status_as_error(false)
        .max_redirects(0)
        .build()
        .new_agent()
}

/// A5: `POST <url>/api/v2/log/entries`; the response text for a 2xx status.
fn post_entry(url: &str, request: &Value) -> Result<String, Fail> {
    let endpoint = format!("{}/api/v2/log/entries", url.trim_end_matches('/'));
    let mut resp = agent()
        .post(&endpoint)
        .header("Content-Type", "application/json")
        .header("Accept", "application/json")
        .send(request.to_string().as_str())
        .map_err(|e| internal(format!("rekor: {e}")))?;
    let status = resp.status();
    let text = resp
        .body_mut()
        .read_to_string()
        .map_err(|e| internal(format!("rekor: {e}")))?;
    if !status.is_success() {
        let msg: String = text.chars().take(300).collect();
        return Err(internal(format!("rekor: status {status}: {}", msg.trim())));
    }
    Ok(text)
}

/// A5: submits the latest checkpoint note to Rekor v2 and stores the entry whole.
fn rekor(
    ctx: &Ctx,
    paths: &Paths,
    dir: &Path,
    cfg: &withsay_core::LedgerCfg,
    latest: &Checkpoint,
) -> Result<(), Fail> {
    let url = cfg
        .rekor_url
        .as_deref()
        .ok_or_else(|| usage("ledger.rekor_url is not set (user config)"))?;
    let out = rekor_entry_path(dir, latest.size);
    if out.exists() {
        ctx.say(&format!("rekor: already anchored · size {}", latest.size));
        return Ok(());
    }
    let signer = Signer::load(&paths.key_dir).map_err(internal)?;
    let body = rekor_request(&latest.note_text(), &signer);
    let text = post_entry(url, &body)?;
    // Rekor v2 has no lookup API: the stored entry is the only copy, so keep it even if it fails the check.
    std::fs::create_dir_all(out.parent().unwrap_or(dir)).map_err(internal)?;
    let tmp = out.with_extension("json.tmp");
    std::fs::write(&tmp, &text)
        .and_then(|_| std::fs::rename(&tmp, &out))
        .map_err(internal)?;
    let sum = check_rekor(
        text.as_bytes(),
        std::slice::from_ref(latest),
        &[signer.public()],
        None,
    )
    .map_err(|e| {
        internal(format!(
            "rekor: stored {} but it does not verify: {e}",
            out.display()
        ))
    })?;
    ctx.say(&format!(
        "rekor: log index {} · tree size {} · stored {}",
        sum.log_index,
        sum.tree_size,
        out.display()
    ));
    Ok(())
}

// ---------------------------------------------------------------- anchor submit, anchor readback

pub(crate) fn dispatch(ctx: &Ctx, sub: Option<AnchorCmd>) -> Out {
    match sub {
        None => run(ctx),
        Some(AnchorCmd::Submit {
            rekor_url,
            i_understand_this_publishes,
        }) => submit(ctx, rekor_url.as_deref(), i_understand_this_publishes),
        Some(AnchorCmd::Readback { rekor_url }) => readback_cmd(ctx, rekor_url.as_deref()),
    }
}

/// The log's address from `--rekor-url` only: no default and no config fallback. Plain http is
/// accepted for a loopback host (a local stand-in) and nowhere else. Returns the URL and whether
/// its host is loopback.
fn log_url(url: Option<&str>) -> Result<(String, bool), Fail> {
    let url = url
        .map(str::trim)
        .filter(|u| !u.is_empty())
        .ok_or_else(|| usage("--rekor-url is required: there is no default log"))?;
    let (secure, rest) = match (url.strip_prefix("https://"), url.strip_prefix("http://")) {
        (Some(r), _) => (true, r),
        (_, Some(r)) => (false, r),
        _ => return Err(usage("--rekor-url must start with https:// or http://")),
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if authority.is_empty() || authority.contains('@') {
        return Err(usage("--rekor-url needs a host and no user name"));
    }
    let host = match authority.strip_prefix('[') {
        Some(v6) => v6.split(']').next().unwrap_or_default(),
        None => authority.split(':').next().unwrap_or_default(),
    };
    let loopback = matches!(host, "127.0.0.1" | "localhost" | "::1");
    if !secure && !loopback {
        return Err(usage(
            "--rekor-url must be https:// unless the host is loopback",
        ));
    }
    Ok((url.trim_end_matches('/').to_string(), loopback))
}

/// The log key from the user config: the readback checks the log against a key the caller holds.
fn log_key(cfg: &withsay_core::LedgerCfg) -> Result<PublicKey, Fail> {
    let k = cfg.rekor_key.as_deref().ok_or_else(|| {
        usage(
            "ledger.rekor_key is not set (user config): the readback checks the log against a key you obtained from its operator",
        )
    })?;
    parse_rekor_key(k).map_err(usage)
}

fn submit(ctx: &Ctx, url: Option<&str>, ack: bool) -> Out {
    // Everything that can refuse is checked before any socket opens.
    if !ack {
        return Err(usage(
            "anchor submit sends a hash and a signature to the log at --rekor-url and the log keeps them; add --i-understand-this-publishes to go ahead",
        ));
    }
    let (base, loopback) = log_url(url)?;
    let paths = ctx.paths()?;
    let dir =
        withsay_dir(&paths).ok_or_else(|| usage("no .withsay here: run withsay init first"))?;
    let cfg = load(&paths, &ctx.env, &Flags::default())?.config.ledger;
    let key = log_key(&cfg)?;
    let text = std::fs::read_to_string(dir.join("log").join("checkpoints.txt"))
        .map_err(|e| internal(format!("checkpoints.txt: {e}")))?;
    let Some((latest, _, _)) = Checkpoint::parse_all(&text).map_err(internal)?.pop() else {
        ctx.say("nothing to send: no checkpoint yet");
        return Ok(exit::OK);
    };
    let out = rekor_entry_path(&dir, latest.size);
    if out.exists() {
        return Err(usage(format!(
            "an entry for size {} is already stored at {}; to read it back run `withsay anchor readback --rekor-url URL`",
            latest.size,
            out.display()
        )));
    }
    let signer = Signer::load(&paths.key_dir).map_err(internal)?;
    let request = rekor_request(&latest.note_text(), &signer);
    let reply = post_entry(&base, &request)?;
    // The reply is the only copy of the entry, so it is kept whether or not it checks.
    std::fs::create_dir_all(out.parent().unwrap_or(&dir)).map_err(internal)?;
    let tmp = out.with_extension("json.tmp");
    std::fs::write(&tmp, &reply)
        .and_then(|_| std::fs::rename(&tmp, &out))
        .map_err(internal)?;
    ctx.say(&format!(
        "rekor: sent size {} to {base} · stored {}",
        latest.size,
        out.display()
    ));
    let at = Read {
        base: &base,
        loopback,
        key: &key,
        ledger_key: &signer.public(),
        latest: &latest,
        request: &request,
        entry: &reply,
    };
    read_back(ctx, &dir, &at)
}

fn readback_cmd(ctx: &Ctx, url: Option<&str>) -> Out {
    let (base, loopback) = log_url(url)?;
    let paths = ctx.paths()?;
    let dir =
        withsay_dir(&paths).ok_or_else(|| usage("no .withsay here: run withsay init first"))?;
    let cfg = load(&paths, &ctx.env, &Flags::default())?.config.ledger;
    let key = log_key(&cfg)?;
    let Some((size, path)) = newest_rekor_entry(&dir) else {
        return Err(usage("no stored Rekor entry: nothing to read back"));
    };
    let entry =
        std::fs::read_to_string(&path).map_err(|e| internal(format!("{}: {e}", path.display())))?;
    let cps = std::fs::read_to_string(dir.join("log").join("checkpoints.txt"))
        .map_err(|e| internal(format!("checkpoints.txt: {e}")))?;
    let latest = Checkpoint::parse_all(&cps)
        .map_err(internal)?
        .into_iter()
        .map(|c| c.0)
        .find(|c| c.size == size)
        .ok_or_else(|| internal(format!("no local checkpoint of size {size}")))?;
    // Ed25519 signatures are deterministic: the request is rebuilt exactly.
    let signer = Signer::load(&paths.key_dir).map_err(internal)?;
    let request = rekor_request(&latest.note_text(), &signer);
    let at = Read {
        base: &base,
        loopback,
        key: &key,
        ledger_key: &signer.public(),
        latest: &latest,
        request: &request,
        entry: &entry,
    };
    read_back(ctx, &dir, &at)
}

fn http_get(url: &str) -> Result<String, String> {
    let mut resp = agent()
        .get(url)
        .header("Accept", "application/json")
        .call()
        .map_err(|e| format!("request failed: {e}"))?;
    let status = resp.status();
    if !status.is_success() {
        return Err(format!("status {status}"));
    }
    resp.body_mut()
        .read_to_string()
        .map_err(|e| format!("reading the response failed: {e}"))
}

/// What a readback needs: the log, its key, and what was sent and stored.
struct Read<'a> {
    base: &'a str,
    loopback: bool,
    key: &'a PublicKey,
    ledger_key: &'a PublicKey,
    latest: &'a Checkpoint,
    request: &'a Value,
    entry: &'a str,
}

/// Asks the log for the entry by uuid and by log index and for its signed tree head, checks each
/// reply against the request, the stored entry and the log key, writes the record, prints the
/// checks. Exit 0 only when every check holds.
fn read_back(ctx: &Ctx, dir: &Path, at: &Read) -> Out {
    let uuid = readback::uuid_for(at.entry.as_bytes()).map_err(internal)?;
    let entry: Value = serde_json::from_str(at.entry).map_err(internal)?;
    let p = &entry["inclusionProof"]["logIndex"];
    let index = p
        .as_u64()
        .or_else(|| p.as_str().and_then(|s| s.parse().ok()))
        .ok_or_else(|| internal("the stored entry has no log index"))?;
    let base = at.base;
    let by_uuid = http_get(&format!("{base}/api/v1/log/entries/{uuid}"));
    let by_index = http_get(&format!("{base}/api/v1/log/entries?logIndex={index}"));
    let head = http_get(&format!("{base}/api/v1/log"));
    let input = Input {
        request: at.request,
        posted: at.entry.as_bytes(),
        log_key: at.key,
        uuid: &uuid,
        by_uuid: by_uuid.as_deref().map_err(String::as_str),
        by_index: by_index.as_deref().map_err(String::as_str),
        head: head.as_deref().map_err(String::as_str),
    };
    // The stored entry on its own, offline as `verify --against rekor` reads it, here with the log key.
    let posted = check_rekor(
        at.entry.as_bytes(),
        std::slice::from_ref(at.latest),
        std::slice::from_ref(at.ledger_key),
        Some(at.key),
    );
    let mut checks = vec![match posted {
        Ok(s) => Check {
            name: "posted_entry",
            status: Status::Ok,
            detail: format!(
                "the stored entry anchors size {} at log index {} of a tree of {}",
                s.size, s.log_index, s.tree_size
            ),
        },
        Err(e) => Check {
            name: "posted_entry",
            status: Status::Fail,
            detail: e,
        },
    }];
    checks.extend(readback::readback(&input));
    let result = readback::result(&checks);
    let scope = json!({
        "endpoint": base,
        "host_class": if at.loopback { "loopback" } else { "other" },
        "kind": if at.loopback { "local stand-in (loopback address)" } else { "endpoint given on the command line" },
        "log_key_source": "ledger.rekor_key, given by the operator",
        "size": at.latest.size,
    });
    let record = readback::record(&input, &checks, result, scope);
    let path = rekor_entry_path(dir, at.latest.size).with_extension("readback.json");
    let tmp = path.with_extension("json.tmp");
    let pretty = serde_json::to_string_pretty(&record).map_err(internal)?;
    std::fs::write(&tmp, pretty)
        .and_then(|_| std::fs::rename(&tmp, &path))
        .map_err(internal)?;
    if ctx.g.json {
        ctx.say(&record.to_string());
    } else {
        ctx.say(&format!("readback: {base} · size {}", at.latest.size));
        for c in &checks {
            ctx.say(&format!(
                "  {:<11} {} · {}",
                c.status.as_str(),
                c.name,
                c.detail
            ));
        }
        ctx.say(&format!(
            "readback: {result} · record {} · re-check with node spec/verifier/anchor.mjs",
            path.display()
        ));
    }
    Ok(if result == "verified" {
        exit::OK
    } else {
        exit::VERIFY_FAILED
    })
}

// ---------------------------------------------------------------- verify --against

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Against {
    GitRemote,
    Rekor,
}

impl Against {
    pub(crate) fn parse(s: &str) -> Result<Against, Fail> {
        match s {
            "git-remote" => Ok(Against::GitRemote),
            "rekor" => Ok(Against::Rekor),
            _ => Err(usage(format!(
                "--against takes git-remote or rekor, not {s:?}"
            ))),
        }
    }
}

/// Step 6. Adds failures to `rep`; returns the lines to print and the JSON `anchor` object.
pub(crate) fn check(
    ctx: &Ctx,
    paths: &Paths,
    dir: &Path,
    against: Against,
    rep: &mut VerifyReport,
) -> Result<(Vec<String>, Value), Fail> {
    let cfg = load(paths, &ctx.env, &Flags::default())?.config.ledger;
    match against {
        Against::GitRemote => {
            let repo = repo_of(dir);
            let remote = cfg.anchor_remote.as_str();
            let listed = git(
                repo,
                GitCmd::LsRemote {
                    remote,
                    refs: &[ANCHOR_REF],
                },
                NETWORK,
            )?;
            if listed.is_empty() {
                rep.fail(6, "git-remote", "not anchored");
                return Ok((
                    Vec::new(),
                    json!({"against": "git-remote", "remote": remote}),
                ));
            }
            git(repo, GitCmd::FetchCheckpoints { remote }, NETWORK)?;
            let object = format!("{}:checkpoints", withsay_ledger::anchor::REMOTE_REF);
            let out = git::run(repo, GitCmd::CatFileBlob { object: &object }, LOCAL)
                .map_err(|e| internal(format!("git: {e}")))?;
            if out.status != 0 {
                rep.fail(
                    6,
                    "git-remote",
                    format!("{ANCHOR_REF} on {remote} holds no checkpoints file"),
                );
                return Ok((
                    Vec::new(),
                    json!({"against": "git-remote", "remote": remote}),
                ));
            }
            let size = check_remote(rep, dir, &String::from_utf8_lossy(&out.stdout));
            let unanchored = rep.entries.saturating_sub(size);
            Ok((
                vec![format!(
                    "anchored · git-remote {remote} · size {size} · unanchored {unanchored}"
                )],
                json!({"against": "git-remote", "remote": remote, "size": size, "unanchored": unanchored}),
            ))
        }
        Against::Rekor => {
            let Some((_, path)) = newest_rekor_entry(dir) else {
                rep.fail(6, "rekor", "not anchored");
                return Ok((Vec::new(), json!({"against": "rekor"})));
            };
            let key = match cfg.rekor_key.as_deref() {
                Some(k) => Some(parse_rekor_key(k).map_err(internal)?),
                None => None,
            };
            let entry = std::fs::read(&path).map_err(internal)?;
            let text = std::fs::read_to_string(dir.join("log").join("checkpoints.txt"))
                .unwrap_or_default();
            let cps: Vec<Checkpoint> = Checkpoint::parse_all(&text)
                .unwrap_or_default()
                .into_iter()
                .map(|c| c.0)
                .collect();
            let at = path.display().to_string();
            match check_rekor(&entry, &cps, &rep.keys.clone(), key.as_ref()) {
                Ok(s) => {
                    let unanchored = rep.entries.saturating_sub(s.size);
                    let sig = if s.checkpoint_checked {
                        "rekor checkpoint signature ok"
                    } else {
                        "rekor checkpoint signature not checked"
                    };
                    Ok((
                        vec![
                            format!(
                                "anchored · rekor log index {} · tree size {} · size {} · unanchored {unanchored}",
                                s.log_index, s.tree_size, s.size
                            ),
                            sig.to_string(),
                        ],
                        json!({"against": "rekor", "entry": at, "log_index": s.log_index,
                            "tree_size": s.tree_size, "size": s.size, "unanchored": unanchored,
                            "checkpoint_signature_checked": s.checkpoint_checked}),
                    ))
                }
                Err(m) => {
                    rep.fail(6, at, m);
                    Ok((Vec::new(), json!({"against": "rekor"})))
                }
            }
        }
    }
}

// ---------------------------------------------------------------- Stop hook (A2)

/// The Stop hook starts `withsay anchor` only when anchoring is on and this stop appended.
pub(crate) fn should_spawn(anchor: Anchor, appended: bool) -> bool {
    anchor != Anchor::None && appended
}

/// Starts `withsay anchor --quiet` detached: stdio null, never waited for, errors ignored.
pub(crate) fn spawn_after_stop(ctx: &Ctx, cwd: &Path, anchor: Anchor, appended: bool) {
    if !should_spawn(anchor, appended) {
        return;
    }
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let mut c = std::process::Command::new(exe);
    c.args(["anchor", "--quiet"])
        .current_dir(cwd)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    // `--root` lives in ctx.env only, not in the process environment.
    if let Some(root) = ctx.env.get("WITHSAY_ROOT") {
        c.env("WITHSAY_ROOT", PathBuf::from(root));
    }
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut c, 0);
    let _ = c.spawn();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stop_hook_spawns_only_when_anchoring_is_on_and_something_was_appended() {
        assert!(!should_spawn(Anchor::None, true));
        assert!(!should_spawn(Anchor::None, false));
        assert!(!should_spawn(Anchor::GitRemote, false));
        assert!(should_spawn(Anchor::GitRemote, true));
        assert!(should_spawn(Anchor::Rekor, true));
    }
}
