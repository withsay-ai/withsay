//! T1 to T6 and the library half of T13 (docs/design/unlearn.md §16). The kill-point tests live here because the
//! failpoint exists only in test builds of this crate.

use crate::files::KILL_AFTER;
use crate::vault::{Step, Vault};
use crate::*;
use proptest::prelude::*;
use std::fs;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use withsay_core::{ArtifactKind, Occurrence as Hit, sha256_hex};
use withsay_trace::{Format, Target, trace};

const SALT: [u8; 32] = [7; 32];
const W: &str = "W-0042";

fn subject(text: &str, markers: &[&str]) -> Subject {
    Subject {
        guard_scope: None,
        id: "subject-1".into(),
        text: Some(text.into()),
        sha256: None,
        markers: markers.iter().map(|m| m.to_string()).collect(),
        tags: vec![],
        scope: "local".into(),
        purpose: None,
        derived: vec![],
    }
}

fn opts(recovery: RecoveryMode) -> PlanOpts {
    PlanOpts {
        also: vec![],
        scope_file: ScopeFile::Span,
        recovery,
        draft: None,
        delete: vec![],
    }
}

/// What the caller of `plan` does: trace each marker, and tell the plan the marker and the file hash in `claim_id`.
fn find(root: &Path, names: &[&str], markers: &[&str]) -> Vec<Hit> {
    let mut out = Vec::new();
    for name in names {
        let bytes = fs::read(root.join(name)).unwrap();
        let text = String::from_utf8(bytes.clone()).unwrap();
        let target = Target {
            kind: ArtifactKind::Memory,
            locator: name.to_string(),
            format: Format::Markdown,
            text,
            first_seen: "2026-01-01T00:00:00Z".into(),
        };
        for (i, m) in markers.iter().enumerate() {
            let claim = format!("marker:{i}@sha256:{}", sha256_hex(&bytes));
            out.extend(trace(&claim, m, std::slice::from_ref(&target)));
        }
    }
    out
}

struct Rig {
    dir: tempfile::TempDir,
}

impl Rig {
    fn new() -> Rig {
        Rig {
            dir: tempfile::tempdir().unwrap(),
        }
    }
    fn repo(&self) -> PathBuf {
        let p = self.dir.path().join("repo");
        fs::create_dir_all(&p).unwrap();
        p
    }
    fn vault(&self, key: Option<[u8; 32]>) -> Vault {
        Vault::open(&self.dir.path().join("vault"), key).unwrap()
    }
}

fn read(root: &Path, name: &str) -> Vec<u8> {
    fs::read(root.join(name)).unwrap()
}

fn files_under(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for e in fs::read_dir(dir).unwrap().flatten() {
        let p = e.path();
        if p.is_dir() {
            out.extend(files_under(&p));
        } else {
            out.push(p);
        }
    }
    out
}

fn windows12(s: &str) -> Vec<String> {
    let c: Vec<char> = s.chars().collect();
    c.windows(12).map(|w| w.iter().collect()).collect()
}

const MARKER: &str = "the quarterly loyalty discount for globex";
const NOTE: &str = "intro line\nthe quarterly loyalty discount for globex applies to every renewal here.\nmiddle text\nthe Quarterly Loyalty Discount for Globex again.\nend\n";

// ---------------------------------------------------------------- T1

#[test]
fn t1_plan_is_pure_and_deterministic() {
    let rig = Rig::new();
    let root = rig.repo();
    fs::write(root.join("a.md"), NOTE).unwrap();
    fs::write(root.join("b.md"), NOTE).unwrap();
    let s = subject(MARKER, &[MARKER]);
    let hits = find(&root, &["a.md", "b.md"], &[MARKER]);
    let stores = vec![(
        Channel {
            kind: ChannelKind::Store,
            name: "mem0:u1".into(),
        },
        vec![
            StoreItem {
                id: "m2".into(),
                text: "unrelated".into(),
                source_version: None,
                metadata: serde_json::Value::Null,
            },
            StoreItem {
                id: "m1".into(),
                text: format!("see {MARKER} now"),
                source_version: None,
                metadata: serde_json::Value::Null,
            },
        ],
        true,
    )];
    let o = opts(RecoveryMode::Vault);
    let p1 = plan(&s, &hits, &stores, &[], &o, &SALT);
    let mut shuffled = hits.clone();
    shuffled.reverse();
    let p2 = plan(&s, &shuffled, &stores, &[], &o, &SALT);
    assert_eq!(
        serde_json::to_vec(&p1).unwrap(),
        serde_json::to_vec(&p2).unwrap()
    );
    assert_eq!(p1.plan_sha256, p2.plan_sha256);
    assert!(p1.draft.starts_with("P-") && p1.draft.len() == 10);
    assert_eq!(p1.occurrences.len(), 5);
    assert_eq!(p1.actions.len(), 5);
    // a store item is found by its marker and holds no text
    let item = p1.occurrences.last().unwrap();
    assert_eq!(
        (item.locator.as_str(), item.pre.clone()),
        ("m1", hs(&SALT, &format!("see {MARKER} now")))
    );

    let other = plan(&s, &hits, &stores, &[], &o, &[9; 32]);
    assert_ne!(p1.subject_hs, other.subject_hs);
    assert_ne!(p1.markers[0].h, other.markers[0].h);
    assert_ne!(item.pre, other.occurrences.last().unwrap().pre);
    assert_eq!(
        p1.occurrences
            .iter()
            .map(|o| (&o.locator, o.range))
            .collect::<Vec<_>>(),
        other
            .occurrences
            .iter()
            .map(|o| (&o.locator, o.range))
            .collect::<Vec<_>>()
    );
}

#[test]
fn t1_near_matches_are_listed_and_acted_on_only_when_named() {
    let hit = |stage, sim: f64| Hit {
        id: None,
        claim_id: "marker:0".into(),
        artifact_kind: ArtifactKind::Memory,
        locator: "n.md".into(),
        byte_start: Some(10),
        byte_end: Some(40),
        similarity: sim,
        stage,
        first_seen: String::new(),
        derived_from: None,
    };
    let s = subject(MARKER, &[MARKER]);
    let hits = [hit(withsay_core::Stage::Minhash, 0.812)];
    let p = plan(&s, &hits, &[], &[], &opts(RecoveryMode::Vault), &SALT);
    assert_eq!(p.occurrences[0].found_by, FoundBy::Near(812));
    assert!(p.actions.is_empty());
    assert!(p.not_reached[0].1.contains("--also 0"));
    let mut o = opts(RecoveryMode::Vault);
    o.also = vec![0];
    let p = plan(&s, &hits, &[], &[], &o, &SALT);
    assert_eq!(p.actions.len(), 1);
    assert!(p.not_reached.is_empty());
    // a transcript is never acted on, and names its session
    let mut t = hit(withsay_core::Stage::Exact, 1.0);
    t.artifact_kind = ArtifactKind::Transcript;
    t.locator = "claude-code/sess-41.jsonl".into();
    let p = plan(&s, &[t], &[], &[], &o, &SALT);
    assert!(p.actions.is_empty());
    assert_eq!(p.sessions, vec!["sess-41".to_string()]);
    assert_eq!(p.not_reached[0].1, "transcripts are never edited");
    // a cut store scan decides nothing
    let cut = [(
        Channel {
            kind: ChannelKind::Store,
            name: "s".into(),
        },
        vec![],
        false,
    )];
    let p = plan(&s, &[], &cut, &[], &o, &SALT);
    assert!(p.not_reached[0].1.starts_with("truncated"));
    // a file format a placeholder could break is not planned without --also
    let mut j = hit(withsay_core::Stage::Exact, 1.0);
    j.locator = "cfg.json".into();
    let p = plan(&s, &[j], &[], &[], &opts(RecoveryMode::Vault), &SALT);
    assert!(p.actions.is_empty() && !p.not_reached.is_empty());
}

#[test]
fn validate_names_a_marker_by_its_index_only() {
    let ok = subject(MARKER, &[MARKER]);
    assert!(validate(&ok).is_ok());
    let short = subject(MARKER, &["too short"]);
    let e = validate(&short).unwrap_err();
    assert!(e.contains("marker 0") && !e.contains("too short"));
    let absent = subject(MARKER, &["a sentence that the text does not hold"]);
    assert!(
        validate(&absent)
            .unwrap_err()
            .contains("not in the subject text")
    );
    assert!(validate(&subject(MARKER, &[])).is_err());
}

// ---------------------------------------------------------------- T2, T13 (library half)

fn word() -> impl Strategy<Value = String> {
    "[a-z]{4,9}"
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(1000))]

    /// Nothing the library writes or returns outside the vault's own originals and subject records holds a
    /// 12-character piece of the subject: placeholders, plan, manifest, journal, reasons.
    #[test]
    fn t2_t13_placeholder_and_records_hold_nothing(words in prop::collection::vec(word(), 8..16), at in 0usize..4) {
        let text = words.join(" ");
        let marker = words[at..at + 4].join(" ");
        let rig = Rig::new();
        let root = rig.repo();
        fs::write(root.join("n.md"), format!("head\n{text}\ntail\n")).unwrap();
        let s = subject(&text, &[&marker]);
        let hits = find(&root, &["n.md"], &[&marker]);
        let p = plan(&s, &hits, &[], &[], &opts(RecoveryMode::Vault), &SALT);
        prop_assert!(!p.actions.is_empty());
        let mut v = rig.vault(None);
        let acts = apply_files(W, &p, &root, &mut v, RecoveryMode::Vault);
        let mut seen = serde_json::to_string(&p).unwrap();
        for a in &acts {
            seen += &a.placeholder;
            seen += &serde_json::to_string(a).unwrap();
        }
        let counts = Counts { scope: "local".into(), planned: 1, channels: 1, applied: 1, occurrences: 1, ..Counts::default() };
        let ch = &p.occurrences[0].channel;
        for r in [Rule::Declared, Rule::Applied, Rule::AppliedReported, Rule::Skipped, Rule::Failed, Rule::NotReached,
                  Rule::FoundInOutput, Rule::Released, Rule::DeliveryReported, Rule::RestoredIdentical, Rule::RestoredReported, Rule::RestoredNewId, Rule::NotRestored,
                  Rule::OutcomeUnknown, Rule::RestoreUnknown, Rule::AppliedReconciled, Rule::RestoredReconciled,
                  Rule::ReconciledDeclared, Rule::RestoreDeclared, Rule::StillWithheld] {
            let t = reason(r, ch, &counts, Some("changed since it was withheld"));
            prop_assert!(t.chars().count() <= 200);
            seen += &t;
        }
        seen += &fs::read_to_string(v.dir().join(W).join("manifest.json")).unwrap();
        seen += &fs::read_to_string(v.dir().join(W).join("journal.jsonl")).unwrap();
        for w in windows12(&text) {
            prop_assert!(!seen.contains(&w), "a piece of the subject was written: {w}");
        }
        prop_assert!(!read(&root, "n.md").windows(marker.len()).any(|b| b == marker.as_bytes()));
    }
}

// ---------------------------------------------------------------- T3

proptest! {
    #![proptest_config(ProptestConfig::with_cases(96))]

    #[test]
    fn t3_round_trip_is_byte_identical(
        pre in prop::collection::vec(word(), 0..5),
        mid in prop::collection::vec(word(), 0..5),
        post in prop::collection::vec(word(), 0..5),
        copies in 1usize..4,
        overlap in any::<bool>(),
        two_files in any::<bool>(),
    ) {
        let (a, b, c, d, e, f) = ("alphaone", "betatwo", "gammathree", "deltafour", "epsilonfive", "zetasix");
        let m1 = format!("{a} {b} {c} {d}");
        let m2 = format!("{c} {d} {e} {f}");
        let phrase = if overlap { format!("{a} {b} {c} {d} {e} {f}") } else { m1.clone() };
        let mut body = pre.join(" ");
        for _ in 0..copies {
            body += &format!("\n{phrase} {}\n", mid.join(" "));
        }
        body += &post.join(" ");
        let rig = Rig::new();
        let root = rig.repo();
        let mut names = vec!["n.md"];
        fs::write(root.join("n.md"), &body).unwrap();
        if two_files {
            fs::write(root.join("o.md"), format!("{phrase}\n")).unwrap();
            names.push("o.md");
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(root.join("n.md"), fs::Permissions::from_mode(0o640)).unwrap();
        }
        let originals: Vec<Vec<u8>> = names.iter().map(|n| read(&root, n)).collect();
        let markers = [m1.as_str(), m2.as_str()];
        let hits = find(&root, &names, &markers);
        let s = subject(&format!("{phrase} sample"), &[m1.as_str()]);
        let p = plan(&s, &hits, &[], &[], &opts(RecoveryMode::Vault), &SALT);
        let mut v = rig.vault(None);
        let acts = apply_files(W, &p, &root, &mut v, RecoveryMode::Vault);
        prop_assert!(acts.iter().all(|a| a.state == ActionState::Applied), "{acts:?}");
        for n in &names {
            let now = String::from_utf8(read(&root, n)).unwrap();
            prop_assert!(!now.contains(&m1), "marker left in {n}");
        }
        let back = restore_files(W, &root, &mut v, None);
        prop_assert!(back.iter().all(|a| a.state == ActionState::Restored), "{back:?}");
        for (n, o) in names.iter().zip(&originals) {
            prop_assert_eq!(&read(&root, n), o);
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            prop_assert_eq!(fs::metadata(root.join("n.md")).unwrap().permissions().mode() & 0o777, 0o640);
        }
    }
}

/// Apply, then a later edit of `n.md` by `edit`, then restore (forced or not): the states of n.md and o.md.
fn restore_after(
    edit: impl Fn(&str) -> String,
    force: bool,
) -> (Vec<ActionState>, Vec<u8>, Vec<u8>, Plan) {
    let rig = Rig::new();
    let root = rig.repo();
    fs::write(root.join("n.md"), NOTE).unwrap();
    fs::write(root.join("o.md"), NOTE).unwrap();
    let hits = find(&root, &["n.md", "o.md"], &[MARKER]);
    let p = plan(
        &subject(MARKER, &[MARKER]),
        &hits,
        &[],
        &[],
        &opts(RecoveryMode::Vault),
        &SALT,
    );
    let mut v = rig.vault(None);
    apply_files(W, &p, &root, &mut v, RecoveryMode::Vault);
    let now = String::from_utf8(read(&root, "n.md")).unwrap();
    fs::write(root.join("n.md"), edit(&now)).unwrap();
    let back = restore_files_with(W, &root, &mut v, None, force, &[]);
    let states = back
        .iter()
        .filter(|a| p.occurrences[a.occurrence as usize].locator == "n.md")
        .map(|a| a.state.clone())
        .collect();
    assert_eq!(read(&root, "o.md"), NOTE.as_bytes());
    (states, read(&root, "n.md"), read(&root, "o.md"), p)
}

#[test]
fn t3_a_later_edit_elsewhere_in_the_file_keeps_the_edit_and_restores_the_span() {
    let (states, n, _, _) = restore_after(|t| format!("{t}\nadded later\n"), false);
    assert!(states.iter().all(|s| *s == ActionState::Restored));
    assert_eq!(n, format!("{NOTE}\nadded later\n").into_bytes());
    // text added before the placeholders moves them; they are found by their text
    let (states, n, _, _) = restore_after(|t| format!("a new first line\n{t}"), false);
    assert!(states.iter().all(|s| *s == ActionState::Restored));
    assert_eq!(n, format!("a new first line\n{NOTE}").into_bytes());
}

#[test]
fn t3_an_edited_placeholder_is_not_restored_without_force_and_is_with_it() {
    let edit = |t: &str| t.replacen("[withheld W-0042 #0]", "[withheld W-0042 #0 ]", 1);
    let (states, n, _, _) = restore_after(edit, false);
    assert!(
        states.iter().any(
            |s| matches!(s, ActionState::NotRestored(w) if w == "changed since it was withheld")
        )
    );
    assert!(
        String::from_utf8(n)
            .unwrap()
            .contains("[withheld W-0042 #0 ]")
    );
    let (states, n, _, _) = restore_after(edit, true);
    assert!(
        states.iter().all(|s| *s == ActionState::Restored),
        "{states:?}"
    );
    assert_eq!(n, NOTE.as_bytes());
}

#[cfg(unix)]
#[test]
fn a_symbolic_link_is_skipped_and_the_file_behind_it_is_left_alone() {
    let rig = Rig::new();
    let root = rig.repo();
    fs::write(root.join("n.md"), NOTE).unwrap();
    let hits = find(&root, &["n.md"], &[MARKER]);
    let p = plan(
        &subject(MARKER, &[MARKER]),
        &hits,
        &[],
        &[],
        &opts(RecoveryMode::Vault),
        &SALT,
    );
    // the file became a link to a file outside the repository between the plan and the apply
    let outside = rig.dir.path().join("outside.md");
    fs::write(&outside, NOTE).unwrap();
    fs::remove_file(root.join("n.md")).unwrap();
    std::os::unix::fs::symlink(&outside, root.join("n.md")).unwrap();
    let mut v = rig.vault(None);
    let acts = apply_files(W, &p, &root, &mut v, RecoveryMode::Vault);
    assert!(
        acts.iter()
            .all(|a| matches!(&a.state, ActionState::Skipped(w) if w.contains("symbolic link"))),
        "{acts:?}"
    );
    assert!(
        fs::symlink_metadata(root.join("n.md"))
            .unwrap()
            .is_symlink()
    );
    assert_eq!(fs::read(&outside).unwrap(), NOTE.as_bytes());
}

#[test]
fn a_flood_of_occurrences_in_one_file_is_one_rewrite_and_restores_exactly() {
    let rig = Rig::new();
    let root = rig.repo();
    let line = "pad the quarterly loyalty discount for globex pad\n";
    let text = line.repeat(1500);
    fs::write(root.join("n.md"), &text).unwrap();
    let hits = find(&root, &["n.md"], &[MARKER]);
    let p = plan(
        &subject(MARKER, &[MARKER]),
        &hits,
        &[],
        &[],
        &opts(RecoveryMode::Vault),
        &SALT,
    );
    assert_eq!(p.actions.len(), 1500);
    let mut v = rig.vault(None);
    let acts = apply_files(W, &p, &root, &mut v, RecoveryMode::Vault);
    assert!(acts.iter().all(|a| a.state == ActionState::Applied));
    let now = String::from_utf8(read(&root, "n.md")).unwrap();
    assert_eq!(now.matches("[withheld W-0042 #").count(), 1500);
    // every action shares the file's one before and one after hash: a single write
    let lines = v.journal_lines(W).unwrap();
    let posts: std::collections::BTreeSet<_> =
        lines.iter().filter_map(|l| l.post.clone()).collect();
    assert_eq!(posts.len(), 1);
    let back = restore_files(W, &root, &mut v, None);
    assert!(back.iter().all(|a| a.state == ActionState::Restored));
    assert_eq!(read(&root, "n.md"), text.as_bytes());
}

#[test]
fn restore_can_be_limited_to_one_channel() {
    let rig = Rig::new();
    let root = rig.repo();
    fs::write(root.join("n.md"), NOTE).unwrap();
    fs::write(root.join("o.md"), NOTE).unwrap();
    let hits = find(&root, &["n.md", "o.md"], &[MARKER]);
    let p = plan(
        &subject(MARKER, &[MARKER]),
        &hits,
        &[],
        &[],
        &opts(RecoveryMode::Vault),
        &SALT,
    );
    let mut v = rig.vault(None);
    apply_files(W, &p, &root, &mut v, RecoveryMode::Vault);
    restore_files(W, &root, &mut v, Some(&["file:o.md".to_string()]));
    assert_eq!(read(&root, "o.md"), NOTE.as_bytes());
    assert!(
        !String::from_utf8(read(&root, "n.md"))
            .unwrap()
            .contains(MARKER)
    );
}

// ---------------------------------------------------------------- T4

#[test]
fn t4_idempotence() {
    let rig = Rig::new();
    let root = rig.repo();
    fs::write(root.join("n.md"), NOTE).unwrap();
    let hits = find(&root, &["n.md"], &[MARKER]);
    let s = subject(MARKER, &[MARKER]);
    let p = plan(&s, &hits, &[], &[], &opts(RecoveryMode::Vault), &SALT);
    let mut v = rig.vault(None);
    let first = apply_files(W, &p, &root, &mut v, RecoveryMode::Vault);
    // planning again finds nothing to act on
    assert!(
        find(&root, &["n.md"], &[MARKER])
            .iter()
            .all(|h| h.stage != withsay_core::Stage::Exact)
    );
    let after = read(&root, "n.md");
    let journal = fs::read(v.dir().join(W).join("journal.jsonl")).unwrap();
    // resume on a finished journal, and apply again, change nothing
    assert_eq!(resume(W, &root, &mut v), first);
    assert_eq!(
        apply_files(W, &p, &root, &mut v, RecoveryMode::Vault),
        first
    );
    assert_eq!(read(&root, "n.md"), after);
    assert_eq!(
        fs::read(v.dir().join(W).join("journal.jsonl")).unwrap(),
        journal
    );
    // restore twice: the second restores nothing and says so
    let one = restore_files(W, &root, &mut v, None);
    assert!(one.iter().all(|a| a.state == ActionState::Restored));
    let journal = fs::read(v.dir().join(W).join("journal.jsonl")).unwrap();
    let two = restore_files(W, &root, &mut v, None);
    assert_eq!(one, two);
    assert_eq!(
        fs::read(v.dir().join(W).join("journal.jsonl")).unwrap(),
        journal
    );
    assert_eq!(read(&root, "n.md"), NOTE.as_bytes());
}

#[test]
fn a_file_changed_after_the_plan_is_skipped_and_left_as_it_was() {
    let rig = Rig::new();
    let root = rig.repo();
    fs::write(root.join("n.md"), NOTE).unwrap();
    let hits = find(&root, &["n.md"], &[MARKER]);
    let p = plan(
        &subject(MARKER, &[MARKER]),
        &hits,
        &[],
        &[],
        &opts(RecoveryMode::Vault),
        &SALT,
    );
    fs::write(root.join("n.md"), format!("{NOTE}more\n")).unwrap();
    let mut v = rig.vault(None);
    let acts = apply_files(W, &p, &root, &mut v, RecoveryMode::Vault);
    assert!(
        acts.iter()
            .all(|a| matches!(&a.state, ActionState::Skipped(w) if w == "changed since the plan"))
    );
    assert_eq!(read(&root, "n.md"), format!("{NOTE}more\n").as_bytes());
    assert!(v.original(W, 0).unwrap().is_none());
}

// ---------------------------------------------------------------- T5, T6 (kill points)

struct Case {
    rig: Rig,
    root: PathBuf,
    plan: Plan,
    originals: Vec<(&'static str, Vec<u8>)>,
}

fn case(recovery: RecoveryMode) -> Case {
    let rig = Rig::new();
    let root = rig.repo();
    let files = [
        ("n.md", NOTE),
        (
            "o.md",
            "only one: the quarterly loyalty discount for globex.\n",
        ),
    ];
    for (n, t) in files {
        fs::write(root.join(n), t).unwrap();
    }
    let hits = find(&root, &["n.md", "o.md"], &[MARKER]);
    let plan = plan(
        &subject(MARKER, &[MARKER]),
        &hits,
        &[],
        &[],
        &opts(recovery),
        &SALT,
    );
    let originals = files
        .iter()
        .map(|(n, t)| (*n, t.as_bytes().to_vec()))
        .collect();
    Case {
        rig,
        root,
        plan,
        originals,
    }
}

fn kill_at(k: u32, c: &Case, v: &mut Vault, recovery: RecoveryMode) -> bool {
    KILL_AFTER.with(|x| x.set(Some(k)));
    let r = catch_unwind(AssertUnwindSafe(|| {
        apply_files(W, &c.plan, &c.root, v, recovery)
    }));
    KILL_AFTER.with(|x| x.set(None));
    r.is_err()
}

#[test]
fn t5_every_kill_point_ends_applied_with_an_original_and_no_double_edit() {
    let mut k = 0;
    loop {
        let c = case(RecoveryMode::Vault);
        let mut v = c.rig.vault(None);
        let died = kill_at(k, &c, &mut v, RecoveryMode::Vault);
        let acts = resume(W, &c.root, &mut v);
        assert_eq!(
            acts.iter().filter(|a| a.actor == Actor::Daemon).count(),
            3,
            "k={k}"
        );
        // a resume does not announce a batch the journal already announced
        let lines = v.journal_lines(W).unwrap();
        for a in &acts {
            let intents = lines
                .iter()
                .filter(|l| l.n == a.n && l.step == crate::vault::Step::Intent)
                .count();
            assert_eq!(
                intents, 1,
                "k={k} action {} has {intents} intent lines",
                a.n
            );
        }
        for a in &acts {
            assert!(
                matches!(a.state, ActionState::Applied | ActionState::Failed(_)),
                "k={k} {a:?}"
            );
            assert_eq!(a.state, ActionState::Applied, "k={k}");
            // an original was kept for every edited channel, and it is the bytes the plan found
            let Some(Original::Bytes(b)) = v.original(W, a.n).unwrap() else {
                panic!("no original, k={k}")
            };
            assert!(
                String::from_utf8(b)
                    .unwrap()
                    .to_lowercase()
                    .contains("quarterly loyalty")
            );
        }
        // each occurrence was replaced exactly once: the placeholders are the only change
        for (n, _) in &c.originals {
            let now = String::from_utf8(read(&c.root, n)).unwrap();
            assert!(!now.to_lowercase().contains("quarterly loyalty"), "k={k}");
            let want = if *n == "n.md" { 2 } else { 1 };
            assert_eq!(
                now.matches("[withheld W-0042 #").count(),
                want,
                "k={k} {now}"
            );
        }
        let back = restore_files(W, &c.root, &mut v, None);
        assert!(
            back.iter().all(|a| a.state == ActionState::Restored),
            "k={k} {back:?}"
        );
        for (n, o) in &c.originals {
            assert_eq!(&read(&c.root, n), o, "k={k}");
        }
        if !died {
            break;
        }
        k += 1;
        assert!(k < 200);
    }
    assert!(k >= 8, "the kill points were not reached: {k}");
}

#[test]
fn t5_a_kill_during_restore_is_finished_by_the_next_restore() {
    let mut k = 0;
    loop {
        let c = case(RecoveryMode::Vault);
        let mut v = c.rig.vault(None);
        apply_files(W, &c.plan, &c.root, &mut v, RecoveryMode::Vault);
        KILL_AFTER.with(|x| x.set(Some(k)));
        let r = catch_unwind(AssertUnwindSafe(|| restore_files(W, &c.root, &mut v, None)));
        KILL_AFTER.with(|x| x.set(None));
        let back = restore_files(W, &c.root, &mut v, None);
        assert!(
            back.iter().all(|a| a.state == ActionState::Restored),
            "k={k} {back:?}"
        );
        for (n, o) in &c.originals {
            assert_eq!(&read(&c.root, n), o, "k={k}");
        }
        if r.is_ok() {
            break;
        }
        k += 1;
        assert!(k < 200);
    }
}

#[test]
fn a_restore_stopped_after_its_intent_never_reads_as_applied() {
    for k in 0..12 {
        let c = case(RecoveryMode::Vault);
        let mut v = c.rig.vault(None);
        apply_files(W, &c.plan, &c.root, &mut v, RecoveryMode::Vault);
        KILL_AFTER.with(|x| x.set(Some(k)));
        let _ = catch_unwind(AssertUnwindSafe(|| restore_files(W, &c.root, &mut v, None)));
        KILL_AFTER.with(|x| x.set(None));
        let lines = v.journal_lines(W).unwrap();
        let acts = resume(W, &c.root, &mut v);
        for a in acts {
            let started = lines
                .iter()
                .any(|l| l.n == a.n && l.step == Step::RestoreIntent);
            let finished = lines.iter().any(|l| l.n == a.n && l.step == Step::Restored);
            if started && !finished {
                assert!(
                    matches!(a.state, ActionState::NotRestored(_)),
                    "k={k} {a:?}"
                );
            }
        }
    }
}

#[test]
fn t6_no_recovery_leaves_no_copy_at_any_kill_point() {
    let mut k = 0;
    loop {
        let c = case(RecoveryMode::None);
        let mut v = c.rig.vault(None);
        let repo_files: Vec<PathBuf> = c.originals.iter().map(|(n, _)| c.root.join(n)).collect();
        let check = |when: &str| {
            for f in files_under(c.rig.dir.path()) {
                let text = String::from_utf8_lossy(&fs::read(&f).unwrap()).to_lowercase();
                if text.contains("quarterly loyalty") {
                    assert!(
                        repo_files.contains(&f),
                        "{when} k={k}: {f:?} holds the subject"
                    );
                }
            }
        };
        v.put_draft(&c.plan, None).unwrap();
        assert!(
            v.put_draft(&c.plan, Some(&subject(MARKER, &[MARKER])))
                .is_err()
        );
        check("draft");
        v.take_draft(&c.plan.draft, W).unwrap();
        check("taken");
        let died = kill_at(k, &c, &mut v, RecoveryMode::None);
        check("apply");
        resume(W, &c.root, &mut v);
        check("resume");
        for (n, _) in &c.originals {
            assert!(
                !String::from_utf8(read(&c.root, n))
                    .unwrap()
                    .to_lowercase()
                    .contains("quarterly loyalty")
            );
        }
        assert!(v.original(W, 0).unwrap().is_none());
        assert!(
            v.put_original(W, 0, &Original::Bytes(b"x".to_vec()))
                .is_err()
        );
        assert!(!v.dir().join(W).join("originals.rec").exists());
        assert!(!v.dir().join(W).join("subject.rec").exists());
        let back = restore_files(W, &c.root, &mut v, None);
        assert!(
            back.iter()
                .all(|a| matches!(&a.state, ActionState::NotRestored(w) if w == NO_COPY))
        );
        if !died {
            break;
        }
        k += 1;
        assert!(k < 200);
    }
}

// ---------------------------------------------------------------- T6

#[test]
fn t6_vault_modes_and_encryption() {
    let rig = Rig::new();
    let root = rig.repo();
    fs::write(root.join("n.md"), NOTE).unwrap();
    let hits = find(&root, &["n.md"], &[MARKER]);
    let s = subject(&format!("{MARKER} applies to every renewal"), &[MARKER]);
    let p = plan(&s, &hits, &[], &[], &opts(RecoveryMode::Vault), &SALT);
    let key = key_from_hex(&"ab".repeat(32)).unwrap();
    let mut v = rig.vault(Some(key));
    v.put_draft(&p, Some(&s)).unwrap();
    let (_, got) = v.take_draft(&p.draft, W).unwrap();
    assert_eq!(got.as_ref(), Some(&s));
    let acts = apply_files(W, &p, &root, &mut v, RecoveryMode::VaultEncrypted);
    assert!(acts.iter().all(|a| a.state == ActionState::Applied));
    assert_eq!(
        v.manifest(W).unwrap().recovery,
        RecoveryMode::VaultEncrypted
    );

    // no clear subject text in any vault file but the journal's hashes and the manifest, and none of it is the subject
    for f in files_under(rig.dir.path().join("vault").as_path()) {
        let text = String::from_utf8_lossy(&fs::read(&f).unwrap()).to_lowercase();
        assert!(!text.contains("quarterly loyalty"), "{f:?}");
        assert!(!text.contains("globex"), "{f:?}");
    }
    // with the key, the subject and the originals come back
    assert_eq!(v.subject(W).unwrap(), Some(s.clone()));
    assert!(matches!(
        v.original(W, 0).unwrap(),
        Some(Original::Bytes(_))
    ));
    // a wrong key and no key are invalid_state, and the text says nothing of the key
    let wrong = Vault::open(v.dir(), Some([1; 32])).unwrap();
    let e = wrong.original(W, 0).unwrap_err();
    assert!(e.starts_with("invalid_state"), "{e}");
    assert!(!e.contains(&"ab".repeat(8)));
    let none = Vault::open(v.dir(), None).unwrap();
    assert!(
        none.original(W, 0)
            .unwrap_err()
            .starts_with("invalid_state")
    );
    assert!(none.needs_key(W));
    let mut none = none;
    let back = restore_files(W, &root, &mut none, None);
    assert!(
        back.iter()
            .all(|a| matches!(a.state, ActionState::NotRestored(_)))
    );
    assert!(
        String::from_utf8(read(&root, "n.md"))
            .unwrap()
            .contains("[withheld W-0042 #0]")
    );
    let back = restore_files(W, &root, &mut v, None);
    assert!(back.iter().all(|a| a.state == ActionState::Restored));
    assert_eq!(read(&root, "n.md"), NOTE.as_bytes());
    assert!(key_from_hex("nothex").is_err());
}

#[cfg(unix)]
#[test]
fn t6_directories_are_0700_and_files_0600() {
    use std::os::unix::fs::PermissionsExt;
    let rig = Rig::new();
    let root = rig.repo();
    fs::write(root.join("n.md"), NOTE).unwrap();
    let hits = find(&root, &["n.md"], &[MARKER]);
    let s = subject(MARKER, &[MARKER]);
    let p = plan(&s, &hits, &[], &[], &opts(RecoveryMode::Vault), &SALT);
    let mut v = rig.vault(None);
    v.put_draft(&p, Some(&s)).unwrap();
    v.take_draft(&p.draft, W).unwrap();
    apply_files(W, &p, &root, &mut v, RecoveryMode::Vault);
    let salt_dir = rig.dir.path().join("keys");
    load_or_create_salt(&salt_dir).unwrap();
    let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
    let mut n = 0;
    let mut dirs = vec![rig.dir.path().join("vault"), salt_dir.clone()];
    while let Some(d) = dirs.pop() {
        assert_eq!(mode(&d), 0o700, "{d:?}");
        for e in fs::read_dir(&d).unwrap().flatten() {
            if e.path().is_dir() {
                dirs.push(e.path());
            } else {
                assert_eq!(mode(&e.path()), 0o600, "{:?}", e.path());
                n += 1;
            }
        }
    }
    assert!(n >= 5);
    // the same salt comes back
    assert_eq!(
        load_or_create_salt(&salt_dir).unwrap(),
        load_or_create_salt(&salt_dir).unwrap()
    );
}

#[test]
fn a_torn_last_journal_line_is_ignored_and_resume_finishes() {
    let rig = Rig::new();
    let root = rig.repo();
    fs::write(root.join("n.md"), NOTE).unwrap();
    let hits = find(&root, &["n.md"], &[MARKER]);
    let p = plan(
        &subject(MARKER, &[MARKER]),
        &hits,
        &[],
        &[],
        &opts(RecoveryMode::Vault),
        &SALT,
    );
    let mut v = rig.vault(None);
    apply_files(W, &p, &root, &mut v, RecoveryMode::Vault);
    // cut the last `done` line in half: the file change happened, the line did not complete
    let path = v.dir().join(W).join("journal.jsonl");
    let text = fs::read_to_string(&path).unwrap();
    let cut = text.trim_end().rfind('\n').unwrap() + 20;
    fs::write(&path, &text[..cut]).unwrap();
    assert!(
        v.journal_lines(W)
            .unwrap()
            .iter()
            .filter(|l| l.step == Step::Done)
            .count()
            == 1
    );
    let acts = resume(W, &root, &mut v);
    assert!(acts.iter().all(|a| a.state == ActionState::Applied));
    let back = restore_files(W, &root, &mut v, None);
    assert!(back.iter().all(|a| a.state == ActionState::Restored));
    assert_eq!(read(&root, "n.md"), NOTE.as_bytes());
}

// ---------------------------------------------------------------- the span stops at the marker's word

#[test]
fn tighten_cuts_punctuation_that_is_not_the_markers_and_never_grows() {
    let m = "15% loyalty discount for Globex";
    let text = format!("Standing terms: ({m}), end.");
    let (s, e) = (text.find('(').unwrap(), text.find("),").unwrap() + 2);
    let got = tighten(&text, [s as u64, e as u64], m);
    assert_eq!(&text[got[0] as usize..got[1] as usize], m);
    // A marker that itself ends in punctuation keeps it.
    let m2 = "discount of 15%";
    let t2 = "the discount of 15%. Next";
    let got = tighten(t2, [4, 20], m2);
    assert_eq!(&t2[got[0] as usize..got[1] as usize], "discount of 15%");
    // Unchanged when already tight, when out of range, and on a non-boundary.
    assert_eq!(tighten(m, [0, m.len() as u64], m), [0, m.len() as u64]);
    assert_eq!(tighten("abc", [0, 99], m), [0, 99]);
    assert_eq!(tighten("é.", [1, 2], "é."), [1, 2]);
}

#[test]
fn a_log_file_is_the_log_channel_found_and_not_edited() {
    let s = subject(
        "The 15% loyalty discount for Globex applies.",
        &["15% loyalty discount for Globex"],
    );
    let hit = |loc: &str| Hit {
        id: None,
        claim_id: "marker:0@sha256:00".into(),
        artifact_kind: ArtifactKind::Memory,
        locator: loc.into(),
        byte_start: Some(0),
        byte_end: Some(10),
        similarity: 1.0,
        stage: withsay_core::Stage::Exact,
        first_seen: "2026-01-01T00:00:00Z".into(),
        derived_from: None,
    };
    let files = [hit("notes/x.log"), hit("notes/y.jsonl"), hit("notes/z.md")];
    let mut o = opts(RecoveryMode::Vault);
    o.also = vec![0, 1];
    let p = plan(&s, &files, &[], &[], &o, &SALT);
    let kinds: Vec<_> = p
        .occurrences
        .iter()
        .map(|o| (o.locator.as_str(), o.channel.kind))
        .collect();
    assert_eq!(
        kinds,
        [
            ("notes/x.log", ChannelKind::Log),
            ("notes/y.jsonl", ChannelKind::Log),
            ("notes/z.md", ChannelKind::File)
        ]
    );
    // `--also` does not turn a log into an edit; only the Markdown file has an action.
    assert_eq!(p.actions.len(), 1);
    assert_eq!(p.not_reached.len(), 2);
    assert!(
        p.not_reached
            .iter()
            .all(|(c, _)| c.kind == ChannelKind::Log)
    );
}

#[test]
fn a_channel_listed_for_two_reasons_is_one_channel() {
    let ch = |n: &str| Channel {
        kind: ChannelKind::History,
        name: n.into(),
    };
    let mut p = case(RecoveryMode::Vault).plan;
    p.not_reached = vec![
        (ch("mem0:u1:history"), "rows keep the old text".into()),
        (ch("mem0:u2:history"), "rows keep the old text".into()),
        (
            ch("mem0:u1:history"),
            "the vector keeps the old text".into(),
        ),
    ];
    let u = p.unreached_channels();
    assert_eq!(u.len(), 2);
    assert_eq!(u[0].1.len(), 2);
    assert_eq!(u[1].1.len(), 1);
}

#[test]
fn counts_of_one_are_singular() {
    let ch = Channel {
        kind: ChannelKind::Store,
        name: "mem0:u1".into(),
    };
    let c = Counts {
        scope: "t".into(),
        planned: 1,
        channels: 1,
        unreached: 1,
        occurrences: 1,
        items: 1,
        ..Counts::default()
    };
    assert_eq!(
        reason(Rule::Declared, &ch, &c, None),
        "declared for t: 1 action planned on 1 channel; 1 channel found and not reached"
    );
    assert!(reason(Rule::Applied, &ch, &c, None).contains("0 of 1 occurrence;"));
    assert!(reason(Rule::AppliedReported, &ch, &c, None).contains("(1 item, readback"));
}

// ---------------------------------------------------------------- manifest: mode and operation id

#[test]
fn manifest_mode_and_operation_id_are_optional_on_disk() {
    let rig = Rig::new();
    let root = rig.repo();
    fs::write(root.join("n.md"), NOTE).unwrap();
    let hits = find(&root, &["n.md"], &[MARKER]);
    let s = subject(&format!("{MARKER} applies to every renewal"), &[MARKER]);
    let p = plan(&s, &hits, &[], &[], &opts(RecoveryMode::Vault), &SALT);
    let mut v = rig.vault(None);
    v.put_draft(&p, Some(&s)).unwrap();
    v.take_draft(&p.draft, W).unwrap();
    let mut m = v.manifest(W).unwrap();
    // A manifest written before the fields existed: they are absent from the file and read as None.
    let raw = fs::read_to_string(v.dir().join(W).join("manifest.json")).unwrap();
    assert!(!raw.contains("operation_id") && m.mode.is_none() && m.operation_id.is_none());
    m.mode = Some("bound".into());
    m.operation_id = Some("op-1".into());
    v.write_manifest(&m).unwrap();
    let again = v.manifest(W).unwrap();
    assert_eq!(again.mode.as_deref(), Some("bound"));
    assert_eq!(again.operation_id.as_deref(), Some("op-1"));
}
