//! Spawns the built binary inside a temp environment (contract §1.2): every path variable points into a tempdir.
#![allow(dead_code)]

#[cfg(unix)]
pub mod daemon;

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

pub struct Env {
    pub tmp: tempfile::TempDir,
}

impl Env {
    pub fn new() -> Env {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(tmp.path().join("home")).unwrap();
        std::fs::write(tmp.path().join("gitconfig"), "").unwrap();
        Env { tmp }
    }

    pub fn root(&self) -> PathBuf {
        // Canonical, so paths match what git and the binary report (macOS /var → /private/var).
        let p = self.tmp.path().canonicalize().unwrap();
        // Windows canonical paths are verbatim (`\\?\C:\…`); git cannot read config files through them.
        match p.to_str().and_then(|s| s.strip_prefix(r"\\?\")) {
            Some(s) => PathBuf::from(s),
            None => p,
        }
    }

    pub fn home(&self) -> PathBuf {
        self.root().join("home")
    }

    fn apply(&self, c: &mut Command) {
        let home = self.home();
        let gitcfg = self.root().join("gitconfig");
        c.env_clear()
            .env("PATH", std::env::var("PATH").unwrap_or_default())
            .env("HOME", &home)
            .env("WITHSAY_HOME", home.join(".config/withsay"))
            .env("XDG_CONFIG_HOME", home.join(".config"))
            .env("WITHSAY_KEY_DIR", home.join("keys"))
            .env("CLAUDE_CONFIG_DIR", home.join(".claude"))
            .env("CODEX_HOME", home.join(".codex"))
            .env(
                "WITHSAY_SYSTEM_CONFIG",
                self.root().join("no-system/config.toml"),
            )
            .env("WITHSAY_GITHUB_API", "http://127.0.0.1:9")
            .env("GIT_CONFIG_GLOBAL", &gitcfg)
            .env("GIT_CONFIG_SYSTEM", &gitcfg)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@example.invalid")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@example.invalid");
        // Windows processes (git included) need SYSTEMROOT to start their networking and crypto.
        if let Some(v) = std::env::var_os("SYSTEMROOT") {
            c.env("SYSTEMROOT", v);
        }
    }

    pub fn git(&self, dir: &Path, args: &[&str]) -> String {
        let mut c = Command::new("git");
        self.apply(&mut c);
        let out = c.arg("-C").arg(dir).args(args).output().unwrap();
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    /// The binary as a Command with the temp env applied, in `cwd`.
    pub fn command(&self, cwd: &Path) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_withsay"));
        self.apply(&mut c);
        c.current_dir(cwd);
        c
    }

    /// Runs the binary in `cwd` with `stdin` (None = closed).
    pub fn run(&self, cwd: &Path, args: &[&str], stdin: Option<&str>) -> Output {
        let mut c = Command::new(env!("CARGO_BIN_EXE_withsay"));
        self.apply(&mut c);
        c.current_dir(cwd)
            .args(args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        c.stdin(if stdin.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        });
        let mut child = c.spawn().unwrap();
        if let Some(s) = stdin {
            child.stdin.take().unwrap().write_all(s.as_bytes()).unwrap();
        }
        child.wait_with_output().unwrap()
    }

    /// Runs the binary with its stdout pipe already closed by the reader (writes get EPIPE).
    pub fn run_stdout_closed(&self, cwd: &Path, args: &[&str], stdin: &str) -> Output {
        let mut c = Command::new(env!("CARGO_BIN_EXE_withsay"));
        self.apply(&mut c);
        let mut child = c
            .current_dir(cwd)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        // Close the read end before the binary can print: it reads all of stdin first.
        drop(child.stdout.take());
        child
            .stdin
            .take()
            .unwrap()
            .write_all(stdin.as_bytes())
            .unwrap();
        child.wait_with_output().unwrap()
    }

    /// Bare `origin`, a clone `work` on `main` with one pushed commit, a second commit
    /// that is committed but not pushed, and a staged file.
    pub fn fixture(&self) -> PathBuf {
        self.fixture_named("work")
    }

    pub fn fixture_named(&self, name: &str) -> PathBuf {
        let root = self.root();
        let origin = root.join(format!("{name}-origin.git"));
        let work = root.join(name);
        std::fs::create_dir_all(&work).unwrap();
        self.git(
            &root,
            &[
                "init",
                "-q",
                "--bare",
                "-b",
                "main",
                origin.to_str().unwrap(),
            ],
        );
        self.git(&work, &["init", "-q", "-b", "main"]);
        self.git(
            &work,
            &["remote", "add", "origin", origin.to_str().unwrap()],
        );
        std::fs::write(work.join("README.md"), "hello\n").unwrap();
        self.git(&work, &["add", "README.md"]);
        self.git(&work, &["commit", "-q", "-m", "first"]);
        self.git(&work, &["push", "-q", "-u", "origin", "main"]);
        std::fs::write(work.join("src.txt"), "two\n").unwrap();
        self.git(&work, &["add", "src.txt"]);
        self.git(&work, &["commit", "-q", "-m", "second"]);
        std::fs::write(work.join("staged.txt"), "staged\n").unwrap();
        self.git(&work, &["add", "staged.txt"]);
        work
    }

    pub fn init(&self, repo: &Path) {
        let out = self.run(repo, &["init", "--no-banner"], None);
        assert_eq!(
            out.status.code(),
            Some(0),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

pub fn stdout(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}

pub fn stop_json(session: &str, cwd: &Path, message: &str) -> String {
    serde_json::json!({"session_id": session, "transcript_path": null, "cwd": cwd,
        "hook_event_name": "Stop", "stop_hook_active": false, "last_assistant_message": message})
    .to_string()
}

pub fn session_start_json(session: &str, cwd: &Path) -> String {
    serde_json::json!({"session_id": session, "cwd": cwd, "hook_event_name": "SessionStart", "source": "startup"})
        .to_string()
}

pub fn lines(path: &Path) -> usize {
    std::fs::read_to_string(path)
        .map(|s| s.lines().count())
        .unwrap_or(0)
}

pub fn checkpoints(repo: &Path) -> usize {
    std::fs::read_to_string(repo.join(".withsay/log/checkpoints.txt"))
        .map(|s| s.matches("\n— ").count())
        .unwrap_or(0)
}
