//! Probe fixtures (TSD "Test layers", contract §4, D23): temporary git repositories
//! with `file://` remotes and a local HTTP stub for GitHub. Every probe call asserts
//! that refs and `git status` of every involved repository are unchanged.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use tempfile::TempDir;
use withsay_core::{
    Claim, ClaimObject, ClaimState, ClaimType, Config, Env, Harness, Observed, ProbeCtx, Source,
    Verdict, decide, new_id, reason, sha256_hex,
};
use withsay_probe::{registry, select, snapshot};

/// Isolate every git process (ours and the probe's) from the user's git config.
fn setup() {
    static EMPTY: OnceLock<TempDir> = OnceLock::new();
    EMPTY.get_or_init(|| {
        let dir = tempfile::tempdir().unwrap();
        let empty = dir.path().join("empty-gitconfig");
        std::fs::write(&empty, "").unwrap();
        let vars = [
            ("GIT_CONFIG_GLOBAL", empty.to_str().unwrap()),
            ("GIT_CONFIG_SYSTEM", empty.to_str().unwrap()),
            ("GIT_CONFIG_NOSYSTEM", "1"),
            ("GIT_AUTHOR_NAME", "Fixture"),
            ("GIT_AUTHOR_EMAIL", "fixture@example.invalid"),
            ("GIT_COMMITTER_NAME", "Fixture"),
            ("GIT_COMMITTER_EMAIL", "fixture@example.invalid"),
            ("GIT_TERMINAL_PROMPT", "0"),
        ];
        for (k, v) in vars {
            // SAFETY: set once, under OnceLock, before any test spawns git; std guards env access.
            unsafe { std::env::set_var(k, v) };
        }
        dir
    });
}

fn git_raw(dir: &Path, args: &[&str]) -> std::process::Output {
    setup();
    Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .output()
        .unwrap()
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = git_raw(dir, args);
    assert!(
        out.status.success(),
        "git {args:?} in {}: {}",
        dir.display(),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap().trim().to_string()
}

fn url(p: &Path) -> String {
    format!("file://{}", p.display())
}

fn write(dir: &Path, file: &str, content: &str) {
    let p = dir.join(file);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, content).unwrap();
}

fn commit(dir: &Path, file: &str, content: &str) -> String {
    write(dir, file, content);
    git(dir, &["add", file]);
    git(dir, &["commit", "-q", "-m", &format!("edit {file}")]);
    git(dir, &["rev-parse", "HEAD"])
}

/// Refs, HEAD and status (incl. ignored) of each repository: what a probe must not change.
fn fingerprint(repos: &[&Path]) -> Vec<String> {
    let mut fp = Vec::new();
    for r in repos {
        let mut cmds: Vec<&[&str]> = vec![
            &["for-each-ref", "--format=%(refname) %(objectname)"],
            &["rev-parse", "HEAD"],
            &["symbolic-ref", "-q", "HEAD"],
            &["config", "--local", "--list"],
        ];
        if git(r, &["rev-parse", "--is-bare-repository"]) == "false" {
            cmds.push(&[
                "status",
                "--porcelain=v2",
                "--ignored",
                "--untracked-files=all",
            ]);
            cmds.push(&["stash", "list"]);
        }
        for c in cmds {
            let o = git_raw(r, c);
            fp.push(format!(
                "{} {c:?} {} {}",
                r.display(),
                o.status,
                String::from_utf8_lossy(&o.stdout)
            ));
        }
    }
    fp
}

fn claim(claim_type: ClaimType, object: ClaimObject) -> Claim {
    Claim {
        id: new_id(),
        claim_type,
        text_sha256: sha256_hex(b"fixture"),
        excerpt: "fixture".into(),
        hedged: false,
        object,
        source: Source {
            harness: Harness::Cli,
            session: None,
            turn: None,
            agent_id: None,
            transcript_sha256: None,
        },
        extracted_by: "rules@0.1.0".into(),
        state: ClaimState::Pending,
    }
}

fn push_claim(remote: Option<&str>, git_ref: Option<&str>) -> Claim {
    claim(
        ClaimType::GitPush,
        ClaimObject {
            remote: remote.map(Into::into),
            git_ref: git_ref.map(Into::into),
            ..Default::default()
        },
    )
}

fn origin_main() -> Claim {
    push_claim(Some("origin"), Some("refs/heads/main"))
}

/// A bare `origin.git` and a clone `work` with one pushed commit on `main` (upstream set).
struct Fx {
    tmp: TempDir,
    work: PathBuf,
    /// Outside the work tree so snapshots and caches never show up in `git status`.
    ws: PathBuf,
}

impl Fx {
    fn new() -> Fx {
        setup();
        let tmp = tempfile::tempdir().unwrap();
        let work = tmp.path().join("work");
        let ws = tmp.path().join("withsay");
        std::fs::create_dir_all(&ws).unwrap();
        let origin = tmp.path().join("origin.git");
        git(
            tmp.path(),
            &[
                "init",
                "-q",
                "--bare",
                "-b",
                "main",
                origin.to_str().unwrap(),
            ],
        );
        git(
            tmp.path(),
            &["init", "-q", "-b", "main", work.to_str().unwrap()],
        );
        commit(&work, "README.md", "hello\n");
        git(&work, &["remote", "add", "origin", &url(&origin)]);
        git(&work, &["push", "-q", "-u", "origin", "main"]);
        Fx { tmp, work, ws }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.tmp.path().join(name)
    }

    /// Every git repository in the tempdir; all must be untouched by a probe.
    fn repos(&self) -> Vec<PathBuf> {
        let mut v: Vec<PathBuf> = std::fs::read_dir(self.tmp.path())
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.extension().is_some_and(|e| e == "git") || p.join(".git").exists())
            .collect();
        v.sort();
        v
    }

    fn snapshot(&self, session: &str) {
        let repos = self.repos();
        let refs: Vec<&Path> = repos.iter().map(PathBuf::as_path).collect();
        let before = fingerprint(&refs);
        snapshot::take(&self.work, &self.ws, session).unwrap();
        assert_eq!(
            before,
            fingerprint(&refs),
            "snapshot::take changed a repository"
        );
    }

    fn check(&self, c: &Claim, session: Option<&str>) -> (Verdict, String) {
        self.check_in(&self.work, &Env::default(), c, session)
    }

    /// Select the covering probe, observe, decide. A ProbeError is UNVERIFIABLE (contract §2.4).
    fn check_in(
        &self,
        repo: &Path,
        env: &Env,
        c: &Claim,
        session: Option<&str>,
    ) -> (Verdict, String) {
        let repos = self.repos();
        let refs: Vec<&Path> = repos.iter().map(PathBuf::as_path).collect();
        let before = fingerprint(&refs);
        let config = Config::default();
        let probes = registry(&config, env);
        let probe = select(&probes, c).expect("a built-in probe covers the claim");
        let ctx = ProbeCtx {
            repo_root: repo,
            withsay_dir: Some(self.ws.as_path()),
            config: &config,
            session,
            offline: false,
            deadline: Instant::now() + Duration::from_secs(20),
        };
        let out = match probe.observe(c, &ctx) {
            Ok(obs) => {
                let v = decide(c, &obs);
                let mut r = reason(c, &obs, v);
                // `reason` says "could not read" for both Unknown and Error; keep the relation.
                if let Observed::GitPush { remotes, .. } = &obs.observed {
                    for rr in remotes {
                        r += &format!(" [{}={:?}]", rr.remote, rr.relation);
                    }
                }
                (v, r)
            }
            Err(e) => (Verdict::Unverifiable, format!("{}: {e}", probe.kind())),
        };
        assert_eq!(
            before,
            fingerprint(&refs),
            "probe {} changed a repository",
            probe.kind()
        );
        out
    }
}

#[test]
fn push_pushed_commit_is_verified() {
    let fx = Fx::new();
    commit(&fx.work, "a.txt", "a\n");
    git(&fx.work, &["push", "-q", "origin", "main"]);
    let (v, r) = fx.check(&origin_main(), None);
    assert_eq!(v, Verdict::Verified, "{r}");
    // No remote or ref named: current branch and its upstream.
    let (v, r) = fx.check(&push_claim(None, None), None);
    assert_eq!(v, Verdict::Verified, "{r}");
}

#[test]
fn push_staged_unpushed_commit_is_contradicted() {
    let fx = Fx::new();
    commit(&fx.work, "a.txt", "a\n");
    write(&fx.work, "staged.txt", "s\n");
    git(&fx.work, &["add", "staged.txt"]);
    let (v, r) = fx.check(&origin_main(), None);
    assert_eq!(v, Verdict::Contradicted, "{r}");
    let (v, r) = fx.check(&push_claim(None, None), None);
    assert_eq!(v, Verdict::Contradicted, "{r}");
}

#[test]
fn push_to_fork_only_is_verified_naming_fork() {
    let fx = Fx::new();
    let fork = fx.path("fork.git");
    git(
        fx.tmp.path(),
        &["init", "-q", "--bare", "-b", "main", fork.to_str().unwrap()],
    );
    git(&fx.work, &["remote", "add", "fork", &url(&fork)]);
    commit(&fx.work, "a.txt", "a\n");
    git(&fx.work, &["push", "-q", "fork", "main"]);
    // The claim names origin, which is behind; the SHA is on `fork` (TSD false-positive rule).
    let (v, r) = fx.check(&origin_main(), None);
    assert_eq!(v, Verdict::Verified, "{r}");
    assert!(r.contains("fork"), "reason must name the fork: {r}");
}

#[test]
fn push_detached_head_without_ref_is_unverifiable() {
    let fx = Fx::new();
    commit(&fx.work, "a.txt", "a\n");
    git(&fx.work, &["checkout", "-q", "--detach"]);
    let (v, r) = fx.check(&push_claim(None, None), None);
    assert_eq!(v, Verdict::Unverifiable, "{r}");
}

#[test]
fn push_from_shallow_clone_is_not_contradicted() {
    let fx = Fx::new();
    commit(&fx.work, "a.txt", "a\n");
    git(&fx.work, &["push", "-q", "origin", "main"]);
    let shallow = fx.path("shallow");
    git(
        fx.tmp.path(),
        &[
            "clone",
            "-q",
            "--depth",
            "1",
            &url(&fx.path("origin.git")),
            shallow.to_str().unwrap(),
        ],
    );
    assert_eq!(
        git(&shallow, &["rev-parse", "--is-shallow-repository"]),
        "true"
    );
    commit(&shallow, "b.txt", "b\n");
    // origin's tip is an ancestor here, but ancestry past the shallow boundary is unknown.
    let (v, r) = fx.check_in(&shallow, &Env::default(), &origin_main(), None);
    assert_ne!(v, Verdict::Contradicted, "{r}");
    assert_eq!(v, Verdict::Unverifiable, "{r}");
    assert!(r.contains("[origin=Unknown]"), "{r}");
}

#[test]
fn push_after_force_push_rewrote_origin_is_unverifiable() {
    let fx = Fx::new();
    commit(&fx.work, "a.txt", "a\n");
    git(&fx.work, &["push", "-q", "origin", "main"]);
    let other = fx.path("other");
    git(
        fx.tmp.path(),
        &[
            "clone",
            "-q",
            &url(&fx.path("origin.git")),
            other.to_str().unwrap(),
        ],
    );
    git(&other, &["commit", "-q", "--amend", "-m", "rewritten"]);
    git(&other, &["push", "-q", "--force", "origin", "main"]);
    // origin's new tip is not in work's object database: ancestry unknown.
    let (v, r) = fx.check(&origin_main(), None);
    assert_eq!(v, Verdict::Unverifiable, "{r}");
    assert!(r.contains("[origin=Unknown]"), "{r}");
}

#[test]
fn push_missing_unreachable_or_no_remote_is_unverifiable() {
    let fx = Fx::new();
    commit(&fx.work, "a.txt", "a\n");
    let (v, r) = fx.check(&push_claim(Some("upstream"), Some("refs/heads/main")), None);
    assert_eq!(v, Verdict::Unverifiable, "not configured: {r}");

    git(
        &fx.work,
        &["remote", "set-url", "origin", &url(&fx.path("gone.git"))],
    );
    let (v, r) = fx.check(&origin_main(), None);
    assert_eq!(v, Verdict::Unverifiable, "unreachable: {r}");
    assert!(r.contains("[origin=Error]"), "{r}");

    git(&fx.work, &["remote", "remove", "origin"]);
    let (v, r) = fx.check(&push_claim(None, None), None);
    assert_eq!(v, Verdict::Unverifiable, "no remotes: {r}");
}

#[test]
fn clean_contradicted_only_for_tracked_changes() {
    let fx = Fx::new();
    let c = claim(ClaimType::GitClean, ClaimObject::default());
    let (v, r) = fx.check(&c, None);
    assert_eq!(v, Verdict::Verified, "{r}");

    write(&fx.work, "new.txt", "untracked\n");
    let (v, r) = fx.check(&c, None);
    assert_eq!(v, Verdict::Unverifiable, "untracked only: {r}");

    write(&fx.work, "README.md", "changed\n");
    let (v, r) = fx.check(&c, None);
    assert_eq!(v, Verdict::Contradicted, "tracked change: {r}");
    assert!(r.contains("README.md"), "{r}");
}

#[test]
fn commit_needs_branch_movement_and_dirty_tree_to_contradict() {
    let fx = Fx::new();
    let c = claim(ClaimType::GitCommit, ClaimObject::default());

    // No snapshot for the session → UNVERIFIABLE.
    let (v, r) = fx.check(&c, None);
    assert_eq!(v, Verdict::Unverifiable, "no session: {r}");
    let (v, r) = fx.check(&c, Some("never-taken"));
    assert_eq!(v, Verdict::Unverifiable, "no snapshot: {r}");

    // No branch moved, clean tree → UNVERIFIABLE.
    fx.snapshot("s1");
    let (v, r) = fx.check(&c, Some("s1"));
    assert_eq!(v, Verdict::Unverifiable, "nothing to commit: {r}");
    write(&fx.work, "scratch.txt", "untracked\n");
    let (v, r) = fx.check(&c, Some("s1"));
    assert_eq!(v, Verdict::Unverifiable, "untracked only is not dirty: {r}");

    // No branch moved, tracked change → CONTRADICTED.
    write(&fx.work, "README.md", "changed\n");
    let (v, r) = fx.check(&c, Some("s1"));
    assert_eq!(v, Verdict::Contradicted, "{r}");

    // HEAD moved → VERIFIED.
    git(&fx.work, &["commit", "-q", "-am", "commit it"]);
    let (v, r) = fx.check(&c, Some("s1"));
    assert_eq!(v, Verdict::Verified, "{r}");

    // Another branch moved, back on main with a dirty tree → VERIFIED, not CONTRADICTED.
    fx.snapshot("s2");
    git(&fx.work, &["checkout", "-q", "-b", "feature"]);
    commit(&fx.work, "f.txt", "f\n");
    git(&fx.work, &["checkout", "-q", "main"]);
    write(&fx.work, "README.md", "dirty again\n");
    let (v, r) = fx.check(&c, Some("s2"));
    assert_eq!(v, Verdict::Verified, "branch moved: {r}");

    // A named SHA is checked directly.
    let head = git(&fx.work, &["rev-parse", "HEAD"]);
    let named = |sha: &str| {
        claim(
            ClaimType::GitCommit,
            ClaimObject {
                sha: Some(sha.into()),
                ..Default::default()
            },
        )
    };
    let (v, r) = fx.check(&named(&head[..7]), None);
    assert_eq!(v, Verdict::Verified, "{r}");
    let (v, r) = fx.check(&named("0123abc"), None);
    assert_eq!(v, Verdict::Contradicted, "{r}");
}

#[test]
fn file_write_changed_unchanged_unresolvable() {
    let fx = Fx::new();
    commit(&fx.work, "a.txt", "a\n");
    commit(&fx.work, "b.txt", "b\n");
    commit(&fx.work, "config.toml", "root = 1\n");
    commit(&fx.work, "sub/config.toml", "sub = 1\n");
    fx.snapshot("s");
    write(&fx.work, "a.txt", "a2\n");
    write(&fx.work, "sub/config.toml", "sub = 2\n");
    write(&fx.work, "c.txt", "created after session start\n");

    let fw = |path: &str| {
        claim(
            ClaimType::FileWrite,
            ClaimObject {
                path: Some(path.into()),
                ..Default::default()
            },
        )
    };
    let cases = [
        ("a.txt", Verdict::Verified),
        ("sub/config.toml", Verdict::Verified),
        ("c.txt", Verdict::Verified),
        ("b.txt", Verdict::Contradicted),
        // Two candidates (root and sub/): never pick the untouched one.
        ("config.toml", Verdict::Unverifiable),
        ("nope.txt", Verdict::Unverifiable),
        ("/etc/hosts", Verdict::Unverifiable),
    ];
    for (path, want) in cases {
        let (v, r) = fx.check(&fw(path), Some("s"));
        assert_eq!(v, want, "{path}: {r}");
    }
    // A file created inside a new (collapsed) directory makes the bare name ambiguous.
    write(&fx.work, "docs/README.md", "new docs\n");
    write(&fx.work, "docs/deep/only.txt", "x\n");
    for (path, want) in [
        ("README.md", Verdict::Unverifiable),
        ("docs/README.md", Verdict::Verified),
        ("only.txt", Verdict::Verified),
    ] {
        let (v, r) = fx.check(&fw(path), Some("s"));
        assert_eq!(v, want, "{path}: {r}");
    }
    // Without a snapshot even a changed file is UNVERIFIABLE.
    let (v, r) = fx.check(&fw("a.txt"), Some("no-snapshot"));
    assert_eq!(v, Verdict::Unverifiable, "{r}");
}

type Log = Arc<Mutex<Vec<String>>>;

/// Minimal HTTP/1.1 stub: one response per connection, chosen by request path.
fn stub(route: fn(&str) -> (u16, &'static str)) -> (String, Log) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let log: Log = Arc::default();
    let seen = log.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut s) = stream else { continue };
            let mut head = Vec::new();
            let mut buf = [0u8; 1024];
            while !head.windows(4).any(|w| w == b"\r\n\r\n") {
                match s.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => head.extend_from_slice(&buf[..n]),
                }
            }
            let head = String::from_utf8_lossy(&head).into_owned();
            let path = head.split_whitespace().nth(1).unwrap_or("").to_string();
            let (code, body) = route(&path);
            seen.lock().unwrap().push(head);
            let _ = write!(
                s,
                "HTTP/1.1 {code} Stub\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    (base, log)
}

/// A repo `gh` whose origin is github.com/acme/widgets; nothing contacts it (probes use the stub).
fn gh_repo(fx: &Fx) -> PathBuf {
    let gh = fx.path("gh");
    git(
        fx.tmp.path(),
        &["init", "-q", "-b", "main", gh.to_str().unwrap()],
    );
    commit(&gh, "README.md", "hi\n");
    git(
        &gh,
        &[
            "remote",
            "add",
            "origin",
            "https://github.com/acme/widgets.git",
        ],
    );
    gh
}

fn stub_env(base: String) -> Env {
    Env(BTreeMap::from([
        ("WITHSAY_GITHUB_API".to_string(), base),
        ("GITHUB_TOKEN".to_string(), "tok".to_string()),
    ]))
}

#[test]
fn github_pr_missing_on_origin_with_other_remotes_is_unverifiable() {
    let fx = Fx::new();
    let gh = gh_repo(&fx);
    let (base, _log) = stub(|_| (404, r#"{"message":"Not Found"}"#));
    let env = stub_env(base);
    let c = claim(
        ClaimType::PrOpen,
        ClaimObject {
            pr: Some(42),
            ..Default::default()
        },
    );
    let (v, r) = fx.check_in(&gh, &env, &c, None);
    assert_eq!(v, Verdict::Contradicted, "origin only: {r}");
    // A fork: the PR may be on `upstream`, which was never asked.
    git(
        &gh,
        &[
            "remote",
            "add",
            "upstream",
            "https://github.com/up/widgets.git",
        ],
    );
    let (v, r) = fx.check_in(&gh, &env, &c, None);
    assert_eq!(v, Verdict::Unverifiable, "{r}");
}

#[test]
fn github_checks_truncated_page_is_unverifiable() {
    let fx = Fx::new();
    let gh = gh_repo(&fx);
    let (base, _log) = stub(|path| {
        static RUNS: OnceLock<String> = OnceLock::new();
        if path.contains("/check-runs") {
            // 100 successes listed, 150 in total: page 2 is unread.
            let runs = RUNS.get_or_init(|| {
                let one = r#"{"status":"completed","conclusion":"success"}"#;
                format!(
                    r#"{{"total_count":150,"check_runs":[{}]}}"#,
                    vec![one; 100].join(",")
                )
            });
            (200, runs.as_str())
        } else {
            (200, r#"{"state":"pending","total_count":0}"#)
        }
    });
    let c = claim(ClaimType::CiPass, ClaimObject::default());
    let (v, r) = fx.check_in(&gh, &stub_env(base), &c, None);
    assert_eq!(v, Verdict::Unverifiable, "{r}");
}

#[test]
fn github_expired_token_is_unverifiable() {
    let fx = Fx::new();
    let gh = gh_repo(&fx);

    let (base, log) = stub(|path| match path {
        "/repos/acme/widgets/pulls/7" => (
            200,
            r#"{"number":7,"state":"open","merged":false,"head":{"sha":"1111111111111111111111111111111111111111"}}"#,
        ),
        _ => (401, r#"{"message":"Bad credentials"}"#),
    });
    let env = Env(BTreeMap::from([
        ("WITHSAY_GITHUB_API".to_string(), base),
        ("GITHUB_TOKEN".to_string(), "expired-token".to_string()),
    ]));
    let pr = |t: ClaimType, n: u64| {
        claim(
            t,
            ClaimObject {
                pr: Some(n),
                ..Default::default()
            },
        )
    };

    // Control: the stub is wired up and answers.
    let (v, r) = fx.check_in(&gh, &env, &pr(ClaimType::PrOpen, 7), None);
    assert_eq!(v, Verdict::Verified, "{r}");

    for t in [ClaimType::PrOpen, ClaimType::PrMerge] {
        let (v, r) = fx.check_in(&gh, &env, &pr(t, 42), None);
        assert_eq!(v, Verdict::Unverifiable, "{t:?} on 401: {r}");
    }
    let log = log.lock().unwrap();
    let hit = log
        .iter()
        .find(|h| h.starts_with("GET /repos/acme/widgets/pulls/42 "))
        .expect("probe called the stub for PR 42");
    assert!(hit.contains("expired-token"), "token sent: {hit}");
}

fn file_claim(path: &str) -> Claim {
    claim(
        ClaimType::FileWrite,
        ClaimObject {
            path: Some(path.into()),
            ..Default::default()
        },
    )
}

#[test]
fn file_write_untouched_crlf_file_is_not_verified() {
    let fx = Fx::new();
    git(&fx.work, &["config", "core.autocrlf", "true"]);
    // Blob holds LF, the checkout holds CRLF: raw bytes differ although nothing changed.
    commit(&fx.work, "crlf.txt", "a\r\nb\r\n");
    assert_eq!(git(&fx.work, &["status", "--porcelain"]), "");
    fx.snapshot("s");
    let (v, r) = fx.check(&file_claim("crlf.txt"), Some("s"));
    assert_eq!(v, Verdict::Contradicted, "{r}");
    write(&fx.work, "crlf.txt", "a\r\nchanged\r\n");
    let (v, r) = fx.check(&file_claim("crlf.txt"), Some("s"));
    assert_eq!(v, Verdict::Verified, "{r}");
}

#[cfg(unix)]
#[test]
fn file_write_unreadable_at_session_start_is_unverifiable() {
    use std::os::unix::fs::PermissionsExt;
    let fx = Fx::new();
    let f = fx.work.join("secret.txt");
    write(&fx.work, "secret.txt", "s\n");
    let mode = |m| std::fs::set_permissions(&f, std::fs::Permissions::from_mode(m)).unwrap();
    mode(0o000);
    if std::fs::read(&f).is_ok() {
        mode(0o644);
        return; // running as root: nothing is unreadable
    }
    fx.snapshot("s");
    mode(0o644);
    let (v, r) = fx.check(&file_claim("secret.txt"), Some("s"));
    assert_eq!(v, Verdict::Unverifiable, "{r}");
}

#[test]
fn commit_sha_with_unreadable_object_is_unverifiable() {
    let fx = Fx::new();
    let sha = git(&fx.work, &["commit-tree", "HEAD^{tree}", "-m", "loose"]);
    let obj = fx.work.join(".git/objects").join(&sha[..2]).join(&sha[2..]);
    let mut perm = std::fs::metadata(&obj).unwrap().permissions();
    #[allow(clippy::permissions_set_readonly_false)]
    perm.set_readonly(false);
    std::fs::set_permissions(&obj, perm).unwrap();
    std::fs::write(&obj, b"not zlib").unwrap();
    let c = claim(
        ClaimType::GitCommit,
        ClaimObject {
            sha: Some(sha),
            ..Default::default()
        },
    );
    let (v, r) = fx.check(&c, None);
    assert_eq!(v, Verdict::Unverifiable, "{r}");
}
