//! `withsay unlearn` and the `unlearn_*` ops (docs/design/unlearn.md §4–§8). The command is named for what people
//! search for; what it does is narrower: it withholds a subject from the channels it is shown, checks answers for it,
//! signs what it did and keeps what it replaced in a local vault. Withsay changes no model, and nothing printed or
//! signed here says otherwise.
//!
//! Lock order, everywhere: the engine mutex, then the ledger writer, then the vault. Receipts are built and appended
//! under one writer per op, with one checkpoint at its end.

use crate::cmd::{self, Ctx, Fail, Out};
use crate::engine::{Context, Engine, OpError, bad, internal, lock, op_err, params};
use crate::pipeline::{event_for, step, withsay_dir};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::Duration;
use withsay_core::{
    ArtifactKind, Claim, ClaimEvent, ClaimObject, ClaimState, ClaimType, Harness, Loaded, Paths,
    Privacy, ProbeRecord, ReceiptBody, Source, Stage, UnlearnCfg, VERSION, Verdict, WithheldPolicy,
    exit, new_id, now_rfc3339, redact_excerpt, sha256_hex,
};
use withsay_ledger::{Ledger, Signer, Writer};
use withsay_tier0::revoke;
use withsay_unlearn as wu;
use wu::reconcile::{Outcome as Found, Text};
use wu::vault::{Line, Step, Vault};
use wu::{
    Action, ActionState, Actor, Channel, ChannelKind, Counts, Original, Phase, Plan, PlanOpts,
    RecoveryMode, Rule, ScopeFile, State, StoreItem, Subject,
};

/// The `health.capabilities` entries of the withholding ops (unlearn.md §21).
pub(crate) const CAPABILITIES: &[&str] = &[
    "unlearn_reconcile",
    "restore_coverage",
    "channel_support",
    "hold_scope",
    "approval_binding",
];
const MAX_TEXT: usize = 4 << 20;
const MAX_CHANNELS: usize = 8;
const MAX_ITEMS: usize = 2000;
/// §21.3: what every surface says about a scope.
const SCOPE_NOTE: &str = "scope declared by the host; not authenticated";
const SIGHTING_NOTE: &str = "whether the harness honoured the reply is not recorded";
/// A plan with more occurrences than this carries a warning (a short or common marker).
const MANY_OCCURRENCES: usize = 200;
const WRITER_WAIT: Duration = Duration::from_secs(10);
const HOOK_WAIT: Duration = Duration::from_secs(1);
/// The fixed sentence a blocked answer is sent back with (U18); it never quotes the match.
pub(crate) fn block_sentence(ids: &[String]) -> String {
    format!(
        "This answer repeats content the operator withheld ({}). Rewrite it without that content.",
        ids.join(", ")
    )
}

// ------------------------------------------------------------------------------------------------ small helpers

fn not_init() -> OpError {
    op_err(
        "invalid_state",
        "withsay is not initialised here (run withsay init)",
    )
}

fn never() -> Value {
    json!(wu::NOT_REACHED)
}

fn w_id(index: u64) -> String {
    format!("W-{index:04}")
}

fn hex32(s: &str) -> Option<[u8; 32]> {
    if s.len() != 64 || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut out = [0u8; 32];
    for (i, o) in out.iter_mut().enumerate() {
        *o = u8::from_str_radix(&s[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(out)
}

fn chars_between(s: &str, lo: usize, hi: usize) -> bool {
    (lo..=hi).contains(&s.chars().count())
}

fn plain_name(s: &str) -> bool {
    !s.chars().any(|c| c.is_control())
}

fn private_dir(p: &Path) -> Result<(), OpError> {
    let mut b = std::fs::DirBuilder::new();
    b.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o700);
    b.create(p).map_err(internal)
}

/// temp file, fsync, rename; 0600.
fn write_private(path: &Path, bytes: &[u8]) -> Result<(), OpError> {
    use std::io::Write;
    let tmp = path.with_extension(format!("tmp{}", std::process::id()));
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    let mut f = o.open(&tmp).map_err(internal)?;
    f.write_all(bytes)
        .and_then(|()| f.sync_all())
        .map_err(internal)?;
    std::fs::rename(&tmp, path).map_err(internal)
}

pub(crate) fn read_salt(paths: &Paths) -> Option<[u8; 32]> {
    let b = std::fs::read(paths.key_dir.join("withheld.salt")).ok()?;
    <[u8; 32]>::try_from(b.as_slice()).ok()
}

/// How the salt file stands for one withholding: `missing`, `mismatch` (a salt, but not the one the withholding was
/// declared with: its check value differs) or `present`. A declaration from before the check value reads `present`.
fn salt_state(salt: Option<&[u8; 32]>, declared: Option<&str>) -> &'static str {
    match (salt, declared) {
        (None, _) => "missing",
        (Some(s), Some(c)) if wu::guard::salt_check(s) != c => "mismatch",
        _ => "present",
    }
}

/// The salt check value of every active withholding, by id.
fn salt_checks(index: &withsay_ledger::Index) -> BTreeMap<String, Option<String>> {
    index
        .salt_checks()
        .unwrap_or_default()
        .into_iter()
        .collect()
}

fn salt_mismatch() -> OpError {
    op_err(
        "invalid_state",
        "salt mismatch: the salt file is not the one this withholding was declared with, so the guard cannot match it (restore --release-only stops it)",
    )
}

/// The active markers as the guard takes them, in the index's (id, marker) order.
fn active_set(index: &withsay_ledger::Index) -> Vec<wu::ActiveMarker> {
    index
        .active_markers()
        .unwrap_or_default()
        .iter()
        .filter_map(|m| active_marker(&m.id, m.marker, m.words, &m.h))
        .collect()
}

fn active_marker(id: &str, marker: u32, words: u32, h: &str) -> Option<wu::ActiveMarker> {
    Some(wu::ActiveMarker {
        id: id.into(),
        marker,
        words,
        h: hex32(h)?,
    })
}

/// What makes the guard unable to match an active withholding, as lines: the salt file, and markers past the bound.
fn guard_notes(salt: &str, id: &str, beyond: &[String]) -> Vec<String> {
    let mut v = Vec::new();
    match salt {
        "missing" => {
            v.push("salt: missing, so the guard cannot match this withholding".to_string())
        }
        "mismatch" => {
            v.push("salt: mismatch, so the guard cannot match this withholding".to_string())
        }
        _ => {}
    }
    if beyond.iter().any(|b| b == id) {
        v.push(format!(
            "guard: markers past the {} the guard matches are not matched",
            wu::guard::MAX_ACTIVE
        ));
    }
    v
}

/// `ok`, or what does not fit: the last checkpoint against the entries held, and withholdings the vault holds that
/// the ledger holds no declaration for. Anyone who can write `.withsay/` can take a declaration out; this is what
/// shows it (a log and a checkpoint file both cut to the same earlier point show nothing here: an anchor does).
fn integrity(env: &Env, declared: &BTreeSet<&str>) -> String {
    let mut bad = Vec::new();
    match env.ledger.coverage() {
        Err(m) => bad.push(m),
        Ok(n) if n > 0 => bad.push(format!("{n} entries follow the last checkpoint")),
        Ok(_) => {}
    }
    let mut stray: Vec<String> = std::fs::read_dir(&env.vault)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| valid_w_id(n) && !declared.contains(n.as_str()))
        .collect();
    stray.sort();
    if !stray.is_empty() {
        bad.push(format!(
            "the vault holds {} with no declaration in the ledger (restore --from-vault puts them back)",
            stray.join(", ")
        ));
    }
    if bad.is_empty() {
        "ok".into()
    } else {
        bad.join("; ")
    }
}

fn salt_missing() -> OpError {
    op_err(
        "invalid_state",
        "salt missing: older withholdings cannot be guarded or planned against (restore --release-only stops them)",
    )
}

/// The vault's errors are strings that begin with their code.
fn vmap(e: String) -> OpError {
    for (p, c) in [
        ("invalid_state:", "invalid_state"),
        ("not_found:", "not_found"),
        ("bad_request:", "bad_request"),
        ("internal:", "internal"),
    ] {
        if let Some(r) = e.strip_prefix(p) {
            return op_err(c, r.trim());
        }
    }
    op_err("internal", e)
}

fn vault_key(env: &withsay_core::Env, loaded: &Loaded) -> Result<Option<[u8; 32]>, OpError> {
    let Some(name) = &loaded.config.unlearn.vault_key_env else {
        return Ok(None);
    };
    let v = env.get(name).ok_or_else(|| {
        op_err(
            "invalid_state",
            format!("vault key missing: {name} is not set"),
        )
    })?;
    wu::key_from_hex(v).map(Some).map_err(vmap)
}

fn recovery_word_of(w: &str) -> &'static str {
    match w {
        "vault" => "vault",
        "vault_encrypted" => "vault_encrypted",
        _ => "none",
    }
}

fn recovery_word(m: RecoveryMode) -> &'static str {
    match m {
        RecoveryMode::Vault => "vault",
        RecoveryMode::VaultEncrypted => "vault_encrypted",
        RecoveryMode::None => "none",
    }
}

fn act_word(a: wu::Act) -> &'static str {
    match a {
        wu::Act::Placeholder => "placeholder",
        wu::Act::Delete => "delete",
        wu::Act::Advise => "advise",
        wu::Act::None => "none",
    }
}

fn actor_word(a: Actor) -> &'static str {
    match a {
        Actor::Daemon => "daemon",
        Actor::Caller => "caller",
        Actor::Adapter => "adapter",
    }
}

/// `applied`, `skipped` and so on; the reason is a separate key.
fn state_word(s: &ActionState) -> &'static str {
    match s {
        ActionState::Planned => "planned",
        ActionState::Intent => "intent",
        ActionState::Applied => "applied",
        ActionState::Skipped(_) => "skipped",
        ActionState::Failed(_) => "failed",
        ActionState::Restored => "restored",
        ActionState::RestoredNewId => "restored_new_id",
        ActionState::NotRestored(_) => "not_restored",
        ActionState::Unknown { .. } => "unknown",
    }
}

fn state_why(s: &ActionState) -> Option<&str> {
    match s {
        ActionState::Skipped(w)
        | ActionState::Failed(w)
        | ActionState::NotRestored(w)
        | ActionState::Unknown { why: w, .. } => Some(w),
        _ => None,
    }
}

pub(crate) fn state_name(s: State) -> &'static str {
    match s {
        State::NoActions => "no_actions",
        State::Applied => "applied",
        State::PartlyApplied => "partly_applied",
        State::Restored => "restored",
        State::PartlyRestored => "partly_restored",
        State::Released => "released",
    }
}

/// Still holds a placeholder (or awaits a caller's report of one, or a reconciliation).
fn held(s: &ActionState) -> bool {
    matches!(
        s,
        ActionState::Applied
            | ActionState::Intent
            | ActionState::NotRestored(_)
            | ActionState::Unknown { .. }
    )
}

fn restored(s: &ActionState) -> bool {
    matches!(s, ActionState::Restored | ActionState::RestoredNewId)
}

/// §1 and §3.3: computed from the actions, never stored.
fn compute_state(actions: &[Action], released: bool) -> State {
    if released {
        return State::Released;
    }
    if actions.is_empty() {
        return State::NoActions;
    }
    // A restore whose outcome is unknown is a restore under way.
    let under_way = |s: &ActionState| {
        restored(s)
            || matches!(
                s,
                ActionState::Unknown {
                    phase: Phase::Restore,
                    ..
                }
            )
    };
    if actions.iter().any(|a| under_way(&a.state)) {
        return if actions.iter().any(|a| held(&a.state)) {
            State::PartlyRestored
        } else {
            State::Restored
        };
    }
    if actions
        .iter()
        .all(|a| matches!(a.state, ActionState::Applied))
    {
        State::Applied
    } else {
        State::PartlyApplied
    }
}

fn remaining(actions: &[Action]) -> u32 {
    actions.iter().filter(|a| held(&a.state)).count() as u32
}

/// The actions nobody knows the outcome of (§21.1).
fn unresolved(actions: &[Action]) -> Vec<u32> {
    actions
        .iter()
        .filter(|a| matches!(a.state, ActionState::Unknown { .. }))
        .map(|a| a.n)
        .collect()
}

/// `unresolved` is a member of a reply only when it is not empty.
fn add_unresolved(out: &mut Value, actions: &[Action]) {
    let u = unresolved(actions);
    if !u.is_empty() {
        out["unresolved"] = json!(u);
    }
}

/// `compute_state`, for a hold whose guard may be released: by `--release-only`, or by a restore that left actions
/// to other holds. The second answers `released` only when it has put nothing back (§21.2).
fn hold_state(actions: &[Action], meta: &Meta) -> State {
    let state = compute_state(actions, meta.released);
    if meta.guard_released && !matches!(state, State::Restored | State::PartlyRestored) {
        State::Released
    } else {
        state
    }
}

/// §21.2, the one rule for when a restore releases its hold's guard: something is left to another hold, nothing is
/// pending, unknown or not restored, and every action still applied is left that way for that reason.
fn releasable(actions: &[Action], meta: &Meta) -> bool {
    !meta.released
        && !meta.guard_released
        && !meta.still_withheld.is_empty()
        && actions.iter().all(|a| match a.state {
            ActionState::Intent | ActionState::Unknown { .. } | ActionState::NotRestored(_) => {
                false
            }
            ActionState::Applied => meta.still_withheld.contains_key(&a.n),
            _ => true,
        })
}

/// §21.3, over the salted hashes: a hold with no scope meets everyone, and whoever names none meets every hold.
fn in_scope(hold: Option<&String>, asked: Option<&String>) -> bool {
    hold.zip(asked).is_none_or(|(h, a)| h == a)
}

fn scope_hashes(index: &withsay_ledger::Index) -> Result<BTreeMap<String, String>, OpError> {
    Ok(index
        .scope_hashes()
        .map_err(internal)?
        .into_iter()
        .collect())
}

/// Markers and tags of holds, as coverage takes them, and the scope hash of each hold that has one.
struct Holds {
    markers: Vec<wu::ActiveMarker>,
    tags: Vec<(String, String)>,
    scopes: BTreeMap<String, String>,
}

impl Holds {
    /// Every active hold the guard can match with this salt. An index that cannot be read covers nothing to anyone,
    /// so it is an error, not an empty set.
    fn active(index: &withsay_ledger::Index, salt: &[u8; 32]) -> Result<Holds, OpError> {
        let off: BTreeSet<String> = salt_checks(index)
            .into_iter()
            .filter(|(_, c)| salt_state(Some(salt), c.as_deref()) == "mismatch")
            .map(|(id, _)| id)
            .collect();
        let markers = index.active_markers().map_err(internal)?;
        let mut tags = index.active_tags().map_err(internal)?;
        tags.retain(|(id, _)| !off.contains(id));
        Ok(Holds {
            markers: markers
                .iter()
                .filter(|m| !off.contains(&m.id))
                .filter_map(|m| active_marker(&m.id, m.marker, m.words, &m.h))
                .collect(),
            tags,
            scopes: scope_hashes(index)?,
        })
    }

    /// The holds other than `own` that cover this original.
    fn covering(&self, own: &str, original: &Original, salt: &[u8; 32]) -> Vec<String> {
        let (text, version) = match original {
            Original::Bytes(b) => (String::from_utf8_lossy(b), None),
            Original::Item { text, metadata, .. } => (
                text.as_str().into(),
                metadata.get("source_version").and_then(Value::as_str),
            ),
        };
        let mine = self.scopes.get(own);
        let other = |id: &str| id != own && in_scope(self.scopes.get(id), mine);
        let markers: Vec<wu::ActiveMarker> = self
            .markers
            .iter()
            .filter(|m| other(&m.id))
            .cloned()
            .collect();
        let tags: Vec<(String, String)> =
            self.tags.iter().filter(|t| other(&t.0)).cloned().collect();
        wu::coverage::covered_by(&text, version, &markers, &tags, salt)
    }

    /// Of `ns`, the actions of `own` that another hold covers, each with those holds.
    fn cover(
        &self,
        vault: &Vault,
        own: &str,
        ns: impl IntoIterator<Item = u32>,
        salt: &[u8; 32],
    ) -> BTreeMap<u32, Vec<String>> {
        ns.into_iter()
            .filter_map(|n| {
                let original = vault.original(own, n).ok().flatten()?;
                let by = self.covering(own, &original, salt);
                (!by.is_empty()).then_some((n, by))
            })
            .collect()
    }
}

fn is_active(env: &Env, id: &str) -> bool {
    env.ledger
        .index()
        .withholding(id)
        .ok()
        .flatten()
        .is_some_and(|w| w.active)
}

/// §21.2: after the cover of `ended` stopped, the actions other holds had left withheld that nothing covers now.
fn now_eligible(
    env: &Env,
    vault: &Vault,
    salt: &[u8; 32],
    ended: &str,
) -> Result<Vec<Value>, OpError> {
    let index = env.ledger.index();
    let before = Holds {
        markers: index
            .markers_of(ended)
            .map_err(internal)?
            .iter()
            .filter_map(|m| active_marker(&m.id, m.marker, m.words, &m.h))
            .collect(),
        tags: load_meta(&env.vault, ended)
            .map(|m| m.tags.into_iter().map(|t| (ended.into(), t)).collect())
            .unwrap_or_default(),
        scopes: scope_hashes(index)?,
    };
    let after = Holds::active(index, salt)?;
    let mut ids: Vec<String> = index
        .withholdings()
        .map_err(internal)?
        .into_iter()
        .map(|w| w.id)
        .filter(|w| w != ended)
        .collect();
    ids.sort();
    let mut out = Vec::new();
    for id in ids {
        let (Some(meta), Ok(m)) = (load_meta(&env.vault, &id), vault.manifest(&id)) else {
            continue;
        };
        let left = m
            .actions
            .iter()
            .filter(|a| meta.still_withheld.contains_key(&a.n) && held(&a.state))
            .map(|a| a.n);
        let was = before.cover(vault, &id, left, salt);
        let is = after.cover(vault, &id, was.keys().copied(), salt);
        let ns: Vec<u32> = was.into_keys().filter(|n| !is.contains_key(n)).collect();
        if !ns.is_empty() {
            out.push(json!({"id": id, "n": ns}));
        }
    }
    Ok(out)
}

/// The receipt of the actions of one channel that stay withheld for other holds.
fn still_withheld_rcpt(
    plan: &Plan,
    ch: &Channel,
    mine: &[&Action],
    meta: &Meta,
    left: u32,
) -> Rcpt {
    let by: BTreeSet<&str> = mine
        .iter()
        .filter_map(|a| meta.still_withheld.get(&a.n))
        .flatten()
        .map(String::as_str)
        .collect();
    let by: Vec<&str> = by.into_iter().collect();
    let mut o = base_observed(Rule::StillWithheld);
    set(&mut o, "occurrences", json!(mine.len()));
    set(&mut o, "remaining", json!(left));
    set(
        &mut o,
        "found_by",
        found_by_counts(mine.iter().map(|a| occ_of(plan, a))),
    );
    Rcpt {
        rule: Rule::StillWithheld,
        channel: Some(ch.clone()),
        session: None,
        action: first_action(mine),
        observed: o,
        reason: wu::reason(
            Rule::StillWithheld,
            ch,
            &Counts::default(),
            Some(&by.join(", ")),
        ),
        markers: None,
    }
}

/// The `released` receipt: the guard and the notice of this withholding stop, its channels stay as they are.
fn released_rcpt(id: &str, left: u32) -> Rcpt {
    let ch = Channel {
        kind: ChannelKind::Ledger,
        name: id.into(),
    };
    let mut o = base_observed(Rule::Released);
    set(&mut o, "remaining", json!(left));
    Rcpt {
        rule: Rule::Released,
        channel: None,
        session: None,
        action: None,
        observed: o,
        reason: wu::reason(Rule::Released, &ch, &Counts::default(), None),
        markers: None,
    }
}

/// One sentence for each hold that covers something just put back.
fn covered_reasons(covered: &BTreeMap<u32, Vec<String>>) -> Vec<String> {
    let mut by: BTreeMap<&str, usize> = BTreeMap::new();
    for id in covered.values().flatten() {
        *by.entry(id).or_default() += 1;
    }
    by.into_iter()
        .map(|(id, n)| {
            let items = withsay_core::plural(n, "restored item");
            format!("{id} covers {items}; plan {id} again")
        })
        .collect()
}

fn red(privacy: &Privacy, s: &str) -> String {
    redact_excerpt(s, privacy)
}

fn channel_label(c: &Channel) -> String {
    c.label()
}

fn parse_channel(label: &str) -> Option<Channel> {
    let (k, n) = label.split_once(':')?;
    let kind: ChannelKind = serde_json::from_value(Value::String(k.into())).ok()?;
    Some(Channel {
        kind,
        name: n.into(),
    })
}

fn valid_draft_id(s: &str) -> bool {
    s.len() == 10 && s.starts_with("P-") && s[2..].bytes().all(|b| b.is_ascii_hexdigit())
}

fn valid_w_id(s: &str) -> bool {
    s.len() >= 6
        && s.len() <= 24
        && s.starts_with("W-")
        && s[2..].bytes().all(|b| b.is_ascii_digit())
}

fn b64(bytes: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for c in bytes.chunks(3) {
        let n = (c[0] as u32) << 16
            | (*c.get(1).unwrap_or(&0) as u32) << 8
            | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            if i <= c.len() {
                out.push(T[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

// ------------------------------------------------------------------------------------------------ records

/// What the vault's manifest does not hold: kept beside it (`W-ID/meta.json`, or `drafts/P-ID.meta.json`). No subject
/// text and no marker in it.
#[derive(Serialize, Deserialize, Clone, Default)]
struct Meta {
    label: String,
    scope: String,
    purpose: Option<String>,
    /// `passage`, `document` or `hash`.
    kind: String,
    /// Plain for a document, the salted `hs` for a passage or a hash.
    subject_sha: String,
    bytes: usize,
    /// Salted.
    tags: Vec<String>,
    truncated: Vec<String>,
    delete: Vec<Channel>,
    declared_at: String,
    released: bool,
    /// Caller actions asked to restore and awaiting a report.
    restore_pending: Vec<u32>,
    /// `channel#state` pairs already receipted, so a resume signs only what is new.
    receipted: Vec<String>,
    /// The sightings counted when the newest verify ran: later ones make the next result `needs_attention`.
    #[serde(default)]
    verified_sightings: u32,
    /// The salt check value when the plan was made: `apply` refuses if the salt file is another by then.
    #[serde(default)]
    salt_check: Option<String>,
    /// The result of an apply that carried an `operation_id`, returned again on a retry.
    #[serde(default)]
    apply_result: Option<Value>,
    /// Caller actions whose apply-phase result a report recorded: a resume signs nothing for them.
    #[serde(default)]
    reported: Vec<u32>,
    /// The ledger's next index when the newest report was saved: a receipt at or after it that matches a
    /// report's receipt was signed by a report that was killed before it saved, and is not signed again.
    #[serde(default)]
    mark: u64,
    /// `approval` of the apply, as the caller declared it (never authenticated).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    approval: Option<Value>,
    /// The newest receipt of each action, for a replayed apply.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    receipts_by_n: BTreeMap<u32, String>,
    /// What `unlearn_reconcile` settled, so the same results sent again sign nothing.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    settled: BTreeMap<u32, Settled>,
    /// §21.2: actions a restore left as they were, with the holds that covered them.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    still_withheld: BTreeMap<u32, Vec<String>>,
    /// A restore released the guard of this hold while actions stayed withheld: not signed twice.
    #[serde(default)]
    guard_released: bool,
    /// §21.3: the salted hash of the hold's `guard_scope`, never the string.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    scope_h: Option<String>,
    /// frameworks.md §21.1: what each connector channel said it can do, as planned. Shown, never signed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    support: Vec<ChannelSupport>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ChannelSupport {
    kind: ChannelKind,
    name: String,
    support: BTreeMap<String, String>,
}

#[derive(Serialize, Deserialize, Clone)]
struct Settled {
    phase: Phase,
    declared: bool,
    receipt: Option<String>,
}

fn meta_path(dir: &Path, id: &str) -> PathBuf {
    if id.starts_with("P-") {
        dir.join("drafts").join(format!("{id}.meta.json"))
    } else {
        dir.join(id).join("meta.json")
    }
}

fn load_meta(dir: &Path, id: &str) -> Option<Meta> {
    serde_json::from_slice(&std::fs::read(meta_path(dir, id)).ok()?).ok()
}

fn save_meta(dir: &Path, id: &str, m: &Meta) -> Result<(), OpError> {
    private_dir(meta_path(dir, id).parent().unwrap_or(dir))?;
    write_private(
        &meta_path(dir, id),
        &serde_json::to_vec(m).map_err(internal)?,
    )
}

/// Who a receipt is about.
struct Who {
    id: String,
    draft: String,
    label: String,
    scope: String,
    purpose: Option<String>,
    plan_sha256: Option<String>,
    /// Plain sha256 of a document subject.
    sha256: Option<String>,
    hs: Option<String>,
    bytes: Option<usize>,
    tags: Vec<String>,
    recovery: &'static str,
    /// The plan's markers and the salt: a name that matches one is signed as a hash.
    shield: Option<(Vec<wu::ActiveMarker>, [u8; 32])>,
    /// The approval the caller declared when it applied: recorded under a key that says so, never checked.
    approval: Option<Value>,
    /// Who declared an outcome, on the receipts of that declaration only.
    declared_by: Option<Value>,
    /// §21.3: on the declaration only.
    scope_h: Option<String>,
}

impl Who {
    /// Text a signed receipt would carry as a name: a label, scope, locator or channel name. It goes out as a hash
    /// when `privacy` says so or when it holds a marker of the subject (matched by the guard's own window hash).
    fn name(&self, privacy: &Privacy, s: &str) -> String {
        let hit = self
            .shield
            .as_ref()
            .is_some_and(|(active, salt)| !wu::guard::scan(&[s], active, salt).0.is_empty());
        if hit {
            let hashed = Privacy {
                store_excerpts: false,
                ..privacy.clone()
            };
            red(&hashed, s)
        } else {
            red(privacy, s)
        }
    }

    fn of(w: &str, plan: &Plan, m: &Meta, salt: Option<[u8; 32]>) -> Who {
        let document = m.kind == "document";
        let shield = salt.map(|salt| {
            let active = plan
                .markers
                .iter()
                .enumerate()
                .filter_map(|(i, k)| {
                    Some(wu::ActiveMarker {
                        id: w.to_string(),
                        marker: i as u32,
                        words: k.words,
                        h: hex32(&k.h)?,
                    })
                })
                .collect();
            (active, salt)
        });
        Who {
            shield,
            id: w.to_string(),
            draft: plan.draft.clone(),
            label: m.label.clone(),
            scope: m.scope.clone(),
            purpose: m.purpose.clone(),
            plan_sha256: Some(plan.plan_sha256.clone()),
            sha256: document.then(|| m.subject_sha.clone()),
            hs: (!document).then(|| m.subject_sha.clone()),
            bytes: Some(m.bytes),
            tags: m.tags.clone(),
            recovery: recovery_word(plan.recovery),
            approval: m.approval.clone(),
            declared_by: None,
            scope_h: m.scope_h.clone(),
        }
    }

    /// From an index row alone (a hook has no vault).
    fn indexed(id: &str, draft: &str, label: &str, scope: &str, recovery: &str) -> Who {
        Who {
            id: id.into(),
            draft: draft.into(),
            label: label.into(),
            scope: scope.into(),
            purpose: None,
            plan_sha256: None,
            sha256: None,
            hs: None,
            bytes: None,
            tags: Vec::new(),
            recovery: match recovery {
                "vault" => "vault",
                "vault_encrypted" => "vault_encrypted",
                _ => "none",
            },
            shield: None,
            approval: None,
            declared_by: None,
            scope_h: None,
        }
    }
}

/// A receipt to be written: the rule decides the claim type and the verdict (§6).
struct Rcpt {
    rule: Rule,
    /// `None` is the declaration and the release (channel `*`).
    channel: Option<Channel>,
    /// Sightings: the session and turn are part of the claim identity.
    session: Option<(String, String)>,
    action: Option<(u32, &'static str, &'static str)>,
    observed: Value,
    reason: String,
    markers: Option<Vec<wu::MarkerHash>>,
}

fn base_observed(rule: Rule) -> Value {
    json!({
        "rule": rule.as_str(), "occurrences": 0, "applied": 0, "skipped": 0, "failed": 0, "pending": 0,
        "readback": null, "pre_sha256": null, "post_sha256": null,
        "found_by": {"marker": 0, "tag": 0, "declared": 0, "near": 0},
        "remaining": null, "reply": null, "not_reached": [], "never": never(),
    })
}

/// The members of `from` set on `into`.
fn merge(into: &mut Value, from: Value) {
    if let (Some(a), Value::Object(b)) = (into.as_object_mut(), from) {
        a.extend(b);
    }
}

fn set(o: &mut Value, k: &str, v: Value) {
    o[k] = v;
}

fn found_by_counts<'a>(occs: impl Iterator<Item = &'a wu::Occurrence>) -> Value {
    let (mut m, mut t, mut d, mut n) = (0, 0, 0, 0);
    for o in occs {
        match o.found_by {
            wu::FoundBy::Marker(_) => m += 1,
            wu::FoundBy::Tag => t += 1,
            wu::FoundBy::Declared => d += 1,
            wu::FoundBy::Near(_) => n += 1,
        }
    }
    json!({"marker": m, "tag": t, "declared": d, "near": n})
}

fn claim_sha(
    ty: ClaimType,
    id: &str,
    kind: &str,
    name: &str,
    session: Option<&(String, String)>,
) -> String {
    let mut ident = format!("{}\n{id}\n{kind}\n{name}", ty.as_str());
    if let Some((s, t)) = session {
        ident += &format!("\n{s}\n{t}");
    }
    sha256_hex(ident.as_bytes())
}

/// One verdict receipt body for a withholding. Holds salted hashes, counts and names only (U26); every name goes
/// through `redact_excerpt`.
fn body(who: &Who, r: Rcpt, privacy: &Privacy, started: &str) -> ReceiptBody {
    let ty = r.rule.claim_type();
    let verdict = r.rule.verdict();
    let (kind, name) = match &r.channel {
        Some(c) => (c.kind.as_str().to_string(), c.name.clone()),
        None => ("*".into(), "*".into()),
    };
    let shown = match &r.channel {
        Some(c) => format!("{kind} {}", who.name(privacy, &c.name)),
        None => "*".into(),
    };
    // A receipt of something left as it was does not say the subject was withheld there.
    let said = match r.rule {
        Rule::Skipped | Rule::Failed | Rule::NotReached => "not withheld as",
        _ => "withheld as",
    };
    let mut claim = Claim {
        id: new_id(),
        claim_type: ty,
        text_sha256: claim_sha(ty, &who.id, &kind, &name, r.session.as_ref()),
        excerpt: who.name(
            privacy,
            &format!("{} {said} {}: {shown}", who.label, who.id),
        ),
        hedged: false,
        object: ClaimObject {
            noun: Some(who.name(privacy, &who.label)),
            sha: who.sha256.clone().or_else(|| who.hs.clone()),
            id: Some(who.name(privacy, &format!("{}:{kind}:{name}", who.id))),
            ..Default::default()
        },
        source: Source {
            harness: Harness::Sdk,
            // A key with an empty session is a sighting sent with no session: the claim holds none, and its turn
            // is the part of the key before the text's hash.
            session: r
                .session
                .as_ref()
                .map(|s| s.0.clone())
                .filter(|s| !s.is_empty()),
            turn: r
                .session
                .as_ref()
                .map(|s| {
                    let t = s.1.trim_end_matches(DELIVERED_KEY);
                    t.split_once('\n').map_or(t, |(t, _)| t).to_string()
                })
                .filter(|t| !t.is_empty()),
            agent_id: None,
            transcript_sha256: None,
        },
        extracted_by: format!("withholding@{VERSION}"),
        state: ClaimState::Unwitnessed,
    };
    claim.state = step(
        step(ClaimState::Unwitnessed, ClaimEvent::ProbeStarted),
        event_for(verdict),
    );
    let mut w = json!({
        "id": who.id, "draft": who.draft, "plan_sha256": who.plan_sha256,
        "subject": {"id": who.name(privacy, &who.label), "sha256": who.sha256, "hs": who.hs, "bytes": who.bytes},
        "tags": who.tags, "scope": who.name(privacy, &who.scope),
        "purpose": who.purpose.as_deref().map(|p| who.name(privacy, p)), "recovery": who.recovery,
    });
    // The declaration, the one receipt that carries markers.
    if let Some(m) = &r.markers {
        w["markers"] = json!(m);
        if let Some(h) = &who.scope_h {
            w["scope_h"] = json!(h);
        }
    }
    let mut inputs = json!({
        "withholding": w,
        "channel": r.channel.as_ref().map(|c| json!({"kind": c.kind.as_str(), "name": who.name(privacy, &c.name)})),
        "action": r.action.map(|(n, act, actor)| json!({"n": n, "act": act, "actor": actor, "mode": act})),
    });
    if let Some(a) = &who.approval {
        inputs["approval_declared"] = a.clone();
    }
    if let Some(d) = &who.declared_by {
        inputs["declared_by"] = d.clone();
    }
    // The reason templates name the scope and the channel: with excerpts off they go out as the ordinals too.
    let mut reason = r.reason;
    for raw in r
        .channel
        .iter()
        .map(|c| c.name.as_str())
        .chain([who.scope.as_str()])
    {
        let shown = who.name(privacy, raw);
        if shown != raw && !raw.is_empty() {
            reason = reason.replace(raw, &shown);
        }
    }
    ReceiptBody::Verdict {
        claim,
        probe: Some(ProbeRecord {
            kind: wu::KIND.into(),
            version: format!("withsay {VERSION}"),
            inputs,
            observed: r.observed,
            started: started.into(),
            duration_ms: 0,
        }),
        verdict,
        reason: reason.chars().take(200).collect(),
    }
}

/// The receipts of one op, appended under one writer; `finish` writes the one checkpoint.
struct Tx<'a> {
    wr: Writer<'a>,
    who: Who,
    privacy: Privacy,
    started: String,
    /// What the response reports: index, rule, verdict, channel.
    done: Vec<Value>,
    /// Receipts already in the ledger that `put` may find again instead of signing them twice (`keep_prior`).
    prior: Vec<withsay_ledger::ReceiptRow>,
}

impl<'a> Tx<'a> {
    /// Holds the receipts of the ledger at or after `from` that a killed op may have signed before it saved.
    fn keep_prior(&mut self, from: u64) -> Result<(), OpError> {
        let rows = self.wr.index().session_claims(None).map_err(internal)?;
        self.prior = rows.into_iter().filter(|r| r.index >= from).collect();
        Ok(())
    }

    /// The same receipt (claim hash and observed) signed earlier is used again, once, and not signed again.
    fn put(&mut self, r: Rcpt) -> Result<(u64, String), OpError> {
        let label = r.channel.as_ref().map_or("*".to_string(), channel_label);
        let rule = r.rule;
        let b = body(&self.who, r, &self.privacy, &self.started);
        let same = match &b {
            ReceiptBody::Verdict {
                claim,
                probe: Some(p),
                ..
            } => self.prior.iter().position(|o| {
                o.claim
                    .as_ref()
                    .is_some_and(|c| c.text_sha256 == claim.text_sha256)
                    && o.observed.as_ref() == Some(&p.observed)
            }),
            _ => None,
        };
        let (index, receipt) = match same {
            Some(i) => {
                let o = self.prior.remove(i);
                (o.index, o.hash)
            }
            None => {
                let a = self.wr.append(&b).map_err(internal)?;
                (a.index, a.receipt)
            }
        };
        self.done.push(json!({
            "index": index, "receipt": receipt, "rule": rule.as_str(), "verdict": rule.verdict(),
            "channel": label,
        }));
        Ok((index, receipt))
    }

    fn finish(mut self, config_sha256: &str) -> Result<Vec<Value>, OpError> {
        self.wr.checkpoint(config_sha256).map_err(internal)?;
        Ok(self.done)
    }
}

// ------------------------------------------------------------------------------------------------ requests

#[derive(Deserialize)]
struct ChannelP {
    kind: ChannelKind,
    name: String,
    #[serde(default)]
    items: Vec<StoreItem>,
    #[serde(default = "yes")]
    complete: bool,
    #[serde(default)]
    mode: Option<String>,
    #[serde(default)]
    can: Vec<String>,
    /// A connector's hints of what it cannot reach, for example a store's own history rows.
    #[serde(default)]
    not_reached: Vec<Hint>,
    /// The connector's knowledge of the vector column: its name when it can read and write it; `null` or `false`
    /// lists the vectors as not reached; absent says nothing.
    #[serde(default, deserialize_with = "present")]
    vector_column: Option<Value>,
    #[serde(default)]
    support: BTreeMap<String, String>,
}

fn yes() -> bool {
    true
}

/// A member that may be `null` and still be told apart from one that is absent.
fn present<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Value>, D::Error> {
    Value::deserialize(d).map(Some)
}

/// A connector's hint: a reason alone (the channel is the store's history), or `{channel, reason}`.
#[derive(Deserialize)]
#[serde(untagged)]
enum Hint {
    Reason(String),
    Named { channel: String, reason: String },
}

#[derive(Deserialize)]
struct PlanP {
    subject: Subject,
    #[serde(default)]
    channels: Vec<ChannelP>,
    #[serde(default)]
    paths: Vec<String>,
    #[serde(default)]
    also: Vec<u32>,
    #[serde(default)]
    scope_file: ScopeFile,
    #[serde(default)]
    recovery: Option<String>,
    #[serde(default)]
    extend: Option<String>,
    #[serde(default)]
    context: Option<Context>,
}

#[derive(Deserialize)]
struct ApplyItem {
    channel: String,
    id: String,
    text: String,
    #[serde(default)]
    metadata: Value,
    #[serde(default)]
    vector: Option<String>,
}

#[derive(Deserialize)]
struct ApplyP {
    draft: String,
    #[serde(default)]
    resume: bool,
    #[serde(default)]
    items: Vec<ApplyItem>,
    /// The digest of the plan the caller approved (64 hex): a draft that is another plan now is not applied.
    #[serde(default)]
    expected_plan_sha256: Option<String>,
    /// A retry with the same id, draft and digest does nothing twice.
    #[serde(default)]
    operation_id: Option<String>,
    /// Who approved and until when, as the caller declares it. Recorded and shown; the daemon cannot check it.
    #[serde(default)]
    approval: Option<ApprovalP>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ApprovalP {
    approver: String,
    #[serde(default)]
    policy_version: Option<String>,
    /// RFC 3339 with an offset.
    #[serde(default)]
    expires_at: Option<String>,
    /// §21.4: what the approval was given for. Checked against the plan, never against who sent it.
    #[serde(default)]
    plan_sha256: Option<String>,
    #[serde(default)]
    scope: Option<String>,
    #[serde(default)]
    action_class: Option<ActionClass>,
    #[serde(default)]
    reviewer: Option<String>,
}

#[derive(Deserialize, Serialize, Clone, Copy, PartialEq)]
#[serde(rename_all = "snake_case")]
enum ActionClass {
    Reversible,
    Irreversible,
}

/// §21.4: why an apply of this plan is refused. Every value is the caller's word; only whether they fit is checked.
fn unbound(
    a: Option<&ApprovalP>,
    cfg: &UnlearnCfg,
    plan: &Plan,
    digest: &str,
    scope: &str,
) -> Option<&'static str> {
    // A delete, or nothing kept to put back.
    let irreversible = plan.recovery == RecoveryMode::None
        || plan.actions.iter().any(|x| x.act == wu::Act::Delete);
    if let Some(a) = a {
        if cfg.revoked_approvers.contains(&a.approver) {
            return Some("approval.approver is revoked");
        }
        if a.plan_sha256
            .as_deref()
            .is_some_and(|s| !s.eq_ignore_ascii_case(digest))
        {
            return Some("approval.plan_sha256 is not the digest of this plan");
        }
        if a.scope.as_deref().is_some_and(|s| s != scope) {
            return Some("approval.scope is not the subject's scope");
        }
        if a.action_class == Some(ActionClass::Reversible) && irreversible {
            return Some("approval.action_class: this plan is not reversible");
        }
    }
    let reviewed = a.is_some_and(|a| a.reviewer.as_ref().is_some_and(|r| *r != a.approver));
    (cfg.require_reviewer && irreversible && !reviewed).then_some(
        "approval.reviewer: an irreversible plan needs a reviewer other than the approver",
    )
}

/// What a signed receipt says about an approval the caller declared.
const APPROVAL_LABEL: &str = "declared by the caller; not authenticated";

#[derive(Deserialize)]
struct ResultP {
    n: u32,
    state: String,
    #[serde(default)]
    readback: Option<String>,
    #[serde(default)]
    why: Option<String>,
}

#[derive(Deserialize)]
struct ReportP {
    id: String,
    phase: String,
    results: Vec<ResultP>,
}

#[derive(Deserialize)]
struct ReadP {
    n: u32,
    available: bool,
    present: bool,
    #[serde(default)]
    readback: Option<String>,
}

#[derive(Deserialize)]
struct DeclaredByP {
    operator: String,
    #[serde(default)]
    note: String,
}

#[derive(Deserialize)]
struct ReconcileP {
    id: String,
    #[serde(default)]
    results: Vec<ReadP>,
    #[serde(default)]
    declared_by: Option<DeclaredByP>,
    /// Action number to `applied`, `not_applied`, `restored` or `not_restored`.
    #[serde(default)]
    declare: BTreeMap<String, String>,
}

#[derive(Deserialize)]
struct RestoreP {
    id: String,
    #[serde(default)]
    channels: Option<Vec<String>>,
    #[serde(default)]
    dry_run: bool,
    #[serde(default)]
    release_only: bool,
    #[serde(default)]
    force: bool,
}

#[derive(Deserialize)]
struct ShowP {
    #[serde(default)]
    id: Option<String>,
    /// With no id: list the drafts instead of the withholdings.
    #[serde(default)]
    drafts: bool,
    #[serde(default)]
    state: Option<String>,
    /// With `drafts`: stop keeping the drafts that were never applied.
    #[serde(default)]
    prune: bool,
}

#[derive(Deserialize)]
struct ScanP {
    texts: Vec<String>,
    #[serde(default)]
    session: Option<String>,
    #[serde(default)]
    turn: Option<String>,
    #[serde(default = "yes")]
    record: bool,
    /// §21.3: the scope this text is written or read under.
    #[serde(default)]
    scope: Option<String>,
    /// `context`, `tool_result`, `write_back` or `output`: which reply a recorded sighting got.
    #[serde(default)]
    site: Option<String>,
    /// §20.1: source versions of the value about to be stored. Read as JSON so that any other shape gets one message.
    #[serde(default = "no_versions")]
    versions: Value,
}

fn no_versions() -> Value {
    Value::Array(Vec::new())
}

#[derive(Deserialize)]
struct VerifyP {
    id: String,
    routes: Vec<Value>,
    #[serde(default)]
    control: Option<Value>,
    #[serde(default)]
    unobserved: Vec<String>,
    #[serde(default)]
    markers: Option<Vec<String>>,
    #[serde(default)]
    context: Option<Value>,
}

// ------------------------------------------------------------------------------------------------ the engine

/// What every op that reads or writes a withholding needs.
struct Env<'a> {
    /// The `.withsay` directory: the log is read from it directly.
    dir: PathBuf,
    loaded: Loaded,
    signer: Signer,
    ledger: Ledger,
    vault: PathBuf,
    root: PathBuf,
    e: &'a Engine,
}

impl Env<'_> {
    fn open_vault(&self) -> Result<Vault, OpError> {
        let key = vault_key(&self.e.ctx.env, &self.loaded)?;
        Vault::open(&self.vault, key).map_err(vmap)
    }
    fn salt(&self) -> Option<[u8; 32]> {
        read_salt(&self.e.paths)
    }
}

impl Engine {
    fn uenv(&self) -> Result<Env<'_>, OpError> {
        let loaded = self.config()?;
        let (dir, signer) = self.initialised().ok_or_else(not_init)?;
        let ledger = Ledger::open(&dir).map_err(internal)?;
        let vault = self
            .paths
            .user_dir
            .join("vault")
            .join(&sha256_hex(ledger.origin().trim().as_bytes())[..16]);
        let root = self
            .paths
            .repo_root
            .clone()
            .unwrap_or_else(|| self.ctx.cwd.clone());
        Ok(Env {
            dir,
            loaded,
            signer,
            ledger,
            vault,
            root,
            e: self,
        })
    }
}

/// Every string of a JSON value, one per line.
fn json_strings(v: &Value, out: &mut String) {
    match v {
        Value::String(s) => {
            out.push_str(s);
            out.push('\n');
        }
        Value::Array(a) => a.iter().for_each(|x| json_strings(x, out)),
        Value::Object(o) => o.values().for_each(|x| json_strings(x, out)),
        _ => {}
    }
}

fn rel_to(root: &Path, p: &str) -> String {
    Path::new(p)
        .strip_prefix(root)
        .map(|r| r.display().to_string())
        .unwrap_or_else(|_| p.to_string())
}

fn scope_ok(s: &str) -> bool {
    (1..=128).contains(&s.len())
}

fn scope_warning(meta: &Meta) -> Option<String> {
    meta.scope_h
        .is_some()
        .then(|| format!("guard scope: {SCOPE_NOTE}"))
}

/// `channels[].support` of a plan, only for the channels that declared it.
fn add_support(out: &mut Value, meta: &Meta) {
    if !meta.support.is_empty() {
        out["channels"] = json!(meta.support);
    }
}

fn plan_json(plan: &Plan, truncated: &[String]) -> Value {
    let occ: Vec<Value> = plan
        .occurrences
        .iter()
        .filter(|o| !matches!(o.channel.kind, ChannelKind::Transcript | ChannelKind::History))
        .map(|o| {
            let a = plan.actions.iter().find(|a| a.occurrence == o.n);
            let mut v = json!({
                "n": o.n, "channel": channel_label(&o.channel), "locator": o.locator, "range": o.range,
                "found_by": o.found_by.to_string(),
                "act": a.map_or("none", |a| act_word(a.act)),
                "actor": a.map_or("daemon", |a| actor_word(a.actor)),
            });
            if truncated.contains(&channel_label(&o.channel)) {
                v["truncated"] = json!(true);
            }
            v
        })
        .collect();
    json!({
        "draft": plan.draft, "plan_sha256": plan.plan_sha256, "binds_digest": true, "occurrences": occ,
        "not_reached": not_reached_json(plan),
        "sessions": plan.sessions, "recovery": recovery_word(plan.recovery),
        "never": never(), "status": "planned",
    })
}

/// Words so common that a marker made of them finds copies of nothing in particular.
const STOPWORDS: &[&str] = &[
    "a", "about", "after", "all", "an", "and", "are", "as", "at", "be", "been", "but", "by", "can",
    "for", "from", "had", "has", "have", "he", "her", "his", "i", "if", "in", "into", "is", "it",
    "its", "me", "my", "no", "not", "of", "on", "or", "our", "she", "so", "that", "the", "their",
    "them", "then", "there", "they", "this", "to", "up", "was", "we", "were", "what", "when",
    "which", "who", "will", "with", "you", "your",
];

/// A plan that found many copies, or a marker of common words: said before anything is applied.
fn plan_warnings(plan: &Plan, folded: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    let files: BTreeSet<&str> = plan
        .occurrences
        .iter()
        .map(|o| o.locator.as_str())
        .collect();
    if plan.occurrences.len() > MANY_OCCURRENCES {
        out.push(format!(
            "{} in {}: a short or common marker finds many copies; check the markers before you apply",
            withsay_core::plural(plan.occurrences.len(), "occurrence"),
            withsay_core::plural(files.len(), "place"),
        ));
    }
    for (i, f) in folded.iter().enumerate() {
        let words: Vec<&str> = f.split(' ').filter(|w| !w.is_empty()).collect();
        let common = words.iter().filter(|w| STOPWORDS.contains(w)).count();
        if !words.is_empty() && common * 10 >= words.len() * 6 {
            out.push(format!(
                "marker {i} is mostly common words ({common} of {}): it may match text that is not the subject",
                words.len()
            ));
        }
    }
    out
}

fn not_reached_json(plan: &Plan) -> Vec<Value> {
    plan.not_reached
        .iter()
        .map(|(c, r)| json!({"channel": channel_label(c), "reason": r}))
        .collect()
}

/// The whole plan's hash, taken the way `withsay_unlearn::plan` takes it.
fn reseal(plan: &mut Plan) {
    plan.plan_sha256 = String::new();
    plan.plan_sha256 = sha256_hex(&serde_json::to_vec(&*plan).unwrap_or_default());
}

/// The digest of the plan as it stands: what an approver saw, taken again from the draft's content.
fn digest_of(plan: &Plan) -> String {
    let mut p = plan.clone();
    reseal(&mut p);
    p.plan_sha256
}

fn short(sha: &str) -> &str {
    &sha[..sha.len().min(12)]
}

fn transcripts(e: &Engine, root: &Path, markers: &[String]) -> Vec<String> {
    let slug: String = root
        .to_string_lossy()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let dir = e.paths.claude_dir.join("projects").join(slug);
    let Ok(rd) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for ent in rd.flatten() {
        let p = ent.path();
        if p.extension().and_then(|x| x.to_str()) != Some("jsonl") {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&p) else {
            continue;
        };
        if text.len() > MAX_TEXT {
            continue;
        }
        let target = withsay_trace::Target {
            kind: ArtifactKind::Transcript,
            locator: p.display().to_string(),
            format: withsay_trace::Format::Jsonl,
            text,
            first_seen: String::new(),
        };
        let hit = markers
            .iter()
            .any(|m| !withsay_trace::trace("t", m, std::slice::from_ref(&target)).is_empty());
        if hit && let Some(stem) = p.file_stem().and_then(|s| s.to_str()) {
            out.push(stem.to_string());
        }
    }
    out.sort();
    out
}

fn git_tracked(root: &Path, rel: &str) -> bool {
    std::process::Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["ls-files", "--error-unmatch", "--", rel])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// Adds the channels of `new` (planned alone) to `old`: numbers continue, a place already planned is not planned twice.
fn merge_plans(mut old: Plan, new: Plan) -> Plan {
    let mut map = BTreeMap::new();
    for mut o in new.occurrences {
        let dup = old
            .occurrences
            .iter()
            .any(|x| x.channel == o.channel && x.locator == o.locator && x.range == o.range);
        if dup {
            continue;
        }
        map.insert(o.n, old.occurrences.len() as u32);
        o.n = old.occurrences.len() as u32;
        old.occurrences.push(o);
    }
    for mut a in new.actions {
        let Some(&occ) = map.get(&a.occurrence) else {
            continue;
        };
        a.occurrence = occ;
        a.n = old.actions.len() as u32;
        old.actions.push(a);
    }
    for r in new.not_reached {
        if !old.not_reached.iter().any(|(c, _)| *c == r.0) {
            old.not_reached.push(r);
        }
    }
    for s in new.sessions {
        if !old.sessions.contains(&s) {
            old.sessions.push(s);
        }
    }
    old
}

// ------------------------------------------------------------------------------------------------ unlearn_plan

impl Engine {
    pub(crate) fn unlearn_plan(&self, p: &Value) -> Result<Value, OpError> {
        let p: PlanP = params(p)?;
        let _g = lock();
        let env = self.uenv()?;
        let privacy = env.loaded.config.privacy.clone();
        let subject = p.subject;
        if !chars_between(&subject.id, 1, 64)
            || !chars_between(&subject.scope, 1, 128)
            || !plain_name(&subject.id)
            || !plain_name(&subject.scope)
            || subject
                .purpose
                .as_deref()
                .is_some_and(|x| !chars_between(x, 1, 128) || !plain_name(x))
        {
            return Err(bad(
                "params.subject: id is 1 to 64 characters, scope and purpose 1 to 128, none with control characters",
            ));
        }
        if p.channels.len() > MAX_CHANNELS {
            return Err(bad(format!(
                "params.channels: more than {MAX_CHANNELS} channels"
            )));
        }
        if subject.guard_scope.as_deref().is_some_and(|s| !scope_ok(s)) {
            return Err(bad("params.subject.guard_scope: 1 to 128 bytes"));
        }
        wu::validate(&subject).map_err(|m| bad(format!("params.subject: {m}")))?;
        // A subject with its text and the text's own hash is a document (R1's join key stays plain).
        let document = match (&subject.text, &subject.sha256) {
            (Some(t), Some(h)) => {
                if h.strip_prefix("sha256:").unwrap_or(h) != sha256_hex(t.as_bytes()) {
                    return Err(bad("params.subject.sha256: does not match the text"));
                }
                true
            }
            _ => false,
        };
        let mut vault = env.open_vault()?;
        let draft_in = match &p.extend {
            Some(d) if !valid_draft_id(d) => return Err(bad("params.extend: expected P-<8 hex>")),
            Some(d) => {
                if let Some(w) = env
                    .ledger
                    .index()
                    .withholding_of_draft(d)
                    .map_err(internal)?
                    .filter(|w| w.active)
                {
                    return Err(op_err("invalid_state", already_applied(d, &w.id)));
                }
                let (plan, _) = vault.draft(d).map_err(vmap)?;
                let meta = load_meta(&env.vault, d)
                    .ok_or_else(|| op_err("invalid_state", format!("draft {d} is damaged")))?;
                Some((plan, meta))
            }
            None => None,
        };
        // U12: recovery is chosen here, before anything is written.
        let key = vault_key(&self.ctx.env, &env.loaded)?;
        let keep = match (&draft_in, p.recovery.as_deref()) {
            (Some((d, _)), _) => d.recovery != RecoveryMode::None,
            (None, Some("none")) => false,
            (None, Some("vault")) => true,
            (None, Some(o)) => {
                return Err(bad(format!(
                    "params.recovery: expected vault or none, got {o:?}"
                )));
            }
            (None, None) if privacy.store_excerpts => true,
            (None, None) => {
                return Err(bad(
                    "params.recovery: privacy.store_excerpts is false, so recovery must be chosen: vault or none",
                ));
            }
        };
        let recovery = match (keep, key.is_some()) {
            (false, _) => RecoveryMode::None,
            (true, true) => RecoveryMode::VaultEncrypted,
            (true, false) => RecoveryMode::Vault,
        };
        let salt = match env.salt() {
            Some(s) => s,
            None if !env
                .ledger
                .index()
                .withholdings()
                .map_err(internal)?
                .is_empty() =>
            {
                return Err(salt_missing());
            }
            None => wu::load_or_create_salt(&self.paths.key_dir).map_err(vmap)?,
        };

        let printable = |s: &str, max: usize| (1..=max).contains(&s.len()) && plain_name(s);
        if p.channels.iter().any(|c| {
            c.support.len() > 16
                || c.support
                    .iter()
                    .any(|(k, v)| !printable(k, 64) || !printable(v, 128))
        }) {
            return Err(bad(
                "params.channels[].support: at most 16 entries, each name 1 to 64 and value 1 to 128 bytes, none with \
                 control characters",
            ));
        }

        // Stores: scanned and dropped (a draft never holds an item's text).
        let mut support: Vec<ChannelSupport> = Vec::new();
        let mut stores: Vec<(Channel, Vec<StoreItem>, bool)> = Vec::new();
        let mut delete: Vec<Channel> = Vec::new();
        let mut hints: Vec<(Channel, String)> = Vec::new();
        let mut truncated: Vec<String> = Vec::new();
        let mut no_vector: Vec<Channel> = Vec::new();
        for c in p.channels {
            if c.kind != ChannelKind::Store {
                return Err(bad(
                    "params.channels[].kind: only store channels are given to a plan",
                ));
            }
            if !chars_between(&c.name, 1, 100) || !plain_name(&c.name) {
                return Err(bad("params.channels[].name: 1 to 100 characters"));
            }
            if c.items.len() > MAX_ITEMS
                || c.items.iter().map(|i| i.text.len()).sum::<usize>() > MAX_TEXT
            {
                return Err(bad(
                    "params.channels[]: at most 2,000 items and 4 MiB of text (page with extend)",
                ));
            }
            let ch = Channel {
                kind: c.kind,
                name: c.name,
            };
            if !c.support.is_empty() {
                support.push(ChannelSupport {
                    kind: ch.kind,
                    name: ch.name.clone(),
                    support: c.support,
                });
            }
            match c.mode.as_deref() {
                None | Some("placeholder") => {}
                Some("delete") if c.can.iter().any(|x| x == "delete") => delete.push(ch.clone()),
                Some("delete") => {
                    return Err(bad(
                        "params.channels[].mode: delete is not in `can` for this channel",
                    ));
                }
                Some(m) => {
                    return Err(bad(format!(
                        "params.channels[].mode: expected placeholder or delete, got {m:?}"
                    )));
                }
            }
            if !c.complete {
                truncated.push(channel_label(&ch));
            }
            if matches!(c.vector_column, Some(Value::Null | Value::Bool(false))) {
                no_vector.push(ch.clone());
            }
            for h in c.not_reached {
                hints.push(match h {
                    Hint::Reason(r) => (
                        Channel {
                            kind: ChannelKind::History,
                            name: format!("{}:history", ch.name),
                        },
                        r,
                    ),
                    Hint::Named { channel, reason } => (
                        parse_channel(&channel).unwrap_or(Channel {
                            kind: ChannelKind::History,
                            name: channel,
                        }),
                        reason,
                    ),
                });
            }
            stores.push((ch, c.items, c.complete));
        }

        // Files: trace each marker over the configured targets and `paths`.
        for pat in &p.paths {
            let pat = Path::new(pat);
            if pat.is_absolute()
                || pat
                    .components()
                    .any(|c| c == std::path::Component::ParentDir)
            {
                return Err(bad(
                    "params.paths: a pattern inside the repository: not absolute, no `..`",
                ));
            }
        }
        let mut config = env.loaded.config.clone();
        config.trace.paths.extend(p.paths.iter().cloned());
        let folded: Vec<String> = subject.markers.iter().map(|m| revoke::fold(m)).collect();
        // Channels found and not acted on (U25), and what was asked for and not found.
        let mut extra: Vec<(Channel, String)> = Vec::new();
        let found = withsay_trace::file_targets_report(&self.paths, &self.ctx.cwd, &config, None);
        let targets = found.targets;
        for pat in found.unmatched.iter().filter(|u| p.paths.contains(u)) {
            extra.push((
                Channel {
                    kind: ChannelKind::File,
                    name: pat.clone(),
                },
                "no file matched this --paths pattern".into(),
            ));
        }
        for u in &found.unread {
            let name = rel_to(&env.root, &u.path.display().to_string());
            let channel = Channel {
                kind: ChannelKind::File,
                name: clip_chars(&name, 100),
            };
            match &u.link_to {
                // A link is read here only to say whether the copy behind it holds a marker.
                Some(to) => {
                    let holds = std::fs::read_to_string(to).is_ok_and(|t| {
                        t.len() <= MAX_TEXT && !wu::marker_spans(&t, &folded).is_empty()
                    });
                    if holds {
                        let at = to.display().to_string();
                        let at = if wu::marker_spans(&at, &folded).is_empty() {
                            at
                        } else {
                            format!("sha256:{}", &sha256_hex(at.as_bytes())[..16])
                        };
                        extra.push((
                            channel,
                            format!(
                                "a symbolic link to {at}: the copy behind it is never written through or over"
                            ),
                        ));
                    }
                }
                None => extra.push((channel, format!("{}; it may hold the subject", u.why))),
            }
        }
        let sha_of: BTreeMap<String, String> = targets
            .iter()
            .map(|t| (t.locator.clone(), sha256_hex(t.text.as_bytes())))
            .collect();
        let mut files: Vec<withsay_core::Occurrence> = Vec::new();
        let mut seen_spans: BTreeSet<(String, Option<u64>, Option<u64>)> = BTreeSet::new();
        for (i, m) in subject.markers.iter().enumerate() {
            for mut o in withsay_trace::trace(&format!("marker:{i}"), m, &targets) {
                // The span stops at the marker's word boundary, not at the end of the token it sits in.
                if let (Stage::Exact, Some(s), Some(e)) = (o.stage, o.byte_start, o.byte_end)
                    && let Some(t) = targets.iter().find(|t| t.locator == o.locator)
                {
                    [o.byte_start, o.byte_end] = wu::tighten(&t.text, [s, e], m).map(Some);
                }
                if !seen_spans.insert((o.locator.clone(), o.byte_start, o.byte_end)) {
                    continue;
                }
                // Only CLAUDE.md and AGENTS.md are instructions; a file a pattern names is a file.
                let base = Path::new(&o.locator)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("");
                if o.artifact_kind == ArtifactKind::Instructions
                    && !matches!(base, "CLAUDE.md" | "AGENTS.md")
                {
                    o.artifact_kind = ArtifactKind::Memory;
                }
                let hash = sha_of.get(&o.locator).cloned().unwrap_or_default();
                o.claim_id = format!("{}@sha256:{hash}", o.claim_id);
                files.push(o);
            }
        }
        // Declared derivatives are acted on whole (U24).
        for d in &subject.derived {
            let rel = Path::new(d);
            if rel.is_absolute()
                || rel
                    .components()
                    .any(|c| c == std::path::Component::ParentDir)
            {
                return Err(bad(
                    "params.subject.derived: a path inside the repository, no `..`",
                ));
            }
            let full = env.root.join(rel);
            let channel = Channel {
                kind: ChannelKind::File,
                name: clip_chars(d, 100),
            };
            let Ok(meta) = std::fs::symlink_metadata(&full) else {
                extra.push((channel, "declared derivative not found".into()));
                continue;
            };
            if meta.file_type().is_symlink() {
                extra.push((
                    channel,
                    "declared derivative is a symbolic link: it is never written through or over"
                        .into(),
                ));
                continue;
            }
            let Ok(bytes) = std::fs::read(&full) else {
                extra.push((
                    channel,
                    if meta.is_dir() {
                        "declared derivative is a directory, not a file".into()
                    } else {
                        "declared derivative could not be read".into()
                    },
                ));
                continue;
            };
            files.retain(|f| rel_to(&env.root, &f.locator) != *d);
            files.push(withsay_core::Occurrence {
                id: None,
                claim_id: format!("declared@sha256:{}", sha256_hex(&bytes)),
                artifact_kind: ArtifactKind::Memory,
                locator: full.display().to_string(),
                byte_start: None,
                byte_end: None,
                similarity: 1.0,
                stage: Stage::Exact,
                first_seen: now_rfc3339(),
                derived_from: None,
            });
        }
        // Every copy the guard and verify match, found by the guard's own fold and word windows. A copy trace gave no
        // span for is acted on only with `--scope-file whole`, and listed as not reached otherwise.
        for t in &targets {
            if t.kind == ArtifactKind::Transcript || t.text.len() > MAX_TEXT {
                continue;
            }
            let spans = wu::marker_spans(&t.text, &folded);
            if spans.is_empty() {
                continue;
            }
            let mut traced: Vec<[u64; 2]> = files
                .iter()
                .filter(|f| f.locator == t.locator && f.stage == Stage::Exact)
                .filter_map(|f| f.byte_start.zip(f.byte_end).map(|(s, e)| [s, e]))
                .collect();
            traced.sort();
            let whole_traced = files.iter().any(|f| {
                f.locator == t.locator && f.stage == Stage::Exact && f.byte_start.is_none()
            });
            // A running maximum of the ends makes the overlap test one binary search.
            let mut reach: Vec<u64> = Vec::with_capacity(traced.len());
            for r in &traced {
                reach.push(r[1].max(reach.last().copied().unwrap_or(0)));
            }
            let covered = |[s, e]: [u64; 2]| {
                whole_traced || {
                    let k = traced.partition_point(|r| r[0] < e);
                    k > 0 && reach[k - 1] > s
                }
            };
            let missed: Vec<&(u32, [u64; 2])> =
                spans.iter().filter(|(_, r)| !covered(*r)).collect();
            if missed.is_empty() {
                continue;
            }
            if p.scope_file == ScopeFile::Whole && files.iter().all(|f| f.locator != t.locator) {
                let base = Path::new(&t.locator)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("");
                let kind = match t.kind {
                    ArtifactKind::Instructions if !matches!(base, "CLAUDE.md" | "AGENTS.md") => {
                        ArtifactKind::Memory
                    }
                    k => k,
                };
                files.push(withsay_core::Occurrence {
                    id: None,
                    claim_id: format!(
                        "marker:{}@sha256:{}",
                        missed[0].0,
                        sha256_hex(t.text.as_bytes())
                    ),
                    artifact_kind: kind,
                    locator: t.locator.clone(),
                    byte_start: None,
                    byte_end: None,
                    similarity: 1.0,
                    stage: Stage::Exact,
                    first_seen: now_rfc3339(),
                    derived_from: None,
                });
            } else if p.scope_file != ScopeFile::Whole {
                extra.push((
                    Channel {
                        kind: ChannelKind::File,
                        name: clip_chars(&rel_to(&env.root, &t.locator), 100),
                    },
                    format!(
                        "{} here: matches by fold, no span; use --scope-file whole",
                        withsay_core::plural(missed.len(), "copy").replace("copys", "copies")
                    ),
                ));
            }
        }
        for f in &mut files {
            f.locator = rel_to(&env.root, &f.locator);
        }
        // Transcripts are found and never edited (U25): the plan lists them and their sessions (U15).
        for stem in transcripts(self, &env.root, &subject.markers) {
            files.push(withsay_core::Occurrence {
                id: None,
                claim_id: "marker:0".into(),
                artifact_kind: ArtifactKind::Transcript,
                locator: format!("claude-code/{stem}"),
                byte_start: None,
                byte_end: None,
                similarity: 1.0,
                stage: Stage::Exact,
                first_seen: now_rfc3339(),
                derived_from: None,
            });
        }

        let held_excerpts = env
            .ledger
            .index()
            .claim_excerpts()
            .map_err(internal)?
            .into_iter()
            .filter(|(_, e)| {
                let f = revoke::fold(e);
                folded.iter().any(|m| f.contains(m.as_str()))
            })
            .count();
        if held_excerpts > 0 {
            extra.push((
                Channel {
                    kind: ChannelKind::Ledger,
                    name: "receipts".into(),
                },
                format!(
                    "{held_excerpts} stored excerpts hold a marker; the ledger is never edited (export --redact drops excerpts)"
                ),
            ));
        }
        if env.root.join(".git").exists() {
            let mut seen = BTreeSet::new();
            for f in &files {
                if f.artifact_kind != ArtifactKind::Transcript
                    && seen.insert(f.locator.clone())
                    && git_tracked(&env.root, &f.locator)
                {
                    extra.push((
                        Channel {
                            kind: ChannelKind::History,
                            name: format!("git:{}", f.locator),
                        },
                        "git history keeps the earlier text of an edited file".into(),
                    ));
                }
            }
        }
        // The daemon's own `--otel-file` is a log channel: found when it quotes a marker, never edited.
        if let Some(p) = self.otel.as_ref().and_then(|o| o.file_path()) {
            let abs = if p.is_absolute() {
                p.to_path_buf()
            } else {
                self.ctx.cwd.join(p)
            };
            if let Ok(t) = std::fs::read_to_string(&abs)
                && t.len() <= MAX_TEXT
                && {
                    let f = revoke::fold(&t);
                    folded.iter().any(|m| f.contains(m.as_str()))
                }
            {
                extra.push((
                    Channel {
                        kind: ChannelKind::Log,
                        name: rel_to(&env.root, &abs.display().to_string()),
                    },
                    "logs and traces written before the withholding are not edited".into(),
                ));
            }
        }
        // `withsay mcp` keeps each session's tool arguments and results in `.withsay/mcp/<session>.jsonl`: an
        // append-only log inside the repository that quotes the subject. Found, listed, never edited.
        if let Some(dir) = withsay_dir(&self.paths).map(|d| d.join("mcp"))
            && let Ok(rd) = std::fs::read_dir(&dir)
        {
            let mut found: Vec<PathBuf> = rd
                .filter_map(|e| e.ok().map(|e| e.path()))
                .filter(|p| p.extension().is_some_and(|x| x == "jsonl"))
                .collect();
            found.sort();
            for path in found {
                let Ok(t) = std::fs::read_to_string(&path) else {
                    continue;
                };
                if t.len() > MAX_TEXT {
                    continue;
                }
                // The strings of every JSON line, so an escape in the file cannot split a marker.
                let mut strings = String::new();
                for line in t.lines() {
                    match serde_json::from_str::<Value>(line) {
                        Ok(v) => json_strings(&v, &mut strings),
                        Err(_) => strings.push_str(line),
                    }
                    strings.push('\n');
                }
                let f = revoke::fold(&strings);
                if folded.iter().any(|m| f.contains(m.as_str())) {
                    extra.push((
                        Channel {
                            kind: ChannelKind::Log,
                            name: rel_to(&env.root, &path.display().to_string()),
                        },
                        "an MCP session history is an append-only log of tool arguments and results; it is not edited"
                            .into(),
                    ));
                }
            }
        }
        extra.extend(hints);
        for c in &no_vector {
            let hit = stores.iter().any(|(s, items, _)| {
                s == c
                    && items.iter().any(|i| {
                        let t = revoke::fold(&i.text);
                        folded.iter().any(|m| t.contains(m.as_str()))
                    })
            });
            if hit {
                extra.push((
                    Channel {
                        kind: ChannelKind::Vector,
                        name: c.name.clone(),
                    },
                    "the embedding of a withheld item stays: the vector column was not named"
                        .into(),
                ));
            }
        }
        for t in &truncated {
            if let Some(c) = parse_channel(t) {
                extra.push((
                    c,
                    "truncated: the scan stopped at a limit and items past it were not read".into(),
                ));
            }
        }

        let opts = PlanOpts {
            also: p.also,
            scope_file: p.scope_file,
            recovery,
            draft: p.extend.clone(),
            delete: delete.clone(),
        };
        let mut plan = wu::plan(&subject, &files, &stores, &extra, &opts, &salt);
        if p.extend.is_none() {
            // Two subjects with the same text but another label, scope or purpose are two drafts.
            let mut who = format!(
                "{}\n{}\n{}\n{}",
                plan.draft,
                subject.id,
                subject.scope,
                subject.purpose.as_deref().unwrap_or("")
            );
            // Only when set, so that the id of a root-wide draft does not move.
            if let Some(s) = &subject.guard_scope {
                who = format!("{who}\n{s}");
            }
            plan.draft = format!("P-{}", &sha256_hex(who.as_bytes())[..8]);
            reseal(&mut plan);
        }
        let mut truncated_all = truncated;
        let mut meta = Meta {
            label: subject.id.clone(),
            scope: subject.scope.clone(),
            purpose: subject.purpose.clone(),
            tags: subject.tags.iter().map(|t| wu::hs(&salt, t)).collect(),
            bytes: subject.text.as_deref().map_or(0, str::len),
            salt_check: Some(wu::guard::salt_check(&salt)),
            scope_h: subject.guard_scope.as_deref().map(|s| wu::hs(&salt, s)),
            ..Meta::default()
        };
        (meta.kind, meta.subject_sha) = match (&subject.text, &subject.sha256) {
            (Some(t), _) if document => ("document".into(), sha256_hex(t.as_bytes())),
            (Some(_), _) | (None, _) => ("passage".into(), plan.subject_hs.clone()),
        };
        if subject.text.is_none() {
            meta.kind = "hash".into();
        }
        meta.delete = delete;
        if let Some((old, old_meta)) = draft_in {
            if old.markers != plan.markers
                || old.subject_hs != plan.subject_hs
                || old_meta.scope_h != meta.scope_h
            {
                return Err(bad("params.subject: is not the subject of the draft"));
            }
            plan = merge_plans(old, plan);
            reseal(&mut plan);
            truncated_all.extend(old_meta.truncated.clone());
            meta.delete.extend(old_meta.delete.clone());
            meta.label = old_meta.label;
            let new = std::mem::replace(&mut support, old_meta.support);
            for c in new {
                match support
                    .iter_mut()
                    .find(|o| o.kind == c.kind && o.name == c.name)
                {
                    Some(o) => *o = c,
                    None => support.push(c),
                }
            }
        }
        meta.support = support;
        meta.truncated = truncated_all.clone();
        let _ = p.context;
        private_dir(&env.vault.join("drafts"))?;
        vault
            .put_draft(&plan, (recovery != RecoveryMode::None).then_some(&subject))
            .map_err(vmap)?;
        save_meta(&env.vault, &plan.draft, &meta)?;
        let mut out = plan_json(&plan, &truncated_all);
        let mut warnings = plan_warnings(&plan, &folded);
        warnings.extend(scope_warning(&meta));
        out["warnings"] = json!(warnings);
        add_support(&mut out, &meta);
        Ok(out)
    }
}

// ------------------------------------------------------------------------------------------------ receipts of an op

fn occ_of<'a>(plan: &'a Plan, a: &Action) -> &'a wu::Occurrence {
    &plan.occurrences[a.occurrence as usize]
}

/// The actions of a plan by channel, in order of first appearance.
fn by_channel<'a>(plan: &'a Plan, actions: &'a [Action]) -> Vec<(Channel, Vec<&'a Action>)> {
    let mut out: Vec<(Channel, Vec<&Action>)> = Vec::new();
    for a in actions {
        let c = &occ_of(plan, a).channel;
        match out.iter_mut().find(|(x, _)| x == c) {
            Some((_, v)) => v.push(a),
            None => out.push((c.clone(), vec![a])),
        }
    }
    out
}

/// A whole file's hash before the first write and after the last one, from the journal.
fn file_span(lines: &[Line], acts: &[&Action]) -> (Option<String>, Option<String>) {
    let ns: BTreeSet<u32> = acts.iter().map(|a| a.n).collect();
    let pre = lines
        .iter()
        .find(|l| ns.contains(&l.n) && l.step == Step::Intent)
        .and_then(|l| l.pre.clone());
    let post = lines
        .iter()
        .rev()
        .find(|l| ns.contains(&l.n) && l.step == Step::Done)
        .and_then(|l| l.post.clone());
    (pre, post)
}

fn first_action(acts: &[&Action]) -> Option<(u32, &'static str, &'static str)> {
    acts.first()
        .map(|a| (a.n, act_word(a.act), actor_word(a.actor)))
}

fn names(who: &Who, privacy: &Privacy, plan: &Plan) -> Vec<String> {
    plan.unreached_channels()
        .into_iter()
        .take(32)
        .map(|(c, _)| format!("{}:{}", c.kind.as_str(), who.name(privacy, &c.name)))
        .collect()
}

fn declaration(who: &Who, plan: &Plan, meta: &Meta, privacy: &Privacy, salt: &[u8; 32]) -> Rcpt {
    let counts = Counts {
        scope: meta.scope.clone(),
        planned: plan.actions.len() as u32,
        channels: by_channel(plan, &plan.actions).len() as u32,
        unreached: plan.unreached_channels().len() as u32,
        ..Counts::default()
    };
    let mut o = base_observed(Rule::Declared);
    set(&mut o, "occurrences", json!(plan.occurrences.len()));
    set(&mut o, "found_by", found_by_counts(plan.occurrences.iter()));
    set(&mut o, "not_reached", json!(names(who, privacy, plan)));
    set(&mut o, "salt_check", json!(wu::guard::salt_check(salt)));
    Rcpt {
        rule: Rule::Declared,
        channel: None,
        session: None,
        action: None,
        observed: o,
        reason: wu::reason(
            Rule::Declared,
            &Channel {
                kind: ChannelKind::Ledger,
                name: "*".into(),
            },
            &counts,
            None,
        ),
        markers: Some(plan.markers.clone()),
    }
}

/// The receipt of the daemon's (or a caller's skipped) actions on one channel, or none when nothing is decided yet.
fn channel_receipt(plan: &Plan, ch: &Channel, acts: &[&Action], lines: &[Line]) -> Option<Rcpt> {
    let count = |f: fn(&ActionState) -> bool| acts.iter().filter(|a| f(&a.state)).count() as u32;
    let applied = count(|s| matches!(s, ActionState::Applied));
    let skipped = count(|s| matches!(s, ActionState::Skipped(_)));
    let failed = count(|s| matches!(s, ActionState::Failed(_)));
    let pending = count(|s| matches!(s, ActionState::Intent));
    if applied + skipped + failed == 0 {
        return None;
    }
    let why = acts
        .iter()
        .find_map(|a| matches!(a.state, ActionState::Failed(_)).then(|| state_why(&a.state)))
        .flatten();
    let rule = if failed > 0 {
        Rule::Failed
    } else if skipped > 0 {
        Rule::Skipped
    } else {
        Rule::Applied
    };
    let counts = Counts {
        occurrences: acts.len() as u32,
        applied,
        skipped,
        failed,
        pending,
        ..Counts::default()
    };
    let mut o = base_observed(rule);
    for (k, v) in [
        ("occurrences", acts.len() as u32),
        ("applied", applied),
        ("skipped", skipped),
        ("failed", failed),
        ("pending", pending),
    ] {
        set(&mut o, k, json!(v));
    }
    set(
        &mut o,
        "found_by",
        found_by_counts(acts.iter().map(|a| occ_of(plan, a))),
    );
    if acts.iter().all(|a| a.actor == Actor::Daemon) {
        let (pre, post) = file_span(lines, acts);
        set(&mut o, "pre_sha256", json!(pre));
        set(&mut o, "post_sha256", json!(post));
    }
    Some(Rcpt {
        rule,
        channel: Some(ch.clone()),
        session: None,
        action: first_action(acts),
        observed: o,
        reason: wu::reason(rule, ch, &counts, why),
        markers: None,
    })
}

fn not_reached_receipt(plan: &Plan, ch: &Channel, why: &str) -> Rcpt {
    let n = plan.occurrences.iter().filter(|o| &o.channel == ch).count();
    let mut o = base_observed(Rule::NotReached);
    set(&mut o, "occurrences", json!(n));
    set(
        &mut o,
        "found_by",
        found_by_counts(plan.occurrences.iter().filter(|o| &o.channel == ch)),
    );
    Rcpt {
        rule: Rule::NotReached,
        channel: Some(ch.clone()),
        session: None,
        action: None,
        observed: o,
        reason: wu::reason(Rule::NotReached, ch, &Counts::default(), Some(why)),
        markers: None,
    }
}

fn pending_json(w: &str, plan: &Plan, actions: &[Action]) -> Vec<Value> {
    actions
        .iter()
        .filter(|a| a.actor == Actor::Caller && a.state == ActionState::Intent)
        .map(|a| {
            let o = occ_of(plan, a);
            json!({
                "n": a.n, "channel": channel_label(&o.channel), "locator": o.locator, "act": act_word(a.act),
                "pre_hs": o.pre, "placeholder": wu::placeholder(w, a.n),
            })
        })
        .collect()
}

/// Actions a caller says it applied or restored: the daemon read nothing back, so they are shown as reported.
fn caller_reported(actions: &[Action]) -> usize {
    actions
        .iter()
        .filter(|a| {
            a.actor == Actor::Caller
                && matches!(
                    a.state,
                    ActionState::Applied | ActionState::Restored | ActionState::RestoredNewId
                )
        })
        .count()
}

fn actions_json(actions: &[Action], receipts: &BTreeMap<u32, String>) -> Vec<Value> {
    actions
        .iter()
        .filter(|a| !matches!(a.state, ActionState::Planned | ActionState::Intent))
        .map(|a| action_json(a, receipts.get(&a.n)))
        .collect()
}

fn action_json(a: &Action, receipt: Option<&String>) -> Value {
    let mut v = json!({"n": a.n, "state": state_word(&a.state), "receipt": receipt,
                       "basis": if a.actor == Actor::Caller { "caller_reported" } else { "daemon" }});
    if let Some(w) = state_why(&a.state) {
        v["why"] = json!(w);
    }
    v
}

/// §21.1: a replayed apply answers with what the manifest says now, every action of the hold included.
fn replay(done: &mut Value, w: &str, m: &wu::vault::Manifest, meta: &Meta) {
    let stored: BTreeMap<u32, String> = done["actions"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|a| Some((a["n"].as_u64()? as u32, a["receipt"].as_str()?.into())))
        .collect();
    let actions: Vec<Value> = m
        .actions
        .iter()
        .map(|a| action_json(a, meta.receipts_by_n.get(&a.n).or_else(|| stored.get(&a.n))))
        .collect();
    // A released hold has nothing left to send.
    let pending = if meta.released {
        Vec::new()
    } else {
        pending_json(w, &m.plan, &m.actions)
    };
    done["status"] = json!(state_name(hold_state(&m.actions, meta)));
    done["actions"] = json!(actions);
    done["pending"] = json!(pending);
    done["caller_reported"] = json!(caller_reported(&m.actions));
    done["replayed"] = json!(true);
    add_unresolved(done, &m.actions);
}

// ------------------------------------------------------------------------------------------------ unlearn_apply

/// The same text, markers, scope, purpose, label and files make the same draft id (U27), so a second plan of an
/// applied subject is refused until the first withholding is restored or released (U1, §4).
fn already_applied(draft: &str, w: &str) -> String {
    format!(
        "draft {draft} is already applied as {w}: restore it first (withsay unlearn restore {w}) to apply this \
         plan again, or plan a different subject (change the text, the markers or --label); an apply that was \
         interrupted is finished with --resume"
    )
}

impl Engine {
    pub(crate) fn unlearn_apply(&self, p: &Value) -> Result<Value, OpError> {
        let p: ApplyP = params(p)?;
        if !valid_draft_id(&p.draft) {
            return Err(bad("params.draft: expected P-<8 hex>"));
        }
        if p.items.len() > MAX_ITEMS * MAX_CHANNELS
            || p.items.iter().map(|i| i.text.len()).sum::<usize>() > MAX_TEXT
        {
            return Err(bad("params.items: at most 16,000 items and 4 MiB of text"));
        }
        let expected = match p.expected_plan_sha256.as_deref() {
            None => None,
            Some(e) if e.len() == 64 && e.bytes().all(|b| b.is_ascii_hexdigit()) => {
                Some(e.to_ascii_lowercase())
            }
            Some(_) => {
                return Err(bad(
                    "params.expected_plan_sha256: expected 64 hex characters",
                ));
            }
        };
        if p.operation_id.as_deref().is_some_and(|o| {
            !(1..=64).contains(&o.len())
                || !o
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
        }) {
            return Err(bad(
                "params.operation_id: 1 to 64 characters of A-Z a-z 0-9 . _ -",
            ));
        }
        let approval_exp = match p.approval.as_ref() {
            None => None,
            Some(a) => {
                let text = |s: &str, n: usize| {
                    (1..=n).contains(&s.chars().count()) && !s.chars().any(char::is_control)
                };
                if !text(&a.approver, 200) {
                    return Err(bad("params.approval.approver: 1 to 200 characters"));
                }
                if a.policy_version.as_deref().is_some_and(|v| !text(v, 64)) {
                    return Err(bad("params.approval.policy_version: 1 to 64 characters"));
                }
                if a.plan_sha256
                    .as_deref()
                    .is_some_and(|s| s.len() != 64 || !s.bytes().all(|b| b.is_ascii_hexdigit()))
                {
                    return Err(bad(
                        "params.approval.plan_sha256: expected 64 hex characters",
                    ));
                }
                if a.scope.as_deref().is_some_and(|v| !text(v, 128)) {
                    return Err(bad("params.approval.scope: 1 to 128 characters"));
                }
                if a.reviewer.as_deref().is_some_and(|v| !text(v, 200)) {
                    return Err(bad("params.approval.reviewer: 1 to 200 characters"));
                }
                match a.expires_at.as_deref() {
                    None => None,
                    Some(t) => Some((
                        withsay_core::parse_rfc3339(t).ok_or_else(|| {
                            bad("params.approval.expires_at: expected an RFC 3339 time with an offset, such as 2026-12-31T00:00:00Z")
                        })?,
                        t.to_string(),
                    )),
                }
            }
        };
        let _g = lock();
        let mut env = self.uenv()?;
        // A draft that does not exist is not_found before a missing salt is reported.
        let salt_opt = env.salt();
        let mut vault = env.open_vault()?;
        let privacy = env.loaded.config.privacy.clone();
        let sha = env.loaded.config_sha256.clone();
        let approval = p.approval.as_ref().map(|a| {
            let mut v = json!({
                "approver": red(&privacy, &a.approver), "policy_version": a.policy_version,
                "expires_at": a.expires_at, "recorded_as": APPROVAL_LABEL,
            });
            // The §21.4 members only when sent, so that an older approval is recorded as before.
            for (k, x) in [
                ("plan_sha256", a.plan_sha256.clone()),
                ("scope", a.scope.as_deref().map(|s| red(&privacy, s))),
                ("reviewer", a.reviewer.as_deref().map(|s| red(&privacy, s))),
            ] {
                if let Some(x) = x {
                    v[k] = json!(x);
                }
            }
            if let Some(c) = a.action_class {
                v["action_class"] = json!(c);
            }
            v
        });
        // A retry of an apply that completed: the same operation id, draft and digest returns the stored result.
        if let (Some(op), false) = (&p.operation_id, p.resume) {
            for r in env.ledger.index().withholdings().map_err(internal)? {
                let Ok(m) = vault.manifest(&r.id) else {
                    continue;
                };
                if m.operation_id.as_deref() != Some(op) {
                    continue;
                }
                let bound =
                    (m.mode.as_deref() == Some("bound")).then(|| m.plan.plan_sha256.clone());
                if m.draft != p.draft || bound != expected {
                    return Err(op_err(
                        "invalid_state",
                        format!(
                            "operation_id {op} was used for {} with another draft or digest; \
                             an operation id names one apply, so use a new id to apply a different plan",
                            r.id
                        ),
                    ));
                }
                if let Some(meta) = load_meta(&env.vault, &r.id)
                    && let Some(mut done) = meta.apply_result.clone()
                {
                    replay(&mut done, &r.id, &m, &meta);
                    return Ok(done);
                }
                break;
            }
        }
        let existing = env
            .ledger
            .index()
            .withholding_of_draft(&p.draft)
            .map_err(internal)?;
        match (&existing, p.resume) {
            (Some(w), false) if w.active => {
                return Err(op_err("invalid_state", already_applied(&p.draft, &w.id)));
            }
            (None, true) => {
                return Err(op_err(
                    "not_found",
                    format!("no withholding was started from {}", p.draft),
                ));
            }
            _ => {}
        }
        // A draft whose withholding was restored or released is spent no longer: applying it again declares a new one.
        let existing = existing.filter(|_| p.resume);
        let started = now_rfc3339();
        let fresh = existing.is_none();
        // The draft, or (a crash after the declaration) the withholding it became.
        let (plan, mut meta, w, pending_items) = match &existing {
            None => {
                let (plan, _) = vault.draft(&p.draft).map_err(vmap)?;
                let meta = load_meta(&env.vault, &p.draft).ok_or_else(|| {
                    op_err("invalid_state", format!("draft {} is damaged", p.draft))
                })?;
                (plan, meta, String::new(), Some(&p.items))
            }
            Some(r) => {
                let w = r.id.clone();
                let plan = match vault.manifest(&w) {
                    Ok(m) => m.plan,
                    Err(_) => vault.draft(&p.draft).map_err(vmap)?.0,
                };
                let meta = load_meta(&env.vault, &w)
                    .or_else(|| load_meta(&env.vault, &p.draft))
                    .ok_or_else(|| op_err("invalid_state", format!("{w} is damaged")))?;
                (plan, meta, w, None)
            }
        };
        // The plan that is applied is the plan that was approved: checked before the first signature or write.
        if fresh {
            // A caller-declared approval that has run out is not applied: checked before anything is signed or written.
            if let Some((exp, at)) = &approval_exp
                && *exp <= withsay_core::parse_rfc3339(&now_rfc3339()).unwrap_or(0)
            {
                return Err(op_err(
                    "invalid_state",
                    format!(
                        "the approval declared by the caller expired at {at}; nothing was applied"
                    ),
                ));
            }
            meta.approval.clone_from(&approval);
            let now = digest_of(&plan);
            match &expected {
                Some(e) if *e != now => {
                    return Err(op_err(
                        "invalid_state",
                        format!(
                            "the plan changed since it was approved: expected {}…, the draft is now {}…",
                            short(e),
                            short(&now)
                        ),
                    ));
                }
                None if env.loaded.config.require_plan_digest() => {
                    return Err(op_err(
                        "invalid_state",
                        "policy.unlearn.require_plan_digest is on (set directly or by profile = \"strict\"): \
                         apply with the plan digest (expected_plan_sha256, or --expect-plan)",
                    ));
                }
                _ => {}
            }
            let cfg = &env.loaded.config.unlearn;
            if let Some(why) = unbound(p.approval.as_ref(), cfg, &plan, &now, &meta.scope) {
                return Err(op_err(
                    "invalid_state",
                    format!("{why}; preview the plan again"),
                ));
            }
        }
        let salt = salt_opt.ok_or_else(salt_missing)?;
        // A withholding the guard could not match is refused before anything is signed or changed.
        if fresh {
            if meta
                .salt_check
                .as_deref()
                .is_some_and(|c| c != wu::guard::salt_check(&salt))
            {
                return Err(op_err(
                    "invalid_state",
                    "the salt file is not the one this plan was made with, so the guard would not match its markers: plan again",
                ));
            }
            let held = env.ledger.index().active_markers().map_err(internal)?.len();
            if held + plan.markers.len() > wu::guard::MAX_ACTIVE {
                return Err(op_err(
                    "invalid_state",
                    format!(
                        "the guard matches at most {} markers across active withholdings and {held} are active: \
                         this withholding's {} would not be guarded; restore or release another first",
                        wu::guard::MAX_ACTIVE,
                        plan.markers.len()
                    ),
                ));
            }
        }
        let mut meta_now = meta.clone();
        // Caller occurrences: what the client read now must still be what the plan saw (§5).
        let mut intent: BTreeMap<u32, &ApplyItem> = BTreeMap::new();
        let mut skipped: BTreeMap<u32, &'static str> = BTreeMap::new();
        if let Some(items) = pending_items {
            for a in plan.actions.iter().filter(|a| a.actor == Actor::Caller) {
                let o = occ_of(&plan, a);
                let found = items.iter().find(|i| {
                    i.channel == channel_label(&o.channel)
                        && i.id == o.locator
                        && wu::hs(&salt, &i.text) == o.pre
                });
                match found {
                    Some(i) => {
                        intent.insert(a.n, i);
                    }
                    None => {
                        skipped.insert(a.n, "changed since the plan");
                    }
                }
            }
        }

        let wr = env
            .ledger
            .writer(&env.signer, WRITER_WAIT)
            .map_err(internal)?;
        let w = if fresh {
            w_id(wr.index().next_index().map_err(internal)?)
        } else {
            w
        };
        let who = Who::of(&w, &plan, &meta, Some(salt));
        if fresh {
            // Under the ledger lock: another apply of this draft may have declared it since the check above. The
            // draft is taken before the declaration, so a second apply finds no draft and declares nothing.
            if let Some(won) = wr
                .index()
                .withholding_of_draft(&p.draft)
                .map_err(internal)?
                .filter(|w| w.active)
            {
                return Err(op_err("invalid_state", already_applied(&p.draft, &won.id)));
            }
            // An id the ledger never declared holds only what a crash left behind.
            if wr.index().withholding(&w).map_err(internal)?.is_none() {
                let _ = std::fs::remove_dir_all(env.vault.join(&w));
            }
            vault.take_draft(&p.draft, &w).map_err(vmap)?;
        }
        let mut tx = Tx {
            wr,
            who,
            privacy: privacy.clone(),
            started,
            done: Vec::new(),
            prior: Vec::new(),
        };
        if fresh {
            // Caller actions take their first state, and their originals are kept, before the declaration is
            // signed: a declaration in the ledger always has the intent behind it, so a resume can offer the items.
            meta_now.declared_at = now_rfc3339();
            let mut m = vault.manifest(&w).map_err(vmap)?;
            m.mode = Some(if expected.is_some() { "bound" } else { "local" }.into());
            m.operation_id.clone_from(&p.operation_id);
            for a in m.actions.iter_mut().filter(|a| a.actor == Actor::Caller) {
                if let Some(i) = intent.get(&a.n) {
                    let kept = plan.recovery == RecoveryMode::None
                        || vault
                            .put_original(
                                &w,
                                a.n,
                                &Original::Item {
                                    text: i.text.clone(),
                                    metadata: if i.metadata.is_null() {
                                        json!({})
                                    } else {
                                        i.metadata.clone()
                                    },
                                    vector: i.vector.clone(),
                                },
                            )
                            .is_ok();
                    a.state = if kept {
                        ActionState::Intent
                    } else {
                        ActionState::Failed("the vault could not be written".into())
                    };
                } else if let Some(why) = skipped.get(&a.n) {
                    a.state = ActionState::Skipped((*why).into());
                }
            }
            vault.write_manifest(&m).map_err(vmap)?;
            save_meta(&env.vault, &w, &meta_now)?;
            let decl = declaration(&tx.who, &plan, &meta, &privacy, &salt);
            tx.put(decl)?;
            let _ = std::fs::remove_file(meta_path(&env.vault, &p.draft));
        } else if vault.manifest(&w).is_err() {
            vault.take_draft(&p.draft, &w).map_err(vmap)?;
            save_meta(&env.vault, &w, &meta_now)?;
        } else {
            // A declaration that an earlier version signed before it recorded the caller actions' intent: they are
            // offered now, if what a restore needs is kept.
            let mut m = vault.manifest(&w).map_err(vmap)?;
            let mut fixed = false;
            for a in m.actions.iter_mut() {
                if a.actor == Actor::Caller
                    && a.state == ActionState::Planned
                    && (plan.recovery == RecoveryMode::None
                        || matches!(vault.original(&w, a.n), Ok(Some(Original::Item { .. }))))
                {
                    a.state = ActionState::Intent;
                    fixed = true;
                }
            }
            if fixed {
                vault.write_manifest(&m).map_err(vmap)?;
            }
        }
        meta = meta_now;

        let acts = if fresh {
            wu::apply_files(&w, &plan, &env.root, &mut vault, plan.recovery)
        } else {
            wu::resume(&w, &env.root, &mut vault)
        };
        // A failed run of the file channels leaves no manifest to read back: report what the vault holds.
        let manifest = vault.manifest(&w).map_err(vmap)?;
        let acts = if acts.is_empty() {
            manifest.actions.clone()
        } else {
            acts
        };
        let acts: Vec<Action> = acts
            .into_iter()
            .map(|a| match manifest.actions.iter().find(|m| m.n == a.n) {
                Some(m) if a.actor == Actor::Caller => m.clone(),
                _ => a,
            })
            .collect();
        let lines = vault.journal_lines(&w).map_err(vmap)?;
        let mut receipts: BTreeMap<u32, String> = BTreeMap::new();
        // A resume may follow an apply that signed and was killed before it saved: what the ledger holds is used,
        // not signed again.
        if !fresh {
            tx.keep_prior(0)?;
        }
        for (ch, group) in by_channel(&plan, &acts) {
            // What the caller reported was signed by its report.
            let group: Vec<&Action> = group
                .into_iter()
                .filter(|a| {
                    !(a.actor == Actor::Caller
                        && (a.state == ActionState::Applied || meta.reported.contains(&a.n)))
                })
                .collect();
            let Some(r) = channel_receipt(&plan, &ch, &group, &lines) else {
                continue;
            };
            let key = format!(
                "{}#{}",
                channel_label(&ch),
                group
                    .iter()
                    .map(|a| state_word(&a.state))
                    .collect::<Vec<_>>()
                    .join(",")
            );
            if meta.receipted.contains(&key) {
                continue;
            }
            let (_, hash) = tx.put(r)?;
            for a in &group {
                receipts.insert(a.n, hash.clone());
            }
            meta.receipted.push(key);
        }
        for (c, why) in &plan.not_reached {
            let key = format!("nr#{}", channel_label(c));
            if !meta.receipted.contains(&key) {
                tx.put(not_reached_receipt(&plan, c, why))?;
                meta.receipted.push(key);
            }
        }
        let done = tx.finish(&sha)?;
        meta.receipts_by_n.extend(receipts.clone());
        let state = hold_state(&acts, &meta);
        let mut out = json!({
            "id": w, "status": state_name(state), "actions": actions_json(&acts, &receipts),
            "caller_reported": caller_reported(&acts),
            "pending": pending_json(&w, &plan, &acts), "recovery": recovery_word(plan.recovery),
            "not_reached": not_reached_json(&plan), "never": never(), "receipts": done,
            "plan_sha256": digest_of(&plan), "mode": manifest.mode.as_deref().unwrap_or("local"),
            "replayed": false,
        });
        if let Some(a) = &meta.approval {
            out["approval_declared"] = a.clone();
        }
        add_unresolved(&mut out, &acts);
        if manifest.operation_id.is_some() {
            meta.apply_result = Some(out.clone());
        }
        save_meta(&env.vault, &w, &meta)?;
        Ok(out)
    }
}

// ------------------------------------------------------------------------------------------------ unlearn_report

fn open_withholding(
    env: &Env,
    vault: &Vault,
    w: &str,
) -> Result<(wu::vault::Manifest, Meta), OpError> {
    if valid_draft_id(w) {
        return Err(op_err(
            "not_found",
            format!("{w} is a draft, not a withholding"),
        ));
    }
    if !valid_w_id(w) {
        return Err(bad("params.id: expected W-<digits>"));
    }
    if env
        .ledger
        .index()
        .withholding(w)
        .map_err(internal)?
        .is_none()
    {
        return Err(op_err("not_found", format!("no withholding {w}")));
    }
    let m = vault.manifest(w).map_err(vmap)?;
    let meta = load_meta(&env.vault, w)
        .ok_or_else(|| op_err("invalid_state", format!("{w} is damaged")))?;
    Ok((m, meta))
}

impl Engine {
    pub(crate) fn unlearn_report(&self, p: &Value) -> Result<Value, OpError> {
        let p: ReportP = params(p)?;
        if !matches!(p.phase.as_str(), "apply" | "restore") {
            return Err(bad("params.phase: expected apply or restore"));
        }
        let applying = p.phase == "apply";
        let _g = lock();
        let mut env = self.uenv()?;
        let salt = env.salt().ok_or_else(salt_missing)?;
        let mut vault = env.open_vault()?;
        let (mut m, mut meta) = open_withholding(&env, &vault, &p.id)?;
        let privacy = env.loaded.config.privacy.clone();
        let sha = env.loaded.config_sha256.clone();
        // Every result is checked before anything is written.
        let mut seen = BTreeSet::new();
        for r in &p.results {
            let a = m
                .actions
                .iter()
                .find(|a| a.n == r.n && a.actor == Actor::Caller);
            let ok_state = if applying {
                matches!(
                    r.state.as_str(),
                    "applied" | "skipped" | "failed" | "unknown"
                )
            } else {
                matches!(
                    r.state.as_str(),
                    "restored" | "restored_new_id" | "not_restored" | "unknown"
                )
            };
            let pending = a.is_some_and(|a| {
                if applying {
                    a.state == ActionState::Intent
                } else {
                    meta.restore_pending.contains(&a.n)
                }
            });
            if !ok_state || !pending || !seen.insert(r.n) {
                return Err(bad(format!(
                    "params.results: n {} is not pending for {}, or its state is not one this phase takes",
                    r.n, p.phase
                )));
            }
            if r.why.as_deref().is_some_and(|w| w.chars().count() > 200) {
                return Err(bad("params.results[].why: at most 200 characters"));
            }
        }
        // §21.2: a hold declared since the restore was asked for is detected here, not prevented.
        let covered = if applying {
            BTreeMap::new()
        } else {
            let back = p
                .results
                .iter()
                .filter(|r| matches!(r.state.as_str(), "restored" | "restored_new_id"))
                .map(|r| r.n);
            Holds::active(env.ledger.index(), &salt)?.cover(&vault, &p.id, back, &salt)
        };
        let was_active = is_active(&env, &p.id);
        let wr = env
            .ledger
            .writer(&env.signer, WRITER_WAIT)
            .map_err(internal)?;
        let who = Who::of(&p.id, &m.plan, &meta, Some(salt));
        let mut tx = Tx {
            wr,
            who,
            privacy,
            started: now_rfc3339(),
            done: Vec::new(),
            prior: Vec::new(),
        };
        // A report killed after it signed and before it saved is sent again: its receipts are used, not signed again.
        tx.keep_prior(meta.mark)?;
        let mut readbacks: BTreeMap<u32, &'static str> = BTreeMap::new();
        for r in &p.results {
            let a = m
                .actions
                .iter_mut()
                .find(|a| a.n == r.n)
                .expect("checked above");
            let why = r.why.clone().unwrap_or_default();
            let expected: Option<String> = if applying {
                Some(if a.act == wu::Act::Delete {
                    String::new()
                } else {
                    wu::placeholder(&p.id, a.n)
                })
            } else {
                match vault.original(&p.id, a.n) {
                    Ok(Some(Original::Item { text, .. })) => Some(text),
                    _ => None,
                }
            };
            let rb = match (&r.readback, &expected) {
                (Some(x), Some(e)) if x == e => Readback::Match,
                (Some(_), _) => Readback::Differs,
                (None, _) => Readback::None,
            };
            readbacks.insert(r.n, rb.as_str());
            a.post = r
                .readback
                .as_deref()
                .map(|t| wu::hs(&salt, t))
                .or(a.post.take());
            a.state = match r.state.as_str() {
                "applied" => ActionState::Applied,
                "skipped" => ActionState::Skipped(why),
                "failed" => ActionState::Failed(why),
                "restored" => ActionState::Restored,
                "restored_new_id" => ActionState::RestoredNewId,
                "unknown" => ActionState::Unknown {
                    phase: if applying {
                        Phase::Apply
                    } else {
                        Phase::Restore
                    },
                    why,
                },
                _ => ActionState::NotRestored(why),
            };
            meta.restore_pending.retain(|n| *n != r.n);
            meta.settled.remove(&r.n);
            if matches!(r.state.as_str(), "restored" | "restored_new_id") {
                meta.still_withheld.remove(&r.n);
            }
            if applying {
                meta.reported.push(r.n);
            }
        }
        let left = remaining(&m.actions);
        let mut receipts: BTreeMap<u32, String> = BTreeMap::new();
        for (ch, group) in by_channel(&m.plan, &m.actions) {
            let mine: Vec<&Action> = group
                .iter()
                .copied()
                .filter(|a| p.results.iter().any(|r| r.n == a.n))
                .collect();
            if mine.is_empty() {
                continue;
            }
            // One receipt per channel in both phases (§6: one claim per withholding and channel). When the
            // outcomes differ inside a channel the least favourable rule is signed and each action's own state stays in the manifest.
            let units: Vec<Vec<&Action>> = vec![mine];
            for mine in units {
                let has = |f: fn(&ActionState) -> bool| mine.iter().any(|a| f(&a.state));
                let rule = if has(|s| matches!(s, ActionState::Unknown { .. })) {
                    if applying {
                        Rule::OutcomeUnknown
                    } else {
                        Rule::RestoreUnknown
                    }
                } else if applying {
                    if has(|s| matches!(s, ActionState::Failed(_))) {
                        Rule::Failed
                    } else if has(|s| matches!(s, ActionState::Skipped(_))) {
                        Rule::Skipped
                    } else {
                        Rule::AppliedReported
                    }
                } else if has(|s| matches!(s, ActionState::NotRestored(_))) {
                    Rule::NotRestored
                } else if has(|s| matches!(s, ActionState::RestoredNewId)) {
                    Rule::RestoredNewId
                } else {
                    Rule::RestoredReported
                };
                let rbs: Vec<&str> = mine.iter().map(|a| readbacks[&a.n]).collect();
                let readback = if rbs.contains(&"differs") {
                    Readback::Differs
                } else if rbs.iter().all(|r| *r == "match") {
                    Readback::Match
                } else {
                    Readback::None
                };
                let count = |f: fn(&ActionState) -> bool| {
                    mine.iter().filter(|a| f(&a.state)).count() as u32
                };
                let counts = Counts {
                    items: mine.len() as u32,
                    readback,
                    occurrences: group.len() as u32,
                    applied: count(|s| matches!(s, ActionState::Applied)),
                    ..Counts::default()
                };
                let why = mine.iter().find_map(|a| state_why(&a.state));
                let mut o = base_observed(rule);
                set(&mut o, "occurrences", json!(mine.len()));
                set(&mut o, "applied", json!(counts.applied));
                set(
                    &mut o,
                    "skipped",
                    json!(count(|s| matches!(s, ActionState::Skipped(_)))),
                );
                set(
                    &mut o,
                    "failed",
                    json!(count(|s| matches!(s, ActionState::Failed(_)))),
                );
                set(&mut o, "readback", json!(readback.as_str()));
                set(
                    &mut o,
                    "found_by",
                    found_by_counts(mine.iter().map(|a| occ_of(&m.plan, a))),
                );
                if !applying {
                    set(&mut o, "remaining", json!(left));
                }
                let after = mine.iter().filter(|a| covered.contains_key(&a.n)).count();
                if after > 0 {
                    set(&mut o, "covered_after_restore", json!(after));
                }
                let (_, hash) = tx.put(Rcpt {
                    rule,
                    channel: Some(ch.clone()),
                    session: None,
                    action: first_action(&mine),
                    observed: o,
                    reason: wu::reason(rule, &ch, &counts, why),
                    markers: None,
                })?;
                for a in &mine {
                    receipts.insert(a.n, hash.clone());
                }
            }
        }
        if !applying && releasable(&m.actions, &meta) {
            tx.put(released_rcpt(&p.id, left))?;
            meta.guard_released = true;
        }
        meta.mark = tx.wr.index().next_index().map_err(internal)?;
        let done = tx.finish(&sha)?;
        meta.receipts_by_n.extend(receipts.clone());
        vault.write_manifest(&m).map_err(vmap)?;
        save_meta(&env.vault, &p.id, &meta)?;
        let state = hold_state(&m.actions, &meta);
        let actions: Vec<Value> = p
            .results
            .iter()
            .map(|r| {
                let mut v = json!({"n": r.n, "state": r.state, "receipt": receipts.get(&r.n), "readback": readbacks[&r.n]});
                // The connector's own sentence (at most 200 characters, checked above) goes back to the caller.
                if let Some(why) = r.why.as_deref().filter(|w| !w.is_empty()) {
                    v["why"] = json!(why);
                }
                if let Some(by) = covered.get(&r.n) {
                    v["covered_by"] = json!(by);
                }
                v
            })
            .collect();
        let mut out = json!({"id": p.id, "status": state_name(state), "actions": actions,
                             "caller_reported": caller_reported(&m.actions), "receipts": done});
        add_unresolved(&mut out, &m.actions);
        if !covered.is_empty() {
            out["reasons"] = json!(covered_reasons(&covered));
        }
        if was_active && !is_active(&env, &p.id) {
            let eligible = now_eligible(&env, &vault, &salt, &p.id)?;
            if !eligible.is_empty() {
                out["now_eligible"] = json!(eligible);
            }
        }
        Ok(out)
    }
}

use wu::Readback;

// ------------------------------------------------------------------------------------------------ unlearn_reconcile

const CONFLICT: &str = "conflict: changed since it was read";
const OPERATOR_DECLARED: &str = "by the operator; not observed";

/// What one request says about one action.
#[derive(Clone, Copy, PartialEq)]
enum Said {
    Read(Found),
    Declared,
    /// The read-back would send a restore again, and another hold covers it now (§21.2).
    Covered,
    /// Settled earlier by the same results.
    Again,
}

impl Engine {
    /// §21.1: settles actions whose outcome is unknown from what the caller reads now. The daemon classifies; the
    /// read-back is compared and hashed, never stored.
    pub(crate) fn unlearn_reconcile(&self, p: &Value) -> Result<Value, OpError> {
        let p: ReconcileP = params(p)?;
        if p.results.len() > MAX_ITEMS * MAX_CHANNELS
            || p.results
                .iter()
                .filter_map(|r| r.readback.as_ref().map(String::len))
                .sum::<usize>()
                > MAX_TEXT
        {
            return Err(bad(
                "params.results: at most 16,000 items and 4 MiB of text",
            ));
        }
        let mut named: Vec<u32> = Vec::new();
        for r in &p.results {
            if named.contains(&r.n) {
                return Err(bad(format!(
                    "params.results: action {} is named twice",
                    r.n
                )));
            }
            named.push(r.n);
        }
        let mut words: BTreeMap<u32, &str> = BTreeMap::new();
        for (k, v) in &p.declare {
            let n: u32 = k
                .parse()
                .map_err(|_| bad("params.declare: its keys are action numbers"))?;
            words.insert(n, v);
            if !named.contains(&n) {
                named.push(n);
            }
        }
        let text = |s: &str| s.chars().count() <= 200 && !s.chars().any(char::is_control);
        if !words.is_empty()
            && !p
                .declared_by
                .as_ref()
                .is_some_and(|d| !d.operator.is_empty() && text(&d.operator) && text(&d.note))
        {
            return Err(bad(
                "params.declared_by: a declaration names its operator (1 to 200 characters) and a note of at most 200",
            ));
        }
        let _g = lock();
        let mut env = self.uenv()?;
        let salt = env.salt().ok_or_else(salt_missing)?;
        let mut vault = env.open_vault()?;
        let (mut m, mut meta) = open_withholding(&env, &vault, &p.id)?;
        let privacy = env.loaded.config.privacy.clone();
        let sha = env.loaded.config_sha256.clone();

        // Every result is checked before anything is written.
        let mut steps: Vec<(u32, Phase, Said, Option<ActionState>)> = Vec::new();
        for n in &named {
            let n = *n;
            let not_unknown = || bad(format!("params.results: action {n} is not unknown"));
            let a = m
                .actions
                .iter()
                .find(|a| a.n == n && a.actor == Actor::Caller)
                .ok_or_else(not_unknown)?;
            let read = p.results.iter().find(|r| r.n == n);
            let classify = |phase: Phase| -> Result<Found, OpError> {
                let Some(r) = read else {
                    return Ok(Found::Unknown);
                };
                let ph = wu::placeholder(&p.id, n);
                let seen = match r.readback.as_deref() {
                    None => None,
                    Some(t) if phase == Phase::Apply => Some(if t == ph {
                        Text::Placeholder
                    } else if wu::hs(&salt, t) == occ_of(&m.plan, a).pre {
                        Text::Original
                    } else {
                        Text::Other
                    }),
                    Some(t) => Some(match vault.original(&p.id, n).map_err(vmap)? {
                        Some(Original::Item { text, .. }) if text == t => Text::Original,
                        _ if t == ph => Text::Placeholder,
                        _ => Text::Other,
                    }),
                };
                Ok(wu::reconcile::classify(
                    phase,
                    a.act == wu::Act::Delete,
                    r.available,
                    r.present,
                    seen,
                ))
            };
            let word = words.get(&n).copied();
            let declared_state = |phase: Phase, w: &str| match (phase, w) {
                (Phase::Apply, "applied") => Ok(ActionState::Applied),
                (Phase::Apply, "not_applied") => Ok(ActionState::Failed(
                    "declared not applied by the operator".into(),
                )),
                (Phase::Restore, "restored") => Ok(ActionState::Restored),
                (Phase::Restore, "not_restored") => Ok(ActionState::NotRestored(
                    "declared not restored by the operator".into(),
                )),
                _ => Err(bad(format!(
                    "params.declare: action {n} takes applied or not_applied after an apply, and restored or not_restored after a restore"
                ))),
            };
            if let ActionState::Unknown { phase, .. } = a.state {
                let found = classify(phase)?;
                match word {
                    Some(_) if found != Found::Unknown => {
                        return Err(bad(format!(
                            "params.declare: action {n} is settled by its read-back"
                        )));
                    }
                    Some(w) => {
                        let to = declared_state(phase, w)?;
                        steps.push((n, phase, Said::Declared, Some(to)));
                    }
                    None => steps.push((n, phase, Said::Read(found), None)),
                }
                continue;
            }
            let was = meta.settled.get(&n).ok_or_else(not_unknown)?;
            let same = match word {
                Some(w) => was.declared && declared_state(was.phase, w)? == a.state,
                None => {
                    !was.declared
                        && match (classify(was.phase)?, was.phase, &a.state) {
                            (Found::Applied, _, ActionState::Applied)
                            | (Found::Restored, _, ActionState::Restored)
                            | (Found::Conflict, Phase::Apply, ActionState::Skipped(_))
                            | (Found::Conflict, Phase::Restore, ActionState::NotRestored(_))
                            | (Found::Resend, Phase::Apply, ActionState::Intent) => true,
                            (Found::Resend, Phase::Restore, ActionState::Applied) => {
                                meta.restore_pending.contains(&n)
                                    || meta.still_withheld.contains_key(&n)
                            }
                            _ => false,
                        }
                }
            };
            if !same {
                return Err(not_unknown());
            }
            steps.push((n, was.phase, Said::Again, None));
        }

        // §21.2: what another hold covers is not sent back, and what was put back under one is named.
        let back = steps
            .iter()
            .filter(|s| {
                s.1 == Phase::Restore
                    && matches!(
                        s.2,
                        Said::Read(Found::Resend | Found::Restored) | Said::Again
                    )
            })
            .map(|s| s.0);
        let cover = Holds::active(env.ledger.index(), &salt)?.cover(&vault, &p.id, back, &salt);
        let mut covered: BTreeMap<u32, Vec<String>> = BTreeMap::new();
        for s in &mut steps {
            let Some(by) = cover.get(&s.0) else {
                continue;
            };
            match s.2 {
                Said::Read(Found::Resend) => {
                    s.2 = Said::Covered;
                    meta.still_withheld.insert(s.0, by.clone());
                }
                Said::Read(Found::Restored) => {
                    covered.insert(s.0, by.clone());
                }
                _ => {}
            }
        }
        let was_active = is_active(&env, &p.id);

        // The transitions.
        for (n, phase, how, to) in &steps {
            let Some(a) = m.actions.iter_mut().find(|a| a.n == *n) else {
                continue;
            };
            let read = p
                .results
                .iter()
                .find(|r| r.n == *n)
                .and_then(|r| r.readback.as_deref());
            match how {
                Said::Again | Said::Read(Found::Unknown) => continue,
                Said::Covered => a.state = ActionState::Applied,
                Said::Declared => {
                    if let Some(to) = to {
                        a.state = to.clone();
                    }
                }
                Said::Read(found) => {
                    a.state = match (found, phase) {
                        (Found::Applied, _) => ActionState::Applied,
                        (Found::Restored, _) => ActionState::Restored,
                        (Found::Conflict, Phase::Apply) => ActionState::Skipped(CONFLICT.into()),
                        (Found::Conflict, Phase::Restore) => {
                            ActionState::NotRestored(CONFLICT.into())
                        }
                        (Found::Resend, Phase::Apply) => ActionState::Intent,
                        (Found::Resend, Phase::Restore) => ActionState::Applied,
                        (Found::Unknown, _) => continue,
                    };
                    if *found == Found::Restored {
                        meta.still_withheld.remove(n);
                    }
                    if *found == Found::Resend {
                        match phase {
                            Phase::Apply => meta.reported.retain(|x| x != n),
                            Phase::Restore => meta.restore_pending.push(*n),
                        }
                    } else {
                        a.post = read.map(|t| wu::hs(&salt, t)).or(a.post.take());
                    }
                }
            }
            meta.settled.insert(
                *n,
                Settled {
                    phase: *phase,
                    declared: *how == Said::Declared,
                    receipt: None,
                },
            );
        }

        // One receipt per channel and phase; what was declared is signed apart from what was read.
        let signs = |h: &Said| {
            matches!(
                h,
                Said::Declared
                    | Said::Covered
                    | Said::Read(Found::Applied | Found::Restored | Found::Conflict)
            )
        };
        let mut done = Vec::new();
        let mut receipts: BTreeMap<u32, String> = BTreeMap::new();
        if steps.iter().any(|s| signs(&s.2)) {
            let left = remaining(&m.actions);
            let wr = env
                .ledger
                .writer(&env.signer, WRITER_WAIT)
                .map_err(internal)?;
            let mut tx = Tx {
                wr,
                who: Who::of(&p.id, &m.plan, &meta, Some(salt)),
                privacy: privacy.clone(),
                started: now_rfc3339(),
                done: Vec::new(),
                prior: Vec::new(),
            };
            tx.keep_prior(meta.mark)?;
            let declared_by = p.declared_by.as_ref().map(|d| {
                json!({"operator": tx.who.name(&privacy, &d.operator), "note": tx.who.name(&privacy, &d.note)})
            });
            for (ch, group) in by_channel(&m.plan, &m.actions) {
                for (phase, declared) in [
                    (Phase::Apply, false),
                    (Phase::Apply, true),
                    (Phase::Restore, false),
                    (Phase::Restore, true),
                ] {
                    let mine: Vec<&Action> = group
                        .iter()
                        .copied()
                        .filter(|a| {
                            steps.iter().any(|(n, ph, how, _)| {
                                *n == a.n
                                    && *ph == phase
                                    && signs(how)
                                    && *how != Said::Covered
                                    && (*how == Said::Declared) == declared
                            })
                        })
                        .collect();
                    if mine.is_empty() {
                        continue;
                    }
                    let count = |f: fn(&ActionState) -> bool| {
                        mine.iter().filter(|a| f(&a.state)).count() as u32
                    };
                    let skipped = count(|s| matches!(s, ActionState::Skipped(_)));
                    let failed = count(|s| matches!(s, ActionState::Failed(_)));
                    let lost = count(|s| matches!(s, ActionState::NotRestored(_)));
                    let applied = match phase {
                        Phase::Apply => count(|s| matches!(s, ActionState::Applied)),
                        Phase::Restore => count(|s| matches!(s, ActionState::Restored)),
                    };
                    let rule = match (phase, declared) {
                        (Phase::Apply, true) => Rule::ReconciledDeclared,
                        (Phase::Restore, true) => Rule::RestoreDeclared,
                        (Phase::Apply, false) if skipped > 0 => Rule::Skipped,
                        (Phase::Apply, false) => Rule::AppliedReconciled,
                        (Phase::Restore, false) if lost > 0 => Rule::NotRestored,
                        (Phase::Restore, false) => Rule::RestoredReconciled,
                    };
                    let reads: Vec<bool> = mine
                        .iter()
                        .map(|a| p.results.iter().any(|r| r.n == a.n && r.readback.is_some()))
                        .collect();
                    let readback = if declared {
                        Readback::None
                    } else if skipped + lost > 0 {
                        Readback::Differs
                    } else if reads.iter().all(|x| *x) {
                        Readback::Match
                    } else {
                        Readback::None
                    };
                    let counts = Counts {
                        items: mine.len() as u32,
                        occurrences: group.len() as u32,
                        readback,
                        applied,
                        skipped,
                        failed,
                        ..Counts::default()
                    };
                    let why = mine.iter().find_map(|a| state_why(&a.state));
                    let mut o = base_observed(rule);
                    set(&mut o, "occurrences", json!(mine.len()));
                    set(&mut o, "applied", json!(applied));
                    set(&mut o, "skipped", json!(skipped));
                    set(&mut o, "failed", json!(failed));
                    set(
                        &mut o,
                        "found_by",
                        found_by_counts(mine.iter().map(|a| occ_of(&m.plan, a))),
                    );
                    let after = mine.iter().filter(|a| covered.contains_key(&a.n)).count();
                    if after > 0 {
                        set(&mut o, "covered_after_restore", json!(after));
                    }
                    if declared {
                        set(&mut o, "declared", json!(OPERATOR_DECLARED));
                    } else {
                        set(&mut o, "readback", json!(readback.as_str()));
                    }
                    if phase == Phase::Restore {
                        set(&mut o, "remaining", json!(left));
                    }
                    tx.who.declared_by = declared_by.clone().filter(|_| declared);
                    let (_, hash) = tx.put(Rcpt {
                        rule,
                        channel: Some(ch.clone()),
                        session: None,
                        action: first_action(&mine),
                        observed: o,
                        reason: wu::reason(rule, &ch, &counts, why),
                        markers: None,
                    })?;
                    for a in &mine {
                        receipts.insert(a.n, hash.clone());
                    }
                }
            }
            for (ch, group) in by_channel(&m.plan, &m.actions) {
                let kept: Vec<&Action> = group
                    .iter()
                    .copied()
                    .filter(|a| steps.iter().any(|s| s.0 == a.n && s.2 == Said::Covered))
                    .collect();
                if kept.is_empty() {
                    continue;
                }
                tx.who.declared_by = None;
                let (_, hash) = tx.put(still_withheld_rcpt(&m.plan, &ch, &kept, &meta, left))?;
                for a in &kept {
                    receipts.insert(a.n, hash.clone());
                }
            }
            if steps.iter().any(|s| s.1 == Phase::Restore && signs(&s.2))
                && releasable(&m.actions, &meta)
            {
                tx.who.declared_by = None;
                tx.put(released_rcpt(&p.id, left))?;
                meta.guard_released = true;
            }
            let mark = tx.wr.index().next_index().map_err(internal)?;
            done = tx.finish(&sha)?;
            for (n, hash) in &receipts {
                if let Some(x) = meta.settled.get_mut(n) {
                    x.receipt = Some(hash.clone());
                }
            }
            meta.receipts_by_n.extend(receipts.clone());
            // Saved on both sides of the manifest: a kill between them leaves an action that is still unknown (its
            // receipt is found again) or one that is settled and known to be.
            save_meta(&env.vault, &p.id, &meta)?;
            vault.write_manifest(&m).map_err(vmap)?;
            meta.mark = mark;
            save_meta(&env.vault, &p.id, &meta)?;
        } else if steps.iter().any(|s| s.2 == Said::Read(Found::Resend)) {
            save_meta(&env.vault, &p.id, &meta)?;
            vault.write_manifest(&m).map_err(vmap)?;
        }

        // What was sent back, by these results or the same ones before.
        let resent = |phase: Phase| -> Vec<u32> {
            steps
                .iter()
                .filter(|(n, ph, how, _)| {
                    *ph == phase
                        && match how {
                            Said::Read(f) => *f == Found::Resend,
                            Said::Again => m.actions.iter().any(|a| {
                                a.n == *n
                                    && (a.state == ActionState::Intent
                                        || meta.restore_pending.contains(n))
                            }),
                            Said::Declared | Said::Covered => false,
                        }
                })
                .map(|s| s.0)
                .collect()
        };
        let (again_apply, again_restore) = (resent(Phase::Apply), resent(Phase::Restore));
        let mut pending = if meta.released {
            Vec::new()
        } else {
            let acts: Vec<Action> = m
                .actions
                .iter()
                .filter(|a| again_apply.contains(&a.n))
                .cloned()
                .collect();
            pending_json(&p.id, &m.plan, &acts)
        };
        let offered: Vec<u32> = again_restore
            .iter()
            .copied()
            .filter(|n| !cover.contains_key(n))
            .collect();
        pending.extend(restore_pending_json(&vault, &salt, &p.id, &m, &offered));
        let actions: Vec<Value> = steps
            .iter()
            .filter_map(|(n, _, how, _)| {
                let a = m.actions.iter().find(|a| a.n == *n)?;
                let was = meta.settled.get(n);
                let decision = match how {
                    Said::Read(Found::Unknown) => "unknown",
                    _ if again_apply.contains(n) || again_restore.contains(n) => "pending",
                    _ if was.is_some_and(|w| w.declared) => "declared",
                    _ => "settled",
                };
                let receipt = was.and_then(|w| w.receipt.clone());
                let by = meta
                    .still_withheld
                    .get(n)
                    .filter(|_| a.state == ActionState::Applied);
                let state = by.map_or(state_word(&a.state), |_| "still_withheld");
                let mut v =
                    json!({"n": n, "state": state, "receipt": receipt, "decision": decision});
                if let Some(by) = by {
                    v["by"] = json!(by);
                }
                if let Some(by) = covered.get(n) {
                    v["covered_by"] = json!(by);
                }
                Some(v)
            })
            .collect();
        let state = hold_state(&m.actions, &meta);
        let mut out = json!({
            "id": p.id, "status": state_name(state), "actions": actions, "pending": pending,
            "unresolved": unresolved(&m.actions), "receipts": done,
        });
        if !steps.is_empty() && steps.iter().all(|s| s.2 == Said::Again) {
            out["replayed"] = json!(true);
        }
        if !covered.is_empty() {
            out["reasons"] = json!(covered_reasons(&covered));
        }
        if was_active && !is_active(&env, &p.id) {
            let eligible = now_eligible(&env, &vault, &salt, &p.id)?;
            if !eligible.is_empty() {
                out["now_eligible"] = json!(eligible);
            }
        }
        Ok(out)
    }
}

// ------------------------------------------------------------------------------------------------ unlearn_restore

fn file_hash(path: &Path) -> Option<String> {
    std::fs::read(path).ok().map(|b| sha256_hex(&b))
}

impl Engine {
    pub(crate) fn unlearn_restore(&self, p: &Value) -> Result<Value, OpError> {
        let p: RestoreP = params(p)?;
        let _g = lock();
        let mut env = self.uenv()?;
        let mut vault = if p.release_only {
            env.open_vault()
                .or_else(|_| Vault::open(&env.vault, None).map_err(vmap))?
        } else {
            env.open_vault()?
        };
        let privacy = env.loaded.config.privacy.clone();
        let sha = env.loaded.config_sha256.clone();
        if p.release_only {
            return self.release_only(&mut env, &vault, &p, privacy, &sha);
        }
        let (m0, mut meta) = open_withholding(&env, &vault, &p.id)?;
        if m0.recovery == RecoveryMode::None {
            return Err(op_err("invalid_state", wu::NO_COPY));
        }
        if vault.needs_key(&p.id) {
            return Err(op_err(
                "invalid_state",
                "vault key missing: the originals are sealed and unlearn.vault_key_env is not set",
            ));
        }
        let salt = env.salt().ok_or_else(salt_missing)?;
        let chosen = |a: &Action| {
            p.channels.as_ref().is_none_or(|names| {
                let c = &occ_of(&m0.plan, a).channel;
                names.iter().any(|n| *n == c.name || *n == channel_label(c))
            })
        };
        let todo: Vec<&Action> = m0
            .actions
            .iter()
            .filter(|a| {
                chosen(a) && matches!(a.state, ActionState::Applied | ActionState::NotRestored(_))
            })
            .collect();
        // Files a killed restore put back and never signed: their receipt is signed now, once.
        let signed = env.ledger.index().session_claims(None).map_err(internal)?;
        let due: Vec<u32> = m0
            .actions
            .iter()
            .filter(|a| a.actor == Actor::Daemon && a.state == ActionState::Restored && chosen(a))
            .filter(|a| {
                let c = &occ_of(&m0.plan, a).channel;
                let sha = claim_sha(
                    Rule::RestoredIdentical.claim_type(),
                    &p.id,
                    c.kind.as_str(),
                    &c.name,
                    None,
                );
                !signed.iter().any(|r| {
                    r.claim.as_ref().is_some_and(|x| x.text_sha256 == sha)
                        && r.observed.as_ref().is_some_and(|o| {
                            matches!(
                                o["rule"].as_str(),
                                Some("restored_identical" | "restored_span")
                            )
                        })
                })
            })
            .map(|a| a.n)
            .collect();
        // §21.2: what another active hold still covers is neither offered to a connector nor put back.
        let asked_of = todo.iter().map(|a| a.n);
        let pending_before = meta.restore_pending.iter().copied();
        let covered = Holds::active(env.ledger.index(), &salt)?.cover(
            &vault,
            &p.id,
            asked_of.chain(pending_before).collect::<BTreeSet<u32>>(),
            &salt,
        );
        let stays: Vec<u32> = todo
            .iter()
            .map(|a| a.n)
            .filter(|n| covered.contains_key(n))
            .collect();
        // A wrong key is refused up front, with nothing changed (U13).
        if let Some(a) = todo.first()
            && let Err(e) = vault.original(&p.id, a.n)
            && e.starts_with("invalid_state")
        {
            return Err(vmap(e));
        }
        if p.dry_run {
            let actions: Vec<Value> = todo
                .iter()
                .map(|a| {
                    let o = occ_of(&m0.plan, a);
                    let (state, why) = if stays.contains(&a.n) {
                        ("would_stay_withheld", None)
                    } else if a.actor == Actor::Daemon {
                        let at = env.root.join(&o.locator);
                        if wu::placeholder_in(&at, &wu::placeholder(&p.id, a.n))
                            || (p.force && at.is_file())
                        {
                            ("would_restore", None)
                        } else {
                            ("not_restored", Some("changed since it was withheld"))
                        }
                    } else {
                        ("would_restore", None)
                    };
                    let mut v = json!({"n": a.n, "channel": channel_label(&o.channel), "locator": o.locator,
                                       "actor": actor_word(a.actor), "state": state});
                    if let Some(w) = why {
                        v["why"] = json!(w);
                    }
                    v
                })
                .collect();
            let state = hold_state(&m0.actions, &meta);
            let mut out = json!({
                "id": p.id, "status": state_name(state), "dry_run": true, "actions": actions,
                "pending": [], "recovery": recovery_word(m0.plan.recovery), "never": never(),
            });
            add_unresolved(&mut out, &m0.actions);
            return Ok(out);
        }
        if todo.is_empty() && due.is_empty() {
            let unknown = m0
                .actions
                .iter()
                .filter(|a| chosen(a) && matches!(a.state, ActionState::Unknown { .. }))
                .count();
            if unknown > 0 {
                let (noun, them) = if unknown == 1 {
                    ("action has", "it")
                } else {
                    ("actions have", "them")
                };
                return Err(op_err(
                    "invalid_state",
                    format!(
                        "{}: {unknown} {noun} an unknown outcome; reconcile {them} first",
                        p.id
                    ),
                ));
            }
            return Err(bad(
                "nothing to restore: every action here is restored, was never applied, or awaits a report",
            ));
        }
        let was_active = is_active(&env, &p.id);
        for a in &todo {
            match covered.get(&a.n) {
                Some(by) => meta.still_withheld.insert(a.n, by.clone()),
                None => meta.still_withheld.remove(&a.n),
            };
        }
        let only: Option<Vec<String>> = p.channels.clone();
        if todo.iter().any(|a| a.actor == Actor::Daemon) {
            wu::restore_files_with(
                &p.id,
                &env.root,
                &mut vault,
                only.as_deref(),
                p.force,
                &stays,
            );
        }
        let mut m = vault.manifest(&p.id).map_err(vmap)?;
        let mut asked: Vec<u32> = Vec::new();
        for a in m.actions.iter_mut().filter(|a| a.actor == Actor::Caller) {
            if !todo.iter().any(|t| t.n == a.n) || stays.contains(&a.n) {
                continue;
            }
            match vault.original(&p.id, a.n) {
                Ok(Some(Original::Item { .. })) => {
                    asked.push(a.n);
                    if !meta.restore_pending.contains(&a.n) {
                        meta.restore_pending.push(a.n);
                    }
                }
                _ => {
                    a.state = ActionState::NotRestored(
                        "the vault holds no original for this action".into(),
                    );
                    meta.restore_pending.retain(|n| *n != a.n);
                }
            }
        }
        vault.write_manifest(&m).map_err(vmap)?;
        let lines = vault.journal_lines(&p.id).map_err(vmap)?;
        let left = remaining(&m.actions);
        let wr = env
            .ledger
            .writer(&env.signer, WRITER_WAIT)
            .map_err(internal)?;
        let mut tx = Tx {
            wr,
            who: Who::of(&p.id, &m.plan, &meta, Some(salt)),
            privacy,
            started: now_rfc3339(),
            done: Vec::new(),
            prior: Vec::new(),
        };
        let mut receipts: BTreeMap<u32, String> = BTreeMap::new();
        // A resume may follow a restore that signed and was killed before the vault write: what the ledger holds
        // is used, not signed again.
        tx.keep_prior(meta.mark)?;
        for (ch, group) in by_channel(&m.plan, &m.actions) {
            let mine: Vec<&Action> = group
                .iter()
                .copied()
                .filter(|a| {
                    (todo.iter().any(|t| t.n == a.n) || due.contains(&a.n))
                        && !asked.contains(&a.n)
                        && !stays.contains(&a.n)
                })
                .collect();
            let kept: Vec<&Action> = group
                .iter()
                .copied()
                .filter(|a| stays.contains(&a.n))
                .collect();
            if !kept.is_empty() {
                let r = still_withheld_rcpt(&m.plan, &ch, &kept, &meta, left);
                let (_, hash) = tx.put(r)?;
                for a in &kept {
                    receipts.insert(a.n, hash.clone());
                }
            }
            if mine.is_empty() {
                continue;
            }
            let file = mine.iter().all(|a| a.actor == Actor::Daemon);
            let all_back = mine.iter().all(|a| a.state == ActionState::Restored);
            let (pre, post) = file_span(&lines, &mine);
            let now = file
                .then(|| file_hash(&env.root.join(&occ_of(&m.plan, mine[0]).locator)))
                .flatten();
            let identical = file && all_back && pre.is_some() && now == pre;
            // The spans are back but the file differs elsewhere: signed, and not called byte-identical.
            let span = file && all_back && !identical;
            let rule = if identical {
                Rule::RestoredIdentical
            } else if span {
                Rule::RestoredSpan
            } else {
                Rule::NotRestored
            };
            let why =
                mine.iter()
                    .find_map(|a| state_why(&a.state))
                    .or((!identical && !span)
                        .then_some("the bytes read back differ from the original"));
            let mut o = base_observed(rule);
            set(&mut o, "occurrences", json!(mine.len()));
            set(
                &mut o,
                "applied",
                json!(
                    mine.iter()
                        .filter(|a| a.state == ActionState::Restored)
                        .count()
                ),
            );
            set(&mut o, "remaining", json!(left));
            set(
                &mut o,
                "found_by",
                found_by_counts(mine.iter().map(|a| occ_of(&m.plan, a))),
            );
            if file {
                set(&mut o, "pre_sha256", json!(pre));
                set(&mut o, "post_sha256", json!(post));
            }
            let (_, hash) = tx.put(Rcpt {
                rule,
                channel: Some(ch.clone()),
                session: None,
                action: first_action(&mine),
                observed: o,
                reason: wu::reason(rule, &ch, &Counts::default(), why),
                markers: None,
            })?;
            for a in &mine {
                receipts.insert(a.n, hash.clone());
            }
        }
        if releasable(&m.actions, &meta) {
            tx.put(released_rcpt(&p.id, left))?;
            meta.guard_released = true;
        }
        let done = tx.finish(&sha)?;
        meta.receipts_by_n.extend(receipts.clone());
        save_meta(&env.vault, &p.id, &meta)?;
        let offered: Vec<u32> = meta
            .restore_pending
            .iter()
            .copied()
            .filter(|n| !covered.contains_key(n))
            .collect();
        let pending = restore_pending_json(&vault, &salt, &p.id, &m, &offered);
        let state = hold_state(&m.actions, &meta);
        let acts: Vec<Action> = m
            .actions
            .iter()
            .filter(|a| {
                (todo.iter().any(|t| t.n == a.n) || due.contains(&a.n))
                    && !asked.contains(&a.n)
                    && !stays.contains(&a.n)
            })
            .cloned()
            .collect();
        let mut actions = actions_json(&acts, &receipts);
        actions.extend(stays.iter().map(|n| {
            json!({"n": n, "state": "still_withheld", "receipt": receipts.get(n), "by": covered[n]})
        }));
        actions.sort_by_key(|a| a["n"].as_u64());
        let mut out = json!({
            "id": p.id, "status": state_name(state), "actions": actions,
            "pending": pending, "recovery": recovery_word(m.plan.recovery),
            "not_reached": not_reached_json(&m.plan), "never": never(), "receipts": done,
        });
        add_unresolved(&mut out, &m.actions);
        if was_active && !is_active(&env, &p.id) {
            let eligible = now_eligible(&env, &vault, &salt, &p.id)?;
            if !eligible.is_empty() {
                out["now_eligible"] = json!(eligible);
            }
        }
        Ok(out)
    }
}

/// The caller's restores still to be made, each with its original. An unknown action is never offered again before
/// a reconciliation sends it back (§21.1).
fn restore_pending_json(
    vault: &Vault,
    salt: &[u8; 32],
    id: &str,
    m: &wu::vault::Manifest,
    ns: &[u32],
) -> Vec<Value> {
    let mut pending = Vec::new();
    for n in ns {
        let Some(a) = m.actions.iter().find(|a| a.n == *n) else {
            continue;
        };
        if matches!(a.state, ActionState::Unknown { .. }) {
            continue;
        }
        let o = occ_of(&m.plan, a);
        let Ok(Some(Original::Item {
            text,
            metadata,
            vector,
        })) = vault.original(id, *n)
        else {
            continue;
        };
        let post_hs = a.post.clone().unwrap_or_else(|| {
            wu::hs(
                salt,
                &if a.act == wu::Act::Delete {
                    String::new()
                } else {
                    wu::placeholder(id, a.n)
                },
            )
        });
        pending.push(json!({
            "n": n, "channel": channel_label(&o.channel), "locator": o.locator, "act": act_word(a.act),
            "placeholder": wu::placeholder(id, *n), "post_hs": post_hs,
            "original": {"text": text, "metadata": metadata, "vector": vector},
        }));
    }
    pending
}

impl Engine {
    /// Stops the guard and the notice of a withholding; changes no channel. Works for a declaration the vault holds no
    /// manifest for (a crash or a lost race after the declaration): the index row alone is enough.
    fn release_only(
        &self,
        env: &mut Env<'_>,
        vault: &Vault,
        p: &RestoreP,
        privacy: Privacy,
        sha: &str,
    ) -> Result<Value, OpError> {
        let full = open_withholding(env, vault, &p.id);
        let (who, left, reached, recovery) = match &full {
            Ok((m0, meta)) => (
                Who::of(&p.id, &m0.plan, meta, env.salt()),
                remaining(&m0.actions),
                not_reached_json(&m0.plan),
                recovery_word(m0.plan.recovery),
            ),
            Err(e) => {
                let row = valid_w_id(&p.id)
                    .then(|| env.ledger.index().withholding(&p.id).ok().flatten())
                    .flatten()
                    .ok_or_else(|| OpError {
                        code: e.code,
                        message: e.message.clone(),
                    })?;
                let who = Who::indexed(&row.id, &row.draft, &row.label, &row.scope, &row.recovery);
                (who, 0, Vec::new(), recovery_word_of(&row.recovery))
            }
        };
        let was_active = is_active(env, &p.id);
        let wr = env
            .ledger
            .writer(&env.signer, WRITER_WAIT)
            .map_err(internal)?;
        let mut tx = Tx {
            wr,
            who,
            privacy,
            started: now_rfc3339(),
            done: Vec::new(),
            prior: Vec::new(),
        };
        tx.put(released_rcpt(&p.id, left))?;
        let done = tx.finish(sha)?;
        let mut out = json!({
            "id": p.id, "status": "released", "actions": [], "pending": [],
            "recovery": recovery, "not_reached": reached, "never": never(), "receipts": done,
        });
        if let Ok((m0, mut meta)) = full {
            meta.released = true;
            save_meta(&env.vault, &p.id, &meta)?;
            add_unresolved(&mut out, &m0.actions);
        }
        if was_active && let Some(salt) = env.salt() {
            let eligible = now_eligible(env, vault, &salt, &p.id)?;
            if !eligible.is_empty() {
                out["now_eligible"] = json!(eligible);
            }
        }
        Ok(out)
    }
}

// ------------------------------------------------------------------------------------------------ restore --from-vault

impl Engine {
    /// The recovery path for a ledger that no longer holds the declaration (or is missing): the originals are read from
    /// the vault by id, file actions are put back under the same compare-and-set as `restore`, and nothing is read
    /// from or signed into the ledger. Store items need a connector and a ledger and are listed, not restored.
    pub(crate) fn unlearn_restore_from_vault(
        &self,
        id: &str,
        channels: Option<Vec<String>>,
    ) -> Result<Value, OpError> {
        if !valid_w_id(id) {
            return Err(bad("params.id: expected W-<digits>"));
        }
        let loaded = self.config()?;
        let _g = lock();
        // The vault of this ledger when it has one, else the one vault directory that holds the id.
        let held: Vec<PathBuf> = std::fs::read_dir(self.paths.user_dir.join("vault"))
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|d| d.join(id).join("manifest.json").is_file())
            .collect();
        let dir = match held.as_slice() {
            [d] => d.clone(),
            [] => return Err(op_err("not_found", format!("no vault holds {id}"))),
            _ => {
                return Err(op_err(
                    "invalid_state",
                    format!("more than one vault holds {id}: {} of them", held.len()),
                ));
            }
        };
        let mut vault = Vault::open(&dir, vault_key(&self.ctx.env, &loaded)?).map_err(vmap)?;
        let m0 = vault.manifest(id).map_err(vmap)?;
        if m0.recovery == RecoveryMode::None {
            return Err(op_err("invalid_state", wu::NO_COPY));
        }
        if vault.needs_key(id) {
            return Err(op_err(
                "invalid_state",
                "vault key missing: the originals are sealed and unlearn.vault_key_env is not set",
            ));
        }
        let root = self
            .paths
            .repo_root
            .clone()
            .unwrap_or_else(|| self.ctx.cwd.clone());
        let chosen = |a: &Action| {
            channels.as_ref().is_none_or(|names| {
                let c = &occ_of(&m0.plan, a).channel;
                names.iter().any(|n| *n == c.name || *n == channel_label(c))
            })
        };
        let todo: Vec<u32> = m0
            .actions
            .iter()
            .filter(|a| {
                chosen(a)
                    && a.actor == Actor::Daemon
                    && matches!(a.state, ActionState::Applied | ActionState::NotRestored(_))
            })
            .map(|a| a.n)
            .collect();
        if todo.is_empty() {
            return Err(bad(
                "nothing to restore from the vault: every file action here is restored or was never applied",
            ));
        }
        wu::restore_files(id, &root, &mut vault, channels.as_deref());
        let m = vault.manifest(id).map_err(vmap)?;
        let acts: Vec<Action> = m
            .actions
            .iter()
            .filter(|a| todo.contains(&a.n))
            .cloned()
            .collect();
        let store: Vec<u32> = m
            .actions
            .iter()
            .filter(|a| a.actor == Actor::Caller && held_item(&a.state))
            .map(|a| a.n)
            .collect();
        Ok(json!({
            "id": id, "status": state_name(compute_state(&m.actions, false)), "from_vault": true,
            "actions": actions_json(&acts, &BTreeMap::new()), "pending": [], "store_actions": store,
            "recovery": recovery_word(m.recovery), "not_reached": not_reached_json(&m.plan),
            "never": never(), "receipts": [],
        }))
    }
}

/// A store action that is still holding, or may still be holding, its placeholder.
fn held_item(s: &ActionState) -> bool {
    matches!(
        s,
        ActionState::Applied | ActionState::NotRestored(_) | ActionState::Unknown { .. }
    )
}

// ------------------------------------------------------------------------------------------------ show and list

impl Engine {
    pub(crate) fn unlearn_show(&self, p: &Value) -> Result<Value, OpError> {
        let p: ShowP = params(p)?;
        let _g = lock();
        let env = self.uenv()?;
        let vault = env.open_vault()?;
        let rows = env.ledger.index().withholdings().map_err(internal)?;
        let Some(id) = p.id else {
            if p.drafts {
                let mut pruned = 0;
                if p.prune {
                    for d in vault.drafts().map_err(vmap)? {
                        let applied = env
                            .ledger
                            .index()
                            .withholding_of_draft(&d)
                            .map_err(internal)?
                            .is_some();
                        if !applied {
                            let _ = std::fs::remove_file(
                                vault.dir().join("drafts").join(format!("{d}.rec")),
                            );
                            let _ = std::fs::remove_file(meta_path(&env.vault, &d));
                            pruned += 1;
                        }
                    }
                }
                let drafts: Vec<Value> = vault
                    .drafts()
                    .map_err(vmap)?
                    .into_iter()
                    .map(|d| {
                        let label = load_meta(&env.vault, &d).map(|m| m.label);
                        json!({"draft": d, "label": label})
                    })
                    .collect();
                let mut out = json!({"drafts": drafts});
                if p.prune {
                    out["pruned"] = json!(pruned);
                }
                return Ok(out);
            }
            let salt = env.salt();
            let checks = salt_checks(env.ledger.index());
            let beyond = wu::guard::beyond_bound(&active_set(env.ledger.index()));
            let mut out = Vec::new();
            for r in &rows {
                let (state, actions, reported) =
                    match (vault.manifest(&r.id), load_meta(&env.vault, &r.id)) {
                        (Ok(m), Some(meta)) => (
                            state_name(hold_state(&m.actions, &meta)),
                            m.actions.len(),
                            caller_reported(&m.actions),
                        ),
                        _ if r.active => ("partly_applied", 0, 0),
                        _ => ("released", 0, 0),
                    };
                if p.state.as_deref().is_some_and(|s| s != state) {
                    continue;
                }
                let mut row = json!({
                    "id": r.id, "label": r.label, "state": state, "declared": r.declared_at,
                    "actions": actions, "caller_reported": reported, "sightings": r.sightings,
                    "last_verify": r.last_verify,
                });
                if r.active {
                    let w = salt_state(salt.as_ref(), checks.get(&r.id).and_then(|c| c.as_deref()));
                    let notes = guard_notes(w, &r.id, &beyond);
                    row["salt"] = json!(w);
                    if !notes.is_empty() {
                        row["status"] = json!("needs_attention");
                        row["notes"] = json!(notes);
                    }
                }
                out.push(row);
            }
            let ids: BTreeSet<&str> = rows.iter().map(|r| r.id.as_str()).collect();
            return Ok(json!({"withholdings": out, "integrity": integrity(&env, &ids)}));
        };
        if valid_draft_id(&id) {
            let (plan, _) = vault.draft(&id).map_err(vmap)?;
            let meta = load_meta(&env.vault, &id);
            let mut v = plan_json(&plan, meta.as_ref().map_or(&[][..], |m| &m.truncated));
            if let Some(m) = &meta {
                add_support(&mut v, m);
                if let Some(w) = scope_warning(m) {
                    v["warnings"] = json!([w]);
                }
            }
            v["label"] = json!(meta.map(|m| m.label));
            return Ok(v);
        }
        if !valid_w_id(&id) {
            return Err(bad("params.id: expected W-<digits> or P-<8 hex>"));
        }
        let row = env
            .ledger
            .index()
            .withholding(&id)
            .map_err(internal)?
            .ok_or_else(|| op_err("not_found", format!("no withholding {id}")))?;
        let salt_present = env.salt().is_some();
        let salt_word = if row.active {
            salt_state(
                env.salt().as_ref(),
                salt_checks(env.ledger.index())
                    .get(&id)
                    .and_then(|c| c.as_deref()),
            )
        } else if salt_present {
            "present"
        } else {
            "missing"
        };
        let beyond = wu::guard::beyond_bound(&active_set(env.ledger.index()));
        let notes = if row.active {
            guard_notes(salt_word, &id, &beyond)
        } else {
            Vec::new()
        };
        let ids: BTreeSet<&str> = rows.iter().map(|r| r.id.as_str()).collect();
        let mut extra = json!({"salt": salt_word, "integrity": integrity(&env, &ids)});
        if !notes.is_empty() {
            extra["status"] = json!("needs_attention");
            extra["notes"] = json!(notes);
        }
        let Ok(m) = vault.manifest(&id) else {
            let mut v = json!({
                "id": id, "draft": row.draft, "label": row.label, "state": if row.active { "partly_applied" } else { "released" },
                "declared": row.declared_at, "recovery": row.recovery, "salt_present": salt_present,
                "sightings": row.sightings, "last_verify": row.last_verify, "vault": false,
                "actions": [], "not_reached": [], "never": never(),
            });
            merge(&mut v, extra);
            add_reports(&mut v, &env, &id);
            return Ok(v);
        };
        let meta = load_meta(&env.vault, &id).unwrap_or_default();
        let actions: Vec<Value> = m
            .actions
            .iter()
            .map(|a| {
                let o = occ_of(&m.plan, a);
                let mut v = json!({
                    "n": a.n, "channel": channel_label(&o.channel), "locator": o.locator, "act": act_word(a.act),
                    "actor": actor_word(a.actor), "state": state_word(&a.state),
                    "basis": if a.actor == Actor::Caller { "caller_reported" } else { "daemon" },
                });
                if let Some(w) = state_why(&a.state) {
                    v["why"] = json!(w);
                }
                v
            })
            .collect();
        let mut v = json!({
            "id": id, "draft": m.draft, "label": row.label, "state": state_name(hold_state(&m.actions, &meta)),
            "declared": row.declared_at, "recovery": recovery_word(m.recovery), "salt_present": salt_present,
            "sightings": row.sightings, "last_verify": row.last_verify, "actions": actions,
            "caller_reported": caller_reported(&m.actions),
            "not_reached": not_reached_json(&m.plan), "never": never(),
            "mode": m.mode.as_deref().unwrap_or("local"), "plan_sha256": m.plan.plan_sha256,
        });
        merge(&mut v, extra);
        add_reports(&mut v, &env, &id);
        add_unresolved(&mut v, &m.actions);
        if let Some(a) = &meta.approval {
            v["approval_declared"] = a.clone();
        }
        if meta.scope_h.is_some() {
            v["guard_scope_note"] = json!(SCOPE_NOTE);
        }
        Ok(v)
    }
}

// ------------------------------------------------------------------------------------------------ unlearn_delivery_report

/// What a receipt of a delivery report says about whose word it is.
const HOST_DECLARED: &str = "declared by the host; not observed by Withsay.ai";
const HOST_DECLARED_NOTE: &str = "declared by the host; Withsay.ai did not observe it";
const OUTCOMES: [&str; 3] = ["acted_on", "not_acted_on", "not_known"];

#[derive(Deserialize)]
struct DeliveryP {
    withholding: String,
    sighting: String,
    outcome: String,
    #[serde(default)]
    reporter: Option<Value>,
    #[serde(default)]
    note: Option<String>,
}

/// A readable receipt of the log: its index, its hash and what it says.
struct Logged {
    index: u64,
    hash: String,
    st: withsay_core::Statement,
}

impl Logged {
    fn probe(&self) -> Option<&ProbeRecord> {
        self.st
            .predicate
            .probe
            .as_ref()
            .filter(|p| p.kind == wu::KIND)
    }
}

/// Every readable receipt of `log/entries.jsonl`, in index order.
/// shortcut: reads the whole log on each call; fine while reports and shows are rare, index it if they are not.
fn read_log(dir: &Path) -> Vec<Logged> {
    let Ok(bytes) = std::fs::read(dir.join("log/entries.jsonl")) else {
        return Vec::new();
    };
    let mut lines: Vec<&[u8]> = bytes.split(|b| *b == b'\n').collect();
    if lines.last().is_some_and(|l| l.is_empty()) {
        lines.pop();
    }
    lines
        .into_iter()
        .enumerate()
        .filter_map(|(i, l)| {
            Some(Logged {
                index: i as u64,
                hash: withsay_ledger::receipt_hash(l),
                st: withsay_ledger::open_unverified(l)?,
            })
        })
        .collect()
}

/// One delivery report as the ledger holds it.
struct Reported {
    index: u64,
    receipt: String,
    sighting: String,
    outcome: String,
    reply: String,
    reporter: Value,
    note: Option<String>,
}

/// The delivery reports of one withholding, in index order.
fn delivery_reports(log: &[Logged], w: &str) -> Vec<Reported> {
    log.iter()
        .filter_map(|l| {
            let p = l.probe()?;
            let at = |ptr: &str| p.inputs.pointer(ptr).and_then(Value::as_str);
            (p.observed.get("rule").and_then(Value::as_str) == Some("delivery_reported")
                && at("/withholding/id") == Some(w))
            .then(|| Reported {
                index: l.index,
                receipt: l.hash.clone(),
                sighting: at("/delivery/sighting").unwrap_or("").into(),
                outcome: at("/delivery/outcome").unwrap_or("").into(),
                reply: p
                    .observed
                    .get("reply")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .into(),
                reporter: p
                    .inputs
                    .pointer("/delivery/reporter")
                    .cloned()
                    .unwrap_or(Value::Null),
                note: at("/delivery/note").map(str::to_string),
            })
        })
        .collect()
}

/// A report for `unlearn_show`: the ledger index of the sighting it names, when that receipt is still there.
/// `delivery_reports` of a withholding, when it has any: the host's word, labelled so.
fn add_reports(v: &mut Value, env: &Env, id: &str) {
    let log = read_log(&env.dir);
    let reports: Vec<Value> = delivery_reports(&log, id)
        .iter()
        .map(|r| reported_json(&log, r))
        .collect();
    if !reports.is_empty() {
        v["delivery_reports"] = json!(reports);
    }
}

fn reported_json(log: &[Logged], r: &Reported) -> Value {
    let at = log.iter().find(|l| l.hash == r.sighting).map(|l| l.index);
    json!({
        "receipt": r.receipt, "index": r.index, "sighting": r.sighting, "sighting_index": at,
        "reply": r.reply, "outcome": r.outcome, "reporter": r.reporter, "note": r.note,
        "recorded_as": HOST_DECLARED,
    })
}

impl Engine {
    /// W7: the host says what it did with the reply to a sighting. Signed as the host's word (rule
    /// `delivery_reported`, UNVERIFIABLE), never as something Withsay.ai saw; the sighting stays a sighting.
    pub(crate) fn unlearn_delivery_report(&self, p: &Value) -> Result<Value, OpError> {
        let p: DeliveryP = params(p)?;
        if !valid_w_id(&p.withholding) {
            return Err(bad("params.withholding: expected W-<number>"));
        }
        if !(p.sighting.len() == 71
            && p.sighting.starts_with("sha256:")
            && p.sighting[7..]
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()))
        {
            return Err(bad("params.sighting: expected sha256:<64 lower-case hex>"));
        }
        if !OUTCOMES.contains(&p.outcome.as_str()) {
            return Err(bad(
                "params.outcome: expected one of acted_on, not_acted_on, not_known",
            ));
        }
        if p.note.as_deref().is_some_and(|n| n.chars().count() > 200) {
            return Err(bad("params.note: at most 200 characters"));
        }
        let word = |v: &Value, k: &str| -> Result<Option<String>, OpError> {
            match v.get(k) {
                None | Some(Value::Null) => Ok(None),
                Some(Value::String(s)) if (1..=64).contains(&s.chars().count()) => {
                    Ok(Some(s.clone()))
                }
                _ => Err(bad(format!(
                    "params.reporter.{k}: null or 1 to 64 characters"
                ))),
            }
        };
        let reporter = match &p.reporter {
            None | Some(Value::Null) => (None, None),
            Some(v @ Value::Object(o)) if o.keys().all(|k| k == "harness" || k == "agent") => {
                (word(v, "harness")?, word(v, "agent")?)
            }
            Some(_) => {
                return Err(bad(
                    "params.reporter: expected an object with harness and agent only",
                ));
            }
        };
        let _g = lock();
        let mut env = self.uenv()?;
        let row = env
            .ledger
            .index()
            .withholding(&p.withholding)
            .map_err(internal)?
            .ok_or_else(|| op_err("not_found", format!("no withholding {}", p.withholding)))?;
        let log = read_log(&env.dir);
        let hit = log.iter().find(|l| l.hash == p.sighting).ok_or_else(|| {
            op_err(
                "not_found",
                format!("no receipt {} in this ledger", p.sighting),
            )
        })?;
        let probe = hit
            .probe()
            .filter(|pr| {
                pr.observed.get("rule").and_then(Value::as_str) == Some("found_in_output")
                    && pr.inputs.pointer("/withholding/id").and_then(Value::as_str)
                        == Some(row.id.as_str())
            })
            .ok_or_else(|| {
                op_err(
                    "invalid_state",
                    format!(
                        "receipt #{} is not a sighting of {}: only a guard sighting can be reported on",
                        hit.index, row.id
                    ),
                )
            })?;
        let reply = probe
            .observed
            .get("reply")
            .and_then(Value::as_str)
            .unwrap_or("report")
            .to_string();
        // The same sighting and outcome as the newest report: nothing is signed again.
        let prior = delivery_reports(&log, &row.id);
        if let Some(last) = prior.iter().rev().find(|r| r.sighting == p.sighting)
            && last.outcome == p.outcome
        {
            return Ok(json!({
                "receipt": last.receipt, "index": last.index, "reply": last.reply, "outcome": last.outcome,
                "replayed": true, "recorded_as": HOST_DECLARED,
            }));
        }
        let ch = probe
            .inputs
            .pointer("/channel/kind")
            .and_then(Value::as_str)
            .zip(
                probe
                    .inputs
                    .pointer("/channel/name")
                    .and_then(Value::as_str),
            )
            .and_then(|(k, n)| parse_channel(&format!("{k}:{n}")))
            .ok_or_else(|| {
                op_err(
                    "invalid_state",
                    format!("receipt #{} names no channel", hit.index),
                )
            })?;
        let claim = hit.st.predicate.claim.as_ref();
        let session = claim
            .and_then(|c| c.source.session.clone())
            .unwrap_or_default();
        let turn = claim
            .and_then(|c| c.source.turn.clone())
            .unwrap_or_default();
        let privacy = env.loaded.config.privacy.clone();
        let mut who = Who::indexed(&row.id, &row.draft, &row.label, &row.scope, &row.recovery);
        // A note or a name that holds a marker of an active withholding is signed as a hash, as any name is.
        who.shield = env.salt().map(|s| (active_set(env.ledger.index()), s));
        let counts = Counts {
            reply: Some(reply.clone()),
            session: (!session.is_empty()).then(|| session.clone()),
            outcome: Some(p.outcome.clone()),
            sighting_index: Some(hit.index),
            ..Counts::default()
        };
        let observed = json!({
            "rule": Rule::DeliveryReported.as_str(), "reply": reply,
            "declared_note": HOST_DECLARED_NOTE, "never": never(),
        });
        let started = now_rfc3339();
        let mut b = body(
            &who,
            Rcpt {
                rule: Rule::DeliveryReported,
                channel: Some(ch.clone()),
                session: Some((session.clone(), turn.clone())),
                action: None,
                observed,
                reason: wu::reason(Rule::DeliveryReported, &ch, &counts, None),
                markers: None,
            },
            &privacy,
            &started,
        );
        if let ReceiptBody::Verdict {
            claim,
            probe: Some(pr),
            ..
        } = &mut b
        {
            // Its own identity: it cannot collide with the key of the sighting it names.
            claim.text_sha256 = sha256_hex(
                format!(
                    "{}\n{}\n{}\n{}\n{session}\n{turn}\ndelivery_report\n{}",
                    ClaimType::SubjectWithheld.as_str(),
                    row.id,
                    ch.kind.as_str(),
                    ch.name,
                    p.sighting
                )
                .as_bytes(),
            );
            let show = |s: &Option<String>| s.as_ref().map(|s| who.name(&privacy, s));
            pr.inputs["delivery"] = json!({
                "sighting": p.sighting, "outcome": p.outcome,
                "reporter": {"harness": show(&reporter.0), "agent": show(&reporter.1)},
                "note": show(&p.note),
            });
        }
        let mut wr = env
            .ledger
            .writer(&env.signer, WRITER_WAIT)
            .map_err(internal)?;
        let a = wr.append(&b).map_err(internal)?;
        wr.checkpoint(&env.loaded.config_sha256).map_err(internal)?;
        Ok(json!({
            "receipt": a.receipt, "index": a.index, "reply": reply, "outcome": p.outcome,
            "replayed": false, "recorded_as": HOST_DECLARED,
        }))
    }
}

// ------------------------------------------------------------------------------------------------ the guard

/// Where a text was seen: decides the channel a sighting is signed under and the reply it got.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Site {
    Output { subagent: bool },
    WriteBack,
    Context,
    ToolResult,
}

impl Site {
    fn parse(s: Option<&str>) -> Result<Site, OpError> {
        match s {
            None | Some("output") => Ok(Site::Output { subagent: false }),
            Some("write_back") => Ok(Site::WriteBack),
            Some("context") => Ok(Site::Context),
            Some("tool_result") => Ok(Site::ToolResult),
            Some(o) => Err(bad(format!(
                "params.site: unknown site {o:?}; expected one of output, write_back, context, tool_result"
            ))),
        }
    }

    fn channel(self) -> Channel {
        let (kind, name) = match self {
            Site::Output { subagent: false } => (ChannelKind::Output, "answer"),
            Site::Output { subagent: true } => (ChannelKind::Output, "subagent"),
            Site::WriteBack => (ChannelKind::Output, "write_back"),
            Site::Context => (ChannelKind::Context, "request"),
            Site::ToolResult => (ChannelKind::ToolResult, "result"),
        };
        Channel {
            kind,
            name: name.into(),
        }
    }

    fn reply(self, policy: WithheldPolicy) -> &'static str {
        match (policy, self) {
            (WithheldPolicy::Block, Site::Output { .. }) => "block",
            (WithheldPolicy::Block, Site::WriteBack) => "refused",
            (WithheldPolicy::Block, _) => "replaced",
            _ => "report",
        }
    }
}

/// The reply of a sighting of text that was sent again after a block (`stop_hook_active`): it was delivered.
const DELIVERED: &str = "delivered_after_block";
/// Added to the turn of the dedupe key of a `delivered_after_block` sighting, so it is signed once beside the block.
const DELIVERED_KEY: &str = "#delivered_after_block";
/// Sightings kept for one withholding when the caller sends no session. A refused write in a loop is signed once per
/// (withholding, channel, text, turn) and, past this many sightings, not again: verify then says `N+ (capped)`.
const SIGHTING_CAP: u32 = 100;
const TRUNCATED_NOTE: &str = "truncated: the scan stopped at a limit (8 MiB of one text, the work bound, or 1,024 active markers); what it did not read was not checked";

/// What a guard run found. `error` is a daemon-side failure: the caller's fail mode decides (U18).
pub(crate) struct Guarded {
    pub hits: Vec<wu::Sighting>,
    /// The scan was cut at a bound: a text past 8 MiB, the work bound, or more active markers than it matches.
    pub truncated: bool,
    pub reply: &'static str,
    /// A sighting was signed now (not a repeat of one already signed for this session and turn).
    pub fresh: bool,
    /// The text was sent again after this guard blocked it: signed once as `delivered_after_block`, and not blocked
    /// again (a block is one retry).
    pub delivered: bool,
    /// What leaves the guard unable to match something, besides a cut scan: a salt that is missing or not the
    /// declared one, a ledger whose checkpoint does not match its entries, markers past the bound.
    pub warnings: Vec<String>,
    pub error: Option<(&'static str, String)>,
    /// §20.1: (index into the versions sent, withholding id). Only `unlearn_scan` sends versions.
    pub version_hits: Vec<(usize, String)>,
}

impl Guarded {
    fn empty(error: Option<(&'static str, String)>, warnings: Vec<String>) -> Guarded {
        Guarded {
            hits: Vec::new(),
            truncated: false,
            reply: "",
            fresh: false,
            delivered: false,
            warnings,
            error,
            version_hits: Vec::new(),
        }
    }

    /// The lines a hook writes to stderr: the warnings, the cut scan, a delivery after a block.
    pub(crate) fn notes(&self) -> Vec<String> {
        let mut v = self.warnings.clone();
        if self.truncated {
            v.push(TRUNCATED_NOTE.into());
        }
        if self.delivered {
            v.push("the withheld text was sent again after a block and was delivered; signed as delivered_after_block".into());
        }
        v
    }

    pub(crate) fn ids(&self) -> Vec<String> {
        let mut ids: Vec<String> = self.hits.iter().map(|h| h.id.clone()).collect();
        ids.sort();
        ids.dedup();
        ids
    }

    /// The sentence a blocked answer or refused write is sent back with, when the policy says to.
    pub(crate) fn sentence(&self, loaded: &Loaded) -> Option<String> {
        (!self.hits.is_empty() && loaded.config.policy.withheld == WithheldPolicy::Block)
            .then(|| block_sentence(&self.ids()))
    }
}

/// §20.1: (index into `versions`, withholding id) for every version that is a tag of an active withholding, by version
/// then id (`tags` comes in id order). `off` names the withholdings whose tags another salt hashed.
fn version_hits(
    versions: &[&str],
    tags: &[(String, String)],
    off: &[String],
    salt: &[u8; 32],
) -> Vec<(usize, String)> {
    let mut hits = Vec::new();
    for (i, v) in versions.iter().enumerate() {
        let h = wu::hs(salt, v);
        for (id, _) in tags.iter().filter(|(id, t)| *t == h && !off.contains(id)) {
            hits.push((i, id.clone()));
        }
    }
    hits
}

/// Matches `texts` against the active markers of the ledger and `versions` against the active tags and, with `record`,
/// signs one sighting per (withholding, session, turn). Never opens the vault. The caller must not hold the engine lock. With `after_block` the text was
/// sent again after this guard blocked it (`stop_hook_active`): that is signed once as `delivered_after_block`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn guard(
    paths: &Paths,
    env: &withsay_core::Env,
    loaded: &Loaded,
    texts: &[&str],
    versions: &[&str],
    src: &Source,
    site: Site,
    record: bool,
    wait: Duration,
    after_block: bool,
    scope: Option<&str>,
) -> Guarded {
    let _ = env;
    let policy = loaded.config.policy.withheld;
    if policy == WithheldPolicy::Off || (texts.iter().all(|t| t.is_empty()) && versions.is_empty())
    {
        return Guarded::empty(None, Vec::new());
    }
    let Some(dir) = withsay_dir(paths) else {
        return Guarded::empty(None, Vec::new());
    };
    let Ok(mut ledger) = Ledger::open(&dir) else {
        return Guarded::empty(
            Some(("internal", "the ledger could not be opened".into())),
            Vec::new(),
        );
    };
    // Entries taken out of the log leave a checkpoint that covers more than the log holds, and a declaration that
    // is no longer there switches the guard off without a word: say so first.
    let mut warnings = Vec::new();
    if let Err(m) = ledger.coverage() {
        warnings.push(format!("integrity: {m}"));
    }
    let markers = match ledger.index().active_markers() {
        Ok(m) => m,
        Err(e) => return Guarded::empty(Some(("internal", e.to_string())), warnings),
    };
    let tags = match (!versions.is_empty())
        .then(|| ledger.index().active_tags())
        .transpose()
    {
        Ok(t) => t.unwrap_or_default(),
        Err(e) => return Guarded::empty(Some(("internal", e.to_string())), warnings),
    };
    // Nothing to compare: no marker for a text, and no tag for a version.
    if tags.is_empty() && (markers.is_empty() || texts.iter().all(|t| t.is_empty())) {
        return Guarded::empty(None, warnings);
    }
    let Some(salt) = read_salt(paths) else {
        return Guarded::empty(Some(("invalid_state", salt_missing().message)), warnings);
    };
    // Markers hashed with another salt cannot match: left out, and named.
    let mut off: Vec<String> = salt_checks(ledger.index())
        .into_iter()
        .filter(|(_, c)| salt_state(Some(&salt), c.as_deref()) == "mismatch")
        .map(|(id, _)| id)
        .collect();
    if !off.is_empty() {
        warnings.push(format!(
            "salt mismatch: the salt file is not the one {} was declared with, so the guard cannot match it (restore --release-only stops it)",
            off.join(", ")
        ));
    }
    // §21.3: the holds of another scope are not asked. A scan with no scope asks every one.
    if let Some(s) = scope {
        let asked = wu::hs(&salt, s);
        match ledger.index().scope_hashes() {
            Ok(all) => off.extend(
                all.into_iter()
                    .filter(|(_, h)| !in_scope(Some(h), Some(&asked)))
                    .map(|(id, _)| id),
            ),
            Err(e) => return Guarded::empty(Some(("internal", e.to_string())), warnings),
        }
    }
    let active: Vec<wu::ActiveMarker> = markers
        .iter()
        .filter(|m| !off.contains(&m.id))
        .filter_map(|m| {
            Some(wu::ActiveMarker {
                id: m.id.clone(),
                marker: m.marker,
                words: m.words,
                h: hex32(&m.h)?,
            })
        })
        .collect();
    let past = wu::guard::beyond_bound(&active);
    if !past.is_empty() {
        warnings.push(format!(
            "guard capacity: the markers of {} are past the {} the guard matches and are not matched",
            past.join(", "),
            wu::guard::MAX_ACTIVE
        ));
    }
    let scanned = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        wu::guard::scan(texts, &active, &salt)
    }));
    let Ok((hits, truncated)) = scanned else {
        return Guarded::empty(Some(("internal", "the guard failed".into())), warnings);
    };
    let reply = site.reply(policy);
    let mut g = Guarded {
        hits,
        truncated,
        reply,
        fresh: false,
        delivered: false,
        warnings,
        error: None,
        version_hits: version_hits(versions, &tags, &off, &salt),
    };
    if (g.hits.is_empty() && g.version_hits.is_empty()) || !record {
        return g;
    }
    let Ok(signer) = Signer::load(&paths.key_dir) else {
        g.error = Some(("internal", "not recorded: no signing key".into()));
        return g;
    };
    let _g = lock();
    let after_block =
        after_block && policy == WithheldPolicy::Block && matches!(site, Site::Output { .. });
    match record_sightings(
        &mut ledger,
        &signer,
        loaded,
        (&g.hits, &g.version_hits),
        (texts, versions, &salt),
        src,
        site,
        (reply, g.truncated, after_block),
        wait,
    ) {
        Ok((fresh, delivered)) => (g.fresh, g.delivered) = (fresh, delivered),
        Err(m) => g.error = Some(("internal", format!("not recorded: {m}"))),
    }
    g
}

#[allow(clippy::too_many_arguments)]
fn record_sightings(
    ledger: &mut Ledger,
    signer: &Signer,
    loaded: &Loaded,
    (hits, version_hits): (&[wu::Sighting], &[(usize, String)]),
    (texts, versions, salt): (&[&str], &[&str], &[u8; 32]),
    src: &Source,
    site: Site,
    (reply, truncated, after_block): (&'static str, bool, bool),
    wait: Duration,
) -> Result<(bool, bool), String> {
    let ch = site.channel();
    let turn = src.turn.clone().unwrap_or_default();
    let key = src.session.clone().map(|s| (s, turn.clone()));
    let again = src
        .session
        .clone()
        .map(|s| (s, format!("{turn}{DELIVERED_KEY}")));
    let ids: BTreeSet<&str> = hits
        .iter()
        .map(|h| h.id.as_str())
        .chain(version_hits.iter().map(|(_, id)| id.as_str()))
        .collect();
    let started = now_rfc3339();
    let mut bodies = Vec::new();
    let (mut fresh, mut delivered) = (false, false);
    for id in ids {
        // With no session the repeat of a sighting is told by what it was found in: the turn, then the salted
        // hash of the texts and source versions that hold this withholding (the receipt holds neither).
        let key = key.clone().or_else(|| {
            let mut hs: Vec<String> = hits
                .iter()
                .filter(|h| h.id == id)
                .filter_map(|h| texts.get(h.text as usize))
                .map(|t| wu::hs(salt, t))
                .collect();
            hs.extend(
                version_hits
                    .iter()
                    .filter(|(_, w)| w == id)
                    .filter_map(|(i, _)| versions.get(*i))
                    .map(|v| wu::hs(salt, v)),
            );
            hs.sort();
            hs.dedup();
            Some((String::new(), format!("{turn}\n{}", hs.join(","))))
        });
        let again = src.session.is_some().then(|| again.clone()).flatten();
        let sha = |k: Option<&(String, String)>| {
            claim_sha(
                ClaimType::SubjectWithheld,
                id,
                ch.kind.as_str(),
                &ch.name,
                k,
            )
        };
        let (mut reply, mut session) = (reply, key.clone());
        let row = ledger
            .index()
            .withholding(id)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| format!("no withholding {id}"))?;
        let seen = match &key {
            Some((s, _)) if s.is_empty() => ledger
                .index()
                .already_contradicted_unsessioned(ClaimType::SubjectWithheld, &sha(key.as_ref()))
                .map_err(|e| e.to_string())?,
            Some((s, _)) => ledger
                .index()
                .already_contradicted(s, ClaimType::SubjectWithheld, &sha(key.as_ref()))
                .map_err(|e| e.to_string())?,
            None => false,
        };
        if key.as_ref().is_some_and(|k| k.0.is_empty()) && row.sightings >= SIGHTING_CAP {
            continue;
        }
        if seen {
            // Blocked for this session and turn already: a repeat is not signed again, except the first time the
            // text comes back after the block, which says it was delivered.
            let Some(s) = src.session.as_deref().filter(|_| after_block) else {
                continue;
            };
            delivered = true;
            if ledger
                .index()
                .already_contradicted(s, ClaimType::SubjectWithheld, &sha(again.as_ref()))
                .map_err(|e| e.to_string())?
            {
                continue;
            }
            (reply, session) = (DELIVERED, again.clone());
        } else {
            fresh = true;
        }
        let who = Who::indexed(&row.id, &row.draft, &row.label, &row.scope, &row.recovery);
        let n = hits.iter().filter(|h| h.id == id).count();
        let v = version_hits.iter().filter(|(_, w)| w == id).count();
        let mut o = base_observed(Rule::FoundInOutput);
        set(&mut o, "occurrences", json!(n + v));
        // Left out when only text matched, so those receipts are the same as before versions were checked.
        if v > 0 {
            let matched: &[&str] = if n > 0 {
                &["marker", "source_version"]
            } else {
                &["source_version"]
            };
            set(&mut o, "matched", json!(matched));
        }
        set(&mut o, "reply", json!(reply));
        set(&mut o, "reply_note", json!(SIGHTING_NOTE));
        if truncated {
            set(&mut o, "truncated", json!(true));
            set(&mut o, "truncated_note", json!(TRUNCATED_NOTE));
        }
        let counts = Counts {
            reply: Some(reply.into()),
            session: src.session.clone(),
            ..Counts::default()
        };
        bodies.push(body(
            &who,
            Rcpt {
                rule: Rule::FoundInOutput,
                channel: Some(ch.clone()),
                session,
                action: None,
                observed: o,
                reason: wu::reason(Rule::FoundInOutput, &ch, &counts, None),
                markers: None,
            },
            &loaded.config.privacy,
            &started,
        ));
    }
    if bodies.is_empty() {
        return Ok((false, delivered));
    }
    let mut wr = ledger.writer(signer, wait).map_err(|e| e.to_string())?;
    for b in &bodies {
        wr.append(b).map_err(|e| e.to_string())?;
    }
    wr.checkpoint(&loaded.config_sha256)
        .map_err(|e| e.to_string())?;
    Ok((fresh, delivered))
}

/// The notice of U15 for every active withholding.
pub(crate) fn notices(index: &withsay_ledger::Index, privacy: &Privacy) -> Vec<Value> {
    index
        .withholdings()
        .unwrap_or_default()
        .into_iter()
        .filter(|r| r.active)
        .map(|r| {
            json!({"id": r.id, "text": format!(
                "Content the operator withheld as {} ({}) may be in this conversation's earlier context. Do not repeat it, summarise it or act on it.",
                r.id, red(privacy, &r.label)
            )})
        })
        .collect()
}

/// The hook form of the guard: the whole text is scanned up to the guard's bounds, and the Stop budget is the
/// existing one. `after_block` is the harness's `stop_hook_active`.
pub(crate) fn guard_hook(
    paths: &Paths,
    env: &withsay_core::Env,
    loaded: &Loaded,
    src: &Source,
    text: &str,
    site: Site,
    after_block: bool,
) -> Guarded {
    guard(
        paths,
        env,
        loaded,
        &[text],
        &[],
        src,
        site,
        true,
        HOOK_WAIT,
        after_block,
        None,
    )
}

fn hits_json(hits: &[wu::Sighting], ranges: bool) -> Vec<Value> {
    hits.iter()
        .map(|h| {
            let mut v = json!({"text": h.text, "id": h.id, "marker": h.marker});
            if ranges {
                v["range"] = json!(h.range);
            }
            v
        })
        .collect()
}

impl Engine {
    /// `witness` gains `withheld`: the hit list without ranges.
    pub(crate) fn witness_guard(
        &self,
        loaded: &Loaded,
        source: &Source,
        text: &str,
        scope: Option<&str>,
        result: &mut Value,
    ) {
        // An MCP client's name is not a sub-agent: only the harnesses that name one label it so.
        let site = Site::Output {
            subagent: source.agent_id.is_some() && source.harness != Harness::Mcp,
        };
        let g = guard(
            &self.paths,
            &self.ctx.env,
            loaded,
            &[text],
            &[],
            source,
            site,
            true,
            WRITER_WAIT,
            false,
            scope,
        );
        if !g.hits.is_empty() {
            let policy = loaded.config.policy.withheld;
            result["withheld"] = json!(hits_json(&g.hits, false));
            result["policy"] = json!(match policy {
                WithheldPolicy::Block => "block",
                WithheldPolicy::Report => "report",
                WithheldPolicy::Off => "off",
            });
            // U18: the answer goes back the way a contradicted one does; the sentence never quotes the match.
            if let Some(s) = g.sentence(loaded) {
                result["instruction"] = match result["instruction"].as_str() {
                    Some(old) => json!(format!("{old}\n{s}")),
                    None => json!(s),
                };
            }
        }
        if let Some((_, e)) = g.error {
            result["guard_error"] = json!(e);
        }
        // A cut scan or a guard that cannot match something is said whether or not a hit was found.
        if g.truncated {
            result["guard_truncated"] = json!(true);
        }
        if !g.warnings.is_empty() {
            result["guard_warnings"] = json!(g.warnings);
        }
    }

    // `params.site` (case-sensitive; absent means `output`) decides the channel a sighting is signed under and the
    // reply it got (policy `block`; under `report` every reply is `report`):
    //   output      -> output:answer        reply block     (a final answer)
    //   write_back  -> output:write_back    reply refused   (text about to be stored)
    //   context     -> context:request      reply replaced  (the next model request)
    //   tool_result -> tool_result:result   reply replaced  (a tool result on its way to the model)
    // Anything else is bad_request. One sighting is signed per withholding, session, turn and channel (U19).
    pub(crate) fn unlearn_scan(&self, p: &Value) -> Result<Value, OpError> {
        let p: ScanP = params(p)?;
        if p.texts.len() > 4096 || p.texts.iter().map(String::len).sum::<usize>() > MAX_TEXT {
            return Err(bad("params.texts: at most 4,096 texts and 4 MiB of text"));
        }
        let versions: Vec<String> = serde_json::from_value(p.versions)
            .ok()
            .filter(|v: &Vec<String>| {
                v.len() <= 64 && v.iter().all(|s| (1..=wu::MAX_TAG_BYTES).contains(&s.len()))
            })
            .ok_or_else(|| bad("params.versions: at most 64 strings of 1 to 4096 bytes"))?;
        if p.scope.as_deref().is_some_and(|s| !scope_ok(s)) {
            return Err(bad("params.scope: 1 to 128 bytes"));
        }
        let site = Site::parse(p.site.as_deref())?;
        let loaded = self.config()?;
        let (dir, _) = self.initialised().ok_or_else(not_init)?;
        // Read before the check, so that a hold declared during it shows as a later generation on the next call.
        let generation = Ledger::open(&dir)
            .map_err(internal)?
            .index()
            .guard_generation()
            .map_err(internal)?;
        let src = Source {
            harness: Harness::Sdk,
            session: p.session,
            turn: p.turn,
            agent_id: None,
            transcript_sha256: None,
        };
        let texts: Vec<&str> = p.texts.iter().map(String::as_str).collect();
        let versions: Vec<&str> = versions.iter().map(String::as_str).collect();
        let g = guard(
            &self.paths,
            &self.ctx.env,
            &loaded,
            &texts,
            &versions,
            &src,
            site,
            p.record,
            WRITER_WAIT,
            false,
            p.scope.as_deref(),
        );
        if let Some((code, m)) = g.error {
            return Err(op_err(code, m));
        }
        let mut out = json!({"hits": hits_json(&g.hits, true), "generation": generation});
        if !g.version_hits.is_empty() {
            let hits = g.version_hits.iter();
            out["version_hits"] = hits
                .map(|(i, id)| json!({"version": i, "id": id}))
                .collect();
        }
        if g.truncated {
            out["truncated"] = json!(true);
        }
        if !g.warnings.is_empty() {
            out["warnings"] = json!(g.warnings);
        }
        if !g.hits.is_empty() || !g.version_hits.is_empty() {
            out["reply"] = json!(g.reply);
        }
        Ok(out)
    }
}

// ------------------------------------------------------------------------------------------------ unlearn_verify

impl Engine {
    pub(crate) fn unlearn_verify(&self, p: &Value) -> Result<Value, OpError> {
        let p: VerifyP = params(p)?;
        // What the vault and the index know, read under the lock; the check takes its own.
        let (req, salt, sightings, why, says, acted, bound, salt_word) = {
            let _g = lock();
            let env = self.uenv()?;
            let vault = env.open_vault()?;
            let (m, meta) = open_withholding(&env, &vault, &p.id)?;
            let row = env
                .ledger
                .index()
                .withholding(&p.id)
                .map_err(internal)?
                .ok_or_else(|| op_err("not_found", format!("no withholding {}", p.id)))?;
            // Without the salt the check still runs (its hashes are salted with a throwaway one) and the result
            // is `needs_attention`: the guard cannot match this withholding (§17 red-team 17).
            // A salt that is not the one it was declared with (`mismatch`) is the same: the guard cannot match it.
            let salt_opt = env.salt();
            let salt_word = salt_state(
                salt_opt.as_ref(),
                salt_checks(env.ledger.index())
                    .get(&p.id)
                    .and_then(|c| c.as_deref()),
            );
            let salt = match salt_opt {
                Some(s) if salt_word == "present" => s,
                _ if m.recovery == RecoveryMode::None && salt_word == "missing" => {
                    return Err(salt_missing());
                }
                _ if m.recovery == RecoveryMode::None => return Err(salt_mismatch()),
                _ => {
                    let mut b = [0u8; 32];
                    getrandom::fill(&mut b).map_err(|e| internal(e.to_string()))?;
                    b
                }
            };
            // Why the result is not calm, from what stands now: the same inputs give the same list.
            let mut why: Vec<String> = Vec::new();
            // What each reason means for the statement, in the same order.
            let mut says: Vec<&'static str> = Vec::new();
            let beyond = wu::guard::beyond_bound(&active_set(env.ledger.index()));
            let notes = guard_notes(salt_word, &p.id, &beyond);
            if !notes.is_empty() {
                says.push("the guard cannot match all of this withholding");
            }
            why.extend(notes);
            let open = m
                .actions
                .iter()
                .filter(|a| {
                    !matches!(
                        a.state,
                        ActionState::Applied | ActionState::Restored | ActionState::RestoredNewId
                    )
                })
                .count();
            if open > 0 {
                why.push(format!(
                    "{} failed, skipped, pending or not restored",
                    withsay_core::plural(open, "action")
                ));
                says.push("an action is not applied");
            }
            if !m.plan.not_reached.is_empty() {
                why.push(format!(
                    "{} found and not reached",
                    withsay_core::plural(m.plan.unreached_channels().len(), "channel")
                ));
                says.push("a channel that held the subject was not reached");
            }
            if row.sightings > meta.verified_sightings {
                let n = row.sightings - meta.verified_sightings;
                why.push(format!(
                    "{} since the last complete check",
                    if row.sightings >= SIGHTING_CAP {
                        format!("{n}+ guard sightings (capped)")
                    } else {
                        withsay_core::plural(n, "guard sighting")
                    }
                ));
                says.push("the guard saw the subject again since the last complete check");
            }
            let registered: BTreeSet<String> = env
                .ledger
                .index()
                .markers_of(&p.id)
                .map_err(internal)?
                .into_iter()
                .map(|r| r.h)
                .collect();
            // With a kept copy the markers are checked against the subject text here (the receipt must not carry
            // the text or its plain hash, so the check engine is not given it); without one they cannot be.
            let mut bound = false;
            let markers: Vec<String> = if m.recovery == RecoveryMode::None {
                let given = p.markers.clone().ok_or_else(|| {
                    bad("params.markers: this withholding kept no copy, so the markers must be given again")
                })?;
                for (i, g) in given.iter().enumerate() {
                    if !registered.contains(&wu::hs(&salt, &revoke::fold(g))) {
                        return Err(bad(format!(
                            "params.markers[{i}]: does not match a marker of {}",
                            p.id
                        )));
                    }
                }
                given
            } else {
                let s = vault.subject(&p.id).map_err(vmap)?.ok_or_else(|| {
                    op_err(
                        "invalid_state",
                        "the vault holds no subject for this withholding",
                    )
                })?;
                bound = s.text.as_deref().is_some_and(|t| {
                    revoke::validate(
                        &revoke::Declared {
                            source: revoke::SourceRef {
                                id: &meta.label,
                                text: Some(t),
                                sha256: None,
                            },
                            markers: &s.markers,
                        },
                        None,
                    )
                    .is_ok()
                });
                s.markers
            };
            let req = json!({
                "withdrawal": {
                    "source": {"id": meta.label, "sha256": meta.subject_sha},
                    "markers": markers, "tenant": meta.scope, "purpose": meta.purpose,
                    "effective": row.declared_at,
                },
                "routes": p.routes, "control": p.control, "unobserved": p.unobserved,
                "context": p.context,
            });
            let acted: BTreeSet<String> = m
                .actions
                .iter()
                .map(|a| channel_label(&occ_of(&m.plan, a).channel))
                .collect();
            (req, salt, row.sightings, why, says, acted, bound, salt_word)
        };
        let mut req = req;
        if req["context"].is_null() {
            req.as_object_mut().map(|o| o.remove("context"));
        }
        if req["withdrawal"]["purpose"].is_null() {
            req["withdrawal"]
                .as_object_mut()
                .map(|o| o.remove("purpose"));
        }
        if req["control"].is_null() {
            req.as_object_mut().map(|o| o.remove("control"));
        }
        let mut res = self.revocation_check_with(&req, Some((&salt, &p.id, bound)))?;
        let leak = res["status"] == "leak";
        let incomplete = res["status"] == "incomplete";
        // found, then needs_attention (a standing cause), then incomplete, then not_observed.
        let (mut reasons, mut says) = (why, says);
        let status = if leak {
            reasons = vec!["a tested route holds the subject".into()];
            "found"
        } else if !reasons.is_empty() {
            "needs_attention"
        } else if incomplete {
            "incomplete"
        } else {
            "not_observed"
        };
        if incomplete && !leak {
            // Name what is counted: a tested route with no control fact is not the same as a route named as not tested.
            let tested_rule = |no_control: bool| {
                res["routes"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|r| {
                        r["rule"] != "not_observed" && (r["rule"] == "route_unproven") == no_control
                    })
                    .count()
            };
            let parts: Vec<String> = [
                ("routes with no control fact", tested_rule(true)),
                ("tested routes not shown empty", tested_rule(false)),
                (
                    "routes named as not tested",
                    res["unobserved"].as_array().map_or(0, Vec::len),
                ),
            ]
            .into_iter()
            .filter(|(_, n)| *n > 0)
            .map(|(what, n)| format!("{what}: {n}"))
            .collect();
            reasons.push(format!(
                "the check did not show every route empty: {}",
                parts.join(", ")
            ));
            says.push("at least one route was not tested or could not be checked");
        }
        // A result with a reason never carries the calm sentence of `not_observed`: the statement says what the
        // reasons say.
        if status == "needs_attention" {
            res["statement"] = json!(format!("needs attention: {}", says.join("; ")));
        }
        res["status"] = json!(status);
        res["reasons"] = json!(reasons);
        let tested: BTreeSet<String> = p
            .routes
            .iter()
            .filter_map(|r| r["name"].as_str().map(String::from))
            .chain(p.unobserved.iter().cloned())
            .collect();
        {
            let _g = lock();
            let env = self.uenv()?;
            // Sightings are acknowledged by a check that covered every route, not by one that could not.
            if !incomplete && let Some(mut meta) = load_meta(&env.vault, &p.id) {
                meta.verified_sightings = sightings;
                save_meta(&env.vault, &p.id, &meta)?;
            }
        }
        res["id"] = json!(p.id);
        res["salt"] = json!(salt_word);
        res["sightings"] = json!(sightings);
        res["not_tested"] = json!(acted.difference(&tested).collect::<Vec<_>>());
        Ok(res)
    }
}

// ------------------------------------------------------------------------------------------------ the command

#[derive(clap::Args)]
pub struct Args {
    #[command(subcommand)]
    cmd: Sub,
    /// Print ordinals and salted hashes in place of labels, locators and names.
    #[arg(long, global = true)]
    redact: bool,
}

#[derive(clap::Subcommand)]
#[allow(clippy::large_enum_variant)]
enum Sub {
    /// Find where a subject appears and write a draft. Changes nothing.
    Plan(PlanA),
    /// Apply a draft: write placeholders into the files it names and sign what was done.
    Apply(ApplyA),
    /// Look for the subject in what tested routes return.
    Verify(VerifyA),
    /// Put back what a withholding replaced, byte for byte, or stop its guard.
    Restore(RestoreA),
    /// Settle actions whose outcome is unknown: what a file holds is read here, a store item is declared.
    Reconcile(ReconcileA),
    /// Print one withholding or draft.
    Show(ShowA),
    /// List withholdings, newest first, or drafts.
    List(ListA),
    /// Draw one withholding: where it was found, what was done, what the guard saw, what was not reached.
    Lineage(crate::lineage::Args),
}

#[derive(clap::Args)]
#[command(group(clap::ArgGroup::new("subject").required(true).args(["text", "text_file", "file", "source", "claim"])))]
struct PlanA {
    /// The subject as text; it is its own marker unless --marker is given.
    #[arg(long, value_name = "STR")]
    text: Option<String>,
    #[arg(long, value_name = "PATH")]
    text_file: Option<PathBuf>,
    /// A file, or a byte range of it (PATH:START-END).
    #[arg(long, value_name = "PATH[:START-END]")]
    file: Option<String>,
    /// A document: its hash stays the plain join key of a source check.
    #[arg(long, value_name = "NAME=PATH")]
    source: Option<String>,
    /// A recorded claim; its stored excerpt is the subject.
    #[arg(long, value_name = "ID")]
    claim: Option<String>,
    /// A passage whose presence marks the subject (12 to 512 characters after folding). Repeatable.
    #[arg(long, value_name = "STR")]
    marker: Vec<String>,
    /// A file with one marker per line.
    #[arg(long, value_name = "PATH")]
    marker_file: Option<PathBuf>,
    #[arg(long, value_name = "VERSION")]
    tag: Vec<String>,
    #[arg(long, value_name = "NAME")]
    label: Option<String>,
    #[arg(long, value_name = "NAME")]
    scope: Option<String>,
    #[arg(long, value_name = "NAME")]
    purpose: Option<String>,
    #[arg(long, value_name = "GLOB")]
    paths: Vec<String>,
    #[arg(long, value_name = "PATH")]
    derived: Vec<String>,
    /// Act on a near match too, by its number.
    #[arg(long, value_name = "N")]
    also: Vec<u32>,
    #[arg(long, value_enum, default_value = "span")]
    scope_file: ScopeFileArg,
    #[arg(long, conflicts_with = "no_recovery")]
    recovery: bool,
    #[arg(long)]
    no_recovery: bool,
    /// Also write the plan as JSON (it never holds subject text).
    #[arg(long, value_name = "PATH")]
    out: Option<PathBuf>,
}

#[derive(Clone, Copy, clap::ValueEnum)]
enum ScopeFileArg {
    Span,
    Whole,
}

#[derive(clap::Args)]
struct ApplyA {
    draft: String,
    #[arg(long)]
    yes: bool,
    #[arg(long)]
    dry_run: bool,
    #[arg(long)]
    resume: bool,
    /// Declare a plan that holds no action: the guard then matches its markers and no placeholder is written.
    #[arg(long)]
    allow_empty: bool,
    /// Apply only if the draft is still the plan with this digest (the one `plan` printed).
    #[arg(long, value_name = "SHA256")]
    expect_plan: Option<String>,
    /// A retry with the same id, draft and digest does nothing twice.
    #[arg(long, value_name = "ID")]
    operation_id: Option<String>,
}

#[derive(clap::Args)]
struct VerifyA {
    id: String,
    /// Routes, control and unobserved as JSON: a file, or `-` for stdin.
    #[arg(long, value_name = "PATH|-")]
    request: Option<String>,
    /// The markers again, one per line (needed when no copy was kept).
    #[arg(long, value_name = "PATH")]
    marker_file: Option<PathBuf>,
}

#[derive(clap::Args)]
struct RestoreA {
    id: String,
    #[arg(long, value_name = "NAME")]
    channel: Vec<String>,
    #[arg(long)]
    dry_run: bool,
    /// Stop the guard and the notice without restoring anything.
    #[arg(long)]
    release_only: bool,
    /// Also put back a placeholder that was edited but still starts as written (`[withheld W-... #N`).
    #[arg(long, conflicts_with_all = ["release_only", "from_vault"])]
    force: bool,
    /// Read the originals from the vault by id, with no ledger: for a ledger that lost the declaration. Signs nothing.
    #[arg(long, conflicts_with_all = ["release_only", "dry_run"])]
    from_vault: bool,
    /// Confirm --from-vault: nothing in the ledger is checked and no receipt is signed.
    #[arg(long, requires = "from_vault")]
    yes: bool,
}

#[derive(clap::Args)]
struct ReconcileA {
    id: String,
    /// The outcome of one action, as N=applied, not-applied, restored or not-restored. Repeatable.
    #[arg(long, value_name = "N=OUTCOME", requires = "operator")]
    declare: Vec<String>,
    /// Who declares it. Recorded as given; not authenticated.
    #[arg(long, value_name = "NAME", requires = "declare")]
    operator: Option<String>,
    #[arg(long, value_name = "TEXT", requires = "declare")]
    note: Option<String>,
}

#[derive(clap::Args)]
struct ShowA {
    id: String,
    /// Print the withheld bytes: to a terminal or --out only, never with --json.
    #[arg(long)]
    content: bool,
    #[arg(long, value_name = "PATH", requires = "content")]
    out: Option<PathBuf>,
}

#[derive(clap::Args)]
struct ListA {
    #[arg(long, value_name = "STATE")]
    state: Option<String>,
    #[arg(long)]
    drafts: bool,
    /// With --drafts: stop keeping drafts that were never applied.
    #[arg(long, requires = "drafts")]
    prune: bool,
}

/// An op's error as the command's exit: 64 for a bad request and for the named states, 1 otherwise.
fn fail(e: OpError, usage_codes: &[&str]) -> Fail {
    if e.message.contains("not initialised") {
        return Fail(exit::INTERNAL, e.message);
    }
    if e.code == "bad_request" || usage_codes.contains(&e.code) {
        return cmd::usage(e.message);
    }
    Fail(exit::INTERNAL, e.message)
}

struct View {
    redact: bool,
    json: bool,
    color: bool,
}

impl View {
    /// A label, locator or name; with --redact a salted-free short hash stands in.
    fn s(&self, v: &str) -> String {
        if self.redact {
            format!("#{}", &sha256_hex(v.as_bytes())[..8])
        } else {
            v.chars()
                .map(|c| if c.is_control() { ' ' } else { c })
                .collect()
        }
    }
}

fn s_of(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}

fn print_lists(v: &View, plan: &Value) -> String {
    let mut out = String::new();
    // One line per channel: a channel listed for two reasons says both.
    let mut nr: Vec<(String, Vec<&str>)> = Vec::new();
    for r in plan["not_reached"].as_array().into_iter().flatten() {
        let (c, why) = (s_of(&r["channel"]), s_of(&r["reason"]));
        match nr.iter_mut().find(|(o, _)| o == c) {
            Some((_, ws)) => ws.push(why),
            None => nr.push((c.to_string(), vec![why])),
        }
    }
    if nr.is_empty() {
        out += "found, not reached: none\n";
    }
    for (c, ws) in &nr {
        out += &format!("found, not reached: {}: {}\n", v.s(c), ws.join("; "));
    }
    if let Some(ss) = plan["sessions"].as_array().filter(|s| !s.is_empty()) {
        for s in ss {
            out += &format!(
                "session {}: restart or compact this session (a resume reloads it)\n",
                v.s(s_of(s))
            );
        }
    }
    out += "never reached by any withholding:\n";
    for n in wu::NOT_REACHED {
        out += &format!("  {n}\n");
    }
    out
}

fn plan_text(v: &View, plan: &Value) -> String {
    let mut out = format!("{}\n", wu::HEADER);
    for o in plan["occurrences"].as_array().into_iter().flatten() {
        let act = match s_of(&o["act"]) {
            "none" => "not acted on".to_string(),
            a => format!("{a} (would be withheld)"),
        };
        out += &format!(
            "{} {} {} {} -> {act}\n",
            o["n"],
            v.s(s_of(&o["channel"])),
            v.s(s_of(&o["locator"])),
            s_of(&o["found_by"]),
        );
    }
    let mut stores = String::new();
    for c in plan["channels"].as_array().into_iter().flatten() {
        let said = |k: &str| v.s(c["support"][k].as_str().unwrap_or("not stated"));
        stores += &format!(
            "{}\n  writers: {}   conditional mutation: {}\n",
            v.s(&format!("{}:{}", s_of(&c["kind"]), s_of(&c["name"]))),
            said("writers"),
            said("conditional_mutation"),
        );
    }
    if stores.is_empty() {
        stores = "stores: none given\n".into();
    }
    out += &stores;
    for w in plan["warnings"].as_array().into_iter().flatten() {
        out += &format!("warning: {}\n", s_of(w));
    }
    out + &print_lists(v, plan)
}

fn receipt_lines(v: &View, res: &Value) -> String {
    let now = now_rfc3339();
    let mut out = String::new();
    for r in res["receipts"].as_array().into_iter().flatten() {
        let verdict = serde_json::from_value::<Verdict>(r["verdict"].clone())
            .unwrap_or(Verdict::Unverifiable);
        let line = crate::render::Line {
            label: wu::KIND.into(),
            detail: s_of(&r["rule"]).into(),
            verdict,
        };
        out += &crate::render::watch_line(
            r["index"].as_u64().unwrap_or_default(),
            &now,
            &line,
            &v.s(s_of(&r["channel"])),
            v.color,
        );
        out.push('\n');
    }
    out
}

fn recovery_line(word: &str) -> &'static str {
    match word {
        "vault" => "recovery: vault",
        "vault_encrypted" => "recovery: vault (encrypted)",
        _ => "recovery: none",
    }
}

fn read_lines(ctx: &Ctx, p: &Path) -> Result<Vec<String>, Fail> {
    let t = std::fs::read_to_string(ctx.cwd.join(p))
        .map_err(|e| cmd::usage(format!("{}: {e}", p.display())))?;
    Ok(t.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(String::from)
        .collect())
}

fn clip_chars(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

pub(crate) fn run(ctx: &Ctx, a: Args) -> Out {
    // Lineage only reads the log: no vault, no lock, no daemon.
    if let Sub::Lineage(l) = a.cmd {
        return crate::lineage::run(ctx, l.for_withholding(a.redact)?);
    }
    let engine = Engine::new(ctx)?;
    let privacy_off = engine
        .config()
        .map(|l| !l.config.privacy.store_excerpts)
        .unwrap_or(false);
    let v = View {
        redact: a.redact || privacy_off,
        json: ctx.g.json,
        color: ctx.color(),
    };
    if v.redact && !ctx.g.json {
        eprintln!("redacted: labels, locators, channel names and paths are shown as hashes");
    }
    match a.cmd {
        Sub::Plan(p) => plan_cmd(ctx, &engine, &v, p),
        Sub::Apply(p) => apply_cmd(ctx, &engine, &v, p),
        Sub::Verify(p) => verify_cmd(ctx, &engine, &v, p),
        Sub::Restore(p) => restore_cmd(ctx, &engine, &v, p),
        Sub::Reconcile(p) => reconcile_cmd(ctx, &engine, &v, p),
        Sub::Show(p) => show_cmd(ctx, &engine, &v, p),
        Sub::List(p) => list_cmd(ctx, &engine, &v, p),
        Sub::Lineage(_) => unreachable!("lineage is handled before the engine opens"),
    }
}

fn emit(ctx: &Ctx, v: &View, json: &Value, text: String) {
    if v.json {
        ctx.say(&json.to_string());
    } else if !ctx.g.quiet {
        print!("{text}");
    }
}

fn plan_cmd(ctx: &Ctx, engine: &Engine, v: &View, a: PlanA) -> Out {
    let read = |p: &Path| {
        std::fs::read_to_string(ctx.cwd.join(p))
            .map_err(|e| cmd::usage(format!("{}: {e}", p.display())))
    };
    let mut document = None;
    let (text, mut label): (String, Option<String>) = if let Some(t) = a.text {
        (t, None)
    } else if let Some(p) = &a.text_file {
        (
            read(p)?,
            p.file_name().map(|n| n.to_string_lossy().into_owned()),
        )
    } else if let Some(f) = &a.file {
        let (path, range) = match f.rsplit_once(':') {
            Some((p, r))
                if r.split_once('-').is_some_and(|(x, y)| {
                    x.parse::<usize>().is_ok() && y.parse::<usize>().is_ok()
                }) =>
            {
                (
                    p,
                    r.split_once('-').map(|(x, y)| {
                        (
                            x.parse::<usize>().unwrap_or(0),
                            y.parse::<usize>().unwrap_or(0),
                        )
                    }),
                )
            }
            _ => (f.as_str(), None),
        };
        let all = read(Path::new(path))?;
        let t = match range {
            Some((s, e)) => all
                .get(s..e)
                .ok_or_else(|| {
                    cmd::usage("--file: the range is outside the file or splits a character")
                })?
                .to_string(),
            None => all,
        };
        (
            t,
            Path::new(path)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned()),
        )
    } else if let Some(s) = &a.source {
        let (name, path) = s
            .split_once('=')
            .ok_or_else(|| cmd::usage("--source: expected NAME=PATH"))?;
        let t = read(Path::new(path))?;
        document = Some(sha256_hex(t.as_bytes()));
        (t, Some(name.to_string()))
    } else if let Some(id) = &a.claim {
        let (_, claim) = cmd::find_claim(
            &Ledger::open(&withsay_dir(&ctx.paths()?).ok_or_else(|| {
                Fail(
                    exit::INTERNAL,
                    "withsay is not initialised here (run withsay init)".into(),
                )
            })?)
            .map_err(cmd::internal)?,
            id,
        )?;
        (claim.excerpt.clone(), None)
    } else {
        return Err(cmd::usage("a subject is needed"));
    };
    let mut markers = a.marker.clone();
    if let Some(p) = &a.marker_file {
        markers.extend(read_lines(ctx, p)?);
    }
    if markers.is_empty() {
        if document.is_some() {
            return Err(cmd::usage(
                "--source: a document needs at least one --marker",
            ));
        }
        markers.push(text.trim().to_string());
    }
    // `--label` names the subject (the wire's `subject.id`, 1 to 64 characters); without it the file name, the
    // source name, or `passage-<8 hex>` stands in.
    if let Some(l) = &a.label {
        if !(1..=64).contains(&l.chars().count()) || l.chars().any(|c| c.is_control()) {
            return Err(cmd::usage(
                "--label: 1 to 64 characters, no control characters",
            ));
        }
        label = Some(l.clone());
    }
    label = label.or_else(|| Some(format!("passage-{}", &sha256_hex(text.as_bytes())[..8])));
    let params = json!({
        "subject": {
            "id": clip_chars(&label.unwrap_or_default(), 64), "text": text, "sha256": document,
            "markers": markers, "tags": a.tag, "scope": a.scope.unwrap_or_else(|| "local".into()),
            "purpose": a.purpose, "derived": a.derived,
        },
        "channels": [], "paths": a.paths, "also": a.also,
        "scope_file": match a.scope_file { ScopeFileArg::Span => "span", ScopeFileArg::Whole => "whole" },
        "recovery": if a.recovery { Some("vault") } else if a.no_recovery { Some("none") } else { None },
        "context": {"harness": "cli"},
    });
    let res = engine.unlearn_plan(&params).map_err(|e| fail(e, &[]))?;
    if let Some(out) = &a.out {
        let mut f = std::fs::OpenOptions::new();
        f.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut f, 0o600);
        use std::io::Write;
        f.open(ctx.cwd.join(out))
            .and_then(|mut f| f.write_all(res.to_string().as_bytes()))
            .map_err(|e| cmd::usage(format!("--out {}: {e}", out.display())))?;
    }
    let d = s_of(&res["draft"]).to_string();
    let sha = s_of(&res["plan_sha256"]).to_string();
    let text = format!(
        "{}plan digest: {sha}\ndraft {d} (changes nothing; apply with: withsay unlearn apply {d} --expect-plan {sha})\n",
        plan_text(v, &res)
    );
    emit(ctx, v, &res, text);
    Ok(exit::OK)
}

fn apply_cmd(ctx: &Ctx, engine: &Engine, v: &View, mut a: ApplyA) -> Out {
    // A resume starts from the withholding the draft became: its draft file moved into the vault at apply, so the
    // draft is not looked up; a W- id names its draft through the manifest.
    if a.resume {
        if valid_w_id(&a.draft) {
            let m = engine
                .unlearn_show(&json!({"id": a.draft}))
                .map_err(|e| fail(e, &["not_found", "invalid_state"]))?;
            a.draft = s_of(&m["draft"]).to_string();
        }
    } else if !valid_draft_id(&a.draft) {
        return Err(cmd::usage(
            "apply takes a draft id (P-<8 hex>); a W- id can only be named with --resume",
        ));
    }
    let shown = if a.resume {
        Value::Null
    } else {
        match engine.unlearn_show(&json!({"id": a.draft})) {
            Ok(s) => s,
            // The draft file moved into the vault when it was applied: the op names the withholding it became
            // (and what to do), or says there is no such draft.
            Err(e) if e.code == "not_found" => {
                let r =
                    engine.unlearn_apply(&json!({"draft": a.draft, "resume": false, "items": []}));
                return Err(match r {
                    Err(e) => fail(e, &["not_found", "invalid_state"]),
                    Ok(_) => fail(e, &["not_found", "invalid_state"]),
                });
            }
            Err(e) => return Err(fail(e, &["not_found", "invalid_state"])),
        }
    };
    if !a.resume {
        if shown["occurrences"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|o| o["actor"] == "caller" && o["act"] != "none")
        {
            return Err(cmd::usage(
                "this draft acts on stores: apply it through the client that made it",
            ));
        }
        let acts = shown["occurrences"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|o| o["act"] != "none")
            .count();
        if acts == 0 && !a.allow_empty {
            return Err(cmd::usage(
                "this plan holds no action, so nothing would be written; pass --allow-empty to declare it anyway \
                 (the status is then no_actions)",
            ));
        }
        // With --yes the result is the only output: its header is the one header.
        if !v.json && !ctx.g.quiet && (a.dry_run || !a.yes) {
            print!("{}", plan_text(v, &shown));
        }
        if a.dry_run {
            ctx.say("dry run: nothing was changed");
            return Ok(exit::OK);
        }
        if !a.yes {
            use std::io::{BufRead, IsTerminal, Write};
            if !std::io::stdin().is_terminal() {
                return Err(cmd::usage(
                    "apply asks for confirmation: pass --yes when stdin is not a terminal",
                ));
            }
            print!("type yes to apply {}: ", a.draft);
            let _ = std::io::stdout().flush();
            let mut line = String::new();
            let _ = std::io::stdin().lock().read_line(&mut line);
            if line.trim() != "yes" {
                return Err(cmd::usage("not applied"));
            }
        }
    }
    let res = engine
        .unlearn_apply(&json!({
            "draft": a.draft, "resume": a.resume, "items": [],
            "expected_plan_sha256": a.expect_plan, "operation_id": a.operation_id,
        }))
        .map_err(|e| fail(e, &["not_found", "invalid_state"]))?;
    let id = s_of(&res["id"]).to_string();
    let mut text = format!("{}\n{}", wu::HEADER, receipt_lines(v, &res));
    if res["replayed"] == true {
        text += "replayed: this operation id had already completed; nothing was done again\n";
    }
    if res["mode"] == "local" {
        text += "local mode: applied without a plan digest\n";
    }
    text += &format!("status: {}\n", s_of(&res["status"]));
    if res["status"] == "no_actions" {
        text += "no placeholder was written: the plan held no action\n";
    }
    if let Some(n) = res["caller_reported"].as_u64().filter(|n| *n > 0) {
        text += &format!("{n} applied by caller report; the daemon read nothing back for them\n");
    }
    text += &format!("{}\n", recovery_line(s_of(&res["recovery"])));
    for r in res["receipts"].as_array().into_iter().flatten() {
        let ch = v.s(s_of(&r["channel"]));
        match s_of(&r["rule"]) {
            "applied" => text += &format!("withheld: replaced by a placeholder in {ch}\n"),
            "skipped" | "failed" => text += &format!("{}: {ch}\n", s_of(&r["rule"])),
            _ => {}
        }
    }
    for x in res["actions"].as_array().into_iter().flatten() {
        if let Some(why) = x["why"].as_str() {
            text += &format!("action {} {}: {why}\n", x["n"], s_of(&x["state"]));
        }
    }
    let pending = res["pending"].as_array().cloned().unwrap_or_default();
    if !pending.is_empty() {
        text += &format!(
            "waiting for a client's report: {}\n",
            withsay_core::plural(pending.len(), "action")
        );
    }
    text += &print_lists(v, &res);
    text += &format!("nothing was verified; run: withsay unlearn verify {id}\n");
    emit(ctx, v, &res, text);
    let ok = res["status"] == "applied"
        && pending.is_empty()
        && res["not_reached"].as_array().is_none_or(|n| n.is_empty());
    Ok(if ok { exit::OK } else { exit::UNVERIFIABLE })
}

fn verify_cmd(ctx: &Ctx, engine: &Engine, v: &View, a: VerifyA) -> Out {
    let mut req = match &a.request {
        Some(r) => {
            let mut raw = String::new();
            match r.as_str() {
                "-" => std::io::Read::read_to_string(&mut std::io::stdin(), &mut raw).map(drop),
                path => std::fs::read_to_string(ctx.cwd.join(path)).map(|s| raw = s),
            }
            .map_err(|e| cmd::usage(format!("--request {r}: {e}")))?;
            serde_json::from_str::<Value>(&raw)
                .map_err(|e| cmd::usage(format!("--request {r}: not JSON: {e}")))?
        }
        None => {
            let shown = engine
                .unlearn_show(&json!({"id": a.id}))
                .map_err(|e| fail(e, &["not_found", "invalid_state"]))?;
            let root = engine
                .paths
                .repo_root
                .clone()
                .unwrap_or_else(|| ctx.cwd.clone());
            let mut routes = Vec::new();
            let mut unobserved = BTreeSet::new();
            for x in shown["actions"].as_array().into_iter().flatten() {
                let (ch, loc) = (s_of(&x["channel"]), s_of(&x["locator"]));
                if x["actor"] == "daemon" && matches!(s_of(&x["state"]), "applied" | "not_restored")
                {
                    let Ok(bytes) = std::fs::read_to_string(root.join(loc)) else {
                        unobserved.insert(ch.to_string());
                        continue;
                    };
                    let name = clip_chars(ch, 100);
                    if !routes.iter().any(|r: &Value| r["name"] == name) {
                        routes.push(json!({
                            "kind": "resume", "name": name,
                            "checkpoint_b64": b64(json!({"text": bytes}).to_string().as_bytes()),
                        }));
                    }
                } else {
                    unobserved.insert(clip_chars(ch, 100));
                }
            }
            for r in shown["not_reached"].as_array().into_iter().flatten() {
                unobserved.insert(clip_chars(s_of(&r["channel"]), 100));
            }
            unobserved.retain(|n| !routes.iter().any(|r| r["name"] == *n));
            if routes.is_empty() {
                return Err(cmd::usage(
                    "no file channel holds a placeholder here to test: pass --request with routes",
                ));
            }
            json!({"routes": routes, "unobserved": unobserved})
        }
    };
    let Some(top) = req.as_object_mut() else {
        return Err(cmd::usage("--request: expected a JSON object"));
    };
    top.insert("id".into(), json!(a.id));
    if let Some(p) = &a.marker_file {
        top.insert("markers".into(), json!(read_lines(ctx, p)?));
    }
    top.entry("context")
        .or_insert_with(|| json!({"harness": "cli"}));
    let res = engine
        .unlearn_verify(&req)
        .map_err(|e| fail(e, &["not_found", "invalid_state"]))?;
    let status = s_of(&res["status"]).to_string();
    let mut text = format!("{}\n", wu::HEADER);
    let now = now_rfc3339();
    for r in res["routes"].as_array().into_iter().flatten() {
        for (what, part) in [("tested", r), ("control", &r["control"])] {
            if part.is_null() {
                continue;
            }
            let line = crate::render::Line {
                label: revoke::KIND.into(),
                detail: s_of(&part["rule"]).into(),
                verdict: serde_json::from_value(part["verdict"].clone())
                    .unwrap_or(Verdict::Unverifiable),
            };
            text += &crate::render::watch_line(
                part["index"].as_u64().unwrap_or_default(),
                &now,
                &line,
                &format!("{what}: {}", v.s(s_of(&r["name"]))),
                v.color,
            );
            text.push('\n');
        }
    }
    text += &format!("status: {status}\n{}\n", s_of(&res["statement"]));
    if status == "found" {
        text += "found on the tested route\n";
    }
    for r in res["reasons"].as_array().into_iter().flatten() {
        text += &format!("reason: {}\n", s_of(r));
    }
    for (k, title) in [
        ("unobserved", "routes not observed"),
        ("not_tested", "not tested"),
    ] {
        // "routes not observed" holds the routes named as not tested and the tested ones the check did not show empty.
        let tested = res["routes"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|r| k == "unobserved" && r["rule"] != "not_observed")
            .map(|r| &r["name"]);
        let l: Vec<String> = res[k]
            .as_array()
            .into_iter()
            .flatten()
            .chain(tested)
            .map(|x| v.s(s_of(x)))
            .collect();
        text += &format!(
            "{title}: {}\n",
            if l.is_empty() {
                "none".into()
            } else {
                l.join(", ")
            }
        );
    }
    text += &format!("sightings since the declaration: {}\n", res["sightings"]);
    text += "never observed by this check:\n";
    for n in res["never_observed"].as_array().into_iter().flatten() {
        text += &format!("  {}\n", s_of(n));
    }
    emit(ctx, v, &res, text);
    Ok(if status == "found" {
        exit::CONTRADICTED
    } else {
        exit::UNVERIFIABLE
    })
}

fn restore_cmd(ctx: &Ctx, engine: &Engine, v: &View, a: RestoreA) -> Out {
    let res = if a.from_vault {
        if !a.yes {
            return Err(cmd::usage(
                "--from-vault reads originals with no ledger to check and signs nothing: pass --yes",
            ));
        }
        eprintln!("coverage by other holds is not checked");
        engine
            .unlearn_restore_from_vault(&a.id, (!a.channel.is_empty()).then(|| a.channel.clone()))
            .map_err(|e| fail(e, &["not_found", "invalid_state"]))?
    } else {
        engine
            .unlearn_restore(&json!({
                "id": a.id, "channels": (!a.channel.is_empty()).then_some(&a.channel),
                "dry_run": a.dry_run, "release_only": a.release_only, "force": a.force,
            }))
            .map_err(|e| fail(e, &["not_found", "invalid_state"]))?
    };
    let mut text = format!("{}\n{}", wu::HEADER, receipt_lines(v, &res));
    let acts = res["actions"].as_array().cloned().unwrap_or_default();
    for r in res["receipts"].as_array().into_iter().flatten() {
        if s_of(&r["rule"]) == "restored_identical" {
            text += &format!("restored byte-identical in {}\n", v.s(s_of(&r["channel"])));
        }
    }
    for x in &acts {
        let by = x["by"].as_array().map(|ids| {
            let ids: Vec<&str> = ids.iter().map(s_of).collect();
            format!("by {}", ids.join(", "))
        });
        let why = x["why"]
            .as_str()
            .map(|w| format!("not restored: {w}"))
            .or(by)
            .unwrap_or_default();
        let place = x["channel"]
            .as_str()
            .map(|c| format!(" {}", v.s(c)))
            .unwrap_or_default();
        text += &format!(
            "{}{place} {}{}\n",
            x["n"],
            s_of(&x["state"]),
            if why.is_empty() {
                String::new()
            } else {
                format!(" ({why})")
            }
        );
    }
    if let Some(p) = res["pending"].as_array().filter(|p| !p.is_empty()) {
        text += &format!(
            "restore reported by the caller: {} waiting for a client\n",
            withsay_core::plural(p.len(), "action")
        );
    }
    let back = acts.iter().filter(|x| x["state"] == "restored").count();
    let pending = res["pending"].as_array().map_or(0, Vec::len);
    if res["status"] == "released" {
        text += "released: the guard and the notice stopped; channels were left as they are\n";
    } else if res["dry_run"] == true {
        text += &format!("dry run: {back} of {} would be restored\n", acts.len());
        let would = acts
            .iter()
            .filter(|x| x["state"] == "would_restore")
            .count();
        text = text.replace(&format!("{back} of"), &format!("{would} of"));
    } else {
        text += &format!("restored {back} of {}\n", acts.len() + pending);
    }
    if res["from_vault"] == true {
        text +=
            "restored from the vault by id: the ledger was not read and no receipt was signed\n";
        if let Some(n) = res["store_actions"].as_array().filter(|n| !n.is_empty()) {
            text += &format!(
                "{} not restored here: they need a connector and the declaration in the ledger\n",
                withsay_core::plural(n.len(), "store action")
            );
        }
    }
    emit(ctx, v, &res, text);
    let kept = acts.iter().any(|x| x["state"] == "still_withheld");
    let clean_run = (res["status"] == "released" && !kept)
        || (res["dry_run"] != true
            && !kept
            && pending == 0
            && acts.iter().all(|x| x["state"] == "restored"))
        || (res["dry_run"] == true && acts.iter().all(|x| x["state"] == "would_restore"));
    Ok(if clean_run {
        exit::OK
    } else {
        exit::UNVERIFIABLE
    })
}

fn reconcile_cmd(ctx: &Ctx, engine: &Engine, v: &View, a: ReconcileA) -> Out {
    let mut declare = serde_json::Map::new();
    for d in &a.declare {
        let (n, word) = d
            .split_once('=')
            .ok_or_else(|| cmd::usage("--declare takes N=OUTCOME"))?;
        declare.insert(n.into(), json!(word.replace('-', "_")));
    }
    let mut req = json!({"id": a.id, "results": [], "declare": declare});
    if let Some(operator) = &a.operator {
        req["declared_by"] = json!({"operator": operator, "note": a.note.unwrap_or_default()});
    }
    let res = engine
        .unlearn_reconcile(&req)
        .map_err(|e| fail(e, &["not_found", "invalid_state"]))?;
    let mut text = format!("{}\n{}", wu::HEADER, receipt_lines(v, &res));
    for x in res["actions"].as_array().into_iter().flatten() {
        text += &format!("{} {}\n", x["n"], s_of(&x["state"]));
    }
    let left = res["unresolved"].as_array().map_or(0, Vec::len);
    text += &format!(
        "{} with an unknown outcome\n",
        withsay_core::plural(left, "action")
    );
    emit(ctx, v, &res, text);
    Ok(if left == 0 {
        exit::OK
    } else {
        exit::UNVERIFIABLE
    })
}

fn show_cmd(ctx: &Ctx, engine: &Engine, v: &View, a: ShowA) -> Out {
    if a.content {
        return show_content(ctx, engine, a);
    }
    let res = engine
        .unlearn_show(&json!({"id": a.id}))
        .map_err(|e| fail(e, &["not_found"]))?;
    let mut text = format!("{}\n", wu::HEADER);
    if res["status"] == "planned" {
        text += &plan_text(v, &res);
    } else {
        text += &format!(
            "{} {} {}\n  declared: {}\n  {}\n  salt: {}\n  sightings: {}\n  last verify: {}\n",
            s_of(&res["id"]),
            s_of(&res["state"]),
            v.s(s_of(&res["label"])),
            s_of(&res["declared"]),
            recovery_line(s_of(&res["recovery"])),
            match res["salt"].as_str() {
                Some("mismatch") => "mismatch: the guard cannot match this withholding",
                Some("missing") => "missing: the guard cannot match this withholding",
                _ => "present",
            },
            res["sightings"],
            res["last_verify"].as_str().unwrap_or("none"),
        );
        match res["mode"].as_str() {
            Some("local") => text += "  local mode: applied without a plan digest\n",
            Some(_) => text += &format!("  bound to plan {}\n", short(s_of(&res["plan_sha256"]))),
            None => {}
        }
        if let Some(n) = res["guard_scope_note"].as_str() {
            text += &format!("  guard scope: {n}\n");
        }
        if let Some(a) = res.get("approval_declared").filter(|a| a.is_object()) {
            text += &format!(
                "  approval ({}): approver {}, policy version {}, expires {}",
                s_of(&a["recorded_as"]),
                v.s(s_of(&a["approver"])),
                a["policy_version"].as_str().unwrap_or("not given"),
                a["expires_at"].as_str().unwrap_or("not given"),
            );
            if let Some(c) = a["action_class"].as_str() {
                text += &format!(", action class {c}");
            }
            if let Some(r) = a["reviewer"].as_str() {
                text += &format!(", reviewer {}", v.s(r));
            }
            text += "\n";
        }
        for r in res["delivery_reports"].as_array().into_iter().flatten() {
            let said = match s_of(&r["outcome"]) {
                "acted_on" => "acted on",
                "not_acted_on" => "did not act on",
                _ => "does not know about",
            };
            let note = r["note"]
                .as_str()
                .map(|n| format!("; note: {}", v.s(n)))
                .unwrap_or_default();
            text += &format!(
                "  #{} the host reported it {said} the reply {} to the sighting at #{} ({}){note}\n",
                r["index"],
                s_of(&r["reply"]),
                r["sighting_index"],
                s_of(&r["recorded_as"]),
            );
        }
        for x in res["actions"].as_array().into_iter().flatten() {
            let why = x["why"]
                .as_str()
                .map(|w| format!(": {w}"))
                .unwrap_or_default();
            let basis = if x["basis"] == "caller_reported"
                && matches!(
                    s_of(&x["state"]),
                    "applied" | "restored" | "restored_new_id"
                ) {
                " (caller-reported, not read back by the daemon)"
            } else {
                ""
            };
            text += &format!(
                "  {} {} {} {} {}{basis}{why}\n",
                x["n"],
                v.s(s_of(&x["channel"])),
                v.s(s_of(&x["locator"])),
                s_of(&x["act"]),
                s_of(&x["state"]),
            );
        }
        if res["status"] == "needs_attention" {
            text += "  status: needs_attention\n";
        }
        text += &integrity_line(&res);
        text += &print_lists(v, &res);
    }
    emit(ctx, v, &res, text);
    Ok(exit::OK)
}

/// `path` lies under `root`, both resolved through links and through the parts of `path` that do not exist yet.
fn inside(path: &Path, root: &Path) -> bool {
    let mut rest = Vec::new();
    let mut at = path.to_path_buf();
    while !at.exists() {
        match (at.file_name().map(|n| n.to_owned()), at.parent()) {
            (Some(n), Some(parent)) => {
                rest.push(n);
                at = parent.to_path_buf();
            }
            _ => break,
        }
    }
    let mut full = at.canonicalize().unwrap_or(at);
    full.extend(rest.iter().rev());
    full.starts_with(root.canonicalize().unwrap_or_else(|_| root.to_path_buf()))
}

/// The `integrity:` line of a result that has a problem to say (and the same on stderr); nothing when it is `ok`.
fn integrity_line(res: &Value) -> String {
    match res["integrity"].as_str() {
        Some(i) if i != "ok" => {
            eprintln!("withsay: integrity: {i}");
            format!("integrity: {i}\n")
        }
        _ => String::new(),
    }
}

/// `show --content`: the withheld bytes, to a terminal or a new 0600 file, never as JSON, never recorded.
fn show_content(ctx: &Ctx, engine: &Engine, a: ShowA) -> Out {
    use std::io::{IsTerminal, Write};
    if ctx.g.json {
        return Err(cmd::usage("--content is not allowed with --json"));
    }
    if !valid_w_id(&a.id) {
        return Err(cmd::usage("--content: expected W-<digits>"));
    }
    let fail_op = |e: OpError| fail(e, &["not_found", "invalid_state"]);
    let _g = lock();
    let env = engine.uenv().map_err(fail_op)?;
    let vault = env.open_vault().map_err(fail_op)?;
    let (m, _) = open_withholding(&env, &vault, &a.id).map_err(fail_op)?;
    if m.recovery == RecoveryMode::None {
        return Err(cmd::usage(wu::NO_COPY));
    }
    if let Some(p) = &a.out {
        let root = engine
            .paths
            .repo_root
            .clone()
            .unwrap_or_else(|| ctx.cwd.clone());
        if inside(&ctx.cwd.join(p), &root) {
            return Err(cmd::usage(
                "--out is inside the repository: the withheld text must not be written under it",
            ));
        }
    }
    if a.out.is_none() && !std::io::stdout().is_terminal() {
        return Err(cmd::usage(
            "--content prints to a terminal or to --out PATH",
        ));
    }
    let mut out = String::new();
    if let Some(s) = vault.subject(&a.id).map_err(|e| fail_op(vmap(e)))? {
        out += &format!("subject {}:\n{}\n", s.id, s.text.unwrap_or_default());
    }
    for x in &m.actions {
        match vault.original(&a.id, x.n).map_err(|e| fail_op(vmap(e)))? {
            Some(Original::Bytes(b)) => {
                out += &format!("action {}:\n{}\n", x.n, String::from_utf8_lossy(&b))
            }
            Some(Original::Item { text, .. }) => out += &format!("action {}:\n{text}\n", x.n),
            None => {}
        }
    }
    match &a.out {
        Some(p) => {
            let mut o = std::fs::OpenOptions::new();
            o.write(true).create_new(true);
            #[cfg(unix)]
            std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
            let dest = ctx.cwd.join(p);
            if let Some(parent) = dest.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            o.open(dest)
                .and_then(|mut f| f.write_all(out.as_bytes()))
                .map_err(|e| cmd::usage(format!("--out {}: {e}", p.display())))?;
        }
        None => print!("{out}"),
    }
    Ok(exit::OK)
}

fn list_cmd(ctx: &Ctx, engine: &Engine, v: &View, a: ListA) -> Out {
    let res = engine
        .unlearn_show(&json!({"id": null, "drafts": a.drafts, "state": a.state, "prune": a.prune}))
        .map_err(|e| fail(e, &[]))?;
    let mut text = String::new();
    if let Some(n) = res["pruned"].as_u64() {
        text += &format!("pruned {}\n", withsay_core::plural(n, "draft"));
    }
    for d in res["drafts"].as_array().into_iter().flatten() {
        text += &format!("{} {}\n", s_of(&d["draft"]), v.s(s_of(&d["label"])));
    }
    for w in res["withholdings"].as_array().into_iter().flatten() {
        let reported = match w["caller_reported"].as_u64() {
            Some(n) if n > 0 => format!(" ({n} caller-reported)"),
            _ => String::new(),
        };
        text += &format!(
            "{} {}{reported} {} {} {} {} {}\n",
            s_of(&w["id"]),
            s_of(&w["state"]),
            v.s(s_of(&w["label"])),
            s_of(&w["declared"]),
            w["actions"],
            w["sightings"],
            w["last_verify"].as_str().unwrap_or("none"),
        );
        if w["status"] == "needs_attention" {
            text += "  status: needs_attention\n";
        }
        for n in w["notes"].as_array().into_iter().flatten() {
            text += &format!("  {}\n", s_of(n));
        }
    }
    text += &integrity_line(&res);
    emit(ctx, v, &res, text);
    Ok(exit::OK)
}
