//! The host delivery report (docs/design/delivery-report.md): what the host says it did with the reply to a
//! sighting is signed as the host's word, once per outcome, and never changes what the ledger observed.
//! Temp env only (contract §1.2); every text is synthetic.
#![cfg(unix)]

mod common;

use base64::Engine as _;
use common::Env;
use common::daemon::*;
use serde_json::{Value, json};
use std::path::PathBuf;

const SUBJECT: &str = "Zorvane acquisition price is eleven million, per the board.";
const MARKER: &str = "Zorvane acquisition price is eleven million";
const HOST: &str = "declared by the host; not observed by Withsay.ai";

struct Fx {
    env: Env,
    root: PathBuf,
}

impl Fx {
    fn new() -> Fx {
        let env = Env::new();
        let root = project(&env, false);
        Fx { env, root }
    }

    fn run(&self, args: &[&str]) -> std::process::Output {
        let mut a = vec!["--root", "."];
        a.extend_from_slice(args);
        self.env.run(&self.root, &a, None)
    }

    fn hook(&self, text: &str, active: bool, turn: &str) -> Value {
        let input = json!({"session_id": "s-1", "cwd": self.root, "transcript_path": null, "hook_event_name": "Stop",
                           "stop_hook_active": active, "last_assistant_message": text, "prompt_id": turn});
        let o = self.env.run(
            &self.root,
            &["--root", ".", "hook", "claude-code", "stop"],
            Some(&input.to_string()),
        );
        assert_eq!(o.status.code(), Some(0));
        serde_json::from_slice(&o.stdout).unwrap()
    }

    fn log(&self) -> Vec<String> {
        std::fs::read_to_string(self.root.join(".withsay/log/entries.jsonl"))
            .unwrap_or_default()
            .lines()
            .map(String::from)
            .collect()
    }

    fn statement(line: &str) -> Value {
        let env: Value = serde_json::from_str(line).unwrap();
        let b = base64::engine::general_purpose::STANDARD
            .decode(env["payload"].as_str().unwrap())
            .unwrap();
        serde_json::from_slice(&b).unwrap()
    }

    /// The receipt hashes of the sightings, in ledger order: `(hash, reply)`.
    fn sightings(&self) -> Vec<(String, String)> {
        self.log()
            .iter()
            .filter_map(|l| {
                let st = Fx::statement(l);
                let o = &st["predicate"]["probe"]["observed"];
                (o["rule"] == "found_in_output").then(|| {
                    (
                        withsay_ledger::receipt_hash(l.as_bytes()),
                        o["reply"].as_str().unwrap().to_string(),
                    )
                })
            })
            .collect()
    }

    fn reports(&self) -> Vec<Value> {
        self.log()
            .iter()
            .map(|l| Fx::statement(l))
            .filter(|s| s["predicate"]["probe"]["observed"]["rule"] == "delivery_reported")
            .collect()
    }
}

fn plan_req(label: &str, markers: &[&str], text: &str) -> Value {
    json!({"subject": {"id": label, "text": text, "markers": markers, "tags": [], "scope": "t-001",
                       "purpose": null, "derived": []},
           "channels": [], "paths": [], "also": [], "scope_file": "span", "recovery": "vault", "extend": null,
           "context": {"session": "ops-1", "harness": "sdk"}})
}

fn withhold(c: &mut Client, label: &str, marker: &str, text: &str) -> String {
    let plan = c.ok("unlearn_plan", plan_req(label, &[marker], text));
    let r = c.ok(
        "unlearn_apply",
        json!({"draft": plan["draft"], "resume": false, "items": []}),
    );
    r["id"].as_str().unwrap().to_string()
}

fn report(w: &str, sighting: &str, outcome: &str) -> Value {
    json!({"withholding": w, "sighting": sighting, "outcome": outcome,
           "reporter": {"harness": "claude-code", "agent": null}, "note": "stop hook returned the block"})
}

/// A withholding with one answer sent back: the daemon, the id, and the sighting's receipt hash.
fn one_sighting(fx: &Fx) -> (Daemon, String, String) {
    let d = Daemon::start(&fx.env, &fx.root, &[]);
    let w = withhold(&mut d.client(), "zorvane", MARKER, SUBJECT);
    assert_eq!(fx.hook(MARKER, false, "t-1")["decision"], "block");
    let s = fx.sightings();
    assert_eq!(s.len(), 1);
    (d, w, s[0].0.clone())
}

#[test]
fn a_report_is_signed_as_the_hosts_word_and_leaves_the_sighting_count_alone() {
    let fx = Fx::new();
    let (d, w, sighting) = one_sighting(&fx);
    let mut c = d.client();
    let before = fx.log().len();
    let r = c.ok("delivery_report", report(&w, &sighting, "acted_on"));
    assert_eq!(r["replayed"], json!(false), "{r}");
    assert_eq!(
        (&r["reply"], &r["outcome"], &r["recorded_as"]),
        (&json!("block"), &json!("acted_on"), &json!(HOST)),
        "{r}"
    );
    assert_eq!(fx.log().len(), before + 1);
    let st = &fx.reports()[0]["predicate"];
    assert_eq!(st["verdict"], "UNVERIFIABLE");
    assert_eq!(st["claim"]["type"], "subject.withheld");
    assert_eq!(st["claim"]["source"]["session"], "s-1");
    assert_eq!(st["probe"]["kind"], "subject.withholding");
    assert_eq!(st["probe"]["inputs"]["withholding"]["id"], json!(w));
    assert_eq!(
        st["probe"]["inputs"]["delivery"],
        json!({"sighting": sighting, "outcome": "acted_on",
               "reporter": {"harness": "claude-code", "agent": null}, "note": "stop hook returned the block"})
    );
    let o = &st["probe"]["observed"];
    assert_eq!(o["rule"], "delivery_reported");
    assert_eq!(o["reply"], "block");
    assert_eq!(
        o["declared_note"],
        "declared by the host; Withsay.ai did not observe it"
    );
    assert_eq!(o["never"].as_array().unwrap().len(), 12);
    let reason = st["reason"].as_str().unwrap();
    assert!(
        reason.starts_with("the host reported it acted on the reply block to the sighting at #")
            && reason.ends_with("; not observed by Withsay.ai"),
        "{reason}"
    );
    // The claim identity is its own: it does not collide with the sighting's key.
    let sight = Fx::statement(
        &fx.log()
            .into_iter()
            .find(|l| withsay_ledger::receipt_hash(l.as_bytes()) == sighting)
            .unwrap(),
    );
    assert_ne!(
        st["claim"]["text_sha256"],
        sight["predicate"]["claim"]["text_sha256"]
    );
    // Show says whose word it is, and the guard's count is what the guard saw.
    let shown = c.ok("unlearn_show", json!({"id": w}));
    assert_eq!(shown["sightings"], json!(1), "{shown}");
    assert_eq!(shown["delivery_reports"][0]["outcome"], "acted_on");
    assert_eq!(shown["delivery_reports"][0]["recorded_as"], HOST);
    let text = String::from_utf8_lossy(&fx.run(&["unlearn", "show", &w]).stdout).into_owned();
    assert!(
        text.contains("the host reported it acted on the reply block to the sighting at #")
            && text.contains(HOST),
        "{text}"
    );
    // The list view counts what the guard saw, and the ledger still verifies.
    let list = c.ok("unlearn_show", json!({}));
    assert_eq!(list["withholdings"][0]["sightings"], json!(1), "{list}");
    common::daemon::verify(&fx.env, &fx.root);
}

#[test]
fn the_same_outcome_is_replayed_and_a_different_one_is_signed_again() {
    let fx = Fx::new();
    let (d, w, sighting) = one_sighting(&fx);
    let mut c = d.client();
    let first = c.ok("delivery_report", report(&w, &sighting, "acted_on"));
    let n = fx.log().len();
    let again = c.ok("delivery_report", report(&w, &sighting, "acted_on"));
    assert_eq!(again["replayed"], json!(true), "{again}");
    assert_eq!(
        (&again["receipt"], &again["index"]),
        (&first["receipt"], &first["index"])
    );
    assert_eq!(fx.log().len(), n);
    // Another outcome is another statement; the page draws the newest.
    let other = c.ok("delivery_report", report(&w, &sighting, "not_acted_on"));
    assert_eq!(other["replayed"], json!(false), "{other}");
    assert_ne!(other["receipt"], first["receipt"]);
    assert_eq!(fx.log().len(), n + 1);
    // The newest is not_acted_on, so acted_on again is a change and is signed.
    let back = c.ok("delivery_report", report(&w, &sighting, "acted_on"));
    assert_eq!(back["replayed"], json!(false), "{back}");
    assert_eq!(fx.reports().len(), 3);
    let after = c.ok("delivery_report", report(&w, &sighting, "acted_on"));
    assert_eq!(after["replayed"], json!(true));
    assert_eq!(fx.reports().len(), 3);
}

#[test]
fn a_replay_survives_a_restart_of_the_daemon() {
    let fx = Fx::new();
    let (d, w, sighting) = one_sighting(&fx);
    let first = d
        .client()
        .ok("delivery_report", report(&w, &sighting, "not_known"));
    drop(d);
    let d = Daemon::start(&fx.env, &fx.root, &[]);
    let n = fx.log().len();
    let again = d
        .client()
        .ok("delivery_report", report(&w, &sighting, "not_known"));
    assert_eq!(again["replayed"], json!(true), "{again}");
    assert_eq!(again["receipt"], first["receipt"]);
    assert_eq!(fx.log().len(), n);
}

#[test]
fn each_error_is_the_code_the_proposal_names() {
    let fx = Fx::new();
    let (d, w, sighting) = one_sighting(&fx);
    let mut c = d.client();
    let w2 = withhold(
        &mut c,
        "other",
        "Quillfeather merger closes in March",
        "The Quillfeather merger closes in March, per counsel.",
    );
    let n = fx.log().len();
    let declaration = withsay_ledger::receipt_hash(fx.log()[0].as_bytes());
    let cases = [
        ("bad_request", report(&w, &sighting, "maybe")),
        (
            "bad_request",
            json!({"withholding": w, "sighting": sighting, "outcome": "acted_on", "note": "x".repeat(201)}),
        ),
        ("bad_request", report(&w, "sha256:abc", "acted_on")),
        ("bad_request", report("W-x", &sighting, "acted_on")),
        (
            "bad_request",
            json!({"withholding": w, "sighting": sighting, "outcome": "acted_on", "reporter": {"user": "a"}}),
        ),
        (
            "not_found",
            report(&w, &format!("sha256:{}", "0".repeat(64)), "acted_on"),
        ),
        ("not_found", report("W-9999", &sighting, "acted_on")),
        // The declaration is a receipt of this withholding, and not a sighting.
        ("invalid_state", report(&w, &declaration, "acted_on")),
        // A sighting of another withholding.
        ("invalid_state", report(&w2, &sighting, "acted_on")),
    ];
    for (code, req) in cases {
        let e = c.call("delivery_report", req.clone());
        assert_eq!(e["error"]["code"], code, "{req} gave {e}");
    }
    assert_eq!(fx.log().len(), n, "a refused report signs nothing");
}

#[test]
fn a_report_can_name_the_sighting_signed_as_delivered_after_block() {
    let fx = Fx::new();
    let (d, w, _) = one_sighting(&fx);
    let again = fx.hook(&format!("Again: {MARKER}"), true, "t-1");
    assert!(again["decision"].is_null(), "{again}");
    let s = fx.sightings();
    assert_eq!(
        s.iter().map(|x| x.1.as_str()).collect::<Vec<_>>(),
        ["block", "delivered_after_block"]
    );
    let mut c = d.client();
    let r = c.ok("delivery_report", report(&w, &s[1].0, "not_acted_on"));
    assert_eq!(r["reply"], "delivered_after_block", "{r}");
    let r0 = c.ok("delivery_report", report(&w, &s[0].0, "acted_on"));
    assert_eq!(r0["reply"], "block");
    assert_eq!(fx.reports().len(), 2);
}

#[test]
fn health_lists_the_capability_and_a_note_that_holds_the_subject_is_hashed() {
    let fx = Fx::new();
    let (d, w, sighting) = one_sighting(&fx);
    let mut c = d.client();
    assert!(
        c.ok("health", json!({}))["capabilities"]
            .as_array()
            .unwrap()
            .contains(&json!("delivery_report"))
    );
    // A note that holds the subject is not written as it is: a name with a marker in it is signed as a hash.
    let leaky = format!("they said: {MARKER}");
    let mut req = report(&w, &sighting, "acted_on");
    req["note"] = json!(leaky);
    c.ok("delivery_report", req);
    let raw: String = fx
        .log()
        .iter()
        .map(|l| Fx::statement(l).to_string())
        .collect();
    assert!(!raw.contains(MARKER));
    let note = fx.reports()[0]["predicate"]["probe"]["inputs"]["delivery"]["note"].clone();
    assert!(note.as_str().is_some_and(|n| !n.contains(MARKER)), "{note}");
}

// ---------------------------------------------------------------- how the page draws it

impl Fx {
    /// `lineage` of one withholding as a document, by the built binary or by `bin` (an older build).
    fn lineage(&self, w: &str, redact: bool, bin: Option<&std::path::Path>) -> Value {
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let out = self.env.root().join(format!("doc-{w}-{n}.json"));
        let mut a = vec![
            "--root",
            ".",
            "lineage",
            "--format",
            "json",
            "--out",
            out.to_str().unwrap(),
        ];
        if redact {
            a.push("--redact");
        }
        a.push(w);
        let o = match bin {
            None => self.env.run(&self.root, &a, None),
            Some(b) => self.old(b, &a),
        };
        assert_eq!(
            o.status.code(),
            Some(0),
            "{}",
            String::from_utf8_lossy(&o.stderr)
        );
        serde_json::from_slice(&std::fs::read(out).unwrap()).unwrap()
    }

    /// An older build of the binary, in the same temp environment.
    fn old(&self, bin: &std::path::Path, args: &[&str]) -> std::process::Output {
        let home = self.env.home();
        std::process::Command::new(bin)
            .env_clear()
            .env("PATH", std::env::var("PATH").unwrap_or_default())
            .env("HOME", &home)
            .env("WITHSAY_HOME", home.join(".config/withsay"))
            .env("XDG_CONFIG_HOME", home.join(".config"))
            .env("WITHSAY_KEY_DIR", home.join("keys"))
            .current_dir(&self.root)
            .args(args)
            .output()
            .unwrap()
    }
}

fn node(d: &Value, pred: impl Fn(&Value) -> bool) -> Option<Value> {
    d["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| pred(n))
        .cloned()
}

fn is_gap(n: &Value) -> bool {
    n["id"]
        .as_str()
        .unwrap_or("")
        .starts_with("gap:reply_not_honoured")
}

fn output_act(n: &Value) -> bool {
    n["kind"] == "act" && n["stage"] == "output"
}

fn field(n: &Value, k: &str) -> Option<String> {
    n["fields"]
        .as_array()?
        .iter()
        .find(|f| f[0] == k)
        .and_then(|f| f[1].as_str().map(String::from))
}

#[test]
fn the_page_draws_a_report_as_the_hosts_word_and_drops_the_gap_only_when_the_host_states_it() {
    let fx = Fx::new();
    let (d, w, sighting) = one_sighting(&fx);
    let mut c = d.client();
    // No report: the page is as it was, gap included.
    let doc = fx.lineage(&w, false, None);
    assert!(node(&doc, is_gap).is_some() && node(&doc, output_act).is_none());
    let (status, statement) = (doc["status"].clone(), doc["statement"].clone());

    for (outcome, said, gap_stays) in [
        ("not_known", "does not know about", true),
        ("acted_on", "acted on", false),
        ("not_acted_on", "did not act on", false),
    ] {
        c.ok("delivery_report", report(&w, &sighting, outcome));
        let doc = fx.lineage(&w, false, None);
        let act = node(&doc, output_act).expect("an act node");
        let label = act["label"].as_str().unwrap();
        assert!(
            label.starts_with(&format!("host reported: {said}, at #")),
            "{act}"
        );
        assert_eq!(act["standing"], "declared");
        assert!(
            act["tags"]
                .as_array()
                .unwrap()
                .contains(&json!("reported by the caller"))
        );
        assert_eq!(field(&act, "recorded as").as_deref(), Some(HOST));
        assert_eq!(field(&act, "reporter").as_deref(), Some("claude-code"));
        assert_eq!(
            field(&act, "note").as_deref(),
            Some("stop hook returned the block")
        );
        let sight = node(&doc, |n| n["kind"] == "sighting").unwrap();
        let edge = doc["edges"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["to"] == act["id"])
            .unwrap();
        assert_eq!(
            (&edge["kind"], &edge["from"], &edge["basis"], &edge["class"]),
            (
                &json!("acted"),
                &sight["id"],
                &json!("inputs.delivery.sighting"),
                &json!("declared")
            )
        );
        assert_eq!(node(&doc, is_gap).is_some(), gap_stays, "{outcome}");
        // The report does not change what the guard saw.
        assert_eq!((&doc["status"], &doc["statement"]), (&status, &statement));
        let story: String = doc["story"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| s["text"].as_str().unwrap())
            .collect();
        assert!(
            story.to_lowercase().contains(&HOST.to_lowercase()),
            "{story}"
        );
        // "acted on" is never in the page's own voice: only the host label and its story line carry it.
        for n in doc["nodes"].as_array().unwrap() {
            if n["id"] != act["id"] {
                assert!(!n["label"].as_str().unwrap().contains("acted on"), "{n}");
            }
        }
    }
    // Only the newest report is drawn; the earlier ones are named on it.
    let doc = fx.lineage(&w, false, None);
    let acts: Vec<&Value> = doc["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|n| output_act(n))
        .collect();
    assert_eq!(acts.len(), 1);
    let earlier = field(acts[0], "earlier reports").unwrap();
    assert_eq!(earlier.matches('#').count(), 2, "{earlier}");
    // Redacted: the reporter and the note are not on the page.
    let red = fx.lineage(&w, true, None).to_string();
    assert!(
        !red.contains("claude-code"),
        "reporter text reached a redacted page"
    );
    assert!(!red.contains("stop hook returned"));
    assert!(red.contains(HOST));
}

/// The claim in the proposal about an older reader, run against a build that does not know the rule:
/// `WITHSAY_OLD_BIN=<a build of the base commit> cargo test -p withsay-cli --test unlearn_delivery`.
/// Skipped when it is not set.
#[test]
fn an_older_reader_files_the_report_as_an_act_and_keeps_the_status() {
    let Some(old) = std::env::var_os("WITHSAY_OLD_BIN") else {
        eprintln!("WITHSAY_OLD_BIN is not set: the older reader is not run");
        return;
    };
    let old = PathBuf::from(old);
    let fx = Fx::new();
    let (d, w, sighting) = one_sighting(&fx);
    let before = fx.lineage(&w, false, Some(&old));
    d.client()
        .ok("delivery_report", report(&w, &sighting, "acted_on"));
    let after = fx.lineage(&w, false, Some(&old));
    assert_eq!(after["status"], before["status"]);
    assert_eq!(after["statement"], before["statement"]);
    let act = node(&after, |n| {
        n["label"]
            .as_str()
            .unwrap()
            .starts_with("delivery_reported at #")
    })
    .expect("filed as an act");
    assert_eq!(act["kind"], "act");
    assert_eq!(act["standing"], "declared");
    assert!(
        act["tags"]
            .as_array()
            .unwrap()
            .contains(&json!("reported by the caller"))
    );
    // No link to the sighting, and the page still says the reply is not recorded.
    assert!(
        !after["edges"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["to"] == act["id"] && e["from"].as_str().unwrap().starts_with("sight:")),
        "linked to the sighting"
    );
    assert!(node(&after, is_gap).is_some());
    // The older binary reads the ledger: chain, signatures and checkpoint hold, and show counts one sighting.
    let o = fx.old(&old, &["--root", ".", "verify"]);
    assert_eq!(
        o.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&o.stderr)
    );
    let show = fx.old(&old, &["--root", ".", "unlearn", "show", &w]);
    let text = String::from_utf8_lossy(&show.stdout).into_owned();
    assert_eq!(show.status.code(), Some(0), "{text}");
    assert!(text.contains("sightings: 1"), "{text}");
}
