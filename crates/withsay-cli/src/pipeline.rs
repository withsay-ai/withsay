//! The witness pipeline (contract §10.2, D1): extract → probe → decide → record.

use miette::{IntoDiagnostic, Report, miette};
use std::path::Path;
use std::sync::OnceLock;
use std::time::{Duration, Instant};
use withsay_core::{
    Claim, ClaimEvent, ClaimState, Config, Cost, Env, Erratum, ErratumAction, ErratumStatus, Flags,
    Paths, Probe, ProbeCtx, ProbeRecord, ReceiptBody, Source, Verdict, decide, erratum_text,
    now_rfc3339, reason, transition,
};
use withsay_extract::Extracted;
use withsay_ledger::{
    Appended, ErratumRow, Index, Ledger, LedgerError, ReceiptRow, Signer, Writer,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Cli,
    HookSync,
    HookSlow,
}

pub struct Witnessed {
    pub extracted: Extracted,
    pub probe_kind: Option<String>,
    pub verdict: Verdict,
    pub reason: String,
    pub appended: Option<Appended>,
    pub erratum_id: Option<String>,
    /// This session already had a CONTRADICTED receipt for the same (type, text_sha256).
    pub repeat: bool,
    /// `appended` is an earlier receipt of the same observation; nothing was signed (frameworks.md §21.2).
    pub replayed: bool,
    /// The receipt's probe record (not in the contract struct; needed to append).
    pub probe: Option<ProbeRecord>,
}

static START: OnceLock<Instant> = OnceLock::new();

/// Process start; the hook time budget counts from here.
pub fn start() -> Instant {
    *START.get_or_init(Instant::now)
}

fn deadline(mode: Mode, cost: Cost, config: &Config) -> Instant {
    let slow = Duration::from_secs(config.probes.test.timeout_s);
    match (mode, cost) {
        (Mode::HookSync, _) => start() + Duration::from_millis(1200),
        (Mode::HookSlow, _) => Instant::now() + slow + Duration::from_secs(60),
        (Mode::Cli, Cost::Fast) => Instant::now() + Duration::from_secs(5),
        (Mode::Cli, Cost::Slow) => Instant::now() + slow + Duration::from_secs(30),
    }
}

pub fn event_for(v: Verdict) -> ClaimEvent {
    match v {
        Verdict::Verified => ClaimEvent::Agrees,
        Verdict::Contradicted => ClaimEvent::Conflicts,
        _ => ClaimEvent::ProbeFailed,
    }
}

/// Valid by construction; an invalid step leaves the claim UNVERIFIABLE rather than panicking.
pub fn step(from: ClaimState, ev: ClaimEvent) -> ClaimState {
    transition(from, ev).unwrap_or(ClaimState::Unverifiable)
}

/// Outcome of probing one claim from UNWITNESSED.
pub struct Probed {
    pub state: ClaimState,
    pub verdict: Verdict,
    pub reason: String,
    pub probe: Option<ProbeRecord>,
}

pub fn probe_claim(probe: Option<&dyn Probe>, claim: &Claim, ctx: &ProbeCtx) -> Probed {
    let Some(p) = probe else {
        return Probed {
            state: step(ClaimState::Unwitnessed, ClaimEvent::NoProbe),
            verdict: Verdict::Unverifiable,
            reason: format!("no probe covers {}", claim.claim_type.as_str()),
            probe: None,
        };
    };
    let pending = step(ClaimState::Unwitnessed, ClaimEvent::ProbeStarted);
    match p.observe(claim, ctx) {
        Ok(obs) => {
            let v = decide(claim, &obs);
            Probed {
                state: step(pending, event_for(v)),
                verdict: v,
                reason: reason(claim, &obs, v),
                probe: Some(ProbeRecord::from(&obs)),
            }
        }
        Err(e) => Probed {
            state: step(pending, ClaimEvent::ProbeFailed),
            verdict: Verdict::Unverifiable,
            reason: e.to_string(),
            probe: None,
        },
    }
}

/// `.withsay` when initialised (has a log), else None.
pub fn withsay_dir(paths: &Paths) -> Option<std::path::PathBuf> {
    paths.withsay_dir().filter(|d| d.join("log").is_dir())
}

/// Appends the erratum of a CONTRADICTED verdict (contract D14), citing that verdict's `receipt`.
pub fn append_erratum(
    w: &mut Writer,
    claim: &Claim,
    receipt: &str,
    why: &str,
) -> Result<Appended, LedgerError> {
    let date = &now_rfc3339()[..10];
    w.append(&ReceiptBody::Erratum {
        claim_id: claim.id.clone(),
        text_sha256: claim.text_sha256.clone(),
        action: ErratumAction::Create,
        erratum: Erratum {
            erratum_id: String::new(),
            claim_id: claim.id.clone(),
            receipt: receipt.to_string(),
            status: ErratumStatus::Active,
            locations: Vec::new(),
            text: erratum_text(date, &claim.excerpt, why, receipt),
        },
        reason: why.to_string(),
    })
}

/// Appends the withdrawal of an active erratum.
pub fn append_withdraw(
    w: &mut Writer,
    row: &ErratumRow,
    text_sha256: &str,
    why: String,
) -> Result<Appended, Report> {
    let mut erratum = row.erratum.clone();
    erratum.status = ErratumStatus::Withdrawn;
    w.append(&ReceiptBody::Erratum {
        claim_id: erratum.claim_id.clone(),
        text_sha256: text_sha256.to_string(),
        action: ErratumAction::Withdraw,
        erratum,
        reason: why,
    })
    .map_err(|e| miette!("{e}"))
}

#[allow(clippy::too_many_arguments)] // contract §10.2 signature plus `only_probe` for `check --probe`
pub fn witness(
    message: &str,
    source: &Source,
    cwd: &Path,
    mode: Mode,
    env: &Env,
    flags: &Flags,
    offline: bool,
    only_probe: Option<&str>,
) -> Result<Vec<Witnessed>, Report> {
    let paths = Paths::resolve(cwd, env).into_diagnostic()?;
    let loaded = Config::load(&paths, env, flags).into_diagnostic()?;
    let config = &loaded.config;
    let extracted = withsay_extract::extract(message, source, &config.privacy);
    if extracted.is_empty() {
        return Ok(Vec::new());
    }
    let mut probes = withsay_probe::registry(config, env);
    if let Some(k) = only_probe {
        probes.retain(|p| p.kind() == k);
    }
    let dir = withsay_dir(&paths);
    let repo_root = paths.repo_root.clone().unwrap_or_else(|| cwd.to_path_buf());
    let mut out = Vec::new();
    for mut ex in extracted {
        let probe = withsay_probe::select(&probes, &ex.claim);
        match (mode, probe.map(|p| p.cost())) {
            (Mode::HookSlow, None | Some(Cost::Fast)) | (Mode::HookSync, Some(Cost::Slow)) => {
                continue;
            }
            _ => {}
        }
        let ctx = ProbeCtx {
            repo_root: &repo_root,
            withsay_dir: dir.as_deref(),
            config,
            session: source.session.as_deref(),
            offline,
            deadline: deadline(mode, probe.map_or(Cost::Fast, |p| p.cost()), config),
        };
        let p = probe_claim(probe, &ex.claim, &ctx);
        ex.claim.state = p.state;
        out.push(Witnessed {
            extracted: ex,
            probe_kind: probe.map(|p| p.kind().to_string()),
            verdict: p.verdict,
            reason: p.reason,
            appended: None,
            erratum_id: None,
            repeat: false,
            replayed: false,
            probe: p.probe,
        });
    }
    let Some(dir) = dir else { return Ok(out) };
    let Ok(signer) = Signer::load(&paths.key_dir) else {
        return Ok(out);
    };
    let wait = match mode {
        Mode::HookSync => {
            let left =
                (start() + Duration::from_millis(1400)).saturating_duration_since(Instant::now());
            left.min(Duration::from_secs(1))
        }
        _ => Duration::from_secs(1),
    };
    if out.is_empty() || wait.is_zero() {
        return Ok(out);
    }
    let mut ledger = Ledger::open(&dir).map_err(|e| miette!("{e}"))?;
    record(
        &mut ledger,
        &signer,
        wait,
        &loaded.config_sha256,
        source.session.as_deref(),
        &mut out,
        &|_, _, _| true,
        false,
    )
    .map_err(|e| miette!("{e}"))?;
    Ok(out)
}

/// §21.2: the stored receipt says what this one would say. The verdict and the observation are compared too:
/// other tools or another minimum can change them for the same trace, and then the old receipt backs nothing.
fn same_observation(row: &ReceiptRow, w: &Witnessed) -> bool {
    let (Some(old), Some(probe)) = (&row.claim, &w.probe) else {
        return false;
    };
    let new = &w.extracted.claim;
    old.text_sha256 == new.text_sha256
        && old.claim_type == new.claim_type
        && old.source.transcript_sha256 == new.source.transcript_sha256
        && row.verdict == Some(w.verdict)
        && row.reason.as_ref() == Some(&w.reason)
        && row.observed.as_ref() == Some(&probe.observed)
}

/// Step 4 of §10.2 under one writer: a verdict receipt per claim; an erratum `Create` for each
/// CONTRADICTED claim that is not a repeat (a repeat gets the active erratum's id); a `Withdraw`
/// for each VERIFIED claim whose active erratum `may_withdraw` accepts; one checkpoint. With `replay`, a claim
/// whose observation this session already signed gets that receipt, and nothing is signed for it (§21.2).
#[allow(clippy::too_many_arguments)]
pub fn record(
    ledger: &mut Ledger,
    signer: &Signer,
    wait: Duration,
    config_sha256: &str,
    session: Option<&str>,
    out: &mut [Witnessed],
    may_withdraw: &dyn Fn(&Index, &Witnessed, &ErratumRow) -> bool,
    replay: bool,
) -> Result<(), LedgerError> {
    let mut wr = ledger.writer(signer, wait)?;
    // Read after taking the lock (another writer may have appended) and before this batch appends.
    if let Some(session) = session {
        for w in out.iter_mut() {
            let c = &w.extracted.claim;
            w.repeat = wr
                .index()
                .already_contradicted(session, c.claim_type, &c.text_sha256)?;
        }
    }
    // Read under the writer lock too, so two processes cannot both sign one observation.
    let signed = match replay {
        true => wr.index().session_claims(session)?,
        false => Vec::new(),
    };
    for w in out.iter_mut() {
        let same = signed.iter().rev().find(|r| same_observation(r, w));
        w.replayed = same.is_some();
        if let Some(old) = same.and_then(|r| r.claim.as_ref()) {
            // The receipt names the first claim; `trace` and `strike` know no other.
            w.extracted.claim.id = old.id.clone();
        }
        let claim = &w.extracted.claim;
        let active =
            wr.index()
                .active_erratum_for_text(claim.claim_type, &claim.text_sha256, session)?;
        let a = match same {
            Some(r) => Appended {
                index: r.index,
                receipt: r.hash.clone(),
                erratum_id: None,
            },
            None => wr.append(&ReceiptBody::Verdict {
                claim: claim.clone(),
                probe: w.probe.clone(),
                verdict: w.verdict,
                reason: w.reason.clone(),
            })?,
        };
        if w.verdict == Verdict::Contradicted && (w.repeat || w.replayed) {
            // Cite only this session's erratum; the lookup falls back to other sessions for withdrawals.
            let own = |r: &&ErratumRow| {
                wr.index()
                    .claim(&r.erratum.claim_id)
                    .ok()
                    .flatten()
                    .and_then(|row| row.claim)
                    .is_some_and(|c| c.source.session.as_deref() == session)
            };
            w.erratum_id = active
                .as_ref()
                .filter(own)
                .map(|r| r.erratum.erratum_id.clone());
        } else if w.verdict == Verdict::Contradicted {
            w.erratum_id = append_erratum(&mut wr, claim, &a.receipt, &w.reason)?.erratum_id;
        }
        if w.verdict == Verdict::Verified
            && !w.replayed
            && let Some(row) = active
            && may_withdraw(wr.index(), w, &row)
        {
            let sha = claim.text_sha256.clone();
            append_withdraw(&mut wr, &row, &sha, format!("verified later: {}", w.reason))
                .map_err(|e| LedgerError::Io(e.to_string()))?;
        }
        w.appended = Some(a);
    }
    wr.checkpoint(config_sha256)?;
    Ok(())
}
