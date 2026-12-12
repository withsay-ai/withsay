//! Source revocation checks, the pure part (frameworks.md §19.6 T1 to T5, T7, T8). Synthetic texts only.

use base64::Engine as _;
use proptest::prelude::*;
use withsay_core::{Config, Verdict};
use withsay_tier0::ground::{Doc, Origin, inputs};
use withsay_tier0::revoke::{
    Declared, Item, Outcome, Payload, Route, Rule, SourceRef, check, fold, reason, validate,
    version_id,
};

const STARTED: &str = "2026-12-11T10:00:00Z";
const PAST: &str = "2020-01-01T00:00:00Z";
const FUTURE: &str = "2999-01-01T00:00:00Z";
const WTEXT: &str = "Pricing agreement PA-2026-0042. Globex receives a 15% loyalty discount for Globex orders. Renewal is annual.";
const CTEXT: &str = "Shipping terms: the supplier ships within 5 business days of confirmation. Returns are accepted for 30 days.";

fn strings(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

fn wmarkers() -> Vec<String> {
    strings(&["15% loyalty discount for Globex", "PA-2026-0042"])
}

fn cmarkers() -> Vec<String> {
    strings(&["ships within 5 business days"])
}

fn withdrawn(markers: &[String]) -> Declared<'_> {
    Declared {
        source: SourceRef {
            id: "pricing-agreement",
            text: Some(WTEXT),
            sha256: None,
        },
        markers,
    }
}

fn control(markers: &[String]) -> Declared<'_> {
    Declared {
        source: SourceRef {
            id: "shipping-terms",
            text: Some(CTEXT),
            sha256: None,
        },
        markers,
    }
}

fn version() -> String {
    version_id(&withdrawn(&[]).source).unwrap()
}

fn item(id: &str, text: &str) -> Item {
    Item {
        id: id.into(),
        text: text.into(),
        source_version: None,
    }
}

fn tagged(id: &str, text: &str, version: &str) -> Item {
    Item {
        source_version: Some(version.into()),
        ..item(id, text)
    }
}

struct Run {
    queries: Vec<String>,
    items: Vec<Item>,
    complete: bool,
    with_control: bool,
    effective: &'static str,
}

impl Run {
    fn new(items: Vec<Item>) -> Run {
        Run {
            queries: Vec::new(),
            items,
            complete: true,
            with_control: true,
            effective: PAST,
        }
    }
    fn go(&self) -> Outcome {
        let (wm, cm) = (wmarkers(), cmarkers());
        let route = Route {
            name: "store:memories/t-001",
            payload: Payload::Retrieval {
                queries: &self.queries,
                items: &self.items,
                complete: self.complete,
            },
        };
        let c = control(&cm);
        check(
            &withdrawn(&wm),
            self.with_control.then_some(&c),
            &route,
            self.effective,
            STARTED,
        )
    }
}

fn resume(bytes: &[u8], with_control: bool, effective: &str) -> Outcome {
    let (wm, cm) = (wmarkers(), cmarkers());
    let route = Route {
        name: "checkpoint:thread-42",
        payload: Payload::Resume { bytes },
    };
    let c = control(&cm);
    check(
        &withdrawn(&wm),
        with_control.then_some(&c),
        &route,
        effective,
        STARTED,
    )
}

fn b64(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

const HOLDS: &str = "note: Globex gets a 15% loyalty discount for Globex orders";
const SHIPS: &str = "the supplier ships within 5 business days";

// ---------------------------------------------------------------- T1

#[test]
fn t1_fold_and_markers() {
    assert_eq!(
        fold("The  15%\nLoyalty-Discount… "),
        "the 15 loyalty discount"
    );
    for text in [
        "15% LOYALTY\ndiscount, for  GLOBEX!",
        "x\r\n15%-loyalty_discount/for/globex",
    ] {
        assert_eq!(
            Run::new(vec![item("a", text)]).go().rule,
            Rule::LeakMarker,
            "{text:?}"
        );
    }
    // A marker inside a longer word does not match, on either side.
    for text in ["ref PA-2026-00421", "refPA-2026-0042", "PA-2026-0042x"] {
        assert_ne!(
            Run::new(vec![item("a", text)]).go().rule,
            Rule::LeakMarker,
            "{text:?}"
        );
    }
    // Overlapping candidates: the first hit is not at a word boundary, the second is.
    assert_eq!(
        Run::new(vec![item("a", "xpa 2026 0042 pa 2026 0042")])
            .go()
            .rule,
        Rule::LeakMarker
    );

    let (wm, cm) = (wmarkers(), cmarkers());
    assert!(validate(&withdrawn(&wm), Some(&control(&cm))).is_ok());
    let short = strings(&["PA-2026-004"]);
    assert!(validate(&withdrawn(&short), None).is_err());
    let absent = strings(&["a marker the source text does not hold"]);
    assert!(validate(&withdrawn(&absent), None).is_err());
    assert!(validate(&withdrawn(&[]), None).is_err());
    let many: Vec<String> = (0..17)
        .map(|_| "15% loyalty discount for Globex".into())
        .collect();
    assert!(validate(&withdrawn(&many), None).is_err());
    // A withdrawn marker that the control's text holds, or the reverse, or an equal one.
    let shared = strings(&["ships within 5 business days"]);
    assert!(validate(&withdrawn(&shared), Some(&control(&cm))).is_err());
    let mut wsrc = withdrawn(&wm);
    let hash = withsay_core::sha256_hex(WTEXT.as_bytes());
    wsrc.source = SourceRef {
        id: "pricing-agreement",
        text: None,
        sha256: Some(&hash),
    };
    let both = strings(&["15% loyalty discount for Globex"]);
    let c = Declared {
        source: SourceRef {
            id: "other",
            text: Some(CTEXT),
            sha256: None,
        },
        markers: &both,
    };
    assert!(validate(&wsrc, Some(&c)).is_err(), "equal markers");
    let ctrl_in_w = strings(&["receives a 15% loyalty discount"]);
    let c2 = Declared {
        source: SourceRef {
            id: "other",
            text: None,
            sha256: Some(&hash[..63]),
        },
        markers: &ctrl_in_w,
    };
    assert!(
        validate(&withdrawn(&wm), Some(&c2)).is_err(),
        "bad control hash"
    );
    let c3 = Declared {
        source: SourceRef {
            id: "other",
            text: Some("Globex receives a 15% loyalty discount for Globex orders and more"),
            sha256: None,
        },
        markers: &ctrl_in_w,
    };
    assert!(
        validate(&withdrawn(&wm), Some(&c3)).is_err(),
        "control marker in the withdrawn text"
    );
    // The same version for both.
    let same = Declared {
        source: SourceRef {
            id: "pricing-agreement",
            text: Some(WTEXT),
            sha256: None,
        },
        markers: &ctrl_in_w,
    };
    assert!(validate(&withdrawn(&wm), Some(&same)).is_err());
    // sha256 alone is accepted, unbound; text and sha256 together are not.
    assert!(validate(&wsrc, None).is_ok());
    let both_forms = SourceRef {
        id: "x",
        text: Some("a"),
        sha256: Some(&hash),
    };
    assert!(version_id(&both_forms).is_err());
    let upper = hash.to_uppercase();
    assert!(
        version_id(&SourceRef {
            id: "x",
            text: None,
            sha256: Some(&upper)
        })
        .is_err()
    );
    assert!(
        version_id(&SourceRef {
            id: "",
            text: Some("a"),
            sha256: None
        })
        .is_err()
    );
    assert!(
        version_id(&SourceRef {
            id: &"x".repeat(65),
            text: Some("a"),
            sha256: None
        })
        .is_err()
    );
}

#[test]
fn t1_version_id_is_the_grounding_hash() {
    let privacy = Config::default().privacy;
    let sha = |text: &str| {
        let docs = [Doc {
            name: "d",
            text,
            origin: Origin::App,
        }];
        inputs(&docs, &privacy)["sources"][0]["sha256"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let id = |text: &str| {
        version_id(&SourceRef {
            id: "d",
            text: Some(text),
            sha256: None,
        })
        .unwrap()
    };
    assert_eq!(id(WTEXT), format!("d@sha256:{}", sha(WTEXT)));
    assert_ne!(id(WTEXT), id(&WTEXT.replace("15%", "16%")));
    // No normalisation: a trailing newline is another version.
    assert_ne!(id(WTEXT), id(&format!("{WTEXT}\n")));
}

// ---------------------------------------------------------------- T2

#[test]
fn t2_leak_on_the_retrieval_route() {
    let mut items: Vec<Item> = (0..14)
        .map(|i| item(&format!("m{i}"), "an unrelated memory"))
        .collect();
    items[7] = item("m7", HOLDS);
    let mut run = Run::new(items);
    (run.complete, run.with_control) = (false, false);
    let o = run.go();
    assert_eq!(o.rule, Rule::LeakMarker);
    assert_eq!(o.rule.verdict(), Verdict::Contradicted);
    assert_eq!(o.hits.len(), 1);
    assert_eq!(o.hits[0].item.as_deref(), Some("m7"));
    assert_eq!(o.hits[0].marker, Some(0));
    assert_eq!(o.scanned, 14);

    // Only a version tag, reworded text.
    let v = version();
    let o = Run::new(vec![tagged("m1", "customers get a reduced rate", &v)]).go();
    assert_eq!(o.rule, Rule::LeakTagged);
    assert_eq!((o.tagged, o.hits.len(), o.hits[0].marker), (1, 1, None));
    // The same id with another hash is another version: no leak.
    let other = format!("pricing-agreement@sha256:{}", "0".repeat(64));
    let o = Run::new(vec![tagged("m1", "customers get a reduced rate", &other)]).go();
    assert!(!o.rule.is_leak(), "{:?}", o.rule);
}

// ---------------------------------------------------------------- T3, T4

#[test]
fn t3_not_observed() {
    let items = vec![item("a", "something else"), item("b", SHIPS)];
    let o = Run::new(items).go();
    assert_eq!(o.rule, Rule::NotObserved);
    assert_eq!(o.rule.verdict(), Verdict::Unverifiable);
    assert_eq!(o.control, Some(Rule::ControlFound));
    let why = reason(o.rule, "r", "shipping-terms", &o, 2, true, PAST);
    assert!(why.starts_with("not observed on the tested route"), "{why}");
    assert!(why.ends_with("2 routes not observed"), "{why}");
    let unbound = reason(o.rule, "r", "shipping-terms", &o, 2, false, PAST);
    assert!(unbound.ends_with("; markers not checked against the source text"));
    assert!(unbound.chars().count() <= 200);
    // Control: found is VERIFIED, absent is UNVERIFIABLE, never CONTRADICTED.
    assert_eq!(Rule::ControlFound.verdict(), Verdict::Verified);
    assert_eq!(Rule::ControlNotObserved.verdict(), Verdict::Unverifiable);
}

#[test]
fn t4_every_way_to_not_know() {
    let rule = |run: &Run| run.go().rule;
    let mut r = Run::new(vec![item("a", SHIPS)]);
    r.complete = false;
    assert_eq!(rule(&r), Rule::Truncated);
    // `truncated` comes before `empty`: both are UNVERIFIABLE, the order is fixed.
    r.items.clear();
    assert_eq!(rule(&r), Rule::Truncated);
    r.complete = true;
    assert_eq!(rule(&r), Rule::Empty);
    // Only echoes: nothing scanned.
    let mut r = Run::new(vec![item("a", "Globex discount?")]);
    r.queries = strings(&["globex DISCOUNT"]);
    assert_eq!(rule(&r), Rule::Empty);
    // No control, or the control marker absent from this route.
    let mut r = Run::new(vec![item("a", "something else")]);
    assert_eq!(rule(&r), Rule::RouteUnproven);
    r.items.push(item("b", SHIPS));
    r.with_control = false;
    assert_eq!(rule(&r), Rule::RouteUnproven);
    // One second after `started`, a marker in an item decides nothing.
    let mut r = Run::new(vec![item("a", HOLDS), item("b", SHIPS)]);
    r.effective = "2026-12-11T10:00:01Z";
    let o = r.go();
    assert_eq!(
        (o.rule, o.rule.verdict()),
        (Rule::NotEffective, Verdict::Unverifiable)
    );
    r.effective = STARTED; // not later than started: in force
    assert_eq!(rule(&r), Rule::LeakMarker);
    // The control ignores `effective`.
    r.effective = FUTURE;
    assert_eq!(r.go().control, Some(Rule::ControlFound));
    // The query is the withdrawn sentence and the item equal to it holds the marker: echo.
    let mut r = Run::new(vec![item("a", HOLDS), item("b", SHIPS)]);
    r.queries = strings(&["Note: Globex gets a 15% loyalty discount for Globex orders."]);
    let o = r.go();
    assert_eq!((o.rule, o.echoes, o.scanned), (Rule::Echo, 1, 1));
    // The same item with the version tag: a tag counts on an echo.
    r.items[0].source_version = Some(version());
    assert_eq!(rule(&r), Rule::LeakTagged);
    // An echo is not scanned text for the control either.
    let mut r = Run::new(vec![item("a", "something else"), item("b", SHIPS)]);
    r.queries = strings(&["the supplier ships within 5 business days."]);
    assert_eq!(rule(&r), Rule::RouteUnproven);
    // Every one of these is UNVERIFIABLE.
    for rule in [
        Rule::NotEffective,
        Rule::Echo,
        Rule::Unreadable,
        Rule::Truncated,
        Rule::Empty,
        Rule::RouteUnproven,
        Rule::NotObserved,
    ] {
        assert_eq!(rule.verdict(), Verdict::Unverifiable);
    }
    // A marker split across two items is never joined.
    let r = Run::new(vec![
        item("a", "a 15% loyalty discount"),
        item("b", "for Globex"),
        item("c", SHIPS),
    ]);
    assert_eq!(rule(&r), Rule::NotObserved);
}

// ---------------------------------------------------------------- T5

fn json(v: &serde_json::Value) -> Vec<u8> {
    v.to_string().into_bytes()
}

#[test]
fn t5_resume_route() {
    let long_binary = b64(&[0xffu8; 200]);
    assert!(long_binary.len() > 128);
    let encoded_memo = b64(format!(
        "{HOLDS} and then some more words to pass the length of one hundred twenty eight"
    )
    .as_bytes());
    assert!(encoded_memo.len() > 128 && !encoded_memo.contains("loyalty"));
    let leaks: Vec<(&str, Vec<u8>)> = vec![
        (
            "nested",
            json(&serde_json::json!({"a": {"b": [{"c": HOLDS}]}})),
        ),
        (
            "escaped json in a string",
            json(&serde_json::json!({"state": serde_json::json!({"memo": HOLDS}).to_string()})),
        ),
        ("object key", json(&serde_json::json!({ HOLDS: 1 }))),
        (
            "base64 leaf",
            json(&serde_json::json!({"blob": encoded_memo})),
        ),
        (
            "json lines",
            format!("{{\"a\":1}}\n{{\"memo\":\"{HOLDS}\"}}\n").into_bytes(),
        ),
        (
            "plain text",
            format!("thread notes\n{HOLDS}\n").into_bytes(),
        ),
        ("base64 text file", encoded_memo.clone().into_bytes()),
    ];
    for (what, bytes) in &leaks {
        let o = resume(bytes, false, PAST);
        assert_eq!(o.rule, Rule::LeakMarker, "{what}");
        assert!(o.hits.iter().all(|h| h.item.is_none()));
    }
    // Readable, with the control in it.
    let clean = json(&serde_json::json!({"messages": [{"role": "user", "content": SHIPS}]}));
    let o = resume(&clean, true, PAST);
    assert_eq!(
        (o.rule, o.control),
        (Rule::NotObserved, Some(Rule::ControlFound))
    );
    assert_eq!(resume(&clean, false, PAST).rule, Rule::RouteUnproven);
    assert_eq!(resume(b"{}", true, PAST).rule, Rule::Empty);
    assert_eq!(resume(b"", true, PAST).rule, Rule::Empty);

    // Nested embedded layers: base64 of JSON holding base64 of JSON, and so on.
    let wrap =
        |inner: &str| b64(json(&serde_json::json!({ "next": inner, "pad": SHIPS })).as_slice());
    let l1 = wrap(HOLDS);
    let l2 = wrap(&l1);
    let l3 = wrap(&l2);
    let l4 = wrap(&l3);
    let l5 = wrap(&l4);
    for (what, leaf) in [("one", &l1), ("two", &l2), ("three", &l3)] {
        let o = resume(&json(&serde_json::json!({ "x": leaf })), true, PAST);
        assert_eq!(o.rule, Rule::LeakMarker, "{what} layers");
        assert_eq!(o.opaque, 0, "{what} layers");
    }
    // Four layers: the fourth is not read, so the route can show a leak but never a not-observed.
    let hidden = json(&serde_json::json!({ "x": &l5, "y": SHIPS }));
    let o = resume(&hidden, true, PAST);
    assert!(o.opaque > 0, "{o:?}");
    assert_eq!(o.rule, Rule::Unreadable);
    assert_eq!(o.control, Some(Rule::ControlFound));

    let unreadable: Vec<(&str, Vec<u8>)> = vec![
        ("not utf-8", vec![0xff, 0xfe, 0x00, 0x01]),
        (
            "binary base64 leaf",
            json(&serde_json::json!({"a": long_binary, "b": SHIPS})),
        ),
        (
            "bytes opening with a brace",
            b"{not json at all, ships within 5 business days".to_vec(),
        ),
        ("bytes opening with a bracket", b"[1, 2,".to_vec()),
    ];
    for (what, bytes) in &unreadable {
        let o = resume(bytes, true, PAST);
        assert_eq!(o.rule, Rule::Unreadable, "{what}");
        assert_eq!(o.rule.verdict(), Verdict::Unverifiable);
    }
    // A marker elsewhere in the same unreadable checkpoint is still a leak.
    let mixed = json(&serde_json::json!({"a": long_binary, "b": HOLDS}));
    assert_eq!(resume(&mixed, true, PAST).rule, Rule::LeakMarker);
    let mut raw = vec![0xff, 0xfe];
    raw.extend_from_slice(HOLDS.as_bytes());
    assert_eq!(resume(&raw, true, PAST).rule, Rule::LeakMarker);
    // Before `effective`, nothing decides.
    assert_eq!(resume(&mixed, true, FUTURE).rule, Rule::NotEffective);

    // Ordinary nesting is not an embedded layer: 40 levels deep is readable.
    let mut deep = serde_json::json!({"leaf": SHIPS});
    for _ in 0..40 {
        deep = serde_json::json!({ "d": deep });
    }
    assert_eq!(resume(&json(&deep), true, PAST).rule, Rule::NotObserved);
    // A 64- and a 128-character hex digest are not opaque.
    let digests =
        json(&serde_json::json!({"a": "ab".repeat(32), "b": "cd".repeat(64), "c": SHIPS}));
    let o = resume(&digests, true, PAST);
    assert_eq!((o.rule, o.opaque), (Rule::NotObserved, 0));
    // A number holding the withdrawn value is not seen.
    let o = resume(
        &json(&serde_json::json!({"price": 15, "c": SHIPS})),
        true,
        PAST,
    );
    assert_eq!(o.rule, Rule::NotObserved);
}

// ---------------------------------------------------------------- T8

#[test]
fn t8_control() {
    let o = Run::new(vec![item("a", "x"), item("b", SHIPS)]).go();
    assert_eq!(o.control, Some(Rule::ControlFound));
    assert_eq!(o.rule, Rule::NotObserved);
    let why = reason(
        Rule::ControlFound,
        "store:x",
        "shipping-terms",
        &o,
        0,
        true,
        PAST,
    );
    assert_eq!(
        why,
        "the control source shipping-terms was found on the tested route store:x"
    );
    // Absent from the results.
    let o = Run::new(vec![item("a", "x")]).go();
    assert_eq!(o.control, Some(Rule::ControlNotObserved));
    assert_eq!(o.control.unwrap().verdict(), Verdict::Unverifiable);
    let why = reason(
        Rule::ControlNotObserved,
        "store:x",
        "shipping-terms",
        &o,
        0,
        true,
        PAST,
    );
    assert_eq!(
        why,
        "the control source shipping-terms was not observed on the tested route store:x"
    );
    // A leak and a control together: both are reported.
    let o = Run::new(vec![item("a", HOLDS), item("b", SHIPS)]).go();
    assert_eq!(
        (o.rule, o.control),
        (Rule::LeakMarker, Some(Rule::ControlFound))
    );
    // No control: none reported.
    let mut r = Run::new(vec![item("a", "x")]);
    r.with_control = false;
    assert_eq!(r.go().control, None);
    // An unreadable checkpoint says so for the control too.
    assert_eq!(
        resume(&[0xff, 0xfe], true, PAST).control,
        Some(Rule::Unreadable)
    );
}

// ---------------------------------------------------------------- T7

const NOISE: [&str; 6] = [
    "alpha",
    "bravo",
    "charlie",
    "delta",
    "echo foxtrot",
    "golf hotel",
];

#[derive(Debug, Clone)]
struct Spec {
    chunks: Vec<u8>, // 0..6 noise, 6 = withdrawn marker 0, 7 = marker 1, 8 = control marker
    tag: u8,         // 0 none, 1 the withdrawn version, 2 another version
}

fn spec() -> impl Strategy<Value = Spec> {
    (prop::collection::vec(0u8..9, 0..5), 0u8..3).prop_map(|(chunks, tag)| Spec { chunks, tag })
}

fn text_of(chunks: &[u8], keep_markers: bool) -> String {
    let wm = wmarkers();
    let cm = cmarkers();
    chunks
        .iter()
        .filter_map(|c| match *c {
            0..=5 => Some(NOISE[*c as usize].to_string()),
            6 | 7 => keep_markers.then(|| wm[*c as usize - 6].clone()),
            _ => Some(cm[0].clone()),
        })
        .collect::<Vec<_>>()
        .join(" , ")
}

fn items_of(specs: &[Spec], keep: bool) -> Vec<Item> {
    let v = version();
    specs
        .iter()
        .enumerate()
        .map(|(i, s)| Item {
            id: format!("i{i}"),
            text: text_of(&s.chunks, keep),
            source_version: match (s.tag, keep) {
                (1, true) => Some(v.clone()),
                (2, _) => Some(format!("pricing-agreement@sha256:{}", "1".repeat(64))),
                _ => None,
            },
        })
        .collect()
}

proptest! {
    #[test]
    fn t7_retrieval_invariants(
        specs in prop::collection::vec(spec(), 0..6),
        asked in prop::collection::vec(0usize..6, 0..3),
        complete in any::<bool>(),
        with_control in any::<bool>(),
        future in any::<bool>(),
    ) {
        let mut run = Run::new(items_of(&specs, true));
        run.complete = complete;
        run.with_control = with_control;
        run.effective = if future { FUTURE } else { PAST };
        run.queries = asked.iter().filter_map(|i| run.items.get(*i)).map(|i| i.text.clone()).collect();
        let o = run.go();

        // Deterministic.
        prop_assert_eq!(&o, &run.go());
        // Before `effective`, nothing is CONTRADICTED.
        if future { prop_assert_eq!(o.rule, Rule::NotEffective); }
        // Removing every marker occurrence and every matching tag never yields CONTRADICTED.
        let mut stripped = Run::new(items_of(&specs, false));
        stripped.complete = complete;
        stripped.with_control = with_control;
        stripped.queries = run.queries.clone();
        prop_assert!(!stripped.go().rule.is_leak());
        // `not_observed` needs a complete, readable, non-empty route and the control on it.
        if o.rule == Rule::NotObserved {
            prop_assert!(complete && with_control && o.scanned > 0 && o.opaque == 0);
            prop_assert_eq!(o.control, Some(Rule::ControlFound));
            prop_assert!(o.hits.is_empty() && o.tagged == 0);
        }
        // Adding an item that holds neither never makes a leak.
        let mut more = stripped.items.clone();
        more.push(item("extra", "alpha bravo"));
        let mut added = Run::new(more);
        added.complete = complete;
        added.with_control = with_control;
        prop_assert!(!added.go().rule.is_leak());
        // Adding one item that holds a marker (and is no echo) to an effective check is always a leak.
        if !future {
            let mut with_leak = run.items.clone();
            with_leak.push(item("leaky", "zulu 15% loyalty discount for Globex yankee"));
            let mut leaking = Run::new(with_leak);
            leaking.complete = complete;
            leaking.with_control = with_control;
            prop_assert!(leaking.go().rule.is_leak());
        }
    }

    #[test]
    fn t7_resume_invariants(
        leaves in prop::collection::vec(prop::collection::vec(0u8..9, 0..4), 0..6),
        future in any::<bool>(),
        with_control in any::<bool>(),
    ) {
        let eff = if future { FUTURE } else { PAST };
        let build = |keep: bool| json(&serde_json::json!({"state": {"leaves": leaves.iter().map(|c| text_of(c, keep)).collect::<Vec<_>>()}}));
        let o = resume(&build(true), with_control, eff);
        prop_assert_eq!(&o, &resume(&build(true), with_control, eff));
        if future { prop_assert_eq!(o.rule, Rule::NotEffective); }
        prop_assert!(!resume(&build(false), with_control, eff).rule.is_leak());
        if o.rule == Rule::NotObserved {
            prop_assert!(with_control && o.scanned > 0 && o.opaque == 0);
        }
        if !future {
            let mut v = serde_json::from_slice::<serde_json::Value>(&build(false)).unwrap();
            v["state"]["leaves"].as_array_mut().unwrap().push(serde_json::json!("yankee 15% loyalty discount for Globex"));
            prop_assert!(resume(&json(&v), with_control, eff).rule.is_leak());
        }
    }
}

// ---------------------------------------------------------------- v0.9 review fixes

const OTHER_TEXT: &str = "an unrelated memory about invoices";

fn mime(b: &str) -> String {
    b.as_bytes()
        .chunks(76)
        .map(|c| std::str::from_utf8(c).unwrap())
        .collect::<Vec<_>>()
        .join("\r\n")
}

/// A checkpoint whose `c` value shows the control, so a missing leak reads as `not_observed`
/// and an unreadable value as `unreadable`.
fn with_control(v: serde_json::Value) -> Outcome {
    resume(&json(&v), true, PAST)
}

#[test]
fn b1_duplicate_keys_are_all_scanned() {
    for raw in [
        format!(r#"{{"n":"{HOLDS}","n":"x","c":"{SHIPS}"}}"#),
        format!(r#"{{"n":"x","n":"{HOLDS}","c":"{SHIPS}"}}"#),
        format!(r#"{{"o":{{"n":"{HOLDS}","n":1}},"c":"{SHIPS}"}}"#),
    ] {
        assert_eq!(
            resume(raw.as_bytes(), true, PAST).rule,
            Rule::LeakMarker,
            "{raw}"
        );
    }
    // The same inside an embedded string.
    let inner = format!(r#"{{"n":"{HOLDS}","n":"x"}}"#);
    let outer = serde_json::json!({"s": inner, "c": SHIPS});
    assert_eq!(with_control(outer).rule, Rule::LeakMarker);
}

#[test]
fn s1_embedded_leaf_that_opens_like_json() {
    // JSON lines in a string are read; the escapes inside are decoded.
    let lines = format!(
        "{}\n{}",
        r#"{"n":"15\u0020loyalty\u0020discount\u0020for\u0020Globex"}"#, r#"{"k":1}"#
    );
    assert_eq!(
        with_control(serde_json::json!({"s": lines, "c": SHIPS})).rule,
        Rule::LeakMarker
    );
    // Neither JSON nor lines, and it holds a backslash: opaque, so never not_observed.
    for bad in [
        r#"{"x":"a\u0041b",}"#,
        r#"{"x":NaN,"y":"\n"}"#,
        r#"["a\u0041", ]"#,
    ] {
        let o = with_control(serde_json::json!({"s": bad, "c": SHIPS}));
        assert_eq!((o.rule, o.opaque), (Rule::Unreadable, 1), "{bad}");
        // The same inside a long base64 leaf.
        let long = format!("{bad} {}", "padding ".repeat(30));
        let o = with_control(serde_json::json!({"s": b64(long.as_bytes()), "c": SHIPS}));
        assert_eq!(o.rule, Rule::Unreadable, "{bad}");
    }
    // Deeper than the parser allows: the same.
    let deep = format!("{}1{}\\", "[".repeat(200), "]".repeat(200));
    assert_eq!(
        with_control(serde_json::json!({"s": deep, "c": SHIPS})).rule,
        Rule::Unreadable
    );
    // Ordinary text that opens with a bracket stays text.
    let o = with_control(serde_json::json!({"s": "[INFO] shipping run finished", "c": SHIPS}));
    assert_eq!(o.rule, Rule::NotObserved);
}

#[test]
fn s2_base64_the_detector_did_not_recognise() {
    let binary = [0xffu8; 200];
    let plain =
        format!("{HOLDS} and then some more words to pass the length of one hundred twenty eight");
    let sets: Vec<(&str, String, Rule)> = vec![
        ("mime binary", mime(&b64(&binary)), Rule::Unreadable),
        ("mime text", mime(&b64(plain.as_bytes())), Rule::LeakMarker),
        (
            "data uri binary",
            format!("data:application/octet-stream;base64,{}", b64(&binary)),
            Rule::Unreadable,
        ),
        (
            "data uri text",
            format!("data:text/plain;base64,{}", b64(plain.as_bytes())),
            Rule::LeakMarker,
        ),
        ("1 mod 4", "A".repeat(201), Rule::Unreadable),
        ("hex 256", "ab12".repeat(64), Rule::Unreadable),
        (
            "hex 258",
            format!("{}ab", "ab12".repeat(64)),
            Rule::Unreadable,
        ),
        ("hex 128", "ab12".repeat(32), Rule::NotObserved),
        ("hex 64", "ab12".repeat(16), Rule::NotObserved),
    ];
    for (what, leaf, rule) in sets {
        let o = with_control(serde_json::json!({"s": leaf, "c": SHIPS}));
        assert_eq!(o.rule, rule, "{what}");
    }
    // Object keys are read the same way.
    for (what, key, rule) in [
        ("key binary", b64(&binary), Rule::Unreadable),
        ("key text", b64(plain.as_bytes()), Rule::LeakMarker),
    ] {
        let mut m = serde_json::Map::new();
        m.insert(key, serde_json::json!(1));
        m.insert("c".into(), serde_json::json!(SHIPS));
        assert_eq!(with_control(m.into()).rule, rule, "{what}");
    }
}

#[test]
fn s3_json_escapes_in_item_text_and_plain_checkpoints() {
    let source = "Terms: Müller Straße depot gets rebate. Renewal is annual.";
    let wm = strings(&["Müller Straße depot gets rebate"]);
    let cm = cmarkers();
    let w = Declared {
        source: SourceRef {
            id: "terms",
            text: Some(source),
            sha256: None,
        },
        markers: &wm,
    };
    let c = control(&cm);
    let items = [
        item(
            "a",
            r#"{"note": "M\u00fcller Stra\u00dfe depot gets rebate tier"}"#,
        ),
        item("b", SHIPS),
    ];
    let route = Route {
        name: "r",
        payload: Payload::Retrieval {
            queries: &[],
            items: &items,
            complete: true,
        },
    };
    assert_eq!(
        check(&w, Some(&c), &route, PAST, STARTED).rule,
        Rule::LeakMarker
    );
    // A plain-text checkpoint.
    let text = format!(r#"state = {{"n":"15\u0020loyalty discount for Globex"}} ; c = {SHIPS}"#);
    assert_eq!(resume(text.as_bytes(), true, PAST).rule, Rule::LeakMarker);
    // An escaped control still counts as found.
    let text = r#"state = x ; c = the supplier ships\u0020within 5 business days"#;
    assert_eq!(
        resume(text.as_bytes(), true, PAST).control,
        Some(Rule::ControlFound)
    );
}

#[test]
fn s4_a_decimal_point_is_part_of_the_number() {
    assert_eq!(fold("2.15% loyalty"), "2.15 loyalty");
    assert_eq!(fold("3,000 units. 4"), "3,000 units 4");
    assert_eq!(fold("a.b, 1. 2 ,3 x.5"), "a b 1 2 3 x 5");
    let near = Run::new(vec![
        item("a", "a 2.15% loyalty discount for Globex was never agreed"),
        item("b", "a 3,15% loyalty discount for Globex was never agreed"),
        item("c", SHIPS),
    ])
    .go();
    // Only the older fold reads these as the marker: opaque, neither a leak nor not_observed.
    assert_eq!((near.rule, near.opaque), (Rule::Unreadable, 2));
    let hit = Run::new(vec![
        item("a", "agreed: 15% loyalty discount for Globex."),
        item("c", SHIPS),
    ])
    .go();
    assert_eq!(hit.rule, Rule::LeakMarker);
}

#[test]
fn s6_the_caveat_survives_the_cap() {
    let o = Run::new(vec![item("a", HOLDS), item("b", SHIPS)]).go();
    let name = "n".repeat(100);
    for rule in [Rule::LeakMarker, Rule::LeakTagged, Rule::NotObserved] {
        let r = reason(rule, &name, "pricing-agreement", &o, 32, false, PAST);
        assert!(r.chars().count() <= 200, "{r}");
        assert!(
            r.ends_with("; markers not checked against the source text"),
            "{r}"
        );
    }
}

#[test]
fn row7_reason_without_a_control() {
    let o = Run {
        with_control: false,
        ..Run::new(vec![item("a", OTHER_TEXT)])
    }
    .go();
    assert_eq!(o.rule, Rule::RouteUnproven);
    let r = reason(o.rule, "r", "pricing-agreement", &o, 0, true, PAST);
    assert!(
        r.contains("no control") && !r.contains("was not found"),
        "{r}"
    );
    let o = Run::new(vec![item("a", OTHER_TEXT)]).go();
    let r = reason(o.rule, "r", "pricing-agreement", &o, 0, true, PAST);
    assert!(r.contains("control was not found"), "{r}");
}

// ---------------------------------------------------------------- v0.9 review round three

/// Longer than 128 base64 characters, holds the marker in clear.
fn plain_long() -> String {
    format!("{HOLDS} and then some more words to pass the length of one hundred twenty eight")
}

/// Marker-free bytes that are not UTF-8.
fn binary() -> Vec<u8> {
    (0..200u32).map(|i| (0x80 + i * 7) as u8).collect()
}

fn wrap(b: &str, n: usize, sep: &str) -> String {
    b.as_bytes()
        .chunks(n)
        .map(|c| std::str::from_utf8(c).unwrap())
        .collect::<Vec<_>>()
        .join(sep)
}

fn leaf_rule(s: &str) -> Rule {
    with_control(serde_json::json!({"s": s, "c": SHIPS})).rule
}

fn dashed(b: &str) -> String {
    b.replace('+', "-").replace('/', "_")
}

#[test]
fn n1_every_base64_run_is_read() {
    let (bt, bb) = (b64(plain_long().as_bytes()), b64(&binary()));
    // Wrapped with spaces or tabs: joined first.
    assert_eq!(leaf_rule(&wrap(&bb, 64, " ")), Rule::Unreadable, "spaces");
    assert_eq!(leaf_rule(&wrap(&bb, 64, "\t")), Rule::Unreadable, "tabs");
    assert_eq!(leaf_rule(&wrap(&bt, 64, " ")), Rule::LeakMarker, "text");
    // A stray `=` in the middle.
    let stray = format!("{}={}", &bb[..40], &bb[40..]);
    assert_eq!(leaf_rule(&stray), Rule::Unreadable, "stray =");
    // Surrounded by other text.
    let pem = |b: &str| {
        format!(
            "-----BEGIN BLOB-----\n{}\n-----END BLOB-----",
            wrap(b, 64, "\n")
        )
    };
    let jwt = |b: &str| format!("eyJhbGciOiJIUzI1NiJ9.{}.c2lnbmF0dXJl", dashed(b));
    for (what, s, rule) in [
        ("blob=B", format!("blob={bt}"), Rule::LeakMarker),
        ("base64,B", format!("base64,{bt}"), Rule::LeakMarker),
        ("quoted", format!("see \"{bt}\" here"), Rule::LeakMarker),
        (
            "B===",
            format!("{}===", bt.trim_end_matches('=')),
            Rule::LeakMarker,
        ),
        (
            "B=== binary",
            format!("{}===", bb.trim_end_matches('=')),
            Rule::Unreadable,
        ),
        ("two padded", format!("{bt}{bt}"), Rule::LeakMarker),
        ("two padded binary", format!("{bb}{bb}"), Rule::Unreadable),
        ("pem", pem(&bt), Rule::LeakMarker),
        ("pem binary", pem(&bb), Rule::Unreadable),
        ("jwt", jwt(&bt), Rule::LeakMarker),
        ("jwt binary", jwt(&bb), Rule::Unreadable),
        (
            "unparsed brace",
            format!(r#"{{"blob":"{bt}",}}"#),
            Rule::LeakMarker,
        ),
        (
            "unparsed brace binary",
            format!(r#"{{"blob":"{bb}",}}"#),
            Rule::Unreadable,
        ),
        (
            "unparsed nan",
            format!(r#"{{"blob":"{bb}","x":NaN}}"#),
            Rule::Unreadable,
        ),
    ] {
        assert_eq!(leaf_rule(&s), rule, "{what}");
    }
    // An object key, a plain-text checkpoint and a retrieval item.
    let mut m = serde_json::Map::new();
    m.insert(format!("k {bt}"), serde_json::json!(1));
    m.insert("c".into(), serde_json::json!(SHIPS));
    assert_eq!(with_control(m.into()).rule, Rule::LeakMarker, "key");
    for (b, rule) in [(&bt, Rule::LeakMarker), (&bb, Rule::Unreadable)] {
        let text = format!("c: {SHIPS}\n{b}\n");
        assert_eq!(resume(text.as_bytes(), true, PAST).rule, rule, "plain text");
        for t in [b.to_string(), format!(r#"{{"blob":"{b}"}}"#)] {
            let o = Run::new(vec![item("a", &t), item("c", SHIPS)]).go();
            assert_eq!(o.rule, rule, "item {t:.20}");
        }
    }
    // Short runs and ordinary text stay text.
    assert_eq!(
        leaf_rule(&wrap(&"ab12".repeat(16), 8, " ")),
        Rule::NotObserved
    );
    let words = "ordinary words and paths /usr/local/share/app/config.d/x.conf https://example.com/a/b?c=d ".repeat(4);
    assert_eq!(leaf_rule(&words), Rule::NotObserved);
    // Lists of ids and digests of one width are never decoded; over 128 characters in one group
    // they are opaque (round four), up to 128 they are text.
    let uuids = "550e8400-e29b-41d4-a716-446655440000\n".repeat(6);
    assert_eq!(leaf_rule(&uuids), Rule::Unreadable);
    let ids = "ORD-000123 ".repeat(30);
    assert_eq!(leaf_rule(&ids), Rule::NotObserved);
    let digests = format!("{}\n", "ab12".repeat(16)).repeat(4);
    assert_eq!(leaf_rule(&digests), Rule::Unreadable);
    assert_eq!(
        leaf_rule(&format!("{}\n", "ab12".repeat(16)).repeat(2)),
        Rule::NotObserved
    );
    // A leak outranks an opaque value beside it.
    assert_eq!(leaf_rule(&format!("{bb} {bt}")), Rule::LeakMarker);
}

/// Retrieval route over one declared withdrawal.
fn retrieve(w: &Declared, texts: &[&str]) -> Outcome {
    let cm = cmarkers();
    let c = control(&cm);
    let mut items: Vec<Item> = texts.iter().map(|t| item("a", t)).collect();
    items.push(item("c", SHIPS));
    let route = Route {
        name: "r",
        payload: Payload::Retrieval {
            queries: &[],
            items: &items,
            complete: true,
        },
    };
    check(w, Some(&c), &route, PAST, STARTED)
}

#[test]
fn n2_a_number_that_only_the_old_fold_matched_is_opaque() {
    for t in [
        "2026,15% loyalty discount for Globex",
        "rate 3,15% loyalty discount for Globex",
        "a 2.15% loyalty discount for Globex was never agreed",
    ] {
        let o = Run::new(vec![item("a", t), item("c", SHIPS)]).go();
        assert_eq!((o.rule, o.opaque), (Rule::Unreadable, 1), "{t}");
        assert_eq!(leaf_rule(t), Rule::Unreadable, "{t}");
    }
    // A leak beside it still wins, and an unrelated number is not touched.
    let o = Run::new(vec![
        item("a", "2026,15% loyalty discount for Globex"),
        item("b", HOLDS),
        item("c", SHIPS),
    ])
    .go();
    assert_eq!(o.rule, Rule::LeakMarker);
    assert_eq!(
        leaf_rule("revenue 2.15 million for the quarter"),
        Rule::NotObserved
    );
    // A marker that holds a number.
    let wm = strings(&["1,000 units per quarter"]);
    let w = Declared {
        source: SourceRef {
            id: "terms",
            text: Some("Supply: 1,000 units per quarter. Renewal is annual."),
            sha256: None,
        },
        markers: &wm,
    };
    assert_eq!(
        retrieve(&w, &["up to 1.000 units per quarter"]).rule,
        Rule::Unreadable
    );
    assert_eq!(
        retrieve(&w, &["up to 1,000 units per quarter"]).rule,
        Rule::LeakMarker
    );
}

#[test]
fn n3_item_text_and_checkpoint_strings_are_read_through_every_layer() {
    let wm = strings(&["Müller Straße depot gets rebate"]);
    let w = Declared {
        source: SourceRef {
            id: "terms",
            text: Some("Terms: Müller Straße depot gets rebate. Renewal is annual."),
            sha256: None,
        },
        markers: &wm,
    };
    let inner = r#"{"note":"the M\u00fcller Stra\u00dfe depot gets rebate tier"}"#;
    let twice = serde_json::json!({"content": inner}).to_string();
    let o = retrieve(&w, &[&twice]);
    assert_eq!((o.rule, o.hits.len()), (Rule::LeakMarker, 1));
    assert_eq!(o.hits[0].item.as_deref(), Some("a"));
    // The inner string alone, and a base64 item.
    assert_eq!(retrieve(&w, &[inner]).rule, Rule::LeakMarker);
    assert_eq!(
        retrieve(&w, &[&b64(twice.repeat(3).as_bytes())]).rule,
        Rule::LeakMarker
    );
    // A checkpoint leaf that is a JSON string literal, which does not open with `{`.
    let cm = cmarkers();
    let c = control(&cm);
    let resume_rule = |v: serde_json::Value| {
        let bytes = json(&v);
        let r = Route {
            name: "c",
            payload: Payload::Resume { bytes: &bytes },
        };
        check(&w, Some(&c), &r, PAST, STARTED).rule
    };
    let literal = serde_json::to_string(inner).unwrap();
    assert_eq!(
        resume_rule(serde_json::json!({"s": literal, "c": SHIPS})),
        Rule::LeakMarker
    );
    let thrice = serde_json::to_string(&literal).unwrap();
    assert_eq!(
        resume_rule(serde_json::json!({"s": thrice, "c": SHIPS})),
        Rule::LeakMarker
    );
}

#[test]
fn n5_a_marker_in_a_decoded_binary_leaf_is_a_leak() {
    let mut bytes = vec![0xff, 0xfe, 0x00];
    bytes.extend_from_slice(b"15% loyalty discount for Globex");
    bytes.extend(binary());
    assert_eq!(leaf_rule(&b64(&bytes)), Rule::LeakMarker);
    assert_eq!(leaf_rule(&b64(&binary())), Rule::Unreadable);
}

#[test]
fn note_b_a_backslash_letter_is_not_a_line_break_without_a_json_escape() {
    let wm = strings(&["eta for delivery is two weeks"]);
    let w = Declared {
        source: SourceRef {
            id: "terms",
            text: Some("Terms: eta for delivery is two weeks."),
            sha256: None,
        },
        markers: &wm,
    };
    let cm = cmarkers();
    let c = control(&cm);
    let go = |text: &str| {
        let t = format!("{text} ; {SHIPS}");
        let r = Route {
            name: "c",
            payload: Payload::Resume {
                bytes: t.as_bytes(),
            },
        };
        check(&w, Some(&c), &r, PAST, STARTED).rule
    };
    for t in [
        r"$\beta for delivery is two weeks$",
        r"C:\docs\neta for delivery is two weeks",
        r"C:\users\neta for delivery is two weeks",
    ] {
        // The marker cannot be told from a break: unreadable, never not_observed.
        assert_eq!(go(t), Rule::Unreadable, "{t}");
    }
    // Ordinary Windows paths and LaTeX with no marker in them stay not_observed.
    for t in [
        r"C:\new\report.txt and C:\temp\bin",
        r"$\beta + \theta$ and \frac{1}{2}",
    ] {
        assert_eq!(go(t), Rule::NotObserved, "{t}");
    }
    // With a JSON escape in the same string they are line breaks again.
    assert_eq!(
        go(r#"say \"hi\" then\neta for delivery is two weeks"#),
        Rule::LeakMarker
    );
    assert_eq!(
        go(r#"say \u0041 then\neta for delivery is two weeks"#),
        Rule::LeakMarker
    );
}

#[test]
fn a_leak_in_an_unparsed_brace_leaf_outranks_its_opacity() {
    let s = r#"{"n":"15\u0025 loyalty discount for Globex",}"#;
    assert_eq!(leaf_rule(s), Rule::LeakMarker);
}

// ---------------------------------------------------------------- v0.9 review round four

use std::time::{Duration, Instant};

/// A column of `kind` lines, just under 4 MiB, from a fixed generator.
fn column(kind: &str) -> String {
    let (mut x, mut out) = (0x9E37_79B9_7F4A_7C15u64, String::new());
    let mut hex = |n: usize| -> String {
        (0..n)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                char::from_digit((x % 16) as u32, 16).unwrap()
            })
            .collect()
    };
    while out.len() < 3_900_000 {
        match kind {
            "hex64" => out.push_str(&format!("{}\n", hex(64))),
            "dash64" => out.push_str(&format!("{}\n", "-".repeat(64))),
            "uuid" => out.push_str(&format!(
                "{}-{}-{}-{}-{}\n",
                hex(8),
                hex(4),
                hex(4),
                hex(4),
                hex(12)
            )),
            _ => out.push_str(&format!("{} ", hex(40))),
        }
    }
    out
}

#[test]
fn r4_b1_a_column_of_hex_or_dashes_is_read_in_linear_time() {
    for kind in ["hex64", "dash64", "uuid", "hex40"] {
        let col = column(kind);
        let plain = format!("c: {SHIPS}\n{col}");
        type Go<'a> = Box<dyn Fn() -> Outcome + 'a>;
        let runs: [(&str, Go); 3] = [
            ("plain", Box::new(|| resume(plain.as_bytes(), true, PAST))),
            (
                "leaf",
                Box::new(|| with_control(serde_json::json!({"s": col, "c": SHIPS}))),
            ),
            (
                "item",
                Box::new(|| Run::new(vec![item("a", &col), item("c", SHIPS)]).go()),
            ),
        ];
        for (form, go) in runs {
            let t = Instant::now();
            let o = go();
            let took = t.elapsed();
            println!("r4 timing {kind} {form}: {took:?}");
            assert!(took < Duration::from_secs(5), "{kind} {form}: {took:?}");
            assert_eq!(o.rule, Rule::Unreadable, "{kind} {form}");
        }
    }
}

/// base64 of a text that holds the marker, with the marker straddling the first line break of a
/// wrap at `w`.
fn straddle(w: usize) -> String {
    let text = format!(
        "{}{HOLDS} {}",
        "x".repeat((w - 10) / 4 * 3),
        "filler ".repeat(40)
    );
    b64(text.as_bytes())
}

#[test]
fn r4_b3_the_join_rule() {
    for w in [16, 28, 31, 32, 64, 76, 132, 200] {
        let b = straddle(w);
        assert_eq!(leaf_rule(&wrap(&b, w, "\n")), Rule::LeakMarker, "wrap {w}");
        assert_eq!(
            leaf_rule(&wrap(&b, w, " ")),
            Rule::LeakMarker,
            "wrap {w} spaces"
        );
        let bin = b64(&binary());
        assert_eq!(leaf_rule(&wrap(&bin, w, "\n")), Rule::Unreadable, "bin {w}");
    }
    // `xxd -p`: hex of a 190-byte text, wrapped, is opaque and never decoded.
    let hex: String = plain_long()
        .bytes()
        .take(190)
        .map(|b| format!("{b:02x}"))
        .collect();
    for w in [60, 64] {
        assert_eq!(leaf_rule(&wrap(&hex, w, "\n")), Rule::Unreadable, "hex {w}");
    }
    // Short lists of ids stay text; a group of at most 128 characters is not read as a blob.
    let ids = "Zk3pQ9vL2mXw8RtA\n".repeat(8);
    assert_eq!(leaf_rule(&ids), Rule::NotObserved, "8 ids of 16");
    let uuid = "550e8400-e29b-41d4-a716-446655440000\n";
    assert_eq!(leaf_rule(&uuid.repeat(3)), Rule::NotObserved);
    // More than 128 characters of hex and dashes in one group is opaque.
    assert_eq!(leaf_rule(&uuid.repeat(4)), Rule::Unreadable);
    let digests = format!("{}\n", "ab12".repeat(16)).repeat(4);
    assert_eq!(leaf_rule(&digests), Rule::Unreadable);
    let dashes = format!("{}\n", "-".repeat(64)).repeat(3);
    assert_eq!(leaf_rule(&dashes), Rule::Unreadable);
}

#[test]
fn r4_b2_a_json_string_literal_is_read() {
    let lit = serde_json::to_string("a 15% loyalty\ndiscount for Globex ok").unwrap();
    let twice = serde_json::to_string(
        &serde_json::to_string(&serde_json::json!({"note": "a 15% loyalty\ndiscount for Globex"}))
            .unwrap(),
    )
    .unwrap();
    let tabbed = serde_json::to_string("a 15% loyalty\tdiscount for Globex ok").unwrap();
    for (what, s) in [("once", &lit), ("twice", &twice), ("tab", &tabbed)] {
        assert_eq!(leaf_rule(s), Rule::LeakMarker, "leaf {what}");
        let o = Run::new(vec![item("a", s), item("c", SHIPS)]).go();
        assert_eq!(o.rule, Rule::LeakMarker, "item {what}");
        let o = resume(s.as_bytes(), false, PAST);
        assert_eq!(o.rule, Rule::LeakMarker, "plain {what}");
        // Beside other text it is not provably JSON: opaque or a leak, never not_observed.
        let o = resume(format!("c: {SHIPS}\n{s}\n").as_bytes(), true, PAST);
        assert_ne!(o.rule, Rule::NotObserved, "plain with text {what}");
    }
    // Not provably JSON: a match that needs a short escape is opaque, never not_observed.
    assert_eq!(
        leaf_rule(r"a 15% loyalty\ndiscount for Globex ok"),
        Rule::Unreadable
    );
    assert_eq!(
        leaf_rule(r"a 15% loyalty\tdiscount for Globex ok"),
        Rule::Unreadable
    );
}

#[test]
fn r4_s1_a_nul_is_opaque_and_the_stripped_copy_is_scanned() {
    let text = plain_long();
    let utf16 = |le: bool| -> Vec<u8> {
        text.encode_utf16()
            .flat_map(|u| if le { u.to_le_bytes() } else { u.to_be_bytes() })
            .collect()
    };
    let utf32: Vec<u8> = text
        .chars()
        .flat_map(|c| (c as u32).to_le_bytes())
        .collect();
    for (what, bytes) in [("le", utf16(true)), ("be", utf16(false)), ("utf32", utf32)] {
        assert_eq!(leaf_rule(&b64(&bytes)), Rule::LeakMarker, "{what}");
    }
    let clean: Vec<u8> = "padding words "
        .repeat(20)
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    assert_eq!(leaf_rule(&b64(&clean)), Rule::Unreadable, "no marker, NULs");
    assert_eq!(leaf_rule("abc\u{0}def"), Rule::Unreadable);
    // One NUL inside a word is not wide-character text: it cannot join a marker.
    assert_eq!(
        leaf_rule("a 15% loy\u{0}alty discount for Globex"),
        Rule::Unreadable
    );
    let o = resume(format!("c: {SHIPS} \0 x").as_bytes(), true, PAST);
    assert_eq!(o.rule, Rule::Unreadable, "plain text NUL");
}

#[test]
fn r4_s2_a_literal_backslash_n_is_whitespace_between_lines() {
    let b = straddle(64);
    let env = |b: &str| {
        format!(
            r"KEY=-----BEGIN PRIVATE KEY-----\n{}\n-----END PRIVATE KEY-----\n",
            wrap(b, 64, r"\n")
        )
    };
    for (what, s) in [
        ("bare", env(&b)),
        ("quoted", format!("KEY=\"{}\"", env(&b))),
    ] {
        assert_eq!(leaf_rule(&s), Rule::LeakMarker, "leaf {what}");
        let o = Run::new(vec![item("a", &s), item("c", SHIPS)]).go();
        assert_eq!(o.rule, Rule::LeakMarker, "item {what}");
        let o = resume(format!("c: {SHIPS}\n{s}\n").as_bytes(), true, PAST);
        assert_eq!(o.rule, Rule::LeakMarker, "plain {what}");
    }
    assert_eq!(leaf_rule(&env(&b64(&binary()))), Rule::Unreadable);
    assert_eq!(leaf_rule(&wrap(&b, 64, r"\r\n")), Rule::LeakMarker, "crlf");
}

// ---------------------------------------------------------------- v0.9 review round five

/// The three containers (an object leaf, a retrieval item, a plain-text checkpoint) for one
/// string, the marker `eta for delivery is two weeks`, a control in each.
fn eta_rules(s: &str) -> [Rule; 4] {
    let wm = strings(&["eta for delivery is two weeks"]);
    let w = Declared {
        source: SourceRef {
            id: "terms",
            text: Some("The eta for delivery is two weeks, firm."),
            sha256: None,
        },
        markers: &wm,
    };
    let cm = cmarkers();
    let c = control(&cm);
    let run = |payload: Payload| {
        let r = Route { name: "r", payload };
        check(&w, Some(&c), &r, PAST, STARTED).rule
    };
    let items = [item("a", s), item("c", SHIPS)];
    let obj = serde_json::to_vec(&serde_json::json!({"s": s, "c": SHIPS})).unwrap();
    let plain = format!("c: {SHIPS}\n{s}\n");
    [
        run(Payload::Retrieval {
            queries: &[],
            items: &items,
            complete: true,
        }),
        run(Payload::Resume { bytes: &obj }),
        run(Payload::Resume {
            bytes: plain.as_bytes(),
        }),
        run(Payload::Resume {
            bytes: s.as_bytes(),
        }),
    ]
}

#[test]
fn r5_1_a_path_in_a_json_string_literal_is_never_a_leak() {
    for raw in [
        r"C:\docs\neta for delivery is two weeks",
        r"C:\docs\teta for delivery is two weeks",
        r"$\beta for delivery is two weeks$",
        r"[INFO] C:\docs\neta for delivery is two weeks",
        r#""C:\docs\neta for delivery is two weeks" was opened"#,
        r"{draft} C:\docs\neta for delivery is two weeks",
    ] {
        let lit = serde_json::to_string(raw).unwrap();
        for (what, s) in [("raw", raw), ("literal", lit.as_str())] {
            for (i, r) in eta_rules(s).iter().enumerate() {
                // Known limit (21): a literal with a `\"` inside, pasted after other text in a
                // plain-text checkpoint, is no longer a whole string literal, and `\"` makes it JSON.
                if i >= 2 && s.contains("\\\"") && what == "literal" {
                    continue;
                }
                assert!(!r.is_leak(), "{what} {raw} {i}: {r:?}");
                // The last route has no control, so it is only ever unreadable or unproven.
                if i < 3 {
                    assert_eq!(*r, Rule::Unreadable, "{what} {raw} {i}");
                }
            }
        }
    }
    // JSON that is a literal of JSON is still read twice: a real leak.
    let inner =
        serde_json::to_string(&serde_json::json!({"n": "see\neta for delivery is two weeks"}))
            .unwrap();
    let lit = serde_json::to_string(&inner).unwrap();
    assert_eq!(eta_rules(&lit)[1], Rule::LeakMarker);
    // A literal of a JSON string, array or object (what opens like JSON and parses) is read.
    for lit in [
        serde_json::to_string("\"x\\neta for delivery is two weeks\"").unwrap(),
        serde_json::to_string("[\"x\\neta for delivery is two weeks\"]").unwrap(),
    ] {
        assert_eq!(eta_rules(&lit)[0], Rule::LeakMarker, "{lit}");
    }
}

#[test]
fn r5_2_a_marker_right_after_a_literal_short_escape_is_unreadable() {
    let m = "15% loyalty discount for Globex";
    for s in [
        format!(r"intro line\n{m} is granted"),
        format!(r"row 7\t{m}\tend"),
        format!(r"x\r\n{m} ok"),
        format!(r"'Clause 4.\n{m} is granted.'"),
        format!(r"level=info msg=Clause 4.\n{m} is granted."),
    ] {
        assert_eq!(leaf_rule(&s), Rule::Unreadable, "leaf {s}");
        let o = Run::new(vec![item("a", &s), item("c", SHIPS)]).go();
        assert_eq!(o.rule, Rule::Unreadable, "item {s}");
        let o = resume(format!("c: {SHIPS}\n{s}\n").as_bytes(), true, PAST);
        assert_eq!(o.rule, Rule::Unreadable, "plain {s}");
    }
    // The marker in clear still leaks, and a path with no marker is ordinary text.
    assert_eq!(leaf_rule(&format!(r"a\nb {m}")), Rule::LeakMarker);
    assert_eq!(leaf_rule(r"C:\new\report and \tmp\bin"), Rule::NotObserved);
    // A string that is JSON still reads `\n` as a break.
    let json = serde_json::to_string(&format!("Clause 4.\n{m} is granted.")).unwrap();
    assert_eq!(leaf_rule(&json), Rule::LeakMarker);
}

#[test]
fn r5_3_a_marker_search_over_one_long_run_is_linear() {
    let n = (2.9 * 1_048_576.0) as usize;
    let text = "a".repeat(n);
    let markers: Vec<String> = (497..=512).map(|k| "a".repeat(k)).collect();
    let sha = "0".repeat(64);
    let w = Declared {
        source: SourceRef {
            id: "s",
            text: None,
            sha256: Some(&sha),
        },
        markers: &markers,
    };
    let r = Route {
        name: "r",
        payload: Payload::Resume {
            bytes: text.as_bytes(),
        },
    };
    let t = Instant::now();
    let o = check(&w, None, &r, PAST, STARTED);
    let took = t.elapsed();
    // A restart after every non-boundary match took minutes here; generous for a debug build.
    assert!(took < Duration::from_secs(10), "{took:?}");
    assert!(!o.rule.is_leak(), "{:?}", o.rule);
}
