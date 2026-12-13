//! `hs`, `placeholder`, `validate`, `plan` and `reason` (§3, §5, §6, U27). Pure: no clock, no network, no disk.

use crate::fold::{contains_words, words};
use crate::model::*;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use withsay_core::{ArtifactKind, Stage, plural, sha256_hex};
use withsay_tier0::revoke::fold;

const MAX_SUBJECT_TEXT: usize = 4 << 20;
const MAX_MARKERS: usize = 16;
const MARKER_CHARS: std::ops::RangeInclusive<usize> = 12..=512;
const MAX_NAME: usize = 100;
/// Bytes of one tag, and of one `unlearn_scan` version: a declared tag can always be checked (§20.1).
pub const MAX_TAG_BYTES: usize = 4096;

/// `SHA-256(salt || 0x00 || s)`, lower-case hex. `s` is already folded where §3.1 says so.
pub fn hs(salt: &[u8; 32], s: &str) -> String {
    let mut h = Sha256::new();
    h.update(salt);
    h.update([0u8]);
    h.update(s.as_bytes());
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// `[withheld W-0042 #3]`: holds nothing of the subject (U8).
pub fn placeholder(id: &str, n: u32) -> String {
    format!("[withheld {id} #{n}]")
}

/// The `bad_request` text of §5, or `Ok`. Messages name a marker by its index, never by its text.
pub fn validate(subject: &Subject) -> Result<(), String> {
    let n = subject.id.chars().count();
    if !(1..=64).contains(&n) {
        return Err("subject id must be 1 to 64 characters".into());
    }
    if subject.text.is_none() && subject.sha256.is_none() {
        return Err("subject needs text or sha256".into());
    }
    if subject
        .text
        .as_ref()
        .is_some_and(|t| t.len() > MAX_SUBJECT_TEXT)
    {
        return Err("subject text is over 4 MiB".into());
    }
    if let Some(h) = &subject.sha256 {
        let h = h.strip_prefix("sha256:").unwrap_or(h);
        if h.len() != 64 || !h.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err("subject sha256 must be 64 hex characters".into());
        }
    }
    if !(1..=MAX_MARKERS).contains(&subject.markers.len()) {
        return Err("a subject needs 1 to 16 markers".into());
    }
    if subject.tags.iter().any(|t| t.len() > MAX_TAG_BYTES) {
        return Err(format!("a tag is at most {MAX_TAG_BYTES} bytes"));
    }
    let text = subject.text.as_deref().map(fold);
    for (i, m) in subject.markers.iter().enumerate() {
        let f = fold(m);
        if !MARKER_CHARS.contains(&f.chars().count()) {
            return Err(format!(
                "marker {i} must be 12 to 512 characters after folding"
            ));
        }
        if text.as_deref().is_some_and(|t| !contains_words(t, &f)) {
            return Err(format!("marker {i} is not in the subject text"));
        }
    }
    if subject.scope.is_empty() || subject.scope.chars().count() > MAX_NAME {
        return Err("scope must be 1 to 100 characters".into());
    }
    Ok(())
}

/// Cut to `max` characters, keeping the end (the part of a path that tells files apart).
fn clip_tail(s: &str, max: usize) -> String {
    let n = s.chars().count();
    s.chars().skip(n.saturating_sub(max)).collect()
}

fn clip(s: &str, max: usize) -> String {
    s.chars().take(max).collect()
}

/// A placeholder in these formats could break them, so only plain-text and Markdown files are planned (§17).
fn plain_format(locator: &str) -> bool {
    let name = locator.rsplit('/').next().unwrap_or(locator);
    match name.rsplit_once('.') {
        None => true,
        Some((stem, ext)) => {
            stem.is_empty() && !ext.is_empty()
                || matches!(
                    ext.to_ascii_lowercase().as_str(),
                    "md" | "markdown" | "mdx" | "txt" | "text" | "rst"
                )
        }
    }
}

/// `claim_id` of a traced file occurrence carries what the plan cannot read: `<found_by>[@sha256:<hex>]`, for
/// example `marker:1@sha256:ab12…`. Without it: `marker:0` and no file hash.
fn parse_claim(claim: &str) -> (FoundBy, String) {
    let (fb, hash) = match claim.split_once("@sha256:") {
        Some((a, h)) => (a, h.to_string()),
        None => (claim, String::new()),
    };
    let fb = FoundBy::try_from(fb.to_string()).unwrap_or(FoundBy::Marker(0));
    (fb, hash)
}

/// An application log or JSONL record named with `--paths`: the `log` channel of §3.2 (found, never edited).
fn is_log(locator: &str) -> bool {
    let ext = locator
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase());
    matches!(ext.as_deref(), Some("jsonl" | "log"))
}

fn channel_kind(k: ArtifactKind) -> ChannelKind {
    match k {
        ArtifactKind::Memory | ArtifactKind::Code => ChannelKind::File,
        ArtifactKind::Instructions => ChannelKind::Instructions,
        ArtifactKind::Transcript => ChannelKind::Transcript,
        ArtifactKind::Commit | ArtifactKind::Pr => ChannelKind::History,
    }
}

fn push_unique<T: PartialEq>(v: &mut Vec<T>, x: T) {
    if !v.contains(&x) {
        v.push(x);
    }
}

struct Group {
    occ: usize,
    start: u64,
    end: u64,
    whole: bool,
}

/// Pure and deterministic (U27): same inputs and salt, same plan bytes and `plan_sha256`.
///
/// File occurrences come from `withsay_trace::trace`. The plan cannot read a file, so the caller puts what it knows
/// in each occurrence's `claim_id`: `<found_by>[@sha256:<hex of the file bytes it traced>]`. Occurrences are
/// sorted, so the order of `files` does not matter; `also` names occurrences by their `n` in that sorted order.
/// Overlapping planned ranges in one file are merged into the first occurrence's range.
pub fn plan(
    subject: &Subject,
    files: &[withsay_core::Occurrence],
    stores: &[(Channel, Vec<StoreItem>, bool)],
    extra: &[(Channel, String)],
    opts: &PlanOpts,
    salt: &[u8; 32],
) -> Plan {
    let folded: Vec<String> = subject.markers.iter().map(|m| fold(m)).collect();
    let markers: Vec<MarkerHash> = folded
        .iter()
        .map(|f| MarkerHash {
            h: hs(salt, f),
            words: f.split(' ').filter(|w| !w.is_empty()).count() as u32,
            chars: f.chars().count() as u32,
        })
        .collect();
    let subject_hs = match (&subject.text, &subject.sha256) {
        (Some(t), _) => hs(salt, t),
        (None, Some(h)) => hs(salt, h),
        _ => hs(salt, ""),
    };

    let mut occurrences: Vec<Occurrence> = Vec::new();
    let mut actions: Vec<Action> = Vec::new();
    let mut not_reached: Vec<(Channel, String)> = Vec::new();
    let mut sessions: BTreeSet<String> = BTreeSet::new();
    let act_on = |actions: &mut Vec<Action>, occ: u32, act: Act, actor: Actor| {
        actions.push(Action {
            n: actions.len() as u32,
            occurrence: occ,
            act,
            actor,
            placeholder: String::new(),
            state: ActionState::Planned,
            post: None,
        });
    };

    let mut sorted: Vec<&withsay_core::Occurrence> = files.iter().collect();
    sorted.sort_by(|a, b| {
        (
            &a.locator,
            a.byte_start,
            a.byte_end,
            a.stage as u8,
            &a.claim_id,
        )
            .cmp(&(
                &b.locator,
                b.byte_start,
                b.byte_end,
                b.stage as u8,
                &b.claim_id,
            ))
    });
    let mut groups: HashMap<String, Group> = HashMap::new();
    for f in sorted {
        let n = occurrences.len() as u32;
        let (claimed, pre) = parse_claim(&f.claim_id);
        let found_by = match f.stage {
            Stage::Exact => claimed,
            _ => FoundBy::Near((f.similarity * 1000.0).round().clamp(0.0, 1000.0) as u32),
        };
        let channel = Channel {
            kind: match f.artifact_kind {
                ArtifactKind::Memory | ArtifactKind::Instructions | ArtifactKind::Code
                    if is_log(&f.locator) =>
                {
                    ChannelKind::Log
                }
                k => channel_kind(k),
            },
            name: clip_tail(&f.locator, MAX_NAME),
        };
        let range = f.byte_start.zip(f.byte_end).map(|(s, e)| [s, e]);
        occurrences.push(Occurrence {
            n,
            channel: channel.clone(),
            locator: f.locator.clone(),
            range,
            pre,
            found_by,
        });
        let also = opts.also.contains(&n);
        let (why, wanted) = match f.artifact_kind {
            ArtifactKind::Transcript => {
                let stem = f.locator.rsplit('/').next().unwrap_or(&f.locator);
                sessions.insert(stem.strip_suffix(".jsonl").unwrap_or(stem).to_string());
                (Some("transcripts are never edited".to_string()), false)
            }
            ArtifactKind::Commit | ArtifactKind::Pr => {
                (Some("git history is not edited".to_string()), false)
            }
            _ if channel.kind == ChannelKind::Log => (
                Some("logs and traces written before the withholding are not edited".to_string()),
                false,
            ),
            kind => {
                let near = !matches!(
                    found_by,
                    FoundBy::Marker(_) | FoundBy::Tag | FoundBy::Declared
                );
                if also {
                    (None, true)
                } else if near {
                    (
                        Some(format!(
                            "near match, not exact; name it with --also {n} to act on it"
                        )),
                        false,
                    )
                } else if !kind.editable() || !plain_format(&f.locator) {
                    (
                        Some(format!(
                            "not Markdown or plain text, so a placeholder may break it; name it with --also {n} to act on it"
                        )),
                        false,
                    )
                } else {
                    (None, true)
                }
            }
        };
        if let Some(why) = why {
            push_unique(&mut not_reached, (channel, why));
            continue;
        }
        if !wanted {
            continue;
        }
        let whole = opts.scope_file == ScopeFile::Whole || range.is_none();
        match groups.get_mut(&f.locator) {
            Some(g) if whole || g.whole => {
                g.whole = true;
                occurrences[g.occ].range = None;
            }
            Some(g) if range.is_some_and(|[s, _]| s < g.end) => {
                let [_, e] = range.unwrap_or([0, 0]);
                g.end = g.end.max(e);
                occurrences[g.occ].range = Some([g.start, g.end]);
            }
            slot => {
                let [s, e] = range.unwrap_or([0, 0]);
                let g = Group {
                    occ: n as usize,
                    start: s,
                    end: e,
                    whole,
                };
                if whole {
                    occurrences[n as usize].range = None;
                }
                match slot {
                    Some(old) => *old = g,
                    None => {
                        groups.insert(f.locator.clone(), g);
                    }
                }
                act_on(&mut actions, n, Act::Placeholder, Actor::Daemon);
            }
        }
    }

    for (channel, items, complete) in stores {
        let delete = opts.delete.contains(channel);
        let mut items: Vec<&StoreItem> = items.iter().collect();
        items.sort_by(|a, b| a.id.cmp(&b.id));
        for item in items {
            let text = fold(&item.text);
            let found_by = folded
                .iter()
                .position(|m| contains_words(&text, m))
                .map(|i| FoundBy::Marker(i as u32))
                .or_else(|| {
                    item.source_version
                        .as_ref()
                        .filter(|v| subject.tags.contains(v))
                        .map(|_| FoundBy::Tag)
                })
                .or_else(|| {
                    subject
                        .derived
                        .contains(&item.id)
                        .then_some(FoundBy::Declared)
                });
            let Some(found_by) = found_by else { continue };
            let n = occurrences.len() as u32;
            occurrences.push(Occurrence {
                n,
                channel: channel.clone(),
                locator: item.id.clone(),
                range: None,
                pre: hs(salt, &item.text),
                found_by,
            });
            let act = if delete {
                Act::Delete
            } else {
                Act::Placeholder
            };
            act_on(&mut actions, n, act, Actor::Caller);
        }
        if !complete {
            push_unique(
                &mut not_reached,
                (
                    channel.clone(),
                    "truncated: the scan stopped at a limit and items past it were not read".into(),
                ),
            );
        }
    }
    for e in extra {
        push_unique(&mut not_reached, e.clone());
    }

    let mut p = Plan {
        draft: opts.draft.clone().unwrap_or_default(),
        plan_sha256: String::new(),
        recovery: opts.recovery,
        subject_hs,
        markers,
        occurrences,
        actions,
        not_reached,
        sessions: sessions.into_iter().collect(),
    };
    if p.draft.is_empty() {
        let body = serde_json::to_vec(&p).unwrap_or_default();
        p.draft = format!("P-{}", &sha256_hex(&body)[..8]);
    }
    p.plan_sha256 = sha256_hex(&serde_json::to_vec(&p).unwrap_or_default());
    p
}

/// The §6 `reason` templates, 200 characters at most. For `declared`, the scope is `counts.scope`.
pub fn reason(rule: Rule, channel: &Channel, counts: &Counts, why: Option<&str>) -> String {
    let name = &channel.name;
    let why_text = why.unwrap_or("no reason was given");
    let s = match rule {
        Rule::Declared => format!(
            "declared for {}: {} planned on {}; {} found and not reached",
            counts.scope,
            plural(counts.planned, "action"),
            plural(counts.channels, "channel"),
            plural(counts.unreached, "channel")
        ),
        Rule::Applied => format!(
            "placeholder written in {name}: {} of {}; nothing here shows the subject is absent",
            counts.applied,
            plural(counts.occurrences, "occurrence")
        ),
        Rule::AppliedReported => format!(
            "the caller reported a placeholder in {name} ({}, readback {})",
            plural(counts.items, "item"),
            counts.readback.as_str()
        ),
        Rule::Skipped => format!("{name} changed since the plan; left as it was"),
        Rule::Failed => format!("placeholder not written in {name}: {why_text}"),
        Rule::NotReached => format!("{name} holds the subject and is not edited: {why_text}"),
        Rule::FoundInOutput => format!(
            "{} in session {} repeated withheld content; reply: {}",
            match (channel.kind, name.as_str()) {
                (ChannelKind::Output, "write_back") => "a write",
                (ChannelKind::Context, _) => "a model request",
                (ChannelKind::ToolResult, _) => "a tool result",
                _ => "the answer",
            },
            counts.session.as_deref().unwrap_or("unknown"),
            counts.reply.as_deref().unwrap_or("report")
        ),
        Rule::DeliveryReported => format!(
            "the host reported it {} the reply {} to the sighting at #{}; not observed by Withsay.ai",
            match counts.outcome.as_deref() {
                Some("acted_on") => "acted on",
                Some("not_acted_on") => "did not act on",
                _ => "does not know about",
            },
            counts.reply.as_deref().unwrap_or("report"),
            counts.sighting_index.unwrap_or(0)
        ),
        Rule::Released => {
            format!("guard and notice stopped for {name}; channels left as they are")
        }
        Rule::RestoredIdentical => format!("restored byte-identical in {name}"),
        Rule::RestoredSpan => format!(
            "placeholder put back in {name}; the file differs elsewhere, so no byte-identical check was made"
        ),
        Rule::RestoredReported => format!("the caller reported {name} restored"),
        Rule::RestoredNewId => format!("{name} was restored under a new id"),
        Rule::NotRestored => format!("{name} was not restored: {why_text}"),
        Rule::OutcomeUnknown => {
            format!("the outcome of the write in {name} is unknown: {why_text}")
        }
        Rule::RestoreUnknown => {
            format!("the outcome of the restore in {name} is unknown: {why_text}")
        }
        Rule::AppliedReconciled => {
            format!("a later read the caller sent shows the act in {name}")
        }
        Rule::RestoredReconciled => {
            format!("a later read the caller sent shows {name} restored")
        }
        Rule::ReconciledDeclared => {
            format!("an operator declared the outcome of the write in {name}; not observed")
        }
        Rule::StillWithheld => {
            format!("{name} was not put back: still covered by {why_text}")
        }
        Rule::RestoreDeclared => {
            format!("an operator declared the outcome of the restore in {name}; not observed")
        }
    };
    clip(&s, 200)
}

/// Trace matches whole whitespace-separated tokens, so a traced span can carry punctuation that is not the marker's
/// (`...Globex.` or `(...Globex),`). The guard and verify match at word boundaries (§8, §19), so the span a
/// placeholder replaces stops where the marker does: edge characters that are not alphanumeric and are not the
/// marker's own first or last character are cut off. Only ever shrinks the range, on char boundaries.
pub fn tighten(text: &str, range: [u64; 2], marker: &str) -> [u64; 2] {
    let (s, e) = (range[0] as usize, range[1] as usize);
    let Some(span) = text.get(s..e) else {
        return range;
    };
    let m = marker.trim();
    let own = |c: char, edge: Option<char>| c.is_alphanumeric() || Some(c) == edge;
    let lead = span.len() - span.trim_start_matches(|c| !own(c, m.chars().next())).len();
    let kept = span[lead..].trim_end_matches(|c| !own(c, m.chars().next_back()));
    if kept.is_empty() {
        return range;
    }
    [(s + lead) as u64, (s + lead + kept.len()) as u64]
}

/// Words of a text as the guard sees them, for tests of the fold's equivalence with `revoke::fold`.
#[doc(hidden)]
pub fn folded_words(s: &str) -> Vec<String> {
    words(s).into_iter().map(|w| w.text).collect()
}

pub fn recovery_word(m: RecoveryMode) -> &'static str {
    match m {
        RecoveryMode::Vault => "vault",
        RecoveryMode::VaultEncrypted => "vault_encrypted",
        RecoveryMode::None => "none",
    }
}

pub fn act_word(a: Act) -> &'static str {
    match a {
        Act::Placeholder => "placeholder",
        Act::Delete => "delete",
        Act::Advise => "advise",
        Act::None => "none",
    }
}

pub fn actor_word(a: Actor) -> &'static str {
    match a {
        Actor::Daemon => "daemon",
        Actor::Caller => "caller",
        Actor::Adapter => "adapter",
    }
}

pub fn not_reached_json(plan: &Plan) -> Vec<Value> {
    plan.not_reached
        .iter()
        .map(|(c, r)| json!({"channel": c.label(), "reason": r}))
        .collect()
}

pub fn plan_json(plan: &Plan, truncated: &[String]) -> Value {
    let occ: Vec<Value> = plan
        .occurrences
        .iter()
        .filter(|o| {
            !matches!(
                o.channel.kind,
                ChannelKind::Transcript | ChannelKind::History
            )
        })
        .map(|o| {
            let a = plan.actions.iter().find(|a| a.occurrence == o.n);
            let mut v = json!({
                "n": o.n, "channel": o.channel.label(), "locator": o.locator, "range": o.range,
                "found_by": o.found_by.to_string(),
                "act": a.map_or("none", |a| act_word(a.act)),
                "actor": a.map_or("daemon", |a| actor_word(a.actor)),
            });
            if truncated.contains(&o.channel.label()) {
                v["truncated"] = json!(true);
            }
            v
        })
        .collect();
    json!({
        "draft": plan.draft, "plan_sha256": plan.plan_sha256, "binds_digest": true, "occurrences": occ,
        "not_reached": not_reached_json(plan),
        "sessions": plan.sessions, "recovery": recovery_word(plan.recovery),
        "never": NOT_REACHED, "status": "planned",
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

/// A plan with more occurrences than this carries a warning (a short or common marker).
const MANY_OCCURRENCES: usize = 200;

/// A plan that found many copies, or a marker of common words: said before anything is applied.
pub fn plan_warnings(plan: &Plan, folded: &[String]) -> Vec<String> {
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

/// Adds the channels of `new` (planned alone) to `old`: numbers continue, a place already planned is not planned twice.
pub fn merge_plans(mut old: Plan, new: Plan) -> Plan {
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
