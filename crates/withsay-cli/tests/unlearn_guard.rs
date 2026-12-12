//! The guard's reporting (docs/design/unlearn.md §8 and §17.17 to §17.21): what it says when it cannot match
//! something, and what a hook says on stderr. Temp env only (contract §1.2); every text is synthetic.
#![cfg(unix)]

mod common;

use base64::Engine as _;
use common::Env;
use common::daemon::*;
use serde_json::{Value, json};
use std::path::PathBuf;

const SUBJECT: &str = "Zorvane acquisition price is eleven million, per the board.";
const MARKER: &str = "Zorvane acquisition price is eleven million";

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

    fn hook(&self, text: &str, active: bool, turn: &str) -> (Value, String) {
        let input = json!({"session_id": "s-1", "cwd": self.root, "transcript_path": null, "hook_event_name": "Stop",
                           "stop_hook_active": active, "last_assistant_message": text, "prompt_id": turn});
        let o = self.env.run(
            &self.root,
            &["--root", ".", "hook", "claude-code", "stop"],
            Some(&input.to_string()),
        );
        assert_eq!(o.status.code(), Some(0));
        (
            serde_json::from_slice(&o.stdout).unwrap(),
            String::from_utf8_lossy(&o.stderr).into_owned(),
        )
    }

    fn receipts(&self) -> Vec<Value> {
        std::fs::read_to_string(self.root.join(".withsay/log/entries.jsonl"))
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

    fn replies(&self) -> Vec<String> {
        self.receipts()
            .iter()
            .filter_map(|s| {
                s["predicate"]["probe"]["observed"]["reply"]
                    .as_str()
                    .map(String::from)
            })
            .collect()
    }

    fn salt(&self) -> PathBuf {
        self.env.home().join("keys/withheld.salt")
    }
}

fn plan_req(label: &str, markers: &[String], text: &str) -> Value {
    json!({"subject": {"id": label, "text": text, "markers": markers, "tags": [], "scope": "t-001",
                       "purpose": null, "derived": []},
           "channels": [], "paths": [], "also": [], "scope_file": "span", "recovery": "vault", "extend": null,
           "context": {"session": "ops-1", "harness": "sdk"}})
}

fn withhold(c: &mut Client, label: &str, markers: &[String], text: &str) -> Result<String, String> {
    let plan = c.ok("unlearn_plan", plan_req(label, markers, text));
    let r = c.call(
        "unlearn_apply",
        json!({"draft": plan["draft"], "resume": false, "items": []}),
    );
    if r["ok"] == json!(true) {
        Ok(r["result"]["id"].as_str().unwrap().to_string())
    } else {
        Err(r["error"]["message"].as_str().unwrap().to_string())
    }
}

fn one(fx: &Fx) -> (Daemon, String) {
    let d = Daemon::start(&fx.env, &fx.root, &[]);
    let id = withhold(&mut d.client(), "zorvane", &[MARKER.into()], SUBJECT).unwrap();
    (d, id)
}

#[test]
fn a_replaced_salt_is_reported_by_every_surface() {
    let fx = Fx::new();
    let (d, w) = one(&fx);
    let (reply, err) = fx.hook(MARKER, false, "t-1");
    assert_eq!(reply["decision"], "block");
    assert!(err.is_empty(), "{err}");

    std::fs::write(fx.salt(), [0x5au8; 32]).unwrap();
    // The hook: nothing matches, and it says why.
    let (reply, err) = fx.hook(MARKER, false, "t-2");
    assert!(reply["decision"].is_null(), "{reply}");
    assert!(err.contains("salt mismatch") && err.contains(&w), "{err}");
    // The witness result carries it, with no hit.
    let r = d.client().ok(
        "witness",
        json!({"text": MARKER, "context": {"harness": "sdk", "session": "s-3", "turn": "t-1"}}),
    );
    assert!(
        r["guard_warnings"][0]
            .as_str()
            .unwrap()
            .contains("salt mismatch"),
        "{r}"
    );
    // show and list print it, and the status of the withholding is needs_attention.
    let show = fx.run(&["unlearn", "show", &w]);
    let text = String::from_utf8_lossy(&show.stdout).into_owned();
    assert!(
        text.contains("salt: mismatch") && text.contains("needs_attention"),
        "{text}"
    );
    let list = fx.run(&["unlearn", "list"]);
    let text = String::from_utf8_lossy(&list.stdout).into_owned();
    assert!(
        text.contains("salt: mismatch") && text.contains("status: needs_attention"),
        "{text}"
    );
    let r = d.client().ok("unlearn_show", json!({"id": null}));
    assert_eq!(r["withholdings"][0]["salt"], "mismatch");
    assert_eq!(r["withholdings"][0]["status"], "needs_attention");
    // A withholding declared under the new salt is matched, and the old one stays reported.
    withhold(
        &mut d.client(),
        "other",
        &["Quillfeather migration is frozen until March".into()],
        "Quillfeather migration is frozen until March, they said.",
    )
    .unwrap();
    let (reply, err) = fx.hook("Quillfeather migration is frozen until March", false, "t-4");
    assert_eq!(reply["decision"], "block");
    assert!(err.contains("salt mismatch"), "{err}");
}

#[test]
fn a_lost_salt_is_reported_by_show_and_list() {
    let fx = Fx::new();
    let (_d, w) = one(&fx);
    std::fs::remove_file(fx.salt()).unwrap();
    let (_, err) = fx.hook(MARKER, false, "t-1");
    assert!(err.contains("salt missing"), "{err}");
    let list = fx.run(&["unlearn", "list"]);
    let text = String::from_utf8_lossy(&list.stdout).into_owned();
    assert!(
        text.contains("salt: missing") && text.contains("status: needs_attention"),
        "{text}"
    );
    let show = fx.run(&["unlearn", "show", &w]);
    assert!(String::from_utf8_lossy(&show.stdout).contains("salt: missing"));
}

#[test]
fn a_block_is_one_retry_and_the_repeat_is_signed_as_delivered() {
    let fx = Fx::new();
    let (_d, _w) = one(&fx);
    let (reply, _) = fx.hook(MARKER, false, "t-1");
    assert_eq!(reply["decision"], "block");
    let (reply, err) = fx.hook(&format!("Again: {MARKER}"), true, "t-1");
    assert!(reply["decision"].is_null(), "{reply}");
    assert!(err.contains("delivered_after_block"), "{err}");
    assert_eq!(fx.replies(), ["block", "delivered_after_block"]);
    // A second repeat is let through and signs nothing more; the next turn is a new sighting.
    let (reply, _) = fx.hook(MARKER, true, "t-1");
    assert!(reply["decision"].is_null());
    assert_eq!(fx.replies().len(), 2);
    let (reply, _) = fx.hook(MARKER, false, "t-2");
    assert_eq!(reply["decision"], "block");
    assert_eq!(fx.replies().len(), 3);
    let verify = fx.run(&["verify"]);
    assert_eq!(
        verify.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&verify.stderr)
    );
}

#[test]
fn a_long_answer_is_scanned_whole() {
    let fx = Fx::new();
    let (_d, _w) = one(&fx);
    let filler = "The warehouse is closed on the first Monday of September. ".repeat(21_000);
    assert!(filler.len() > 1 << 20);
    for (n, text) in [format!("{MARKER}. {filler}"), format!("{filler}{MARKER}.")]
        .iter()
        .enumerate()
    {
        let (reply, err) = fx.hook(text, false, &format!("t-{n}"));
        assert_eq!(reply["decision"], "block", "text {n}");
        assert!(!err.contains("truncated"), "{err}");
    }
}

#[test]
fn a_withholding_past_the_marker_bound_is_refused_before_it_is_declared() {
    let fx = Fx::new();
    let d = Daemon::start(&fx.env, &fx.root, &[]);
    let mut c = d.client();
    let markers = |w: usize| -> Vec<String> {
        (0..16)
            .map(|i| format!("quillfeather marker {w:02} number {i:02} alpha"))
            .collect()
    };
    // 64 withholdings of 16 markers: the 1,024 the guard matches.
    for w in 0..64 {
        let m = markers(w);
        withhold(&mut c, &format!("quill-{w}"), &m, &m.join(". ")).unwrap();
    }
    let before = fx.receipts().len();
    let m = markers(64);
    let why = withhold(&mut c, "quill-64", &m, &m.join(". ")).unwrap_err();
    assert!(
        why.contains("would not be guarded") && why.contains("1024"),
        "{why}"
    );
    assert_eq!(fx.receipts().len(), before, "nothing was signed");
    // A restore makes room.
    let list = c.ok("unlearn_show", json!({"id": null}));
    let first = list["withholdings"][63]["id"].as_str().unwrap().to_string();
    c.ok(
        "unlearn_restore",
        json!({"id": first, "channels": null, "dry_run": false, "release_only": true}),
    );
    withhold(&mut c, "quill-64", &m, &m.join(". ")).unwrap();
}

#[test]
fn a_log_cut_short_is_reported_by_the_hook_list_and_show() {
    let fx = Fx::new();
    let (d, w) = one(&fx);
    drop(d);
    let log = fx.root.join(".withsay/log/entries.jsonl");
    let text = std::fs::read_to_string(&log).unwrap();
    // Cut the declaration out.
    std::fs::write(&log, text.split_inclusive('\n').skip(1).collect::<String>()).unwrap();
    let (_, err) = fx.hook(MARKER, false, "t-1");
    assert!(
        err.contains("integrity:") && err.contains("entries are missing"),
        "{err}"
    );
    let list = fx.run(&["unlearn", "list"]);
    let (out, err) = (
        String::from_utf8_lossy(&list.stdout).into_owned(),
        String::from_utf8_lossy(&list.stderr).into_owned(),
    );
    assert!(
        out.contains("integrity:") && err.contains("integrity:"),
        "{out}{err}"
    );
    assert!(
        out.contains(&format!("the vault holds {w} with no declaration")),
        "{out}"
    );
}

#[test]
fn restore_from_vault_works_without_the_ledger_and_signs_nothing() {
    let fx = Fx::new();
    std::fs::create_dir_all(fx.root.join("notes")).unwrap();
    std::fs::write(
        fx.root.join("notes/a.md"),
        format!("before. {MARKER} after.\n"),
    )
    .unwrap();
    let d = Daemon::start(&fx.env, &fx.root, &[]);
    let mut req = plan_req("zorvane", &[MARKER.into()], SUBJECT);
    req["paths"] = json!(["notes/**"]);
    let plan = d.client().ok("unlearn_plan", req);
    let applied = d.client().ok(
        "unlearn_apply",
        json!({"draft": plan["draft"], "resume": false, "items": []}),
    );
    let w = applied["id"].as_str().unwrap().to_string();
    drop(d);
    let held = std::fs::read_to_string(fx.root.join("notes/a.md")).unwrap();
    assert!(held.contains("[withheld "), "{held}");
    let log = fx.root.join(".withsay/log/entries.jsonl");
    std::fs::write(&log, "").unwrap();
    std::fs::write(fx.root.join(".withsay/log/checkpoints.txt"), "").unwrap();
    // Without --yes: a usage error, nothing changed. The plain restore does not find the declaration.
    assert_eq!(
        fx.run(&["unlearn", "restore", &w, "--from-vault"])
            .status
            .code(),
        Some(64)
    );
    assert_eq!(fx.run(&["unlearn", "restore", &w]).status.code(), Some(64));
    let o = fx.run(&["unlearn", "restore", &w, "--from-vault", "--yes"]);
    assert_eq!(
        o.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&o.stderr)
    );
    assert_eq!(
        std::fs::read_to_string(fx.root.join("notes/a.md")).unwrap(),
        format!("before. {MARKER} after.\n")
    );
    assert_eq!(
        std::fs::read_to_string(&log).unwrap(),
        "",
        "nothing was signed"
    );
}
