//! `apply_files`, `resume` and `restore_files` (§7.2, U21, U22): the daemon's own channels, with a journal that
//! makes every half-state visible and finishable.
//!
//! Per file, actions run from the highest offset to the lowest, each comparing against the previous action's
//! `post` hash. Restore runs them in the reverse order, so each step meets exactly the bytes apply left.

use crate::model::*;
use crate::plan::placeholder;
use crate::vault::{Line, Manifest, Step, Vault};
use std::collections::BTreeMap;
use std::path::Path;
use withsay_core::sha256_hex;
use withsay_strike::{RangeEdit, replace_ranges};

/// Said when a restore is asked of a withholding made with no recovery (§1).
pub const NO_COPY: &str =
    "no copy was kept; restoration is not possible. Other copies may exist: see not reached";

// A test build can stop a run after a chosen number of durable steps, as a crash would.
#[cfg(test)]
thread_local! { pub(crate) static KILL_AFTER: std::cell::Cell<Option<u32>> = const { std::cell::Cell::new(None) }; }

#[cfg(test)]
fn failpoint() {
    KILL_AFTER.with(|k| {
        if let Some(n) = k.get() {
            k.set(Some(n.saturating_sub(1)));
            if n == 0 {
                panic!("failpoint");
            }
        }
    });
}
#[cfg(not(test))]
fn failpoint() {}

#[derive(Clone)]
enum Phase {
    Fresh,
    Intent,
    Done,
    Skipped(String),
    Failed(String),
    RestoreIntent,
    Restored,
    NotRestored(String),
}

struct Status {
    phase: Phase,
    intent: Option<Line>,
    post: Option<String>,
    /// Position of the `done` line in the journal: apply order.
    seq: usize,
}

fn statuses(lines: &[Line]) -> BTreeMap<u32, Status> {
    let mut out: BTreeMap<u32, Status> = BTreeMap::new();
    for (i, l) in lines.iter().enumerate() {
        let s = out.entry(l.n).or_insert(Status {
            phase: Phase::Fresh,
            intent: None,
            post: None,
            seq: 0,
        });
        let why = || l.why.clone().unwrap_or_default();
        s.phase = match l.step {
            Step::Intent => {
                s.intent = Some(l.clone());
                Phase::Intent
            }
            Step::Done => {
                s.post = l.post.clone();
                s.seq = i;
                Phase::Done
            }
            Step::Skipped => Phase::Skipped(why()),
            Step::Failed => Phase::Failed(why()),
            Step::RestoreIntent => Phase::RestoreIntent,
            Step::Restored => Phase::Restored,
            Step::NotRestored => Phase::NotRestored(why()),
        };
    }
    out
}

fn state_of(p: &Phase) -> ActionState {
    match p {
        Phase::Fresh => ActionState::Planned,
        Phase::Intent => ActionState::Intent,
        Phase::Done => ActionState::Applied,
        Phase::RestoreIntent => {
            ActionState::NotRestored("a restore was interrupted: run restore again".into())
        }
        Phase::Skipped(w) => ActionState::Skipped(w.clone()),
        Phase::Failed(w) => ActionState::Failed(w.clone()),
        Phase::Restored => ActionState::Restored,
        Phase::NotRestored(w) => ActionState::NotRestored(w.clone()),
    }
}

fn is_file_action(a: &Action) -> bool {
    a.actor == Actor::Daemon && a.act == Act::Placeholder
}

fn file_hash(path: &Path) -> Option<String> {
    std::fs::read(path).ok().map(|b| sha256_hex(&b))
}

fn line(n: u32, step: Step) -> Line {
    Line::new(n, step)
}

fn with_why(n: u32, step: Step, why: &str) -> Line {
    Line {
        why: Some(why.to_string()),
        ..line(n, step)
    }
}

/// Refreshes the manifest's action states from the journal; returns every action as it now stands.
fn settle(w: &str, vault: &mut Vault, mut m: Manifest) -> Vec<Action> {
    let lines = vault.journal_lines(w).unwrap_or_default();
    let st = statuses(&lines);
    for a in &mut m.actions {
        if let Some(s) = st.get(&a.n) {
            a.state = state_of(&s.phase);
            a.post = s.post.clone().or(a.post.take());
            if is_file_action(a) && a.placeholder.is_empty() {
                a.placeholder = placeholder(w, a.n);
            }
        }
    }
    let _ = vault.write_manifest(&m);
    m.actions
}

fn fail_all(actions: &[Action], why: &str) -> Vec<Action> {
    actions
        .iter()
        .map(|a| Action {
            state: if is_file_action(a) {
                ActionState::Failed(why.into())
            } else {
                a.state.clone()
            },
            ..a.clone()
        })
        .collect()
}

/// File actions of a manifest grouped by locator, in apply order (highest offset first).
fn groups(m: &Manifest) -> BTreeMap<String, Vec<Action>> {
    let mut g: BTreeMap<String, Vec<Action>> = BTreeMap::new();
    for a in m.actions.iter().filter(|a| is_file_action(a)) {
        if let Some(o) = m.plan.occurrences.get(a.occurrence as usize) {
            g.entry(o.locator.clone()).or_default().push(a.clone());
        }
    }
    for v in g.values_mut() {
        v.sort_by_key(|a| {
            let s = m.plan.occurrences[a.occurrence as usize]
                .range
                .map_or(0, |r| r[0]);
            std::cmp::Reverse((s, a.n))
        });
    }
    g
}

/// Writes the first manifest if the caller never took a draft, and returns the manifest.
fn start(
    w: &str,
    plan: &Plan,
    recovery: RecoveryMode,
    vault: &mut Vault,
) -> Result<Manifest, String> {
    if let Ok(m) = vault.manifest(w) {
        return Ok(m);
    }
    let recovery = match recovery {
        RecoveryMode::None => {
            vault.seal_none(w)?;
            RecoveryMode::None
        }
        _ if vault.encrypted() => RecoveryMode::VaultEncrypted,
        RecoveryMode::VaultEncrypted => return Err("invalid_state: vault key missing".into()),
        _ => RecoveryMode::Vault,
    };
    let m = Manifest {
        w: w.to_string(),
        draft: plan.draft.clone(),
        recovery,
        plan: plan.clone(),
        actions: plan.actions.clone(),
        mode: None,
        operation_id: None,
    };
    vault.write_manifest(&m)?;
    Ok(m)
}

pub fn apply_files(
    w: &str,
    plan: &Plan,
    root: &Path,
    vault: &mut Vault,
    recovery: RecoveryMode,
) -> Vec<Action> {
    let fail = |why: &str| fail_all(&plan.actions, why);
    let Ok(_lock) = vault.lock() else {
        return fail("the vault is locked or unreadable");
    };
    match start(w, plan, recovery, vault) {
        Ok(m) => run(w, root, vault, m),
        Err(e) => fail(&clip_why(&e)),
    }
}

/// Finishes or marks each open intent and applies what was never started (§7.2).
pub fn resume(w: &str, root: &Path, vault: &mut Vault) -> Vec<Action> {
    let Ok(_lock) = vault.lock() else {
        return Vec::new();
    };
    match vault.manifest(w) {
        Ok(m) => run(w, root, vault, m),
        Err(_) => Vec::new(),
    }
}

fn clip_why(e: &str) -> String {
    e.chars().take(200).collect()
}

fn is_symlink(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink())
}

/// Apply writes one file once, whatever the number of its actions (§7.2 batching). The journal holds the
/// `intent` lines of the whole batch before the file changes and the `done` lines after, so a crash in between
/// leaves either all of them open (the file is the old bytes or the new ones) or none.
fn run(w: &str, root: &Path, vault: &mut Vault, m: Manifest) -> Vec<Action> {
    for (locator, acts) in groups(&m) {
        let path = root.join(&locator);
        let st = statuses(&vault.journal_lines(w).unwrap_or_default());
        let mut prev: Option<(usize, String)> = None;
        let mut intents: Vec<(Action, Line)> = Vec::new();
        let mut fresh: Vec<Action> = Vec::new();
        for a in acts {
            let s = st.get(&a.n);
            match s.map(|s| s.phase.clone()).unwrap_or(Phase::Fresh) {
                Phase::Done | Phase::RestoreIntent | Phase::Restored | Phase::NotRestored(_) => {
                    if let Some(s) = s
                        && let Some(p) = &s.post
                        && prev.as_ref().is_none_or(|(q, _)| s.seq >= *q)
                    {
                        prev = Some((s.seq, p.clone()));
                    }
                }
                Phase::Skipped(_) | Phase::Failed(_) => {}
                Phase::Intent => match s.and_then(|s| s.intent.clone()) {
                    Some(il) => intents.push((a, il)),
                    None => fresh.push(a),
                },
                Phase::Fresh => fresh.push(a),
            }
        }
        let mut expected = prev.map(|(_, p)| p);
        if !intents.is_empty() {
            let now = file_hash(&path);
            let mut done = Vec::new();
            for (a, il) in intents {
                if now.is_some() && now == il.post {
                    let mut d = line(a.n, Step::Done);
                    d.post = il.post.clone();
                    expected = il.post.clone();
                    done.push(d);
                } else if now.is_some() && now == il.pre {
                    // The file was not written: the batch is made again, from the bytes the plan saw.
                    expected = il.pre.clone();
                    fresh.push(a);
                } else {
                    done.push(with_why(a.n, Step::Failed, "changed during apply"));
                }
            }
            let _ = log_batch(vault, w, &done);
            fresh.sort_by_key(|a| {
                let s = m.plan.occurrences[a.occurrence as usize]
                    .range
                    .map_or(0, |r| r[0]);
                std::cmp::Reverse((s, a.n))
            });
        }
        if !fresh.is_empty() {
            let first = &m.plan.occurrences[fresh[0].occurrence as usize];
            let expected = expected.or_else(|| Some(first.pre.clone()).filter(|p| !p.is_empty()));
            batch(w, &path, &locator, vault, &m, &fresh, expected);
        }
    }
    settle(w, vault, m)
}

/// Journal several lines with one fsync, stopping a run in a test build right after they are durable.
fn log_batch(vault: &mut Vault, w: &str, lines: &[Line]) -> Result<(), String> {
    if lines.is_empty() {
        return Ok(());
    }
    vault.journal_batch(w, lines)?;
    failpoint();
    Ok(())
}

/// One file, every fresh action of it at once. `fresh` is in apply order: the highest offset first.
fn batch(
    w: &str,
    path: &Path,
    locator: &str,
    vault: &mut Vault,
    m: &Manifest,
    fresh: &[Action],
    expected: Option<String>,
) {
    let all = |vault: &mut Vault, step: Step, why: &str| {
        let lines: Vec<Line> = fresh.iter().map(|a| with_why(a.n, step, why)).collect();
        let _ = log_batch(vault, w, &lines);
    };
    if is_symlink(path) {
        return all(
            vault,
            Step::Skipped,
            "a symbolic link: it is never written through or over",
        );
    }
    let Ok(bytes) = std::fs::read(path) else {
        return all(vault, Step::Skipped, "file could not be read");
    };
    let cur = sha256_hex(&bytes);
    if expected.as_ref().is_some_and(|e| *e != cur) {
        return all(vault, Step::Skipped, "changed since the plan");
    }
    // (action, range, held bytes, placeholder), highest offset first; a range that does not fit is skipped alone.
    let mut items: Vec<(&Action, [u64; 2], Vec<u8>, String)> = Vec::new();
    let mut skipped: Vec<Line> = Vec::new();
    let mut floor = bytes.len() as u64;
    for a in fresh {
        let occ = &m.plan.occurrences[a.occurrence as usize];
        let range = occ.range.unwrap_or([0, bytes.len() as u64]);
        match bytes.get(range[0] as usize..range[1] as usize) {
            Some(held) if range[1] <= floor => {
                floor = range[0];
                items.push((a, range, held.to_vec(), placeholder(w, a.n)));
            }
            _ => skipped.push(with_why(a.n, Step::Skipped, "changed since the plan")),
        }
    }
    let _ = log_batch(vault, w, &skipped);
    if items.is_empty() {
        return;
    }
    failpoint();
    if m.recovery != RecoveryMode::None {
        let orig: Vec<(u32, Original)> = items
            .iter()
            .map(|(a, _, held, _)| (a.n, Original::Bytes(held.clone())))
            .collect();
        let refs: Vec<(u32, &Original)> = orig.iter().map(|(n, o)| (*n, o)).collect();
        if vault.put_originals(w, &refs).is_err() {
            let lines: Vec<Line> = items
                .iter()
                .map(|(a, ..)| with_why(a.n, Step::Failed, "the vault could not be written"))
                .collect();
            let _ = log_batch(vault, w, &lines);
            return;
        }
        failpoint();
    }
    let edits: Vec<RangeEdit> = items
        .iter()
        .map(|(_, range, held, ph)| RangeEdit {
            range: *range,
            before: Some(held),
            after: ph.as_bytes(),
        })
        .collect();
    let mut new = Vec::with_capacity(bytes.len());
    let mut at = 0usize;
    for (_, range, _, ph) in items.iter().rev() {
        new.extend_from_slice(&bytes[at..range[0] as usize]);
        new.extend_from_slice(ph.as_bytes());
        at = range[1] as usize;
    }
    new.extend_from_slice(&bytes[at..]);
    let post = sha256_hex(&new);
    let intents: Vec<Line> = items
        .iter()
        .map(|(a, range, _, ph)| {
            let mut il = line(a.n, Step::Intent);
            il.path = Some(locator.to_string());
            il.range = Some(*range);
            il.pre = Some(cur.clone());
            il.post = Some(post.clone());
            il.placeholder = Some(ph.clone());
            il
        })
        .collect();
    // A resume that makes the batch again does not announce it twice: an `intent` the journal already holds for
    // the same bytes, before and after, stands for it.
    let held = statuses(&vault.journal_lines(w).unwrap_or_default());
    let announced = |l: &Line| {
        held.get(&l.n).is_some_and(|s| {
            matches!(s.phase, Phase::Intent)
                && s.intent.as_ref().is_some_and(|i| {
                    i.pre == l.pre
                        && i.post == l.post
                        && i.range == l.range
                        && i.placeholder == l.placeholder
                })
        })
    };
    let intents: Vec<Line> = intents.into_iter().filter(|l| !announced(l)).collect();
    if log_batch(vault, w, &intents).is_err() {
        return;
    }
    if replace_ranges(path, &edits, &cur).is_err() {
        let lines: Vec<Line> = items
            .iter()
            .map(|(a, ..)| with_why(a.n, Step::Failed, "changed during apply"))
            .collect();
        let _ = log_batch(vault, w, &lines);
        return;
    }
    failpoint();
    let done: Vec<Line> = items
        .iter()
        .map(|(a, ..)| {
            let mut d = line(a.n, Step::Done);
            d.post = Some(post.clone());
            d
        })
        .collect();
    let _ = log_batch(vault, w, &done);
}

/// The placeholder stands in `path` exactly once: what `restore` looks for. False for a symlink.
pub fn placeholder_in(path: &Path, ph: &str) -> bool {
    !is_symlink(path) && std::fs::read(path).is_ok_and(|b| find_all(&b, ph.as_bytes()).len() == 1)
}

fn find_all(hay: &[u8], needle: &[u8]) -> Vec<usize> {
    if needle.is_empty() || hay.len() < needle.len() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut i = 0;
    while i + needle.len() <= hay.len() {
        match hay[i..].windows(needle.len()).position(|w| w == needle) {
            Some(p) => {
                out.push(i + p);
                i += p + needle.len();
            }
            None => break,
        }
    }
    out
}

pub fn restore_files(
    w: &str,
    root: &Path,
    vault: &mut Vault,
    only: Option<&[String]>,
) -> Vec<Action> {
    restore_files_with(w, root, vault, only, false, &[])
}

/// Puts back each placeholder where it stands, whatever else changed in the file since (the span is compared, not
/// the file). With `force` a placeholder that was edited but still starts as written is replaced too. The actions in
/// `skip` are left as they are: another hold still covers them.
pub fn restore_files_with(
    w: &str,
    root: &Path,
    vault: &mut Vault,
    only: Option<&[String]>,
    force: bool,
    skip: &[u32],
) -> Vec<Action> {
    let Ok(_lock) = vault.lock() else {
        return Vec::new();
    };
    let Ok(m) = vault.manifest(w) else {
        return Vec::new();
    };
    for (locator, mut acts) in groups(&m) {
        acts.retain(|a| !skip.contains(&a.n));
        if acts.is_empty() {
            continue;
        }
        let chosen = only.is_none_or(|names| {
            let o = &m.plan.occurrences[acts[0].occurrence as usize];
            names
                .iter()
                .any(|x| *x == o.channel.name || *x == o.channel.label())
        });
        if chosen {
            restore_group(w, &root.join(&locator), vault, &m, &acts, force);
        }
    }
    settle(w, vault, m)
}

/// (action, start, end, forced, placeholder, original): one span of a restore.
type Spot<'a> = (&'a Action, usize, usize, bool, &'a str, &'a [u8]);

/// A placeholder that was edited but still starts as written (`[withheld W-0042 #3`): up to its closing bracket on
/// the same line. `None` when it stands once, never, or more than once.
fn edited_placeholder(bytes: &[u8], ph: &str) -> Option<(usize, usize)> {
    let open = ph.trim_end_matches(']').as_bytes();
    let at = find_all(bytes, open);
    let [s] = at.as_slice() else { return None };
    let tail = &bytes[s + open.len()..];
    let close = tail.iter().position(|b| matches!(b, b']' | b'\n'))?;
    (tail[close] == b']').then_some((*s, s + open.len() + close + 1))
}

fn restore_group(
    w: &str,
    path: &Path,
    vault: &mut Vault,
    m: &Manifest,
    acts: &[Action],
    force: bool,
) {
    let st = statuses(&vault.journal_lines(w).unwrap_or_default());
    let phase = |a: &Action| st.get(&a.n).map(|s| s.phase.clone());
    let todo: Vec<&Action> = acts
        .iter()
        .filter(|a| {
            matches!(
                phase(a),
                Some(Phase::Done | Phase::RestoreIntent | Phase::NotRestored(_))
            )
        })
        .collect();
    if todo.is_empty() {
        return;
    }
    let not_all = |vault: &mut Vault, why: &str| {
        let lines: Vec<Line> = todo
            .iter()
            .map(|a| with_why(a.n, Step::NotRestored, why))
            .collect();
        let _ = log_batch(vault, w, &lines);
    };
    if m.recovery == RecoveryMode::None {
        return not_all(vault, NO_COPY);
    }
    if is_symlink(path) {
        return not_all(
            vault,
            "a symbolic link: it is never written through or over",
        );
    }
    let Ok(bytes) = std::fs::read(path) else {
        return not_all(vault, "changed since it was withheld");
    };
    let mut rows: Vec<(&Action, String, [u64; 2], Vec<u8>)> = Vec::new();
    let mut lost: Vec<Line> = Vec::new();
    for a in &todo {
        let il = st.get(&a.n).and_then(|s| s.intent.clone());
        let (Some(range), Some(ph)) = (
            il.as_ref().and_then(|l| l.range),
            il.and_then(|l| l.placeholder),
        ) else {
            lost.push(with_why(a.n, Step::NotRestored, "journal is damaged"));
            continue;
        };
        match vault.original(w, a.n) {
            Ok(Some(Original::Bytes(b))) => rows.push((a, ph, range, b)),
            Ok(_) => lost.push(with_why(
                a.n,
                Step::NotRestored,
                "the vault holds no original for this action",
            )),
            Err(e) => lost.push(with_why(
                a.n,
                Step::NotRestored,
                &clip_why(e.trim_start_matches("invalid_state: ")),
            )),
        }
    }
    let _ = log_batch(vault, w, &lost);
    let mut edits: Vec<Spot> = Vec::new();
    let mut refused: Vec<Line> = Vec::new();
    let mut already: Vec<Line> = Vec::new();
    for (a, ph, _, original) in &rows {
        let at = find_all(&bytes, ph.as_bytes());
        let spot = match at.as_slice() {
            [one] => Some((*one, one + ph.len(), false)),
            [] if matches!(phase(a), Some(Phase::RestoreIntent))
                && !find_all(&bytes, original).is_empty() =>
            {
                // An earlier run wrote the original and stopped before its journal line.
                already.push(line(a.n, Step::Restored));
                continue;
            }
            [] if force => edited_placeholder(&bytes, ph).map(|(s, e)| (s, e, true)),
            _ => None,
        };
        match spot {
            Some((s, e, forced)) => edits.push((a, s, e, forced, ph, original)),
            None => refused.push(with_why(
                a.n,
                Step::NotRestored,
                "changed since it was withheld",
            )),
        }
    }
    let _ = log_batch(vault, w, &already);
    let _ = log_batch(vault, w, &refused);
    if edits.is_empty() {
        return;
    }
    edits.sort_by_key(|e| e.1);
    let intents: Vec<Line> = edits
        .iter()
        .filter(|(a, ..)| !matches!(phase(a), Some(Phase::RestoreIntent)))
        .map(|(a, ..)| line(a.n, Step::RestoreIntent))
        .collect();
    if log_batch(vault, w, &intents).is_err() {
        return;
    }
    let ranges: Vec<RangeEdit> = edits
        .iter()
        .map(|(_, s, e, forced, ph, original)| RangeEdit {
            range: [*s as u64, *e as u64],
            before: (!forced).then_some(ph.as_bytes()),
            after: original,
        })
        .collect();
    let wrote = replace_ranges(path, &ranges, &sha256_hex(&bytes));
    let names: Vec<u32> = edits.iter().map(|e| e.0.n).collect();
    let Ok(post) = wrote else {
        let lines: Vec<Line> = names
            .iter()
            .map(|n| with_why(*n, Step::NotRestored, "changed since it was withheld"))
            .collect();
        let _ = log_batch(vault, w, &lines);
        return;
    };
    failpoint();
    if file_hash(path).as_deref() == Some(&post) {
        let lines: Vec<Line> = names.iter().map(|n| line(*n, Step::Restored)).collect();
        let _ = log_batch(vault, w, &lines);
    } else {
        let lines: Vec<Line> = names
            .iter()
            .map(|n| {
                with_why(
                    *n,
                    Step::NotRestored,
                    "the bytes read back differ from the original",
                )
            })
            .collect();
        let _ = log_batch(vault, w, &lines);
    }
}
