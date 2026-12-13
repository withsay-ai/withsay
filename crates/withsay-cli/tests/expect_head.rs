//! frameworks.md §21.5: `verify --expect-head`, against the committed ledger vector (5 entries, checkpoints over 2
//! and 5). And issue #13: a torn last line is reported, never repaired.

mod common;
use common::Env;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

const ROOT2: &str = "8e95b4bc05f26c9df341597edc02acc3f8a4a6876b94f5453e71d3cd263769bb";
const ROOT5: &str = "af36997bea90ad3174b60e47995d1407283e1f1d1b191264d56104eefc0c8748";
const KEY_A: &str = "withsay-ed25519 11qYAYKxCrfVS/7TyWQHOg7hcvPapiMlrwIaaPcHURo=";

fn vector() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../spec/vectors/ledger/valid/log")
}

/// A copy of the vector with the first `entries` entries and the first `checkpoints` checkpoint records.
fn copy(env: &Env, entries: usize, checkpoints: usize) -> PathBuf {
    let dir = env.root().join(format!("l-{entries}-{checkpoints}/log"));
    std::fs::create_dir_all(&dir).unwrap();
    let take = |name: &str, lines: usize| {
        let text = std::fs::read_to_string(vector().join(name)).unwrap();
        let kept: String = text.split_inclusive('\n').take(lines).collect();
        std::fs::write(dir.join(name), kept).unwrap();
    };
    take("origin", 1);
    take("entries.jsonl", entries);
    take("checkpoints.txt", checkpoints * 7);
    dir.parent().unwrap().to_path_buf()
}

fn verify(env: &Env, ledger: &Path, head: &str, key: &str) -> (i32, Value) {
    let dir = ledger.to_str().unwrap();
    let args = ["--json", "verify", dir, "--key", key, "--expect-head", head];
    let out = env.run(&env.root(), &args, None);
    let v = serde_json::from_slice(&out.stdout)
        .unwrap_or_else(|_| panic!("{}", String::from_utf8_lossy(&out.stderr)));
    (out.status.code().unwrap(), v)
}

#[test]
fn a_matching_head() {
    let env = Env::new();
    let l = copy(&env, 5, 2);
    let (code, v) = verify(&env, &l, &format!("4:{ROOT5}"), KEY_A);
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["ok"], true);
    assert_eq!(v["signatures"], "valid");
    assert_eq!(v["current_state"], "not_established");
    let head = json!({"index": 4, "root": ROOT5});
    assert_eq!(
        v["history"],
        json!({"expected_head": head, "observed_head": head, "consistent": true,
               "unchecked_suffix": [], "missing": []})
    );
    // The root as `log/checkpoints.txt` writes it is read too.
    let b64 = "rzaZe+qQrTF0tg5HmV0UByg+Hx0bGRJk1WEE7vwMh0g=";
    assert_eq!(verify(&env, &l, &format!("4:{b64}"), KEY_A).0, 0);
}

#[test]
fn a_shorter_log_names_the_missing_entries() {
    let env = Env::new();
    // Cut back with its newer checkpoint: nothing inside the log shows that anything is gone.
    let l = copy(&env, 2, 1);
    let (code, v) = verify(&env, &l, &format!("4:{ROOT5}"), KEY_A);
    assert_eq!(code, 4, "{v}");
    assert_eq!(v["ok"], false);
    assert_eq!(v["signatures"], "valid", "{v}");
    assert_eq!(v["history"]["consistent"], false);
    assert_eq!(
        v["history"]["observed_head"],
        json!({"index": 1, "root": ROOT2})
    );
    assert_eq!(v["history"]["missing"], json!([2, 3, 4]));
}

#[test]
fn a_longer_log_has_an_unchecked_suffix() {
    let env = Env::new();
    let l = copy(&env, 5, 2);
    let (code, v) = verify(&env, &l, &format!("1:{ROOT2}"), KEY_A);
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["history"]["consistent"], true);
    assert_eq!(v["history"]["unchecked_suffix"], json!([2, 3, 4]));
    assert_eq!(v["history"]["missing"], json!([]));
    // Another history at that index is not the expected one.
    let (code, v) = verify(&env, &l, &format!("1:{ROOT5}"), KEY_A);
    assert_eq!(code, 4, "{v}");
    assert_eq!(v["history"]["consistent"], false);
}

#[test]
fn a_wrong_key_fails_the_signatures_and_not_the_history() {
    let env = Env::new();
    let l = copy(&env, 5, 2);
    let other = "withsay-ed25519 PUAXw+hDiVqStwqnTRt+vJyYLM8uxJaMwM1V8Sr0Zgw=";
    let (code, v) = verify(&env, &l, &format!("4:{ROOT5}"), other);
    assert_eq!(code, 4, "{v}");
    assert_eq!(v["signatures"], "invalid");
    assert_eq!(v["history"]["consistent"], true);
}

#[test]
fn a_head_that_is_not_one_is_a_usage_error() {
    let env = Env::new();
    let l = copy(&env, 5, 2);
    for head in [
        "4",
        "x:00",
        "4:zz",
        "99999999999:af36997bea90ad3174b60e47995d1407283e1f1d1b191264d56104eefc0c8748",
    ] {
        let args = [
            "verify",
            l.to_str().unwrap(),
            "--key",
            KEY_A,
            "--expect-head",
            head,
        ];
        let out = env.run(&env.root(), &args, None);
        assert_eq!(out.status.code(), Some(64), "{head}");
    }
}

#[test]
fn a_torn_last_line_is_reported_and_not_repaired() {
    let env = Env::new();
    let l = copy(&env, 5, 1);
    let path = l.join("log/entries.jsonl");
    let whole = std::fs::read(&path).unwrap();
    let torn = &whole[..whole.len() - 40];
    std::fs::write(&path, torn).unwrap();
    let at = torn.iter().rposition(|b| *b == b'\n').unwrap() + 1;
    let out = env.run(
        &env.root(),
        &["verify", l.to_str().unwrap(), "--key", KEY_A],
        None,
    );
    let text = String::from_utf8_lossy(&out.stdout);
    assert_eq!(out.status.code(), Some(4), "{text}");
    let want = format!("incomplete last line at byte {at}; 4 entries verified before it");
    assert!(text.contains(&want), "{text}");
    // The fragment is not counted or parsed as an entry.
    assert!(!text.contains("entry 4"), "{text}");
    assert_eq!(std::fs::read(&path).unwrap(), torn);
    assert!(!l.join("index.sqlite").exists());
}
