use super::*;
use proptest::prelude::*;

const NEEDLE: &str = "pushed to origin/main";
const RECEIPT: &str = "sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

fn occ(
    kind: ArtifactKind,
    locator: &str,
    range: Option<(usize, usize)>,
    stage: Stage,
) -> Occurrence {
    Occurrence {
        id: Some(7),
        claim_id: "C1".into(),
        artifact_kind: kind,
        locator: locator.into(),
        byte_start: range.map(|r| r.0 as u64),
        byte_end: range.map(|r| r.1 as u64),
        similarity: 1.0,
        stage,
        first_seen: "2026-12-10T09:00:00Z".into(),
        derived_from: None,
    }
}

/// Exact occurrences of NEEDLE in a file, as trace would report them.
fn occs_in(path: &Path) -> Vec<Occurrence> {
    let text = fs::read_to_string(path).unwrap();
    let loc = path.to_str().unwrap();
    text.match_indices(NEEDLE)
        .map(|(i, m)| {
            occ(
                ArtifactKind::Memory,
                loc,
                Some((i, i + m.len())),
                Stage::Exact,
            )
        })
        .collect()
}

fn apply_all(plans: &[Plan], root: &Path, journal: &Path) {
    for p in plans.iter().filter(|p| matches!(p, Plan::Edit(_))) {
        apply("E-0042", p, root, journal, &Env::default(), None).unwrap();
    }
}

#[test]
fn markdown_strike_then_undo_is_byte_identical() {
    let dir = tempfile::tempdir().unwrap();
    let (path, journal) = (
        dir.path().join("MEMORY.md"),
        dir.path().join(".withsay/journal"),
    );
    let original = format!("# Notes\n\nWe {NEEDLE} yesterday.\n\n- also {NEEDLE}\n");
    fs::write(&path, &original).unwrap();
    let plans = plan(
        "E-0042",
        "the remote did not contain a71b3f2",
        RECEIPT,
        &occs_in(&path),
    );
    assert_eq!(plans.len(), 2);
    apply_all(&plans, dir.path(), &journal);
    let tag = "[ERRATUM E-0042: the remote did not contain a71b3f2; receipt sha256:0123456789ab…]";
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        format!("# Notes\n\nWe ~~{NEEDLE}~~ {tag} yesterday.\n\n- also ~~{NEEDLE}~~ {tag}\n")
    );
    let journal_text = fs::read_to_string(journal.join("E-0042.jsonl")).unwrap();
    assert_eq!(journal_text.lines().count(), 2);
    assert!(journal_text.starts_with("{") && journal_text.contains("\"seq\":1"));

    let report = undo("E-0042", dir.path(), &journal).unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), original);
    assert_eq!(report.identical, vec![path.clone()]);
    assert_eq!(report.restored, vec![path]);
    assert!(report.not_restored.is_empty());
    assert!(journal.join("E-0042.undone.jsonl").exists() && !journal.join("E-0042.jsonl").exists());
}

#[test]
fn plain_text_strike_prefixes_lines_and_keeps_endings() {
    let dir = tempfile::tempdir().unwrap();
    let journal = dir.path().join("j");
    let path = dir.path().join("notes.txt");
    let original = format!("a\r\nwe {NEEDLE}\r\nlast: {NEEDLE} and {NEEDLE}");
    fs::write(&path, &original).unwrap();
    let plans = plan("E-0042", "no", RECEIPT, &occs_in(&path));
    // Two hits on the last line overlap once widened to the line: one is skipped.
    assert_eq!(
        plans
            .iter()
            .filter(|p| matches!(p, Plan::Skipped { why, .. } if why == "overlaps another strike"))
            .count(),
        1
    );
    apply_all(&plans, dir.path(), &journal);
    let e = "ERRATUM E-0042: no; receipt sha256:0123456789ab…";
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        format!(
            "a\r\nSTRUCK E-0042: we {NEEDLE}\r\n{e}\r\nSTRUCK E-0042: last: {NEEDLE} and {NEEDLE}\r\n{e}"
        )
    );
    let report = undo("E-0042", dir.path(), &journal).unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), original);
    assert_eq!(report.identical, vec![path]);
}

#[test]
fn plan_per_artifact_kind() {
    let dir = tempfile::tempdir().unwrap();
    let md = dir.path().join("CLAUDE.md");
    fs::write(&md, format!("~~{NEEDLE}~~ x\nok {NEEDLE}\n")).unwrap();
    let md = md.to_str().unwrap();
    let occs = [
        occ(
            ArtifactKind::Transcript,
            "/t.jsonl",
            Some((0, 5)),
            Stage::Minhash,
        ),
        occ(ArtifactKind::Memory, md, Some((14, 35)), Stage::Minhash),
        occ(ArtifactKind::Code, "src/a.rs", Some((0, 5)), Stage::Exact),
        occ(
            ArtifactKind::Memory,
            "/nonexistent/x.md",
            Some((0, 5)),
            Stage::Exact,
        ),
        occ(ArtifactKind::Memory, md, Some((2, 23)), Stage::Exact), // inside ~~…~~
        occ(ArtifactKind::Memory, md, Some((0, 25)), Stage::Exact), // starts with ~~
        occ(ArtifactKind::Memory, md, Some((30, 999)), Stage::Exact), // out of range
        occ(ArtifactKind::Commit, "a71b3f2", None, Stage::Exact),
        occ(
            ArtifactKind::Pr,
            "https://github.com/acme/api/pull/42#body",
            None,
            Stage::Exact,
        ),
        occ(
            ArtifactKind::Pr,
            "https://github.com/acme/api/issues/42",
            None,
            Stage::Exact,
        ),
    ];
    let plans = plan("E-0042", "no", RECEIPT, &occs);
    let why = |p: &Plan| match p {
        Plan::Skipped { why, .. } => why.clone(),
        other => format!("{other:?}"),
    };
    assert!(matches!(&plans[0], Plan::InjectOnly { .. }));
    assert_eq!(why(&plans[1]), "not an exact match");
    assert!(why(&plans[2]).starts_with("code comments"));
    assert_eq!(why(&plans[3]), "file missing");
    assert_eq!(why(&plans[4]), "already struck");
    assert_eq!(why(&plans[5]), "already struck");
    assert_eq!(why(&plans[6]), "file changed since trace");
    let note = format!("ERRATUM E-0042: no; receipt {RECEIPT}");
    assert_eq!(
        plans[7],
        Plan::GitNote {
            commit: "a71b3f2".into(),
            text: note.clone()
        }
    );
    assert_eq!(
        plans[8],
        Plan::PrComment {
            slug: "acme/api".into(),
            number: 42,
            body: note
        }
    );
    assert_eq!(why(&plans[9]), "not a pull request URL");
    for p in &plans {
        assert!(!preview(p).is_empty());
    }
    assert!(
        apply(
            "E-1",
            &plans[1],
            dir.path(),
            dir.path(),
            &Env::default(),
            None
        )
        .is_err()
    );
}

#[test]
fn changed_file_is_refused_and_nothing_written() {
    let dir = tempfile::tempdir().unwrap();
    let (path, journal) = (dir.path().join("MEMORY.md"), dir.path().join("j"));
    fs::write(&path, format!("We {NEEDLE}.\n")).unwrap();
    let plans = plan("E-0042", "no", RECEIPT, &occs_in(&path));
    let edited = format!("We {NEEDLE}. And more.\n");
    fs::write(&path, &edited).unwrap();
    let err = apply(
        "E-0042",
        &plans[0],
        dir.path(),
        &journal,
        &Env::default(),
        None,
    )
    .unwrap_err();
    assert!(matches!(err, StrikeError::Changed(p) if p == path));
    assert_eq!(fs::read_to_string(&path).unwrap(), edited);
    assert!(!journal.exists());
    let leftovers: Vec<_> = fs::read_dir(dir.path())
        .unwrap()
        .filter(|e| e.as_ref().unwrap().file_name() != "j.lock")
        .collect();
    assert_eq!(leftovers.len(), 1, "no temp file left behind");
}

#[test]
fn partial_undo_restores_intact_strikes_and_reports_the_rest() {
    let dir = tempfile::tempdir().unwrap();
    let (path, journal) = (dir.path().join("MEMORY.md"), dir.path().join("j"));
    fs::write(&path, format!("first {NEEDLE}\n\nsecond {NEEDLE}\n")).unwrap();
    let plans = plan("E-0042", "no", RECEIPT, &occs_in(&path));
    apply_all(&plans, dir.path(), &journal);
    // The user rewrites the second strike away and adds a line at the top.
    let struck = fs::read_to_string(&path).unwrap();
    let second = struck.find("second").unwrap();
    fs::write(
        &path,
        format!("new top line\n{}second (fixed)\n", &struck[..second]),
    )
    .unwrap();

    let report = undo("E-0042", dir.path(), &journal).unwrap();
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        format!("new top line\nfirst {NEEDLE}\n\nsecond (fixed)\n")
    );
    assert_eq!(report.restored, vec![path.clone()]);
    assert!(report.identical.is_empty());
    assert_eq!(report.not_restored.len(), 1);
    assert_eq!(report.not_restored[0].0, path);
}

#[test]
fn crash_after_journal_before_rename_undo_is_a_noop() {
    let dir = tempfile::tempdir().unwrap();
    let (path, journal) = (dir.path().join("MEMORY.md"), dir.path().join("j"));
    let original = format!("We {NEEDLE}.\n");
    fs::write(&path, &original).unwrap();
    let Plan::Edit(e) = &plan("E-0042", "no", RECEIPT, &occs_in(&path))[0] else {
        panic!()
    };
    // Exactly what apply_edit journals, then "crash" before write_atomic; plus a torn trailing line.
    let post = sha256_hex(
        &[
            &original.as_bytes()[..3],
            &e.after[..],
            &original.as_bytes()[3 + NEEDLE.len()..],
        ]
        .concat(),
    );
    append_journal(
        &journal,
        "E-0042",
        json!({ "path": path.to_str(), "byte_range": e.byte_range, "before": B64.encode(&e.before),
                "after": B64.encode(&e.after), "pre_sha256": e.pre_sha256, "post_sha256": post }),
    )
    .unwrap();
    OpenOptions::new()
        .append(true)
        .open(journal.join("E-0042.jsonl"))
        .unwrap()
        .write_all(b"{\"seq\":1,\"pa")
        .unwrap();

    let report = undo("E-0042", dir.path(), &journal).unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), original);
    assert!(report.not_restored.is_empty() && report.restored.is_empty());
    assert_eq!(report.identical, vec![path]);
    // No journal at all: nothing to undo.
    assert_eq!(
        undo("E-0042", dir.path(), &journal).unwrap(),
        UndoReport::default()
    );
}

#[test]
fn git_note_added_and_removed_on_temp_repo() {
    let dir = tempfile::tempdir().unwrap();
    let empty = dir.path().join("empty.gitconfig");
    fs::write(&empty, "").unwrap();
    let repo = dir.path().join("repo");
    fs::create_dir(&repo).unwrap();
    // SAFETY: only this test spawns git; no other test reads these variables.
    unsafe {
        std::env::set_var("GIT_CONFIG_GLOBAL", &empty);
        std::env::set_var("GIT_CONFIG_SYSTEM", &empty);
    }
    let sh = |args: &[&str]| {
        let out = std::process::Command::new("git")
            .arg("-C")
            .arg(&repo)
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap()
    };
    sh(&["init", "-q"]);
    sh(&["config", "user.name", "t"]);
    sh(&["config", "user.email", "t@example.invalid"]);
    sh(&["commit", "-q", "--allow-empty", "-m", "claim: pushed"]);
    let sha = sh(&["rev-parse", "HEAD"]).trim().to_string();

    let journal = dir.path().join("j");
    let plans = plan(
        "E-0042",
        "the remote did not contain it",
        RECEIPT,
        &[occ(ArtifactKind::Commit, &sha, None, Stage::Exact)],
    );
    let loc = apply("E-0042", &plans[0], &repo, &journal, &Env::default(), None).unwrap();
    assert_eq!(loc.path, format!("commit:{sha}"));
    let shown = sh(&["notes", "--ref=withsay", "show", &sha]);
    assert_eq!(
        shown.trim(),
        format!("ERRATUM E-0042: the remote did not contain it; receipt {RECEIPT}")
    );
    assert!(
        fs::read_to_string(journal.join("E-0042.jsonl"))
            .unwrap()
            .contains(&format!("\"note\":\"{sha}\""))
    );

    let report = undo("E-0042", &repo, &journal).unwrap();
    assert_eq!(report.notes_removed, vec![sha.clone()]);
    assert!(report.not_restored.is_empty());
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(&repo)
        .args(["notes", "--ref=withsay", "show", &sha])
        .output()
        .unwrap();
    assert!(!out.status.success());
}

#[test]
fn pr_comment_posts_to_configured_api() {
    use std::io::{BufRead, BufReader, Read};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let (mut head, mut len) = (String::new(), 0);
        loop {
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                len = v.trim().parse().unwrap();
            }
            if line == "\r\n" {
                break;
            }
            head += &line;
        }
        let mut body = vec![0; len];
        reader.read_exact(&mut body).unwrap();
        let resp = "{\"id\":991}";
        write!(stream, "HTTP/1.1 201 Created\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{resp}", resp.len()).unwrap();
        (head, String::from_utf8(body).unwrap())
    });
    let dir = tempfile::tempdir().unwrap();
    let env = Env([("WITHSAY_GITHUB_API".to_string(), format!("http://{addr}"))].into());
    let p = Plan::PrComment {
        slug: "acme/api".into(),
        number: 42,
        body: "ERRATUM E-0042: no".into(),
    };
    assert!(matches!(
        apply("E-0042", &p, dir.path(), dir.path(), &env, None),
        Err(StrikeError::Remote(_))
    ));
    let loc = apply("E-0042", &p, dir.path(), dir.path(), &env, Some("tok")).unwrap();
    assert_eq!(loc.path, "pr:acme/api#42#comment-991");
    let (head, body) = server.join().unwrap();
    assert!(
        head.starts_with("POST /repos/acme/api/issues/42/comments "),
        "{head}"
    );
    assert!(
        head.to_ascii_lowercase()
            .contains("authorization: bearer tok")
    );
    assert_eq!(
        serde_json::from_str::<Value>(&body).unwrap()["body"],
        "ERRATUM E-0042: no"
    );
    assert!(
        fs::read_to_string(dir.path().join("E-0042.jsonl"))
            .unwrap()
            .contains("\"pr_comment\":\"acme/api#42#comment-991\"")
    );
    // Undo does not delete PR comments.
    assert_eq!(
        undo("E-0042", dir.path(), dir.path()).unwrap(),
        UndoReport::default()
    );
}

fn fragment() -> impl Strategy<Value = String> {
    prop_oneof![
        "[a-zA-Z0-9]{1,8}".prop_map(|s| s),
        Just("# Heading\n".to_string()),
        Just("- item ".to_string()),
        Just("\n\n".to_string()),
        Just("\r\n".to_string()),
        Just("**bold**".to_string()),
        Just("`code`".to_string()),
        Just("~~".to_string()),
        Just("ünïcödé ✓".to_string()),
        Just("[link](https://x)".to_string()),
        Just("```\nfenced\n```\n".to_string()),
        Just("> quote ".to_string()),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(128))]
    #[test]
    fn strike_then_undo_is_byte_identical(
        frags in prop::collection::vec(fragment(), 0..30),
        inserts in prop::collection::vec(any::<prop::sample::Index>(), 1..4),
        markdown in any::<bool>(),
        trailing_newline in any::<bool>(),
    ) {
        let mut frags = frags;
        for i in inserts {
            let at = i.index(frags.len() + 1);
            frags.insert(at, NEEDLE.to_string());
        }
        let mut text = frags.join(" ");
        if trailing_newline { text.push('\n'); }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(if markdown { "MEMORY.md" } else { "notes.txt" });
        let journal = dir.path().join("j");
        fs::write(&path, &text).unwrap();
        let plans = plan("E-0042", "no", RECEIPT, &occs_in(&path));
        let edits = plans.iter().filter(|p| matches!(p, Plan::Edit(_))).count();
        apply_all(&plans, dir.path(), &journal);
        prop_assert_eq!(fs::read_to_string(&path).unwrap() != text, edits > 0);
        let report = undo("E-0042", dir.path(), &journal).unwrap();
        prop_assert_eq!(fs::read_to_string(&path).unwrap(), text);
        prop_assert!(report.not_restored.is_empty());
        prop_assert_eq!(report.identical, if edits > 0 { vec![path] } else { vec![] });
    }
}

/// Review: concurrent strikes of one file serialise; the loser sees the winner's bytes and is refused.
#[test]
fn concurrent_strikes_of_one_file_never_both_apply() {
    for _ in 0..20 {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("MEMORY.md");
        fs::write(&path, format!("We {NEEDLE}.\n")).unwrap();
        let p = plan("E-0042", "no", RECEIPT, &occs_in(&path)).remove(0);
        let ok = std::thread::scope(|s| {
            let run = |id: &'static str| {
                let (p, root) = (&p, dir.path());
                s.spawn(move || apply(id, p, root, &root.join("j"), &Env::default(), None).is_ok())
            };
            let (a, b) = (run("E-0001"), run("E-0002"));
            [a.join().unwrap(), b.join().unwrap()]
        });
        assert_eq!(ok.iter().filter(|&&x| x).count(), 1, "{ok:?}");
    }
}

#[test]
fn replace_range_returns_the_replaced_bytes_and_the_hashes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("note.md");
    let old = b"alpha beta gamma\n";
    fs::write(&path, old).unwrap();
    let pre = sha256_hex(old);
    let (held, loc) = replace_range(&path, [6, 10], Some(b"beta"), b"[x]", &pre).unwrap();
    assert_eq!(held, b"beta");
    assert_eq!(fs::read(&path).unwrap(), b"alpha [x] gamma\n");
    assert_eq!(loc.path, path.to_string_lossy());
    assert_eq!(loc.byte_range, Some([6, 10]));
    assert_eq!(loc.pre_sha256.as_deref(), Some(pre.as_str()));
    assert_eq!(
        loc.post_sha256.as_deref(),
        Some(sha256_hex(b"alpha [x] gamma\n").as_str())
    );
}

#[test]
fn replace_range_refuses_a_stale_hash_wrong_bytes_or_a_bad_range_and_writes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("note.md");
    fs::write(&path, b"alpha beta gamma\n").unwrap();
    let pre = sha256_hex(b"alpha beta gamma\n");
    let stale = sha256_hex(b"something else");
    for (range, before, hash) in [
        ([6, 10], Some(&b"beta"[..]), stale.as_str()),
        ([6, 10], Some(&b"zeta"[..]), pre.as_str()),
        ([6, 999], None, pre.as_str()),
        ([10, 6], None, pre.as_str()),
    ] {
        let err = replace_range(&path, range, before, b"X", hash).unwrap_err();
        assert!(matches!(err, StrikeError::Changed(_)), "{err:?}");
        assert_eq!(fs::read(&path).unwrap(), b"alpha beta gamma\n");
    }
    // Without `before` only the whole-file hash and the range are checked.
    replace_range(&path, [0, 5], None, b"ALPHA", &pre).unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"ALPHA beta gamma\n");
}

#[cfg(unix)]
#[test]
fn replace_range_keeps_the_file_mode_and_leaves_no_temp_file() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("note.md");
    fs::write(&path, b"abc").unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();
    replace_range(&path, [1, 2], Some(b"b"), b"BB", &sha256_hex(b"abc")).unwrap();
    assert_eq!(
        fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o640
    );
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
}

/// `apply_edit` now goes through `replace_range`: the location it returns and the journal line it writes are as before.
#[test]
fn apply_edit_still_reports_a_relative_location_and_journals_before_writing() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("MEMORY.md");
    fs::write(&path, format!("We {NEEDLE}.\n")).unwrap();
    let pre = sha256_hex(&fs::read(&path).unwrap());
    let plans = plan("E-0042", "no", RECEIPT, &occs_in(&path));
    let Plan::Edit(e) = &plans[0] else { panic!() };
    let journal_dir = dir.path().join("j");
    let loc = apply(
        "E-0042",
        &plans[0],
        dir.path(),
        &journal_dir,
        &Env::default(),
        None,
    )
    .unwrap();
    assert_eq!(loc.path, e.path.to_string_lossy());
    assert_eq!(loc.byte_range, Some(e.byte_range));
    assert_eq!(loc.pre_sha256.as_deref(), Some(pre.as_str()));
    assert_eq!(loc.post_sha256, Some(sha256_hex(&fs::read(&path).unwrap())));
    let journal = read_journal(&journal_path(&journal_dir, "E-0042")).unwrap();
    assert_eq!(journal.len(), 1);
    assert_eq!(journal[0]["pre_sha256"], json!(pre));
    assert_eq!(journal[0]["post_sha256"], json!(loc.post_sha256));
    assert_eq!(journal[0]["before"], json!(B64.encode(&e.before)));
}
