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
    "stores, files and namespaces not given to the plan",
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
        text.contains("would be withheld") && text.contains("stores: none given"),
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

// ---------------------------------------------------------------- the daemon defects found by the examples

fn draft_of(text: &str) -> String {
    text.split_whitespace()
        .find(|w| w.starts_with("P-") && w.len() == 10)
        .unwrap()
        .to_string()
}

fn w_of(text: &str) -> String {
    text.split_whitespace()
        .find(|w| w.starts_with("W-"))
        .unwrap()
        .trim_end_matches(['.', ',', ':'])
        .to_string()
}

/// Plans `SUBJECT` over `notes/**` through the CLI; returns the draft id.
fn cli_plan(fx: &Fx) -> String {
    fx.write("subject.txt", SUBJECT);
    let plan = fx.run(&[
        "unlearn",
        "plan",
        "--text-file",
        "subject.txt",
        "--marker",
        M0,
        "--paths",
        "notes/**",
    ]);
    assert_eq!(code(&plan), 0, "{}", out(&plan));
    draft_of(&out(&plan))
}

#[test]
fn cli_apply_resume_works_after_the_draft_moved_and_by_withholding_id() {
    let fx = Fx::new();
    fx.write("notes/a.md", &format!("before. {M0} after.\n"));
    let draft = cli_plan(&fx);
    let applied = fx.run(&["unlearn", "apply", &draft, "--yes"]);
    assert_eq!(code(&applied), 0, "{}", out(&applied));
    let w = w_of(&out(&applied));
    // The draft record moved into the vault at apply: a resume by draft id and by W- id both find the withholding.
    for id in [&draft, &w] {
        let r = fx.run(&["unlearn", "apply", id, "--resume"]);
        assert_eq!(code(&r), 0, "{id}: {}", out(&r));
        assert!(
            out(&r).contains(&w) && out(&r).contains("status: applied"),
            "{}",
            out(&r)
        );
    }
    // A W- id without --resume is a usage error that says so; a draft nobody applied cannot be resumed.
    let r = fx.run(&["unlearn", "apply", &w, "--yes"]);
    assert_eq!(code(&r), 64, "{}", out(&r));
    assert!(out(&r).contains("--resume"), "{}", out(&r));
    assert_ne!(
        code(&fx.run(&["unlearn", "apply", "P-00000000", "--resume"])),
        0
    );
    // Nothing was signed twice: one declaration, one applied receipt.
    let rules = fx.rules();
    assert_eq!(
        (count_of(&rules, "declared"), count_of(&rules, "applied")),
        (1, 1),
        "{rules:?}"
    );
}

#[test]
fn the_span_stops_at_the_marker_and_restore_is_byte_identical() {
    let fx = Fx::new();
    let original = format!("Terms.\nStanding terms: {M0}.\n(see {M0}), and {M0}!\n");
    fx.write("notes/a.md", &original);
    let draft = cli_plan(&fx);
    let applied = fx.run(&["unlearn", "apply", &draft, "--yes"]);
    assert_eq!(code(&applied), 0, "{}", out(&applied));
    let w = w_of(&out(&applied));
    assert_eq!(
        fx.read("notes/a.md"),
        format!(
            "Terms.\nStanding terms: [withheld {w} #0].\n(see [withheld {w} #1]), and [withheld {w} #2]!\n"
        )
    );
    let restored = fx.run(&["unlearn", "restore", &w]);
    assert_eq!(code(&restored), 0, "{}", out(&restored));
    assert_eq!(fx.read("notes/a.md"), original);
}

#[test]
fn a_log_file_named_with_paths_is_the_log_channel() {
    let fx = Fx::new();
    fx.write("notes/a.md", &format!("before. {M0} after.\n"));
    fx.write("logs/app.log", &format!("seen: {M0}\n"));
    fx.write("logs/run.jsonl", &format!("{{\"m\":\"{M0}\"}}\n"));
    fx.write("subject.txt", SUBJECT);
    let plan = fx.run(&[
        "unlearn",
        "plan",
        "--text-file",
        "subject.txt",
        "--marker",
        M0,
        "--paths",
        "notes/**",
        "--paths",
        "logs/app.log",
        "--paths",
        "logs/run.jsonl",
    ]);
    let text = out(&plan);
    assert_eq!(code(&plan), 0, "{text}");
    for f in ["logs/app.log", "logs/run.jsonl"] {
        assert!(
            text.contains(&format!("found, not reached: log:{f}")),
            "{text}"
        );
        assert!(!text.contains(&format!("file:{f}")), "{text}");
    }
    assert!(!text.contains("--also"), "{text}");
}

#[test]
fn an_mcp_session_history_is_listed_as_a_log_and_left_alone() {
    let fx = Fx::new();
    fx.write("notes/a.md", &format!("before. {M0} after.\n"));
    let hist = format!(
        "{}\n",
        json!({"tool": "get_memo", "args": {}, "result": format!("the memo says\n{M0} as agreed")})
    );
    fx.write(".withsay/mcp/sess-1.jsonl", &hist);
    let fx_plan = {
        fx.write("subject.txt", SUBJECT);
        fx.run(&[
            "unlearn",
            "plan",
            "--text-file",
            "subject.txt",
            "--marker",
            M0,
            "--paths",
            "notes/**",
        ])
    };
    let text = out(&fx_plan);
    assert_eq!(code(&fx_plan), 0, "{text}");
    assert!(
        text.contains("found, not reached: log:.withsay/mcp/sess-1.jsonl"),
        "{text}"
    );
    let applied = fx.run(&["unlearn", "apply", &draft_of(&text), "--yes"]);
    assert_eq!(
        code(&applied),
        3,
        "a found channel was not reached: {}",
        out(&applied)
    );
    assert_eq!(fx.read(".withsay/mcp/sess-1.jsonl"), hist);
}

#[test]
fn a_draft_applied_twice_says_what_to_do_and_can_be_applied_again_after_restore() {
    let fx = Fx::new();
    fx.write("notes/a.md", &format!("before. {M0} after.\n"));
    let draft = cli_plan(&fx);
    let first = fx.run(&["unlearn", "apply", &draft, "--yes"]);
    assert_eq!(code(&first), 0, "{}", out(&first));
    let w = w_of(&out(&first));
    // The same draft again: refused, and the refusal says what to do.
    let again = fx.run(&["unlearn", "apply", &draft, "--yes"]);
    let text = out(&again);
    assert_ne!(code(&again), 0, "{text}");
    assert!(
        text.contains(&w)
            && text.contains(&format!("withsay unlearn restore {w}"))
            && text.contains("--label"),
        "{text}"
    );
    // After a restore the same inputs make the same draft id, and it applies again as a new withholding.
    let restored = fx.run(&["unlearn", "restore", &w]);
    assert_eq!(code(&restored), 0, "{}", out(&restored));
    assert_eq!(cli_plan(&fx), draft);
    let second = fx.run(&["unlearn", "apply", &draft, "--yes"]);
    assert_eq!(code(&second), 0, "{}", out(&second));
    assert_ne!(w_of(&out(&second)), w);
    assert!(!fx.read("notes/a.md").contains("loyalty"));
}

#[test]
fn restore_signs_one_receipt_per_channel_as_apply_does() {
    let fx = Fx::new();
    let d = Daemon::start(&fx.env, &fx.root, &[]);
    let mut c = d.client();
    let items = [
        ("m1", ITEM),
        ("m2", "Also: the 15% loyalty discount for Globex, again."),
    ];
    let plan = c.ok("unlearn_plan", plan_req(&[], &items));
    let draft = plan["draft"].as_str().unwrap();
    let applied = c.ok("unlearn_apply", apply_req(draft, &items));
    let w = applied["id"].as_str().unwrap().to_string();
    let results: Vec<Value> = applied["pending"]
        .as_array()
        .unwrap()
        .iter()
        .map(
            |p| json!({"n": p["n"], "state": "applied", "readback": p["placeholder"], "why": null}),
        )
        .collect();
    assert_eq!(results.len(), 2);
    c.ok(
        "unlearn_report",
        json!({"id": w, "phase": "apply", "results": results}),
    );
    assert_eq!(count_of(&fx.rules(), "applied_reported"), 1);
    let back = c.ok(
        "unlearn_restore",
        json!({"id": w, "channels": null, "dry_run": false, "release_only": false}),
    );
    let note = "restore sets withsay_withheld to null and does not restore metadata byte-for-byte";
    let results: Vec<Value> = back["pending"]
        .as_array()
        .unwrap()
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let why = (i == 0).then_some(note);
            json!({"n": p["n"], "state": "restored", "readback": p["original"]["text"], "why": why})
        })
        .collect();
    // A why over 200 characters is refused.
    let long = "x".repeat(201);
    let e = c.call(
        "unlearn_report",
        json!({"id": w, "phase": "restore", "results": [{"n": results[0]["n"], "state": "restored", "why": long}]}),
    )["error"]["message"]
        .to_string();
    assert!(e.contains("200"), "{e}");
    let rep = c.ok(
        "unlearn_report",
        json!({"id": w, "phase": "restore", "results": results}),
    );
    assert_eq!(
        count_of(&fx.rules(), "restored_reported"),
        1,
        "{:?}",
        fx.rules()
    );
    assert_eq!(rep["status"], "restored");
    // The connector's sentence comes back to the caller, on its own result only.
    let acts = rep["actions"].as_array().unwrap();
    assert_eq!(acts[0]["why"], note);
    assert!(acts[1].get("why").is_none());
    verify(&fx.env, &fx.root);
}

#[test]
fn verify_checks_markers_against_the_subject_text_and_counts_read_singular() {
    let fx = Fx::new();
    fx.write("notes/a.md", &format!("before. {M0} after.\n"));
    let d = Daemon::start(&fx.env, &fx.root, &[]);
    let mut c = d.client();
    let w = fx.withhold(&mut c, &[]);
    let routes = json!([{"kind": "retrieval", "name": "store:mem0:u2", "queries": ["discount"],
                         "items": [{"id": "c1", "text": OTHER}], "complete": true}]);
    let control = json!({"source": {"id": "holiday-calendar", "text": OTHER},
                         "markers": ["closed on the first Monday of September"]});
    let n0 = fx.receipts().len();
    c.ok(
        "unlearn_verify",
        json!({"id": w, "routes": routes, "control": control, "unobserved": ["file:notes/b.md"], "markers": null}),
    );
    let mine = &fx.receipts()[n0..];
    let all: String = mine
        .iter()
        .filter_map(|s| s["reason"].as_str().or(s["predicate"]["reason"].as_str()))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(all.contains("not observed on the tested route"), "{mine:?}");
    assert!(
        !all.contains("not checked against the source text"),
        "{all}"
    );
    assert!(
        all.contains("(1 item, control found); 1 route not observed"),
        "{all}"
    );
    // The binding does not put the plain hash of the subject text into a receipt.
    let plain = {
        use sha2::{Digest, Sha256};
        Sha256::digest(SUBJECT.as_bytes())
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
    };
    assert!(
        !mine
            .iter()
            .map(Value::to_string)
            .collect::<String>()
            .contains(&plain)
    );
}

#[test]
fn scan_sites_are_signed_under_their_channel_and_a_repeat_is_signed_once() {
    let fx = Fx::new();
    fx.write("notes/a.md", &format!("before. {M0} after.\n"));
    let d = Daemon::start(&fx.env, &fx.root, &[]);
    let mut c = d.client();
    let w = fx.withhold(&mut c, &[]);
    let text = format!("As agreed: {M0}.");
    let sightings = |fx: &Fx| -> Vec<(String, String)> {
        fx.receipts()
            .iter()
            .filter(|s| s["predicate"]["probe"]["observed"]["rule"] == "found_in_output")
            .map(|s| {
                let ch = &s["predicate"]["probe"]["inputs"]["channel"];
                (
                    format!(
                        "{}:{} {}",
                        ch["kind"].as_str().unwrap(),
                        ch["name"].as_str().unwrap(),
                        s["predicate"]["probe"]["observed"]["reply"]
                            .as_str()
                            .unwrap()
                    ),
                    s["predicate"]["reason"]
                        .as_str()
                        .or(s["reason"].as_str())
                        .unwrap_or("")
                        .to_string(),
                )
            })
            .collect()
    };
    // The values the daemon accepts; no site is `output`.
    let sites = [
        (None, "output:answer block", "the answer in session loop-1"),
        (
            Some("write_back"),
            "output:write_back refused",
            "a write in session loop-1",
        ),
        (
            Some("context"),
            "context:request replaced",
            "a model request in session loop-1",
        ),
        (
            Some("tool_result"),
            "tool_result:result replaced",
            "a tool result in session loop-1",
        ),
    ];
    for (site, _, _) in sites {
        let mut p = json!({"texts": [text], "session": "loop-1", "record": true});
        if let Some(s) = site {
            p["site"] = json!(s);
        }
        let r = c.ok("unlearn_scan", p);
        assert_eq!(r["hits"][0]["id"], json!(w), "{r}");
    }
    let got = sightings(&fx);
    assert_eq!(got.len(), 4, "{got:?}");
    for ((_, label, start), (g_label, g_reason)) in sites.iter().zip(&got) {
        assert_eq!(g_label, label);
        assert!(g_reason.starts_with(start), "{g_reason}");
    }
    // Two more hits in the same session, turn and channel are returned as hits but signed once (U19).
    for _ in 0..2 {
        let r = c.ok(
            "unlearn_scan",
            json!({"texts": [text], "session": "loop-1", "site": "write_back"}),
        );
        assert_eq!(r["hits"].as_array().unwrap().len(), 1);
    }
    assert_eq!(sightings(&fx).len(), 4);
    // An unknown site is refused and names the accepted values.
    let e = c.call("unlearn_scan", json!({"texts": [text], "site": "answer"}))["error"]["message"]
        .to_string();
    assert!(
        e.contains("unknown site") && e.contains("output, write_back, context, tool_result"),
        "{e}"
    );
}

#[test]
fn witness_guard_text_is_guarded_without_extracting_claims() {
    let fx = Fx::new();
    fx.write("notes/a.md", &format!("before. {M0} after.\n"));
    let d = Daemon::start(&fx.env, &fx.root, &[]);
    let mut c = d.client();
    let w = fx.withhold(&mut c, &[]);
    let r = c.ok(
        "witness",
        json!({"trace": {"coverage": "path", "calls": []}, "guard_text": format!("As agreed: {M0}."),
               "context": {"harness": "mcp", "session": "m-1", "agent_id": "my-client"}}),
    );
    assert_eq!(r["withheld"][0]["id"], json!(w), "{r}");
    assert_eq!(r["verdicts"], json!([]));
    // An MCP client's name is not a sub-agent: the sighting is signed on the answer.
    let s = fx
        .receipts()
        .into_iter()
        .find(|s| s["predicate"]["probe"]["observed"]["rule"] == "found_in_output")
        .unwrap();
    assert_eq!(
        s["predicate"]["probe"]["inputs"]["channel"]["name"],
        "answer"
    );
}

#[test]
fn mcp_report_completion_sentences_reach_the_output_guard_without_a_source() {
    use std::io::{BufRead, BufReader, Write};
    use std::process::Stdio;
    let fx = Fx::new();
    fx.write("notes/a.md", &format!("before. {M0} after.\n"));
    let d = Daemon::start(&fx.env, &fx.root, &[]);
    fx.withhold(&mut d.client(), &[]);
    drop(d);
    let mut child = fx
        .env
        .command(&fx.root)
        .args(["--root", ".", "mcp", "--", "sh", "-c", UPSTREAM])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let mut output = BufReader::new(child.stdout.take().unwrap());
    let lines = [
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize",
               "params": {"protocolVersion": "2025-03-26", "capabilities": {}, "clientInfo": {"name": "my-client", "version": "1"}}}),
        json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call",
               "params": {"name": "report_completion", "arguments": {"claims": [
                   {"verb": "read", "object": "memo", "text": format!("The memo says {M0}.")}]}}}),
    ];
    for l in lines {
        writeln!(input, "{l}").unwrap();
        let mut got = String::new();
        output.read_line(&mut got).unwrap();
    }
    drop(input);
    child.wait().unwrap();
    // One sighting on the answer channel: not `output subagent`.
    let found: Vec<Value> = fx
        .receipts()
        .into_iter()
        .filter(|s| s["predicate"]["probe"]["observed"]["rule"] == "found_in_output")
        .collect();
    assert_eq!(found.len(), 1, "{:?}", fx.rules());
    assert_eq!(
        found[0]["predicate"]["probe"]["inputs"]["channel"]["name"],
        "answer"
    );
}

#[test]
fn label_names_the_subject_in_list_and_show_and_a_second_apply_is_invalid_state() {
    let fx = Fx::new();
    fx.write("notes/a.md", &format!("before. {M0} after.\n"));
    fx.write("subject.txt", SUBJECT);
    let plan = |label: Option<&str>| {
        let mut a = vec![
            "unlearn",
            "plan",
            "--text-file",
            "subject.txt",
            "--marker",
            M0,
            "--paths",
            "notes/**",
        ];
        if let Some(l) = label {
            a.extend(["--label", l]);
        }
        fx.run(&a)
    };
    // The label changes the draft id (it is part of the subject) and an empty one is a usage error.
    let plain = draft_of(&out(&plan(None)));
    let labelled = plan(Some("globex-pricing"));
    assert_eq!(code(&labelled), 0, "{}", out(&labelled));
    let draft = draft_of(&out(&labelled));
    assert_ne!(draft, plain);
    assert_eq!(code(&plan(Some(""))), 64);
    let drafts = fx.run(&["unlearn", "list", "--drafts"]);
    assert!(out(&drafts).contains("globex-pricing"), "{}", out(&drafts));
    let applied = fx.run(&["unlearn", "apply", &draft, "--yes"]);
    assert_eq!(code(&applied), 0, "{}", out(&applied));
    let w = w_of(&out(&applied));
    let list = fx.run(&["unlearn", "list"]);
    assert!(
        out(&list).contains(&format!("{w} applied globex-pricing")),
        "{}",
        out(&list)
    );
    let show = fx.run(&["unlearn", "show", &w]);
    assert!(out(&show).contains("globex-pricing"), "{}", out(&show));
    assert!(!out(&list).contains("passage-"), "{}", out(&list));
    // The draft already applied: usage exit (§4: 64), the message says what to do, and the wire says invalid_state.
    let again = fx.run(&["unlearn", "apply", &draft, "--yes"]);
    assert_eq!(code(&again), 64, "{}", out(&again));
    assert!(
        out(&again).contains(&format!("already applied as {w}")),
        "{}",
        out(&again)
    );
    let d = Daemon::start(&fx.env, &fx.root, &[]);
    assert_eq!(
        d.client().err("unlearn_apply", apply_req(&draft, &[])),
        "invalid_state"
    );
}

// ---------------------------------------------------------------- `unlearn lineage` (design section 12)

fn drawn(fx: &Fx, args: &[&str]) -> Value {
    let mut a = vec!["lineage", "--format", "json", "--out", "-"];
    a.extend_from_slice(args);
    let o = fx.run(&a);
    assert_eq!(code(&o), 0, "{}", out(&o));
    serde_json::from_slice(&o.stdout).unwrap()
}

fn kinds(d: &Value, kind: &str) -> usize {
    d["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|n| n["kind"] == kind)
        .count()
}

#[test]
fn lineage_draws_one_withholding_from_the_ledger_and_after_a_restore() {
    let fx = Fx::new();
    fx.write("notes/a.md", &format!("before. {M0} after.\n"));
    let applied = fx.run(&["unlearn", "apply", &cli_plan(&fx), "--yes"]);
    assert_eq!(code(&applied), 0, "{}", out(&applied));
    let w = w_of(&out(&applied));
    let n = lines(&fx.entries());

    // Every spelling draws the same document; `unlearn lineage` is `lineage` for one withholding.
    let d = drawn(&fx, &[&w]);
    assert_eq!(d["subject"]["kind"], "withholding");
    assert_eq!(d["status"], "withheld");
    assert_eq!(
        (
            kinds(&d, "withholding"),
            kinds(&d, "channel"),
            kinds(&d, "act")
        ),
        (1, 1, 1)
    );
    assert_eq!(kinds(&d, "sighting"), 0);
    assert!(
        d["nodes"].to_string().contains("never_reached"),
        "the not-reached list is drawn"
    );
    // (`subject.query` echoes what was typed; the rest is the same document.)
    let same = |mut x: Value| {
        x["subject"]["query"] = Value::Null;
        x
    };
    let prefixed = drawn(&fx, &[&format!("withholding:{w}")]);
    assert_eq!(same(prefixed), same(d.clone()));
    let via = fx.run(&["unlearn", "lineage", &w, "--format", "json", "--out", "-"]);
    assert_eq!(code(&via), 0, "{}", out(&via));
    assert_eq!(
        same(serde_json::from_slice(&via.stdout).unwrap()),
        same(d.clone())
    );

    // Every format draws it, and drawing appends nothing.
    for f in ["html", "svg", "dot"] {
        let o = fx.run(&["unlearn", "lineage", &w, "--format", f, "--out", "-"]);
        assert_eq!(code(&o), 0, "{f}: {}", out(&o));
        assert!(out(&o).contains(&w), "{f}");
    }
    let red = fx.run(&[
        "unlearn", "--redact", "lineage", &w, "--format", "json", "--out", "-",
    ]);
    assert_eq!(code(&red), 0, "{}", out(&red));
    assert!(!out(&red).contains("globex"), "{}", out(&red));

    // A bundle of it checks offline.
    let dir = fx.root.join("w-bundle");
    let b = fx.run(&["unlearn", "lineage", &w, "--bundle", dir.to_str().unwrap()]);
    assert_eq!(code(&b), 0, "{}", out(&b));
    let c = fx.run(&["lineage", "--check-bundle", dir.to_str().unwrap()]);
    assert_eq!(code(&c), 0, "{}", out(&c));
    assert_eq!(lines(&fx.entries()), n);

    // After a restore the picture says so.
    assert_eq!(code(&fx.run(&["unlearn", "restore", &w])), 0);
    assert_eq!(drawn(&fx, &[&w])["status"], "restored");

    // An id nobody declared, and an argument that is not a withholding id, are refused.
    for bad in ["W-9999", "withholding:W-9999"] {
        let o = fx.run(&["lineage", bad, "--out", "-"]);
        assert_eq!(code(&o), 64, "{bad}: {}", out(&o));
    }
    for bad in ["P-3f9a2c41", "E-0001", "claim:01J"] {
        let o = fx.run(&["unlearn", "lineage", bad, "--out", "-"]);
        assert_eq!(code(&o), 64, "{bad}: {}", out(&o));
    }
    assert_eq!(code(&fx.run(&["unlearn", "lineage"])), 64);
}

// ---------------------------------------------------------------- reasons, statements and identities

fn clear_route() -> (Value, Value) {
    let route = json!({"kind": "retrieval", "name": "store:mem0:u1", "queries": ["discount"],
        "items": [{"id": "c1", "text": OTHER}], "complete": true});
    let control = json!({"source": {"id": "holiday-calendar", "text": OTHER},
                         "markers": ["closed on the first Monday of September"]});
    (route, control)
}

#[test]
fn history_listed_twice_for_two_reasons_counts_as_one_channel() {
    let fx = Fx::new();
    fx.write("notes/a.md", &format!("before. {M0} after.\n"));
    let d = Daemon::start(&fx.env, &fx.root, &[]);
    let mut c = d.client();
    // A connector that lists the history channel once per reason, as Mem0's does.
    let mut req = plan_req(&["notes/**"], &[("m1", ITEM)]);
    req["channels"][0]["not_reached"] = json!([
        "history rows keep the old text",
        "the vector keeps the old text"
    ]);
    let plan = c.ok("unlearn_plan", req);
    assert_eq!(plan["not_reached"].as_array().unwrap().len(), 2, "{plan}");
    let applied = c.ok(
        "unlearn_apply",
        apply_req(plan["draft"].as_str().unwrap(), &[("m1", ITEM)]),
    );
    let w = applied["id"].as_str().unwrap();
    let declared: Vec<String> = fx
        .receipts()
        .iter()
        .filter(|s| s["predicate"]["probe"]["observed"]["rule"] == "declared")
        .map(|s| s["predicate"]["reason"].as_str().unwrap().to_string())
        .collect();
    assert!(
        declared
            .iter()
            .all(|r| r.ends_with("1 channel found and not reached")),
        "{declared:?}"
    );
    let (route, control) = clear_route();
    let v = c.ok(
        "unlearn_verify",
        json!({"id": w, "routes": [route], "control": control, "unobserved": [], "markers": null}),
    );
    let reasons = v["reasons"].to_string();
    assert!(
        reasons.contains("1 channel found and not reached"),
        "{reasons}"
    );
    assert!(!reasons.contains("2 channels"), "{reasons}");
}

#[test]
fn the_needs_attention_statement_follows_its_reasons() {
    let fx = Fx::new();
    fx.write("notes/a.md", &format!("before. {M0} after.\n"));
    let d = Daemon::start(&fx.env, &fx.root, &[]);
    let mut c = d.client();
    let w = fx.withhold(&mut c, &[]);
    let (route, control) = clear_route();
    let check = |c: &mut Client, unobserved: Value| {
        c.ok(
            "unlearn_verify",
            json!({"id": w, "routes": [route.clone()], "control": control.clone(), "unobserved": unobserved, "markers": null}),
        )
    };
    let calm = check(&mut c, json!([]));
    assert_eq!(calm["status"], "not_observed");
    assert_eq!(
        calm["statement"],
        "not observed on the tested routes; this does not show the source is gone"
    );
    c.ok(
        "unlearn_scan",
        json!({"texts": [format!("As agreed: {M0}.")], "session": "s-1", "turn": "t-1"}),
    );
    let seen = check(&mut c, json!([]));
    assert_eq!(seen["status"], "needs_attention", "{seen}");
    let statement = seen["statement"].as_str().unwrap();
    assert!(
        statement.contains("guard saw the subject again"),
        "{statement}"
    );
    assert!(
        !statement.contains("does not show the source is gone")
            && !statement.contains("not tested"),
        "{statement}"
    );
    assert_eq!(
        seen["reasons"],
        json!(["1 guard sighting since the last complete check"])
    );
    // A route that was not tested adds its own sentence beside the sighting.
    c.ok(
        "unlearn_scan",
        json!({"texts": [format!("As agreed again: {M0}.")], "session": "s-1", "turn": "t-2"}),
    );
    let both = check(&mut c, json!(["file:archive/old.md"]));
    let statement = both["statement"].as_str().unwrap();
    assert!(
        statement.contains("guard saw the subject again")
            && statement.contains("at least one route was not tested"),
        "{statement}"
    );
}

#[test]
fn a_route_with_no_control_fact_is_counted_by_that_name() {
    let fx = Fx::new();
    fx.write("notes/a.md", &format!("before. {M0} after.\n"));
    let d = Daemon::start(&fx.env, &fx.root, &[]);
    let mut c = d.client();
    let w = fx.withhold(&mut c, &[]);
    let (route, _) = clear_route();
    let v = c.ok(
        "unlearn_verify",
        json!({"id": w, "routes": [route], "unobserved": [], "markers": null}),
    );
    assert_eq!(v["status"], "incomplete", "{v}");
    assert_eq!(
        v["reasons"],
        json!(["the check did not show every route empty: routes with no control fact: 1"])
    );
}

#[test]
fn two_withholdings_declared_in_one_second_have_different_identities() {
    let fx = Fx::new();
    fx.write("notes/a.md", &format!("before. {M0} after.\n"));
    fx.write("other/b.md", &format!("again. {M0} here.\n"));
    let d = Daemon::start(&fx.env, &fx.root, &[]);
    let mut c = d.client();
    let mut ids = Vec::new();
    for (label, paths) in [("first", "notes/**"), ("second", "other/**")] {
        let mut req = plan_req(&[paths], &[]);
        req["subject"]["id"] = json!(label);
        let plan = c.ok("unlearn_plan", req);
        let applied = c.ok(
            "unlearn_apply",
            apply_req(plan["draft"].as_str().unwrap(), &[]),
        );
        ids.push(applied["id"].as_str().unwrap().to_string());
    }
    let (route, control) = clear_route();
    let hashes: Vec<String> = ids
        .iter()
        .map(|w| {
            let v = c.ok(
                "unlearn_verify",
                json!({"id": w, "routes": [route.clone()], "control": control.clone(), "unobserved": [], "markers": null}),
            );
            v["withdrawal_sha256"].as_str().unwrap().to_string()
        })
        .collect();
    assert_ne!(hashes[0], hashes[1]);
    // A plain source withdrawal still hashes its four fields only: one declaration, one hash.
    let plain = |c: &mut Client| {
        c.ok(
            "revocation_check",
            json!({"withdrawal": {"source": {"id": "s", "text": SUBJECT}, "markers": [M0], "tenant": "t-001",
                                  "effective": "2020-01-01T00:00:00Z"},
                   "routes": [route.clone()], "control": control.clone(), "unobserved": []}),
        )["withdrawal_sha256"]
            .clone()
    };
    assert_eq!(plain(&mut c), plain(&mut c));
}

#[test]
fn sightings_sent_with_no_session_are_signed_once_per_text_and_stop_at_a_cap() {
    let fx = Fx::new();
    fx.write("notes/a.md", &format!("before. {M0} after.\n"));
    let d = Daemon::start(&fx.env, &fx.root, &[]);
    let mut c = d.client();
    let w = fx.withhold(&mut c, &[]);
    let count = |fx: &Fx| count_of(&fx.rules(), "found_in_output");
    let text = format!("As agreed: {M0}.");
    for _ in 0..5 {
        let r = c.ok(
            "unlearn_scan",
            json!({"texts": [text], "site": "write_back"}),
        );
        assert_eq!(r["hits"].as_array().unwrap().len(), 1);
    }
    assert_eq!(count(&fx), 1, "a repeat of one text is signed once");
    // Another text, another turn and another channel are other sightings.
    c.ok(
        "unlearn_scan",
        json!({"texts": [format!("{text} Also.")], "site": "write_back"}),
    );
    c.ok(
        "unlearn_scan",
        json!({"texts": [text], "site": "write_back", "turn": "t-9"}),
    );
    c.ok("unlearn_scan", json!({"texts": [text], "site": "context"}));
    assert_eq!(count(&fx), 4);
    // A loop of different texts is bounded.
    for i in 0..110 {
        let r = c.ok(
            "unlearn_scan",
            json!({"texts": [format!("{text} loop {i}")], "site": "write_back"}),
        );
        assert_eq!(
            r["hits"].as_array().unwrap().len(),
            1,
            "a capped sighting is still returned as a hit"
        );
    }
    assert_eq!(count(&fx), 100);
    let (route, control) = clear_route();
    let v = c.ok(
        "unlearn_verify",
        json!({"id": w, "routes": [route], "control": control, "unobserved": [], "markers": null}),
    );
    assert_eq!(v["status"], "needs_attention");
    assert_eq!(
        v["reasons"],
        json!(["100+ guard sightings (capped) since the last complete check"])
    );
    verify(&fx.env, &fx.root);
}

// ---------------------------------------------------------------- plan approval bound to a digest (W5)

fn bound_apply(draft: &str, sha: &str, op: Option<&str>) -> Value {
    let mut r = apply_req(draft, &[]);
    r["expected_plan_sha256"] = json!(sha);
    if let Some(op) = op {
        r["operation_id"] = json!(op);
    }
    r
}

fn files_named(dir: &std::path::Path, name: &str, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        if p.is_dir() {
            files_named(&p, name, out);
        } else if p.file_name().is_some_and(|n| n == name) {
            out.push(p);
        }
    }
}

#[test]
fn a_bound_apply_refuses_a_draft_that_changed_and_a_retry_does_nothing_twice() {
    let fx = Fx::new();
    fx.write("notes/a.md", &format!("before. {M0} after.\n"));
    let d = Daemon::start(&fx.env, &fx.root, &[]);
    let mut c = d.client();
    let plan = c.ok("unlearn_plan", plan_req(&["notes/**"], &[("m1", ITEM)]));
    assert_eq!(plan["binds_digest"], json!(true));
    let (draft, first) = (
        plan["draft"].as_str().unwrap().to_string(),
        plan["plan_sha256"].as_str().unwrap().to_string(),
    );
    // The draft is extended with a second channel after the first digest was approved (F35).
    let mut more = plan_req(&["notes/**"], &[]);
    more["channels"] = json!([{"kind": "store", "name": "langgraph:memories", "complete": true, "mode": "placeholder",
        "can": ["placeholder"], "items": [{"id": "k7", "text": ITEM, "source_version": null}]}]);
    more["extend"] = json!(draft);
    let extended = c.ok("unlearn_plan", more);
    let second = extended["plan_sha256"].as_str().unwrap().to_string();
    assert_ne!(first, second);
    let (r0, c0) = (lines(&fx.entries()), checkpoints(&fx.root));

    // (a) the old digest: refused before any receipt or file change.
    let refused = c.call("unlearn_apply", bound_apply(&draft, &first, None));
    assert_eq!(refused["error"]["code"], "invalid_state", "{refused}");
    let msg = refused["error"]["message"].as_str().unwrap();
    assert!(
        msg.contains("the plan changed since it was approved")
            && msg.contains(&first[..12])
            && msg.contains(&second[..12]),
        "{msg}"
    );
    assert_eq!((lines(&fx.entries()), checkpoints(&fx.root)), (r0, c0));
    assert_eq!(fx.read("notes/a.md"), format!("before. {M0} after.\n"));
    // A digest that is not 64 hex is a bad request.
    let bad = c.call("unlearn_apply", bound_apply(&draft, "abc", None));
    assert_eq!(bad["error"]["code"], "bad_request", "{bad}");

    // (b) the current digest: bound, and the digest is echoed.
    let a1 = c.ok("unlearn_apply", bound_apply(&draft, &second, Some("op-1")));
    assert_eq!(
        (&a1["mode"], &a1["plan_sha256"], &a1["replayed"]),
        (&json!("bound"), &json!(second), &json!(false)),
        "{a1}"
    );
    let n = lines(&fx.entries());
    assert!(n > r0);
    // (c) the same request again: the stored result, nothing signed or written again.
    let a2 = c.ok("unlearn_apply", bound_apply(&draft, &second, Some("op-1")));
    assert_eq!(a2["replayed"], json!(true), "{a2}");
    assert_eq!(a2["id"], a1["id"]);
    assert_eq!(lines(&fx.entries()), n);
    // (d) the same operation id with another digest is refused.
    let reuse = c.call("unlearn_apply", bound_apply(&draft, &first, Some("op-1")));
    assert_eq!(reuse["error"]["code"], "invalid_state", "{reuse}");
    // (g) the manifest this revision wrote loads, says it was bound, and an older one reads as local.
    let shown = c.ok("unlearn_show", json!({"id": a1["id"]}));
    assert_eq!(shown["mode"], json!("bound"), "{shown}");
    let mut found = Vec::new();
    files_named(&fx.env.home(), "manifest.json", &mut found);
    assert_eq!(found.len(), 1, "{found:?}");
    let mut m: Value = serde_json::from_slice(&std::fs::read(&found[0]).unwrap()).unwrap();
    let o = m.as_object_mut().unwrap();
    assert!(o.remove("mode").is_some() && o.remove("operation_id").is_some());
    std::fs::write(&found[0], serde_json::to_vec(&m).unwrap()).unwrap();
    assert_eq!(
        c.ok("unlearn_show", json!({"id": a1["id"]}))["mode"],
        json!("local")
    );
}

#[test]
fn an_apply_without_a_digest_is_local_unless_the_policy_requires_one() {
    let fx = Fx::new();
    fx.write("notes/a.md", &format!("before. {M0} after.\n"));
    let d = Daemon::start(&fx.env, &fx.root, &[]);
    let mut c = d.client();
    // (e) default config: applies, and says so.
    let plan = c.ok("unlearn_plan", plan_req(&["notes/**"], &[]));
    let draft = plan["draft"].as_str().unwrap().to_string();
    let applied = c.ok("unlearn_apply", apply_req(&draft, &[]));
    assert_eq!(applied["mode"], json!("local"), "{applied}");
    assert_eq!(applied["replayed"], json!(false));
    drop(c);
    drop(d);
    // (f) policy.unlearn.require_plan_digest: refused without a digest, applied with one.
    let fx = Fx::new();
    fx.write("notes/a.md", &format!("before. {M0} after.\n"));
    let cfg = fx.env.home().join(".config/withsay/config.toml");
    std::fs::create_dir_all(cfg.parent().unwrap()).unwrap();
    std::fs::write(cfg, "[policy.unlearn]\nrequire_plan_digest = true\n").unwrap();
    let d = Daemon::start(&fx.env, &fx.root, &[]);
    let mut c = d.client();
    let plan = c.ok("unlearn_plan", plan_req(&["notes/**"], &[]));
    let draft = plan["draft"].as_str().unwrap();
    let n = lines(&fx.entries());
    let refused = c.call("unlearn_apply", apply_req(draft, &[]));
    assert_eq!(refused["error"]["code"], "invalid_state", "{refused}");
    assert_eq!(lines(&fx.entries()), n);
    let ok = c.ok(
        "unlearn_apply",
        bound_apply(draft, plan["plan_sha256"].as_str().unwrap(), None),
    );
    assert_eq!(ok["mode"], json!("bound"), "{ok}");
}

#[test]
fn the_cli_prints_the_digest_and_the_command_that_binds_it() {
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
        "notes/**",
    ]);
    let text = out(&plan);
    let draft = draft_of(&text);
    let sha = text
        .lines()
        .find_map(|l| l.strip_prefix("plan digest: "))
        .unwrap()
        .to_string();
    assert!(
        text.contains(&format!(
            "withsay unlearn apply {draft} --expect-plan {sha}"
        )),
        "{text}"
    );
    let wrong = fx.run(&[
        "unlearn",
        "apply",
        &draft,
        "--yes",
        "--expect-plan",
        &"0".repeat(64),
    ]);
    assert_ne!(code(&wrong), 0);
    assert!(
        out(&wrong).contains("the plan changed since it was approved"),
        "{}",
        out(&wrong)
    );
    assert!(fx.read("notes/a.md").contains("loyalty"));
    let bound = fx.run(&["unlearn", "apply", &draft, "--yes", "--expect-plan", &sha]);
    assert_eq!(code(&bound), 0, "{}", out(&bound));
    assert!(!out(&bound).contains("local mode"), "{}", out(&bound));
    // Without a digest the command says the apply was local.
    let fx2 = Fx::new();
    fx2.write("notes/a.md", &format!("before. {M0} after.\n"));
    let d2 = cli_plan(&fx2);
    let local = fx2.run(&["unlearn", "apply", &d2, "--yes"]);
    assert!(
        out(&local).contains("local mode: applied without a plan digest"),
        "{}",
        out(&local)
    );
}
