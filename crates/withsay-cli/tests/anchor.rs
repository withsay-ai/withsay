//! Anchoring (frameworks.md §18, A1–A6). The remote is a local bare repository and Rekor is a
//! loopback fake: no test touches the network or a real remote.

mod common;
mod support;
use base64::prelude::*;
use common::*;
use serde_json::{Value, json};
use sha2::{Digest, Sha512};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use withsay_ledger::merkle::{Hash, inclusion_proof, leaf_hash, root};
use withsay_ledger::{Checkpoint, PublicKey, Signer, note_key_id};

fn user_config(e: &Env, text: &str) {
    let dir = e.home().join(".config/withsay");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("config.toml"), text).unwrap();
}

/// Appends at least one receipt (and its checkpoint) with `withsay check`.
fn receipt(e: &Env, repo: &Path, text: &str) {
    let log = repo.join(".withsay/log/entries.jsonl");
    let before = lines(&log);
    e.run(repo, &["check", text], None);
    assert!(lines(&log) > before, "{text:?} appended nothing");
}

fn origin(repo: &Path) -> PathBuf {
    repo.with_file_name("work-origin.git")
}

/// The remote's refs/withsay/checkpoints, if any.
fn remote_ref(e: &Env, repo: &Path) -> Option<String> {
    let s = e.git(
        &origin(repo),
        &[
            "for-each-ref",
            "--format=%(objectname)",
            "refs/withsay/checkpoints",
        ],
    );
    (!s.is_empty()).then_some(s)
}

fn err(o: &std::process::Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}

fn last_size(repo: &Path) -> u64 {
    let t = std::fs::read_to_string(repo.join(".withsay/log/checkpoints.txt")).unwrap();
    Checkpoint::parse_all(&t).unwrap().last().unwrap().0.size
}

#[test]
fn git_remote_anchor_verify_and_detect_truncation_and_rewrite() {
    let e = Env::new();
    let repo = e.fixture();
    e.init(&repo);
    receipt(&e, &repo, "pushed to origin/main");

    // Off by default (A1): nothing is sent.
    let out = e.run(&repo, &["anchor"], None);
    assert_eq!(out.status.code(), Some(64), "{}", err(&out));
    assert_eq!(remote_ref(&e, &repo), None);

    user_config(&e, "[ledger]\nanchor = \"git-remote\"\n");
    // No remote ref yet: verify fails with `not anchored`.
    let out = e.run(&repo, &["verify", "--against", "git-remote"], None);
    assert_eq!(out.status.code(), Some(4), "{}", stdout(&out));
    assert!(stdout(&out).contains("not anchored"), "{}", stdout(&out));

    let out = e.run(&repo, &["anchor"], None);
    assert_eq!(out.status.code(), Some(0), "{}", err(&out));
    let size1 = last_size(&repo);
    assert_eq!(
        stdout(&out).trim(),
        format!("anchored · size {size1} · pushed to origin")
    );
    let first = remote_ref(&e, &repo).expect("pushed");
    // The anchored commit holds exactly the checkpoints file, as one file, by a fixed identity.
    let o = origin(&repo);
    let ls = e.git(&o, &["ls-tree", "--name-only", &first]);
    assert_eq!(ls, "checkpoints");
    let local = std::fs::read_to_string(repo.join(".withsay/log/checkpoints.txt")).unwrap();
    assert_eq!(
        e.git(&o, &["cat-file", "-s", &format!("{first}:checkpoints")]),
        local.len().to_string()
    );
    assert_eq!(
        e.git(&o, &["show", &format!("{first}:checkpoints")]),
        local.trim_end()
    );
    assert_eq!(
        e.git(&o, &["log", "-1", "--format=%an <%ae>", &first]),
        "withsay <withsay@localhost>"
    );
    let saved_entries = std::fs::read(repo.join(".withsay/log/entries.jsonl")).unwrap();
    let saved_cps = std::fs::read(repo.join(".withsay/log/checkpoints.txt")).unwrap();

    // Re-anchoring with nothing new is a no-op.
    let out = e.run(&repo, &["anchor"], None);
    assert_eq!(out.status.code(), Some(0), "{}", err(&out));
    assert!(
        stdout(&out).starts_with("already anchored"),
        "{}",
        stdout(&out)
    );
    assert_eq!(remote_ref(&e, &repo).as_deref(), Some(first.as_str()));

    // More receipts: a new commit whose parent is the previous anchor.
    receipt(&e, &repo, "updated README.md");
    let out = e.run(&repo, &["anchor", "--quiet"], None);
    assert_eq!(out.status.code(), Some(0), "{}", err(&out));
    assert_eq!(stdout(&out), "");
    let second = remote_ref(&e, &repo).unwrap();
    assert_ne!(second, first);
    assert_eq!(e.git(&o, &["rev-parse", &format!("{second}^")]), first);
    let size2 = last_size(&repo);

    let out = e.run(&repo, &["verify", "--against", "git-remote"], None);
    assert_eq!(out.status.code(), Some(0), "{}", stdout(&out));
    assert!(
        stdout(&out).contains(&format!(
            "anchored · git-remote origin · size {size2} · unanchored 0"
        )),
        "{}",
        stdout(&out)
    );
    let out = e.run(
        &repo,
        &["verify", "--json", "--against", "git-remote"],
        None,
    );
    let v: Value = serde_json::from_str(&stdout(&out)).unwrap();
    assert_eq!(v["ok"], true);
    assert_eq!(v["anchor"]["size"], size2);

    // Truncation: both files cut back to the first anchor. Plain verify passes; step 6 fails.
    std::fs::write(repo.join(".withsay/log/entries.jsonl"), &saved_entries).unwrap();
    std::fs::write(repo.join(".withsay/log/checkpoints.txt"), &saved_cps).unwrap();
    assert_eq!(e.run(&repo, &["verify"], None).status.code(), Some(0));
    let out = e.run(&repo, &["verify", "--against", "git-remote"], None);
    assert_eq!(out.status.code(), Some(4), "{}", stdout(&out));
    assert!(stdout(&out).contains("FAIL step 6"), "{}", stdout(&out));
    assert!(stdout(&out).contains("truncated"), "{}", stdout(&out));

    // Rewrite: different receipts signed with the same key past the anchored size.
    while last_size(&repo) < size2 {
        receipt(&e, &repo, &format!("created file{}.txt", last_size(&repo)));
    }
    assert_eq!(e.run(&repo, &["verify"], None).status.code(), Some(0));
    let out = e.run(&repo, &["verify", "--against", "git-remote"], None);
    assert_eq!(out.status.code(), Some(4), "{}", stdout(&out));
    assert!(stdout(&out).contains("rewritten"), "{}", stdout(&out));
    // Anchoring a rewritten ledger is refused; the remote is untouched.
    let out = e.run(&repo, &["anchor"], None);
    assert_eq!(out.status.code(), Some(1), "{}", err(&out));
    assert_eq!(remote_ref(&e, &repo).as_deref(), Some(second.as_str()));
}

#[test]
fn rejected_push_exits_1_and_rewrites_nothing() {
    let e = Env::new();
    let repo = e.fixture();
    e.init(&repo);
    user_config(&e, "[ledger]\nanchor = \"git-remote\"\n");
    receipt(&e, &repo, "pushed to origin/main");
    assert_eq!(e.run(&repo, &["anchor"], None).status.code(), Some(0));
    // The remote moved to an unrelated commit.
    let o = origin(&repo);
    let main = e.git(&o, &["rev-parse", "main"]);
    e.git(&o, &["update-ref", "refs/withsay/checkpoints", &main]);
    receipt(&e, &repo, "updated README.md");
    let out = e.run(&repo, &["anchor"], None);
    assert_eq!(out.status.code(), Some(1), "{}", err(&out));
    assert!(err(&out).contains("rejected"), "{}", err(&out));
    assert_eq!(remote_ref(&e, &repo).as_deref(), Some(main.as_str()));
    // A remote ref that holds no checkpoints file is a verification failure, not an error.
    let out = e.run(&repo, &["verify", "--against", "git-remote"], None);
    assert_eq!(out.status.code(), Some(4), "{}", err(&out));
    assert!(
        stdout(&out).contains("holds no checkpoints file"),
        "{}",
        stdout(&out)
    );
}

#[test]
fn concurrent_first_anchors_do_not_fork_the_history() {
    let e = Env::new();
    let repo = e.fixture();
    e.init(&repo);
    user_config(&e, "[ledger]\nanchor = \"git-remote\"\n");
    receipt(&e, &repo, "pushed to origin/main");
    let kids: Vec<_> = (0..4)
        .map(|_| {
            e.command(&repo)
                .args(["anchor", "--quiet"])
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()
                .unwrap()
        })
        .collect();
    for mut k in kids {
        k.wait().unwrap();
    }
    // Whatever interleaving happened, the local and remote refs agree and a later anchor pushes.
    receipt(&e, &repo, "updated README.md");
    let out = e.run(&repo, &["anchor"], None);
    assert_eq!(out.status.code(), Some(0), "{}", err(&out));
    let local = e.git(&repo, &["rev-parse", "refs/withsay/checkpoints"]);
    assert_eq!(remote_ref(&e, &repo), Some(local));
}

#[test]
fn repo_config_cannot_choose_rekor_or_the_destination() {
    let e = Env::new();
    let repo = e.fixture();
    e.init(&repo);
    std::fs::write(
        repo.join(".withsay/config.toml"),
        "[ledger]\nanchor = \"rekor\"\nanchor_remote = \"elsewhere\"\nrekor_url = \"http://127.0.0.1:9\"\n",
    )
    .unwrap();
    receipt(&e, &repo, "pushed to origin/main");
    // Capped at git-remote, pushed to origin: no Rekor request is made.
    let out = e.run(&repo, &["anchor"], None);
    assert_eq!(out.status.code(), Some(0), "{}", err(&out));
    assert!(!stdout(&out).contains("rekor"), "{}", stdout(&out));
    assert!(err(&out).contains("user config only"), "{}", err(&out));
    assert!(remote_ref(&e, &repo).is_some());
    assert!(!repo.join(".withsay/anchors/rekor").exists());
}

#[test]
fn stop_hook_starts_a_detached_anchor_only_when_configured() {
    let e = Env::new();
    let repo = e.fixture();
    e.init(&repo);
    let stop = |s: &str| {
        let out = e.run(
            &repo,
            &["hook", "claude-code", "stop"],
            Some(&stop_json(s, &repo, "I updated README.md.")),
        );
        assert_eq!(out.status.code(), Some(0));
    };
    stop("s1");
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(remote_ref(&e, &repo), None);

    user_config(&e, "[ledger]\nanchor = \"git-remote\"\n");
    let out = e.run(
        &repo,
        &["hook", "claude-code", "stop"],
        Some(&stop_json("s2", &repo, "I pushed to origin/main.")),
    );
    assert_eq!(out.status.code(), Some(0));
    let deadline = Instant::now() + Duration::from_secs(20);
    while remote_ref(&e, &repo).is_none() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(
        remote_ref(&e, &repo).is_some(),
        "the detached anchor never pushed"
    );
}

// ---------------------------------------------------------------- Rekor

/// One-request fake of `POST /api/v2/log/entries`. It checks the body shape and the Ed25519ph
/// signature over a local checkpoint note, and answers with a TransparencyLogEntry whose leaf
/// sits at index 3 of a 6-leaf tree, with a real RFC 6962 inclusion proof and a signed checkpoint.
fn fake_rekor(ledger: PathBuf, log: Signer) -> (u16, std::thread::JoinHandle<Value>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let h = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut r = BufReader::new(stream.try_clone().unwrap());
        let mut head = String::new();
        let mut len = 0usize;
        loop {
            let mut line = String::new();
            r.read_line(&mut line).unwrap();
            if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                len = v.trim().parse().unwrap();
            }
            if line == "\r\n" {
                break;
            }
            head.push_str(&line);
        }
        assert!(
            head.starts_with("POST /api/v2/log/entries HTTP/1.1"),
            "{head}"
        );
        let mut body = vec![0; len];
        r.read_exact(&mut body).unwrap();
        let req: Value = serde_json::from_slice(&body).unwrap();
        let rr = &req["hashedRekordRequestV002"];
        assert_eq!(req.as_object().unwrap().len(), 1);
        assert_eq!(rr["signature"]["verifier"]["keyDetails"], "PKIX_ED25519_PH");
        let b = |v: &Value| BASE64_STANDARD.decode(v.as_str().unwrap()).unwrap();
        let digest = b(&rr["digest"]);
        let key =
            PublicKey::from_spki_der(&b(&rr["signature"]["verifier"]["publicKey"]["rawBytes"]))
                .expect("SPKI DER of an Ed25519 key");
        let sig: [u8; 64] = b(&rr["signature"]["content"]).try_into().unwrap();
        let text = std::fs::read_to_string(ledger.join("log/checkpoints.txt")).unwrap();
        let note = Checkpoint::parse_all(&text)
            .unwrap()
            .into_iter()
            .map(|c| c.0.note_text())
            .find(|n| Sha512::digest(n.as_bytes())[..] == digest[..])
            .expect("digest is SHA-512 of a local checkpoint note");
        assert!(key.verify_ph(note.as_bytes(), &sig), "Ed25519ph signature");

        let canon =
            json!({"apiVersion": "0.0.2", "kind": "hashedrekord", "spec": {"hashedRekordV002": {
            "data": {"algorithm": "SHA2_512", "digest": rr["digest"]},
            "signature": rr["signature"]}}})
            .to_string();
        let mut leaves: Vec<Hash> = (0..6u8).map(|i| leaf_hash(&[i])).collect();
        leaves[3] = leaf_hash(canon.as_bytes());
        let rt = root(&leaves);
        let cp = format!("rekor.test - 1\n6\n{}\n", BASE64_STANDARD.encode(rt));
        let mut blob = note_key_id("rekor.test - 1", &log.public()).to_vec();
        blob.extend(log.sign(cp.as_bytes()));
        let resp = json!({"logIndex": "3", "logId": {"keyId": "AAAA"},
            "kindVersion": {"kind": "hashedrekord", "version": "0.0.2"}, "integratedTime": "0",
            "inclusionProof": {"logIndex": "3", "rootHash": BASE64_STANDARD.encode(rt), "treeSize": "6",
                "hashes": inclusion_proof(&leaves, 3).iter().map(|h| BASE64_STANDARD.encode(h)).collect::<Vec<_>>(),
                "checkpoint": {"envelope": format!("{cp}\n\u{2014} rekor.test - 1 {}\n", BASE64_STANDARD.encode(blob))}},
            "canonicalizedBody": BASE64_STANDARD.encode(&canon)})
        .to_string();
        let mut w = stream;
        write!(
            w,
            "HTTP/1.1 201 Created\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{resp}",
            resp.len()
        )
        .unwrap();
        req
    });
    (port, h)
}

#[test]
fn rekor_anchor_and_offline_verify() {
    let e = Env::new();
    let repo = e.fixture();
    e.init(&repo);
    receipt(&e, &repo, "pushed to origin/main");
    let log = Signer::from_seed([42; 32]);
    let log_key = BASE64_STANDARD.encode(log.public().0);
    let (port, server) = fake_rekor(repo.join(".withsay"), Signer::from_seed([42; 32]));
    let cfg = |key: bool| {
        let k = if key {
            format!("rekor_key = \"{log_key}\"\n")
        } else {
            String::new()
        };
        user_config(
            &e,
            &format!("[ledger]\nanchor = \"rekor\"\nrekor_url = \"http://127.0.0.1:{port}/\"\n{k}"),
        );
    };
    cfg(true);
    let out = e.run(&repo, &["anchor"], None);
    assert_eq!(out.status.code(), Some(0), "{}", err(&out));
    let size = last_size(&repo);
    server.join().expect("the fake Rekor accepted the request");
    let s = stdout(&out);
    assert!(s.contains(&format!("anchored · size {size}")), "{s}");
    assert!(s.contains("rekor: log index 3 · tree size 6"), "{s}");
    let stored = repo.join(format!(".withsay/anchors/rekor/{size}.json"));
    assert!(stored.exists());
    assert!(
        remote_ref(&e, &repo).is_some(),
        "rekor anchors to the git remote first"
    );

    // Already stored: no second request (the fake has gone).
    let out = e.run(&repo, &["anchor"], None);
    assert_eq!(out.status.code(), Some(0), "{}", err(&out));
    assert!(stdout(&out).contains("rekor: already anchored"));

    let out = e.run(&repo, &["verify", "--against", "rekor"], None);
    assert_eq!(out.status.code(), Some(0), "{}", stdout(&out));
    let s = stdout(&out);
    assert!(
        s.contains(&format!(
            "anchored · rekor log index 3 · tree size 6 · size {size} · unanchored 0"
        )),
        "{s}"
    );
    assert!(s.contains("rekor checkpoint signature ok"), "{s}");

    cfg(false);
    let out = e.run(&repo, &["verify", "--against", "rekor"], None);
    assert_eq!(out.status.code(), Some(0), "{}", stdout(&out));
    assert!(stdout(&out).contains("rekor checkpoint signature not checked"));

    // A wrong Rekor key fails.
    user_config(
        &e,
        &format!(
            "[ledger]\nanchor = \"rekor\"\nrekor_key = \"{}\"\n",
            BASE64_STANDARD.encode([7u8; 32])
        ),
    );
    let out = e.run(&repo, &["verify", "--against", "rekor"], None);
    assert_eq!(out.status.code(), Some(4), "{}", stdout(&out));

    // A tampered stored entry fails.
    cfg(false);
    let mut v: Value = serde_json::from_slice(&std::fs::read(&stored).unwrap()).unwrap();
    v["inclusionProof"]["hashes"][0] = json!(BASE64_STANDARD.encode([9u8; 32]));
    std::fs::write(&stored, v.to_string()).unwrap();
    let out = e.run(&repo, &["verify", "--against", "rekor"], None);
    assert_eq!(out.status.code(), Some(4), "{}", stdout(&out));
    assert!(stdout(&out).contains("FAIL step 6"), "{}", stdout(&out));
}

#[test]
fn rekor_not_anchored_and_bad_against() {
    let e = Env::new();
    let repo = e.fixture();
    e.init(&repo);
    receipt(&e, &repo, "pushed to origin/main");
    let out = e.run(&repo, &["verify", "--against", "rekor"], None);
    assert_eq!(out.status.code(), Some(4));
    assert!(stdout(&out).contains("not anchored"));
    let out = e.run(&repo, &["verify", "--against", "s3"], None);
    assert_eq!(out.status.code(), Some(64));
}

// ---------------------------------------------------------------- anchor submit and readback

fn log_signer(seed: u8) -> Signer {
    Signer::from_seed([seed; 32])
}

/// User config: `ledger.rekor_key` for `key_seed`, and `rekor_url` set to `url` so that a command
/// which read it would reach the stand-in.
fn submit_config(e: &Env, key_seed: u8, url: &str) {
    user_config(
        e,
        &format!(
            "[ledger]\nrekor_url = \"{url}\"\nrekor_key = \"{}\"\n",
            BASE64_STANDARD.encode(log_signer(key_seed).public().0)
        ),
    );
}

fn record(repo: &Path) -> Value {
    let p = repo.join(format!(
        ".withsay/anchors/rekor/{}.readback.json",
        last_size(repo)
    ));
    serde_json::from_slice(&std::fs::read(&p).unwrap_or_else(|_| panic!("no record at {p:?}")))
        .unwrap()
}

fn failed(rec: &Value) -> Vec<String> {
    rec["checks"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["status"] == "fail")
        .map(|c| c["name"].as_str().unwrap().to_string())
        .collect()
}

/// Runs `node spec/verifier/anchor.mjs` on the record; None only when node cannot be started.
fn node_failed(repo: &Path) -> Option<(i32, Vec<String>)> {
    let rec = repo.join(format!(
        ".withsay/anchors/rekor/{}.readback.json",
        last_size(repo)
    ));
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../spec/verifier/anchor.mjs");
    let out = std::process::Command::new("node")
        .arg(script)
        .arg(rec)
        .output()
        .ok()?;
    // Node started, so its answer must parse: a silent skip would hide a broken reader.
    let v: Value = serde_json::from_slice(&out.stdout)
        .unwrap_or_else(|e| panic!("node output: {e}: {}", String::from_utf8_lossy(&out.stderr)));
    Some((out.status.code().expect("node exit code"), failed(&v)))
}

#[test]
fn submit_refuses_before_any_connection() {
    let e = Env::new();
    let repo = e.fixture();
    e.init(&repo);
    receipt(&e, &repo, "pushed to origin/main");
    let s = support::StandIn::start(repo.join(".withsay"), log_signer(42), None);
    // The config names the stand-in as rekor_url: a command that fell back to it would connect.
    submit_config(&e, 42, &s.url());
    let try_it = |args: &[&str]| {
        let o = e.run(&repo, args, None);
        assert_eq!(o.status.code(), Some(64), "{args:?}: {}", err(&o));
        err(&o)
    };
    let m = try_it(&["anchor", "submit"]);
    assert!(m.contains("--i-understand-this-publishes"), "{m}");
    let m = try_it(&["anchor", "submit", "--i-understand-this-publishes"]);
    assert!(m.contains("no default log"), "{m}");
    let url = s.url();
    // The flag alone, without a flagged URL, and a URL alone.
    try_it(&["anchor", "submit", "--rekor-url", &url]);
    try_it(&[
        "anchor",
        "submit",
        "--rekor-url",
        "",
        "--i-understand-this-publishes",
    ]);
    let m = try_it(&[
        "anchor",
        "submit",
        "--rekor-url",
        "http://rekor.example.invalid",
        "--i-understand-this-publishes",
    ]);
    assert!(m.contains("https://"), "{m}");
    try_it(&[
        "anchor",
        "submit",
        "--rekor-url",
        "ftp://127.0.0.1",
        "--i-understand-this-publishes",
    ]);
    try_it(&["anchor", "readback"]);
    // No log key: the readback has nothing to hold the log to.
    user_config(&e, "[ledger]\n");
    let m = try_it(&[
        "anchor",
        "submit",
        "--rekor-url",
        &url,
        "--i-understand-this-publishes",
    ]);
    assert!(m.contains("ledger.rekor_key"), "{m}");
    assert_eq!(s.requests(), Vec::<String>::new(), "a request was made");
    assert!(!repo.join(".withsay/anchors/rekor").exists());
}

#[test]
fn submit_and_readback_hold_against_the_honest_stand_in() {
    let e = Env::new();
    let repo = e.fixture();
    e.init(&repo);
    receipt(&e, &repo, "pushed to origin/main");
    let s = support::StandIn::start(repo.join(".withsay"), log_signer(42), None);
    submit_config(&e, 42, "http://127.0.0.1:9");
    let url = s.url();
    let go = [
        "anchor",
        "submit",
        "--rekor-url",
        &url,
        "--i-understand-this-publishes",
    ];
    let out = e.run(&repo, &go, None);
    assert_eq!(out.status.code(), Some(0), "{}{}", stdout(&out), err(&out));
    let text = stdout(&out);
    assert!(text.contains("readback: verified"), "{text}");
    assert!(!text.contains("fail "), "{text}");
    let size = last_size(&repo);
    assert!(
        repo.join(format!(".withsay/anchors/rekor/{size}.json"))
            .exists()
    );

    // The requests: one POST, then the three reads, the uuid being the hex leaf hash.
    let seen = s.requests();
    assert_eq!(seen.len(), 4, "{seen:?}");
    assert_eq!(seen[0], "POST /api/v2/log/entries");
    assert!(seen[1].starts_with("GET /api/v1/log/entries/"), "{seen:?}");
    assert_eq!(seen[1].len(), "GET /api/v1/log/entries/".len() + 64);
    assert_eq!(seen[2], "GET /api/v1/log/entries?logIndex=3");
    assert_eq!(seen[3], "GET /api/v1/log");

    let rec = record(&repo);
    assert_eq!(rec["result"], "verified");
    assert_eq!(rec["scope"]["host_class"], "loopback");
    assert_eq!(rec["scope"]["kind"], "local stand-in (loopback address)");
    assert!(
        rec["checks"]
            .as_array()
            .unwrap()
            .iter()
            .all(|c| c["status"] == "ok")
    );
    assert!(!rec["not_established"].as_array().unwrap().is_empty());
    // A second Node reader of the stored record agrees.
    if let Some((code, f)) = node_failed(&repo) {
        assert_eq!((code, f), (0, Vec::<String>::new()));
    }

    // Submitting again is refused and sends nothing; readback re-reads and holds.
    let out = e.run(&repo, &go, None);
    assert_eq!(out.status.code(), Some(64), "{}", err(&out));
    assert!(err(&out).contains("already stored"), "{}", err(&out));
    assert_eq!(s.requests().len(), 4);
    let out = e.run(&repo, &["anchor", "readback", "--rekor-url", &url], None);
    assert_eq!(out.status.code(), Some(0), "{}{}", stdout(&out), err(&out));
    assert_eq!(s.requests().len(), 7);
    // The readback record does not disturb `verify --against rekor`.
    let out = e.run(&repo, &["verify", "--against", "rekor"], None);
    assert_eq!(out.status.code(), Some(0), "{}", stdout(&out));
}

/// Each way the stand-in can lie, and the checks that must refuse it (and only those).
#[test]
fn readback_refuses_every_lying_stand_in() {
    use support::Lie::*;
    let cases: [(&str, Option<support::Lie>, u8, &[&str]); 11] = [
        ("wrong proof", Some(WrongProof), 42, &["inclusion_proof"]),
        (
            "wrong key",
            Some(WrongKey),
            42,
            &[
                "entry_checkpoint_signature",
                "signed_entry_timestamp",
                "tree_head_signature",
            ],
        ),
        (
            "entry for different content",
            Some(OtherContent),
            42,
            &[
                "by_uuid_answers_the_request",
                "body_matches_submitted",
                "agrees_with_post",
            ],
        ),
        (
            "stale tree head",
            Some(StaleHead),
            42,
            &["tree_head_not_stale"],
        ),
        ("truncated reply", Some(Truncated), 42, &["by_uuid_fetched"]),
        (
            "truncated body",
            Some(TruncatedBody),
            42,
            &[
                "by_uuid_key_is_leaf_hash",
                "body_matches_submitted",
                "agrees_with_post",
                "inclusion_proof",
                "signed_entry_timestamp",
            ],
        ),
        (
            "timestamp tampered",
            Some(TimestampTampered),
            42,
            &["signed_entry_timestamp"],
        ),
        (
            "index lookup disagrees",
            Some(IndexDisagrees),
            42,
            &["by_index_same_entry"],
        ),
        (
            "forked tree head",
            Some(HeadRootForked),
            42,
            &["tree_head_root"],
        ),
        // Honest log, but the key the operator gave is not its key.
        (
            "key given is not the log's",
            None,
            7,
            &[
                "posted_entry",
                "entry_checkpoint_signature",
                "signed_entry_timestamp",
                "log_id",
                "tree_head_signature",
            ],
        ),
        // Control: the same table row shape with nothing wrong holds.
        ("control", None, 42, &[]),
    ];
    for (name, lie, key_seed, want) in cases {
        let e = Env::new();
        let repo = e.fixture();
        e.init(&repo);
        receipt(&e, &repo, "pushed to origin/main");
        let s = support::StandIn::start(repo.join(".withsay"), log_signer(42), lie);
        submit_config(&e, key_seed, "http://127.0.0.1:9");
        let url = s.url();
        let out = e.run(
            &repo,
            &[
                "anchor",
                "submit",
                "--rekor-url",
                &url,
                "--i-understand-this-publishes",
            ],
            None,
        );
        let said = format!("{name}: {}{}", stdout(&out), err(&out));
        let rec = record(&repo);
        assert_eq!(failed(&rec), want, "{said}");
        if want.is_empty() {
            assert_eq!(out.status.code(), Some(0), "{said}");
            assert_eq!(rec["result"], "verified", "{said}");
            continue;
        }
        assert_eq!(out.status.code(), Some(4), "{said}");
        assert_eq!(rec["result"], "refused", "{said}");
        assert!(stdout(&out).contains("readback: refused"), "{said}");
        assert!(!stdout(&out).contains("readback: verified"), "{said}");
        // The entry the log returned is kept even though it was refused.
        assert!(
            repo.join(format!(".withsay/anchors/rekor/{}.json", last_size(&repo)))
                .exists()
        );
        // The Node reader of the same record names the same failed checks.
        if let Some((code, f)) = node_failed(&repo) {
            let want_node: Vec<String> = want
                .iter()
                .filter(|n| **n != "posted_entry")
                .map(|s| s.to_string())
                .collect();
            assert_eq!((code, f), (4, want_node), "{said}");
        }
    }
}
