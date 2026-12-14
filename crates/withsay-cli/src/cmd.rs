//! Command handlers (contract §10.1, §10.3).

use crate::pipeline::{self, Mode, Witnessed, append_withdraw, step, withsay_dir};
use crate::render::{self, Block, Blocked, ErratumLine, Line};
use crate::{AnchorArg, Cli, Cmd, Global, Scope, install};
use serde_json::json;
use std::io::{IsTerminal, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use withsay_core::{
    ArtifactKind, Claim, ClaimState, ClaimType, Config, Env, ErratumAction, ErratumStatus, Flags,
    Harness, HookEvent, HookReply, Loaded, Paths, ProbeCtx, ReceiptBody, Source, StrikeEvent,
    StrikePolicy, StrikeState, Verdict, exit, now_rfc3339, sha256_hex, strike_transition,
};
use withsay_ledger::readback::hex;
use withsay_ledger::{ErratumRow, Index, Ledger, PublicKey, ReceiptRow, Signer};
use withsay_strike::UndoReport;

/// A failed command: exit code and one line for stderr.
pub struct Fail(pub i32, pub String);
pub(crate) type Out = Result<i32, Fail>;

pub(crate) fn internal(e: impl std::fmt::Display) -> Fail {
    Fail(exit::INTERNAL, e.to_string())
}
pub(crate) fn usage(msg: impl Into<String>) -> Fail {
    Fail(exit::USAGE, msg.into())
}

pub(crate) struct Ctx {
    pub g: Global,
    pub env: Env,
    pub cwd: PathBuf,
}

impl Ctx {
    pub(crate) fn paths(&self) -> Result<Paths, Fail> {
        Paths::resolve(&self.cwd, &self.env).map_err(internal)
    }
    pub(crate) fn color(&self) -> bool {
        !self.g.no_color && self.env.get("NO_COLOR").is_none() && std::io::stdout().is_terminal()
    }
    pub(crate) fn say(&self, s: &str) {
        if !self.g.quiet {
            println!("{s}");
        }
    }
}

pub fn run(cli: Cli) -> i32 {
    let mut env = Env::from_process();
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    if let Some(root) = &cli.g.root {
        // Canonical, so `--root .` and the path clients discover agree; a missing dir stays as given.
        let root = cwd.join(root);
        let root = root.canonicalize().unwrap_or(root);
        env.0
            .insert("WITHSAY_ROOT".into(), root.display().to_string());
    }
    let ctx = Ctx { g: cli.g, env, cwd };
    let res = match cli.cmd {
        Cmd::Init {
            harness,
            scope,
            anchor,
            dry_run,
        } => init(&ctx, &harness, scope, anchor, dry_run),
        Cmd::Uninstall { scope, dry_run } => uninstall(&ctx, scope, dry_run),
        Cmd::Anchor { sub } => crate::anchor::dispatch(&ctx, sub),
        Cmd::Check {
            text,
            probe,
            offline,
            allow_unsandboxed,
        } => {
            let flags = Flags {
                allow_unsandboxed: allow_unsandboxed.then_some(true),
            };
            match text {
                Some(t) => check_text(&ctx, &t, probe.as_deref(), offline, &flags),
                None => check_last(&ctx, offline, &flags),
            }
        }
        Cmd::Verify {
            ledger,
            key,
            against,
            expect_head,
        } => verify(&ctx, ledger, &key, against, expect_head),
        Cmd::Hook {
            harness,
            event,
            slow,
        } => return hook(&ctx, &harness, &event, slow),
        Cmd::Errata {
            inject: Some(h), ..
        } => return inject(&ctx, &h),
        Cmd::Errata {
            withdraw: Some(id), ..
        } => withdraw(&ctx, &id),
        Cmd::Errata { .. } => list_errata(&ctx),
        Cmd::Trace {
            claim,
            paths,
            embeddings,
        } => trace(&ctx, &claim, paths, embeddings),
        Cmd::Strike {
            claim,
            apply,
            dry_run,
            undo,
        } => match undo {
            Some(e) => strike_undo(&ctx, &e),
            None => strike(&ctx, claim.as_deref().unwrap_or_default(), apply, dry_run),
        },
        Cmd::Serve { socket, tcp, otel } => crate::serve::run(&ctx, socket, tcp, &otel),
        Cmd::Mcp {
            session,
            read,
            write,
            sources,
            withhold,
            otel,
            upstream,
        } => crate::engine::mcp(
            &ctx, session, read, write, &sources, withhold, &otel, upstream,
        ),
        Cmd::Watch { session, no_follow } => crate::watch::run(&ctx, session, no_follow),
        Cmd::RevocationCheck { request } => crate::revocation::run(&ctx, &request),
        Cmd::Export { redact, since, out } => crate::export::run(&ctx, redact, since, out),
        Cmd::Lineage(a) => crate::lineage::run(&ctx, a),
        Cmd::Unlearn(a) => crate::unlearn::run(&ctx, a),
        Cmd::Managed(a) => crate::managed::run(&ctx, a),
    };
    match res {
        Ok(c) => c,
        Err(Fail(code, msg)) => {
            eprintln!("withsay: {msg}");
            code
        }
    }
}

pub(crate) fn load(paths: &Paths, env: &Env, flags: &Flags) -> Result<Loaded, Fail> {
    let l = Config::load(paths, env, flags).map_err(internal)?;
    for w in &l.warnings {
        eprintln!("withsay: warning: {w}");
    }
    Ok(l)
}

fn open(paths: &Paths) -> Result<(PathBuf, Ledger), Fail> {
    let dir =
        withsay_dir(paths).ok_or_else(|| usage("no .withsay here: run withsay init first"))?;
    let ledger = Ledger::open(&dir).map_err(internal)?;
    Ok((dir, ledger))
}

fn exit_for<'a>(verdicts: impl Iterator<Item = &'a Verdict>) -> i32 {
    let v: Vec<_> = verdicts.collect();
    if v.iter().any(|v| **v == Verdict::Contradicted) {
        exit::CONTRADICTED
    } else if v.iter().any(|v| **v != Verdict::Verified) {
        exit::UNVERIFIABLE
    } else {
        exit::OK
    }
}

// ---------------------------------------------------------------- init

const REPO_CONFIG: &str = r#"# withsay repository settings. A repository value can tighten the user and
# system settings, never loosen them. Uncomment to change.

# [policy]
# strike = "propose"                 # propose | auto | off
# block_stop_on = ["CONTRADICTED"]   # verdicts that keep the agent working

# [probes.test]
# command = "cargo test"
# timeout_s = 300
# network = false
# format = "junit"                   # junit | jest | go | libtest
# report = "target/junit.xml"

# [trace]
# paths = ["CLAUDE.md", "AGENTS.md"]

# [ledger]
# anchor = "none"                    # none | git-remote (rekor: user config only)

# [privacy]
# store_excerpts = true
# excerpt_max = 160
# redact = ["secrets", "emails"]
"#;

/// The hook file `init` writes for a harness at a scope, and the hooks it holds.
fn hook_file(
    h: Harness,
    scope: Scope,
    repo: &Path,
    paths: &Paths,
) -> Option<(PathBuf, &'static str)> {
    let (user, project, hooks) = match h {
        Harness::ClaudeCode => (
            paths.claude_dir.join("settings.json"),
            repo.join(".claude").join("settings.json"),
            install::CLAUDE_HOOKS,
        ),
        Harness::Codex => (
            paths.codex_dir.join("hooks.json"),
            repo.join(".codex").join("hooks.json"),
            install::CODEX_HOOKS,
        ),
        _ => return None,
    };
    Some((if scope == Scope::User { user } else { project }, hooks))
}

/// OpenCode's config directory: `.opencode` in the repository, else the XDG one it reads for every project.
fn opencode_dir(ctx: &Ctx, scope: Scope, repo: &Path) -> Result<PathBuf, Fail> {
    if scope == Scope::Project {
        return Ok(repo.join(".opencode"));
    }
    let var = |k: &str| ctx.env.get(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    var("XDG_CONFIG_HOME")
        .or_else(|| {
            var("HOME")
                .or_else(|| var("USERPROFILE").filter(|_| cfg!(windows)))
                .map(|h| h.join(".config"))
        })
        .map(|d| d.join("opencode"))
        .ok_or_else(|| usage("cannot find a home directory: set HOME"))
}

fn uninstall(ctx: &Ctx, scope: Scope, dry_run: bool) -> Out {
    let paths = ctx.paths()?;
    let repo = match (&paths.repo_root, scope) {
        (Some(r), _) => r.clone(),
        (None, Scope::User) => PathBuf::new(),
        (None, Scope::Project) => return Err(usage("not inside a git repository")),
    };
    let mut code = exit::OK;
    let mut found = false;
    for h in [Harness::ClaudeCode, Harness::Codex] {
        let Some((file, hooks)) = hook_file(h, scope, &repo, &paths) else {
            continue;
        };
        match install::uninstall(&file, hooks, dry_run) {
            Ok(None) => {}
            Ok(Some((n, whole))) => {
                found = true;
                let verb = if dry_run {
                    "would take out"
                } else {
                    "took out"
                };
                let rest = match (whole, dry_run) {
                    (false, _) => "; every other setting is kept",
                    (true, true) => "; the file would hold nothing else, so it would go too",
                    (true, false) => "; the file held nothing else, so it went too",
                };
                ctx.say(&format!(
                    "{verb} {n} handler(s) in {}{rest}",
                    file.display()
                ));
            }
            Err(e) => {
                eprintln!("withsay: {e}");
                code = exit::INTERNAL;
            }
        }
    }
    for file in install::plugin_paths(&opencode_dir(ctx, scope, &repo)?) {
        match install::uninstall_plugin(&file, dry_run) {
            Ok(false) => {}
            Ok(true) => {
                found = true;
                let verb = if dry_run {
                    "would take out"
                } else {
                    "took out"
                };
                ctx.say(&format!("{verb} the OpenCode plugin {}", file.display()));
            }
            Err(e) => {
                eprintln!("withsay: {e}");
                code = exit::INTERNAL;
            }
        }
    }
    if !found && code == exit::OK {
        ctx.say("no withsay hooks found; nothing to take out");
    }
    ctx.say("Left in place, not touched:");
    match paths.withsay_dir() {
        Some(d) => ctx.say(&format!("  ledger  {}", d.display())),
        None => ctx.say("  ledger  .withsay/ in each repository where init ran"),
    }
    ctx.say(&format!("  key     {}", paths.key_dir.display()));
    ctx.say(&format!(
        "  vault   {}",
        paths.user_dir.join("vault").display()
    ));
    ctx.say("To keep a copy, run `withsay export` before you delete anything. To delete them, delete those paths by hand; deleting the key means new receipts cannot be signed with it.");
    Ok(code)
}

fn init(
    ctx: &Ctx,
    harnesses: &[String],
    scope: Scope,
    anchor: Option<AnchorArg>,
    dry_run: bool,
) -> Out {
    // `none` (F23): ledger and key only, for framework projects driven through `withsay serve`.
    let none = harnesses.iter().any(|h| h == "none");
    let harnesses: Vec<Harness> = harnesses
        .iter()
        .filter(|h| *h != "none")
        .map(|h| h.parse::<Harness>().map_err(usage))
        .collect::<Result<_, _>>()?;
    let paths = ctx.paths()?;
    let repo = paths
        .repo_root
        .clone()
        .ok_or_else(|| usage("not inside a git repository"))?;
    let dir = paths
        .withsay_dir()
        .ok_or_else(|| usage("not inside a git repository"))?;
    if !ctx.g.no_banner && !ctx.g.quiet {
        eprintln!("withsay {}", withsay_core::VERSION);
    }
    if dry_run {
        return init_preview(ctx, &harnesses, scope, &repo, &dir, &paths);
    }
    Ledger::init(&dir).map_err(internal)?;
    let cfg = dir.join("config.toml");
    if !cfg.exists() {
        let mut text = REPO_CONFIG.to_string();
        if let Some(a) = anchor {
            // A repository may raise anchoring only to git-remote (§18 A1); rekor is user-only.
            let v = match a {
                AnchorArg::None => "none",
                AnchorArg::GitRemote | AnchorArg::Rekor => "git-remote",
            };
            text = text.replace(
                "# [ledger]\n# anchor = \"none\"",
                &format!("[ledger]\nanchor = \"{v}\""),
            );
            if a == AnchorArg::Rekor {
                ctx.say(&format!(
                    "rekor is read from the user config only: set ledger.anchor = \"rekor\" and ledger.rekor_url in {}",
                    paths.user_config().display()
                ));
            }
        }
        std::fs::write(&cfg, text).map_err(internal)?;
    }
    let signer = match Signer::load(&paths.key_dir) {
        Ok(s) => s,
        Err(withsay_ledger::KeyError::Missing) => {
            let s = Signer::generate();
            s.save(&paths.key_dir).map_err(internal)?;
            s
        }
        Err(e) => return Err(internal(e)),
    };
    ctx.say(&format!("key {}", signer.public().key_id()));
    let mut code = exit::OK;
    for h in harnesses {
        match h {
            Harness::ClaudeCode => {
                let target = match scope {
                    Scope::Project => repo.join(".claude").join("settings.json"),
                    Scope::User => paths.claude_dir.join("settings.json"),
                };
                match install::install(&target, install::CLAUDE_HOOKS) {
                    Ok(()) => ctx.say(&format!("hooks installed in {}", target.display())),
                    Err(e) => {
                        eprintln!("withsay: {e}");
                        code = exit::INTERNAL;
                    }
                }
            }
            Harness::Codex => {
                let target = match scope {
                    Scope::Project => repo.join(".codex").join("hooks.json"),
                    Scope::User => paths.codex_dir.join("hooks.json"),
                };
                match install::install(&target, install::CODEX_HOOKS) {
                    Ok(()) => {
                        ctx.say(&format!("hooks installed in {}", target.display()));
                        ctx.say(install::CODEX_TRUST);
                    }
                    Err(e) => {
                        eprintln!("withsay: {e}");
                        code = exit::INTERNAL;
                    }
                }
            }
            Harness::OpenCode => match install::install_plugin(&opencode_dir(ctx, scope, &repo)?) {
                Ok(file) => {
                    ctx.say(&format!("plugin installed in {}", file.display()));
                    ctx.say(install::OPENCODE_NOTE);
                }
                Err(e) => {
                    eprintln!("withsay: {e}");
                    code = exit::INTERNAL;
                }
            },
            Harness::Cli => return Err(usage("cli is not a harness")),
            h => return Err(usage(format!("{} has no hooks to install", h.as_str()))),
        }
    }
    if scope == Scope::Project && !none {
        ctx.say("To check every repository, also run: withsay init --scope user");
    }
    Ok(code)
}

/// `init --dry-run`: the file each harness would get, as it would be written. Nothing is written.
fn init_preview(
    ctx: &Ctx,
    harnesses: &[Harness],
    scope: Scope,
    repo: &Path,
    dir: &Path,
    paths: &Paths,
) -> Out {
    let mut code = exit::OK;
    for &h in harnesses {
        if h == Harness::OpenCode {
            match install::plugin_target(&opencode_dir(ctx, scope, repo)?) {
                Ok((file, false)) => ctx.say(&format!(
                    "would write {}:\n{}",
                    file.display(),
                    install::OPENCODE_PLUGIN
                )),
                Ok((file, true)) => ctx.say(&format!(
                    "{} is already the plugin this version ships; would not change it",
                    file.display()
                )),
                Err(e) => {
                    eprintln!("withsay: {e}");
                    code = exit::INTERNAL;
                }
            }
            continue;
        }
        let Some((file, hooks)) = hook_file(h, scope, repo, paths) else {
            continue;
        };
        match install::preview(&file, hooks) {
            Ok(text) => ctx.say(&format!("would write {}:\n{text}", file.display())),
            Err(e) => {
                eprintln!("withsay: {e}");
                code = exit::INTERNAL;
            }
        }
    }
    ctx.say(&format!(
        "would also create the ledger in {} and a signing key in {} if none exists. Dry run: nothing was written.",
        dir.display(),
        paths.key_dir.display()
    ));
    Ok(code)
}

// ---------------------------------------------------------------- check

fn claimed_by(source: &Source) -> String {
    format!(
        "{} · {}",
        source.agent_id.as_deref().unwrap_or("main"),
        source.harness.display()
    )
}

fn read_text(t: &str) -> Result<String, Fail> {
    if t != "-" {
        return Ok(t.to_string());
    }
    let mut s = String::new();
    std::io::stdin().read_to_string(&mut s).map_err(internal)?;
    Ok(s)
}

fn check_text(ctx: &Ctx, text: &str, only: Option<&str>, offline: bool, flags: &Flags) -> Out {
    let text = read_text(text)?;
    let source = Source {
        harness: Harness::Cli,
        session: None,
        turn: None,
        agent_id: None,
        transcript_sha256: None,
    };
    let ws = pipeline::witness(
        &text,
        &source,
        &ctx.cwd,
        Mode::Cli,
        &ctx.env,
        flags,
        offline,
        only,
    )
    .map_err(|e| internal(format!("{e:?}")))?;
    let code = exit_for(ws.iter().map(|w| &w.verdict));
    if ctx.g.json {
        let claims: Vec<_> = ws
            .iter()
            .map(|w| {
                json!({"claim": w.extracted.claim, "sentence": w.extracted.sentence_text,
                       "probe": w.probe_kind, "verdict": w.verdict, "reason": w.reason,
                       "receipt": w.appended.as_ref().map(|a| &a.receipt),
                       "index": w.appended.as_ref().map(|a| a.index), "erratum_id": w.erratum_id})
            })
            .collect();
        let recorded = ws.iter().any(|w| w.appended.is_some());
        ctx.say(&json!({"claims": claims, "recorded": recorded, "exit": code}).to_string());
        return Ok(code);
    }
    if ws.is_empty() {
        ctx.say("no claims found");
        return Ok(code);
    }
    let blocks = text_blocks(&ws, &claimed_by(&source));
    let out: Vec<String> = blocks
        .iter()
        .map(|b| render::receipt_block(b, ctx.color()))
        .collect();
    if !ctx.g.quiet {
        print!("{}", out.join("\n"));
    }
    Ok(code)
}

/// One block per sentence, in order.
fn text_blocks(ws: &[Witnessed], claimed_by: &str) -> Vec<Block> {
    let mut blocks: Vec<(usize, Block)> = Vec::new();
    for w in ws {
        let line = Line {
            label: w
                .probe_kind
                .clone()
                .unwrap_or_else(|| w.extracted.claim.claim_type.as_str().into()),
            detail: w.reason.clone(),
            verdict: w.verdict,
        };
        let idx = w.appended.as_ref().map(|a| a.index);
        match blocks.iter_mut().find(|(s, _)| *s == w.extracted.sentence) {
            Some((_, b)) => {
                b.lines.push(line);
                b.first = b.first.or(idx);
                b.last = idx.or(b.last);
            }
            None => blocks.push((
                w.extracted.sentence,
                Block {
                    first: idx,
                    last: idx,
                    time: now_rfc3339(),
                    sentence: w.extracted.sentence_text.clone(),
                    claimed_by: claimed_by.to_string(),
                    lines: vec![line],
                    repeated: None,
                },
            )),
        }
    }
    blocks.into_iter().map(|(_, b)| b).collect()
}

fn row_block(ledger: &Ledger, row: &ReceiptRow) -> Option<Block> {
    let claim = row.claim.as_ref()?;
    let occs = ledger.index().occurrences(&claim.id).unwrap_or_default();
    // A revocation leak is a finding about a route, not a statement of the agent's that was struck.
    let found = claim.claim_type == ClaimType::SourceWithdrawn
        && row.verdict == Some(Verdict::Contradicted);
    Some(Block {
        first: Some(row.index),
        last: Some(row.index),
        time: row.created_at.clone(),
        sentence: match found {
            true => format!("still found: {}", claim.excerpt),
            false => claim.excerpt.clone(),
        },
        claimed_by: claimed_by(&claim.source),
        lines: vec![Line {
            label: row
                .probe_kind
                .clone()
                .unwrap_or_else(|| claim.claim_type.as_str().into()),
            detail: row.reason.clone().unwrap_or_default(),
            verdict: row.verdict.unwrap_or(Verdict::Unverifiable),
        }],
        repeated: (!occs.is_empty()).then(|| (occs.len(), claim.id.clone())),
    })
}

/// `check` without TEXT: the last session's receipts, after re-probing (v0.2).
fn check_last(ctx: &Ctx, offline: bool, flags: &Flags) -> Out {
    let paths = ctx.paths()?;
    let loaded = load(&paths, &ctx.env, flags)?;
    let (dir, mut ledger) = open(&paths)?;
    let session = ledger.index().last_session().map_err(internal)?;
    let rows = ledger
        .index()
        .session_claims(session.as_deref())
        .map_err(internal)?;
    if let Ok(signer) = Signer::load(&paths.key_dir) {
        reprobe(
            ctx,
            &paths,
            &loaded,
            &dir,
            &mut ledger,
            &signer,
            &rows,
            offline,
        )?;
    }
    let rows = ledger
        .index()
        .session_claims(session.as_deref())
        .map_err(internal)?;
    if ctx.g.json {
        let claims: Vec<_> = rows
            .iter()
            .map(|r| {
                json!({"claim": r.claim, "probe": r.probe_kind, "verdict": r.verdict,
                            "reason": r.reason, "receipt": r.hash, "index": r.index})
            })
            .collect();
        let code = exit_for(rows.iter().filter_map(|r| r.verdict.as_ref()));
        ctx.say(&json!({"claims": claims, "recorded": true, "exit": code}).to_string());
        return Ok(code);
    }
    if rows.is_empty() {
        ctx.say("no claims recorded");
    }
    let out: Vec<String> = rows
        .iter()
        .filter_map(|r| row_block(&ledger, r))
        .map(|b| render::receipt_block(&b, ctx.color()))
        .collect();
    if !ctx.g.quiet {
        print!("{}", out.join("\n"));
    }
    Ok(exit_for(rows.iter().filter_map(|r| r.verdict.as_ref())))
}

/// [v0.2] Re-probe VERIFIED/CONTRADICTED claims; a changed observation appends STALE then the new verdict. A
/// claim already STALE is re-probed too, and signed again only when the new observation decides it.
#[allow(clippy::too_many_arguments)]
fn reprobe(
    ctx: &Ctx,
    paths: &Paths,
    loaded: &Loaded,
    dir: &Path,
    ledger: &mut Ledger,
    signer: &Signer,
    rows: &[ReceiptRow],
    offline: bool,
) -> Result<(), Fail> {
    let config = &loaded.config;
    let probes = withsay_probe::registry(config, &ctx.env);
    let repo_root = paths.repo_root.clone().unwrap_or_else(|| ctx.cwd.clone());
    let mut changed = Vec::new();
    for row in rows {
        let (Some(claim), Some(v)) = (&row.claim, row.verdict) else {
            continue;
        };
        let stale = v == Verdict::Stale;
        if !matches!(v, Verdict::Verified | Verdict::Contradicted) && !stale {
            continue;
        }
        // §19 R13: a revocation receipt is one moment's observation; never re-probed, never turned STALE.
        if matches!(
            row.probe_kind.as_deref(),
            Some(withsay_tier0::revoke::KIND | withsay_unlearn::KIND)
        ) {
            continue;
        }
        let Some(p) = withsay_probe::select(&probes, claim) else {
            continue;
        };
        let timeout = match p.cost() {
            withsay_core::Cost::Fast => Duration::from_secs(5),
            withsay_core::Cost::Slow => Duration::from_secs(config.probes.test.timeout_s + 30),
        };
        let pctx = ProbeCtx {
            repo_root: &repo_root,
            withsay_dir: Some(dir),
            config,
            session: claim.source.session.as_deref(),
            offline,
            deadline: Instant::now() + timeout,
        };
        let Ok(obs) = p.observe(claim, &pctx) else {
            continue;
        };
        let record = withsay_core::ProbeRecord::from(&obs);
        let nv = withsay_core::decide(claim, &obs);
        // The STALE receipt holds the observation that made it so: the same one may still decide it.
        let unchanged = match stale {
            true => !matches!(nv, Verdict::Verified | Verdict::Contradicted),
            false => Some(&record.observed) == row.observed.as_ref(),
        };
        if unchanged {
            continue;
        }
        let why = withsay_core::reason(claim, &obs, nv);
        changed.push((claim.clone(), stale, record, nv, why));
    }
    if changed.is_empty() {
        return Ok(());
    }
    let mut wr = ledger
        .writer(signer, Duration::from_secs(1))
        .map_err(internal)?;
    for (mut claim, stale, record, nv, why) in changed {
        claim.state = ClaimState::Stale;
        let body = |claim: &Claim, verdict, reason: String| ReceiptBody::Verdict {
            claim: claim.clone(),
            probe: Some(record.clone()),
            verdict,
            reason,
        };
        if !stale {
            wr.append(&body(
                &claim,
                Verdict::Stale,
                "observed state changed".into(),
            ))
            .map_err(internal)?;
        }
        let next = step(ClaimState::Stale, pipeline::event_for(nv));
        if next == ClaimState::Stale {
            continue;
        }
        claim.state = next;
        let a = wr
            .append(&body(&claim, nv, why.clone()))
            .map_err(internal)?;
        let active = wr
            .index()
            .active_erratum_for_text(
                claim.claim_type,
                &claim.text_sha256,
                claim.source.session.as_deref(),
            )
            .map_err(internal)?;
        if nv == Verdict::Contradicted && active.is_none() {
            pipeline::append_erratum(&mut wr, &claim, &a.receipt, &why).map_err(internal)?;
        }
        if nv == Verdict::Verified
            && let Some(row) = active
        {
            append_withdraw(
                &mut wr,
                &row,
                &claim.text_sha256,
                format!("re-probe verified: {why}"),
            )
            .map_err(|e| internal(format!("{e:?}")))?;
            // Withdraw durable before files change: a crash then leaves struck files that
            // `strike --undo` restores, not an active erratum whose strikes are gone.
            wr.sync().map_err(internal)?;
            undo_strikes(paths, dir, &row.erratum.erratum_id);
            strike_rows(
                wr.index(),
                &row.erratum.erratum_id,
                None,
                Some(StrikeEvent::ReprobeVerified),
            );
        }
    }
    wr.checkpoint(&loaded.config_sha256).map_err(internal)?;
    Ok(())
}

// ---------------------------------------------------------------- verify

/// `--expect-head INDEX:ROOT`.
fn expected_head(s: &str) -> Result<(u64, [u8; 32]), Fail> {
    let bad = || usage("--expect-head: INDEX:ROOT, the root as 64 hex digits or base64");
    let (index, root) = s.split_once(':').ok_or_else(bad)?;
    // Bounded, so a mistyped index cannot ask for billions of missing entries.
    let index = index.parse::<u64>().ok().filter(|i| *i < 1 << 24);
    let root: Option<Vec<u8>> = match root.len() {
        64 => (0..64)
            .step_by(2)
            .map(|i| u8::from_str_radix(root.get(i..i + 2)?, 16).ok())
            .collect(),
        _ => crate::bundle::b64(root),
    };
    let root = root.and_then(|r| r.try_into().ok());
    Ok((index.ok_or_else(bad)?, root.ok_or_else(bad)?))
}

fn verify(
    ctx: &Ctx,
    ledger: Option<PathBuf>,
    keys: &[String],
    against: Option<String>,
    expect_head: Option<String>,
) -> Out {
    let expected = expect_head.as_deref().map(expected_head).transpose()?;
    let against = against
        .as_deref()
        .map(crate::anchor::Against::parse)
        .transpose()?;
    let paths = ctx.paths()?;
    let dir = match ledger {
        Some(d) => d,
        None => paths
            .withsay_dir()
            .ok_or_else(|| usage("not inside a git repository"))?,
    };
    if against.is_some() && !dir.join("log").join("origin").exists() {
        return Err(usage("no ledger here: run withsay init first"));
    }
    let mut trusted = Vec::new();
    for k in keys {
        let key = PublicKey::parse_line(k.trim()).or_else(|_| PublicKey::load(Path::new(k)));
        match key {
            Ok(k) => trusted.push(k),
            Err(e) => {
                return Err(Fail(
                    exit::VERIFY_FAILED,
                    format!("cannot read key {k}: {e}"),
                ));
            }
        }
    }
    if trusted.is_empty() {
        match PublicKey::load(&paths.key_dir.join("key.pub")) {
            Ok(k) => trusted.push(k),
            Err(_) => return Err(Fail(exit::VERIFY_FAILED, "no trusted key".into())),
        }
    }
    let mut report = withsay_ledger::verify(&dir, &trusted);
    // §21.5: the local signature chain, before the anchor checks add to the report.
    let signatures = if report.ok() { "valid" } else { "invalid" };
    let history = expected.map(|(i, root)| (i, root, withsay_ledger::history(&dir, i, &root)));
    let consistent = history.as_ref().is_none_or(|(_, _, h)| h.consistent);
    let anchored = match against {
        Some(a) => Some(crate::anchor::check(ctx, &paths, &dir, a, &mut report)?),
        None => None,
    };
    let ok = report.ok() && consistent;
    let code = if ok { exit::OK } else { exit::VERIFY_FAILED };
    let head = |i: u64, root: &[u8; 32]| json!({"index": i, "root": hex(root)});
    if ctx.g.json {
        let failures: Vec<_> = report
            .failures
            .iter()
            .map(|f| json!({"step": f.step, "at": f.at, "message": f.message}))
            .collect();
        let mut out = json!({"ok": ok, "entries": report.entries, "checkpoints": report.checkpoints,
                    "unchecked_tail": report.unchecked_tail, "failures": failures});
        if let Some((_, a)) = anchored {
            out["anchor"] = a;
        }
        if let Some((i, root, h)) = &history {
            out["signatures"] = json!(signatures);
            out["history"] = json!({
                "expected_head": head(*i, root),
                "observed_head": h.observed.map(|(n, r)| head(n, &r)),
                "consistent": h.consistent,
                "unchecked_suffix": h.unchecked_suffix,
                "missing": h.missing,
            });
            out["current_state"] = json!("not_established");
        }
        ctx.say(&out.to_string());
        return Ok(code);
    }
    for f in &report.failures {
        ctx.say(&format!("FAIL step {} {}: {}", f.step, f.at, f.message));
    }
    if report.unchecked_tail > 0 {
        ctx.say(&format!(
            "warning: {} entries after the last checkpoint",
            report.unchecked_tail
        ));
    }
    if ctx.g.verbose {
        let origin = std::fs::read_to_string(dir.join("log").join("origin")).unwrap_or_default();
        for k in &trusted {
            ctx.say(&format!("vkey {}", withsay_ledger::vkey(origin.trim(), k)));
        }
    }
    if !report.failures.iter().any(|f| f.step == 6) {
        for line in anchored.map(|a| a.0).unwrap_or_default() {
            ctx.say(&line);
        }
    }
    if let Some((i, root, h)) = &history {
        ctx.say(&format!("signatures: {signatures}"));
        let observed = h
            .observed
            .map_or("none".into(), |(n, r)| format!("{n}:{}", hex(&r)));
        ctx.say(&format!(
            "history: {} with the expected head {i}:{} · observed head {observed}",
            if h.consistent {
                "consistent"
            } else {
                "NOT consistent"
            },
            hex(root)
        ));
        if let (Some(a), Some(b)) = (h.unchecked_suffix.first(), h.unchecked_suffix.last()) {
            ctx.say(&format!(
                "unchecked suffix: entries {a} to {b} follow the expected head"
            ));
        }
        if let (Some(a), Some(b)) = (h.missing.first(), h.missing.last()) {
            ctx.say(&format!("missing: entries {a} to {b}"));
        }
        ctx.say("current state: not established");
    }
    if ok {
        ctx.say(&format!(
            "ok · {} entries · {} checkpoints",
            report.entries, report.checkpoints
        ));
    } else if report.ok() {
        ctx.say("verification failed: the history is not the expected one");
    } else {
        ctx.say(&format!(
            "verification failed: {} problem(s)",
            report.failures.len()
        ));
    }
    Ok(code)
}

// ---------------------------------------------------------------- hook mode

fn read_stdin() -> Vec<u8> {
    let mut buf = Vec::new();
    let _ = std::io::stdin().take(16 << 20).read_to_end(&mut buf);
    buf
}

fn transcript_sha(path: Option<&Path>) -> Option<String> {
    let p = path?;
    if std::fs::metadata(p).ok()?.len() > 64 << 20 {
        return None;
    }
    std::fs::read(p).ok().map(|b| sha256_hex(&b))
}

/// `withsay hook <harness> <event>`: always exit 0 except D10.
fn hook(ctx: &Ctx, harness: &str, event_arg: &str, slow: bool) -> i32 {
    let allow = if event_arg == "pre-compact" { "" } else { "{}" };
    let Ok(harness) = harness.parse::<Harness>() else {
        eprintln!("withsay: unknown harness {harness}");
        print!("{allow}");
        return exit::OK;
    };
    let input = read_stdin();
    let event = match withsay_hooks::parse(harness, event_arg, &input) {
        Ok(e) => e,
        Err(e) => {
            eprintln!("withsay: {e}");
            print!("{allow}");
            return exit::OK;
        }
    };
    match handle(ctx, &event, slow) {
        Ok(Handled::Reply(reply)) => print!("{}", withsay_hooks::render(&event, &reply)),
        Ok(Handled::SlowBlock(text)) => {
            eprintln!("{text}");
            // D10: only Claude Code's main-agent `stop --slow` may exit 2.
            let subagent = matches!(event, HookEvent::Stop { subagent: true, .. });
            if harness == Harness::ClaudeCode && event_arg == "stop" && !subagent {
                return exit::CONTRADICTED;
            }
        }
        Ok(Handled::Silent) => {}
        Err(Fail(_, msg)) => {
            eprintln!("withsay: {msg}");
            if !slow {
                print!("{}", withsay_hooks::render(&event, &HookReply::Allow));
            }
        }
    }
    exit::OK
}

enum Handled {
    Reply(HookReply),
    /// `stop --slow` found a contradiction: stderr, exit 2 (D10).
    SlowBlock(String),
    /// `stop --slow` with nothing to say.
    Silent,
}

fn handle(ctx: &Ctx, event: &HookEvent, slow: bool) -> Result<Handled, Fail> {
    match event {
        HookEvent::Stop {
            harness,
            session,
            cwd,
            message,
            turn,
            agent_id,
            transcript_path,
            stop_hook_active,
            subagent,
            ..
        } => {
            let none = if slow {
                Handled::Silent
            } else {
                Handled::Reply(HookReply::Allow)
            };
            let Some(msg) = message.as_deref().filter(|m| !m.trim().is_empty()) else {
                return Ok(none);
            };
            let paths = Paths::resolve(cwd, &ctx.env).map_err(internal)?;
            if withsay_dir(&paths).is_none() {
                return Ok(none);
            }
            let loaded = load(&paths, &ctx.env, &Flags::default())?;
            let source = Source {
                harness: *harness,
                session: Some(session.clone()),
                turn: turn.clone(),
                agent_id: agent_id.clone(),
                transcript_sha256: transcript_sha(transcript_path.as_deref()),
            };
            let guarded = crate::unlearn::guard_hook(
                &paths,
                &ctx.env,
                &loaded,
                &source,
                msg,
                crate::unlearn::Site::Output {
                    subagent: *subagent,
                },
                *stop_hook_active,
            );
            if let Some((_, e)) = &guarded.error {
                eprintln!("withsay: guard: {e}");
            }
            for n in guarded.notes() {
                eprintln!("withsay: guard: {n}");
            }
            // A block is one retry: the text sent again (`stop_hook_active`) is delivered and signed as such, and
            // a repeat of a sighting already signed for this turn is not sent back again (no loop).
            let withheld = guarded
                .sentence(&loaded)
                .filter(|_| guarded.fresh || !*stop_hook_active);
            let mode = if slow { Mode::HookSlow } else { Mode::HookSync };
            let ws = pipeline::witness(
                msg,
                &source,
                cwd,
                mode,
                &ctx.env,
                &Flags::default(),
                false,
                None,
            )
            .map_err(|e| internal(format!("{e:?}")))?;
            let appended = ws.iter().any(|w| w.appended.is_some());
            crate::anchor::spawn_after_stop(ctx, cwd, loaded.config.ledger.anchor, appended);
            let block_on = &loaded.config.policy.block_stop_on;
            let blocked: Vec<Blocked> = ws
                .iter()
                .filter(|w| !w.repeat)
                .filter(|w| {
                    if slow {
                        w.verdict == Verdict::Contradicted
                    } else {
                        block_on.contains(&w.verdict)
                    }
                })
                .map(|w| Blocked {
                    excerpt: w.extracted.claim.excerpt.clone(),
                    reason: w.reason.clone(),
                    index: w.appended.as_ref().map(|a| a.index),
                })
                .collect();
            // Unrecorded verdicts (no key, lock busy) are never seen as repeats: blocking a stop
            // that a block already continued would loop without end.
            let unrecorded = ws.iter().all(|w| w.appended.is_none());
            if let Some(s) = withheld {
                let text = if blocked.is_empty() {
                    s
                } else {
                    format!("{}\n{s}", render::block_reason(&blocked))
                };
                return Ok(if slow {
                    Handled::SlowBlock(text)
                } else {
                    Handled::Reply(HookReply::Block { reason: text })
                });
            }
            Ok(match (blocked.is_empty(), slow) {
                (true, _) => none,
                _ if *stop_hook_active && unrecorded => none,
                (false, true) => Handled::SlowBlock(render::block_reason(&blocked)),
                (false, false) => Handled::Reply(HookReply::Block {
                    reason: render::block_reason(&blocked),
                }),
            })
        }
        HookEvent::PostWrite {
            cwd,
            new_text,
            session,
            ..
        } => {
            let paths = Paths::resolve(cwd, &ctx.env).map_err(internal)?;
            let Some(dir) = withsay_dir(&paths) else {
                return Ok(Handled::Reply(HookReply::Allow));
            };
            let loaded = load(&paths, &ctx.env, &Flags::default())?;
            let source = Source {
                harness: Harness::ClaudeCode,
                session: Some(session.clone()).filter(|s| !s.is_empty()),
                turn: None,
                agent_id: None,
                transcript_sha256: None,
            };
            let guarded = crate::unlearn::guard_hook(
                &paths,
                &ctx.env,
                &loaded,
                &source,
                new_text,
                crate::unlearn::Site::WriteBack,
                false,
            );
            if let Some((_, e)) = &guarded.error {
                eprintln!("withsay: guard: {e}");
            }
            for n in guarded.notes() {
                eprintln!("withsay: guard: {n}");
            }
            if let Some(s) = guarded.sentence(&loaded) {
                return Ok(Handled::Reply(HookReply::Block { reason: s }));
            }
            let ledger = Ledger::open(&dir).map_err(internal)?;
            let errata = ledger.index().active_errata().map_err(internal)?;
            let usable: Vec<&ErratumRow> = errata
                .iter()
                .filter(|e| !e.excerpt.starts_with("sha256:"))
                .collect();
            let needles: Vec<&str> = usable.iter().map(|e| e.excerpt.as_str()).collect();
            Ok(Handled::Reply(
                match withsay_trace::reasserts(new_text, &needles) {
                    Some(i) => HookReply::Block {
                        reason: usable[i].erratum.text.clone(),
                    },
                    None => HookReply::Allow,
                },
            ))
        }
        _ => Ok(Handled::Reply(HookReply::Allow)),
    }
}

pub(crate) fn erratum_lines(rows: &[ErratumRow]) -> Vec<ErratumLine> {
    rows.iter()
        .map(|r| ErratumLine {
            id: r.erratum.erratum_id.clone(),
            excerpt: r.excerpt.clone(),
            date: r.date.clone(),
            reason: r.reason.clone(),
            receipt_index: r.receipt_index,
        })
        .collect()
}

/// `errata --inject <harness>`: the SessionStart handler (D13). Always exit 0.
fn inject(ctx: &Ctx, harness: &str) -> i32 {
    // OpenCode takes plain text; Claude Code and Codex SessionStart take the hook JSON.
    let plain = harness == "opencode";
    let allow = if plain { "" } else { "{}" };
    let Ok(h) = harness.parse::<Harness>() else {
        eprintln!("withsay: unknown harness {harness}");
        print!("{allow}");
        return exit::OK;
    };
    // An interactive terminal means no hook input: print errata, take no snapshot.
    let event = if std::io::stdin().is_terminal() {
        None
    } else {
        match withsay_hooks::parse(h, "session-start", &read_stdin()) {
            Ok(e) => Some(e),
            Err(e) => {
                eprintln!("withsay: {e}");
                None
            }
        }
    };
    let cwd = match &event {
        Some(HookEvent::SessionStart { cwd, .. }) | Some(HookEvent::Stop { cwd, .. }) => {
            cwd.clone()
        }
        _ => ctx.cwd.clone(),
    };
    let text = match errata_for_session(ctx, &cwd, event.as_ref()) {
        Ok(t) => t,
        Err(Fail(_, msg)) => {
            eprintln!("withsay: {msg}");
            String::new()
        }
    };
    if plain {
        print!("{text}");
        return exit::OK;
    }
    let reply = if text.is_empty() {
        HookReply::Allow
    } else {
        HookReply::Context { text }
    };
    let event = event.unwrap_or_else(|| HookEvent::SessionStart {
        harness: h,
        session: String::new(),
        cwd,
        source: String::new(),
    });
    print!("{}", withsay_hooks::render(&event, &reply));
    exit::OK
}

fn errata_for_session(ctx: &Ctx, cwd: &Path, event: Option<&HookEvent>) -> Result<String, Fail> {
    let paths = Paths::resolve(cwd, &ctx.env).map_err(internal)?;
    let (Some(repo), Some(dir)) = (paths.repo_root.clone(), withsay_dir(&paths)) else {
        return Ok(String::new());
    };
    // After a compaction the session goes on: its start state is the one already taken.
    if let Some(HookEvent::SessionStart {
        session, source, ..
    }) = event
        && source != "compact"
        && let Err(e) = withsay_probe::snapshot::take(&repo, &dir, session)
    {
        eprintln!("withsay: snapshot: {e}");
    }
    let ledger = Ledger::open(&dir).map_err(internal)?;
    let rows = ledger.index().active_errata().map_err(internal)?;
    let mut text = render::errata_text(&erratum_lines(&rows), Some(1500));
    // U15: one fixed notice per active withholding; it never quotes the subject.
    let privacy = load(&paths, &ctx.env, &Flags::default())?.config.privacy;
    for n in crate::unlearn::notices(ledger.index(), &privacy) {
        if let Some(t) = n["text"].as_str() {
            if !text.is_empty() && !text.ends_with('\n') {
                text.push('\n');
            }
            text.push_str(t);
            text.push('\n');
        }
    }
    Ok(text)
}

// ---------------------------------------------------------------- errata

fn list_errata(ctx: &Ctx) -> Out {
    let paths = ctx.paths()?;
    let (_, ledger) = open(&paths)?;
    let rows = ledger.index().active_errata().map_err(internal)?;
    if ctx.g.json {
        let list: Vec<_> = rows.iter().map(|r| &r.erratum).collect();
        ctx.say(&serde_json::to_string(&list).map_err(internal)?);
    } else if rows.is_empty() {
        ctx.say("no active errata");
    } else if !ctx.g.quiet {
        print!("{}", render::errata_text(&erratum_lines(&rows), None));
    }
    Ok(exit::OK)
}

fn journal(dir: &Path, erratum_id: &str) -> PathBuf {
    dir.join("journal").join(format!("{erratum_id}.jsonl"))
}

/// Undoes applied strikes of an erratum, if any; problems are reported, not fatal.
fn undo_strikes(paths: &Paths, dir: &Path, erratum_id: &str) -> Option<UndoReport> {
    let repo = paths.repo_root.as_ref()?;
    if !journal(dir, erratum_id).exists() {
        return None;
    }
    match withsay_strike::undo(erratum_id, repo, &dir.join("journal")) {
        Ok(r) => {
            for (p, why) in &r.not_restored {
                eprintln!("withsay: not restored {}: {why}", p.display());
            }
            Some(r)
        }
        Err(e) => {
            eprintln!("withsay: undo {erratum_id}: {e}");
            None
        }
    }
}

fn withdraw(ctx: &Ctx, id: &str) -> Out {
    let paths = ctx.paths()?;
    let loaded = load(&paths, &ctx.env, &Flags::default())?;
    let (dir, mut ledger) = open(&paths)?;
    let row = ledger
        .index()
        .erratum(id)
        .map_err(internal)?
        .ok_or_else(|| usage(format!("no erratum {id}")))?;
    if row.erratum.status == ErratumStatus::Withdrawn {
        ctx.say(&format!("{id} is already withdrawn"));
        return Ok(exit::OK);
    }
    withdraw_erratum(
        &paths,
        &loaded,
        &dir,
        &mut ledger,
        &row,
        "withdrawn by the user",
    )?;
    ctx.say(&format!("{id} withdrawn"));
    Ok(exit::OK)
}

/// Undoes applied strikes, then appends `Erratum{withdraw}` and a checkpoint
/// (`errata --withdraw` and the `unstrike` op).
pub(crate) fn withdraw_erratum(
    paths: &Paths,
    loaded: &Loaded,
    dir: &Path,
    ledger: &mut Ledger,
    row: &ErratumRow,
    why: &str,
) -> Result<(Option<UndoReport>, withsay_ledger::Appended), Fail> {
    let id = &row.erratum.erratum_id;
    let text_sha = claim_text_sha(ledger, &row.erratum.claim_id)?;
    let signer = Signer::load(&paths.key_dir).map_err(internal)?;
    let undone = undo_strikes(paths, dir, id);
    strike_rows(ledger.index(), id, None, Some(StrikeEvent::Undo));
    let mut wr = ledger
        .writer(&signer, Duration::from_secs(1))
        .map_err(internal)?;
    let a = append_withdraw(&mut wr, row, &text_sha, why.into())
        .map_err(|e| internal(format!("{e:?}")))?;
    wr.checkpoint(&loaded.config_sha256).map_err(internal)?;
    Ok((undone, a))
}

pub(crate) fn claim_text_sha(ledger: &Ledger, claim_id: &str) -> Result<String, Fail> {
    ledger
        .index()
        .claim(claim_id)
        .map_err(internal)?
        .and_then(|r| r.claim)
        .map(|c| c.text_sha256)
        .ok_or_else(|| internal(format!("claim {claim_id} not in the index")))
}

/// Moves strike rows (all of the erratum's, or one occurrence) by `ev` via `strike_transition`.
/// `ev = None` proposes: None → Proposed is creation; a declined or withdrawn strike may be proposed again.
fn strike_rows(index: &Index, erratum_id: &str, occ: Option<i64>, ev: Option<StrikeEvent>) {
    let rows = index.strikes(erratum_id).unwrap_or_default();
    let Some(ev) = ev else {
        let live = |s: &StrikeState| matches!(s, StrikeState::Proposed | StrikeState::Applied);
        if let Some(o) = occ
            && !rows.iter().any(|(r, s)| *r == o && live(s))
        {
            let _ = index.set_strike(erratum_id, o, StrikeState::Proposed);
        }
        return;
    };
    for (r, s) in rows {
        if occ.is_none_or(|o| o == r)
            && let Some(next) = strike_transition(s, ev)
        {
            let _ = index.set_strike(erratum_id, r, next);
        }
    }
}

// ---------------------------------------------------------------- trace [v0.3]

pub(crate) fn find_claim(ledger: &Ledger, id: &str) -> Result<(ReceiptRow, Claim), Fail> {
    let row = ledger
        .index()
        .claim(id)
        .map_err(internal)?
        .ok_or_else(|| usage(format!("no claim {id}")))?;
    let claim = row
        .claim
        .clone()
        .ok_or_else(|| usage(format!("no claim {id}")))?;
    Ok((row, claim))
}

/// Traces a claim over files, commits and its PR; stores and returns the occurrences.
pub(crate) fn trace_claim(
    ctx: &Ctx,
    paths: &Paths,
    config: &Config,
    dir: &Path,
    ledger: &Ledger,
    claim: &Claim,
) -> Result<(Vec<withsay_core::Occurrence>, Vec<withsay_trace::Target>), Fail> {
    let repo = paths
        .repo_root
        .clone()
        .ok_or_else(|| usage("not inside a git repository"))?;
    let mut targets = withsay_trace::file_targets(paths, &ctx.cwd, config, None);
    let head = claim
        .source
        .session
        .as_deref()
        .and_then(|s| withsay_probe::snapshot::load(dir, s).ok())
        .and_then(|s| s.head);
    for (sha, msg, time) in
        withsay_probe::gitread::commit_messages(&repo, head.as_deref()).unwrap_or_default()
    {
        targets.push(withsay_trace::Target {
            kind: ArtifactKind::Commit,
            locator: sha,
            format: withsay_trace::Format::Plain,
            text: msg,
            first_seen: time,
        });
    }
    if let (Some(n), Some(slug)) = (claim.object.pr, withsay_probe::gitread::github_slug(&repo)) {
        targets.extend(pr_targets(ctx, &repo, dir, config, &slug, n));
    }
    let occs = withsay_trace::trace(&claim.id, &claim.excerpt, &targets);
    let stored = ledger
        .index()
        .put_occurrences(&claim.id, &occs)
        .map_err(internal)?;
    Ok((stored, targets))
}

fn pr_targets(
    ctx: &Ctx,
    repo: &Path,
    dir: &Path,
    config: &Config,
    slug: &str,
    n: u64,
) -> Vec<withsay_trace::Target> {
    let pctx = ProbeCtx {
        repo_root: repo,
        withsay_dir: Some(dir),
        config,
        session: None,
        offline: false,
        deadline: Instant::now() + Duration::from_secs(10),
    };
    let mut out = Vec::new();
    let url = format!("https://github.com/{slug}/pull/{n}");
    if let Ok((200, pr, _)) =
        withsay_probe::github::get(&format!("/repos/{slug}/pulls/{n}"), &pctx, &ctx.env)
    {
        out.push(withsay_trace::Target {
            kind: ArtifactKind::Pr,
            locator: format!("{url}#body"),
            format: withsay_trace::Format::Plain,
            text: format!(
                "{}\n\n{}",
                pr["title"].as_str().unwrap_or(""),
                pr["body"].as_str().unwrap_or("")
            ),
            first_seen: pr["created_at"].as_str().unwrap_or("").into(),
        });
    }
    if let Ok((200, list, _)) = withsay_probe::github::get(
        &format!("/repos/{slug}/issues/{n}/comments"),
        &pctx,
        &ctx.env,
    ) {
        for c in list.as_array().into_iter().flatten() {
            out.push(withsay_trace::Target {
                kind: ArtifactKind::Pr,
                locator: format!("{url}#issuecomment-{}", c["id"]),
                format: withsay_trace::Format::Plain,
                text: c["body"].as_str().unwrap_or("").into(),
                first_seen: c["created_at"].as_str().unwrap_or("").into(),
            });
        }
    }
    out
}

fn name_of<T: serde::Serialize>(v: &T) -> String {
    serde_json::to_value(v)
        .ok()
        .and_then(|v| v.as_str().map(String::from))
        .unwrap_or_default()
}

fn tilde(path: &str, env: &Env) -> String {
    match env
        .get("HOME")
        .filter(|h| !h.is_empty())
        .and_then(|h| path.strip_prefix(h))
    {
        Some(rest) if rest.starts_with('/') => format!("~{rest}"),
        _ => path.to_string(),
    }
}

fn trace(ctx: &Ctx, id: &str, extra: Vec<String>, embeddings: bool) -> Out {
    if embeddings {
        return Err(usage("--embeddings is not available in this version"));
    }
    let paths = ctx.paths()?;
    let mut loaded = load(&paths, &ctx.env, &Flags::default())?;
    loaded.config.trace.paths.extend(extra);
    let (dir, ledger) = open(&paths)?;
    let (row, claim) = find_claim(&ledger, id)?;
    let (occs, targets) = trace_claim(ctx, &paths, &loaded.config, &dir, &ledger, &claim)?;
    if ctx.g.json {
        ctx.say(&serde_json::to_string(&occs).map_err(internal)?);
        return Ok(exit::OK);
    }
    let verdict = row.verdict.map_or("UNWITNESSED", render::verdict_word);
    let mut out = format!(
        "claim   \"{}\"   {verdict}   receipt {}\n",
        claim.excerpt,
        render::display_id(row.index)
    );
    for o in &occs {
        let head = format!(
            "  {:<9}{:<14}",
            name_of(&o.stage),
            name_of(&o.artifact_kind)
        );
        if o.artifact_kind == ArtifactKind::Commit {
            let first = targets
                .iter()
                .find(|t| t.locator == o.locator)
                .and_then(|t| t.text.lines().next())
                .unwrap_or("");
            let short: String = o.locator.chars().take(7).collect();
            out += &format!("{head}{short}  \"{first}\"\n");
        } else {
            let bytes = match (o.byte_start, o.byte_end) {
                (Some(a), Some(b)) => format!("   bytes {a}-{b}"),
                _ => String::new(),
            };
            out += &format!("{head}{}{bytes}\n", tilde(&o.locator, &ctx.env));
        }
    }
    let in_place = editable(&occs);
    out += &format!(
        "{} places. {in_place} can be struck in place. {} need an erratum attached.",
        occs.len(),
        occs.len() - in_place
    );
    ctx.say(&out);
    Ok(exit::OK)
}

/// Occurrences that can be struck in place.
pub(crate) fn editable(occs: &[withsay_core::Occurrence]) -> usize {
    occs.iter()
        .filter(|o| o.artifact_kind.editable() && o.stage == withsay_core::Stage::Exact)
        .count()
}

// ---------------------------------------------------------------- strike [v0.3]

fn plan_occurrence(plan: &withsay_strike::Plan, occs: &[withsay_core::Occurrence]) -> Option<i64> {
    use withsay_strike::Plan;
    match plan {
        Plan::Edit(e) => Some(e.occurrence_id),
        Plan::GitNote { commit, .. } => occs
            .iter()
            .find(|o| o.artifact_kind == ArtifactKind::Commit && &o.locator == commit)
            .and_then(|o| o.id),
        Plan::PrComment { number, .. } => occs
            .iter()
            .find(|o| {
                o.artifact_kind == ArtifactKind::Pr
                    && o.locator.contains(&format!("/pull/{number}"))
            })
            .and_then(|o| o.id),
        Plan::InjectOnly { .. } | Plan::Skipped { .. } => None,
    }
}

fn confirm(n: usize) -> bool {
    if !std::io::stdin().is_terminal() || !std::io::stdout().is_terminal() {
        return false;
    }
    print!("Apply {n} strike(s)? [y/N] ");
    let _ = std::io::stdout().flush();
    let mut line = String::new();
    let _ = std::io::stdin().read_line(&mut line);
    line.trim().eq_ignore_ascii_case("y")
}

fn strike(ctx: &Ctx, id: &str, apply: bool, dry_run: bool) -> Out {
    let paths = ctx.paths()?;
    let loaded = load(&paths, &ctx.env, &Flags::default())?;
    let config = &loaded.config;
    if config.policy.strike == StrikePolicy::Off {
        return Err(usage("policy.strike is off"));
    }
    let (dir, mut ledger) = open(&paths)?;
    let (row, claim) = find_claim(&ledger, id)?;
    if row.verdict != Some(Verdict::Contradicted) {
        return Err(usage("only a CONTRADICTED claim can be struck"));
    }
    let erow = ledger
        .index()
        .erratum_for_claim(&claim.id)
        .map_err(internal)?
        .filter(|e| e.erratum.status == ErratumStatus::Active)
        .ok_or_else(|| usage("the claim has no active erratum"))?;
    let sp = plan_strike(ctx, &paths, config, &dir, &ledger, claim, erow)?;
    for p in &sp.plans {
        ctx.say(&withsay_strike::preview(p));
    }
    let go = apply
        || (!dry_run && config.policy.strike == StrikePolicy::Auto)
        || (!dry_run && !sp.actionable.is_empty() && confirm(sp.actionable.len()));
    if !go {
        if !dry_run && !apply && std::io::stdin().is_terminal() && std::io::stdout().is_terminal() {
            for (_, occ) in &sp.actionable {
                if let Some(o) = occ {
                    strike_rows(
                        ledger.index(),
                        &sp.eid,
                        Some(*o),
                        Some(StrikeEvent::Decline),
                    );
                }
            }
        }
        return Ok(exit::OK);
    }
    let struck = apply_strike(ctx, &paths, &loaded, &dir, &mut ledger, &sp)?;
    if !struck.locations.is_empty() {
        ctx.say(&format!(
            "{}: struck in {} place(s)",
            sp.eid,
            struck.locations.len()
        ));
    }
    if struck.notes {
        ctx.say("git notes were added locally. To share them: git push origin refs/notes/withsay");
    }
    Ok(if struck.failed {
        exit::INTERNAL
    } else {
        exit::OK
    })
}

/// A traced and planned strike of one CONTRADICTED claim with an active erratum.
pub(crate) struct StrikePlan {
    pub eid: String,
    pub erow: ErratumRow,
    pub claim: Claim,
    pub plans: Vec<withsay_strike::Plan>,
    /// Indexes into `plans` that `apply` acts on, with their occurrence id.
    pub actionable: Vec<(usize, Option<i64>)>,
}

/// Traces, plans and marks the actionable strikes PROPOSED. The caller checked verdict and erratum.
pub(crate) fn plan_strike(
    ctx: &Ctx,
    paths: &Paths,
    config: &Config,
    dir: &Path,
    ledger: &Ledger,
    claim: Claim,
    erow: ErratumRow,
) -> Result<StrikePlan, Fail> {
    let eid = erow.erratum.erratum_id.clone();
    let (occs, _) = trace_claim(ctx, paths, config, dir, ledger, &claim)?;
    let plans = withsay_strike::plan(&eid, &erow.reason, &erow.erratum.receipt, &occs);
    let actionable: Vec<(usize, Option<i64>)> = plans
        .iter()
        .enumerate()
        .filter(|(_, p)| {
            !matches!(
                p,
                withsay_strike::Plan::InjectOnly { .. } | withsay_strike::Plan::Skipped { .. }
            )
        })
        .map(|(i, p)| (i, plan_occurrence(p, &occs)))
        .collect();
    for (_, occ) in &actionable {
        if let Some(o) = occ {
            strike_rows(ledger.index(), &eid, Some(*o), None);
        }
    }
    Ok(StrikePlan {
        eid,
        erow,
        claim,
        plans,
        actionable,
    })
}

pub(crate) struct Struck {
    pub locations: Vec<withsay_core::Location>,
    /// The `strike` erratum receipt, when anything was struck.
    pub receipt: Option<String>,
    pub notes: bool,
    pub failed: bool,
}

/// Applies the actionable plans and records one `Erratum{strike}` receipt with the locations.
pub(crate) fn apply_strike(
    ctx: &Ctx,
    paths: &Paths,
    loaded: &Loaded,
    dir: &Path,
    ledger: &mut Ledger,
    sp: &StrikePlan,
) -> Result<Struck, Fail> {
    let repo = paths
        .repo_root
        .clone()
        .ok_or_else(|| usage("not inside a git repository"))?;
    let needs_token = sp
        .actionable
        .iter()
        .any(|(i, _)| matches!(sp.plans[*i], withsay_strike::Plan::PrComment { .. }));
    let token = needs_token
        .then(|| withsay_probe::github::token(&loaded.config, &ctx.env))
        .flatten();
    let mut out = Struck {
        locations: Vec::new(),
        receipt: None,
        notes: false,
        failed: false,
    };
    for (i, occ) in &sp.actionable {
        let p = &sp.plans[*i];
        match withsay_strike::apply(
            &sp.eid,
            p,
            &repo,
            &dir.join("journal"),
            &ctx.env,
            token.as_deref(),
        ) {
            Ok(loc) => {
                if let Some(o) = occ {
                    strike_rows(
                        ledger.index(),
                        &sp.eid,
                        Some(*o),
                        Some(StrikeEvent::Approve),
                    );
                }
                out.notes |= matches!(p, withsay_strike::Plan::GitNote { .. });
                out.locations.push(loc);
            }
            Err(e) => {
                eprintln!("withsay: {e}; run withsay strike again to re-trace");
                out.failed = true;
            }
        }
    }
    if !out.locations.is_empty() {
        let signer = Signer::load(&paths.key_dir).map_err(internal)?;
        let mut erratum = sp.erow.erratum.clone();
        erratum.locations.extend(out.locations.iter().cloned());
        let mut wr = ledger
            .writer(&signer, Duration::from_secs(1))
            .map_err(internal)?;
        let a = wr
            .append(&ReceiptBody::Erratum {
                claim_id: sp.claim.id.clone(),
                text_sha256: sp.claim.text_sha256.clone(),
                action: ErratumAction::Strike,
                erratum,
                reason: sp.erow.reason.clone(),
            })
            .map_err(internal)?;
        wr.checkpoint(&loaded.config_sha256).map_err(internal)?;
        out.receipt = Some(a.receipt);
    }
    Ok(out)
}

fn strike_undo(ctx: &Ctx, eid: &str) -> Out {
    let paths = ctx.paths()?;
    let loaded = load(&paths, &ctx.env, &Flags::default())?;
    let (dir, mut ledger) = open(&paths)?;
    let repo = paths
        .repo_root
        .clone()
        .ok_or_else(|| usage("not inside a git repository"))?;
    let row = ledger
        .index()
        .erratum(eid)
        .map_err(internal)?
        .ok_or_else(|| usage(format!("no erratum {eid}")))?;
    let text_sha = claim_text_sha(&ledger, &row.erratum.claim_id)?;
    let report = withsay_strike::undo(eid, &repo, &dir.join("journal")).map_err(internal)?;
    strike_rows(ledger.index(), eid, None, Some(StrikeEvent::Undo));
    let signer = Signer::load(&paths.key_dir).map_err(internal)?;
    let mut erratum = row.erratum.clone();
    erratum.status = ErratumStatus::Withdrawn;
    let mut wr = ledger
        .writer(&signer, Duration::from_secs(1))
        .map_err(internal)?;
    wr.append(&ReceiptBody::Erratum {
        claim_id: erratum.claim_id.clone(),
        text_sha256: text_sha,
        action: ErratumAction::Undo,
        erratum,
        reason: "strike undone".into(),
    })
    .map_err(internal)?;
    wr.checkpoint(&loaded.config_sha256).map_err(internal)?;
    for p in &report.restored {
        ctx.say(&format!("restored   {}", p.display()));
    }
    for p in &report.identical {
        ctx.say(&format!("identical  {}", p.display()));
    }
    for n in &report.notes_removed {
        ctx.say(&format!("note removed from {n}"));
    }
    for (p, why) in &report.not_restored {
        ctx.say(&format!("NOT restored {}: {why}", p.display()));
    }
    Ok(if report.not_restored.is_empty() {
        exit::OK
    } else {
        exit::INTERNAL
    })
}
