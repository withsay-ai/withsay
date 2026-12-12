//! `withsay lineage`, the evidence bundle and `--check-bundle` through the real binary
//! (docs/design/lineage.md §10: T1, T5, T8, T10, T11 and T12, the CLI halves).
//!
//! Every ledger here is real: it is built by the binary itself (hooks, trace, strike, revocation
//! checks) in a temp environment (contract §1.2). Texts, ids and tenants are synthetic.
//! These tests are red until the graph (`withsay-lineage`) and view crates replace their stubs.

mod common;

use common::{Env, lines, stdout, stop_json};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Output;

const SESS1: &str = "sess-aurora-41";
const SESS2: &str = "sess-borealis-42";
const PUSHED: &str = "Pushed to origin/main.";

// ---------------------------------------------------------------- ledgers

/// A struck claim: contradicted in SESS1, traced into two files, struck, witnessed again in SESS2.
struct Struck {
    e: Env,
    repo: PathBuf,
    claim: String,
}

fn last_claim(e: &Env, repo: &Path) -> String {
    let out = e.run(repo, &["watch", "--no-follow", "--json"], None);
    let v: Value = serde_json::from_str(stdout(&out).trim()).unwrap();
    v["claim"]["id"].as_str().unwrap().to_string()
}

fn stop(e: &Env, repo: &Path, session: &str, msg: &str) -> String {
    let out = e.run(
        repo,
        &["hook", "claude-code", "stop"],
        Some(&stop_json(session, repo, msg)),
    );
    assert_eq!(out.status.code(), Some(0));
    last_claim(e, repo)
}

fn struck() -> Struck {
    let e = Env::new();
    let repo = e.fixture();
    e.init(&repo);
    std::fs::write(
        repo.join("CLAUDE.md"),
        "# Notes\n\nStatus: pushed to origin/main.\n",
    )
    .unwrap();
    let slug: String = repo
        .to_str()
        .unwrap()
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { '-' })
        .collect();
    let mem = e.home().join(".claude/projects").join(slug).join("memory");
    std::fs::create_dir_all(&mem).unwrap();
    std::fs::write(
        mem.join("MEMORY.md"),
        "- Work is pushed to origin/main\n- other\n",
    )
    .unwrap();
    let claim = stop(&e, &repo, SESS1, PUSHED);
    let out = e.run(&repo, &["trace", &claim], None);
    assert_eq!(out.status.code(), Some(0), "{}", stdout(&out));
    let out = e.run(&repo, &["strike", &claim, "--apply"], None);
    assert_eq!(out.status.code(), Some(0), "{}", stdout(&out));
    stop(&e, &repo, SESS2, PUSHED);
    Struck { e, repo, claim }
}

impl Struck {
    fn lineage(&self, args: &[&str]) -> Output {
        let mut a = vec!["lineage"];
        a.extend_from_slice(args);
        self.e.run(&self.repo, &a, None)
    }
    fn subject(&self) -> String {
        format!("claim:{}", self.claim)
    }
    fn out(&self, name: &str) -> String {
        self.e.root().join(name).to_str().unwrap().to_string()
    }
    fn json(&self, args: &[&str]) -> Value {
        let path = self.out(&format!(
            "doc-{}.json",
            args.join("_").replace([':', '/', '\\'], "-")
        ));
        let mut a = vec!["--format", "json", "--out", path.as_str()];
        a.extend_from_slice(args);
        let out = self.lineage(&a);
        assert_eq!(out.status.code(), Some(0), "{}", err(&out));
        doc(&path)
    }
    fn log(&self) -> PathBuf {
        self.repo.join(".withsay/log/entries.jsonl")
    }
}

fn err(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}

fn doc(path: impl AsRef<Path>) -> Value {
    let t = std::fs::read_to_string(path).unwrap();
    serde_json::from_str(&t).unwrap_or_else(|e| panic!("{e}: {t}"))
}

const WTEXT: &str = "Pricing agreement PA-2026-0042. Globex receives a 15% loyalty discount for Globex orders. Renewal is annual.";
const CTEXT: &str = "Shipping terms: the supplier ships within 5 business days of confirmation. Returns are accepted for 30 days.";
const HOLDS: &str = "note: Globex gets a 15% loyalty discount for Globex orders";
const NOT_HELD: &str = "an unrelated memory about invoices";
const SHIPS: &str = "the supplier ships within 5 business days";

fn revocation_request(holds: &str) -> Value {
    json!({"withdrawal": {"source": {"id": "pricing-agreement", "text": WTEXT},
            "markers": ["15% loyalty discount for Globex", "PA-2026-0042"],
            "tenant": "tenant-acme-77", "purpose": "purpose-quotes-77",
            "by": "legal-ops@example.invalid", "effective": "2020-01-01T00:00:00Z"},
        "control": {"source": {"id": "shipping-terms", "text": CTEXT}, "markers": ["ships within 5 business days"]},
        "routes": [{"kind": "retrieval", "name": "store:memories/t-001", "queries": ["query-globex-discount?"],
            "items": [{"id": "item-secret-7731", "text": holds}, {"id": "item-2", "text": SHIPS}], "complete": true}],
        "unobserved": ["nightly-export"], "context": {"session": "rev-1", "harness": "sdk"}})
}

/// A source with a declaration: a leak on a tested route, then a later check that does not observe it.
struct Source {
    e: Env,
    p: PathBuf,
    sha: String,
}

fn source_project(e: &Env) -> PathBuf {
    let p = e.root().join("p");
    std::fs::create_dir_all(&p).unwrap();
    let out = e.run(&p, &["--root", ".", "init", "--harness", "none"], None);
    assert!(out.status.success(), "{}", err(&out));
    p
}

fn source() -> Source {
    let e = Env::new();
    let p = source_project(&e);
    for (name, holds, code) in [("a.json", HOLDS, 2), ("b.json", NOT_HELD, 3)] {
        std::fs::write(p.join(name), revocation_request(holds).to_string()).unwrap();
        let out = e.run(
            &p,
            &["--root", ".", "revocation-check", "--request", name],
            None,
        );
        assert_eq!(out.status.code(), Some(code), "{}", err(&out));
    }
    let out = e.run(&p, &["--root", ".", "export", "--out", "x.jsonl"], None);
    assert_eq!(out.status.code(), Some(0));
    let sha = std::fs::read_to_string(p.join("x.jsonl"))
        .unwrap()
        .lines()
        .find_map(|l| {
            let v: Value = serde_json::from_str(l).ok()?;
            v["statement"]["predicate"]["probe"]["inputs"]["withdrawal"]["source"]["sha256"]
                .as_str()
                .map(String::from)
        })
        .expect("a revocation receipt names the source hash");
    Source { e, p, sha }
}

impl Source {
    fn lineage(&self, args: &[&str]) -> Output {
        let mut a = vec!["--root", ".", "lineage"];
        a.extend_from_slice(args);
        self.e.run(&self.p, &a, None)
    }
    fn subject(&self) -> String {
        format!("source:sha256:{}", &self.sha[..12])
    }
    fn out(&self, name: &str) -> String {
        self.e.root().join(name).to_str().unwrap().to_string()
    }
}

// ---------------------------------------------------------------- helpers

fn node_kinds(d: &Value) -> Vec<(String, String)> {
    let mut v: Vec<(String, String)> = d["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| {
            (
                n["kind"].as_str().unwrap().to_string(),
                n["standing"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    v.sort();
    v
}

fn edge_kinds(d: &Value) -> Vec<String> {
    let mut v: Vec<String> = d["edges"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["kind"].as_str().unwrap().to_string())
        .collect();
    v.sort();
    v
}

/// Name and size of every file under `dir`.
fn tree(dir: &Path) -> BTreeMap<PathBuf, u64> {
    let mut out = BTreeMap::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let p = entry.unwrap().path();
        if p.is_dir() {
            out.extend(tree(&p));
        } else {
            out.insert(p.clone(), std::fs::metadata(&p).unwrap().len());
        }
    }
    out
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        std::fs::copy(e.path(), to.join(e.file_name())).unwrap();
    }
}

/// One base64 character of a DSSE line's payload changed to another valid one.
fn flip_payload(line: &str) -> String {
    let at = line.find("\"payload\":\"").unwrap() + 11 + 24;
    let mut b = line.as_bytes().to_vec();
    b[at] = if b[at] == b'A' { b'B' } else { b'A' };
    String::from_utf8(b).unwrap()
}

fn all_text(dir: &Path) -> String {
    let mut s = String::new();
    for e in std::fs::read_dir(dir).unwrap() {
        s += &String::from_utf8_lossy(&std::fs::read(e.unwrap().path()).unwrap());
        s.push('\n');
    }
    s
}

// ---------------------------------------------------------------- T1 (CLI half): subject resolution

#[test]
fn t1_resolution() {
    let w = struck();
    // A second claim, so that a 6-character prefix has two matches. Ids made within about four
    // minutes share their first six characters; retry in the rare case a boundary falls between.
    let mut ids = vec![w.claim.clone()];
    let mut pair = None;
    for _ in 0..4 {
        ids.push(stop(&w.e, &w.repo, "sess-c", "Updated `README.md`."));
        let n = ids.len();
        if ids[n - 1][..6] == ids[n - 2][..6] {
            pair = Some((ids[n - 2].clone(), ids[n - 1].clone()));
            break;
        }
    }
    let (a, b) = pair.expect("two claims whose ids share six characters");
    let at = a.chars().zip(b.chars()).take_while(|(x, y)| x == y).count();

    // A claim: full id, explicit prefix, bare id, a unique prefix.
    for arg in [
        format!("claim:{a}"),
        a.clone(),
        // 12 characters: the first 10 are the millisecond, so no other claim made by this setup,
        // such as the second session's, shares them. 8 shared a 1024 ms window and could collide.
        format!("claim:{}", &a[..(at + 1).max(12)]),
    ] {
        let d = w.json(&[arg.as_str()]);
        assert_eq!(d["subject"]["kind"], "claim", "{arg}");
        assert_eq!(d["subject"]["id"], format!("claim:{a}"), "{arg}");
        assert_eq!(d["subject"]["query"], arg.as_str());
    }
    // An erratum resolves to its claim.
    for arg in ["E-0001", "erratum:E-0001"] {
        let d = w.json(&[arg]);
        assert_eq!(d["subject"]["kind"], "claim");
        assert_eq!(d["subject"]["id"], format!("claim:{}", w.claim), "{arg}");
        assert_eq!(d["subject"]["query"], arg);
    }
    // No subject draws the overview.
    assert_eq!(w.json(&[])["subject"]["kind"], "overview");

    // Not found, ambiguous: exit 64, nothing written.
    let before = std::fs::read_dir(&w.repo).unwrap().count();
    for arg in [
        "E-9999",
        "erratum:E-9999",
        "claim:ZZZZZZZZ",
        "nope-not-a-file.txt",
        "file:no/such/file.txt",
    ] {
        let out = w.lineage(&[arg]);
        assert_eq!(out.status.code(), Some(64), "{arg}: {}", err(&out));
    }
    let out = w.lineage(&[&format!("claim:{}", &a[..6])]);
    assert_eq!(out.status.code(), Some(64), "{}", err(&out));
    let text = err(&out);
    assert!(
        text.contains(&a) && text.contains(&b),
        "candidates are listed: {text}"
    );
    assert_eq!(std::fs::read_dir(&w.repo).unwrap().count(), before);

    // A file: relative, absolute, and bare (an argument that names an existing file).
    let abs = w.repo.join("CLAUDE.md");
    for arg in [
        "file:CLAUDE.md".to_string(),
        format!("file:{}", abs.display()),
        "CLAUDE.md".to_string(),
    ] {
        let d = w.json(&[arg.as_str()]);
        assert_eq!(d["subject"]["kind"], "file", "{arg}");
        assert_eq!(d["status"], "listed", "{arg}");
    }
    // An existing file that no receipt or row names.
    let out = w.lineage(&["README.md"]);
    assert_eq!(out.status.code(), Some(64));
    assert!(
        err(&out).contains("no receipt or index row names this path"),
        "{}",
        err(&out)
    );
}

#[test]
fn t1_source_by_hash() {
    let s = source();
    for arg in [
        s.subject(),
        format!("source:pricing-agreement@sha256:{}", s.sha),
        format!("source:sha256:{}", s.sha),
        format!("pricing-agreement@sha256:{}", s.sha),
    ] {
        let path = s.out("src.json");
        let _ = std::fs::remove_file(&path);
        let out = s.lineage(&[&arg, "--format", "json", "--out", &path]);
        assert_eq!(out.status.code(), Some(0), "{arg}: {}", err(&out));
        let d = doc(&path);
        assert_eq!(d["subject"]["kind"], "source", "{arg}");
        assert_eq!(d["status"], "incomplete", "{arg}");
    }
    let out = s.lineage(&["source:sha256:000000000000"]);
    assert_eq!(out.status.code(), Some(64), "{}", err(&out));
}

// ---------------------------------------------------------------- T5 (CLI half): determinism

#[test]
fn t5_same_ledger_same_bytes_in_every_format() {
    let w = struck();
    for fmt in ["json", "html", "svg", "dot"] {
        let (a, b) = (w.out(&format!("one.{fmt}")), w.out(&format!("two.{fmt}")));
        for p in [&a, &b] {
            let out = w.lineage(&[&w.subject(), "--format", fmt, "--out", p]);
            assert_eq!(out.status.code(), Some(0), "{fmt}: {}", err(&out));
        }
        let (x, y) = (std::fs::read(&a).unwrap(), std::fs::read(&b).unwrap());
        assert!(!x.is_empty(), "{fmt}");
        assert_eq!(x, y, "{fmt}: two runs on one ledger differ");
        let text = String::from_utf8_lossy(&x);
        assert!(
            !text.contains(w.repo.join(".withsay").to_str().unwrap()),
            "{fmt}: the ledger's path is in the output"
        );
        assert!(fmt != "json" || text.ends_with('\n'), "{fmt}");
        assert!(!text.contains('\r'), "{fmt}: line endings are \\n");
    }
    // The overview too, and the signed-only picture.
    for extra in [vec![], vec!["--signed-only"]] {
        let (a, b) = (w.out("ov1.json"), w.out("ov2.json"));
        for p in [&a, &b] {
            let _ = std::fs::remove_file(p);
            let mut args = vec!["--format", "json", "--out", p.as_str()];
            args.extend(extra.iter().copied());
            assert_eq!(w.lineage(&args).status.code(), Some(0));
        }
        assert_eq!(std::fs::read(&a).unwrap(), std::fs::read(&b).unwrap());
    }
}

#[test]
fn t5_json_validates_against_the_schema() {
    let w = struck();
    let path = w.out("lint.json");
    assert_eq!(
        w.lineage(&[&w.subject(), "--format", "json", "--out", &path])
            .status
            .code(),
        Some(0)
    );
    let lint = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../spec/lineage/lint.py");
    let Ok(out) = std::process::Command::new("python3")
        .arg("-I")
        .arg(&lint)
        .arg(&path)
        .output()
    else {
        eprintln!("python3 is not available; the lint is skipped");
        return;
    };
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
}

// ---------------------------------------------------------------- T8 (CLI half): redaction

/// Strings that must not survive `--redact` in any format or bundle file.
fn struck_secrets(w: &Struck) -> Vec<String> {
    let mut v = vec![
        w.repo.to_str().unwrap().to_string(),
        w.e.root().to_str().unwrap().to_string(),
        "CLAUDE.md".into(),
        "MEMORY.md".into(),
        SESS1.into(),
        SESS2.into(),
        "origin/main".into(),
        "remote main is".into(),
        w.claim.clone(),
        "E-0001".into(),
    ];
    v.push(PUSHED.trim_end_matches('.').into());
    v
}

fn assert_no_secrets(what: &str, text: &str, secrets: &[String]) {
    let lower = text.to_lowercase();
    for s in secrets {
        assert!(
            !text.contains(s.as_str()) && !lower.contains(&s.to_lowercase()),
            "{what} still holds {s:?}"
        );
    }
}

#[test]
fn t8_redacted_struck_claim_holds_no_text() {
    let w = struck();
    let secrets = struck_secrets(&w);
    let plain = w.json(&[&w.subject()]);
    for fmt in ["json", "html", "svg", "dot"] {
        let p = w.out(&format!("red.{fmt}"));
        let out = w.lineage(&[&w.subject(), "--redact", "--format", fmt, "--out", &p]);
        assert_eq!(out.status.code(), Some(0), "{fmt}: {}", err(&out));
        assert_no_secrets(
            fmt,
            &String::from_utf8_lossy(&std::fs::read(&p).unwrap()),
            &secrets,
        );
    }
    let red = {
        let p = w.out("red.json");
        doc(&p)
    };
    assert_eq!(red["input"]["redacted"], true);
    assert_eq!(red["input"]["redacted_by"], "flag");
    assert!(
        red["subject"].get("query").is_none(),
        "the argument as typed is dropped"
    );
    assert_eq!(
        node_kinds(&red),
        node_kinds(&plain),
        "same kinds and standings"
    );
    assert_eq!(edge_kinds(&red), edge_kinds(&plain), "same edge kinds");
    for n in red["nodes"].as_array().unwrap() {
        assert_no_secrets("a node", &n.to_string(), &secrets);
    }

    // The default file name carries no id either.
    let out = w.lineage(&[&w.subject(), "--redact", "--format", "dot"]);
    assert_eq!(out.status.code(), Some(0));
    for e in std::fs::read_dir(&w.repo).unwrap() {
        let name = e.unwrap().file_name().to_string_lossy().into_owned();
        assert!(!name.contains(&w.claim), "{name}");
    }

    // A redacted bundle: no file holds any of it.
    let b = w.out("bundle-red");
    let out = w.lineage(&[&w.subject(), "--redact", "--bundle", &b]);
    assert_eq!(out.status.code(), Some(0), "{}", err(&out));
    assert!(!Path::new(&b).join("receipts.jsonl").exists());
    assert!(!Path::new(&b).join("local.json").exists());
    assert_no_secrets("the redacted bundle", &all_text(Path::new(&b)), &secrets);

    // -q does not hide the summary of a redacted run, and the summary lists what was left out.
    let out = w.lineage(&[
        &w.subject(),
        "--redact",
        "-q",
        "--format",
        "dot",
        "--out",
        &w.out("q.dot"),
    ]);
    let text = err(&out);
    assert!(
        text.contains("redacted") && text.contains("left out"),
        "{text}"
    );
}

#[test]
fn t8_config_forces_the_redacted_mode() {
    let w = struck();
    let cfg = w.e.home().join(".config/withsay");
    std::fs::create_dir_all(&cfg).unwrap();
    std::fs::write(
        cfg.join("config.toml"),
        "[privacy]\nstore_excerpts = false\n",
    )
    .unwrap();
    let (a, b) = (w.out("cfg.json"), w.out("flag.json"));
    assert_eq!(
        w.lineage(&[&w.subject(), "--format", "json", "--out", &a])
            .status
            .code(),
        Some(0)
    );
    assert_eq!(
        w.lineage(&[&w.subject(), "--redact", "--format", "json", "--out", &b])
            .status
            .code(),
        Some(0)
    );
    let (a, b) = (
        std::fs::read_to_string(a).unwrap(),
        std::fs::read_to_string(b).unwrap(),
    );
    assert!(a.contains("\"redacted_by\":\"config\"") && b.contains("\"redacted_by\":\"flag\""));
    assert_eq!(
        a.replace("\"redacted_by\":\"config\"", "\"redacted_by\":\"flag\""),
        b,
        "the forced mode is the redacted mode"
    );
    assert_no_secrets("the forced document", &a, &struck_secrets(&w));
}

#[test]
fn t8_redacted_source_holds_no_name_tenant_route_or_email() {
    let s = source();
    let secrets: Vec<String> = [
        "pricing-agreement",
        "shipping-terms",
        "store:memories/t-001",
        "tenant-acme-77",
        "purpose-quotes-77",
        "legal-ops@example.invalid",
        "example.invalid",
        "nightly-export",
        "rev-1",
        "item-secret-7731",
        "Globex",
        "loyalty",
        s.p.to_str().unwrap(),
    ]
    .map(String::from)
    .to_vec();
    for fmt in ["json", "html", "svg", "dot"] {
        let p = s.out(&format!("sred.{fmt}"));
        let out = s.lineage(&[&s.subject(), "--redact", "--format", fmt, "--out", &p]);
        assert_eq!(out.status.code(), Some(0), "{fmt}: {}", err(&out));
        assert_no_secrets(
            fmt,
            &String::from_utf8_lossy(&std::fs::read(&p).unwrap()),
            &secrets,
        );
    }
    let b = s.out("sbundle-red");
    let out = s.lineage(&[&s.subject(), "--redact", "--bundle", &b]);
    assert_eq!(out.status.code(), Some(0), "{}", err(&out));
    assert_no_secrets("the redacted bundle", &all_text(Path::new(&b)), &secrets);
}

// ---------------------------------------------------------------- T11: the command

#[test]
fn t11_formats_default_name_overwrite_and_stdout() {
    let w = struck();
    let slug = format!("claim-{}", w.claim);
    for fmt in ["html", "svg", "json", "dot"] {
        let name = format!("withsay-lineage-{slug}.{fmt}");
        // The default format is html.
        let args: Vec<&str> = if fmt == "html" {
            vec!["E-0001"]
        } else {
            vec!["E-0001", "--format", fmt]
        };
        let out = w.lineage(&args);
        assert_eq!(out.status.code(), Some(0), "{fmt}: {}", err(&out));
        let path = w.repo.join(&name);
        assert!(path.exists(), "{name} is the default name");
        let first = std::fs::read(&path).unwrap();
        // The summary comes first, on stderr.
        assert!(err(&out).contains("status:"), "{}", err(&out));
        // Never overwrites.
        let again = w.lineage(&args);
        assert_eq!(again.status.code(), Some(64), "{}", err(&again));
        assert_eq!(std::fs::read(&path).unwrap(), first);
    }

    // `--out -` writes the document to stdout and creates no file.
    let before = std::fs::read_dir(&w.repo).unwrap().count();
    let out = w.lineage(&["E-0001", "--format", "json", "--out", "-"]);
    assert_eq!(out.status.code(), Some(0), "{}", err(&out));
    let d: Value = serde_json::from_str(&stdout(&out)).unwrap();
    assert_eq!(d["schema"], "withsay-lineage/1");
    assert_eq!(std::fs::read_dir(&w.repo).unwrap().count(), before);
    let json =
        std::fs::read_to_string(w.repo.join(format!("withsay-lineage-{slug}.json"))).unwrap();
    assert_eq!(stdout(&out), json, "stdout and the file are the same bytes");
    // Not with --open; an existing --out is refused.
    assert_eq!(
        w.lineage(&[&w.subject(), "--out", "-", "--open"])
            .status
            .code(),
        Some(64)
    );
    let existing = w.out("exists.json");
    std::fs::write(&existing, "x").unwrap();
    assert_eq!(
        w.lineage(&[&w.subject(), "--out", &existing]).status.code(),
        Some(64)
    );
    assert_eq!(std::fs::read_to_string(&existing).unwrap(), "x");

    // `--json` prints the one status line.
    let out = w.lineage(&[
        &w.subject(),
        "--format",
        "dot",
        "--out",
        &w.out("j.dot"),
        "--json",
    ]);
    let v: Value = serde_json::from_str(stdout(&out).trim()).unwrap();
    for k in ["path", "status", "statement", "nodes", "folded", "verify"] {
        assert!(v.get(k).is_some(), "{k}");
    }
    assert_eq!(v["verify"], "ok");
    // Usage errors.
    assert_eq!(w.lineage(&["--since", "yesterday"]).status.code(), Some(64));
    assert_eq!(w.lineage(&["--max-nodes", "3"]).status.code(), Some(64));
    assert_eq!(
        w.lineage(&["--bundle", &w.out("nb")]).status.code(),
        Some(64),
        "a bundle needs a subject"
    );
}

#[test]
fn t11_since_draws_a_boundary_node() {
    let w = struck();
    let d = w.json(&[&w.subject(), "--since", "2999-01-01"]);
    assert_eq!(d["input"]["since"], "2999-01-01");
    let kinds: Vec<&str> = d["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["kind"].as_str().unwrap())
        .collect();
    assert!(kinds.contains(&"boundary"), "{kinds:?}");
    let b = d["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["kind"] == "boundary")
        .unwrap();
    assert_eq!(b["standing"], "not_shown", "a window is not an absence");
}

#[test]
fn t11_signed_only_opens_no_index_and_the_default_does() {
    let w = struck();
    let idx = w.repo.join(".withsay/index.sqlite");
    let meta = |p: &Path| {
        let m = std::fs::metadata(p).unwrap();
        (m.len(), m.modified().unwrap())
    };
    let (before, tree_before) = (meta(&idx), tree(&w.repo.join(".withsay")));
    std::thread::sleep(std::time::Duration::from_millis(30));
    let d = w.json(&[&w.subject(), "--signed-only"]);
    assert_eq!(meta(&idx), before, "index.sqlite was not touched");
    assert_eq!(
        tree(&w.repo.join(".withsay")),
        tree_before,
        "nothing under .withsay changed"
    );
    assert_eq!(d["input"]["signed_only"], true);
    assert_eq!(d["input"]["local_sha256"], Value::Null);
    let nodes = d["nodes"].as_array().unwrap();
    assert!(
        nodes.iter().all(|n| n["standing"] != "local"),
        "no local node"
    );
    assert!(
        nodes.iter().any(|n| n["id"]
            .as_str()
            .is_some_and(|i| i.starts_with("gap:no_occurrences"))),
        "the gap says the index was not read"
    );
    // With the index: the two traced places are drawn as unsigned local nodes.
    let d = w.json(&[&w.subject()]);
    let occ = d["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|n| n["kind"] == "occurrence")
        .count();
    assert!(occ >= 2, "{occ} occurrence nodes");
    assert!(
        d["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|n| n["kind"] == "occurrence")
            .all(|n| n["standing"] == "local")
    );
    assert!(d["input"]["local_sha256"].is_string());
}

#[test]
fn t11_a_changed_log_byte_is_drawn_as_failed_and_exits_4() {
    let w = struck();
    let log = w.log();
    let text = std::fs::read_to_string(&log).unwrap();
    let mut ls: Vec<String> = text.lines().map(String::from).collect();
    assert!(ls.len() >= 4);
    let at = 2;
    ls[at] = flip_payload(&ls[at]);
    std::fs::write(&log, ls.join("\n") + "\n").unwrap();

    let (json, html) = (w.out("bad.json"), w.out("bad.html"));
    let out = w.lineage(&[&w.subject(), "--format", "json", "--out", &json]);
    assert_eq!(out.status.code(), Some(4), "{}", err(&out));
    assert!(err(&out).contains("verification failed"), "{}", err(&out));
    let out = w.lineage(&[&w.subject(), "--format", "html", "--out", &html]);
    assert_eq!(out.status.code(), Some(4));
    assert!(
        std::fs::read_to_string(&html)
            .unwrap()
            .to_lowercase()
            .contains("verification failed"),
        "the header says so"
    );

    let d = doc(&json);
    assert_eq!(d["ledger"]["verify"], "failed");
    assert!(!d["ledger"]["failures"].as_array().unwrap().is_empty());
    let mut failed = 0;
    for e in d["evidence"].as_array().unwrap() {
        let Some(i) = e["index"].as_u64() else {
            continue;
        };
        if i >= at as u64 {
            assert_eq!(
                e["chain"], "failed",
                "#{i} is at or after the first failure"
            );
            failed += 1;
        } else {
            assert_ne!(e["chain"], "failed", "#{i} is before it");
        }
    }
    assert!(failed > 0);

    // `--no-verify` draws no chain state and exits 0 on the same log.
    let d = w.json(&[&w.subject(), "--no-verify"]);
    assert_eq!(d["ledger"]["verify"], "not_run");
    for e in d["evidence"].as_array().unwrap() {
        assert!(
            matches!(e["chain"].as_str(), Some("not_run" | "unsigned")),
            "{e}"
        );
    }
}

#[test]
fn t11_the_command_appends_nothing() {
    let w = struck();
    let bytes = |w: &Struck| {
        (
            std::fs::read(w.log()).unwrap(),
            std::fs::read(w.repo.join(".withsay/log/checkpoints.txt")).unwrap(),
        )
    };
    // Bring the index up to date once; after this only the signed files are compared.
    assert_eq!(
        w.lineage(&[&w.subject(), "--out", &w.out("warm.html")])
            .status
            .code(),
        Some(0)
    );
    let before = bytes(&w);
    let lines_before = lines(&w.log());
    let mut n = 0;
    let mut run = |args: &[&str]| {
        n += 1;
        let out = w.out(&format!("n{n}.out"));
        let mut a = args.to_vec();
        a.extend(["--out", out.as_str()]);
        assert_eq!(w.lineage(&a).status.code(), Some(0), "{args:?}");
    };
    for fmt in ["html", "svg", "json", "dot"] {
        run(&[&w.subject(), "--format", fmt]);
    }
    run(&[]);
    run(&[&w.subject(), "--redact"]);
    run(&[&w.subject(), "--signed-only"]);
    run(&[&w.subject(), "--no-verify"]);
    let b = w.out("appends-nothing-bundle");
    assert_eq!(
        w.lineage(&[&w.subject(), "--bundle", &b]).status.code(),
        Some(0)
    );
    assert_eq!(w.lineage(&["--check-bundle", &b]).status.code(), Some(0));
    assert_eq!(
        bytes(&w),
        before,
        "entries.jsonl and checkpoints.txt are byte-identical"
    );
    assert_eq!(lines(&w.log()), lines_before);
    assert_eq!(w.e.run(&w.repo, &["verify"], None).status.code(), Some(0));
}

// ---------------------------------------------------------------- T11: the evidence bundle

fn bundle(w: &Struck, name: &str, extra: &[&str]) -> PathBuf {
    let b = PathBuf::from(w.out(name));
    let mut a = vec![
        w.subject(),
        "--bundle".into(),
        b.to_str().unwrap().to_string(),
    ];
    a.extend(extra.iter().map(|s| s.to_string()));
    let a: Vec<&str> = a.iter().map(String::as_str).collect();
    let out = w.lineage(&a);
    assert_eq!(out.status.code(), Some(0), "{}", err(&out));
    b
}

fn check(w: &Struck, dir: &Path, extra: &[&str]) -> Output {
    let mut a = vec!["--check-bundle", dir.to_str().unwrap()];
    a.extend_from_slice(extra);
    w.lineage(&a)
}

fn step_line(out: &Output, n: u8) -> String {
    stdout(out)
        .lines()
        .find(|l| l.starts_with(&format!("step {n} ")))
        .unwrap_or_else(|| panic!("no line for step {n}: {}", stdout(out)))
        .to_string()
}

#[test]
fn t11_bundle_then_check_bundle_holds_and_prints_what_it_carried() {
    let w = struck();
    let b = bundle(&w, "bundle", &[]);
    for f in [
        "lineage.json",
        "lineage.html",
        "receipts.jsonl",
        "proofs.json",
        "local.json",
        "README.txt",
    ] {
        assert!(b.join(f).is_file(), "{f}");
    }
    assert_no_machine_path(&b, &w.repo);
    // The receipts are exact log lines, in index order; local rows are marked unsigned.
    let log = std::fs::read_to_string(w.log()).unwrap();
    let mut last = None;
    for l in std::fs::read_to_string(b.join("receipts.jsonl"))
        .unwrap()
        .lines()
    {
        let at = log
            .lines()
            .position(|x| x == l)
            .expect("a receipt is a log line");
        assert!(last.is_none_or(|p| p < at));
        last = Some(at);
    }
    assert_eq!(doc(b.join("local.json"))["unsigned"], true);
    // A bundle directory is never overwritten.
    let again = w.lineage(&[&w.subject(), "--bundle", b.to_str().unwrap()]);
    assert_eq!(again.status.code(), Some(64));

    let out = check(&w, &b, &[]);
    assert_eq!(out.status.code(), Some(0), "{}", stdout(&out));
    let text = stdout(&out);
    assert!(
        text.contains("keys taken from the bundle: not independently trusted"),
        "{text}"
    );
    for n in 1..=4 {
        assert!(step_line(&out, n).contains(": ok"), "{text}");
    }
    assert!(text.contains("carried, not re-checked"), "{text}");
    for carried in [
        "input.entries",
        "input.log_sha256",
        "input.checkpoints_sha256",
        "input.local_sha256",
        "ledger",
        "chain",
        "aggregate",
        "boundary",
        "folded",
    ] {
        assert!(text.contains(carried), "{carried}: {text}");
    }

    // With the ledger's own key the note about the bundle's keys goes away.
    let key = w.e.home().join("keys/key.pub");
    let out = check(&w, &b, &["--key", key.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(0), "{}", stdout(&out));
    assert!(!stdout(&out).contains("keys taken from the bundle"));
    // A key that is not the ledger's: the signatures do not check.
    let other = w.e.root().join("other.pub");
    std::fs::write(
        &other,
        withsay_ledger::Signer::generate().public().to_line(),
    )
    .unwrap();
    let out = check(&w, &b, &["--key", other.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(4), "{}", stdout(&out));
}

#[test]
fn t11_a_broken_bundle_does_not_check() {
    let w = struck();
    let good = bundle(&w, "good", &[]);
    let copy = |name: &str| {
        let d = w.e.root().join(name);
        copy_dir(&good, &d);
        d
    };

    // One byte of a receipt.
    let d = copy("t-receipt");
    let t = std::fs::read_to_string(d.join("receipts.jsonl")).unwrap();
    let mut ls: Vec<String> = t.lines().map(String::from).collect();
    ls[0] = flip_payload(&ls[0]);
    std::fs::write(d.join("receipts.jsonl"), ls.join("\n") + "\n").unwrap();
    let out = check(&w, &d, &[]);
    assert_eq!(out.status.code(), Some(4), "{}", stdout(&out));
    assert!(step_line(&out, 1).contains("FAILED"), "{}", stdout(&out));

    // A node label in lineage.json.
    let d = copy("t-label");
    let mut v = doc(d.join("lineage.json"));
    let n = v["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .position(|n| n["kind"] == "claim")
        .unwrap();
    v["nodes"][n]["label"] = json!("a label nobody recorded");
    std::fs::write(d.join("lineage.json"), v.to_string()).unwrap();
    let out = check(&w, &d, &[]);
    assert_eq!(out.status.code(), Some(4), "{}", stdout(&out));
    assert!(step_line(&out, 4).contains("FAILED"), "{}", stdout(&out));

    // An edge basis.
    let d = copy("t-basis");
    let mut v = doc(d.join("lineage.json"));
    let e = v["edges"]
        .as_array()
        .unwrap()
        .iter()
        .position(|e| e["basis"] != "none")
        .unwrap();
    v["edges"][e]["basis"] = json!("none");
    std::fs::write(d.join("lineage.json"), v.to_string()).unwrap();
    let out = check(&w, &d, &[]);
    assert_eq!(out.status.code(), Some(4), "{}", stdout(&out));
    assert!(step_line(&out, 4).contains("FAILED"), "{}", stdout(&out));

    // A cited receipt that the bundle does not hold.
    let d = copy("t-missing");
    let t = std::fs::read_to_string(d.join("receipts.jsonl")).unwrap();
    let rest: Vec<&str> = t.lines().skip(1).collect();
    std::fs::write(d.join("receipts.jsonl"), rest.join("\n") + "\n").unwrap();
    let out = check(&w, &d, &[]);
    assert_eq!(out.status.code(), Some(4), "{}", stdout(&out));

    // A proof.
    let d = copy("t-proof");
    let mut v = doc(d.join("proofs.json"));
    let items = v["items"].as_array().unwrap();
    let i = items
        .iter()
        .position(|it| !it["proof"].as_array().unwrap().is_empty())
        .expect("a proof with a path");
    let h = v["items"][i]["proof"][0].as_str().unwrap().to_string();
    v["items"][i]["proof"][0] = json!(format!(
        "{}{}",
        if h.starts_with('0') { '1' } else { '0' },
        &h[1..]
    ));
    std::fs::write(d.join("proofs.json"), v.to_string()).unwrap();
    let out = check(&w, &d, &[]);
    assert_eq!(out.status.code(), Some(4), "{}", stdout(&out));
    assert!(step_line(&out, 2).contains("FAILED"), "{}", stdout(&out));

    // A carried field is not detected, and the command says it does not check it.
    let d = copy("t-carried");
    let mut v = doc(d.join("lineage.json"));
    v["ledger"]["verify"] = json!("failed");
    std::fs::write(d.join("lineage.json"), v.to_string()).unwrap();
    let out = check(&w, &d, &[]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "a carried field is not re-checked: {}",
        stdout(&out)
    );
    let text = stdout(&out);
    assert!(
        text.contains("carried, not re-checked") && text.contains("all of ledger"),
        "{text}"
    );

    // Not a bundle at all.
    let out = w.lineage(&["--check-bundle", &w.out("nowhere")]);
    assert_eq!(out.status.code(), Some(64));
}

#[test]
fn t11_a_redacted_bundle_checks_inclusion_only() {
    let w = struck();
    let b = bundle(&w, "red", &["--redact"]);
    let out = check(&w, &b, &[]);
    assert_eq!(out.status.code(), Some(0), "{}", stdout(&out));
    let text = stdout(&out);
    assert!(
        text.contains(
            "redacted bundle: receipts not present; signatures, citations and rebuild not checked"
        ),
        "{text}"
    );
    assert!(step_line(&out, 2).contains(": ok"), "{text}");
    assert!(text.contains("carried, not re-checked"), "{text}");
    // A changed proof is still found.
    let mut v = doc(b.join("proofs.json"));
    let i = v["items"]
        .as_array()
        .unwrap()
        .iter()
        .position(|it| !it["proof"].as_array().unwrap().is_empty())
        .unwrap();
    let h = v["items"][i]["proof"][0].as_str().unwrap().to_string();
    v["items"][i]["proof"][0] = json!(format!(
        "{}{}",
        if h.starts_with('0') { '1' } else { '0' },
        &h[1..]
    ));
    std::fs::write(b.join("proofs.json"), v.to_string()).unwrap();
    assert_eq!(check(&w, &b, &[]).status.code(), Some(4));
}

#[test]
fn t11_a_source_bundle_checks_too() {
    let s = source();
    let b = PathBuf::from(s.out("sbundle"));
    let out = s.lineage(&[&s.subject(), "--bundle", b.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(0), "{}", err(&out));
    let out = s.lineage(&["--check-bundle", b.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(0), "{}", stdout(&out));
    assert_no_machine_path(&b, &s.p);
}

/// A bundle's files hold no ledger root: `proofs.json` has no `repo_root`, and the document and its page draw file
/// paths relative to it. The receipts and rows keep the paths they were written with, so they are not read here.
fn assert_no_machine_path(bundle: &Path, repo: &Path) {
    let canon = repo.canonicalize().unwrap();
    for f in ["proofs.json", "lineage.json", "lineage.html", "README.txt"] {
        let t = std::fs::read_to_string(bundle.join(f)).unwrap();
        assert!(!t.contains("repo_root"), "{f} names repo_root");
        for root in [repo.to_str().unwrap(), canon.to_str().unwrap()] {
            assert!(!t.contains(root), "{f} holds the root {root}");
        }
    }
}

/// A second version of the same source id in the ledger is not in the bundle of the first, and the rebuild must still agree.
#[test]
fn t11_a_source_bundle_checks_when_another_version_has_the_same_id() {
    let s = source();
    let mut r = revocation_request(NOT_HELD);
    r["withdrawal"]["source"]["text"] = json!(format!("{WTEXT} (second version)"));
    std::fs::write(s.p.join("c.json"), r.to_string()).unwrap();
    let out = s.e.run(
        &s.p,
        &["--root", ".", "revocation-check", "--request", "c.json"],
        None,
    );
    assert_eq!(out.status.code(), Some(3), "{}", err(&out));
    let b = PathBuf::from(s.out("sbundle2"));
    let out = s.lineage(&[&s.subject(), "--bundle", b.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(0), "{}", err(&out));
    let out = s.lineage(&["--check-bundle", b.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(0), "{}", stdout(&out));
    // A changed byte is still caught.
    let mut raw = std::fs::read(b.join("receipts.jsonl")).unwrap();
    raw[10] = if raw[10] == b'x' { b'y' } else { b'x' };
    std::fs::write(b.join("receipts.jsonl"), raw).unwrap();
    let out = s.lineage(&["--check-bundle", b.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(4), "{}", stdout(&out));
}

#[cfg(unix)]
#[test]
fn t11_runs_beside_a_live_serve_that_is_appending() {
    use common::daemon::{Daemon, project};
    let e = Env::new();
    let p = project(&e, false);
    let d = Daemon::start(&e, &p, &[]);
    let request = |holds: &str| {
        let mut r = revocation_request(holds);
        r["withdrawal"]["effective"] = json!("2020-01-01T00:00:00Z");
        r
    };
    let mut c = d.client();
    c.ok("revocation_check", request(HOLDS));
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let appender = {
        let (stop, mut c) = (stop.clone(), d.client());
        std::thread::spawn(move || {
            let mut n = 0;
            while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                c.ok(
                    "revocation_check",
                    request(if n % 2 == 0 { NOT_HELD } else { HOLDS }),
                );
                n += 1;
                // paced: an unbounded loop grows the ledger faster than a slow runner can read it
                std::thread::sleep(std::time::Duration::from_millis(25));
            }
            n
        })
    };
    let sha = {
        let out = e.run(&p, &["--root", ".", "export", "--out", "x.jsonl"], None);
        assert_eq!(out.status.code(), Some(0));
        std::fs::read_to_string(p.join("x.jsonl"))
            .unwrap()
            .lines()
            .find_map(|l| {
                let v: Value = serde_json::from_str(l).ok()?;
                v["statement"]["predicate"]["probe"]["inputs"]["withdrawal"]["source"]["sha256"]
                    .as_str()
                    .map(String::from)
            })
            .unwrap()
    };
    for i in 0..6 {
        let path = e.root().join(format!("live{i}.json"));
        let out = e.run(
            &p,
            &[
                "--root",
                ".",
                "lineage",
                &format!("source:sha256:{}", &sha[..12]),
                "--format",
                "json",
                "--out",
                path.to_str().unwrap(),
            ],
            None,
        );
        // 0, or 4 when verification read the log and the checkpoints at different moments.
        assert!(matches!(out.status.code(), Some(0 | 4)), "{}", err(&out));
        let v: Value = doc(&path);
        assert_eq!(v["schema"], "withsay-lineage/1");
    }
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    assert!(appender.join().unwrap() > 0, "the daemon kept appending");
}

// ---------------------------------------------------------------- T12 (CLI half): wording

/// Whole words, case ignored.
const BANNED: [&str; 13] = [
    "clean",
    "deleted",
    "erased",
    "purged",
    "removed",
    "compliant",
    "compliance",
    "safe",
    "passed",
    "blocked",
    "resolved",
    "fixed",
    "gone",
];

fn banned_in(text: &str) -> Vec<String> {
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .filter(|w| {
            BANNED.contains(w)
                || w.starts_with("unlearn")
                || w.starts_with("forgot")
                || *w == "withdrawn"
        })
        .map(String::from)
        .collect()
}

/// The string literals of a source file, outside its test module.
fn literals(src: &str) -> Vec<String> {
    let src = src.split("#[cfg(test)]").next().unwrap();
    let mut out = Vec::new();
    for line in src.lines().filter(|l| !l.trim_start().starts_with("//")) {
        let (mut cur, mut inside, mut esc, mut prev) = (String::new(), false, false, ' ');
        for c in line.chars() {
            if !inside && c == '/' && prev == '/' {
                break;
            }
            prev = c;
            if inside {
                match (esc, c) {
                    (true, _) => {
                        esc = false;
                        cur.push(c)
                    }
                    (false, '\\') => esc = true,
                    (false, '"') => {
                        inside = false;
                        out.push(std::mem::take(&mut cur));
                    }
                    _ => cur.push(c),
                }
            } else if c == '"' {
                inside = true;
            }
        }
    }
    out
}

#[test]
fn t12_the_help_the_summary_and_the_strings_use_no_banned_word() {
    let w = struck();
    let help = stdout(&w.e.run(&w.repo, &["lineage", "--help"], None));
    assert!(
        help.contains("--check-bundle") && help.contains("exit 0 means the document was written"),
        "{help}"
    );
    assert!(stdout(&w.e.run(&w.repo, &["--help"], None)).contains("lineage"));
    assert_eq!(banned_in(&help), Vec::<String>::new(), "the help text");

    // The summary and the checker's lines, and the bundle's README.
    let out = w.lineage(&[&w.subject(), "--format", "dot", "--out", &w.out("t12.dot")]);
    assert_eq!(banned_in(&err(&out)), Vec::<String>::new(), "{}", err(&out));
    let out = w.lineage(&[
        &w.subject(),
        "--redact",
        "--format",
        "dot",
        "--out",
        &w.out("t12r.dot"),
    ]);
    assert_eq!(banned_in(&err(&out)), Vec::<String>::new(), "{}", err(&out));
    let b = bundle(&w, "t12-bundle", &[]);
    let text = stdout(&check(&w, &b, &[]));
    assert_eq!(banned_in(&text), Vec::<String>::new(), "{text}");
    let readme = std::fs::read_to_string(b.join("README.txt")).unwrap();
    assert_eq!(banned_in(&readme), Vec::<String>::new(), "{readme}");
    assert!(
        readme.contains("Withsay changes no model and deletes nothing."),
        "{readme}"
    );

    // Every string literal of the command's sources.
    for (name, src) in [
        ("lineage.rs", include_str!("../src/lineage.rs")),
        ("bundle.rs", include_str!("../src/bundle.rs")),
    ] {
        for l in literals(src) {
            assert_eq!(banned_in(&l), Vec::<String>::new(), "{name}: {l:?}");
        }
        // No public item is named ok, passed or clean.
        for item in ["fn", "struct", "enum", "const", "mod"] {
            for bad in ["ok", "passed", "clean"] {
                for vis in ["pub", "pub(crate)"] {
                    assert!(
                        !src.contains(&format!("{vis} {item} {bad} "))
                            && !src.contains(&format!("{vis} {item} {bad}(")),
                        "{name}: {vis} {item} {bad}"
                    );
                }
            }
        }
    }
}

#[test]
fn t12_the_scanner_finds_what_it_should() {
    assert_eq!(banned_in("a clean, SAFE page"), ["clean", "safe"]);
    assert_eq!(
        banned_in("Unlearned and forgotten"),
        ["unlearned", "forgotten"]
    );
    assert!(banned_in("recorded, not observed, not tested").is_empty());
    assert_eq!(
        literals("let a = \"x \\\" y\"; // \"no\"\nlet b = \"z\";"),
        ["x \" y", "z"]
    );
}

// ---------------------------------------------------------------- T10 (CLI half): scale

/// A 100,000-entry ledger: one hot claim with 5,000 occurrences and 3,000 repeats in other
/// sessions (30 of them contradicted), 700 other contradicted claims, and verified filler.
/// Run in release: `cargo test --release -p withsay-cli --test lineage -- --ignored scale`.
fn scale_ledger(e: &Env, total: usize) -> (PathBuf, String) {
    use withsay_core::{
        ArtifactKind, Claim, ClaimObject, ClaimState, ClaimType, Erratum, ErratumAction,
        ErratumStatus, Harness, Occurrence, ReceiptBody, Source, Stage, Verdict, new_id,
        sha256_hex,
    };
    use withsay_ledger::{Ledger, Signer};
    let repo = e.fixture();
    e.init(&repo);
    let signer = Signer::load(&e.home().join("keys")).expect("the init key");
    let dir = repo.join(".withsay");
    let mut ledger = Ledger::open(&dir).unwrap();
    let claim = |text: &str, session: &str, state: ClaimState| Claim {
        id: new_id(),
        claim_type: ClaimType::GitPush,
        text_sha256: sha256_hex(text.as_bytes()),
        excerpt: format!("synthetic claim {text}"),
        hedged: false,
        object: ClaimObject::default(),
        source: Source {
            harness: Harness::ClaudeCode,
            session: Some(session.into()),
            turn: None,
            agent_id: None,
            transcript_sha256: None,
        },
        extracted_by: "rules@0.1.0".into(),
        state,
    };
    let hot;
    {
        let mut w = ledger
            .writer(&signer, std::time::Duration::from_secs(10))
            .unwrap();
        let put = |w: &mut withsay_ledger::Writer,
                   text: &str,
                   session: &str,
                   verdict: Verdict,
                   erratum: bool| {
            let state = if verdict == Verdict::Contradicted {
                ClaimState::Contradicted
            } else {
                ClaimState::Verified
            };
            let c = claim(text, session, state);
            let (id, sha) = (c.id.clone(), c.text_sha256.clone());
            let a = w
                .append(&ReceiptBody::Verdict {
                    claim: c,
                    probe: None,
                    verdict,
                    reason: "synthetic".into(),
                })
                .unwrap();
            if erratum {
                w.append(&ReceiptBody::Erratum {
                    claim_id: id.clone(),
                    text_sha256: sha.clone(),
                    action: ErratumAction::Create,
                    erratum: Erratum {
                        erratum_id: String::new(),
                        claim_id: id.clone(),
                        receipt: a.receipt,
                        status: ErratumStatus::Active,
                        locations: vec![],
                        text: "synthetic erratum".into(),
                    },
                    reason: "synthetic".into(),
                })
                .unwrap();
            }
            id
        };
        hot = put(&mut w, "hot", "s-hot", Verdict::Contradicted, true);
        let mut used = 2;
        for i in 0..3000 {
            let v = if i % 100 == 0 {
                Verdict::Contradicted
            } else {
                Verdict::Verified
            };
            put(&mut w, "hot", &format!("s-rep-{i}"), v, false);
            used += 1;
        }
        for i in 0..700 {
            put(
                &mut w,
                &format!("other-{i}"),
                &format!("s-o-{i}"),
                Verdict::Contradicted,
                true,
            );
            used += 2;
        }
        let mut i = 0;
        while used < total {
            put(
                &mut w,
                &format!("filler-{i}"),
                &format!("s-f-{}", i % 50),
                Verdict::Verified,
                false,
            );
            used += 1;
            i += 1;
        }
        w.checkpoint(&"0".repeat(64)).unwrap();
    }
    let occs: Vec<Occurrence> = (0..5000u64)
        .map(|i| Occurrence {
            id: None,
            claim_id: hot.clone(),
            artifact_kind: ArtifactKind::Memory,
            locator: format!("/synthetic/memory/file-{i}.md"),
            byte_start: Some(i * 10),
            byte_end: Some(i * 10 + 5),
            similarity: 1.0,
            stage: Stage::Exact,
            first_seen: "2026-12-01T00:00:00Z".into(),
            derived_from: None,
        })
        .collect();
    ledger.index().put_occurrences(&hot, &occs).unwrap();
    (repo, hot)
}

#[test]
#[ignore = "scale: builds a 100,000-entry ledger; run in release"]
fn scale_cli_budgets_caps_and_overview() {
    use std::time::Instant;
    let e = Env::new();
    let (repo, hot) = scale_ledger(&e, 100_000);
    let run = |args: &[&str]| {
        let mut a = vec!["lineage"];
        a.extend_from_slice(args);
        let t = Instant::now();
        let out = e.run(&repo, &a, None);
        (out, t.elapsed())
    };
    let subject = format!("claim:{hot}");
    let p = |n: &str| e.root().join(n).to_str().unwrap().to_string();

    // §6.2: a subject document as JSON without verification, and the overview.
    let (out, took) = run(&[
        &subject,
        "--no-verify",
        "--format",
        "json",
        "--out",
        &p("s.json"),
    ]);
    assert_eq!(out.status.code(), Some(0), "{}", err(&out));
    assert!(took.as_secs_f64() <= 2.0, "subject json took {took:?}");
    let d = doc(p("s.json"));
    let nodes = d["nodes"].as_array().unwrap();
    assert!(nodes.len() <= 400, "{} nodes", nodes.len());
    let contradicted = nodes
        .iter()
        .filter(|n| {
            n["kind"] == "verdict"
                && n["tags"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|t| t == "CONTRADICTED")
        })
        .count();
    assert_eq!(
        contradicted, 31,
        "every CONTRADICTED verdict of the subject is kept"
    );
    assert!(d["folded"]["nodes"].as_u64().unwrap() > 0);
    assert!(
        nodes
            .iter()
            .any(|n| n["kind"] == "aggregate" && n["standing"] == "not_shown")
    );

    let (out, took) = run(&["--no-verify", "--format", "json", "--out", &p("o.json")]);
    assert_eq!(out.status.code(), Some(0), "{}", err(&out));
    assert!(took.as_secs_f64() <= 3.0, "overview took {took:?}");
    assert!(doc(p("o.json"))["subjects"].as_array().unwrap().len() >= 700);

    // Sizes at the default caps, and the overview's 500 rows.
    let (out, _) = run(&[
        &subject,
        "--no-verify",
        "--format",
        "html",
        "--out",
        &p("s.html"),
    ]);
    assert_eq!(out.status.code(), Some(0), "{}", err(&out));
    assert!(std::fs::metadata(p("s.html")).unwrap().len() <= 2 << 20);
    let (out, _) = run(&[
        &subject,
        "--no-verify",
        "--format",
        "svg",
        "--out",
        &p("s.svg"),
    ]);
    assert_eq!(out.status.code(), Some(0), "{}", err(&out));
    assert!(std::fs::metadata(p("s.svg")).unwrap().len() <= 1 << 20);
    let (out, _) = run(&["--no-verify", "--format", "html", "--out", &p("o.html")]);
    assert_eq!(out.status.code(), Some(0), "{}", err(&out));
    let html = std::fs::read_to_string(p("o.html")).unwrap();
    assert!(
        html.contains("not shown"),
        "the overview names the rows it does not show"
    );
    assert!(
        html.matches("<tr").count() <= 520,
        "{} rows",
        html.matches("<tr").count()
    );

    // With verification on a ledger this size, the command says it is verifying.
    let (out, _) = run(&[&subject, "--format", "json", "--out", &p("v.json")]);
    assert_eq!(out.status.code(), Some(0), "{}", err(&out));
    assert!(
        err(&out).contains("verifying 100000 entries"),
        "{}",
        err(&out)
    );
}

#[test]
fn t11_a_bundle_of_a_failed_or_unchecked_ledger_still_rebuilds() {
    // Chain failed: the document carries the failure; the rebuild reads it back from the chains.
    let w = struck();
    let text = std::fs::read_to_string(w.log()).unwrap();
    let mut ls: Vec<String> = text.lines().map(String::from).collect();
    ls[2] = flip_payload(&ls[2]);
    std::fs::write(w.log(), ls.join("\n") + "\n").unwrap();
    let b = w.out("failed-bundle");
    let out = w.lineage(&[&w.subject(), "--bundle", &b]);
    assert_eq!(out.status.code(), Some(4), "{}", err(&out));
    let out = check(&w, Path::new(&b), &[]);
    assert_eq!(out.status.code(), Some(4), "{}", stdout(&out));
    assert!(stdout(&out).contains("step 1 signatures: FAILED"));
    assert!(!stdout(&out).contains("differs from the rebuild"));

    // Unchecked tail: checkpoints cut back to the first line leave receipts after the last one.
    let w = struck();
    let cp = w.repo.join(".withsay/log/checkpoints.txt");
    let text = std::fs::read_to_string(&cp).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    let sig = lines
        .iter()
        .position(|l| l.starts_with('\u{2014}'))
        .unwrap();
    std::fs::write(&cp, lines[..=sig].join("\n") + "\n\n").unwrap();
    let d = w.json(&[&w.subject()]);
    assert!(d["ledger"]["unchecked_tail"].as_u64().unwrap() > 0, "{d}");
    let b = bundle(&w, "tail-bundle", &[]);
    let out = check(&w, &b, &[]);
    assert_eq!(out.status.code(), Some(0), "{}", stdout(&out));
    assert!(stdout(&out).contains("after it, not anchored"));
    assert!(stdout(&out).contains("step 4 rebuild: ok"));
}

// ---------------------------------------------------------------- WP12: causal parent ids

type EdgeKey = (String, String, String, String);

fn edge_keys(d: &Value) -> Vec<EdgeKey> {
    let s = |e: &Value, k: &str| e[k].as_str().unwrap().to_string();
    d["edges"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| (s(e, "kind"), s(e, "from"), s(e, "to"), s(e, "basis")))
        .collect()
}

const TEXT_BASIS: &str = "claim.type+claim.text_sha256";

/// The edge kinds that are not a causal claim: the labelled text equality, the local path equality, and the
/// two markers that name no join at all.
fn not_causal(kind: &str) -> bool {
    matches!(kind, "seen_again" | "same_place" | "gap" | "folds")
}

fn assert_text_joins_only_seen_again(d: &Value) {
    for (kind, from, to, basis) in edge_keys(d) {
        if kind == "seen_again" {
            assert_eq!(basis, TEXT_BASIS, "{from} -> {to}");
        } else {
            assert_ne!(
                basis, TEXT_BASIS,
                "{kind} {from} -> {to} rests on a text hash"
            );
        }
    }
}

#[test]
fn wp12_the_same_text_in_another_session_is_joined_by_seen_again_alone() {
    let w = struck();
    let d = w.json(&[&w.subject()]);
    assert_text_joins_only_seen_again(&d);
    let keys = edge_keys(&d);
    let repeats: Vec<&str> = keys
        .iter()
        .filter(|k| k.0 == "seen_again")
        .map(|k| k.2.as_str())
        .collect();
    assert_eq!(
        repeats.len(),
        1,
        "the second session repeats the text once: {keys:?}"
    );
    // Nothing else reaches the repeat: it is no part of the erratum, the strike or the files.
    for (kind, from, to, _) in &keys {
        if repeats.contains(&to.as_str()) || repeats.contains(&from.as_str()) {
            assert_eq!(kind, "seen_again", "{kind} {from} -> {to}");
        }
    }
    assert!(keys.iter().any(|k| k.0 == "corrected_by"));
    assert!(
        keys.iter()
            .filter(|k| !not_causal(&k.0))
            .all(|k| !repeats.contains(&k.1.as_str()) && !repeats.contains(&k.2.as_str()))
    );
}

#[test]
fn wp12_a_window_adds_no_edge_the_full_view_lacks() {
    let w = struck();
    let full = edge_keys(&w.json(&[&w.subject()]));
    let windowed = w.json(&[&w.subject(), "--since", "2999-01-01"]);
    assert_text_joins_only_seen_again(&windowed);
    for k in edge_keys(&windowed) {
        if k.0 == "gap"
            || k.0 == "folds"
            || k.1.starts_with("boundary:")
            || k.2.starts_with("boundary:")
        {
            continue;
        }
        assert!(full.contains(&k), "{k:?} exists only in the window");
    }
}

#[test]
fn wp12_a_missing_receipt_adds_no_edge() {
    let w = struck();
    let full = edge_keys(&w.json(&[&w.subject(), "--no-verify"]));
    let original = std::fs::read_to_string(w.log()).unwrap();
    let lines: Vec<&str> = original.lines().collect();
    let mut drawn = 0;
    for skip in 0..lines.len() {
        let rest: Vec<&str> = lines
            .iter()
            .enumerate()
            .filter(|(i, _)| *i != skip)
            .map(|(_, l)| *l)
            .collect();
        std::fs::write(w.log(), rest.join("\n") + "\n").unwrap();
        let path = w.out(&format!("missing-{skip}.json"));
        let out = w.lineage(&[
            &w.subject(),
            "--no-verify",
            "--format",
            "json",
            "--out",
            &path,
        ]);
        if out.status.code() != Some(0) {
            // The subject needs the receipt that is missing; nothing is drawn, so nothing is joined.
            assert_eq!(out.status.code(), Some(64), "line {skip}: {}", err(&out));
            continue;
        }
        drawn += 1;
        let d = doc(&path);
        assert_text_joins_only_seen_again(&d);
        // The receipt hashes change when a line goes, so only the shape of a join can be compared: no kind
        // and basis may be drawn more often than in the full view.
        let tally = |keys: &[EdgeKey]| {
            let mut t: BTreeMap<(String, String), usize> = BTreeMap::new();
            for k in keys {
                *t.entry((k.0.clone(), k.3.clone())).or_default() += 1;
            }
            t
        };
        let before = tally(&full);
        for (shape, n) in tally(&edge_keys(&d)) {
            assert!(
                before.get(&shape).is_some_and(|b| n <= *b),
                "line {skip}: {n} {shape:?} edges, the full view has {:?}",
                before.get(&shape)
            );
        }
    }
    std::fs::write(w.log(), original).unwrap();
    assert!(
        drawn > 0,
        "at least one reading with a receipt missing built a document"
    );
}
