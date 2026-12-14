//! Red-team fixes for `withsay unlearn` through the real binary: what plan lists, what apply and restore do to a file,
//! and what a receipt may carry (docs/design/unlearn.md §7, §8, §17). Temp env only; every text is synthetic.
#![cfg(unix)]

mod common;

use base64::Engine as _;
use common::daemon::*;
use common::{Env, lines};
use serde_json::{Value, json};
use std::path::PathBuf;

const M0: &str = "Zorvane retainer rate is 4.75 per cent";
const SUBJECT: &str = "The Zorvane retainer rate is 4.75 per cent for the second contract year.";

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
    fn plan(&self, extra: &[&str]) -> std::process::Output {
        let mut a = vec!["unlearn", "plan", "--text", SUBJECT, "--marker", M0];
        a.extend_from_slice(extra);
        self.run(&a)
    }
    /// Plans and applies over `paths`; returns the withholding id.
    fn withhold(&self, extra: &[&str]) -> String {
        let plan = self.plan(extra);
        assert_eq!(code(&plan), 0, "{}", out(&plan));
        let applied = self.run(&["unlearn", "apply", &draft_of(&out(&plan)), "--yes"]);
        assert!(matches!(code(&applied), 0 | 3), "{}", out(&applied));
        w_of(&out(&applied))
    }
    fn entries(&self) -> PathBuf {
        self.root.join(".withsay/log/entries.jsonl")
    }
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

#[test]
fn plan_lists_a_copy_the_guard_matches_by_fold_and_plans_it_whole_on_request() {
    let fx = Fx::new();
    for (i, around) in [
        "[{}](x)",
        ">{}<",
        "a_{}",
        "x/{}/y",
        "{}’s",
        "a={}",
        "“{}”",
        "a—{}—b",
    ]
    .iter()
    .enumerate()
    {
        fx.write(
            &format!("notes/n{i}.md"),
            &format!("intro {}\n", around.replace("{}", M0)),
        );
    }
    let plan = fx.plan(&["--paths", "notes/*.md"]);
    assert_eq!(code(&plan), 0, "{}", out(&plan));
    let text = out(&plan);
    assert_eq!(
        text.matches("matches by fold, no span; use --scope-file whole")
            .count(),
        8,
        "{text}"
    );
    // Whole-file scope plans every one of them.
    let plan = fx.plan(&["--paths", "notes/*.md", "--scope-file", "whole"]);
    assert_eq!(
        out(&plan).matches("-> placeholder").count(),
        8,
        "{}",
        out(&plan)
    );
    assert!(!out(&plan).contains("by fold"), "{}", out(&plan));
    fx.withhold(&["--paths", "notes/*.md", "--scope-file", "whole"]);
    for i in 0..8 {
        assert!(!fx.read(&format!("notes/n{i}.md")).contains("Zorvane"));
    }
}

#[test]
fn plan_lists_files_it_cannot_read_with_their_reason() {
    let fx = Fx::new();
    let mut latin1 = b"caf\xe9 note: ".to_vec();
    latin1.extend(M0.as_bytes());
    std::fs::create_dir_all(fx.root.join("notes")).unwrap();
    std::fs::write(fx.root.join("notes/latin1.md"), latin1).unwrap();
    let mut utf16 = vec![0xFF, 0xFE];
    for u in format!("note: {M0}").encode_utf16() {
        utf16.extend(u.to_le_bytes());
    }
    std::fs::write(fx.root.join("notes/utf16.md"), utf16).unwrap();
    let big = format!("{}note: {M0}\n", "filler line\n".repeat(400_000));
    fx.write("notes/big.md", &big);
    fx.write("notes/ok.md", &format!("fine: {M0}\n"));
    let plan = fx.plan(&["--paths", "notes/*.md"]);
    let text = out(&plan);
    assert_eq!(code(&plan), 0, "{text}");
    assert!(text.contains("-> placeholder"), "{text}");
    for (file, why) in [
        ("latin1.md", "not valid UTF-8"),
        ("utf16.md", "UTF-16"),
        ("big.md", "over 4 MiB"),
    ] {
        assert!(
            text.lines()
                .any(|l| l.contains(&format!("notes/{file}")) && l.contains(why)),
            "{file}: {text}"
        );
    }
}

#[test]
fn a_symbolic_link_is_listed_and_neither_written_through_nor_replaced() {
    let fx = Fx::new();
    let outside = fx.env.root().join("outside.md");
    std::fs::write(&outside, format!("outside copy: {M0}\n")).unwrap();
    fx.write("notes/real.md", &format!("inside copy: {M0}\n"));
    std::os::unix::fs::symlink(&outside, fx.root.join("notes/link.md")).unwrap();
    let plan = fx.plan(&["--paths", "notes/*.md"]);
    let text = out(&plan);
    assert!(
        text.lines()
            .any(|l| l.contains("notes/link.md") && l.contains("symbolic link")),
        "{text}"
    );
    let w = fx.withhold(&["--paths", "notes/*.md"]);
    assert!(!fx.read("notes/real.md").contains("Zorvane"));
    assert!(
        std::fs::symlink_metadata(fx.root.join("notes/link.md"))
            .unwrap()
            .is_symlink()
    );
    assert!(std::fs::read_to_string(&outside).unwrap().contains(M0));
    // A declared derivative that is a link is refused the same way.
    std::os::unix::fs::symlink(&outside, fx.root.join("summary.md")).unwrap();
    let plan = fx.plan(&["--derived", "summary.md"]);
    assert!(
        out(&plan).contains("symbolic link"),
        "{}: {}",
        w,
        out(&plan)
    );
}

#[test]
fn declared_derivatives_and_paths_are_never_dropped_in_silence() {
    let fx = Fx::new();
    fx.write("notes/a.md", &format!("copy: {M0}\n"));
    fx.write("sub/real.md", "x");
    for (d, why) in [
        ("nosuch.md", "declared derivative not found"),
        ("notes/aa.md", "declared derivative not found"),
        ("sub", "declared derivative is a directory"),
    ] {
        let plan = fx.plan(&["--paths", "notes/a.md", "--derived", d]);
        assert_eq!(code(&plan), 0, "{d}: {}", out(&plan));
        assert!(
            out(&plan).lines().any(|l| l.contains(d) && l.contains(why)),
            "{d}: {}",
            out(&plan)
        );
    }
    for d in ["../x.md", "/etc/hosts", "sub/../notes/a.md"] {
        let plan = fx.plan(&["--derived", d]);
        assert_eq!(code(&plan), 64, "{d}: {}", out(&plan));
        let plan = fx.plan(&["--paths", d]);
        assert_eq!(code(&plan), 64, "paths {d}: {}", out(&plan));
    }
    // A pattern that matches nothing is said.
    let plan = fx.plan(&["--paths", "notes/typo*.md"]);
    assert!(
        out(&plan).contains("no file matched this --paths pattern"),
        "{}",
        out(&plan)
    );
}

#[test]
fn a_plan_with_no_action_is_not_applied_without_a_flag_and_reads_no_actions() {
    let fx = Fx::new();
    fx.write("notes/a.md", "nothing about the subject here\n");
    let plan = fx.plan(&["--paths", "notes/a.md"]);
    let d = draft_of(&out(&plan));
    let r = fx.run(&["unlearn", "apply", &d, "--yes"]);
    assert_eq!(code(&r), 64, "{}", out(&r));
    assert!(out(&r).contains("no action"), "{}", out(&r));
    let r = fx.run(&["unlearn", "apply", &d, "--yes", "--allow-empty"]);
    let text = out(&r);
    assert_ne!(code(&r), 0, "{text}");
    assert!(text.contains("status: no_actions"), "{text}");
    assert!(!text.contains("status: applied"), "{text}");
    assert!(
        out(&fx.run(&["unlearn", "list"])).contains("no_actions"),
        "{}",
        out(&fx.run(&["unlearn", "list"]))
    );
}

#[test]
fn one_draft_applied_by_four_processes_makes_one_withholding_and_can_be_released() {
    let fx = Fx::new();
    for i in 0..6 {
        fx.write(&format!("notes/f{i}.md"), &format!("one {M0} two\n"));
    }
    let plan = fx.plan(&["--paths", "notes/*.md"]);
    let d = draft_of(&out(&plan));
    let outs: Vec<std::process::Output> = std::thread::scope(|s| {
        let hs: Vec<_> = (0..4)
            .map(|_| s.spawn(|| fx.run(&["unlearn", "apply", &d, "--yes"])))
            .collect();
        hs.into_iter().map(|h| h.join().unwrap()).collect()
    });
    assert_eq!(outs.iter().filter(|o| code(o) == 0).count(), 1, "{outs:?}");
    let list = out(&fx.run(&["unlearn", "list"]));
    assert_eq!(list.lines().count(), 1, "{list}");
    let declared = fx
        .receipts()
        .iter()
        .filter(|s| s["predicate"]["probe"]["observed"]["rule"] == "declared")
        .count();
    assert_eq!(declared, 1);
    // A declaration with no manifest in the vault (an older crash, a lost race) can still be released.
    let vault = fx.env.home().join(".config/withsay/vault");
    for e in std::fs::read_dir(&vault).unwrap().flatten() {
        let _ = std::fs::remove_dir_all(e.path().join("W-0000"));
    }
    let shown = out(&fx.run(&["unlearn", "show", "W-0000"]));
    assert!(shown.contains("partly_applied"), "{shown}");
    let r = fx.run(&["unlearn", "restore", "W-0000", "--release-only"]);
    assert_eq!(code(&r), 0, "{}", out(&r));
    assert!(out(&r).contains("released"), "{}", out(&r));
}

#[test]
fn restore_compares_the_span_not_the_file_and_force_takes_an_edited_placeholder() {
    let fx = Fx::new();
    fx.write(
        "notes/a.md",
        &format!("head\nThe {M0} for year two.\nfoot\n"),
    );
    let w = fx.withhold(&["--paths", "notes/a.md"]);
    // A line added at the end and one above: the span is put back and the edits stay.
    let now = fx.read("notes/a.md");
    fx.write("notes/a.md", &format!("added above\n{now}added below\n"));
    let r = fx.run(&["unlearn", "restore", &w]);
    assert_eq!(code(&r), 0, "{}", out(&r));
    assert_eq!(
        fx.read("notes/a.md"),
        format!("added above\nhead\nThe {M0} for year two.\nfoot\nadded below\n")
    );
    assert!(
        fx.receipts()
            .iter()
            .any(
                |s| s["predicate"]["probe"]["observed"]["rule"] == "restored_span"
                    && s["predicate"]["verdict"] == "UNVERIFIABLE"
            ),
        "a restore with other edits is not signed byte-identical"
    );
    // An edited placeholder is refused as it was, and --force puts the original back.
    fx.write("notes/b.md", &format!("The {M0} for year two.\n"));
    let w2 = fx.withhold(&["--paths", "notes/b.md", "--label", "second"]);
    let text = fx
        .read("notes/b.md")
        .replace(&format!("{w2} #0]"), &format!("{w2} #0 edited]"));
    fx.write("notes/b.md", &text);
    let r = fx.run(&["unlearn", "restore", &w2]);
    assert_eq!(code(&r), 3, "{}", out(&r));
    assert!(
        out(&r).contains("changed since it was withheld"),
        "{}",
        out(&r)
    );
    assert!(fx.read("notes/b.md").contains("edited"));
    let r = fx.run(&["unlearn", "restore", &w2, "--force"]);
    assert_eq!(code(&r), 0, "{}", out(&r));
    assert_eq!(fx.read("notes/b.md"), format!("The {M0} for year two.\n"));
}

#[test]
fn a_label_or_file_name_with_the_subject_in_it_is_signed_as_a_hash() {
    let fx = Fx::new();
    let name = M0.replace(' ', "-");
    fx.write(&format!("notes/{name}.md"), &format!("copy: {M0}\n"));
    fx.write("notes/other.md", &format!("copy: {M0}\n"));
    let plan = fx.plan(&["--paths", "notes/*.md", "--label", M0, "--scope", M0]);
    assert_eq!(code(&plan), 0, "{}", out(&plan));
    let applied = fx.run(&["unlearn", "apply", &draft_of(&out(&plan)), "--yes"]);
    assert_eq!(code(&applied), 0, "{}", out(&applied));
    let all = serde_json::to_string(&fx.receipts())
        .unwrap()
        .to_lowercase();
    for piece in ["zorvane", "retainer", "4.75"] {
        assert!(!all.contains(piece), "a receipt holds {piece}");
    }
    // The label and the scope name the subject in the local record, so the repository gets none of it.
    let ledger = std::fs::read_to_string(fx.entries())
        .unwrap()
        .to_lowercase();
    assert!(!ledger.contains("zorvane"));
}

#[test]
fn show_content_is_refused_under_the_repository_root() {
    let fx = Fx::new();
    fx.write("notes/a.md", &format!("copy: {M0}\n"));
    let w = fx.withhold(&["--paths", "notes/a.md"]);
    for p in ["out/c.txt", "./c.txt", "notes/../c.txt"] {
        let r = fx.run(&["unlearn", "show", &w, "--content", "--out", p]);
        assert_eq!(code(&r), 64, "{p}: {}", out(&r));
        assert!(!fx.root.join("out").exists() && !fx.root.join("c.txt").exists());
    }
    let outside = fx.env.root().join("content.txt");
    let r = fx.run(&[
        "unlearn",
        "show",
        &w,
        "--content",
        "--out",
        outside.to_str().unwrap(),
    ]);
    assert_eq!(code(&r), 0, "{}", out(&r));
    assert!(
        std::fs::read_to_string(outside)
            .unwrap()
            .contains("Zorvane")
    );
}

#[test]
fn a_skipped_receipt_does_not_say_the_subject_was_withheld_there() {
    let fx = Fx::new();
    fx.write("notes/a.md", &format!("copy: {M0}\n"));
    let plan = fx.plan(&["--paths", "notes/a.md"]);
    fx.write("notes/a.md", &format!("copy: {M0}, edited since\n"));
    let r = fx.run(&["unlearn", "apply", &draft_of(&out(&plan)), "--yes"]);
    assert_eq!(code(&r), 3, "{}", out(&r));
    let excerpts: Vec<String> = fx
        .receipts()
        .iter()
        .filter(|s| s["predicate"]["probe"]["observed"]["rule"] == "skipped")
        .map(|s| {
            s["predicate"]["claim"]["excerpt"]
                .as_str()
                .unwrap()
                .to_string()
        })
        .collect();
    assert_eq!(excerpts.len(), 1);
    assert!(excerpts[0].contains("not withheld as"), "{excerpts:?}");
}

#[test]
fn verify_gives_the_same_status_and_says_why_until_a_complete_check() {
    let fx = Fx::new();
    fx.write("notes/a.md", &format!("copy: {M0}\n"));
    let d = Daemon::start(&fx.env, &fx.root, &[]);
    let mut c = d.client();
    let w = fx.withhold(&["--paths", "notes/a.md"]);
    let hit = c.ok(
        "unlearn_scan",
        json!({"texts": [format!("the {M0} again")], "site": "output", "session": "s1", "turn": "t1", "record": true}),
    );
    assert_eq!(hit["hits"].as_array().unwrap().len(), 1, "{hit}");
    let routes = json!({"routes": [{"kind": "retrieval", "name": "store:x", "queries": ["rate"],
        "items": [{"id": "m1", "text": "nothing"}], "complete": true}], "unobserved": ["store:other"]});
    let mut seen = Vec::new();
    for _ in 0..2 {
        let mut req = routes.clone();
        req["id"] = json!(w);
        let v = c.ok("unlearn_verify", req);
        seen.push((
            v["status"].as_str().unwrap().to_string(),
            v["reasons"].clone(),
        ));
    }
    assert_eq!(seen[0], seen[1], "{seen:?}");
    assert_eq!(seen[0].0, "needs_attention");
    assert!(seen[0].1.to_string().contains("guard sighting"), "{seen:?}");
}

#[test]
fn a_failed_restore_leaves_a_withholding_verify_can_still_test() {
    let fx = Fx::new();
    fx.write("notes/a.md", &format!("The {M0} for year two.\n"));
    let w = fx.withhold(&["--paths", "notes/a.md"]);
    let text = fx
        .read("notes/a.md")
        .replace(&format!("{w} #0]"), &format!("{w} #0 edited]"));
    fx.write("notes/a.md", &text);
    assert_eq!(code(&fx.run(&["unlearn", "restore", &w])), 3);
    assert!(out(&fx.run(&["unlearn", "list"])).contains("partly_applied"));
    let v = fx.run(&["unlearn", "verify", &w]);
    assert!(!out(&v).contains("no file channel"), "{}", out(&v));
    assert!(out(&v).contains("status: needs_attention"), "{}", out(&v));
    assert!(out(&v).contains("reason:"), "{}", out(&v));
}

#[test]
fn a_flood_of_occurrences_warns_and_is_applied_and_restored_in_seconds() {
    let fx = Fx::new();
    let text = format!("pad {M0} pad\n").repeat(2000);
    fx.write("notes/flood.md", &text);
    let t = std::time::Instant::now();
    let plan = fx.plan(&["--paths", "notes/flood.md"]);
    assert_eq!(code(&plan), 0, "{}", out(&plan));
    assert!(
        out(&plan).contains("warning: 2000 occurrences"),
        "{}",
        out(&plan)
    );
    let r = fx.run(&["unlearn", "apply", &draft_of(&out(&plan)), "--yes"]);
    assert_eq!(code(&r), 0, "{}", out(&r));
    assert_eq!(
        fx.read("notes/flood.md").matches("[withheld W-").count(),
        2000
    );
    let w = w_of(&out(&r));
    let r = fx.run(&["unlearn", "restore", &w]);
    assert_eq!(code(&r), 0, "{}", out(&r));
    assert_eq!(fx.read("notes/flood.md"), text);
    // Slow shared runners: passing CI runs took 32-45 s, failing ones 63-65 s.
    assert!(t.elapsed().as_secs() < 180, "{:?}", t.elapsed());
    // Common words as a marker are said too.
    let plan = fx.run(&[
        "unlearn",
        "plan",
        "--text",
        "it is to be or not to be that is the",
        "--paths",
        "none.md",
    ]);
    assert!(out(&plan).contains("mostly common words"), "{}", out(&plan));
    let _ = lines(&fx.entries());
}
