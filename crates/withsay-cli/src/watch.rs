//! `withsay watch` (frameworks.md §18 A7): a read-only tail of the log. It reads
//! `log/entries.jsonl` directly, so it neither takes the ledger lock nor touches `index.sqlite`.

use crate::cmd::{Ctx, Fail, Out, internal, usage};
use crate::pipeline::withsay_dir;
use crate::render::{self, Line};
use serde_json::json;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use withsay_core::{Claim, Predicate, PredicateKind, Statement, Verdict, exit};
use withsay_ledger::{open_unverified, receipt_hash};

/// The index's time for a first receipt that has no probe.
const EPOCH: &str = "1970-01-01T00:00:00Z";
const POLL: Duration = Duration::from_millis(250);

pub(crate) struct Entry {
    pub index: u64,
    pub hash: String,
    /// As the index derives it: the probe's start, else the previous receipt's time.
    pub created_at: String,
    /// None when the line does not decode.
    pub st: Option<Statement>,
}

impl Entry {
    /// The predicate and claim of a verdict receipt.
    pub(crate) fn verdict(&self) -> Option<(&Predicate, &Claim)> {
        let p = &self.st.as_ref()?.predicate;
        (p.kind == PredicateKind::Verdict).then_some(())?;
        Some((p, p.claim.as_ref()?))
    }
}

/// Reads the log from a byte offset, complete lines only.
pub(crate) struct Tail {
    log: PathBuf,
    offset: u64,
    next: u64,
    prev: Option<String>,
}

impl Tail {
    pub(crate) fn open(ctx: &Ctx) -> Result<Tail, Fail> {
        let paths = ctx.paths()?;
        let dir =
            withsay_dir(&paths).ok_or_else(|| usage("no .withsay here: run withsay init first"))?;
        Ok(Tail {
            log: dir.join("log/entries.jsonl"),
            offset: 0,
            next: 0,
            prev: None,
        })
    }

    /// The entries appended since the last call.
    pub(crate) fn read(&mut self) -> Result<Vec<Entry>, Fail> {
        let mut f = std::fs::File::open(&self.log).map_err(internal)?;
        f.seek(SeekFrom::Start(self.offset)).map_err(internal)?;
        let mut tail = Vec::new();
        f.read_to_end(&mut tail).map_err(internal)?;
        let complete = tail.iter().rposition(|&b| b == b'\n').map_or(0, |p| p + 1);
        self.offset += complete as u64;
        let mut out = Vec::new();
        for line in tail[..complete].split_inclusive(|&b| b == b'\n') {
            let line = &line[..line.len() - 1];
            let st = open_unverified(line);
            let created_at = st
                .as_ref()
                .and_then(|s| s.predicate.probe.as_ref())
                .map(|p| p.started.clone())
                .or_else(|| self.prev.clone())
                .unwrap_or_else(|| EPOCH.into());
            self.prev = Some(created_at.clone());
            out.push(Entry {
                index: self.next,
                hash: receipt_hash(line),
                created_at,
                st,
            });
            self.next += 1;
        }
        Ok(out)
    }
}

static STOP: AtomicBool = AtomicBool::new(false);

/// SIGINT and SIGTERM end the poll loop, so the exit code is 0. libc is linked by std already.
#[cfg(unix)]
fn stop_on_signals() {
    unsafe extern "C" {
        fn signal(sig: i32, handler: extern "C" fn(i32)) -> usize;
    }
    extern "C" fn on(_: i32) {
        STOP.store(true, Ordering::SeqCst);
    }
    // 2 and 15 on every Unix.
    unsafe {
        signal(2, on);
        signal(15, on);
    }
}

/// The session of the newest verdict receipt that has one; `Some(None)` when no receipt has a
/// session (the claims `check` records); None when there is no verdict receipt yet.
fn default_session(es: &[Entry]) -> Option<Option<String>> {
    let sessions: Vec<_> = es
        .iter()
        .rev()
        .filter_map(Entry::verdict)
        .map(|(_, c)| &c.source.session)
        .collect();
    (!sessions.is_empty()).then(|| sessions.iter().find_map(|s| (*s).clone()))
}

pub(crate) fn run(ctx: &Ctx, session: Option<String>, no_follow: bool) -> Out {
    let mut tail = Tail::open(ctx)?;
    let mut batch = tail.read()?;
    // On an empty ledger the first receipt to arrive picks the session.
    let mut want = session.map(Some).or_else(|| default_session(&batch));
    #[cfg(unix)]
    stop_on_signals();
    let mut out = std::io::stdout().lock();
    let mut printed = false;
    loop {
        for e in &batch {
            let Some((p, c)) = e.verdict() else { continue };
            if *want.get_or_insert_with(|| c.source.session.clone()) != c.source.session {
                continue;
            }
            printed = true;
            // A closed stdout (EPIPE) ends the watch.
            if write(ctx, &mut out, e, p, c).is_err() {
                return Ok(exit::OK);
            }
        }
        if no_follow {
            if !printed && !ctx.g.quiet && !ctx.g.json {
                let _ = writeln!(out, "no claims recorded");
            }
            return Ok(exit::OK);
        }
        std::thread::sleep(POLL);
        if STOP.load(Ordering::SeqCst) {
            return Ok(exit::OK);
        }
        batch = tail.read()?;
    }
}

fn write(
    ctx: &Ctx,
    out: &mut impl Write,
    e: &Entry,
    p: &Predicate,
    c: &Claim,
) -> std::io::Result<()> {
    if ctx.g.quiet {
        return Ok(());
    }
    let probe = p.probe.as_ref().map(|x| x.kind.clone());
    let line = if ctx.g.json {
        json!({"claim": c, "probe": probe, "verdict": p.verdict, "reason": p.reason,
               "receipt": e.hash, "index": e.index, "created_at": e.created_at})
        .to_string()
    } else {
        let l = Line {
            label: probe.unwrap_or_else(|| c.claim_type.as_str().into()),
            detail: p.reason.clone().unwrap_or_default(),
            verdict: p.verdict.unwrap_or(Verdict::Unverifiable),
        };
        render::watch_line(e.index, &e.created_at, &l, &c.excerpt, ctx.color())
    };
    writeln!(out, "{line}")?;
    out.flush()
}
