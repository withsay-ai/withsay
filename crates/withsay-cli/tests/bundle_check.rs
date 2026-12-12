//! `withsay lineage --check-bundle`: the trust root, every step as data, and the shipped fixtures
//! of `spec/lineage/bundles/` (review-response W8, WP3).
//!
//! The fixtures are real bundles written by the binary over real ledgers in a temp environment.
//! `fixtures_are_regenerated_and_check` builds them again in a temp directory and applies the same
//! table as `committed_fixtures_check`. To rewrite the committed files run
//! `WITHSAY_WRITE_BUNDLE_FIXTURES=1 cargo test -p withsay-cli --test bundle_check fixtures_are_regenerated`.

mod common;

use common::{Env, stdout, stop_json};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Output;
use std::time::Duration;
use withsay_core::ReceiptBody;
use withsay_ledger::{Ledger, Signer};

const PUSHED: &str = "Pushed to origin/main.";

struct Case {
    name: &'static str,
    result: &'static str,
    /// Status of steps 1 to 4.
    steps: [&'static str; 4],
    source: &'static str,
    code: i32,
}

/// What each committed fixture must report when checked with the keys of its `keys.txt`.
const TABLE: &[Case] = &[
    Case {
        name: "own-key",
        result: "signer_unconfirmed",
        steps: ["ok", "ok", "ok", "ok"],
        source: "bundle",
        code: 0,
    },
    Case {
        name: "before-rotation",
        result: "holds",
        steps: ["ok", "ok", "ok", "ok"],
        source: "caller",
        code: 0,
    },
    Case {
        name: "after-rotation",
        result: "holds",
        steps: ["ok", "ok", "ok", "ok"],
        source: "caller",
        code: 0,
    },
    Case {
        name: "retired-key",
        result: "holds",
        steps: ["ok", "ok", "ok", "ok"],
        source: "caller",
        code: 0,
    },
    Case {
        name: "redacted",
        result: "holds",
        steps: ["skipped", "ok", "skipped", "skipped"],
        source: "caller",
        code: 0,
    },
    Case {
        name: "changed-byte",
        result: "failed",
        steps: ["failed", "failed", "failed", "failed"],
        source: "caller",
        code: 4,
    },
    Case {
        name: "missing-proof",
        result: "failed",
        steps: ["ok", "failed", "ok", "ok"],
        source: "caller",
        code: 4,
    },
];

fn spec_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../spec/lineage/bundles")
}

// ---------------------------------------------------------------- ledgers

struct Built {
    e: Env,
    repo: PathBuf,
    claim: String,
    /// The first key of the ledger, as a `withsay-ed25519` line.
    root_key: String,
}

fn stop(e: &Env, repo: &Path, session: &str) -> String {
    let out = e.run(
        repo,
        &["hook", "claude-code", "stop"],
        Some(&stop_json(session, repo, PUSHED)),
    );
    assert_eq!(out.status.code(), Some(0));
    let out = e.run(repo, &["watch", "--no-follow", "--json"], None);
    let v: Value = serde_json::from_str(stdout(&out).trim()).unwrap();
    v["claim"]["id"].as_str().unwrap().to_string()
}

/// Appends a key rotation signed by the current key, then makes the new key the local one.
fn rotate(e: &Env, repo: &Path) -> String {
    let keys = e.home().join("keys");
    let old = Signer::load(&keys).unwrap();
    let new = Signer::generate();
    let mut ledger = Ledger::open(&repo.join(".withsay")).unwrap();
    {
        let mut w = ledger.writer(&old, Duration::from_secs(5)).unwrap();
        w.append(&ReceiptBody::KeyRotation {
            new_key: new.public().to_line(),
        })
        .unwrap();
        w.checkpoint(&"0".repeat(64)).unwrap();
    }
    std::fs::remove_file(keys.join("key")).unwrap();
    new.save(&keys).unwrap();
    new.public().to_line()
}

/// A claim that is contradicted, struck, and seen again; `rotate_at` is where the key rotates:
/// 0 before the first verdict, 1 between the strike and the second sighting, 2 after everything.
fn build(rotate_at: Option<u8>) -> (Built, Option<String>) {
    let e = Env::new();
    let repo = e.fixture();
    e.init(&repo);
    let root_key = std::fs::read_to_string(e.home().join("keys/key.pub"))
        .unwrap()
        .trim()
        .to_string();
    std::fs::write(
        repo.join("CLAUDE.md"),
        "# Notes\n\nStatus: pushed to origin/main.\n",
    )
    .unwrap();
    let mut new_key = None;
    if rotate_at == Some(0) {
        new_key = Some(rotate(&e, &repo));
    }
    let claim = stop(&e, &repo, "sess-aurora-41");
    let out = e.run(&repo, &["trace", &claim], None);
    assert_eq!(out.status.code(), Some(0), "{}", stdout(&out));
    let out = e.run(&repo, &["strike", &claim, "--apply"], None);
    assert_eq!(out.status.code(), Some(0), "{}", stdout(&out));
    if rotate_at == Some(1) {
        new_key = Some(rotate(&e, &repo));
    }
    stop(&e, &repo, "sess-borealis-42");
    if rotate_at == Some(2) {
        new_key = Some(rotate(&e, &repo));
    }
    (
        Built {
            e,
            repo,
            claim,
            root_key,
        },
        new_key,
    )
}

impl Built {
    fn lineage(&self, args: &[&str]) -> Output {
        let mut a = vec!["lineage"];
        a.extend_from_slice(args);
        self.e.run(&self.repo, &a, None)
    }

    /// Writes the bundle of the claim; the ledger's first key is the root of trust.
    fn bundle(&self, dest: &Path, extra: &[&str]) {
        let claim = format!("claim:{}", self.claim);
        let mut a = vec![
            claim.as_str(),
            "--bundle",
            dest.to_str().unwrap(),
            "--key",
            &self.root_key,
        ];
        a.extend_from_slice(extra);
        let out = self.lineage(&a);
        assert_eq!(
            out.status.code(),
            Some(0),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

// ---------------------------------------------------------------- checking

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        std::fs::copy(e.path(), to.join(e.file_name())).unwrap();
    }
}

fn read_json(p: impl AsRef<Path>) -> Value {
    serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap()
}

fn write_json(p: impl AsRef<Path>, v: &Value) {
    std::fs::write(p, v.to_string()).unwrap();
}

/// Runs beside the bundle with its bare name, so the `bundle` field holds no machine path.
fn check(e: &Env, dir: &Path, keys: &[String], extra: &[&str]) -> Output {
    let name = dir.file_name().unwrap().to_str().unwrap();
    let mut a = vec!["lineage", "--check-bundle", name];
    for k in keys {
        a.extend(["--key", k]);
    }
    a.extend_from_slice(extra);
    e.run(dir.parent().unwrap(), &a, None)
}

/// The `--json` output, which must be the whole of stdout.
fn check_json(e: &Env, dir: &Path, keys: &[String]) -> (Value, Option<i32>) {
    let out = check(e, dir, keys, &["--json"]);
    let text = stdout(&out);
    let v: Value = serde_json::from_str(&text).unwrap_or_else(|x| panic!("{x}: {text}"));
    (v, out.status.code())
}

fn statuses(v: &Value) -> Vec<String> {
    v["steps"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["status"].as_str().unwrap().to_string())
        .collect()
}

/// A fixture directory: `bundle/`, `keys.txt` (one `--key` line per row), `expected.json`.
fn check_fixture(e: &Env, dir: &Path, case: &Case) {
    let keys: Vec<String> = std::fs::read_to_string(dir.join("keys.txt"))
        .unwrap()
        .lines()
        .map(String::from)
        .collect();
    let (v, code) = check_json(e, &dir.join("bundle"), &keys);
    let at = |m: &str| format!("{}: {m}: {v}", case.name);
    assert_eq!(v["result"], case.result, "{}", at("result"));
    assert_eq!(code, Some(case.code), "{}", at("exit code"));
    assert_eq!(statuses(&v), case.steps, "{}", at("steps"));
    if case.name == "changed-byte" {
        assert_eq!(
            v["steps"][1]["detail"],
            "receipt on line 1: leaf hash of the line differs from the proof's leaf",
            "{}",
            at("step 2 detail")
        );
    }
    assert_eq!(v["trust"]["source"], case.source, "{}", at("trust source"));
    assert_eq!(
        v["trust"]["independent"],
        case.source == "caller",
        "{}",
        at("independent")
    );
    assert!(
        !v["trust"]["key_ids"].as_array().unwrap().is_empty(),
        "{}",
        at("key ids")
    );
    // The committed expectation is the same output, apart from the time.
    let mut want = read_json(dir.join("expected.json"));
    let mut got = v.clone();
    for x in [&mut want, &mut got] {
        x.as_object_mut().unwrap().remove("verified_at");
    }
    assert_eq!(got, want, "{}", at("expected.json"));
}

fn check_table(root: &Path) {
    let e = Env::new();
    for case in TABLE {
        check_fixture(&e, &root.join(case.name), case);
    }
}

// ---------------------------------------------------------------- fixtures

fn write_fixture(root: &Path, name: &str, bundle: &Path, keys: &[String]) {
    let d = root.join(name);
    copy_dir(bundle, &d.join("bundle"));
    // The page is a rendering of lineage.json; the check does not read it.
    std::fs::remove_file(d.join("bundle/lineage.html")).unwrap();
    std::fs::write(
        d.join("keys.txt"),
        keys.iter().map(|k| format!("{k}\n")).collect::<String>(),
    )
    .unwrap();
    let e = Env::new();
    let out = check(&e, &d.join("bundle"), keys, &["--json"]);
    std::fs::write(d.join("expected.json"), stdout(&out)).unwrap();
}

fn generate(root: &Path) {
    let scratch = Env::new();
    let tmp = scratch.root();
    let mut keep = Vec::new();

    // A bundle with no key supplied by the caller: its own keys are all there is.
    let (own, _) = build(None);
    own.bundle(&tmp.join("own"), &[]);
    write_fixture(root, "own-key", &tmp.join("own"), &[]);
    own.bundle(&tmp.join("red"), &["--redact"]);
    write_fixture(
        root,
        "redacted",
        &tmp.join("red"),
        std::slice::from_ref(&own.root_key),
    );

    // One changed byte in a receipt; one proof taken out.
    let good = tmp.join("own");
    let changed = tmp.join("changed");
    copy_dir(&good, &changed);
    let t = std::fs::read_to_string(changed.join("receipts.jsonl")).unwrap();
    let mut ls: Vec<String> = t.lines().map(String::from).collect();
    let at = ls[0].find("\"payload\":\"").unwrap() + 11 + 24;
    let mut b = ls[0].clone().into_bytes();
    b[at] = if b[at] == b'A' { b'B' } else { b'A' };
    ls[0] = String::from_utf8(b).unwrap();
    std::fs::write(changed.join("receipts.jsonl"), ls.join("\n") + "\n").unwrap();
    write_fixture(
        root,
        "changed-byte",
        &changed,
        std::slice::from_ref(&own.root_key),
    );
    let missing = tmp.join("missing");
    copy_dir(&good, &missing);
    let mut p = read_json(missing.join("proofs.json"));
    p["items"].as_array_mut().unwrap().remove(0);
    write_json(missing.join("proofs.json"), &p);
    write_fixture(
        root,
        "missing-proof",
        &missing,
        std::slice::from_ref(&own.root_key),
    );
    keep.push(own);

    // The key rotates after the receipts, before them, and between them.
    for (name, at) in [
        ("before-rotation", 2),
        ("after-rotation", 0),
        ("retired-key", 1),
    ] {
        let (b, new) = build(Some(at));
        let new = new.unwrap();
        let dest = tmp.join(name);
        b.bundle(&dest, &[]);
        // `before-rotation`: every receipt is from the first key. `after-rotation`: every receipt
        // is from the new key. `retired-key`: both signed; the first key is retired by then.
        let keys = match at {
            2 => vec![b.root_key.clone()],
            0 => vec![new],
            _ => vec![b.root_key.clone(), new],
        };
        write_fixture(root, name, &dest, &keys);
        keep.push(b);
    }
}

#[test]
fn fixtures_are_regenerated_and_check() {
    if std::env::var_os("WITHSAY_WRITE_BUNDLE_FIXTURES").is_some() {
        let root = spec_dir();
        std::fs::create_dir_all(&root).unwrap();
        for c in TABLE {
            let _ = std::fs::remove_dir_all(root.join(c.name));
        }
        generate(&root);
        check_table(&root);
    } else {
        let tmp = tempfile::tempdir().unwrap();
        generate(tmp.path());
        check_table(tmp.path());
    }
}

#[test]
fn committed_fixtures_check() {
    check_table(&spec_dir());
}

// ---------------------------------------------------------------- the command

#[test]
fn own_key_bundle_is_unconfirmed_and_require_key_refuses_it() {
    let d = spec_dir().join("own-key/bundle");
    let e = Env::new();
    let out = check(&e, &d, &[], &[]);
    assert_eq!(out.status.code(), Some(0));
    let text = stdout(&out);
    for line in [
        "keys taken from the bundle: not independently trusted",
        "trusted keys (from the bundle): ",
        "checkpoint named by the bundle: origin ",
        "uncovered tail: ",
        "carried, not re-checked: ",
        "bundle: every step that ran holds; the signer is unconfirmed (keys came from the bundle)",
    ] {
        assert!(text.contains(line), "{line}: {text}");
    }
    let out = check(&e, &d, &[], &["--require-key"]);
    assert_eq!(out.status.code(), Some(64));
    assert_eq!(stdout(&out), "", "nothing is checked or printed");
}

#[test]
fn caller_key_gives_holds_and_text_names_it() {
    let dir = spec_dir().join("before-rotation");
    let e = Env::new();
    let keys: Vec<String> = std::fs::read_to_string(dir.join("keys.txt"))
        .unwrap()
        .lines()
        .map(String::from)
        .collect();
    let out = check(&e, &dir.join("bundle"), &keys, &["--require-key"]);
    assert_eq!(out.status.code(), Some(0));
    let text = stdout(&out);
    assert!(text.contains("trusted keys (from the caller): "), "{text}");
    assert!(!text.contains("keys taken from the bundle"), "{text}");
    assert!(
        text.contains("bundle: every step that ran holds") && !text.contains("unconfirmed"),
        "{text}"
    );
}

#[test]
fn redacted_bundle_prints_a_line_for_each_skipped_step() {
    let dir = spec_dir().join("redacted");
    let e = Env::new();
    let keys = vec![
        std::fs::read_to_string(dir.join("keys.txt"))
            .unwrap()
            .trim()
            .to_string(),
    ];
    let out = check(&e, &dir.join("bundle"), &keys, &[]);
    let text = stdout(&out);
    assert_eq!(out.status.code(), Some(0), "{text}");
    assert!(
        text.contains(
            "redacted bundle: receipts not present; signatures, citations and rebuild not checked"
        ),
        "{text}"
    );
    for (n, name) in [(1, "signatures"), (3, "citations"), (4, "rebuild")] {
        assert!(
            text.contains(&format!("step {n} {name}: skipped, ")),
            "{text}"
        );
    }
    assert!(text.contains("step 2 inclusion: ok"), "{text}");
}

#[test]
fn retired_key_alone_does_not_cover_both_signers() {
    let dir = spec_dir().join("retired-key");
    let e = Env::new();
    let keys: Vec<String> = std::fs::read_to_string(dir.join("keys.txt"))
        .unwrap()
        .lines()
        .map(String::from)
        .collect();
    assert_eq!(keys.len(), 2);
    for one in &keys {
        let (v, code) = check_json(&e, &dir.join("bundle"), std::slice::from_ref(one));
        assert_eq!(v["result"], "failed", "{v}");
        assert_eq!(code, Some(4));
        assert_eq!(v["steps"][0]["status"], "failed", "{v}");
        assert!(
            v["steps"][0]["detail"]
                .as_str()
                .unwrap()
                .contains("is not trusted"),
            "{v}"
        );
    }
}

#[test]
fn json_has_the_w8_shape_and_nothing_else() {
    let e = Env::new();
    let (v, _) = check_json(&e, &spec_dir().join("own-key/bundle"), &[]);
    let mut names: Vec<&str> = v.as_object().unwrap().keys().map(String::as_str).collect();
    names.sort_unstable();
    assert_eq!(
        names,
        [
            "bundle",
            "carried",
            "checkpoint",
            "result",
            "steps",
            "trust",
            "uncovered_tail",
            "verified_at"
        ]
    );
    assert!(v["verified_at"].as_str().unwrap().ends_with('Z'));
    assert_eq!(v["trust"]["source"], "bundle");
    assert_eq!(v["trust"]["independent"], false);
    let cp = &v["checkpoint"];
    assert!(cp["origin"].is_string() && cp["size"].is_u64() && cp["root"].is_string());
    let steps = v["steps"].as_array().unwrap();
    assert_eq!(steps.len(), 4);
    for (i, s) in steps.iter().enumerate() {
        assert_eq!(s["n"], i as u64 + 1);
        assert!(s["name"].is_string() && s["detail"].is_string());
    }
    assert!(v["uncovered_tail"].is_array());
    assert!(v["carried"].as_str().unwrap().contains("input.entries"));
    // Not a directory: a usage error and no object.
    let out = check(&e, &e.root().join("nowhere"), &[], &["--json"]);
    assert_eq!(out.status.code(), Some(64));
    assert_eq!(stdout(&out), "");
}

#[test]
fn require_key_without_check_bundle_is_a_usage_error() {
    let e = Env::new();
    let out = e.run(e.root().as_path(), &["lineage", "--require-key"], None);
    assert_eq!(out.status.code(), Some(64));
}

/// A copy of the own-key bundle under a temporary directory, with `edit` applied to its receipts.jsonl.
fn with_edited_receipts(
    edit: impl FnOnce(String) -> String,
) -> (tempfile::TempDir, std::path::PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let dst = tmp.path().join("bundle");
    std::fs::create_dir_all(&dst).unwrap();
    for f in std::fs::read_dir(spec_dir().join("own-key/bundle")).unwrap() {
        let f = f.unwrap();
        if f.file_type().unwrap().is_file() {
            std::fs::copy(f.path(), dst.join(f.file_name())).unwrap();
        }
    }
    let r = dst.join("receipts.jsonl");
    std::fs::write(&r, edit(std::fs::read_to_string(&r).unwrap())).unwrap();
    (tmp, dst)
}

#[test]
fn a_second_line_for_an_index_and_a_line_no_proof_cites_fail_step_two() {
    let e = Env::new();
    // The first line again: two lines claim one index.
    let (_t, dup) =
        with_edited_receipts(|s| format!("{}{}", s, s.lines().next().unwrap().to_string() + "\n"));
    let (v, code) = check_json(&e, &dup, &[]);
    assert_eq!(code, Some(4), "{v}");
    assert_eq!(v["steps"][1]["status"], "failed", "{v}");
    assert!(
        v["steps"][1]["detail"]
            .as_str()
            .unwrap()
            .contains("a second line claims"),
        "{v}"
    );
    // A line with no index of its own and none left to take.
    let (_t2, junk) = with_edited_receipts(|s| format!("{s}not a receipt\n"));
    let (v, code) = check_json(&e, &junk, &[]);
    assert_eq!(code, Some(4), "{v}");
    assert_eq!(v["steps"][1]["status"], "failed", "{v}");
    // CRLF line endings hash the same bytes in both steps.
    let (_t3, crlf) = with_edited_receipts(|s| s.replace('\n', "\r\n"));
    let (v, _) = check_json(&e, &crlf, &[]);
    assert_eq!(v["steps"][1]["status"], "ok", "{v}");
}
