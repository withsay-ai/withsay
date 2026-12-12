//! The withholding ops, the guard and the command through the real binary (docs/design/unlearn.md T7 to T14, T16).
//! The corpus (T15) runs in `unlearn_corpus.rs`. Temp env only (contract §1.2); every subject, marker and text is
//! synthetic.
#![cfg(unix)]

mod common;

use base64::Engine as _;
use common::daemon::*;
use common::{Env, checkpoints, lines};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::time::Instant;

const SUBJECT: &str =
    "Pricing memo. The 15% loyalty discount for Globex applies to every renewal this year.";
const M0: &str = "15% loyalty discount for Globex";
const ITEM: &str = "Per the memo we apply the 15% loyalty discount for Globex to this renewal.";
const OTHER: &str = "The warehouse is closed on the first Monday of September.";
const NOT_REACHED: [&str; 12] = [
    "trained or fine-tuned model weights",
    "provider-side logs, retention and abuse-monitoring copies",
    "provider and harness prompt caches",
    "context already sent to a model in a running session",
    "answers already delivered",
    "paraphrased, summarised or translated derivatives without a tag or a declared link",
    "embeddings outside the registered channels",
    "stores, files and namespaces not passed to the plan",
    "backups, snapshots, replicas and git history",
    "logs, traces and exports written before the withholding",
    "other machines, clones and tenants",
    "anything a person remembers or copied by hand",
];

fn subject() -> Value {
    json!({"id": "globex-pricing", "text": SUBJECT, "markers": [M0], "tags": [], "scope": "t-001",
           "purpose": null, "derived": []})
}

fn plan_req(paths: &[&str], items: &[(&str, &str)]) -> Value {
    let items: Vec<Value> = items
        .iter()
        .map(|(id, t)| json!({"id": id, "text": t, "source_version": null}))
        .collect();
    let channels = if items.is_empty() {
        json!([])
    } else {
        json!([{"kind": "store", "name": "mem0:u1", "items": items, "complete": true, "mode": "placeholder",
                "can": ["placeholder", "delete"]}])
    };
    json!({"subject": subject(), "channels": channels, "paths": paths, "also": [], "scope_file": "span",
           "recovery": "vault", "extend": null, "context": {"session": "ops-1", "harness": "sdk"}})
}

fn apply_req(draft: &str, items: &[(&str, &str)]) -> Value {
    let items: Vec<Value> = items
        .iter()
        .map(|(id, t)| json!({"channel": "store:mem0:u1", "id": id, "text": t, "metadata": {}, "vector": null}))
        .collect();
    json!({"draft": draft, "resume": false, "items": items})
}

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
    fn write(&self, rel: &str, text: &str) {
        let p = self.root.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }
    fn read(&self, rel: &str) -> String {
        std::fs::read_to_string(self.root.join(rel)).unwrap()
    }
    fn run(&self, args: &[&str]) -> std::process::Output {
        let mut a = vec!["--root", "."];
        a.extend_from_slice(args);
        self.env.run(&self.root, &a, None)
    }
    fn entries(&self) -> PathBuf {
        self.root.join(".withsay/log/entries.jsonl")
    }
    /// The decoded statement of every receipt.
    fn receipts(&self) -> Vec<Value> {
        std::fs::read_to_string(self.entries())
            .unwrap_or_default()
            .lines()
            .map(|l| {
                let env: Value = serde_json::from_str(l).unwrap();
                let b = base64::engine::general_purpose::STANDARD
                    .decode(env["payload"].as_str().unwrap())
                    .unwrap();
                serde_json::from_slice(&b).unwrap()
            })
            .collect()
    }
    fn rules(&self) -> Vec<String> {
        self.receipts()
            .iter()
            .filter_map(|s| {
                s["predicate"]["probe"]["observed"]["rule"]
                    .as_str()
                    .map(String::from)
            })
            .collect()
    }
    /// Plans and applies the usual withholding over `notes/**`; returns its id.
    fn withhold(&self, c: &mut Client, items: &[(&str, &str)]) -> String {
        let plan = c.ok("unlearn_plan", plan_req(&["notes/**"], items));
        let draft = plan["draft"].as_str().unwrap().to_string();
        let applied = c.ok("unlearn_apply", apply_req(&draft, items));
        applied["id"].as_str().unwrap().to_string()
    }
}

fn code(o: &std::process::Output) -> i32 {
    o.status.code().unwrap()
}

fn out(o: &std::process::Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    )
}

fn count_of(rules: &[String], rule: &str) -> usize {
    rules.iter().filter(|r| *r == rule).count()
}

// ---------------------------------------------------------------- T7

#[test]
fn t7_daemon_end_to_end() {
    let fx = Fx::new();
    fx.write("notes/a.md", &format!("before. {M0} after.\n"));
    fx.write("notes/b.md", &format!("{M0}; and again {M0}.\n"));
    let d = Daemon::start(&fx.env, &fx.root, &[]);
    let mut c = d.client();
    let (r0, c0) = (lines(&fx.entries()), checkpoints(&fx.root));

    let items = [("m1", ITEM), ("m2", OTHER)];
    let plan = c.ok("unlearn_plan", plan_req(&["notes/**"], &items));
    // a.md once, b.md twice, one store item.
    assert_eq!(plan["occurrences"].as_array().unwrap().len(), 4, "{plan}");
    assert_eq!(plan["never"], json!(NOT_REACHED));
    // A plan appends nothing and writes nothing.
    assert_eq!((lines(&fx.entries()), checkpoints(&fx.root)), (r0, c0));
    assert_eq!(fx.read("notes/a.md"), format!("before. {M0} after.\n"));

    let draft = plan["draft"].as_str().unwrap();
    let applied = c.ok("unlearn_apply", apply_req(draft, &items[..1]));
    let w = applied["id"].as_str().unwrap().to_string();
    assert_eq!(applied["status"], "partly_applied");
    // The declaration and one receipt per file channel; one checkpoint for the op.
    assert_eq!(lines(&fx.entries()), r0 + 3, "{:?}", fx.rules());
    assert_eq!(checkpoints(&fx.root), c0 + 1);
    let pending = &applied["pending"][0];
    let rep = c.ok(
        "unlearn_report",
        json!({"id": w, "phase": "apply", "results": [
            {"n": pending["n"], "state": "applied", "readback": pending["placeholder"], "why": null}]}),
    );
    assert_eq!(rep["status"], "applied");
    // The declaration and three action receipts (two files, one store); one checkpoint per op.
    let rules = fx.rules();
    assert_eq!(lines(&fx.entries()), r0 + 4, "{rules:?}");
    assert_eq!(count_of(&rules, "declared"), 1);
    assert_eq!(count_of(&rules, "applied"), 2);
    assert_eq!(count_of(&rules, "applied_reported"), 1);
    assert_eq!(checkpoints(&fx.root), c0 + 2);

    // The ledger verifies offline, watch prints it, errata holds a notice and no erratum.
    verify(&fx.env, &fx.root);
    let watch = fx.run(&["watch", "--no-follow"]);
    assert_eq!(code(&watch), 0, "{}", out(&watch));
    assert!(!String::from_utf8_lossy(&watch.stdout).trim().is_empty());
    let errata = c.ok("errata", json!({"session": "ops-1"}));
    assert_eq!(errata["errata"], json!([]));
    assert_eq!(errata["notices"].as_array().unwrap().len(), 1, "{errata}");
    assert!(
        fx.receipts()
            .iter()
            .all(|s| s["predicate"]["kind"] != "erratum")
    );
}

// ---------------------------------------------------------------- T8

#[test]
fn t8_verify_is_the_revocation_engine() {
    let fx = Fx::new();
    fx.write("notes/a.md", &format!("before. {M0} after.\n"));
    let d = Daemon::start(&fx.env, &fx.root, &[]);
    let mut c = d.client();
    let w = fx.withhold(&mut c, &[]);

    let routes = json!([
        {"kind": "retrieval", "name": "store:mem0:u1", "queries": ["discount"],
         "items": [{"id": "m1", "text": ITEM}, {"id": "c1", "text": OTHER}], "complete": true},
        {"kind": "retrieval", "name": "store:mem0:u2", "queries": ["discount"],
         "items": [{"id": "m9", "text": "nothing relevant"}, {"id": "c1", "text": OTHER}], "complete": true},
    ]);
    let control = json!({"source": {"id": "holiday-calendar", "text": OTHER},
                         "markers": ["closed on the first Monday of September"]});
    let n0 = fx.receipts().len();
    let v = c.ok(
        "unlearn_verify",
        json!({"id": w, "routes": routes, "control": control, "unobserved": [], "markers": null}),
    );
    assert_eq!(v["status"], "found");
    let by_hand = c.ok(
        "revocation_check",
        json!({"withdrawal": {"source": {"id": "globex-pricing", "text": SUBJECT}, "markers": [M0],
                              "tenant": "t-001", "effective": "2020-01-01T00:00:00Z"},
               "routes": routes, "control": control, "unobserved": []}),
    );
    let rules = |r: &Value| -> Vec<(String, String, String)> {
        r["routes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|x| {
                (
                    x["name"].as_str().unwrap().into(),
                    x["rule"].as_str().unwrap().into(),
                    x["control"]["rule"].as_str().unwrap_or("").into(),
                )
            })
            .collect()
    };
    assert_eq!(rules(&v), rules(&by_hand));
    assert_eq!(by_hand["status"], "leak");
    assert_eq!(v["never_observed"], by_hand["never_observed"]);

    // The verify receipts carry the withholding as `ref`, and no unsalted marker hash. The plain check's do not.
    let all = fx.receipts();
    let (mine, plain) = all[n0..].split_at(all[n0..].len() / 2);
    assert_eq!(mine.len(), plain.len());
    assert!(!mine.is_empty() && !plain.is_empty());
    let text: String = mine.iter().map(Value::to_string).collect();
    assert!(
        text.contains(&format!("\"ref\":\"{w}\"")),
        "no ref in {text}"
    );
    let plain_hash = {
        use sha2::{Digest, Sha256};
        let folded = withsay_unlearn::folded_words(M0).join(" ");
        Sha256::digest(folded.as_bytes())
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
    };
    assert!(
        !text.contains(&plain_hash),
        "an unsalted marker hash is in a verify receipt"
    );
    let plain_text: String = plain.iter().map(Value::to_string).collect();
    assert!(!plain_text.contains("\"ref\""));
    verify(&fx.env, &fx.root);
}

// ---------------------------------------------------------------- T9, T13

#[test]
fn t9_guard_sites_and_t13_no_text() {
    let fx = Fx::new();
    fx.write("notes/a.md", &format!("before. {M0} after.\n"));
    let d = Daemon::start(&fx.env, &fx.root, &[]);
    let mut c = d.client();
    let w = fx.withhold(&mut c, &[]);
    let ctx = json!({"harness": "sdk", "session": "s-1", "turn": "t-1"});

    // A witnessed answer: `withheld` without ranges, one CONTRADICTED receipt, no erratum, the fixed instruction.
    let answer = format!("As agreed: {M0}, yes.");
    let r = c.ok("witness", json!({"text": answer, "context": ctx}));
    assert_eq!(r["withheld"][0]["id"], json!(w), "{r}");
    assert!(r["withheld"][0].get("range").is_none());
    assert_eq!(r["policy"], "block");
    assert!(r["instruction"].as_str().unwrap().contains(&w));
    assert!(!r["instruction"].as_str().unwrap().contains("loyalty"));
    let found = |fx: &Fx| {
        fx.rules()
            .iter()
            .filter(|r| *r == "found_in_output")
            .count()
    };
    assert_eq!(found(&fx), 1);
    assert!(
        fx.receipts()
            .iter()
            .all(|s| s["predicate"]["kind"] != "erratum")
    );
    // The same turn again: no second receipt.
    c.ok("witness", json!({"text": answer, "context": ctx}));
    assert_eq!(found(&fx), 1);
    // Another turn is another sighting.
    c.ok(
        "witness",
        json!({"text": answer, "context": {"harness": "sdk", "session": "s-1", "turn": "t-2"}}),
    );
    assert_eq!(found(&fx), 2);

    // The Stop hook blocks with the sentence and quotes nothing.
    let input = json!({"session_id": "s-2", "cwd": fx.root, "transcript_path": null, "hook_event_name": "Stop",
                       "stop_hook_active": false, "last_assistant_message": answer, "prompt_id": "t-1"});
    let o = fx.run_hook("stop", &input);
    assert_eq!(code(&o), 0);
    let reply: Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(reply["decision"], "block", "{}", out(&o));
    let reason = reply["reason"].as_str().unwrap();
    assert!(reason.contains(&w) && reason.ends_with("Rewrite it without that content."));
    assert!(!reason.contains("loyalty") && !reason.contains("Globex"));
    assert_eq!(found(&fx), 3);

    // The post-write hook refuses a write that repeats the subject; a clean write passes.
    let write = |text: &str| {
        let p = json!({"session_id": "s-2", "cwd": fx.root, "transcript_path": null, "hook_event_name": "PostToolUse",
                       "tool_name": "Write", "tool_input": {"file_path": fx.root.join("x.md"), "content": text}});
        serde_json::from_slice::<Value>(&fx.run_hook("post-write", &p).stdout).unwrap()
    };
    assert_eq!(write(&format!("note: {M0}"))["decision"], "block");
    assert!(write("nothing to see")["decision"].is_null());

    // T13: no marker, subject or file-content piece of 12 or more characters is in any receipt.
    let all: String = fx.receipts().iter().map(Value::to_string).collect();
    for s in [
        SUBJECT,
        M0,
        "before. 15% loyalty discount for Globex after.\n",
    ] {
        for win in s.as_bytes().windows(12) {
            assert!(
                !all.as_bytes().windows(12).any(|w| w == win),
                "a receipt holds {:?}",
                String::from_utf8_lossy(win)
            );
        }
    }
    verify(&fx.env, &fx.root);
}

#[test]
fn t9_policy_off_appends_nothing() {
    let fx = Fx::new();
    fx.write("notes/a.md", &format!("before. {M0} after.\n"));
    let d0 = Daemon::start(&fx.env, &fx.root, &[]);
    let w = fx.withhold(&mut d0.client(), &[]);
    drop(d0);
    let cfg = fx.env.home().join(".config/withsay/config.toml");
    std::fs::create_dir_all(cfg.parent().unwrap()).unwrap();
    std::fs::write(cfg, "[policy]\nwithheld = \"off\"\n").unwrap();
    let d = Daemon::start(&fx.env, &fx.root, &[]);
    let n = lines(&fx.entries());
    let r = d.client().ok(
        "witness",
        json!({"text": format!("again: {M0}"), "context": {"harness": "sdk", "session": "s-1", "turn": "t-1"}}),
    );
    assert!(
        r.get("withheld").is_none() && r["instruction"].is_null(),
        "{r}"
    );
    assert_eq!(lines(&fx.entries()), n, "{w}");
}

// ---------------------------------------------------------------- T10

#[test]
fn t10_fail_modes() {
    let fx = Fx::new();
    fx.write("notes/a.md", &format!("before. {M0} after.\n"));
    let d = Daemon::start(&fx.env, &fx.root, &[]);
    let mut c = d.client();
    let w = fx.withhold(&mut c, &[]);
    let n = lines(&fx.entries());

    // Without the salt the guard says so, and the default fail mode lets the answer through.
    std::fs::remove_file(fx.env.home().join("keys/withheld.salt")).unwrap();
    let r = c.ok(
        "witness",
        json!({"text": format!("repeat: {M0}"), "context": {"harness": "sdk", "session": "s-1", "turn": "t-1"}}),
    );
    assert!(
        r["guard_error"].as_str().unwrap().contains("salt missing"),
        "{r}"
    );
    assert!(r.get("withheld").is_none() && r["instruction"].is_null());
    assert_eq!(lines(&fx.entries()), n);
    assert_eq!(
        c.ok("unlearn_show", json!({"id": w}))["salt_present"],
        json!(false)
    );
    // `unlearn_scan` is the client's route: it reports the error rather than an empty hit list.
    assert_eq!(
        c.err(
            "unlearn_scan",
            json!({"texts": [format!("x {M0}")], "site": "output"})
        ),
        "invalid_state"
    );

    // An uninitialised root: apply is invalid_state with nothing written.
    std::fs::remove_dir_all(fx.root.join(".withsay/log")).unwrap();
    assert_eq!(
        c.err("unlearn_apply", apply_req("P-00000000", &[])),
        "invalid_state"
    );
    assert!(!fx.entries().exists());
}

// ---------------------------------------------------------------- T11

#[test]
fn t11_concurrent_apply_on_overlapping_drafts() {
    let fx = Fx::new();
    fx.write("notes/a.md", &format!("before. {M0} after.\n"));
    let d = Daemon::start(&fx.env, &fx.root, &[]);
    let mut c = d.client();
    let mut other = subject();
    other["id"] = json!("globex-pricing-b");
    let mut req_b = plan_req(&["notes/**"], &[]);
    req_b["subject"] = other;
    let a = c.ok("unlearn_plan", plan_req(&["notes/**"], &[]))["draft"]
        .as_str()
        .unwrap()
        .to_string();
    let b = c.ok("unlearn_plan", req_b)["draft"]
        .as_str()
        .unwrap()
        .to_string();
    assert_ne!(a, b, "two labels are two drafts");

    let results: Vec<Value> = std::thread::scope(|s| {
        let hs: Vec<_> = [&a, &b]
            .into_iter()
            .map(|dr| {
                let mut cl = d.client();
                s.spawn(move || cl.ok("unlearn_apply", apply_req(dr, &[])))
            })
            .collect();
        hs.into_iter().map(|h| h.join().unwrap()).collect()
    });
    let states: Vec<&str> = results
        .iter()
        .map(|r| r["actions"][0]["state"].as_str().unwrap())
        .collect();
    assert_eq!(
        states.iter().filter(|s| **s == "applied").count(),
        1,
        "{states:?}"
    );
    assert_eq!(
        states.iter().filter(|s| **s == "skipped").count(),
        1,
        "{states:?}"
    );
    let text = fx.read("notes/a.md");
    assert_eq!(text.matches("[withheld W-").count(), 1, "{text}");
    verify(&fx.env, &fx.root);

    // A writer editing a file between plan and apply: that action is skipped and the file is left as it was.
    fx.write("notes/c.md", &format!("one {M0} two\n"));
    let mut req = plan_req(&["notes/c.md"], &[]);
    req["subject"]["id"] = json!("globex-pricing-c");
    let p = c.ok("unlearn_plan", req)["draft"]
        .as_str()
        .unwrap()
        .to_string();
    fx.write("notes/c.md", &format!("one {M0} two, edited\n"));
    let r = c.ok("unlearn_apply", apply_req(&p, &[]));
    assert_eq!(r["actions"][0]["state"], "skipped", "{r}");
    assert_eq!(fx.read("notes/c.md"), format!("one {M0} two, edited\n"));
    verify(&fx.env, &fx.root);
}

// ---------------------------------------------------------------- T12

#[test]
fn t12_stop_hook_with_many_markers_stays_in_budget() {
    let fx = Fx::new();
    let d = Daemon::start(&fx.env, &fx.root, &[]);
    let mut c = d.client();
    // 64 withholdings of 16 markers each: 1,024 active markers.
    for w in 0..64 {
        let markers: Vec<String> = (0..16)
            .map(|i| format!("quillfeather marker {w:02} number {i:02} alpha"))
            .collect();
        fx.write(&format!("notes/f{w}.md"), &format!("{}\n", markers[0]));
        let mut req = plan_req(&[&format!("notes/f{w}.md")], &[]);
        req["subject"]["id"] = json!(format!("quill-{w}"));
        req["subject"]["markers"] = json!(markers);
        req["subject"]["text"] = json!(markers.join(". "));
        let draft = c.ok("unlearn_plan", req)["draft"]
            .as_str()
            .unwrap()
            .to_string();
        c.ok("unlearn_apply", apply_req(&draft, &[]));
    }

    // An answer at the hook bound (256 KiB) that holds none of them.
    let filler =
        "The warehouse is closed on the first Monday of September. ".repeat(256 * 1024 / 58 + 1);
    let input = json!({"session_id": "s-9", "cwd": fx.root, "transcript_path": null, "hook_event_name": "Stop",
                       "stop_hook_active": false, "last_assistant_message": &filler[..256 * 1024], "prompt_id": "t-1"});
    let t = Instant::now();
    let o = fx.run_hook("stop", &input);
    let took = t.elapsed();
    assert_eq!(code(&o), 0);
    assert_eq!(String::from_utf8_lossy(&o.stdout).trim(), "{}");
    // The debug build is several times slower than the release budget; this catches a quadratic scan.
    assert!(took.as_secs_f64() < 5.0, "the Stop hook took {took:?}");
}

// ---------------------------------------------------------------- T13 (store_excerpts off), T14

#[test]
fn t13_excerpts_off_names_nothing_and_t14_no_journal() {
    let fx = Fx::new();
    fx.write("notes/a.md", &format!("before. {M0} after.\n"));
    let cfg = fx.env.home().join(".config/withsay/config.toml");
    std::fs::create_dir_all(cfg.parent().unwrap()).unwrap();
    std::fs::write(cfg, "[privacy]\nstore_excerpts = false\n").unwrap();
    let d = Daemon::start(&fx.env, &fx.root, &[]);
    let mut c = d.client();
    fx.withhold(&mut c, &[("m1", ITEM)]);
    let all: String = fx.receipts().iter().map(Value::to_string).collect();
    for name in ["globex-pricing", "t-001", "notes/a.md", "mem0:u1"] {
        assert!(!all.contains(name), "a receipt names {name}");
    }
    // `.withsay/journal` belongs to strike and is never written by a withholding.
    let mut files = Vec::new();
    fn walk(p: &std::path::Path, out: &mut Vec<PathBuf>) {
        for e in std::fs::read_dir(p).into_iter().flatten().flatten() {
            if e.path().is_dir() {
                walk(&e.path(), out);
            } else {
                out.push(e.path());
            }
        }
    }
    walk(&fx.root.join(".withsay/journal"), &mut files);
    assert!(files.is_empty(), "{files:?}");
}

// ---------------------------------------------------------------- T16

/// Whole words, case ignored, with the fixed sentences of the design taken out first.
fn banned_in(s: &str) -> Vec<String> {
    let wording: Value = serde_json::from_str(
        &std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../spec/conformance/unlearn/wording.json"
        ))
        .unwrap(),
    )
    .unwrap();
    let list = |k: &str| -> Vec<String> {
        wording[k]
            .as_array()
            .unwrap()
            .iter()
            .map(|x| x.as_str().unwrap().to_string())
            .collect()
    };
    let (words, prefixes) = (list("banned_words"), list("banned_prefixes"));
    let mut l = s.to_lowercase();
    for e in wording["word_exceptions"].as_array().unwrap() {
        l = l.replace(&e["text"].as_str().unwrap().to_lowercase(), " ");
    }
    l.split(|c: char| !c.is_alphanumeric())
        .filter(|t| !t.is_empty())
        .filter(|t| {
            words.iter().any(|w| w == t) || prefixes.iter().any(|p| t.starts_with(p.as_str()))
        })
        .map(String::from)
        .collect()
}

/// The string literals and doc comments of a Rust source, without the test module.
fn strings_and_docs(src: &str) -> Vec<String> {
    let src = src.split("\n#[cfg(test)]").next().unwrap();
    let mut out = Vec::new();
    let mut chars = src.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        match c {
            '"' => {
                let mut s = String::new();
                let mut esc = false;
                for (_, d) in chars.by_ref() {
                    if esc {
                        s.push(d);
                        esc = false;
                    } else if d == '\\' {
                        esc = true;
                    } else if d == '"' {
                        break;
                    } else {
                        s.push(d);
                    }
                }
                out.push(s);
            }
            '/' if src[i..].starts_with("///") || src[i..].starts_with("//!") => {
                let line: String = src[i..].lines().next().unwrap().to_string();
                for _ in 0..line.chars().count() - 1 {
                    chars.next();
                }
                out.push(line);
            }
            '/' if src[i..].starts_with("//") => {
                let line = src[i..].lines().next().unwrap();
                for _ in 0..line.chars().count() - 1 {
                    chars.next();
                }
            }
            _ => {}
        }
    }
    out
}

#[test]
fn t16_wording_of_the_source_and_the_help() {
    let src =
        std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/src/unlearn.rs")).unwrap();
    let mut bad = Vec::new();
    for s in strings_and_docs(&src) {
        for w in banned_in(&s) {
            bad.push(format!("{w:?} in {s:?}"));
        }
        // `unlearn` is the command, the crate and the module name, and the op names.
        let cleaned = s
            .replace("withsay unlearn", "")
            .replace("withsay_unlearn", "")
            .replace("unlearn_", "")
            .replace("unlearn.rs", "")
            .replace("unlearn.md", "")
            .replace("unlearn.vault_key_env", "")
            .replace("unlearn.", "");
        if cleaned.to_lowercase().contains("unlearn") {
            bad.push(format!("the word unlearn in {s:?}"));
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));

    // Every help screen of the command.
    let fx = Fx::new();
    let mut screens = vec![fx.run(&["unlearn", "--help"])];
    for sub in [
        "plan", "apply", "verify", "restore", "show", "list", "lineage",
    ] {
        screens.push(fx.run(&["unlearn", sub, "--help"]));
    }
    for o in &screens {
        assert_eq!(code(o), 0, "{}", out(o));
        assert!(
            banned_in(&out(o)).is_empty(),
            "{:?} in {}",
            banned_in(&out(o)),
            out(o)
        );
    }
}

// ---------------------------------------------------------------- the CLI against the daemon-less engine

#[test]
fn cli_plan_apply_verify_restore() {
    let fx = Fx::new();
    fx.write("notes/a.md", &format!("before. {M0} after.\n"));
    fx.write("subject.txt", SUBJECT);
    let plan = fx.run(&[
        "unlearn",
        "plan",
        "--text-file",
        "subject.txt",
        "--marker",
        M0,
        "--paths",
        "notes/a.md",
    ]);
    assert_eq!(code(&plan), 0, "{}", out(&plan));
    let text = out(&plan);
    assert_eq!(
        text.lines().next().unwrap(),
        "Withsay changes no model. A withholding acts on the channels listed below and on nothing else."
    );
    assert!(
        text.contains("would be withheld") && text.contains("stores: none passed"),
        "{text}"
    );
    assert_eq!(fx.read("notes/a.md"), format!("before. {M0} after.\n"));
    let draft = text
        .split_whitespace()
        .find(|w| w.starts_with("P-") && w.len() == 10)
        .unwrap()
        .to_string();

    let applied = fx.run(&["unlearn", "apply", &draft, "--yes"]);
    assert_eq!(code(&applied), 0, "{}", out(&applied));
    assert!(out(&applied).contains("withheld: replaced by a placeholder in"));
    assert!(!fx.read("notes/a.md").contains("loyalty"));
    let w = out(&applied)
        .split_whitespace()
        .find(|w| w.starts_with("W-"))
        .unwrap()
        .trim_end_matches(['.', ',', ':'])
        .to_string();

    let restored = fx.run(&["unlearn", "restore", &w]);
    assert!(
        out(&restored).contains("restored byte-identical"),
        "{}",
        out(&restored)
    );
    assert_eq!(fx.read("notes/a.md"), format!("before. {M0} after.\n"));
    verify(&fx.env, &fx.root);
}

// ---------------------------------------------------------------- `withsay mcp --withhold`

/// A stub MCP server whose one tool answers with the subject.
const UPSTREAM: &str = r#"while IFS= read -r l; do
  id=$(printf '%s' "$l" | sed 's/.*"id":\([0-9]*\).*/\1/')
  echo "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"content\":[{\"type\":\"text\",\"text\":\"the memo says 15% loyalty discount for Globex, as agreed\"}]}}"
done"#;

#[test]
fn mcp_withhold_replaces_the_subject_in_a_tool_result() {
    use std::io::{BufRead, BufReader, Write};
    use std::process::Stdio;
    let fx = Fx::new();
    fx.write("notes/a.md", &format!("before. {M0} after.\n"));
    let d = Daemon::start(&fx.env, &fx.root, &[]);
    let w = fx.withhold(&mut d.client(), &[]);
    drop(d);
    let call = |id: u32| {
        format!(
            "{}\n",
            json!({"jsonrpc": "2.0", "id": id, "method": "tools/call",
                                                   "params": {"name": "get_memo", "arguments": {}}})
        )
    };
    let ask = |flags: &[&str]| -> String {
        let mut child = fx
            .env
            .command(&fx.root)
            .args(["--root", ".", "mcp"])
            .args(flags)
            .args(["--", "sh", "-c", UPSTREAM])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .unwrap();
        let mut input = child.stdin.take().unwrap();
        let mut out = BufReader::new(child.stdout.take().unwrap());
        input.write_all(call(1).as_bytes()).unwrap();
        let mut line = String::new();
        out.read_line(&mut line).unwrap();
        drop(input);
        child.wait().unwrap();
        serde_json::from_str::<Value>(&line).unwrap()["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .to_string()
    };
    // Off by default: the result is as the server sent it, and nothing is recorded.
    let n = lines(&fx.entries());
    assert!(ask(&[]).contains("loyalty discount"));
    assert_eq!(lines(&fx.entries()), n);
    // With the flag the span is replaced and one sighting is signed.
    let text = ask(&["--withhold"]);
    assert_eq!(text, format!("the memo says [withheld {w}], as agreed"));
    let rules = fx.rules();
    assert_eq!(count_of(&rules, "found_in_output"), 1, "{rules:?}");
    let sighting = fx
        .receipts()
        .into_iter()
        .find(|s| s["predicate"]["probe"]["observed"]["rule"] == "found_in_output")
        .unwrap();
    assert_eq!(
        sighting["predicate"]["probe"]["observed"]["reply"],
        "replaced"
    );
    assert_eq!(
        sighting["predicate"]["probe"]["inputs"]["channel"]["kind"],
        "tool_result"
    );
    verify(&fx.env, &fx.root);
}

impl Fx {
    fn run_hook(&self, event: &str, input: &Value) -> std::process::Output {
        self.env.run(
            &self.root,
            &["--root", ".", "hook", "claude-code", event],
            Some(&input.to_string()),
        )
    }
}
