//! Recovery drills and the key-rotation rehearsal. Each one builds a throwaway scope, writes synthetic receipts
//! (`managed record`), breaks one thing, runs the documented recovery and reports what was and was not recovered.
//! Nothing here touches a scope that is registered in a real root: the scope lives in a directory made for the run.

use super::custody::{self, Custody};
use super::log;
use super::rotate;
use super::scope::{Root, Scope, private_dir};
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use withsay_core::{ArtifactKind, Occurrence, Stage, VERSION, new_id, now_rfc3339};
use withsay_ledger::{Ledger, PublicKey, VerifyReport};

pub const KINDS: [&str; 5] = [
    "lost-index",
    "truncated-tail",
    "missing-checkpoint",
    "bad-key",
    "restore-backup",
];

pub struct Rep {
    kind: String,
    /// What the throwaway scope held.
    data: &'static str,
    steps: Vec<(String, bool, String)>,
    recovered: Vec<String>,
    not_recovered: Vec<String>,
}

impl Rep {
    fn new(kind: &str) -> Rep {
        Rep {
            kind: kind.into(),
            data: "synthetic-seed receipts written by `managed record`",
            steps: Vec::new(),
            recovered: Vec::new(),
            not_recovered: Vec::new(),
        }
    }
    /// A step: `held` is whether what the runbook says would happen did happen.
    fn step(&mut self, name: &str, held: bool, detail: impl Into<String>) {
        self.steps.push((name.into(), held, detail.into()));
    }
    pub fn ok(&self) -> bool {
        self.steps.iter().all(|s| s.1)
    }

    pub fn json(&self, ran_in: &Path) -> Value {
        json!({
            "report": format!("withsay managed {}", self.kind),
            "ok": self.ok(),
            "scope": {
                "ran_on": "the machine that ran this command",
                "store": format!("a throwaway scope directory, {}", ran_in.display()),
                "user": "one operating-system user: the scope's files are readable by that user and by any process it runs",
                "release": format!("withsay {VERSION}"),
                "data": self.data,
                "signer": "a key file (no external signer was used)",
            },
            "steps": self.steps.iter().enumerate().map(|(i, (n, h, d))| json!({"n": i + 1, "step": n, "held": h, "detail": d})).collect::<Vec<_>>(),
            "recovered": self.recovered,
            "not_recovered": self.not_recovered,
            "not_established": [
                "behaviour on another file system, machine class or under load",
                "recovery from the operator's real backups, which this run did not have",
                "any fault other than the one injected here",
            ],
        })
    }

    pub fn text(&self, ran_in: &Path) -> String {
        let mut s = format!(
            "withsay managed {} (throwaway scope in {}, synthetic receipts, withsay {VERSION})\n",
            self.kind,
            ran_in.display()
        );
        for (i, (n, h, d)) in self.steps.iter().enumerate() {
            s += &format!(
                "  {}. {} [{}] {d}\n",
                i + 1,
                n,
                if *h { "held" } else { "DID NOT HOLD" }
            );
        }
        for r in &self.recovered {
            s += &format!("recovered: {r}\n");
        }
        for r in &self.not_recovered {
            s += &format!("not recovered: {r}\n");
        }
        s += "not established: other file systems, machine classes and load; recovery from real backups; any other fault\n";
        s += &format!(
            "result: {}\n",
            if self.ok() {
                "every step behaved as the runbook says"
            } else {
                "a step did not behave as the runbook says"
            }
        );
        s
    }
}

// ------------------------------------------------------------------ helpers

fn trusted(scope: &Scope) -> Result<Vec<PublicKey>, String> {
    Ok(vec![
        PublicKey::load(&scope.keys()?.join("origin.pub")).map_err(|e| e.to_string())?,
    ])
}

pub fn verify(scope: &Scope) -> Result<VerifyReport, String> {
    Ok(withsay_ledger::verify(&scope.ledger()?, &trusted(scope)?))
}

pub fn summary(r: &VerifyReport) -> String {
    if r.ok() {
        return format!(
            "ok, {} entries, {} checkpoints, {} entries after the last checkpoint",
            r.entries, r.checkpoints, r.unchecked_tail
        );
    }
    let f = &r.failures[0];
    format!(
        "fails with {} problem(s), {} entries, {} checkpoints; first: step {} {}: {}",
        r.failures.len(),
        r.entries,
        r.checkpoints,
        f.step,
        f.at,
        f.message
    )
}

/// A throwaway root and scope under `base`.
fn throwaway(base: &Path) -> Result<(PathBuf, Scope), String> {
    let dir = base.join(format!("drill-{}", new_id().to_lowercase()));
    let root = Root::open(&dir, true)?;
    let scope = root.create("drill")?;
    custody::init(&scope, None)?;
    Ok((dir, scope))
}

/// `batches` receipts then a checkpoint, for each batch. Returns the claim ids in order.
fn seed(scope: &Scope, c: &dyn Custody, batches: &[usize]) -> Result<Vec<String>, String> {
    let mut ids = Vec::new();
    for (b, n) in batches.iter().enumerate() {
        for i in 0..*n {
            ids.push(log::append_note(scope, c, &format!("synthetic-seed note {b}.{i}"))?.1);
        }
        log::checkpoint(scope, c)?;
    }
    Ok(ids)
}

fn keep_copy(scope: &Scope) -> Result<(), String> {
    private_dir(&scope.file("copy")?)?;
    for f in ["entries.jsonl", "checkpoints.txt", "origin"] {
        fs::copy(
            scope.file(&format!(".withsay/log/{f}"))?,
            scope.file(&format!("copy/{f}"))?,
        )
        .map_err(|e| e.to_string())?;
    }
    Ok(())
}

// ------------------------------------------------------------------ drills

fn lost_index(scope: &Scope, c: &dyn Custody, r: &mut Rep) -> Result<(), String> {
    let ids = seed(scope, c, &[3, 3])?;
    let dir = scope.ledger()?;
    let evidence = Occurrence {
        id: None,
        claim_id: ids[0].clone(),
        artifact_kind: ArtifactKind::Memory,
        locator: "synthetic-seed/notes.md".into(),
        byte_start: Some(0),
        byte_end: Some(12),
        similarity: 1.0,
        stage: Stage::Exact,
        first_seen: now_rfc3339(),
        derived_from: None,
    };
    let (rows, size) = {
        let l = Ledger::open(&dir).map_err(|e| e.to_string())?;
        l.index()
            .put_occurrences(&ids[0], std::slice::from_ref(&evidence))
            .map_err(|e| e.to_string())?;
        (
            l.index()
                .occurrences(&ids[0])
                .map_err(|e| e.to_string())?
                .len(),
            l.size(),
        )
    };
    r.step(
        "before the fault: receipts indexed, local evidence rows held",
        size == 6 && rows == 1,
        format!("{size} receipts, {rows} local occurrence row"),
    );
    for f in ["index.sqlite", "index.sqlite-wal", "index.sqlite-shm"] {
        let _ = fs::remove_file(dir.join(f));
    }
    r.step(
        "fault: index.sqlite and its journal files deleted",
        !dir.join("index.sqlite").exists(),
        "the log files were not touched",
    );
    let v = verify(scope)?;
    r.step(
        "verify reads only the log files, so it does not depend on the index",
        v.ok(),
        summary(&v),
    );
    let l = Ledger::open(&dir).map_err(|e| e.to_string())?;
    let (size2, claim) = (
        l.size(),
        l.index()
            .claim(&ids[0])
            .map_err(|e| e.to_string())?
            .is_some(),
    );
    r.step(
        "recovery: opening the ledger rebuilds the index from the log",
        size2 == 6 && claim,
        format!("{size2} receipts indexed; a claim is found by its id: {claim}"),
    );
    let rows2 = l
        .index()
        .occurrences(&ids[0])
        .map_err(|e| e.to_string())?
        .len();
    let next = log::append_note(scope, c, "synthetic-seed note after recovery")?.0;
    r.step(
        "an append after recovery continues the chain",
        next == 6,
        format!("new entry index {next}"),
    );
    r.recovered.push(format!(
        "all {size2} receipts and their index rows, rebuilt from log/entries.jsonl"
    ));
    r.not_recovered.push(format!(
        "{} of {rows} local occurrence rows: they are unsigned local evidence that only a new trace writes",
        rows - rows2.min(rows)
    ));
    Ok(())
}

fn truncated_tail(scope: &Scope, c: &dyn Custody, r: &mut Rep) -> Result<(), String> {
    seed(scope, c, &[3, 3])?;
    keep_copy(scope)?;
    let path = scope.file(".withsay/log/entries.jsonl")?;
    let whole = fs::read(&path).map_err(|e| e.to_string())?;
    let v = verify(scope)?;
    r.step(
        "before the fault: the log verifies",
        v.ok() && v.entries == 6,
        summary(&v),
    );
    let f = fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .map_err(|e| e.to_string())?;
    f.set_len(whole.len() as u64 - 40)
        .map_err(|e| e.to_string())?;
    drop(f);
    let v = verify(scope)?;
    r.step(
        "fault: the last 40 bytes of entries.jsonl cut off; verify reports it",
        !v.ok(),
        summary(&v),
    );
    let refused = log::append_note(scope, c, "synthetic-seed note").err();
    r.step(
        "an append is refused while the last line is incomplete",
        refused.is_some_and(|e| e.contains("incomplete line")),
        "no entry was written",
    );
    // Recovery 1: keep what was cut, return to the last complete line.
    let cut = fs::read(&path).map_err(|e| e.to_string())?;
    let keep = cut.iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1);
    private_dir(&scope.file("recovered")?)?;
    fs::write(scope.file("recovered/entries.tail")?, &cut[keep..]).map_err(|e| e.to_string())?;
    let f = fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .map_err(|e| e.to_string())?;
    f.set_len(keep as u64).map_err(|e| e.to_string())?;
    drop(f);
    let v = verify(scope)?;
    let per_entry = v.failures.iter().all(|f| f.step != 2 && f.step != 5);
    r.step(
        "recovery without a copy: cut back to the last complete line; the five entries left check one by one",
        v.entries == 5 && per_entry,
        summary(&v),
    );
    r.step(
        "the checkpoint that covered the lost entry still cannot be checked",
        !v.ok() && v.failures.iter().any(|f| f.step == 3),
        "a checkpoint signed over 6 entries stays in log/checkpoints.txt",
    );
    r.not_recovered.push("entry 5, when no copy exists: its bytes are in recovered/entries.tail only as a partial line, and the signed checkpoint over 6 entries cannot be checked until the entry is back".into());
    // Recovery 2: the operator's copy.
    let copy = scope.read("copy/entries.jsonl")?;
    let now = fs::read(&path).map_err(|e| e.to_string())?;
    let prefix = copy.starts_with(&now);
    r.step(
        "recovery with the operator's copy: the copy starts with the bytes that remain",
        prefix,
        format!("{} bytes remain of {}", now.len(), copy.len()),
    );
    if prefix {
        fs::write(&path, &copy).map_err(|e| e.to_string())?;
    }
    let v = verify(scope)?;
    r.step(
        "after restoring from the copy the log verifies",
        v.ok() && v.entries == 6,
        summary(&v),
    );
    if v.ok() {
        r.recovered.push("entry 5 and the checkpoint over 6 entries, from the operator's copy (the copy was made before the fault)".into());
    }
    Ok(())
}

fn checkpoint_records(scope: &Scope) -> Result<String, String> {
    String::from_utf8(scope.read(".withsay/log/checkpoints.txt")?).map_err(|e| e.to_string())
}

fn missing_checkpoint(scope: &Scope, c: &dyn Custody, r: &mut Rep) -> Result<(), String> {
    seed(scope, c, &[3, 3])?;
    let path = scope.file(".withsay/log/checkpoints.txt")?;
    let original = checkpoint_records(scope)?;
    let lines: Vec<&str> = original.split_inclusive('\n').collect();
    let v = verify(scope)?;
    r.step(
        "before the fault: two checkpoints, the log verifies",
        v.ok() && v.checkpoints == 2,
        summary(&v),
    );
    fs::write(&path, lines[..lines.len() - 7].concat()).map_err(|e| e.to_string())?;
    let v = verify(scope)?;
    r.step(
        "fault 1: the newest checkpoint record dropped; verify holds and warns that 3 entries follow the last checkpoint",
        v.ok() && v.unchecked_tail == 3,
        summary(&v),
    );
    let ledger = Ledger::open(&scope.ledger()?).map_err(|e| e.to_string())?;
    r.step(
        "the coverage check names the same gap",
        ledger.coverage() == Ok(3),
        format!("{:?}", ledger.coverage()),
    );
    log::checkpoint(scope, c)?;
    let v = verify(scope)?;
    let same = checkpoint_records(scope)? == original;
    r.step(
        "recovery: a new checkpoint signed over all 6 entries",
        v.ok() && v.unchecked_tail == 0,
        summary(&v),
    );
    r.step(
        "the new record compared with the one that was lost",
        true,
        if same {
            "byte for byte the same (same key, same entries, same config hash)"
        } else {
            "different bytes"
        },
    );
    r.recovered.push(
        "the checkpoint at size 6, signed again by the scope key over the same entries".into(),
    );
    // Fault 2: the whole file.
    fs::write(&path, "").map_err(|e| e.to_string())?;
    let v = verify(scope)?;
    r.step(
        "fault 2: checkpoints.txt emptied; verify fails because no checkpoint covers the entries",
        !v.ok(),
        summary(&v),
    );
    log::checkpoint(scope, c)?;
    let v = verify(scope)?;
    r.step(
        "recovery: one checkpoint over all entries",
        v.ok() && v.checkpoints == 1,
        summary(&v),
    );
    r.not_recovered.push("the earlier checkpoint at size 3: a later checkpoint covers the same entries, and anything anchored elsewhere that named the old record is unaffected".into());
    r.not_recovered.push("the time each lost checkpoint was first signed: the file holds no time, and the new one carries none".into());
    Ok(())
}

#[cfg(unix)]
fn set_mode(p: &Path, mode: u32) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(p, fs::Permissions::from_mode(mode)).map_err(|e| e.to_string())
}

fn bad_key(scope: &Scope, c: &dyn Custody, r: &mut Rep) -> Result<(), String> {
    seed(scope, c, &[2, 2])?;
    let keys = scope.keys()?;
    let key = keys.join("key");
    let original = fs::read(&key).map_err(|e| e.to_string())?;
    let v = verify(scope)?;
    r.step(
        "before the fault: four entries verify",
        v.ok() && v.entries == 4,
        summary(&v),
    );
    #[cfg(unix)]
    {
        set_mode(&key, 0o640)?;
        let e = custody::load(scope).err();
        r.step(
            "fault 1: key file readable by group; the scope refuses to load it",
            e.is_some(),
            e.unwrap_or_default(),
        );
        set_mode(&key, 0o600)?;
        let n = log::append_note(
            scope,
            &*custody::load(scope)?,
            "synthetic-seed note after mode fix",
        )?
        .0;
        r.step(
            "recovery: owner-only mode restored, signing works",
            n == 4,
            format!("new entry index {n}"),
        );
        r.recovered
            .push("signing with the same key after the file mode was restored".into());
    }
    // Fault 2: a different, valid key in the key file; key.pub still names the scope's key.
    let other = withsay_ledger::Signer::generate();
    let other_dir = scope.file("other-key")?;
    other.save(&other_dir).map_err(|e| e.to_string())?;
    fs::copy(other_dir.join("key"), &key).map_err(|e| e.to_string())?;
    let before = verify(scope)?.entries;
    let e = custody::load(scope).err();
    let after = verify(scope)?.entries;
    r.step(
        "fault 2: another valid key placed in keys/key; it is refused before anything is signed",
        e.is_some() && before == after,
        format!(
            "{}; entries before and after: {before}, {after}",
            e.unwrap_or_default()
        ),
    );
    fs::write(&key, &original).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    set_mode(&key, 0o600)?;
    let n = log::append_note(
        scope,
        &*custody::load(scope)?,
        "synthetic-seed note after key restore",
    )?
    .0;
    r.step(
        "recovery: the key file put back from the owner's copy, signing works",
        n == before,
        format!("new entry index {n}"),
    );
    r.recovered
        .push("signing with the scope key after its file was put back from a copy".into());
    // Fault 3: the key file is missing and there is no copy.
    fs::remove_file(&key).map_err(|e| e.to_string())?;
    let e = custody::load(scope).err();
    let v = verify(scope)?;
    r.step(
        "fault 3: key file missing and no copy; the scope cannot sign",
        e.is_some(),
        e.unwrap_or_default(),
    );
    r.step(
        "the history still verifies against the public key",
        v.ok(),
        summary(&v),
    );
    r.not_recovered.push("the ability to add entries to this ledger without the old key: a rotation entry must be signed by the old key, so nothing here can continue the chain; starting a new ledger under a new key is the operator's decision and is not done by this command".into());
    fs::write(&key, &original).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    set_mode(&key, 0o600)?;
    Ok(())
}

// The drill's store: a record that stays withheld, one whose hold is released, and a positive control.
const STORE: &str = "store/records.md";
const HELD: &str = "synthetic-seed: the Zorvane retainer rate is 4.75 per cent.";
const RELEASED: &str = "synthetic-seed: the Quillet deposit is held for nine weeks.";
const CONTROL: &str = "synthetic-seed: the office opens at eight on weekdays.";

/// One `withsay unlearn` command that reads and writes nothing outside the scope. Its stdout, which is JSON with
/// `--json`; the exit code is left to the caller's reading of it (a check that finds something exits non-zero).
fn unlearn(exe: &Path, scope: &Scope, args: &[&str]) -> Result<String, String> {
    let home = scope.dir.join("home");
    let mut c = Command::new(exe);
    c.arg("unlearn").args(args).current_dir(&scope.dir);
    for name in ["HOME", "XDG_CONFIG_HOME", "CLAUDE_CONFIG_DIR", "CODEX_HOME"] {
        c.env(name, &home);
    }
    for (k, v) in scope.env() {
        c.env(k, v);
    }
    let out = c.output().map_err(|e| e.to_string())?;
    if !out.status.success() && out.stdout.is_empty() {
        return Err(format!(
            "unlearn {}: {}",
            args.first().unwrap_or(&""),
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn reply(exe: &Path, scope: &Scope, args: &[&str]) -> Result<Value, String> {
    let mut args = args.to_vec();
    args.push("--json");
    let text = unlearn(exe, scope, &args)?;
    serde_json::from_str(&text).map_err(|e| format!("unlearn {}: {e}", args[0]))
}

/// Plans and applies a hold on the text of `file`; returns its id.
fn hold(exe: &Path, scope: &Scope, file: &str, label: &str) -> Result<String, String> {
    let plan = reply(
        exe,
        scope,
        &[
            "plan",
            "--text-file",
            file,
            "--paths",
            STORE,
            "--label",
            label,
        ],
    )?;
    let draft = plan["draft"].as_str().ok_or("unlearn plan: no draft")?;
    let done = reply(exe, scope, &["apply", draft, "--yes"])?;
    done["id"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| "unlearn apply: no id".into())
}

/// What `unlearn verify` answers about `id` when the store's lines are what a reader would get.
fn check(exe: &Path, scope: &Scope, id: &str) -> Result<Value, String> {
    let store = String::from_utf8(scope.read(STORE)?).map_err(|e| e.to_string())?;
    let items: Vec<Value> = store
        .lines()
        .enumerate()
        .map(|(i, text)| json!({"id": i.to_string(), "text": text}))
        .collect();
    let request = json!({
        "routes": [{"kind": "retrieval", "name": "file:records", "queries": ["rate"], "items": items,
                    "complete": true}],
        "control": {"source": {"id": "control", "text": CONTROL}, "markers": [CONTROL]},
        "unobserved": ["backups and snapshots other than the copy restored here"],
    });
    scope.write("verify.json", request.to_string().as_bytes())?;
    reply(exe, scope, &["verify", id, "--request", "verify.json"])
}

fn restore_backup(scope: &Scope, r: &mut Rep) -> Result<(), String> {
    r.data = "three synthetic-seed records in a store file of the scope; receipts written by `withsay unlearn`";
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let store = || String::from_utf8(scope.read(STORE)?).map_err(|e| e.to_string());
    let records = format!("{HELD}\n{RELEASED}\n{CONTROL}\n");
    private_dir(&scope.file("store")?)?;
    scope.write(STORE, records.as_bytes())?;
    // The older copy of the store, taken before any hold.
    let backup = records.clone();

    scope.write("held.txt", HELD.as_bytes())?;
    scope.write("released.txt", RELEASED.as_bytes())?;
    let kept = hold(&exe, scope, "held.txt", "stays")?;
    let released = hold(&exe, scope, "released.txt", "released")?;
    let now = store()?;
    r.step(
        "before the fault: two records withheld",
        !now.contains(HELD) && !now.contains(RELEASED) && now.contains(CONTROL),
        format!("{kept} and {released}"),
    );
    reply(&exe, scope, &["restore", &released])?;
    let now = store()?;
    r.step(
        "one hold released: its record is back, the other stays withheld",
        !now.contains(HELD) && now.contains(RELEASED),
        format!("{released} restored"),
    );

    scope.write(STORE, backup.as_bytes())?;
    let found = check(&exe, scope, &kept)?;
    r.step(
        "fault: the older copy restored over the store; a check of the active hold finds its record again",
        found["status"] == "found",
        format!("status {}", found["status"].as_str().unwrap_or("?")),
    );

    // Recovery, before any reader: every hold still active is applied to the restored copy. A new hold, under its
    // own label: the old one already reads applied, and releasing it first would open its guard.
    let listed = reply(&exe, scope, &["list"])?;
    let active: Vec<&str> = listed["withholdings"]
        .as_array()
        .ok_or("unlearn list: no withholdings")?
        .iter()
        .filter(|w| w["state"] == "applied" || w["state"] == "partly_applied")
        .filter_map(|w| w["id"].as_str())
        .collect();
    let mut replayed = Vec::new();
    for id in &active {
        // Beside the scope: `show` refuses to write withheld text inside the repository.
        let out = scope.dir.with_file_name("replay.txt");
        let file = out.display().to_string();
        unlearn(&exe, scope, &["show", id, "--content", "--out", &file])?;
        let content = fs::read_to_string(&out).map_err(|e| e.to_string())?;
        // "subject <label>:\n<text>\naction 0:\n..."
        let subject = content
            .split_once('\n')
            .and_then(|(_, rest)| rest.split_once("\naction "))
            .ok_or("unlearn show: no subject in the content")?
            .0;
        fs::write(&out, subject).map_err(|e| e.to_string())?;
        replayed.push(hold(&exe, scope, &file, &format!("replay of {id}"))?);
        fs::remove_file(&out).map_err(|e| e.to_string())?;
    }
    r.step(
        "recovery: every active hold replayed on the restored copy before any reader",
        active == [kept.as_str()] && !store()?.contains(HELD),
        format!("{} replayed as {}", active.join(", "), replayed.join(", ")),
    );
    let after = check(&exe, scope, &kept)?;
    let route = &after["routes"][0];
    r.step(
        "positive control found, the held record not observed on the tested route",
        route["control"]["rule"] == "control_found" && route["rule"] == "not_observed",
        format!(
            "route {}; control {}",
            route["rule"].as_str().unwrap_or("?"),
            route["control"]["rule"].as_str().unwrap_or("?")
        ),
    );
    r.step(
        "the released record is not withheld again",
        store()?.lines().any(|l| l == RELEASED),
        format!("{released} was not replayed and its record reads as before"),
    );
    let excluded: Vec<&str> = ["never_observed", "unobserved"]
        .iter()
        .filter_map(|k| after[*k].as_array())
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    r.recovered.push(format!(
        "the active hold {kept}, applied again to the restored copy as {}",
        replayed.join(", ")
    ));
    r.not_recovered
        .push(format!("not tested: {}", excluded.join("; ")));
    r.not_recovered.push(format!(
        "{kept} still reads applied although the copy replaced its placeholder; its guard stays and the replay holds the record now. Name an owner for both"
    ));
    Ok(())
}

/// Runs one drill in a throwaway scope under `base`. Returns the report and the directory used.
pub fn run(kind: &str, base: &Path) -> Result<(Rep, PathBuf), String> {
    if !KINDS.contains(&kind) {
        return Err(format!(
            "unknown drill {kind:?}: one of {}",
            KINDS.join(", ")
        ));
    }
    let (dir, scope) = throwaway(base)?;
    let c = custody::load(&scope)?;
    let mut r = Rep::new(&format!("drill {kind}"));
    match kind {
        "lost-index" => lost_index(&scope, &*c, &mut r)?,
        "truncated-tail" => truncated_tail(&scope, &*c, &mut r)?,
        "missing-checkpoint" => missing_checkpoint(&scope, &*c, &mut r)?,
        "restore-backup" => restore_backup(&scope, &mut r)?,
        _ => bad_key(&scope, &*c, &mut r)?,
    }
    Ok((r, dir))
}

// ------------------------------------------------------------------ rotation rehearsal

fn lineage(exe: &Path, scope: &Scope, args: &[&str]) -> Result<(i32, String), String> {
    let mut c = Command::new(exe);
    c.args(args).current_dir(&scope.dir);
    for (k, v) in scope.env() {
        c.env(k, v);
    }
    let out = c.output().map_err(|e| e.to_string())?;
    Ok((
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
    ))
}

pub fn rehearse_rotation(base: &Path) -> Result<(Rep, PathBuf), String> {
    let (dir, scope) = throwaway(base)?;
    let mut r = Rep::new("rehearse-rotation");
    let a = custody::load(&scope)?;
    let a_id = a.public().key_id();
    let ids = seed(&scope, &*a, &[3])?;
    let v = verify(&scope)?;
    r.step(
        "3 receipts and a checkpoint signed by key A",
        v.ok() && v.entries == 3,
        format!("key A {a_id}; {}", summary(&v)),
    );
    let rot = rotate::rotate(&scope)?;
    let b = custody::load(&scope)?;
    r.step(
        "key rotated: a rotation entry signed by A names key B, then B takes the key file",
        b.public().key_id() == rot.new_key_id && rot.old_key_id == a_id && rot.entry == Some(3),
        format!(
            "rotation entry {}; key B {}",
            rot.entry.unwrap_or_default(),
            rot.new_key_id
        ),
    );
    let retired = scope.file(&format!("keys/retired/{}.key", a_id.replace(':', "-")))?;
    r.step(
        "the old key file is kept under keys/retired/ (withsay does not destroy it)",
        retired.exists(),
        "owner-only file; what to do with it is the owner's decision",
    );
    let late = seed(&scope, &*b, &[3])?;
    let v = verify(&scope)?;
    r.step(
        "3 more receipts and a checkpoint signed by B; the whole ledger verifies from key A alone",
        v.ok() && v.entries == 7 && v.keys.len() == 2,
        summary(&v),
    );
    let only_b = withsay_ledger::verify(&scope.ledger()?, &[b.public()]);
    let early_refused = only_b.failures.iter().any(|f| f.at == "entry 0");
    r.step(
        "a verifier given only key B refuses the entries signed by A (list every key that signed)",
        !only_b.ok() && early_refused,
        summary(&only_b),
    );
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let key_a = scope.file("keys/origin.pub")?.display().to_string();
    let key_b = scope.file("keys/key.pub")?.display().to_string();
    let mut bundles = Vec::new();
    for (label, id) in [
        ("before the rotation", &ids[0]),
        ("after the rotation", &late[0]),
    ] {
        let out = dir
            .join(format!("bundle-{}", label.replace(' ', "-")))
            .display()
            .to_string();
        let subject = format!("claim:{id}");
        let (w, _) = lineage(
            &exe,
            &scope,
            &["lineage", &subject, "--key", &key_a, "--bundle", &out],
        )?;
        let both = [
            "lineage",
            "--check-bundle",
            &out,
            "--key",
            &key_a,
            "--key",
            &key_b,
            "--require-key",
        ];
        let (c, text) = lineage(&exe, &scope, &both)?;
        let line = text
            .lines()
            .find(|l| l.starts_with("bundle:"))
            .unwrap_or("")
            .to_string();
        r.step(
            &format!(
                "an evidence bundle for a claim recorded {label}, checked against keys A and B"
            ),
            w == 0 && c == 0,
            format!("write exit {w}, check exit {c}; {line}"),
        );
        bundles.push(out);
    }
    // The bundle check does not follow a rotation from a key it is given: it needs every key that signed.
    let only_a = [
        "lineage",
        "--check-bundle",
        &bundles[1],
        "--key",
        &key_a,
        "--require-key",
    ];
    let (c, text) = lineage(&exe, &scope, &only_a)?;
    r.step(
        "the same bundle checked against key A alone is refused (the bundle check does not follow a rotation)",
        c != 0,
        format!("check exit {c}; {}", text.lines().find(|l| l.starts_with("bundle:")).unwrap_or("")),
    );
    r.recovered
        .push("signing continued under key B and the older entries still verify from key A".into());
    r.not_recovered.push("nothing was lost in this run; the old key file stays on disk under keys/retired/ until the owner decides what to do with it".into());
    Ok((r, dir))
}

pub fn discard(dir: &Path) {
    let _ = fs::remove_dir_all(dir);
}
