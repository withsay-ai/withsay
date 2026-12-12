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
use withsay_strike::replace_range;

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
        Phase::Done | Phase::RestoreIntent => ActionState::Applied,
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

/// Journal `step` for `n`, stopping a run in a test build right after the line is durable.
fn log(vault: &mut Vault, w: &str, l: &Line) -> Result<(), String> {
    vault.journal_line(w, l)?;
    failpoint();
    Ok(())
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

fn run(w: &str, root: &Path, vault: &mut Vault, m: Manifest) -> Vec<Action> {
    for (locator, acts) in groups(&m) {
        let path = root.join(&locator);
        let mut prev: Option<String> = None;
        for a in acts {
            let lines = vault.journal_lines(w).unwrap_or_default();
            let st = statuses(&lines);
            let s = st.get(&a.n);
            match s.map(|s| s.phase.clone()).unwrap_or(Phase::Fresh) {
                Phase::Done | Phase::RestoreIntent | Phase::Restored | Phase::NotRestored(_) => {
                    prev = s.and_then(|s| s.post.clone()).or(prev);
                }
                Phase::Skipped(_) | Phase::Failed(_) => {}
                Phase::Intent => {
                    if let Some(il) = s.and_then(|s| s.intent.clone())
                        && let Some(post) = resolve(w, &path, vault, &il)
                    {
                        prev = Some(post);
                    }
                }
                Phase::Fresh => {
                    let occ = &m.plan.occurrences[a.occurrence as usize];
                    let expected = prev
                        .clone()
                        .or_else(|| Some(occ.pre.clone()).filter(|p| !p.is_empty()));
                    if let Some(post) =
                        fresh(w, &path, &locator, vault, &m, &a, occ.range, expected)
                    {
                        prev = Some(post);
                    }
                }
            }
        }
    }
    settle(w, vault, m)
}

/// An `intent` with no `done`: look at the channel and finish or mark it.
fn resolve(w: &str, path: &Path, vault: &mut Vault, il: &Line) -> Option<String> {
    let n = il.n;
    let (pre, post) = (il.pre.clone()?, il.post.clone()?);
    let now = file_hash(path);
    if now.as_deref() == Some(&post) {
        let mut d = line(n, Step::Done);
        d.post = Some(post.clone());
        log(vault, w, &d).ok()?;
        return Some(post);
    }
    if now.as_deref() == Some(&pre) {
        let (range, ph) = (il.range?, il.placeholder.as_deref()?);
        let wrote = replace_range(path, range, None, ph.as_bytes(), &pre)
            .ok()
            .and_then(|(_, loc)| loc.post_sha256)
            .filter(|h| *h == post);
        if wrote.is_some() {
            failpoint();
            let mut d = line(n, Step::Done);
            d.post = Some(post.clone());
            log(vault, w, &d).ok()?;
            return Some(post);
        }
    }
    let _ = log(vault, w, &with_why(n, Step::Failed, "changed during apply"));
    None
}

#[allow(clippy::too_many_arguments)]
fn fresh(
    w: &str,
    path: &Path,
    locator: &str,
    vault: &mut Vault,
    m: &Manifest,
    a: &Action,
    range: Option<[u64; 2]>,
    expected: Option<String>,
) -> Option<String> {
    let n = a.n;
    let skip = |vault: &mut Vault, why: &str| {
        let _ = log(vault, w, &with_why(n, Step::Skipped, why));
        None
    };
    let Ok(bytes) = std::fs::read(path) else {
        return skip(vault, "file could not be read");
    };
    let cur = sha256_hex(&bytes);
    if expected.as_ref().is_some_and(|e| *e != cur) {
        return skip(vault, "changed since the plan");
    }
    let range = range.unwrap_or([0, bytes.len() as u64]);
    let Some(held) = bytes.get(range[0] as usize..range[1] as usize) else {
        return skip(vault, "changed since the plan");
    };
    let ph = placeholder(w, n);
    if m.recovery != RecoveryMode::None {
        failpoint();
        if vault
            .put_original(w, n, &Original::Bytes(held.to_vec()))
            .is_err()
        {
            let _ = log(
                vault,
                w,
                &with_why(n, Step::Failed, "the vault could not be written"),
            );
            return None;
        }
        failpoint();
    }
    let new = [
        &bytes[..range[0] as usize],
        ph.as_bytes(),
        &bytes[range[1] as usize..],
    ]
    .concat();
    let post = sha256_hex(&new);
    let mut il = line(n, Step::Intent);
    il.path = Some(locator.to_string());
    il.range = Some(range);
    il.pre = Some(cur.clone());
    il.post = Some(post.clone());
    il.placeholder = Some(ph.clone());
    if log(vault, w, &il).is_err() {
        return None;
    }
    if replace_range(path, range, Some(held), ph.as_bytes(), &cur).is_err() {
        let _ = log(vault, w, &with_why(n, Step::Failed, "changed during apply"));
        return None;
    }
    failpoint();
    let mut d = line(n, Step::Done);
    d.post = Some(post.clone());
    log(vault, w, &d).ok()?;
    Some(post)
}

pub fn restore_files(
    w: &str,
    root: &Path,
    vault: &mut Vault,
    only: Option<&[String]>,
) -> Vec<Action> {
    let Ok(_lock) = vault.lock() else {
        return Vec::new();
    };
    let Ok(m) = vault.manifest(w) else {
        return Vec::new();
    };
    for (locator, acts) in groups(&m) {
        let chosen = only.is_none_or(|names| {
            let o = &m.plan.occurrences[acts[0].occurrence as usize];
            names
                .iter()
                .any(|x| *x == o.channel.name || *x == o.channel.label())
        });
        if !chosen {
            continue;
        }
        let path = root.join(&locator);
        let lines = vault.journal_lines(w).unwrap_or_default();
        let st = statuses(&lines);
        // Reverse of apply order: the order the `done` lines were written.
        let mut todo: Vec<&Action> = acts
            .iter()
            .filter(|a| {
                st.get(&a.n).is_some_and(|s| {
                    matches!(
                        s.phase,
                        Phase::Done | Phase::RestoreIntent | Phase::NotRestored(_)
                    )
                })
            })
            .collect();
        todo.sort_by_key(|a| std::cmp::Reverse(st[&a.n].seq));
        for a in todo {
            restore_one(w, &path, vault, &m, a, &st[&a.n]);
        }
    }
    settle(w, vault, m)
}

fn restore_one(w: &str, path: &Path, vault: &mut Vault, m: &Manifest, a: &Action, s: &Status) {
    let n = a.n;
    let not = |vault: &mut Vault, why: &str| {
        let _ = log(vault, w, &with_why(n, Step::NotRestored, why));
    };
    let Some(il) = &s.intent else {
        return not(vault, "journal is damaged");
    };
    let (Some(pre), Some(post), Some(range), Some(ph)) = (
        il.pre.clone(),
        il.post.clone(),
        il.range,
        il.placeholder.clone(),
    ) else {
        return not(vault, "journal is damaged");
    };
    if m.recovery == RecoveryMode::None {
        return not(vault, NO_COPY);
    }
    let original = match vault.original(w, n) {
        Ok(Some(Original::Bytes(b))) => b,
        Ok(_) => return not(vault, "the vault holds no original for this action"),
        Err(e) => return not(vault, &clip_why(e.trim_start_matches("invalid_state: "))),
    };
    let now = file_hash(path);
    // An earlier run may have written the original and stopped before its journal line.
    if now.as_deref() == Some(&pre) && matches!(s.phase, Phase::RestoreIntent) {
        let _ = log(vault, w, &line(n, Step::Restored));
        return;
    }
    if now.as_deref() != Some(&post) {
        return not(vault, "changed since it was withheld");
    }
    if matches!(s.phase, Phase::Done | Phase::NotRestored(_))
        && log(vault, w, &line(n, Step::RestoreIntent)).is_err()
    {
        return;
    }
    let at = [range[0], range[0] + ph.len() as u64];
    if replace_range(path, at, Some(ph.as_bytes()), &original, &post).is_err() {
        return not(vault, "changed since it was withheld");
    }
    failpoint();
    if file_hash(path).as_deref() == Some(&pre) {
        let _ = log(vault, w, &line(n, Step::Restored));
    } else {
        not(vault, "the bytes read back differ from the original");
    }
}
