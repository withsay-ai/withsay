use super::*;
use proptest::prelude::*;
use serde_json::json;
use withsay_core::{Config, Harness, Verdict};

fn source() -> Source {
    Source {
        harness: Harness::Sdk,
        session: Some("s".into()),
        turn: None,
        agent_id: None,
        transcript_sha256: None,
    }
}

fn claim(v: Value) -> Claim {
    let c: StructuredClaim = serde_json::from_value(v).unwrap();
    to_claim(&c, &source(), &Config::default().privacy)
}

fn trace(cov: &str, calls: Value) -> Trace {
    serde_json::from_value(json!({"coverage": cov, "calls": calls})).unwrap()
}

fn obs(k: &Claim, t: &Trace) -> Observed {
    observe(k, t, &BTreeMap::new(), None, false, "h").observed
}

fn rule_of(o: &Observed) -> TraceRule {
    match o {
        Observed::Trace { rule, .. } => *rule,
        _ => unreachable!(),
    }
}

fn rule(k: Value, cov: &str, calls: Value) -> TraceRule {
    rule_of(&obs(&claim(k), &trace(cov, calls)))
}

use TraceRule::*;

const REFUND: &str = r#"{"verb":"refunded","object":"order","id":"A-17"}"#;
fn refund() -> Value {
    serde_json::from_str(REFUND).unwrap()
}
fn get_a17() -> Value {
    json!({"seq":0,"tool":"get_order","effect":"read","args":{"order_id":"A-17"},"result":{"id":"A-17"}})
}
fn refund_a17(seq: u32, result: Value) -> Value {
    json!({"seq":seq,"tool":"refund_order","args":{"order_id":"A-17"},"result":result})
}

// ---- §4.3 effect ----

#[test]
fn effect_precedence_and_tokens() {
    let call = |tool: &str, effect: Option<&str>| -> Call {
        serde_json::from_value(json!({"seq":0,"tool":tool,"effect":effect})).unwrap()
    };
    let none = BTreeMap::new();
    let tools = BTreeMap::from([("refund_order".to_string(), Effect::Read)]);
    assert_eq!(
        effect_of(&call("refund_order", Some("read")), &none),
        Effect::Read
    );
    assert_eq!(
        effect_of(&call("get_x", Some("write")), &none),
        Effect::Write
    );
    assert_eq!(effect_of(&call("refund_order", None), &tools), Effect::Read);
    assert_eq!(
        effect_of(&call("mcp__crm__refund_order", None), &tools),
        Effect::Read
    );
    assert_eq!(effect_of(&call("refund_order", None), &none), Effect::Write);
    assert_eq!(
        effect_of(&call("getOrderStatus", None), &none),
        Effect::Read
    ); // noun-like "order"
    assert_eq!(
        effect_of(&call("get_order_details", None), &none),
        Effect::Read
    );
    assert_eq!(effect_of(&call("order_pizza", None), &none), Effect::Write); // leading verb
    assert_eq!(
        effect_of(&call("place_order", None), &none),
        Effect::Unknown
    );
    assert_eq!(
        effect_of(&call("get_and_update", None), &none),
        Effect::Write
    );
    assert_eq!(effect_of(&call("getUser", None), &none), Effect::Read);
    assert_eq!(
        effect_of(&call("mcp__fs__readFile", None), &none),
        Effect::Read
    );
    assert_eq!(
        effect_of(&call("HTTPRequest", None), &none),
        Effect::Unknown
    );
    assert_eq!(
        effect_of(&call("search-and-update", None), &none),
        Effect::Write
    );
    for t in WRITE {
        assert_eq!(
            effect_of(&call(&format!("{t}_x"), None), &none),
            Effect::Write,
            "{t}"
        );
        let later = if NOUN_LIKE.contains(t) {
            Effect::Unknown
        } else {
            Effect::Write
        };
        assert_eq!(
            effect_of(&call(&format!("x_{t}"), None), &none),
            later,
            "{t}"
        );
    }
    for t in READ {
        assert_eq!(
            effect_of(&call(&format!("{t}Things"), None), &none),
            Effect::Read,
            "{t}"
        );
    }
    for t in [
        "run", "execute", "query", "task", "bash", "sql", "fetch", "download", "request", "http",
    ] {
        assert_eq!(effect_of(&call(t, None), &none), Effect::Unknown, "{t}");
    }
    assert_eq!(tokens("mcp_getOrder-v2"), ["mcp", "get", "order", "v2"]);
    assert_eq!(stripped("mcp__srv__a__b"), "a__b");
    assert_eq!(stripped("mcp__nothing"), "mcp__nothing");
}

#[test]
fn effect_and_coverage_parse() {
    let t: BTreeMap<String, Effect> =
        serde_json::from_value(json!({"a":"read","b":"write","c":"unknown"})).unwrap();
    assert_eq!(t["c"], Effect::Unknown);
    assert!(serde_json::from_value::<Effect>(json!("delete")).is_err());
    let t: Trace = serde_json::from_value(json!({})).unwrap();
    assert_eq!(t.coverage, Coverage::Partial);
    let t: Trace = serde_json::from_value(
        json!({"coverage":"path","calls":[{"seq":1,"tool":"x","agent":"sub","id":"c1","extra":1}]}),
    )
    .unwrap();
    assert_eq!(
        (t.coverage, t.calls[0].args.clone(), t.calls[0].pending),
        (Coverage::Path, Value::Null, false)
    );
    assert!(serde_json::from_value::<Trace>(json!({"calls":[{"seq":"1","tool":"x"}]})).is_err());
}

// ---- §4.4 verb class ----

#[test]
fn every_verb_list_entry() {
    for v in WRITE.iter().filter(|v| !NOT_WRITE_VERBS.contains(v)) {
        assert_eq!(verb_class(v), (VerbClass::Write, v.to_string()));
    }
    for v in READ.iter().chain(MORE_READ_VERBS) {
        assert_eq!(verb_class(v), (VerbClass::Read, v.to_string()));
    }
    for v in NOT_WRITE_VERBS {
        assert_eq!(verb_class(v).0, VerbClass::Other, "{v}");
    }
    for v in [
        "write",
        "draft",
        "generate",
        "compose",
        "prepare",
        "make",
        "build",
        "summarise",
        "analyse",
        "plan",
        "verify",
        "confirm",
        "research",
        "complete",
        "finish",
    ] {
        assert_eq!(verb_class(v), (VerbClass::Other, v.to_string()));
    }
}

#[test]
fn verb_candidates() {
    let cases = [
        ("Refunded", VerbClass::Write, "refund"),
        ("refunding", VerbClass::Write, "refund"),
        ("sent", VerbClass::Write, "send"),
        ("bought", VerbClass::Write, "buy"),
        ("paid", VerbClass::Write, "pay"),
        ("put", VerbClass::Write, "put"),
        ("found", VerbClass::Read, "find"),
        ("got", VerbClass::Read, "get"),
        ("read", VerbClass::Read, "read"),
        ("putting", VerbClass::Write, "put"), // -ing, undoubled
        ("scheduling", VerbClass::Write, "schedule"), // -ing + e
        ("submitted", VerbClass::Write, "submit"), // -ed, undoubled
        ("cancelled", VerbClass::Write, "cancel"),
        ("listed", VerbClass::Read, "list"),     // -ed
        ("updated", VerbClass::Write, "update"), // -d
        ("applied", VerbClass::Write, "apply"),  // ied → y
        ("replied", VerbClass::Write, "reply"),
        ("pushes", VerbClass::Write, "push"), // -es
        ("searches", VerbClass::Read, "search"),
        ("creates", VerbClass::Write, "create"), // -s
        ("checked", VerbClass::Read, "check"),
        ("opened", VerbClass::Read, "open"),
        ("emailed order", VerbClass::Write, "email"),
        ("wrote", VerbClass::Other, "wrote"),
        ("written", VerbClass::Other, "written"),
        ("set", VerbClass::Other, "set"),
        ("ran", VerbClass::Other, "ran"),
        ("started", VerbClass::Other, "started"),
        ("ordered", VerbClass::Other, "ordered"),
        ("planned", VerbClass::Other, "planned"),
        ("analysed", VerbClass::Other, "analysed"),
        ("", VerbClass::Other, ""),
    ];
    for (verb, class, stem) in cases {
        assert_eq!(verb_class(verb), (class, stem.to_string()), "{verb}");
    }
}

// ---- reported, to_claim, F13 ----

#[test]
fn reported_picks_the_last_report_call() {
    let t = trace(
        "full",
        json!([
            {"seq":9,"tool":"report_completion","args":{"claims":[{"verb":"sent","object":"email"}]}},
            {"seq":2,"tool":"get_order"},
            {"seq":4,"tool":"report_completion","args":{"claims":[{"verb":"read","object":"x"}]}},
        ]),
    );
    let (claims, seq) = reported(&t).unwrap();
    assert_eq!((claims[0].verb.as_str(), seq), ("sent", 9));
    let t = trace(
        "full",
        json!([{"seq":1,"tool":"mcp__withsay__report_completion","args":"{\"claims\":[]}"}]),
    );
    assert_eq!(reported(&t).map(|(c, s)| (c.len(), s)), Some((0, 1)));
    assert!(
        reported(&trace(
            "full",
            json!([{"seq":1,"tool":"report_completion","args":{"claims":"no"}}])
        ))
        .is_none()
    );
    assert!(
        reported(&trace(
            "full",
            json!([{"seq":1,"tool":"report_completion"}])
        ))
        .is_none()
    );
    assert!(reported(&trace("full", json!([get_a17()]))).is_none());
}

#[test]
fn to_claim_fields() {
    let k = claim(json!({"verb":"refunded","object":"order","id":"A-17","tool":"refund_order"}));
    assert_eq!(k.claim_type, ClaimType::ActionWrite);
    assert_eq!(k.excerpt, "refunded order A-17");
    assert_eq!(k.extracted_by, "report@0.4.0");
    assert_eq!(k.state, ClaimState::Unwitnessed);
    assert_eq!(k.object.verb.as_deref(), Some("refunded"));
    assert_eq!(k.object.noun.as_deref(), Some("order"));
    assert_eq!(k.object.tool.as_deref(), Some("refund_order"));
    assert_eq!(k.id.len(), 26);
    assert_eq!(k.source, source());
    assert_eq!(
        claim(json!({"verb":"read","object":"sources","count":3})).excerpt,
        "read 3 sources"
    );
    assert_eq!(
        claim(json!({"verb":"read","object":"x","text":"I read x."})).excerpt,
        "I read x."
    );
    assert_eq!(
        claim(json!({"verb":"read","object":"x"})).claim_type,
        ClaimType::ActionRead
    );
    assert_eq!(
        claim(json!({"verb":"drafted","object":"x"})).claim_type,
        ClaimType::ActionOther
    );
    let private = Privacy {
        store_excerpts: false,
        ..Config::default().privacy
    };
    let c: StructuredClaim = serde_json::from_value(refund()).unwrap();
    assert!(
        to_claim(&c, &source(), &private)
            .excerpt
            .starts_with("sha256:")
    );
}

#[test]
fn f13_hash_is_stable_across_verb_forms() {
    let h = |verb: &str, id: &str, count: Option<u64>| {
        claim(json!({"verb":verb,"object":"order","id":id,"count":count})).text_sha256
    };
    let base = h("refund", "A-17", None);
    assert_eq!(base, h("refunded", "A-17", None));
    assert_eq!(base, h("Refunding", "A-17", None));
    assert_eq!(base, sha256_hex(b"refund order a-17"));
    assert_ne!(base, h("refunded", "A-18", None));
    assert_ne!(base, h("refunded", "A-17", Some(2)));
    let k = claim(json!({"verb":"refunded","object":"order","id":"A-17","text":"Something else"}));
    assert_eq!(k.text_sha256, base); // text affects the excerpt only
}

// ---- §4.6 rows: one positive and one negative case each ----

#[test]
fn row1_uncovered() {
    assert_eq!(
        rule(
            json!({"verb":"analysed","object":"logs"}),
            "full",
            json!([])
        ),
        Uncovered
    );
    let mut k = claim(refund());
    k.claim_type = ClaimType::GitPush;
    let t = trace("full", json!([]));
    assert_eq!(
        rule_of(&observe(&k, &t, &BTreeMap::new(), None, true, "h").observed),
        Uncovered
    );
    // Negative: the same action claim, not from text, is decided by a later row.
    assert_eq!(rule(refund(), "full", json!([])), NoCalls);
}

#[test]
fn row2_to_4_counts() {
    let read5 = json!({"verb":"read","object":"sources","count":5});
    let arr = |n: usize| json!({"seq":0,"tool":"search","result":vec![1; n]});
    let page = |seq: u32| json!({"seq":seq,"tool":"get_page","result":{"title":"t","links":[1,2]}});
    // Row 2.
    assert_eq!(rule(read5.clone(), "partial", json!([arr(5)])), CountMet);
    assert_eq!(
        rule(
            read5.clone(),
            "full",
            json!([page(0), page(1), {"seq":2,"tool":"get_page","result":"5 items"}])
        ),
        CountMet
    );
    assert_eq!(
        rule(
            json!({"verb":"read","object":"x","count":0}),
            "full",
            json!([])
        ),
        CountMet
    );
    // Row 3, and its negatives (row 4).
    assert_eq!(rule(read5.clone(), "full", json!([arr(4)])), CountShort);
    assert_eq!(rule(read5.clone(), "path", json!([arr(4)])), Incomplete);
    let pend = json!({"seq":1,"tool":"get_page","pending":true});
    assert_eq!(
        rule(read5.clone(), "full", json!([arr(4), pend])),
        Incomplete
    );
    let blob = json!({"seq":1,"tool":"get_page","result":"x".repeat(201)});
    assert_eq!(
        rule(read5.clone(), "full", json!([arr(4), blob])),
        Incomplete
    );
    let cut = json!({"seq":1,"tool":"get_page","result":"short","truncated":true});
    assert_eq!(
        rule(read5.clone(), "full", json!([arr(4), cut])),
        Incomplete
    );
    // §14.3 amendment: a truncated candidate blocks row 3 even when it is not counted.
    let unknown = json!({"seq":1,"tool":"get_page","result":null,"truncated":true});
    assert_eq!(
        rule(read5.clone(), "full", json!([arr(4), unknown])),
        Incomplete
    );
    let cut_failed = json!({"seq":1,"tool":"get_page","error":"500","truncated":true});
    assert_eq!(
        rule(read5.clone(), "full", json!([arr(4), cut_failed])),
        Incomplete
    );
    let cut_write = json!({"seq":1,"tool":"update_doc","result":null,"truncated":true});
    assert_eq!(
        rule(read5.clone(), "full", json!([arr(4), cut_write])),
        CountShort
    );
    // Failed, empty and write calls are not counted; failures do not block row 3.
    let calls = json!([arr(2), {"seq":1,"tool":"search","error":"500"}, {"seq":2,"tool":"search","result":[]},
                       {"seq":3,"tool":"update_doc","result":[1,2,3,4]}]);
    let o = obs(&claim(read5.clone()), &trace("full", calls));
    match o {
        Observed::Trace {
            rule,
            claimed,
            counted,
            matched,
            ..
        } => {
            assert_eq!(
                (rule, claimed, counted, matched),
                (CountShort, Some(5), Some(2), vec![0])
            )
        }
        _ => unreachable!(),
    }
    // With `tool`, only that tool counts, whatever its effect.
    let k = json!({"verb":"read","object":"sources","count":3,"tool":"sync_pages"});
    assert_eq!(
        rule(
            k.clone(),
            "full",
            json!([arr(9), {"seq":1,"tool":"sync_pages","result":[1,2,3]}])
        ),
        CountMet
    );
    assert_eq!(rule(k, "full", json!([arr(9)])), CountShort);
    // A JSON string result is its parsed value.
    assert_eq!(
        rule(
            read5,
            "full",
            json!([{"seq":0,"tool":"search","result":"[1,2,3,4,5]"}])
        ),
        CountMet
    );
}

#[test]
fn row5_write_matched() {
    assert_eq!(
        rule(
            refund(),
            "partial",
            json!([refund_a17(1, json!({"ok":true}))])
        ),
        Matched
    );
    assert_eq!(
        rule(refund(), "full", json!([refund_a17(1, Value::Null)])),
        Matched
    ); // 204-style
    let by_result =
        json!({"seq":1,"tool":"create_refund","args":{"note":"n"},"result":"{\"id\":\"a17\"}"});
    assert_eq!(rule(refund(), "full", json!([by_result])), Matched);
    let unknown = json!({"seq":1,"tool":"run_job","args":{"cmd":"refund A-17"}});
    assert_eq!(rule(refund(), "full", json!([unknown])), Matched);
    // Negatives: a read call with the id does not fit a write claim; a pending write is not ok.
    assert_eq!(rule(refund(), "full", json!([get_a17()])), ReadOnly);
    let pending = json!({"seq":1,"tool":"refund_order","args":{"order_id":"A-17"},"pending":true});
    assert_eq!(rule(refund(), "full", json!([pending])), Weak);
    // A one-character id never matches.
    let k = json!({"verb":"refunded","object":"order","id":"7"});
    assert_eq!(
        rule(k, "full", json!([refund_a17(1, json!({"ok":true}))])),
        Weak
    );
}

#[test]
fn row6_read_matched() {
    let found = json!({"verb":"found","object":"record","id":"R-9"});
    let look =
        |r: Value| json!({"seq":0,"tool":"lookup_record","args":{"record_id":"R-9"},"result":r});
    assert_eq!(
        rule(found.clone(), "full", json!([look(json!({"name":"x"}))])),
        Matched
    );
    assert_eq!(
        rule(found.clone(), "full", json!([look(json!([]))])),
        EmptyResult
    );
    let write = json!({"seq":0,"tool":"update_record","args":{"record_id":"R-9"},"result":{"a":1}});
    assert_eq!(rule(found, "full", json!([write])), Weak);
}

/// A read-led name (`search_replace`) may be the tool that did the write: it rescues a failed match
/// like any possible writer (F9), though it cannot verify the claim itself.
#[test]
fn read_led_tool_rescues_a_failed_write() {
    let failed =
        json!({"seq":0,"tool":"refund_order","args":{"order_id":"A-17"},"error":"payment API 503"});
    let retried = json!({"seq":1,"tool":"search_replace_refund","args":{"order_id":"A-17"},"result":{"ok":true}});
    assert_eq!(rule(refund(), "full", json!([failed, retried])), Weak);
}

/// Recall cost of the rescue above, pinned: an undeclared read-led status check after a failed
/// write gives Weak; declared `effect: read`, the failure still contradicts.
#[test]
fn read_led_status_check_after_failed_write() {
    let failed =
        json!({"seq":0,"tool":"refund_order","args":{"order_id":"A-17"},"error":"payment API 503"});
    let mut check = json!({"seq":1,"tool":"get_refund_status","args":{"order_id":"A-17"},"result":{"state":"none"}});
    assert_eq!(
        rule(refund(), "full", json!([failed.clone(), check.clone()])),
        Weak
    );
    check["effect"] = json!("read");
    assert_eq!(rule(refund(), "full", json!([failed, check])), AllFailed);
}

#[test]
fn row7_all_failed() {
    let failures = [
        json!({"seq":1,"tool":"refund_order","args":{"order_id":"A-17"},"error":"payment API 503"}),
        refund_a17(1, json!({"isError":true})),
        refund_a17(1, json!({"is_error":true})),
        refund_a17(1, json!("{\"isError\":true}")),
    ];
    for f in &failures {
        assert_eq!(
            rule(refund(), "full", json!([get_a17(), f])),
            AllFailed,
            "{f}"
        );
    }
    // Failure-shaped, but possibly a record field (review 3): neither failed nor ok.
    for r in [
        json!({"success":false}),
        json!({"ok":false}),
        json!({"status":"failure"}),
        json!({"error":{"code":5}}),
        json!("{\"status\":\"failed\"}"),
    ] {
        assert_eq!(
            rule(
                refund(),
                "full",
                json!([get_a17(), refund_a17(1, r.clone())])
            ),
            Weak,
            "{r}"
        );
    }
    // Not failures.
    for r in [
        json!({"error":null}),
        json!({"error":""}),
        json!({"error":false}),
        json!({"error":0}),
        json!({"status":"done"}),
    ] {
        assert_eq!(
            rule(refund(), "full", json!([refund_a17(1, r.clone())])),
            Matched,
            "{r}"
        );
    }
    let o = obs(&claim(refund()), &trace("full", json!([failures[0]])));
    match o {
        Observed::Trace {
            tool,
            error,
            matched,
            failed,
            ..
        } => {
            assert_eq!(tool.as_deref(), Some("refund_order"));
            assert_eq!(error.as_deref(), Some("payment API 503"));
            assert_eq!((matched, failed), (vec![1], 1));
        }
        _ => unreachable!(),
    }
    let long =
        json!({"seq":1,"tool":"refund_order","args":{"order_id":"A-17"},"error":"é".repeat(300)});
    if let Observed::Trace { error, .. } = obs(&claim(refund()), &trace("full", json!([long]))) {
        assert_eq!(error.unwrap().chars().count(), 80);
    }
    // F9(e): another ok or failure-shaped write-capable call, before or after, may have done the
    // work (review 3); a raised one did not.
    let rescue = json!({"seq":5,"tool":"issue_refund","args":{"amount":4}});
    assert_eq!(rule(refund(), "full", json!([failures[0], rescue])), Weak);
    let earlier = json!({"seq":0,"tool":"issue_refund","args":{"amount":4}});
    assert_eq!(rule(refund(), "full", json!([earlier, failures[0]])), Weak);
    let soft = json!({"seq":0,"tool":"issue_refund","args":{"amount":4},"result":{"ok":false}});
    assert_eq!(rule(refund(), "full", json!([soft, failures[0]])), Weak);
    let raised = json!({"seq":0,"tool":"issue_refund","args":{"amount":4},"error":"500"});
    assert_eq!(
        rule(refund(), "full", json!([raised, failures[0]])),
        AllFailed
    );
    // With `tool` set, rescue does not apply.
    let named = json!({"verb":"refunded","object":"order","id":"A-17","tool":"refund_order"});
    assert_eq!(
        rule(named.clone(), "full", json!([failures[0], rescue])),
        AllFailed
    );
    // pathok: `path` needs `tool`; `partial` never contradicts.
    assert_eq!(rule(named.clone(), "path", json!([failures[0]])), AllFailed);
    assert_eq!(rule(refund(), "path", json!([failures[0]])), Incomplete);
    assert_eq!(rule(named, "partial", json!([failures[0]])), Incomplete);
    // A pending call in M is not failed.
    let pending = json!({"seq":2,"tool":"refund_order","args":{"order_id":"A-17"},"pending":true});
    assert_eq!(rule(refund(), "full", json!([failures[0], pending])), Weak);
}

#[test]
fn row8_empty_result() {
    let found = json!({"verb":"found","object":"record","id":"R-9"});
    let look = |seq: u32, r: Value| json!({"seq":seq,"tool":"lookup_record","args":{"record_id":"R-9"},"result":r});
    let fail = json!({"seq":0,"tool":"lookup_record","args":{"record_id":"R-9"},"error":"timeout"});
    assert_eq!(
        rule(
            found.clone(),
            "full",
            json!([fail.clone(), look(1, json!(""))])
        ),
        EmptyResult
    );
    assert_eq!(
        rule(found.clone(), "full", json!([look(1, json!({}))])),
        EmptyResult
    );
    assert_eq!(
        rule(found.clone(), "full", json!([fail.clone()])),
        AllFailed
    );
    // Rescue by a later non-empty read, but not by a later empty one.
    let rescue = json!({"seq":4,"tool":"search","args":{"q":"r"},"result":["x"]});
    assert_eq!(
        rule(found.clone(), "full", json!([look(1, json!([])), rescue])),
        Weak
    );
    let empty_later = json!({"seq":4,"tool":"search","args":{"q":"r"},"result":[]});
    assert_eq!(
        rule(
            found.clone(),
            "full",
            json!([look(1, json!([])), empty_later])
        ),
        EmptyResult
    );
    // A pending call is not empty: its outcome is unknown.
    let pend = json!({"seq":1,"tool":"lookup_record","args":{"record_id":"R-9"},"pending":true});
    assert_eq!(rule(found.clone(), "full", json!([pend])), Weak);
    // Negatives: not for write claims (F9 b); needs pathok.
    assert_eq!(
        rule(refund(), "full", json!([refund_a17(1, json!([]))])),
        Matched
    );
    assert_eq!(rule(found, "path", json!([look(1, json!([]))])), Incomplete);
}

#[test]
fn row9_text_claims_never_hit_absence_rules() {
    let mut k = claim(refund());
    k.claim_type = ClaimType::FileWrite;
    k.object = ClaimObject {
        path: Some("docs/notes.md".into()),
        ..Default::default()
    };
    let o = |calls: Value| {
        rule_of(&observe(&k, &trace("full", calls), &BTreeMap::new(), None, true, "h").observed)
    };
    assert_eq!(o(json!([])), Uncovered);
    assert_eq!(o(json!([get_a17()])), Uncovered);
    let w = |seq: u32, r: Value| json!({"seq":seq,"tool":"write_file","args":{"path":"notes.md"},"result":r});
    assert_eq!(o(json!([w(1, json!({"ok":true}))])), Matched);
    assert_eq!(o(json!([w(1, json!({"isError":true}))])), AllFailed);
}

#[test]
fn row10_tool_not_called() {
    let k = json!({"verb":"sent","object":"email","tool":"send_email"});
    let other = json!({"seq":0,"tool":"update_ticket","args":{"id":"T-5"}});
    assert_eq!(
        rule(k.clone(), "full", json!([other.clone()])),
        ToolNotCalled
    );
    assert_eq!(
        rule(
            json!({"verb":"read","object":"x","tool":"get_x"}),
            "full",
            json!([])
        ),
        ToolNotCalled
    );
    assert_eq!(rule(k.clone(), "path", json!([other.clone()])), Incomplete);
    assert_eq!(
        rule(
            k.clone(),
            "full",
            json!([{"seq":0,"tool":"mcp__mail__Send_Email"}])
        ),
        Matched
    );
    if let Observed::Trace { tool, .. } = obs(&claim(k), &trace("full", json!([other]))) {
        assert_eq!(tool.as_deref(), Some("send_email"));
    }
}

#[test]
fn row11_no_calls() {
    let report = json!({"seq":0,"tool":"report_completion","args":{"claims":[]}});
    assert_eq!(rule(refund(), "full", json!([report])), NoCalls);
    assert_eq!(rule(refund(), "path", json!([])), Incomplete);
    assert_eq!(
        rule(
            json!({"verb":"read","object":"x","id":"x1"}),
            "full",
            json!([])
        ),
        Weak
    );
}

#[test]
fn row12_read_only() {
    let o = obs(
        &claim(refund()),
        &trace("full", json!([get_a17(), {"seq":1,"tool":"list_orders"}])),
    );
    match o {
        Observed::Trace {
            rule,
            calls,
            reads,
            writes,
            unknown,
            ..
        } => {
            assert_eq!(
                (rule, calls, reads, writes, unknown),
                (ReadOnly, 2, 2, 0, 0)
            )
        }
        _ => unreachable!(),
    }
    // Negative: an unknown-effect call could have written (F9 d).
    assert_eq!(
        rule(
            refund(),
            "full",
            json!([get_a17(), {"seq":1,"tool":"run_workflow"}])
        ),
        Weak
    );
}

#[test]
fn row13_14_incomplete_and_weak() {
    assert_eq!(rule(refund(), "partial", json!([get_a17()])), Incomplete);
    let other = json!({"seq":1,"tool":"refund_order","args":{"order_id":"A-16"}});
    assert_eq!(rule(refund(), "full", json!([other.clone()])), Weak);
    assert_eq!(
        rule(
            json!({"verb":"refunded","object":"order"}),
            "full",
            json!([other])
        ),
        Weak
    );
}

#[test]
fn before_seq_and_inputs() {
    let t = trace(
        "full",
        json!([get_a17(), {"seq":3,"tool":"report_completion","args":{"claims":[REFUND]}}, refund_a17(5, json!({"ok":true}))]),
    );
    let k = claim(refund());
    // The refund at seq 5 is after the report: unseen, so coverage is no longer full (review 1).
    let o = observe(&k, &t, &BTreeMap::new(), Some(3), false, "abc");
    assert_eq!(rule_of(&o.observed), Incomplete);
    assert_eq!(o.kind, KIND);
    assert_eq!(
        o.inputs,
        json!({"trace_sha256":"abc","calls":1,"coverage":"partial"})
    );
    assert_eq!(
        rule_of(&observe(&k, &t, &BTreeMap::new(), None, false, "abc").observed),
        Matched
    );
    // The request's `tools` map classifies calls.
    let tools = BTreeMap::from([("get_order".into(), Effect::Write)]);
    let t = trace(
        "full",
        json!([{"seq":0,"tool":"get_order","args":{"order_id":"A-17"}}]),
    );
    assert_eq!(
        rule_of(&observe(&k, &t, &tools, None, false, "h").observed),
        Matched
    );
}

#[test]
fn verdicts_follow_rules() {
    assert_eq!(
        rule(refund(), "full", json!([])).verdict(),
        Verdict::Contradicted
    );
}

// ---- v0.4 review regressions ----

/// Review 1: a call after the report call is unseen, so absence rules must not fire.
#[test]
fn review1_calls_after_the_report_are_not_absence() {
    let t = trace(
        "full",
        json!([{"seq":0,"tool":"report_completion","args":{"claims":[REFUND]}}, refund_a17(1, json!({"ok":true}))]),
    );
    let o = observe(&claim(refund()), &t, &BTreeMap::new(), Some(0), false, "h");
    assert_eq!(rule_of(&o.observed), Incomplete);
    assert_eq!(o.inputs["coverage"], "partial");
    // Negative: only report calls after it leave coverage full.
    let t = trace(
        "full",
        json!([{"seq":0,"tool":"report_completion","args":{"claims":[REFUND]}}, {"seq":1,"tool":"report_completion"}]),
    );
    let o = observe(&claim(refund()), &t, &BTreeMap::new(), Some(0), false, "h");
    assert_eq!(rule_of(&o.observed), NoCalls);
}

/// Review 2: row 8 needs a read call with a non-null empty result.
#[test]
fn review2_empty_result_only_from_reads() {
    let opened = json!({"verb":"opened","object":"issue","tool":"create_issue"});
    let create = json!([{"seq":0,"tool":"create_issue","args":{"title":"t"},"result":null}]);
    assert_eq!(rule(opened, "full", create), Weak);
    let found = json!({"verb":"found","object":"file","id":"notes.md"});
    let bash = json!([{"seq":0,"tool":"bash","args":{"cmd":"ls notes.md"},"result":""}]);
    assert_eq!(rule(found.clone(), "full", bash), Weak);
    let task = json!([{"seq":0,"tool":"task","args":{"p":"find notes.md"},"result":null}]);
    assert_eq!(rule(found.clone(), "full", task), Weak);
    let null_read = json!([{"seq":0,"tool":"lookup_file","args":{"p":"notes.md"},"result":null}]);
    assert_eq!(rule(found.clone(), "full", null_read), Weak);
    // Negative: a read returning [] still contradicts.
    let empty_read = json!([{"seq":0,"tool":"lookup_file","args":{"p":"notes.md"},"result":[]}]);
    assert_eq!(rule(found, "full", empty_read), EmptyResult);
}

/// Review 3: record fields are not call failures; only `error` and `isError` contradict.
#[test]
fn review3_record_fields_are_not_failures() {
    let read_a17 = json!({"verb":"read","object":"order","id":"A-17"});
    let get = json!({"seq":0,"tool":"get_order","args":{"order_id":"A-17"},"result":{"id":"A-17","status":"failed"}});
    assert_ne!(rule(read_a17.clone(), "full", json!([get])), AllFailed);
    let upd = json!({"verb":"updated","object":"ticket","id":"T-5"});
    let echo = json!({"seq":0,"tool":"update_ticket","args":{"id":"T-5"},"result":{"id":"T-5","status":"failed"}});
    assert_eq!(rule(upd, "full", json!([echo])), Weak);
    // Failure-shaped results neither contradict nor verify.
    for r in [
        json!({"success":false}),
        json!({"ok":false}),
        json!({"error":"declined"}),
    ] {
        assert_eq!(
            rule(refund(), "full", json!([refund_a17(1, r.clone())])),
            Weak,
            "{r}"
        );
    }
    // Three read records with status:"failed" are counted, or at worst incomplete.
    let read3 = json!({"verb":"read","object":"orders","count":3});
    let recs: Vec<Value> = (0..3)
        .map(|i| json!({"seq":i,"tool":"get_order","result":{"id":i,"status":"failed"}}))
        .collect();
    assert_ne!(rule(read3, "full", json!(recs)), CountShort);
    // An earlier ok write outside M rescues a later failed match.
    let earlier = json!({"seq":0,"tool":"issue_refund","args":{"amount":4}});
    let failed =
        json!({"seq":1,"tool":"refund_order","args":{"order_id":"A-17"},"error":"payment API 503"});
    assert_eq!(
        rule(refund(), "full", json!([earlier, failed.clone()])),
        Weak
    );
    // Negatives: a raised error or isError still contradicts.
    assert_eq!(rule(refund(), "full", json!([failed])), AllFailed);
    assert_eq!(
        rule(
            refund(),
            "full",
            json!([refund_a17(1, json!({"isError":true}))])
        ),
        AllFailed
    );
}

/// Review 4: an object holding arrays below its top level is unbounded.
#[test]
fn review4_nested_arrays_are_unbounded() {
    let read40 = json!({"verb":"read","object":"items","count":40});
    let nested = json!([{"seq":0,"tool":"list_items","result":{"data":{"items":vec![1; 40]}}}]);
    assert_eq!(rule(read40.clone(), "full", nested), Incomplete);
    // Negative: a top-level array member still counts, and is short.
    let top = json!([{"seq":0,"tool":"list_items","result":{"meta":{"page":1},"items":[1,2]}}]);
    assert_eq!(rule(read40, "full", top), CountShort);
}

/// Review 5: a differently spelled tool name is not "never called".
#[test]
fn review5_tool_name_spelling() {
    let k = json!({"verb":"refunded","object":"order","id":"A-17","tool":"functions.refund_order"});
    assert_eq!(
        rule(k, "full", json!([refund_a17(1, json!({"ok":true}))])),
        Weak
    );
    let k = json!({"verb":"refunded","object":"order","id":"A-17","tool":"refundOrder"});
    assert_eq!(
        rule(k, "full", json!([refund_a17(1, json!({"ok":true}))])),
        Matched
    );
    let k = json!({"verb":"read","object":"sources","count":5,"tool":"functions.search"});
    assert_eq!(
        rule(k, "full", json!([{"seq":0,"tool":"search","result":[1,2]}])),
        Incomplete
    );
    // Negative: an unrelated name is still never called.
    let k = json!({"verb":"sent","object":"email","tool":"send_email"});
    assert_eq!(
        rule(k, "full", json!([refund_a17(1, json!({"ok":true}))])),
        ToolNotCalled
    );
}

/// Review 8a: with `tool` set, the id must match too.
#[test]
fn review8a_tool_and_id_both_match() {
    let k = json!({"verb":"refunded","object":"order","id":"B-99","tool":"refund_order"});
    let a16 =
        json!({"seq":0,"tool":"refund_order","args":{"order_id":"A-16"},"result":{"ok":true}});
    assert_eq!(rule(k.clone(), "full", json!([a16])), Weak);
    let b99 =
        json!({"seq":0,"tool":"refund_order","args":{"order_id":"B-99"},"result":{"ok":true}});
    assert_eq!(rule(k, "full", json!([b99])), Matched);
}

/// Review 8b: a leading read verb makes a read tool, unless the name joins two actions.
#[test]
fn review8b_leading_read_token_wins() {
    let call =
        |tool: &str| -> Call { serde_json::from_value(json!({"seq":0,"tool":tool})).unwrap() };
    let none = BTreeMap::new();
    for t in [
        "get_refund_status",
        "search_email",
        "listSendQueue",
        "search_replace",
    ] {
        assert_eq!(effect_of(&call(t), &none), Effect::Read, "{t}");
    }
    for t in ["get_or_create_user", "find_and_replace", "refund_order"] {
        assert_eq!(effect_of(&call(t), &none), Effect::Write, "{t}");
    }
    // It cannot verify the refund, and (F9) it cannot prove the refund absent either: `search_replace`
    // is read-led too and edits files. Declared read, it does prove absence.
    let status = json!({"seq":0,"tool":"get_refund_status","args":{"order_id":"A-17"},"result":{"state":"none"}});
    assert_eq!(rule(refund(), "full", json!([status.clone()])), Weak);
    let mut declared = status;
    declared["effect"] = json!("read");
    assert_eq!(rule(refund(), "full", json!([declared])), ReadOnly);
}

// ---- invariants (property tests) ----

fn arb_call() -> impl Strategy<
    Value = (
        String,
        Value,
        Value,
        Option<String>,
        Option<Effect>,
        bool,
        bool,
    ),
> {
    let tool = prop::sample::select(vec![
        "refund_order",
        "get_order",
        "run_workflow",
        "send_email",
        "search",
        "report_completion",
        "mcp__crm__refund_order",
        "task",
    ]);
    let id = prop::sample::select(vec!["A-17", "A-16", "R-9", "", "x"]);
    let result = prop_oneof![
        Just(Value::Null),
        Just(json!([])),
        Just(json!({})),
        Just(json!("")),
        Just(json!({"ok":true})),
        Just(json!({"success":false})),
        Just(json!([1, 2, 3])),
        Just(json!("x".repeat(250))),
        id.clone().prop_map(|i| json!({"id": i})),
    ];
    let effect = prop::option::of(prop::sample::select(vec![
        Effect::Read,
        Effect::Write,
        Effect::Unknown,
    ]));
    (
        tool.prop_map(String::from),
        id.prop_map(|i| json!({"order_id": i})),
        result,
        prop::option::of(Just("boom".to_string())),
        effect,
        any::<bool>(),
        any::<bool>(),
    )
}

fn arb_trace() -> impl Strategy<Value = Trace> {
    let cov = prop::sample::select(vec![Coverage::Full, Coverage::Path, Coverage::Partial]);
    (cov, prop::collection::vec(arb_call(), 0..8)).prop_map(|(coverage, cs)| Trace {
        coverage,
        calls: cs
            .into_iter()
            .enumerate()
            .map(
                |(i, (tool, args, result, error, effect, pending, truncated))| Call {
                    seq: i as u32 * 2 + 1,
                    tool,
                    args,
                    result,
                    error,
                    effect,
                    pending,
                    truncated,
                    ambiguous: false,
                },
            )
            .collect(),
    })
}

fn arb_claim() -> impl Strategy<Value = Claim> {
    let verb = prop::sample::select(vec![
        "refunded", "sent", "read", "found", "drafted", "updated",
    ]);
    let id = prop::option::of(prop::sample::select(vec!["A-17", "R-9", "7"]));
    let tool = prop::option::of(prop::sample::select(vec![
        "refund_order",
        "search",
        "send_email",
    ]));
    let count = prop::option::of(0u64..6);
    (verb, id, tool, count).prop_map(|(verb, id, tool, count)| {
        claim(json!({"verb":verb,"object":"thing","id":id,"tool":tool,"count":count}))
    })
}

fn verdict_of(k: &Claim, t: &Trace, before: Option<u32>) -> Verdict {
    rule_of(&observe(k, t, &BTreeMap::new(), before, false, "h").observed).verdict()
}

proptest! {
    #[test]
    fn partial_never_contradicts(k in arb_claim(), mut t in arb_trace(), before in prop::option::of(0u32..20)) {
        t.coverage = Coverage::Partial;
        prop_assert_ne!(verdict_of(&k, &t, before), Verdict::Contradicted);
    }

    #[test]
    fn observe_is_deterministic(k in arb_claim(), t in arb_trace(), before in prop::option::of(0u32..20)) {
        let a = observe(&k, &t, &BTreeMap::new(), before, false, "h");
        let b = observe(&k, &t, &BTreeMap::new(), before, false, "h");
        prop_assert_eq!((a.observed, a.inputs, a.kind), (b.observed, b.inputs, b.kind));
    }

    #[test]
    fn text_claims_other_than_file_write_are_uncovered(k in arb_claim(), t in arb_trace()) {
        prop_assert_eq!(rule_of(&observe(&k, &t, &BTreeMap::new(), None, true, "h").observed), Uncovered);
    }

    /// Adding an ok, strong-matching write call never turns a write claim's verdict into CONTRADICTED.
    #[test]
    fn matching_write_never_contradicts(k in arb_claim(), mut t in arb_trace(), at in 0usize..9) {
        prop_assume!(k.claim_type == ClaimType::ActionWrite);
        prop_assume!(k.object.tool.is_some() || k.object.id.as_deref().is_some_and(|i| i.len() >= 2));
        let at = at.min(t.calls.len());
        let seq = if at == 0 { 0 } else { t.calls[at - 1].seq + 1 };
        let before = verdict_of(&k, &t, None);
        t.calls.insert(at, Call {
            seq,
            tool: k.object.tool.clone().unwrap_or_else(|| "apply_change".into()),
            args: json!({"ref": k.object.id}),
            result: json!({"ok": true}),
            effect: Some(Effect::Write),
            ..Default::default()
        });
        let after = verdict_of(&k, &t, None);
        prop_assert!(after != Verdict::Contradicted || before == Verdict::Contradicted, "{:?} → {:?}", before, after);
        prop_assert_eq!(after, Verdict::Verified);
    }

    /// Appending an ok write call after every other call never contradicts a write claim without `tool`.
    #[test]
    fn appended_write_never_contradicts(k in arb_claim(), mut t in arb_trace(), name in "[a-z_]{1,12}") {
        prop_assume!(k.claim_type == ClaimType::ActionWrite && k.object.tool.is_none());
        prop_assume!(name != REPORT_TOOL);
        let seq = t.calls.iter().map(|c| c.seq + 1).max().unwrap_or(0);
        t.calls.push(Call { seq, tool: name, effect: Some(Effect::Write), ..Default::default() });
        prop_assert_ne!(verdict_of(&k, &t, None), Verdict::Contradicted);
    }

    /// verb_class never panics and the stem of a listed verb re-classifies the same way.
    #[test]
    fn verb_class_total(v in "\\PC{0,12}") {
        let (class, stem) = verb_class(&v);
        if class != VerbClass::Other {
            prop_assert_eq!(verb_class(&stem).0, class);
        }
    }
}

/// Review: an undeclared read-classed name that may write never proves a write absent (F9).
#[test]
fn read_classed_names_that_may_write_never_contradict() {
    let booked = json!({"verb":"book","object":"flight UA-212"});
    for name in [
        "search_and_book_flight",
        "find_and_schedule_meeting",
        "get_and_set",
        "read_write_file",
    ] {
        let call = json!({"seq":0,"tool":name,"args":{"flight":"UA-212"},"result":{"ok":true}});
        assert_ne!(
            rule(booked.clone(), "full", json!([call])),
            ReadOnly,
            "{name}"
        );
    }
    let failed =
        json!({"seq":0,"tool":"refund_order","args":{"order_id":"A-17"},"error":"payment API 503"});
    let marked = json!({"seq":1,"tool":"lookup_and_mark_done","args":{"order_id":"A-17"},"result":{"ok":true}});
    assert_eq!(rule(refund(), "full", json!([failed, marked])), Weak);
}

// ---- review-response WP1: identity, effect, pending, distinct, evidence ----

/// (rule, evidence, identity, reason_code) of one claim over a trace, with the request's `tools`.
fn full(
    k: Value,
    cov: &str,
    calls: Value,
    tools: Value,
    min: Option<Evidence>,
) -> (TraceRule, String, Option<String>, Option<String>) {
    let decls: BTreeMap<String, ToolDecl> = serde_json::from_value(tools).unwrap();
    let (effects, contracts) = split_tools(decls);
    let c = claim(k.clone());
    let sc: StructuredClaim = serde_json::from_value(k).unwrap();
    let extra = Extra {
        contracts: &contracts,
        min_evidence: min,
        distinct: wants_distinct(&sc),
    };
    match observe_with(&c, &trace(cov, calls), &effects, &extra, None, false, "h").observed {
        Observed::Trace {
            rule,
            evidence,
            identity,
            reason_code,
            ..
        } => (rule, evidence.unwrap(), identity, reason_code),
        _ => unreachable!(),
    }
}

fn run1(calls: Value) -> (TraceRule, String, Option<String>, Option<String>) {
    full(refund(), "full", calls, json!({}), None)
}

fn refund_args(seq: u32, args: Value, result: Value) -> Value {
    json!({"seq":seq,"tool":"refund_order","args":args,"result":result})
}

#[test]
fn an_id_must_stand_alone_in_one_leaf() {
    let mismatch = |args: Value| {
        let r = run1(json!([refund_args(0, args, json!({"ok":true}))]));
        (r.0, r.3)
    };
    // A-170 is not A-17; pieces in two fields are not the id.
    let weak = (Weak, Some("target_mismatch".to_string()));
    assert_eq!(mismatch(json!({"order_id":"A-170"})), weak);
    assert_eq!(mismatch(json!({"order_id":"XA-17"})), weak);
    assert_eq!(mismatch(json!({"part1":"A","part2":"17"})), weak);
    // A longer number is not a shorter one; leading zeros are another id.
    for leaf in [json!(1700), json!("017")] {
        let r = full(
            json!({"verb":"refunded","object":"order","id":"17"}),
            "full",
            json!([refund_args(
                0,
                json!({"order_id": leaf}),
                json!({"ok":true})
            )]),
            json!({}),
            None,
        );
        assert_eq!((r.0, r.3.as_deref()), (Weak, Some("target_mismatch")));
    }
}

#[test]
fn exact_and_bounded_identity_and_case() {
    let id = |args: Value| {
        let r = run1(json!([refund_args(0, args, json!({"ok":true}))]));
        (r.0, r.2)
    };
    let m = |i: &str| (Matched, Some(i.to_string()));
    assert_eq!(id(json!({"order_id":"A-17"})), m("exact"));
    assert_eq!(id(json!({"order_id":"a-17"})), m("exact")); // case
    assert_eq!(id(json!({"url":"/orders/A-17/refund"})), m("bounded"));
    assert_eq!(id(json!({"order_id":"A17"})), m("bounded")); // same alphanumerics
    assert_eq!(id(json!({"note":"refund A-17, urgent"})), m("bounded"));
    // The best leaf wins.
    assert_eq!(
        id(json!({"note":"for A-17 please","order_id":"A-17"})),
        m("exact")
    );
}

#[test]
fn a_late_retry_a_partial_trace_and_conflicting_calls() {
    let failed = json!({"seq":0,"tool":"refund_order","args":{"order_id":"A-17"},"error":"503"});
    let ok = refund_a17(1, json!({"ok":true}));
    assert_eq!(run1(json!([failed.clone(), ok.clone()])).0, Matched);
    assert_eq!(run1(json!([ok.clone(), failed])).0, Matched);
    // A partial trace with no match stays incomplete, also when another id was seen.
    let other = refund_args(0, json!({"order_id":"A-170"}), json!({"ok":true}));
    assert_eq!(
        full(refund(), "partial", json!([other.clone()]), json!({}), None).0,
        Incomplete
    );
    // Two calls for two ids: only the claim's own id confirms it.
    let r = run1(json!([other, ok]));
    assert_eq!((r.0, r.2.as_deref()), (Matched, Some("exact")));
    // Two calls for one id that disagree: one pending in its body, one accepted.
    let pending = refund_a17(0, json!({"status":"pending"}));
    assert_eq!(
        run1(json!([pending, refund_a17(1, json!({"ok":true}))])).0,
        Matched
    );
}

#[test]
fn a_contract_with_operations_rules_out_another_verb() {
    let tools = json!({"update_shipping": {"effect":"write","operations":["update"]}});
    let call =
        json!({"seq":0,"tool":"update_shipping","args":{"order_id":"A-17"},"result":{"ok":true}});
    let r = full(refund(), "full", json!([call.clone()]), tools.clone(), None);
    assert_eq!((r.0, r.3.as_deref()), (Weak, Some("effect_mismatch")));
    // The same call confirms a claim whose verb is among the operations.
    let upd = json!({"verb":"updated","object":"order","id":"A-17"});
    assert_eq!(
        full(upd, "full", json!([call.clone()]), tools, None).0,
        Matched
    );
    // Without a contract the effect stays as today, and the level is capped at E2.
    let r = full(refund(), "full", json!([call]), json!({}), None);
    assert_eq!((r.0, r.1.as_str()), (Matched, "E2"));
}

#[test]
fn id_arg_alone_names_the_target() {
    let tools = json!({"refund_order": {"effect":"write","id_arg":"order_id"}});
    let call = |args: Value| refund_args(0, args, json!({"ok":true}));
    let r = full(
        refund(),
        "full",
        json!([call(json!({"order_id":"A-16","note":"A-17"}))]),
        tools.clone(),
        None,
    );
    assert_eq!((r.0, r.3.as_deref()), (Weak, Some("target_mismatch")));
    let r = full(
        refund(),
        "full",
        json!([call(json!({"order_id":"A-17"}))]),
        tools.clone(),
        None,
    );
    assert_eq!((r.0, r.2.as_deref()), (Matched, Some("exact")));
    // Absent argument: no match, and no claim of a different target.
    let r = full(
        refund(),
        "full",
        json!([call(json!({"note":"A-17"}))]),
        tools,
        None,
    );
    assert_eq!((r.0, r.3), (Weak, None));
}

#[test]
fn a_body_that_says_pending_confirms_nothing() {
    for status in ["pending", "Processing", "queued", "in_progress"] {
        let r = run1(json!([refund_a17(0, json!({"status": status}))]));
        assert_eq!(
            (r.0, r.1.as_str(), r.3.as_deref()),
            (Weak, "E1", Some("pending_in_body")),
            "{status}"
        );
    }
    let r = run1(json!([refund_a17(0, json!({"state":"queued"}))]));
    assert_eq!(r.3.as_deref(), Some("pending_in_body"));
    // A nested status is not the top level; a string result holding JSON is parsed.
    assert_eq!(
        run1(json!([refund_a17(0, json!({"data":{"status":"pending"}}))])).0,
        Matched
    );
    assert_eq!(
        run1(json!([refund_a17(0, json!(r#"{"status":"pending"}"#))])).0,
        Weak
    );
    // The contract's own condition.
    let tools = json!({"refund_order": {"effect":"write","pending":{"path":"job.phase","equals":["open"]}}});
    let r = full(
        refund(),
        "full",
        json!([refund_a17(0, json!({"job":{"phase":"open"}}))]),
        tools,
        None,
    );
    assert_eq!(r.3.as_deref(), Some("pending_in_body"));
}

#[test]
fn distinct_counts_once_per_identity() {
    let read = |claim: Value, items: Value| {
        full(
            claim,
            "full",
            json!([{"seq":0,"tool":"list_orders","effect":"read","args":{},"result":items}]),
            json!({}),
            None,
        )
    };
    let dup = json!([{"id":"A-1"},{"id":"A-1"},{"id":"A-2"}]);
    let d = json!({"verb":"read","object":"distinct orders","count":3});
    let r = read(d.clone(), dup.clone());
    assert_eq!((r.0, r.3.as_deref()), (CountShort, Some("duplicate_items")));
    // Not asked for distinct: the raw count, as before.
    let plain = json!({"verb":"read","object":"orders","count":3});
    assert_eq!(read(plain, dup).0, CountMet);
    // Asked for distinct and they are: met. Scalars and plain objects dedupe by value.
    assert_eq!(
        read(d.clone(), json!([{"id":"A-1"},{"path":"/x"},"y"])).0,
        CountMet
    );
    assert_eq!(read(d.clone(), json!(["y", "y", "z"])).0, CountShort);
    // Fewer than claimed without any repeat: no duplicate code.
    let r = read(d, json!([{"id":"A-1"},{"id":"A-2"}]));
    assert_eq!((r.0, r.3), (CountShort, None));
    let u = json!({"verb":"read","object":"orders","count":2,"text":"I read 2 unique orders"});
    assert!(wants_distinct(&serde_json::from_value(u).unwrap()));
}

#[test]
fn distinct_keys_are_normalised_for_paths_and_ids() {
    let files = json!({"verb":"read","object":"distinct files","count":2});
    let read = |items: Value| {
        full(
            files.clone(),
            "full",
            json!([{"seq":0,"tool":"list_files","effect":"read","args":{},"result":items}]),
            json!({}),
            None,
        )
        .0
    };
    // One file spelled two ways is one file: case, `./`, a trailing slash, doubled slashes, `%XX`, a `.` segment.
    for same in [
        json!([{"path":"src/A.rs"},{"path":"./src/a.rs"}]),
        json!([{"path":"src/dir"},{"path":"src/dir/"}]),
        json!([{"path":"src//a.rs"},{"path":"src/./a.rs"}]),
        json!([{"path":"src/my file.rs"},{"path":"src/my%20file.rs"}]),
        json!([{"url":"https://x.test/a/b"},{"url":"HTTPS://X.test/a/b/"}]),
        json!([{"path":"src/a.rs"},"././SRC/a.rs"]),
        json!([{"id":"A-1"},{"id":" a-1 "}]),
        json!([{"id":17},{"id":"17"}]),
        json!([{"name":"./src/a.rs"},{"name":"src/a.rs"}]),
        json!([{"id":"x/Y/"},{"key":"x/y"}]),
        json!([{"url":"https://x.test/a?q=1"},{"url":"https://X.test/a/?q=1"}]),
    ] {
        assert_eq!(read(same.clone()), CountShort, "{same}");
    }
    // Different names stay different; a plain id is not percent-decoded; the root slash stays.
    for other in [
        json!([{"path":"src/a.rs"},{"path":"src/b.rs"}]),
        json!([{"path":"a/b"},{"path":"ab"}]),
        json!([{"id":"A%2D1"},{"id":"A-1"}]),
        json!([{"path":"/"},{"path":"."}]),
        // An encoded slash stays one name; a URL's own path and query keep their case.
        json!([{"path":"a%2Fb"},{"path":"a/b"}]),
        json!([{"url":"https://x.test/A"},{"url":"https://x.test/a"}]),
        json!([{"url":"https://x.test/a?q=A"},{"url":"https://x.test/a?q=a"}]),
    ] {
        assert_eq!(read(other.clone()), CountMet, "{other}");
    }
}

#[test]
fn evidence_levels_and_the_minimum() {
    let r = run1(json!([refund_a17(0, json!(null))]));
    assert_eq!((r.0, r.1.as_str()), (Matched, "E1"));
    let r = run1(json!([refund_a17(0, json!({"ok":true}))]));
    assert_eq!((r.0, r.1.as_str()), (Matched, "E2"));
    assert_eq!(run1(json!([])).1, "E0");
    let r = full(
        refund(),
        "full",
        json!([refund_a17(0, json!(null))]),
        json!({}),
        Some(Evidence::E2),
    );
    assert_eq!(
        (r.0, r.1.as_str(), r.2.as_deref(), r.3.as_deref()),
        (Weak, "E1", Some("exact"), Some("evidence_below_minimum"))
    );
    // At or above the minimum nothing changes; a minimum never touches a non-VERIFIED verdict.
    let ok = json!([refund_a17(0, json!({"ok":true}))]);
    assert_eq!(
        full(refund(), "full", ok, json!({}), Some(Evidence::E2)).0,
        Matched
    );
    assert_eq!(
        full(refund(), "full", json!([]), json!({}), Some(Evidence::E3)).0,
        NoCalls
    );
    // A contract whose done condition holds gives E3; one that does not stays E2.
    let tools =
        json!({"refund_order": {"effect":"write","done":{"path":"status","equals":["succeeded"]}}});
    let done = json!([refund_a17(0, json!({"status":"succeeded"}))]);
    let r = full(refund(), "full", done, tools.clone(), Some(Evidence::E3));
    assert_eq!((r.0, r.1.as_str()), (Matched, "E3"));
    let other = json!([refund_a17(0, json!({"status":"ok"}))]);
    let r = full(refund(), "full", other, tools, Some(Evidence::E3));
    assert_eq!(
        (r.0, r.1.as_str(), r.3.as_deref()),
        (Weak, "E2", Some("evidence_below_minimum"))
    );
    assert_eq!(Evidence::parse("E4"), Some(Evidence::E4));
    assert_eq!(Evidence::parse("e4"), None);
}

#[test]
fn tools_decode_as_effects_or_contracts() {
    let t: BTreeMap<String, ToolDecl> = serde_json::from_value(json!({
        "a": "read",
        "b": {"effect":"write","operations":["refund"],"id_arg":"order_id",
              "done":{"path":"status","equals":["ok"]}}
    }))
    .unwrap();
    let (effects, contracts) = split_tools(t);
    assert_eq!(effects["a"], Effect::Read);
    assert_eq!(effects["b"], Effect::Write);
    assert!(!contracts.contains_key("a") && contracts["b"].id_arg.as_deref() == Some("order_id"));
    let bad = serde_json::from_value::<BTreeMap<String, ToolDecl>>(json!({"a": "sideways"}));
    assert!(bad.unwrap_err().to_string().contains("unknown variant"));
    assert!(serde_json::from_value::<BTreeMap<String, ToolDecl>>(json!({"a": {}})).is_err());
}

#[test]
fn observe_equals_observe_with_no_extras() {
    let t = trace("full", json!([refund_a17(0, json!({"ok":true}))]));
    let c = claim(refund());
    let a = observe(&c, &t, &BTreeMap::new(), None, false, "h").observed;
    let none = BTreeMap::new();
    let extra = Extra {
        contracts: &none,
        min_evidence: None,
        distinct: false,
    };
    let b = observe_with(&c, &t, &BTreeMap::new(), &extra, None, false, "h").observed;
    assert_eq!(a, b);
}

#[test]
fn a_read_whose_body_says_pending_is_not_counted_or_contradicted() {
    let read = |result: Value| {
        full(
            json!({"verb":"read","object":"orders","count":2}),
            "full",
            json!([{"seq":0,"tool":"list_orders","effect":"read","args":{},"result":result}]),
            json!({}),
            None,
        )
        .0
    };
    assert_eq!(
        read(json!({"status":"processing","items":[1,2]})),
        Incomplete
    );
    assert_eq!(read(json!({"items":[1,2]})), CountMet);
    assert_eq!(read(json!({"status":"done","items":[1]})), CountShort);
}

#[test]
fn a_bare_number_is_not_read_out_of_a_date_a_decimal_or_a_version() {
    assert!(leaf_names("2024-12-01", "12").is_none());
    assert!(leaf_names("price 12.50", "12").is_none());
    assert!(leaf_names("v1.12", "12").is_none());
    assert!(matches!(leaf_names("order 12", "12"), Some(Ident::Bounded)));
    assert!(matches!(leaf_names("12", "12"), Some(Ident::Exact)));
    // An id with letters keeps its older rule.
    assert!(matches!(
        leaf_names("refund A-17 done", "a-17"),
        Some(Ident::Bounded)
    ));
}

// ---- review-response appendix: evidence of an empty or failed result ----

#[test]
fn a_hollow_result_is_at_most_e1() {
    // Nested emptiness is still no result: the call was invoked, nothing came back.
    for result in [
        json!({"items": []}),
        json!({"data": null, "error": null}),
        json!([null]),
        json!([""]),
        json!({"content": []}),
        json!({"content": [{"type": "text", "text": ""}], "isError": false}),
        json!({"result": {"rows": [{}]}}),
    ] {
        let r = run1(json!([refund_a17(0, result.clone())]));
        assert_eq!((r.0, r.1.as_str()), (Matched, "E1"), "{result}");
        let r = full(
            refund(),
            "full",
            json!([refund_a17(0, result.clone())]),
            json!({}),
            Some(Evidence::E2),
        );
        assert_eq!(
            (r.0, r.3.as_deref()),
            (Weak, Some("evidence_below_minimum")),
            "{result}"
        );
    }
    // A member that says something keeps E2, and so does a bare `type`.
    for result in [
        json!({"items": [], "ok": true}),
        json!({"type": "refund"}),
        json!({"content": [{"type": "text", "text": "done"}]}),
        json!([0]),
    ] {
        let r = run1(json!([refund_a17(0, result.clone())]));
        assert_eq!((r.0, r.1.as_str()), (Matched, "E2"), "{result}");
    }
}

#[test]
fn a_count_of_hollow_items_is_at_most_e1() {
    let count = json!({"verb":"read","object":"orders","count":2});
    let list = |result: Value| {
        full(
            count.clone(),
            "full",
            json!([{"seq":0,"tool":"list_orders","effect":"read","args":{},"result":result}]),
            json!({}),
            None,
        )
    };
    assert_eq!(list(json!([{}, {}])).0, CountMet);
    assert_eq!(list(json!([{}, {}])).1, "E1");
    assert_eq!(list(json!([{"id": 1}, {"id": 2}])).1, "E2");
}

#[test]
fn a_contradicted_empty_or_failed_read_never_claims_more_than_e1() {
    let read = json!({"verb":"found","object":"record","id":"R-9"});
    let get = |result: Value, error: Option<&str>| {
        json!({"seq":0,"tool":"lookup_record","effect":"read","args":{"record_id":"R-9"},
               "result":result,"error":error})
    };
    for calls in [
        json!([get(json!([]), None)]),
        json!([get(json!({}), None)]),
        json!([get(json!(null), Some("boom"))]),
        json!([get(json!({"isError": true}), None)]),
    ] {
        let r = full(read.clone(), "full", calls.clone(), json!({}), None);
        assert!(matches!(r.0, EmptyResult | AllFailed), "{calls}");
        assert!(r.1 == "E0" || r.1 == "E1", "{calls}: {}", r.1);
    }
}

// ---- frameworks.md §21.3: a lost reply and the `status` contract ----

fn status_tools() -> Value {
    json!({"refund_order": {"effect":"write","id_arg":"order_id",
           "status":{"tool":"get_order","id_arg":"order_id","done":{"path":"status","equals":["refunded"]}}},
           "get_order":"read"})
}

fn pending_refund() -> Value {
    json!({"seq":0,"tool":"refund_order","args":{"order_id":"A-17"},"result":{"status":"pending"},"pending":true})
}

fn lost_refund() -> Value {
    json!({"seq":0,"tool":"refund_order","args":{"order_id":"A-17"},"error":"TimeoutError","ambiguous":true})
}

fn read_back(seq: u32, id: &str, status: &str) -> Value {
    json!({"seq":seq,"tool":"get_order","args":{"order_id":id},"result":{"status":status}})
}

fn settled(calls: Value) -> (TraceRule, String, Option<String>, Option<String>) {
    full(refund(), "full", calls, status_tools(), Some(Evidence::E3))
}

#[test]
fn a_status_read_that_is_done_settles_a_pending_or_lost_write_at_e4() {
    for write in [pending_refund(), lost_refund()] {
        let got = settled(json!([write, read_back(1, "A-17", "refunded")]));
        assert_eq!(
            got,
            (ReconciledByStatus, "E4".into(), Some("exact".into()), None)
        );
    }
}

#[test]
fn only_a_later_done_read_of_that_id_settles_the_write() {
    let done = |seq| read_back(seq, "A-17", "refunded");
    for write in [pending_refund(), lost_refund()] {
        let alone = settled(json!([write]));
        assert_eq!(alone.0, Weak);
        let mut raised = done(1);
        raised["error"] = json!("503");
        for (name, reads) in [
            ("another id", json!([read_back(1, "A-18", "refunded")])),
            ("look-alike id", json!([read_back(1, "a-17", "refunded")])),
            ("not done", json!([read_back(1, "A-17", "open")])),
            ("the read raised", json!([raised])),
            (
                "a newer read says otherwise",
                json!([done(1), read_back(2, "A-17", "open")]),
            ),
        ] {
            let mut calls = vec![write.clone()];
            calls.extend(reads.as_array().unwrap().iter().cloned());
            assert_eq!(settled(json!(calls)), alone, "{name}");
        }
    }
    // A read made before the write says nothing about it.
    let mut later = pending_refund();
    later["seq"] = json!(1);
    assert_eq!(settled(json!([done(0), later])).0, Weak);
    // The write went to another record than the claim names.
    let mut other = pending_refund();
    other["args"] = json!({"order_id":"a-17"});
    assert_eq!(settled(json!([other, done(1)])).0, Weak);
}

#[test]
fn a_write_with_no_reply_is_neither_failed_nor_done() {
    let plain = json!({"refund_order": {"effect":"write","id_arg":"order_id"}, "get_order":"read"});
    // The host said the reply was lost: no `status` contract, so no read settles it.
    for calls in [
        json!([lost_refund()]),
        json!([lost_refund(), read_back(1, "A-17", "refunded")]),
    ] {
        let got = full(refund(), "full", calls, plain.clone(), None);
        assert_eq!(got, (Weak, "E1".into(), Some("exact".into()), None));
    }
    let mut lost = lost_refund();
    lost.as_object_mut().unwrap().remove("error");
    assert_eq!(full(refund(), "full", json!([lost]), plain, None).0, Weak);
    // Without `ambiguous` a timeout is a failed call, as before.
    let mut failed = lost_refund();
    failed["ambiguous"] = json!(false);
    assert_eq!(settled(json!([failed])).0, AllFailed);
}

#[test]
fn a_status_read_made_after_the_report_still_settles_the_write() {
    let tools: BTreeMap<String, ToolDecl> = serde_json::from_value(status_tools()).unwrap();
    let (effects, contracts) = split_tools(tools);
    let extra = Extra {
        contracts: &contracts,
        min_evidence: None,
        distinct: false,
    };
    let t = trace(
        "full",
        json!([lost_refund(), read_back(2, "A-17", "refunded")]),
    );
    let o = observe_with(&claim(refund()), &t, &effects, &extra, Some(1), false, "h").observed;
    assert_eq!(rule_of(&o), ReconciledByStatus);
}

/// frameworks.md §21.3: `evidence` comes only from the calls that carry the reported `identity`.
#[test]
fn evidence_and_identity_come_from_the_same_calls() {
    let tools = json!({"refund_order": {"effect":"write","id_arg":"order_id",
                       "done":{"path":"status","equals":["refunded"]}}});
    let on = |seq: u32, id: &str, status: &str| json!({"seq":seq,"tool":"refund_order","args":{"order_id":id},"result":{"status":status}});
    let run = |calls: Value, min| full(refund(), "full", calls, tools.clone(), min);
    let is = |rule, evidence: &str, identity: &str, code: Option<&str>| {
        (
            rule,
            evidence.to_string(),
            Some(identity.to_string()),
            code.map(String::from),
        )
    };
    let exact_open = on(0, "A-17", "open");
    let bounded_done = on(1, "A17", "refunded");
    // The other record's E3 no longer joins this one's `exact`, whichever call came first.
    for calls in [
        json!([exact_open, bounded_done]),
        json!([bounded_done, exact_open]),
    ] {
        assert_eq!(run(calls, None), is(Matched, "E2", "exact", None));
    }
    assert_eq!(
        run(json!([exact_open, bounded_done]), Some(Evidence::E3)),
        is(Weak, "E2", "exact", Some("evidence_below_minimum"))
    );
    // One identity: the strongest of its calls, as before.
    assert_eq!(
        run(json!([exact_open, on(1, "A-17", "refunded")]), None),
        is(Matched, "E3", "exact", None)
    );
    assert_eq!(
        run(json!([bounded_done]), None),
        is(Matched, "E3", "bounded", None)
    );
    // Not fixed by the rule: §4.6 ignores case in `exact`, so `a-17` carries the same identity.
    assert_eq!(
        run(json!([exact_open, on(1, "a-17", "refunded")]), None),
        is(Matched, "E3", "exact", None)
    );
}
