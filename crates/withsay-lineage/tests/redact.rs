//! T8 (library half): a redacted document keeps labels and hashes only. A unique sentinel sits in
//! every text slot of the ledger; none may reach the JSON or the DOT, and the structure must not change.
mod common;
use common::*;
use serde_json::json;
use withsay_lineage::*;

const S_EXCERPT: &str = "ZQXexcerptXQZ";
const S_SESSION: &str = "ZQXsessionXQZ";
const S_REASON: &str = "ZQXreasonXQZ";
const S_PATH: &str = "ZQXpathXQZ/notes.md";
const S_LOCATOR: &str = "ZQXlocatorXQZ/MEMORY.md";
const S_SRC: &str = "ZQXsourceidXQZ";
const S_TENANT: &str = "ZQXtenantXQZ";
const S_PURPOSE: &str = "ZQXpurposeXQZ";
const S_BY: &str = "ZQXbyXQZ";
const S_ROUTE: &str = "ZQXrouteXQZ";
const S_UNOBS: &str = "ZQXunobservedXQZ";
const S_FAIL: &str = "ZQXfailureXQZ";
const S_ERR: &str = "ZQXerratumreasonXQZ";
const S_PROBE: &str = "ZQXprobeXQZ";

const S_EFF: &str = "ZQXeffectiveXQZ";
const S_RULE: &str = "ZQXruleXQZ";
const S_KIND: &str = "ZQXroutekindXQZ";
const S_NEVER: &str = "ZQXneverXQZ";
const S_PKIND: &str = "ZQXprobekindXQZ";

const ALL: [&str; 19] = [
    S_EXCERPT, S_SESSION, S_REASON, S_PATH, S_LOCATOR, S_SRC, S_TENANT, S_PURPOSE, S_BY, S_ROUTE,
    S_UNOBS, S_FAIL, S_ERR, S_PROBE, S_EFF, S_RULE, S_KIND, S_NEVER, S_PKIND,
];

fn sentinel_ledger() -> Led {
    let mut l = Led::new();
    let ca = claim(CLAIM_A, "git.push", S_EXCERPT, "claude-code", S_SESSION);
    let va = l.verdict(
        ca,
        Some(probe(
            S_PKIND,
            json!({"note": S_PROBE}),
            json!({"note": S_PROBE}),
            "2026-12-10T09:20:11Z",
        )),
        "CONTRADICTED",
        S_REASON,
    );
    l.erratum("create", "E-0001", CLAIM_A, &va, "active", vec![], S_ERR);
    l.erratum(
        "strike",
        "E-0001",
        CLAIM_A,
        &va,
        "active",
        vec![location(S_PATH, 10, 40)],
        S_ERR,
    );
    let sha = "7f3a0c1d9e2b4a5f6c8d0e1f2a3b4c5d6e7f8091a2b3c4d5e6f708192a3b4c5d";
    l.ground(
        CLAIM_C,
        S_EXCERPT,
        S_SESSION,
        &[(S_SRC, sha)],
        "VERIFIED",
        "2026-12-09T14:00:02Z",
    );
    let wd = Wd {
        id: S_SRC.into(),
        tenant: S_TENANT.into(),
        purpose: S_PURPOSE.into(),
        by: S_BY.into(),
        route_kind: S_KIND.into(),
        effective: S_EFF.into(),
        never: vec![S_NEVER.into()],
    };
    let un = [S_UNOBS];
    l.revoke_as(
        false,
        W1,
        S_ROUTE,
        "leak_marker",
        "2026-12-10T10:00:00Z",
        &un,
        sha,
        &wd,
    );
    l.revoke_as(
        true,
        W1,
        S_ROUTE,
        "control_found",
        "2026-12-10T10:00:00Z",
        &un,
        sha,
        &wd,
    );
    l.revoke_as(
        false,
        W1,
        S_ROUTE,
        S_RULE,
        "2026-12-10T11:00:00Z",
        &un,
        sha,
        &wd,
    );
    l
}

fn local() -> Local {
    let mut lc = local_two(CLAIM_A);
    lc.occurrences[1].locator = S_LOCATOR.into();
    lc
}

fn verified_failed() -> Verified {
    let mut v = verified_ok();
    v.state = VerifyState::Failed;
    v.first_failed_index = Some(1);
    v.failures = vec![withsay_ledger::VerifyFailure {
        step: 3,
        at: "log/entries.jsonl:1".into(),
        message: format!("signature of {S_FAIL} does not verify"),
    }];
    v
}

fn args() -> Vec<String> {
    vec![
        CLAIM_A.to_string(),
        "E-0001".to_string(),
        format!("file:{S_PATH}"),
        format!("file:{S_LOCATOR}"),
        "sha256:7f3a0c1d9e2b".to_string(),
        String::new(),
    ]
}

fn build_with(l: &Led, lc: &Local, arg: &str, o: &Options) -> Doc {
    let s = resolve(&l.entries, Some(lc), Some(arg), o).unwrap_or_else(|e| panic!("{arg}: {e}"));
    build(&l.entries, Some(lc), &verified_failed(), &s, o).expect("builds")
}

fn shape(d: &Doc) -> (Vec<String>, Vec<String>) {
    let mut n: Vec<String> = d
        .nodes
        .iter()
        .map(|n| {
            format!(
                "{}|{}|{}",
                n.kind.as_str(),
                n.stage.as_str(),
                n.standing.as_str()
            )
        })
        .collect();
    let mut e: Vec<String> = d
        .edges
        .iter()
        .map(|e| {
            format!(
                "{}|{}|{}",
                e.kind.as_str(),
                e.basis.as_str(),
                e.class.as_str()
            )
        })
        .collect();
    n.sort();
    e.sort();
    (n, e)
}

#[test]
fn clear_mode_shows_the_sentinels_so_the_test_is_not_vacuous() {
    let (l, lc) = (sentinel_ledger(), local());
    let all: String = args()
        .iter()
        .map(|a| to_json(&build_with(&l, &lc, a, &opts())))
        .collect();
    let absent: Vec<&str> = ALL.iter().copied().filter(|s| !all.contains(*s)).collect();
    // Printed so a slot that never reaches a clear document is a known, listed gap and not a surprise.
    eprintln!("sentinels that never appear in clear output: {absent:?}");
    for s in [
        S_EXCERPT, S_SESSION, S_PATH, S_LOCATOR, S_SRC, S_ROUTE, S_TENANT, S_FAIL, S_RULE, S_KIND,
        S_NEVER,
    ] {
        assert!(
            all.contains(s),
            "{s} never reaches a clear document, so the redaction check proves nothing"
        );
    }
}

#[test]
fn no_sentinel_survives_redaction() {
    let (l, lc) = (sentinel_ledger(), local());
    for by in [RedactedBy::Flag, RedactedBy::Config] {
        let mut o = opts();
        o.redact = Some(by);
        for arg in args() {
            let d = build_with(&l, &lc, &arg, &o);
            for (name, out) in [("json", to_json(&d)), ("dot", to_dot(&d))] {
                for s in ALL {
                    assert!(!out.contains(s), "{s} leaked into {name} for {arg:?}");
                }
            }
            assert!(d.input.redacted && d.input.redacted_by == Some(by));
            assert_eq!(d.subject.query, None, "the argument as typed is omitted");
            assert!(d.ledger.failures.iter().all(|f| f.message.is_empty()));
        }
    }
}

#[test]
fn redaction_changes_no_structure() {
    let (l, lc) = (sentinel_ledger(), local());
    let mut r = opts();
    r.redact = Some(RedactedBy::Flag);
    for arg in args() {
        let clear = build_with(&l, &lc, &arg, &opts());
        let red = build_with(&l, &lc, &arg, &r);
        assert_eq!(shape(&clear), shape(&red), "{arg:?}");
        assert_eq!(clear.status, red.status);
        assert_eq!(clear.nodes.len(), red.nodes.len());
        assert_eq!(clear.evidence.len(), red.evidence.len());
        assert_eq!(
            clear.story.len(),
            red.story.len(),
            "{arg:?}\n{:#?}\n{:#?}",
            clear.story,
            red.story
        );
        // Labels are replaced, ids and hashes of receipts are kept as numbers and digests.
        assert!(red.nodes.iter().all(|n| n.label.chars().count() <= 80));
    }
}

#[test]
fn config_and_flag_differ_only_in_redacted_by() {
    let (l, lc) = (sentinel_ledger(), local());
    let (mut f, mut c) = (opts(), opts());
    f.redact = Some(RedactedBy::Flag);
    c.redact = Some(RedactedBy::Config);
    for arg in args() {
        let a = build_with(&l, &lc, &arg, &f);
        let mut b = build_with(&l, &lc, &arg, &c);
        assert_ne!(to_json(&a), to_json(&b));
        b.input.redacted_by = Some(RedactedBy::Flag);
        assert_eq!(to_json(&a), to_json(&b), "{arg:?}");
    }
}

#[test]
fn redacted_numbering_follows_clear_document_order() {
    let l = claim_ledger();
    let mut o = opts();
    o.redact = Some(RedactedBy::Flag);
    let d = doc(&l, Some(&local_two(CLAIM_A)), CLAIM_A, &o);
    // The first claim, session, erratum and file are #1 whatever their text was.
    for id in ["claim:#1", "session:#1", "erratum:#1"] {
        assert!(d.nodes.iter().any(|n| n.id == id), "{id}");
    }
    assert!(
        d.nodes
            .iter()
            .all(|n| !n.id.contains(CLAIM_A) && !n.id.contains("sess-a1"))
    );
}

#[test]
fn ledger_strings_outside_the_text_slots_are_escaped() {
    // Rule, route kind and probe kind are ledger strings that reach tags and fields.
    let evil = "x\u{202E}y\u{200B}z\nw";
    let mut l = Led::new();
    let wd = Wd {
        route_kind: evil.into(),
        ..Wd::default()
    };
    l.revoke_as(
        false,
        W1,
        "store:r0",
        evil,
        "2026-12-10T10:00:00Z",
        &["u"],
        SRC_SHA,
        &wd,
    );
    l.verdict(
        claim(CLAIM_A, "git.push", "pushed", "claude-code", "s"),
        Some(probe(evil, json!({}), json!({}), "2026-12-10T09:00:00Z")),
        "VERIFIED",
        "r",
    );
    for (arg, redact) in [
        (format!("sha256:{}", &SRC_SHA[..12]), None),
        (CLAIM_A.to_string(), None),
        (CLAIM_A.to_string(), Some(RedactedBy::Flag)),
    ] {
        let mut o = opts();
        o.redact = redact;
        let d = doc(&l, None, &arg, &o);
        for out in [to_json(&d), to_dot(&d)] {
            assert!(
                !out.contains('\u{202E}') && !out.contains('\u{200B}'),
                "{arg}"
            );
            assert!(!out.trim_end().contains("x\u{202E}"), "{arg}");
        }
        // No raw control character in any shown string (a DOT line break would be a forged line).
        let shown = [
            d.nodes
                .iter()
                .flat_map(|n| {
                    std::iter::once(n.label.clone())
                        .chain(n.tags.clone())
                        .chain(n.fields.iter().map(|f| f.1.clone()))
                })
                .collect::<Vec<_>>(),
            d.story.iter().map(|s| s.text.clone()).collect(),
        ]
        .concat();
        assert!(
            shown.iter().all(|t| !t.chars().any(char::is_control)),
            "{arg}: a control character reached a shown string"
        );
    }
}
