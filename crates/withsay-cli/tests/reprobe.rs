//! Contract §9 `check` with no text, as amended for the framework review: a claim re-probed to CONTRADICTED gets
//! its erratum (D14), and a STALE claim is re-probed (§3, `Stale` then `Agrees` or `Conflicts`).

mod common;
use common::*;
use std::path::{Path, PathBuf};

/// A clean tree and one VERIFIED claim about it, recorded in session s1.
fn verified_clean(e: &Env) -> PathBuf {
    let repo = e.fixture();
    e.git(&repo, &["commit", "-q", "-m", "staged"]);
    e.init(&repo);
    // The hook settings `init` writes would be an untracked file.
    std::fs::write(repo.join(".git/info/exclude"), ".claude/\n").unwrap();
    let input = stop_json("s1", &repo, "The working tree is clean.");
    e.run(&repo, &["hook", "claude-code", "stop"], Some(&input));
    assert_eq!(receipts(&repo), ["VERIFIED"]);
    repo
}

/// Each receipt of the log, in order: its verdict, or `erratum <action>`.
fn receipts(repo: &Path) -> Vec<String> {
    std::fs::read_to_string(repo.join(".withsay/log/entries.jsonl"))
        .unwrap()
        .lines()
        .map(|l| {
            let st = withsay_ledger::open_unverified(l.as_bytes()).unwrap();
            let p = serde_json::to_value(st.predicate).unwrap();
            match p["verdict"].as_str() {
                Some(v) => v.to_string(),
                None => format!("erratum {}", p["action"].as_str().unwrap()),
            }
        })
        .collect()
}

fn check(e: &Env, repo: &Path) -> i32 {
    let out = e.run(repo, &["check"], None);
    out.status.code().unwrap()
}

/// What a later session is told.
fn told(e: &Env, repo: &Path) -> String {
    let input = session_start_json("s2", repo);
    stdout(&e.run(repo, &["errata", "--inject", "claude-code"], Some(&input)))
}

fn write(repo: &Path, file: &str, text: &str) {
    std::fs::write(repo.join(file), text).unwrap();
}

#[test]
fn a_reprobe_that_contradicts_creates_the_erratum_once() {
    let e = Env::new();
    let repo = verified_clean(&e);
    assert_eq!(told(&e, &repo), "{}");

    write(&repo, "README.md", "changed\n");
    assert_eq!(check(&e, &repo), 2);
    let want = ["VERIFIED", "STALE", "CONTRADICTED", "erratum create"];
    assert_eq!(receipts(&repo), want);
    assert!(told(&e, &repo).contains("working tree is clean"));

    // Another observation, still contradicted: a new verdict and no second erratum.
    write(&repo, "src.txt", "changed too\n");
    assert_eq!(check(&e, &repo), 2);
    assert_eq!(receipts(&repo)[4..], ["STALE", "CONTRADICTED"]);
    assert_eq!(e.run(&repo, &["verify"], None).status.code(), Some(0));
}

#[test]
fn a_stale_claim_is_reprobed() {
    let e = Env::new();
    let repo = verified_clean(&e);
    // An untracked file decides neither way: the claim is left STALE.
    write(&repo, "new.txt", "x\n");
    check(&e, &repo);
    assert_eq!(receipts(&repo), ["VERIFIED", "STALE"]);
    // Still neither way: nothing more is signed.
    check(&e, &repo);
    assert_eq!(receipts(&repo), ["VERIFIED", "STALE"]);

    std::fs::remove_file(repo.join("new.txt")).unwrap();
    assert_eq!(check(&e, &repo), 0);
    assert_eq!(receipts(&repo), ["VERIFIED", "STALE", "VERIFIED"]);
}

#[test]
fn a_stale_claim_can_be_contradicted_and_then_withdrawn() {
    let e = Env::new();
    let repo = verified_clean(&e);
    write(&repo, "new.txt", "x\n");
    check(&e, &repo);
    write(&repo, "README.md", "changed\n");
    assert_eq!(check(&e, &repo), 2);
    let so_far = ["VERIFIED", "STALE", "CONTRADICTED", "erratum create"];
    assert_eq!(receipts(&repo), so_far);

    // STALE again, with its erratum still active.
    write(&repo, "README.md", "hello\n");
    check(&e, &repo);
    assert_eq!(receipts(&repo)[4..], ["STALE"]);
    std::fs::remove_file(repo.join("new.txt")).unwrap();
    assert_eq!(check(&e, &repo), 0);
    assert_eq!(receipts(&repo)[5..], ["VERIFIED", "erratum withdraw"]);
    assert_eq!(told(&e, &repo), "{}");
    assert_eq!(e.run(&repo, &["verify"], None).status.code(), Some(0));
}
