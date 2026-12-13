//! `withsay managed` (P-O12): scope separation by path, key custody through a stand-in signer, the recovery drills,
//! the rotation rehearsal and the operator list. Temp environment only; no network; every receipt is synthetic.
//! What these tests show is path confinement by the CLI. They show nothing about separation between operating-system
//! users: all scopes of a root belong to one user.
#![cfg(unix)]

mod common;

use common::Env;
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Output;
use withsay_ledger::Signer;

/// The words the project's rules keep out of its prose, written in two parts so this file does not hold them.
const BANNED: [(&str, &str); 11] = [
    ("for", "gotten"),
    ("deleted", " everywhere"),
    ("cle", "an"),
    ("sa", "fe"),
    ("compli", "ant"),
    ("compli", "ance"),
    ("go", "ne"),
    ("era", "sed"),
    ("pur", "ged"),
    ("remo", "ved"),
    ("pas", "sed"),
];

struct M {
    e: Env,
    root: PathBuf,
}

impl M {
    fn new() -> M {
        let e = Env::new();
        let root = e.root().join("scopes");
        M { e, root }
    }
    fn m(&self, args: &[&str]) -> Output {
        let mut a = vec!["managed", "--scope-root", self.root.to_str().unwrap()];
        a.extend_from_slice(args);
        self.e.run(&self.e.root(), &a, None)
    }
    fn create(&self, name: &str) -> PathBuf {
        let o = self.m(&["create", "--scope", name]);
        assert_eq!(code(&o), 0, "{}", text(&o));
        self.root.join(name)
    }
    /// An ordinary withsay command pointed at a scope by the variables `managed env` prints.
    fn ordinary(&self, scope: &str, args: &[&str]) -> Output {
        let dir = self.root.join(scope);
        let mut c = self.e.command(&dir);
        c.env("WITHSAY_ROOT", &dir)
            .env("WITHSAY_HOME", dir.join("home"))
            .env("WITHSAY_KEY_DIR", dir.join("keys"))
            .args(args)
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());
        c.output().unwrap()
    }
}

fn code(o: &Output) -> i32 {
    o.status.code().unwrap()
}

fn text(o: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    )
}

fn json(o: &Output) -> Value {
    serde_json::from_slice(&o.stdout).unwrap_or_else(|e| panic!("{e}: {}", text(o)))
}

fn mode(p: &Path) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(p).unwrap().permissions().mode() & 0o777
}

/// Every file under `dir` with its bytes, by relative path.
fn snapshot(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    fn walk(base: &Path, p: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
        for e in std::fs::read_dir(p).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                walk(base, &p, out);
            } else {
                out.insert(
                    p.strip_prefix(base).unwrap().display().to_string(),
                    std::fs::read(&p).unwrap(),
                );
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(dir, dir, &mut out);
    out
}

fn entries(scope: &Path) -> usize {
    common::lines(&scope.join(".withsay/log/entries.jsonl"))
}

fn no_banned(label: &str, s: &str) {
    let low = s.to_lowercase();
    for (x, y) in BANNED {
        let w = format!("{x}{y}");
        assert!(!low.contains(&w), "{label} contains {w:?}");
    }
}

// ---------------------------------------------------------------- scopes

#[test]
fn a_scope_is_created_owner_only_and_registered() {
    let m = M::new();
    let a = m.create("acme");
    for d in [
        a.clone(),
        a.join(".withsay"),
        a.join("keys"),
        a.join("home"),
        m.root.clone(),
    ] {
        assert_eq!(mode(&d), 0o700, "{}", d.display());
    }
    for f in ["keys/key", "custody.json"] {
        assert_eq!(mode(&a.join(f)), 0o600, "{f}");
    }
    assert_eq!(mode(&m.root.join("registry.json")), 0o600);
    assert!(a.join(".withsay/log/origin").exists());
    let l = m.m(&["--json", "list"]);
    assert_eq!(json(&l)["scopes"], serde_json::json!(["acme"]));
    // The same name twice, and names that are not plain, are refused and write nothing.
    let before = snapshot(&m.root);
    for bad in ["acme", "../x", "A", "a/b", ".hidden", ""] {
        let o = m.m(&["create", "--scope", bad]);
        assert_eq!(code(&o), 64, "{bad:?}: {}", text(&o));
    }
    assert_eq!(snapshot(&m.root), before);
}

#[test]
fn a_command_needs_a_scope_root_and_the_default_is_unchanged() {
    let e = Env::new();
    let o = e.run(&e.root(), &["managed", "list"], None);
    assert_eq!(code(&o), 64, "{}", text(&o));
    assert!(text(&o).contains("scope-root"), "{}", text(&o));
    // Without the managed command, an ordinary init still works as before and makes no scope files.
    let repo = e.fixture();
    e.init(&repo);
    assert!(repo.join(".withsay/log/origin").exists());
    assert!(!repo.join("custody.json").exists() && !repo.join("registry.json").exists());
}

#[test]
fn receipts_written_through_the_scope_are_read_by_ordinary_commands() {
    let m = M::new();
    let a = m.create("acme");
    for t in ["synthetic-seed one", "synthetic-seed two"] {
        let o = m.m(&["--json", "record", "--scope", "acme", "--text", t]);
        assert_eq!(code(&o), 0, "{}", text(&o));
    }
    assert_eq!(entries(&a), 2);
    // The ordinary verifier, with the scope's variables and no flag.
    let v = m.ordinary("acme", &["verify"]);
    assert_eq!(code(&v), 0, "{}", text(&v));
    assert!(text(&v).contains("2 entries"), "{}", text(&v));
    // The ordinary reader (index sync) sees what managed record wrote.
    let w = m.ordinary("acme", &["watch", "--no-follow"]);
    assert_eq!(code(&w), 0, "{}", text(&w));
    assert!(
        text(&w).lines().filter(|l| !l.is_empty()).count() >= 2,
        "{}",
        text(&w)
    );
    // And managed record continues a chain the ordinary writer extended.
    let mv = m.m(&["verify", "--scope", "acme"]);
    assert_eq!(code(&mv), 0, "{}", text(&mv));
}

#[test]
fn a_scope_cannot_read_or_write_another_scopes_files_through_the_cli() {
    let m = M::new();
    let a = m.create("alpha");
    let b = m.create("beta");
    let r = m.m(&["record", "--scope", "beta", "--text", "synthetic-seed beta"]);
    assert_eq!(code(&r), 0);
    let beta_before = snapshot(&b);
    let beta_path = b.display().to_string();

    // Names that reach another scope by path.
    for name in [
        "../beta",
        "alpha/../beta",
        beta_path.as_str(),
        "beta/../beta",
        "./beta",
    ] {
        for cmd in [
            vec!["record", "--scope", name, "--text", "x"],
            vec!["verify", "--scope", name],
            vec!["checkpoint", "--scope", name],
            vec!["env", "--scope", name],
            vec!["rotate", "--scope", name],
        ] {
            // Only a plain registered name can pass; none of these is "beta" itself.
            let o = m.m(&cmd);
            assert_eq!(code(&o), 64, "{cmd:?}: {}", text(&o));
        }
    }
    assert_eq!(snapshot(&b), beta_before);

    // Inside alpha, a symlink to beta's ledger, keys or whole directory is refused for every command.
    for link in [".withsay", "keys", "custody.json", "operators.json"] {
        let target = if link == "operators.json" {
            b.join("custody.json")
        } else {
            b.join(link)
        };
        let l = a.join(link);
        let backup = a.join(format!("{link}.orig"));
        if l.exists() {
            std::fs::rename(&l, &backup).unwrap();
        }
        std::os::unix::fs::symlink(&target, &l).unwrap();
        // The commands that read or write through that path.
        let touched: &[&[&str]] = match link {
            ".withsay" => &[&["record", "--text", "x"], &["verify"], &["checkpoint"]],
            "keys" => &[
                &["record", "--text", "x"],
                &["verify"],
                &["checkpoint"],
                &["check-signer"],
            ],
            "custody.json" => &[
                &["record", "--text", "x"],
                &["checkpoint"],
                &["check-signer"],
            ],
            _ => &[&["operator", "--op", "W-0001", "--name", "x"]],
        };
        for extra in touched {
            let mut cmd = vec![extra[0], "--scope", "alpha"];
            cmd.extend_from_slice(&extra[1..]);
            let o = m.m(&cmd);
            assert_ne!(code(&o), 0, "{link} {cmd:?}: {}", text(&o));
            assert_eq!(snapshot(&b), beta_before, "{link} {cmd:?}");
        }
        assert_eq!(snapshot(&b), beta_before, "{link}");
        std::fs::remove_file(&l).unwrap();
        if backup.exists() {
            std::fs::rename(&backup, &l).unwrap();
        }
    }

    // A registered name whose directory is itself a symlink to beta.
    std::fs::remove_dir_all(&a).unwrap();
    std::os::unix::fs::symlink(&b, &a).unwrap();
    for cmd in [
        vec!["record", "--scope", "alpha", "--text", "x"],
        vec!["verify", "--scope", "alpha"],
    ] {
        let o = m.m(&cmd);
        assert_eq!(code(&o), 64, "{cmd:?}: {}", text(&o));
        assert!(text(&o).contains("refused"), "{}", text(&o));
    }
    assert_eq!(snapshot(&b), beta_before);
    std::fs::remove_file(&a).unwrap();

    // A scope that is not registered is not reachable even when its directory exists.
    std::fs::create_dir(m.root.join("shadow")).unwrap();
    assert_eq!(code(&m.m(&["verify", "--scope", "shadow"])), 64);
}

#[test]
fn recording_in_one_scope_changes_no_file_of_another() {
    let m = M::new();
    let a = m.create("alpha");
    let b = m.create("beta");
    let (sa, sb) = (snapshot(&a), snapshot(&b));
    assert_eq!(
        code(&m.m(&["record", "--scope", "alpha", "--text", "synthetic-seed a"])),
        0
    );
    assert_ne!(snapshot(&a), sa);
    assert_eq!(snapshot(&b), sb);
    // The scopes have different keys and different ledger origins.
    assert_ne!(
        std::fs::read(a.join("keys/key.pub")).unwrap(),
        std::fs::read(b.join("keys/key.pub")).unwrap()
    );
    assert_ne!(
        std::fs::read(a.join(".withsay/log/origin")).unwrap(),
        std::fs::read(b.join(".withsay/log/origin")).unwrap()
    );
    // beta's key does not verify alpha's ledger.
    let o = m.ordinary(
        "alpha",
        &["verify", "--key", b.join("keys/key.pub").to_str().unwrap()],
    );
    assert_eq!(code(&o), 4, "{}", text(&o));
}

// ---------------------------------------------------------------- key custody

fn stand_in(key_dir: &Path) -> (Vec<String>, String) {
    let signer = Signer::generate();
    signer.save(key_dir).unwrap();
    let mut flags: Vec<String> = vec![
        "--signer-command".into(),
        env!("CARGO_BIN_EXE_withsay").into(),
    ];
    for a in [
        "managed",
        "stand-in-signer",
        "--key-dir",
        key_dir.to_str().unwrap(),
    ] {
        flags.extend(["--signer-arg".into(), a.into()]);
    }
    flags.extend(["--public-key".into(), signer.public().to_line()]);
    (flags, signer.public().key_id())
}

#[test]
fn an_external_signer_signs_a_ledger_the_daemon_never_holds_a_key_for() {
    let m = M::new();
    let held = m.e.root().join("elsewhere-keys");
    let (flags, key_id) = stand_in(&held);
    let mut args = vec!["create", "--scope", "ext"];
    args.extend(flags.iter().map(String::as_str));
    let o = m.m(&args);
    assert_eq!(code(&o), 0, "{}", text(&o));
    let a = m.root.join("ext");
    // The scope holds the public key and no private key.
    assert!(a.join("keys/key.pub").exists() && !a.join("keys/key").exists());
    let c = m.m(&["--json", "check-signer", "--scope", "ext"]);
    assert_eq!(code(&c), 0, "{}", text(&c));
    assert_eq!(json(&c)["custody"], "external-command");
    for i in 0..3 {
        let r = m.m(&[
            "record",
            "--scope",
            "ext",
            "--text",
            &format!("synthetic-seed {i}"),
        ]);
        assert_eq!(code(&r), 0, "{}", text(&r));
    }
    assert_eq!(entries(&a), 3);
    // The ordinary verifier accepts every entry and checkpoint under that key.
    let v = m.ordinary("ext", &["--json", "verify"]);
    assert_eq!(code(&v), 0, "{}", text(&v));
    assert_eq!(json(&v)["entries"], 3);
    let first = std::fs::read_to_string(a.join(".withsay/log/entries.jsonl")).unwrap();
    assert!(first.contains(&key_id));
    // The pinned key is a check on the command: a signer holding another key is refused and nothing is written.
    let other = m.e.root().join("other-keys");
    Signer::generate().save(&other).unwrap();
    let cfg = std::fs::read_to_string(a.join("custody.json")).unwrap();
    let swapped = cfg.replace(held.to_str().unwrap(), other.to_str().unwrap());
    assert_ne!(cfg, swapped);
    std::fs::write(a.join("custody.json"), swapped).unwrap();
    let r = m.m(&["record", "--scope", "ext", "--text", "x"]);
    assert_ne!(code(&r), 0);
    assert!(text(&r).contains("does not verify"), "{}", text(&r));
    assert_eq!(entries(&a), 3);
}

#[test]
fn the_conformance_checks_hold_for_a_key_file_scope() {
    let m = M::new();
    m.create("kf");
    let c = m.m(&["check-signer", "--scope", "kf"]);
    assert_eq!(code(&c), 0, "{}", text(&c));
    let t = text(&c);
    assert!(
        t.contains("custody key-file") && t.contains("shows nothing about how the key is held"),
        "{t}"
    );
}

// ---------------------------------------------------------------- rotation

#[test]
fn rotate_follows_the_key_and_the_whole_ledger_verifies_from_the_first_key() {
    let m = M::new();
    let a = m.create("acme");
    m.m(&[
        "record",
        "--scope",
        "acme",
        "--text",
        "synthetic-seed before",
    ]);
    let r = m.m(&["rotate", "--scope", "acme"]);
    assert_eq!(code(&r), 0, "{}", text(&r));
    m.m(&[
        "record",
        "--scope",
        "acme",
        "--text",
        "synthetic-seed after",
    ]);
    assert_eq!(code(&m.m(&["verify", "--scope", "acme"])), 0);
    // The ordinary verifier with the current key alone refuses the older entries; with the first key it holds.
    assert_eq!(code(&m.ordinary("acme", &["verify"])), 4);
    let first = a.join("keys/origin.pub");
    let v = m.ordinary("acme", &["verify", "--key", first.to_str().unwrap()]);
    assert_eq!(code(&v), 0, "{}", text(&v));
    // The old key file is kept, owner-only.
    let retired: Vec<_> = std::fs::read_dir(a.join("keys/retired")).unwrap().collect();
    assert_eq!(retired.len(), 2);
    assert_eq!(mode(&a.join("keys/key")), 0o600);
    // An interrupted rotation: a pending key the ledger does not name is discarded and the rotation completes.
    std::fs::create_dir_all(a.join("keys/pending")).unwrap();
    std::fs::write(a.join("keys/pending/key"), "junk\n").unwrap();
    let r = m.m(&["rotate", "--scope", "acme"]);
    assert_eq!(code(&r), 0, "{}", text(&r));
    assert!(!a.join("keys/pending").exists());
    assert_eq!(code(&m.m(&["verify", "--scope", "acme"])), 0);
}

#[test]
fn an_external_signer_scope_is_not_rotated_by_withsay() {
    let m = M::new();
    let (flags, _) = stand_in(&m.e.root().join("hsm"));
    let mut args = vec!["create", "--scope", "ext"];
    args.extend(flags.iter().map(String::as_str));
    assert_eq!(code(&m.m(&args)), 0);
    let r = m.m(&["rotate", "--scope", "ext"]);
    assert_ne!(code(&r), 0);
    assert!(text(&r).contains("external command"), "{}", text(&r));
}

// ---------------------------------------------------------------- drills and the rehearsal

fn run_report(m: &M, args: &[&str]) -> Value {
    let o = m.m(args);
    assert_eq!(code(&o), 0, "{}", text(&o));
    no_banned("report", &text(&o));
    json(&o)
}

#[test]
fn every_drill_runs_and_reports_what_was_and_was_not_recovered() {
    let m = M::new();
    for kind in [
        "lost-index",
        "truncated-tail",
        "missing-checkpoint",
        "bad-key",
        "restore-backup",
    ] {
        let j = run_report(&m, &["--json", "drill", "--kind", kind]);
        assert_eq!(j["ok"], true, "{kind}: {j}");
        assert_eq!(j["report"], format!("withsay managed drill {kind}"));
        for step in j["steps"].as_array().unwrap() {
            assert_eq!(step["held"], true, "{kind}: {step}");
        }
        assert!(!j["recovered"].as_array().unwrap().is_empty(), "{kind}");
        assert!(!j["not_recovered"].as_array().unwrap().is_empty(), "{kind}");
        assert!(
            !j["not_established"].as_array().unwrap().is_empty(),
            "{kind}"
        );
        let sc = &j["scope"];
        assert!(sc["data"].as_str().unwrap().contains("synthetic-seed"));
        assert!(
            sc["user"]
                .as_str()
                .unwrap()
                .contains("one operating-system user")
        );
        assert!(sc["signer"].as_str().unwrap().contains("key file"));
    }
    // A drill leaves nothing behind in a registered root: the throwaway scope was discarded.
    assert!(!m.root.join("registry.json").exists());
    let leftover: Vec<_> = std::fs::read_dir(&m.root).unwrap().collect();
    assert!(leftover.is_empty(), "{leftover:?}");
    // An unknown kind is a usage error.
    assert_eq!(code(&m.m(&["drill", "--kind", "nope"])), 64);
}

#[test]
fn drill_findings_are_specific() {
    let m = M::new();
    let get = |kind: &str| run_report(&m, &["--json", "drill", "--kind", kind]).to_string();
    let t = get("truncated-tail");
    assert!(
        t.contains("exceeds 5 entries") && t.contains("operator's copy"),
        "{t}"
    );
    let c = get("missing-checkpoint");
    assert!(
        c.contains("byte for byte the same") && c.contains("3 entries follow the last checkpoint"),
        "{c}"
    );
    let i = get("lost-index");
    assert!(i.contains("1 of 1 local occurrence rows"), "{i}");
    let b = get("bad-key");
    assert!(b.contains("nothing here can continue the chain"), "{b}");
}

#[test]
fn the_restore_backup_drill_replays_only_the_active_hold() {
    let m = M::new();
    let j = run_report(
        &m,
        &["--json", "drill", "--kind", "restore-backup", "--keep"],
    );
    assert_eq!(j["ok"], true, "{j}");
    let all = j.to_string();
    for want in [
        "positive control found",
        "the released record is not withheld again",
        "not tested: ",
        "backups and snapshots",
    ] {
        assert!(all.contains(want), "{want}: {all}");
    }
    // The store after the run: the held record is a placeholder, the released one and the control are intact.
    let dir = std::fs::read_dir(&m.root).unwrap().next().unwrap();
    let store = dir.unwrap().path().join("drill/store/records.md");
    let store = std::fs::read_to_string(store).unwrap();
    assert!(!store.contains("Zorvane"), "{store}");
    assert!(store.contains("[withheld W-"), "{store}");
    assert!(
        store.contains("Quillet") && store.contains("opens at eight"),
        "{store}"
    );
}

#[test]
fn the_rotation_rehearsal_runs_each_step_and_says_where_it_ran() {
    let m = M::new();
    let j = run_report(&m, &["--json", "rehearse-rotation"]);
    assert_eq!(j["ok"], true, "{j}");
    let steps = j["steps"].as_array().unwrap();
    assert!(steps.len() >= 8, "{j}");
    let all = j.to_string();
    for want in [
        "signed by A names key B",
        "verifies from key A alone",
        "a verifier given only key B refuses",
        "evidence bundle for a claim recorded before the rotation",
        "evidence bundle for a claim recorded after the rotation",
        "does not follow a rotation",
    ] {
        assert!(all.contains(want), "{want}");
    }
    assert!(
        j["scope"]["store"]
            .as_str()
            .unwrap()
            .contains("throwaway scope")
    );
    // Text form, kept scope.
    let t = m.m(&["rehearse-rotation", "--keep"]);
    assert_eq!(code(&t), 0, "{}", text(&t));
    assert!(text(&t).contains("result: every step behaved as the runbook says"));
    let kept: Vec<_> = std::fs::read_dir(&m.root).unwrap().collect();
    assert_eq!(kept.len(), 1);
    // Both exports, read by the second verifier with the two keys.
    let dir = kept[0].as_ref().unwrap().path();
    let key = |name: &str| std::fs::read_to_string(dir.join("drill/keys").join(name)).unwrap();
    let (a, b) = (key("origin.pub"), key("key.pub"));
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../spec/verifier/verify.mjs");
    for bundle in ["bundle-before-the-rotation", "bundle-after-the-rotation"] {
        let out = std::process::Command::new("node")
            .arg(&script)
            .arg(dir.join(bundle))
            .args(["--key", a.trim(), "--key", b.trim(), "--require-key"])
            .output();
        // Skipped only when node cannot be started; CI's Rust runners have it.
        let Ok(out) = out else { return };
        let v: Value = serde_json::from_slice(&out.stdout)
            .unwrap_or_else(|_| panic!("{}", String::from_utf8_lossy(&out.stderr)));
        assert_eq!(out.status.code(), Some(0), "{bundle}: {v}");
        assert_eq!(v["result"], "holds", "{bundle}: {v}");
    }
}

// ---------------------------------------------------------------- operators and incomplete operations

fn id_after(t: &str, prefix: &str, len: Option<usize>) -> String {
    t.split_whitespace()
        .find(|w| w.starts_with(prefix) && len.is_none_or(|l| w.len() == l))
        .unwrap()
        .trim_end_matches(['.', ',', ':'])
        .to_string()
}

#[test]
fn incomplete_operations_need_an_operator_and_the_vault_stays_inside_the_scope() {
    let m = M::new();
    let a = m.create("acme");
    // No operation yet: nothing incomplete, exit 0.
    let o = m.m(&["incomplete", "--scope", "acme"]);
    assert_eq!(code(&o), 0, "{}", text(&o));
    assert!(text(&o).contains("0 incomplete"), "{}", text(&o));

    const MARK: &str = "Zorvane retainer rate is 4.75 per cent";
    std::fs::create_dir_all(a.join("notes")).unwrap();
    std::fs::write(a.join("notes/a.md"), format!("The {MARK} for year two.\n")).unwrap();
    let plan = m.ordinary(
        "acme",
        &[
            "unlearn",
            "plan",
            "--text",
            &format!("The {MARK} for the second contract year."),
            "--marker",
            MARK,
            "--paths",
            "notes/a.md",
        ],
    );
    assert_eq!(code(&plan), 0, "{}", text(&plan));
    let draft = id_after(&text(&plan), "P-", Some(10));
    let applied = m.ordinary("acme", &["unlearn", "apply", &draft, "--yes"]);
    assert!(matches!(code(&applied), 0 | 3), "{}", text(&applied));
    let w = id_after(&text(&applied), "W-", None);
    // An edit to the placeholder makes restore fail, which leaves the withholding partly applied.
    let file = std::fs::read_to_string(a.join("notes/a.md")).unwrap();
    std::fs::write(
        a.join("notes/a.md"),
        file.replace(&format!("{w} #0]"), &format!("{w} #0 edited]")),
    )
    .unwrap();
    assert_eq!(code(&m.ordinary("acme", &["unlearn", "restore", &w])), 3);
    // The withholding's vault is a directory of the scope.
    assert!(a.join("home/vault").is_dir());

    let o = m.m(&["incomplete", "--scope", "acme"]);
    assert_eq!(code(&o), 3, "{}", text(&o));
    assert!(
        text(&o).contains(&w) && text(&o).contains("operator NONE"),
        "{}",
        text(&o)
    );
    assert!(
        text(&o).contains("1 incomplete, 1 without an operator"),
        "{}",
        text(&o)
    );
    // Naming an operator clears the exit code, and the age is printed.
    let n = m.m(&["operator", "--scope", "acme", "--op", &w, "--name", "alice"]);
    assert_eq!(code(&n), 0, "{}", text(&n));
    assert_eq!(mode(&a.join("operators.json")), 0o600);
    let o = m.m(&["--json", "incomplete", "--scope", "acme"]);
    assert_eq!(code(&o), 0, "{}", text(&o));
    let j = json(&o);
    assert_eq!(j["incomplete"][0]["operator"], "alice");
    assert_eq!(j["without_operator"], 0);
    assert!(j["incomplete"][0]["age_seconds"].is_u64(), "{j}");
    // A bad operation id or name is refused.
    assert_eq!(
        code(&m.m(&["operator", "--scope", "acme", "--op", "P-1", "--name", "x"])),
        64
    );
    assert_eq!(
        code(&m.m(&["operator", "--scope", "acme", "--op", &w, "--name", " "])),
        64
    );
    // The scope's ledger still verifies after the unlearn receipts the ordinary writer appended.
    assert_eq!(code(&m.m(&["verify", "--scope", "acme"])), 0);
}

// ---------------------------------------------------------------- words

#[test]
fn the_new_prose_and_strings_avoid_the_banned_words_and_icons() {
    let here = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files: Vec<PathBuf> = std::fs::read_dir(here.join("src/managed"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    files.push(here.join("../../docs/ops/RUNBOOK.md"));
    files.push(here.join("../../docs/site/content/docs/managed.mdx"));
    for f in files {
        let s = std::fs::read_to_string(&f).unwrap_or_else(|e| panic!("{}: {e}", f.display()));
        no_banned(&f.display().to_string(), &s);
        if f.extension().is_some_and(|e| e == "md" || e == "mdx") {
            assert!(s.is_ascii(), "{} has a non-ASCII character", f.display());
        }
    }
}
