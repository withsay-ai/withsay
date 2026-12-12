//! `withsay lineage` (design `docs/design/lineage.md` §7): a read-only picture of what the ledger
//! recorded about one claim, source or file. The command appends nothing to the ledger and takes no
//! ledger lock. It reads `log/entries.jsonl` directly (as `watch` does); the index is opened only
//! when `--signed-only` is absent, and only the claims `needs_local` names are read from it.

use crate::cmd::{Ctx, Fail, Out, internal, load, usage};
use crate::pipeline::withsay_dir;
use serde_json::json;
use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;
use withsay_core::git::{self, GitCmd};
use withsay_core::{Config, Flags, Paths, exit, sha256_hex};
use withsay_ledger::anchor::{ANCHOR_REF, check_rekor, newest_rekor_entry, parse_rekor_key};
use withsay_ledger::{Checkpoint, Ledger, PublicKey};
use withsay_lineage as wl;

/// Past this many entries the command says it is verifying (to stderr, when stdout is free).
const VERIFY_NOTICE: usize = 20_000;

/// What `--redact` leaves out of every document (printed in the summary; §6.4).
const LEFT_OUT: &str = "excerpts, reasons, erratum text, claim objects, turns, agent ids, transcript hashes, probe inputs and observations (all but the rule), byte ranges, time of day, ledger origin, key ids, the subject as typed, absolute receipt indexes, verification messages";

#[derive(Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum Format {
    Html,
    Svg,
    Json,
    Dot,
}

impl Format {
    fn ext(self) -> &'static str {
        match self {
            Format::Html => "html",
            Format::Svg => "svg",
            Format::Json => "json",
            Format::Dot => "dot",
        }
    }
}

#[derive(clap::Args)]
pub struct Args {
    /// erratum:E-0042 (or E-0042), claim:<id or prefix>, source:sha256:<hex>, file:<path>, withholding:W-0042 (or W-0042); none draws the overview.
    subject: Option<String>,
    #[arg(
        long,
        value_enum,
        default_value = "html",
        conflicts_with = "check_bundle"
    )]
    format: Format,
    /// Output file (default: withsay-lineage-<subject>.<ext> in the current directory; `-` is stdout).
    #[arg(long, value_name = "PATH|-", conflicts_with_all = ["bundle", "check_bundle"])]
    out: Option<String>,
    /// Leave out receipts of this subject dated before this day (UTC); a boundary node counts them.
    #[arg(long, value_name = "YYYY-MM-DD", conflicts_with = "check_bundle")]
    since: Option<String>,
    /// Narrow the overview to one session.
    #[arg(long, conflicts_with = "check_bundle")]
    session: Option<String>,
    /// Draw kinds, standings, counts and hashes only (forced when privacy.store_excerpts is false).
    #[arg(long, conflicts_with = "check_bundle")]
    redact: bool,
    /// Do not open the local index; draw signed evidence only.
    #[arg(long, conflicts_with = "check_bundle")]
    signed_only: bool,
    /// Skip signature and chain verification; every chain state is drawn as not run.
    #[arg(long, conflicts_with_all = ["check_bundle", "bundle"])]
    no_verify: bool,
    /// Trusted public key (a `withsay-ed25519 <base64>` line or a key file); default is the local key. Repeatable.
    #[arg(long)]
    key: Vec<String>,
    /// Cap on drawn nodes (50 to 2000); what exceeds it is folded into counted nodes.
    #[arg(long, default_value_t = 400, value_parser = clap::value_parser!(u32).range(50..=2000), conflicts_with = "check_bundle")]
    max_nodes: u32,
    /// Open the written HTML file with the platform opener.
    #[arg(long, conflicts_with_all = ["bundle", "check_bundle"])]
    open: bool,
    /// Write the evidence bundle (a directory that must not exist) for SUBJECT instead of one file.
    #[arg(
        long,
        value_name = "DIR",
        requires = "subject",
        conflicts_with = "check_bundle"
    )]
    bundle: Option<PathBuf>,
    /// Re-check an evidence bundle offline (signatures, inclusion, citations, rebuild).
    #[arg(long, value_name = "DIR", conflicts_with = "subject")]
    check_bundle: Option<PathBuf>,
    /// With --check-bundle: refuse to run unless at least one --key is given (the bundle's own keys are not a trust root).
    #[arg(long, requires = "check_bundle")]
    require_key: bool,
}

impl Args {
    /// The same command for one withholding, as the withholding command group calls it; that group's `--redact`
    /// is this command's flag too.
    pub(crate) fn for_withholding(mut self, redact: bool) -> Result<Args, Fail> {
        let w = self
            .subject
            .as_deref()
            .map(|s| s.strip_prefix("withholding:").unwrap_or(s));
        match w {
            Some(w) if is_w_id(w) => self.subject = Some(format!("withholding:{w}")),
            _ => {
                return Err(usage("a withholding id such as W-0042 is needed"));
            }
        }
        self.redact |= redact;
        Ok(self)
    }
}

/// `W-` and digits, the id a withholding is given when it is applied.
fn is_w_id(s: &str) -> bool {
    s.strip_prefix("W-")
        .is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()))
}

pub(crate) fn lineage_err(e: wl::LineageError) -> Fail {
    match e {
        wl::LineageError::NotFound(m) => usage(m),
        wl::LineageError::Ambiguous(c) => {
            let shown: Vec<&str> = c.iter().take(10).map(String::as_str).collect();
            usage(format!(
                "the subject matches {} candidates; name one of:\n  {}",
                c.len(),
                shown.join("\n  ")
            ))
        }
        wl::LineageError::OverCap { kept } => usage(format!(
            "{kept} nodes cannot be folded under the cap; narrow with --since or raise --max-nodes"
        )),
        wl::LineageError::Io(m) => internal(m),
    }
}

fn is_day(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 10
        && b[4] == b'-'
        && b[7] == b'-'
        && b.iter()
            .enumerate()
            .all(|(i, c)| matches!(i, 4 | 7) || c.is_ascii_digit())
        && (1..=12).contains(&s[5..7].parse::<u32>().unwrap_or(0))
        && (1..=31).contains(&s[8..10].parse::<u32>().unwrap_or(0))
}

fn slug(id: &str) -> String {
    id.chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .take(48)
        .collect()
}

/// `file:` arguments and bare arguments naming an existing file become `file:<path relative to
/// the repository root>` (absolute when outside it); everything else is passed through as typed.
fn normalise(ctx: &Ctx, paths: &Paths, arg: &str) -> String {
    let known = ["erratum:", "claim:", "source:", "withholding:"];
    let path = if let Some(p) = arg.strip_prefix("file:") {
        p
    } else {
        let id_like = arg.contains("sha256:")
            || known.iter().any(|k| arg.starts_with(k))
            || (arg.len() >= 6
                && arg.len() <= 26
                && arg.bytes().all(|b| b.is_ascii_alphanumeric()))
            || (arg.starts_with("E-") && arg[2..].bytes().all(|b| b.is_ascii_digit()))
            || is_w_id(arg);
        if id_like || !ctx.cwd.join(arg).is_file() {
            return arg.to_string();
        }
        arg
    };
    let abs = ctx.cwd.join(path);
    let root = canonical_root(paths);
    let rel = root
        .as_deref()
        .and_then(|r| abs.strip_prefix(r).ok())
        .unwrap_or(&abs);
    format!("file:{}", rel.to_string_lossy().replace('\\', "/"))
}

/// The repository root as a receipt records a path under it (`trace` canonicalises), so that `/var/...` and
/// `/private/var/...` are one place and a path under the root is drawn relative to it.
fn canonical_root(paths: &withsay_core::Paths) -> Option<PathBuf> {
    paths
        .repo_root
        .as_ref()
        .map(|r| r.canonicalize().unwrap_or_else(|_| r.clone()))
}

fn all_claim_ids(entries: &[wl::Entry]) -> Vec<String> {
    let ids: std::collections::BTreeSet<&str> = entries
        .iter()
        .filter_map(|e| e.statement.as_ref()?.predicate.claim.as_ref())
        .map(|c| c.id.as_str())
        .collect();
    ids.into_iter().map(String::from).collect()
}

/// The unsigned index rows of the named claims. `Ledger::open` brings the index up to date.
pub(crate) fn read_local(dir: &Path, ids: &[String]) -> Result<wl::Local, String> {
    let ledger = Ledger::open(dir).map_err(|e| e.to_string())?;
    let ix = ledger.index();
    let ids: std::collections::BTreeSet<&String> = ids.iter().collect();
    let mut local = wl::Local {
        occurrences: Vec::new(),
        strikes: Vec::new(),
    };
    for id in ids {
        local
            .occurrences
            .extend(ix.occurrences(id).map_err(|e| e.to_string())?);
        if let Some(e) = ix.erratum_for_claim(id).map_err(|e| e.to_string())? {
            let eid = e.erratum.erratum_id;
            for (occ, state) in ix.strikes(&eid).map_err(|e| e.to_string())? {
                local.strikes.push((eid.clone(), occ, state));
            }
        }
    }
    Ok(local)
}

fn trusted_keys(paths: &Paths, args: &[String]) -> Result<Vec<PublicKey>, Fail> {
    let mut trusted = Vec::new();
    for k in args {
        let key = PublicKey::parse_line(k.trim()).or_else(|_| PublicKey::load(Path::new(k)));
        trusted.push(key.map_err(|e| usage(format!("cannot read key {k}: {e}")))?);
    }
    if trusted.is_empty() {
        // No key is not an abort: the empty list makes verify's step 1 fail, and the failure is drawn.
        if let Ok(k) = PublicKey::load(&paths.key_dir.join("key.pub")) {
            trusted.push(k);
        }
    }
    Ok(trusted)
}

fn rekor_state(dir: &Path, cfg: &Config, keys: &[PublicKey]) -> wl::Rekor {
    let Some((_, path)) = newest_rekor_entry(dir) else {
        return wl::Rekor::None;
    };
    let checked = (|| -> Result<(), String> {
        let key = cfg
            .ledger
            .rekor_key
            .as_deref()
            .map(parse_rekor_key)
            .transpose()?;
        let entry = std::fs::read(&path).map_err(|e| e.to_string())?;
        let text = std::fs::read_to_string(dir.join("log").join("checkpoints.txt"))
            .map_err(|e| e.to_string())?;
        let cps: Vec<Checkpoint> = Checkpoint::parse_all(&text)
            .map_err(|e| e.to_string())?
            .into_iter()
            .map(|c| c.0)
            .collect();
        check_rekor(&entry, &cps, keys, key.as_ref()).map(|_| ())
    })();
    if checked.is_ok() {
        wl::Rekor::StoredOk
    } else {
        wl::Rekor::StoredFailed
    }
}

/// Runs `withsay_ledger::verify` and fills `Verified`. Also returns the trusted keys after rotations.
fn verify_ledger(
    paths: &Paths,
    dir: &Path,
    key_args: &[String],
    cfg: &Config,
) -> Result<(wl::Verified, Vec<PublicKey>), Fail> {
    let trusted = trusted_keys(paths, key_args)?;
    let rep = withsay_ledger::verify(dir, &trusted);
    let first_failed_index = rep
        .failures
        .iter()
        .filter_map(|f| f.at.strip_prefix("entry ")?.parse::<u64>().ok())
        .min()
        // A failure that names no entry (keys, checkpoints) leaves nothing drawn as verified.
        .or(if rep.ok() { None } else { Some(0) });
    let git_remote = dir.parent().is_some_and(|repo| {
        git::run(
            repo,
            GitCmd::RevParse {
                args: &["--verify", "--quiet", ANCHOR_REF],
            },
            Duration::from_secs(10),
        )
        .is_ok_and(|o| o.status == 0)
    });
    let v = wl::Verified {
        state: if rep.ok() {
            wl::VerifyState::Ok
        } else {
            wl::VerifyState::Failed
        },
        checkpoints: rep.checkpoints,
        unchecked_tail: rep.unchecked_tail,
        first_failed_index,
        rekor: rekor_state(dir, cfg, &rep.keys),
        git_remote,
        failures: rep.failures,
    };
    Ok((v, rep.keys))
}

pub(crate) fn not_run() -> wl::Verified {
    wl::Verified {
        state: wl::VerifyState::NotRun,
        failures: Vec::new(),
        checkpoints: 0,
        unchecked_tail: 0,
        first_failed_index: None,
        rekor: wl::Rekor::None,
        git_remote: false,
    }
}

fn summary(
    doc: &wl::Doc,
    verify: wl::VerifyState,
    redacted: Option<wl::RedactedBy>,
    dest: &str,
) -> String {
    let count = |it: Vec<&str>| {
        let mut m: BTreeMap<&str, usize> = BTreeMap::new();
        for k in it {
            *m.entry(k).or_default() += 1;
        }
        m.into_iter()
            .map(|(k, n)| format!("{k} {n}"))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let mut s = format!(
        "lineage {} ({})\nstatus: {}: {}\n",
        doc.subject.id,
        doc.subject.kind.as_str(),
        doc.status.as_str(),
        doc.statement
    );
    if doc.subject.kind == wl::SubjectKind::Overview {
        s += &format!("subjects: {}\n", doc.subjects.len());
    } else {
        s += &format!(
            "nodes: {} ({})\nstanding: {}\nedges: {}, evidence items: {}\nnot drawn: {} nodes, {} evidence items\n",
            doc.nodes.len(),
            count(doc.nodes.iter().map(|n| n.kind.as_str()).collect()),
            count(doc.nodes.iter().map(|n| n.standing.as_str()).collect()),
            doc.edges.len(),
            doc.evidence.len(),
            doc.folded.nodes,
            doc.folded.evidence
        );
    }
    s += &match verify {
        wl::VerifyState::Ok => format!(
            "ledger: verify ok, {} entries, {} after the last checkpoint\n",
            doc.input.entries, doc.ledger.unchecked_tail
        ),
        wl::VerifyState::Failed => format!(
            "ledger: verification failed, {} problem(s); the document draws them\n",
            doc.ledger.failures.len()
        ),
        wl::VerifyState::NotRun => "ledger: verification not run\n".to_string(),
    };
    if let Some(by) = redacted {
        s += &format!(
            "redacted by {}; left out: {LEFT_OUT}\n",
            match by {
                wl::RedactedBy::Flag => "--redact",
                wl::RedactedBy::Config => "privacy.store_excerpts = false",
            }
        );
    }
    s + &format!("writing: {dest}\n")
}

/// Same directory as `path`, so the rename is on one filesystem.
fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), Fail> {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let tmp = path.with_file_name(format!(".{name}.{}.tmp", std::process::id()));
    let res = (|| -> std::io::Result<()> {
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        drop(f);
        // shortcut: rename may replace a file created after the check above; fine for a user command.
        std::fs::rename(&tmp, path)
    })();
    if let Err(e) = res {
        let _ = std::fs::remove_file(&tmp);
        return Err(internal(format!("{}: {e}", path.display())));
    }
    Ok(())
}

fn opener(path: &Path) {
    let (prog, pre): (&str, &[&str]) = if cfg!(target_os = "macos") {
        ("open", &[])
    } else if cfg!(windows) {
        ("cmd", &["/c", "start", ""])
    } else {
        ("xdg-open", &[])
    };
    // The opener's failure is ignored: the file is already written.
    let _ = std::process::Command::new(prog)
        .args(pre)
        .arg(path)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
}

pub(crate) fn run(ctx: &Ctx, a: Args) -> Out {
    if let Some(dir) = &a.check_bundle {
        return crate::bundle::check(ctx, dir, &a.key, a.require_key);
    }
    if let Some(s) = a.since.as_deref().filter(|s| !is_day(s)) {
        return Err(usage(format!("--since {s:?}: expected YYYY-MM-DD")));
    }
    let to_stdout = a.out.as_deref() == Some("-");
    if to_stdout && (a.open || ctx.g.json) {
        return Err(usage(
            "--out - writes the document to stdout; it cannot be combined with --open or --json",
        ));
    }
    if a.open && a.format != Format::Html {
        return Err(usage("--open is for --format html"));
    }
    let paths = ctx.paths()?;
    let dir =
        withsay_dir(&paths).ok_or_else(|| usage("no .withsay here: run withsay init first"))?;
    let cfg = load(&paths, &ctx.env, &Flags::default())?.config;
    let redact = if a.redact {
        Some(wl::RedactedBy::Flag)
    } else if !cfg.privacy.store_excerpts {
        Some(wl::RedactedBy::Config)
    } else {
        None
    };
    let options = |bundle: bool| wl::Options {
        since: a.since.clone(),
        session: a.session.clone(),
        redact,
        max_nodes: a.max_nodes,
        bundle,
        repo_root: canonical_root(&paths),
        generator: format!("withsay {}", env!("CARGO_PKG_VERSION")),
    };
    let exists = |p: &Path| p.symlink_metadata().is_ok();
    let bundle_dir = a.bundle.as_ref().map(|b| ctx.cwd.join(b));
    if let Some(b) = bundle_dir.as_deref().filter(|b| exists(b)) {
        return Err(usage(format!(
            "{} exists; lineage never overwrites",
            b.display()
        )));
    }
    if let Some(p) = a.out.as_deref().filter(|p| *p != "-")
        && exists(&ctx.cwd.join(p))
    {
        return Err(usage(format!("{p} exists; lineage never overwrites")));
    }

    let entries = wl::read_log(&dir.join("log").join("entries.jsonl")).map_err(lineage_err)?;
    let arg = a.subject.as_deref().map(|s| normalise(ctx, &paths, s));
    // A file subject is named by index rows too, so resolving it reads every claim's rows once.
    let wide = match &arg {
        Some(s) if s.starts_with("file:") && !a.signed_only => {
            read_local(&dir, &all_claim_ids(&entries)).ok()
        }
        _ => None,
    };
    let subject = wl::resolve(&entries, wide.as_ref(), arg.as_deref(), &options(false)).map_err(
        |e| match (e, arg.as_deref().and_then(|a| a.strip_prefix("file:"))) {
            // §4.6: the one sentence for a file nothing names.
            (wl::LineageError::NotFound(_), Some(p)) => {
                usage(format!("no receipt or index row names this path: {p}"))
            }
            (e, _) => lineage_err(e),
        },
    )?;
    if a.bundle.is_some() && subject.kind == wl::SubjectKind::Overview {
        return Err(usage(
            "--bundle needs a subject: the overview has no evidence to bundle",
        ));
    }

    // The default name is known once the subject is; nothing has been verified or built yet.
    let target: Option<PathBuf> = match a.out.as_deref() {
        Some("-") => None,
        Some(p) => Some(ctx.cwd.join(p)),
        None if bundle_dir.is_some() => None,
        None => {
            // A redacted name carries no id.
            let id = if redact.is_some() {
                subject.kind.as_str().to_string()
            } else {
                slug(&subject.id)
            };
            let p = ctx
                .cwd
                .join(format!("withsay-lineage-{id}.{}", a.format.ext()));
            if exists(&p) {
                return Err(usage(format!(
                    "{} exists; lineage never overwrites",
                    p.display()
                )));
            }
            Some(p)
        }
    };

    let local = if a.signed_only {
        None
    } else {
        match read_local(&dir, &wl::needs_local(&entries, &subject)) {
            Ok(l) => Some(l),
            Err(e) => {
                eprintln!("withsay: warning: the local index was not read: {e}");
                None
            }
        }
    };

    let (verified, keys) = if a.no_verify {
        (not_run(), Vec::new())
    } else {
        if entries.len() > VERIFY_NOTICE && !to_stdout {
            eprintln!("verifying {} entries…", entries.len());
        }
        verify_ledger(&paths, &dir, &a.key, &cfg)?
    };

    let mut doc = wl::build(
        &entries,
        local.as_ref(),
        &verified,
        &subject,
        &options(false),
    )
    .map_err(lineage_err)?;
    // `build` is pure: it holds neither the origin file nor the checkpoint bytes.
    doc.input.checkpoints_sha256 =
        sha256_hex(&std::fs::read(dir.join("log").join("checkpoints.txt")).unwrap_or_default());
    if !doc.input.redacted {
        doc.input.origin = std::fs::read_to_string(dir.join("log").join("origin"))
            .ok()
            .map(|o| o.trim().to_string());
    }

    let dest = match (&bundle_dir, &target) {
        (Some(b), _) => b.display().to_string(),
        (_, Some(t)) => t.display().to_string(),
        _ => "stdout".to_string(),
    };
    // The summary is printed before anything is written (A8's boundary), even with -q when redacted.
    if !ctx.g.quiet || redact.is_some() {
        eprint!("{}", summary(&doc, verified.state, redact, &dest));
    }

    if let Some(b) = &bundle_dir {
        crate::bundle::write(
            b,
            &crate::bundle::In {
                dir: &dir,
                entries: &entries,
                doc: &doc,
                local: local.as_ref(),
                keys: &keys,
                redacted: redact.is_some(),
            },
        )
        .map_err(internal)?;
    } else {
        let text = match a.format {
            Format::Json => wl::to_json(&doc),
            Format::Dot => wl::to_dot(&doc),
            Format::Svg => withsay_lineage_view::to_svg(&doc),
            Format::Html => withsay_lineage_view::to_html(&doc),
        };
        match &target {
            Some(t) => write_atomic(t, text.as_bytes())?,
            None => std::io::stdout()
                .lock()
                .write_all(text.as_bytes())
                .map_err(internal)?,
        }
        if a.open
            && let Some(t) = &target
        {
            opener(t);
        }
    }

    if ctx.g.json {
        let out = json!({"path": dest, "status": doc.status.as_str(), "statement": doc.statement,
            "nodes": doc.nodes.len(), "folded": {"nodes": doc.folded.nodes, "evidence": doc.folded.evidence},
            "verify": doc.ledger.verify.as_str()});
        ctx.say(&out.to_string());
    }
    // 0 means the document was written; it says nothing about the subject.
    Ok(if verified.state == wl::VerifyState::Failed {
        exit::VERIFY_FAILED
    } else {
        exit::OK
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn days_and_slugs() {
        assert!(is_day("2026-12-10"));
        assert!(!is_day("2026-13-10") && !is_day("2026-1-10") && !is_day("2026-12-32"));
        assert_eq!(slug("claim:01JF3M/x y"), "claim-01JF3M-x-y");
        assert_eq!(slug(&"a".repeat(80)).len(), 48);
    }
}
