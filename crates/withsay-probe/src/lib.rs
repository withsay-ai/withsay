//! withsay-probe: read-only probes that check a claim against the world (contract §4).

mod custom;
mod git_probes;
pub mod github;
pub mod gitread;
pub mod snapshot;
mod tests_rerun;

use std::io::{Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use withsay_core::{Claim, Config, Env, Probe, ProbeError};

pub use custom::CustomProbe;
pub use git_probes::{FilesHash, GitHead, GitLsRemote, GitStatus};
pub use github::{GithubChecks, GithubPull};
pub use tests_rerun::{TestCounts, TestsRerun, parse_go, parse_jest, parse_junit, parse_libtest};

/// Files larger than this are never hashed (contract §4.1).
pub(crate) const MAX_FILE: u64 = 64 * 1024 * 1024;

/// Built-in probes in priority order, then custom probes found on PATH.
pub fn registry(config: &Config, env: &Env) -> Vec<Box<dyn Probe>> {
    let mut probes: Vec<Box<dyn Probe>> = vec![
        Box::new(GitLsRemote),
        Box::new(GitHead),
        Box::new(GitStatus),
        Box::new(FilesHash),
    ];
    if config.probes.test.command.is_some() {
        probes.push(Box::new(TestsRerun));
    }
    probes.push(Box::new(GithubPull { env: env.clone() }));
    probes.push(Box::new(GithubChecks { env: env.clone() }));
    // Built-ins come first, so `select` only reaches a custom probe when no built-in covers.
    probes.extend(
        custom::discover(env)
            .into_iter()
            .map(|p| Box::new(p) as Box<dyn Probe>),
    );
    probes
}

/// First probe whose `covers` is true.
pub fn select<'a>(probes: &'a [Box<dyn Probe>], claim: &Claim) -> Option<&'a dyn Probe> {
    probes.iter().find(|p| p.covers(claim)).map(|p| p.as_ref())
}

pub(crate) fn other(e: impl std::fmt::Display) -> ProbeError {
    ProbeError::Other(cap(&e.to_string()))
}

/// Cut text that came from the agent or the world to 200 characters.
pub(crate) fn cap(s: &str) -> String {
    s.chars().take(200).collect()
}

pub(crate) fn remaining(deadline: Instant) -> Duration {
    deadline.saturating_duration_since(Instant::now())
}

pub(crate) fn elapsed_ms(start: Instant) -> u64 {
    start.elapsed().as_millis() as u64
}

pub(crate) fn open(repo_root: &Path) -> Result<gix::Repository, ProbeError> {
    gix::open(repo_root).map_err(|_| ProbeError::NotARepo)
}

pub(crate) fn blake3_hex(bytes: &[u8]) -> String {
    blake3::hash(bytes).to_hex().to_string()
}

/// Run `git` through the core allow-listed runner; non-zero exit is an error here.
pub(crate) fn git_ok(
    repo: &Path,
    cmd: withsay_core::git::GitCmd<'_>,
    timeout: Duration,
) -> Result<Vec<u8>, ProbeError> {
    use withsay_core::git::GitError;
    match withsay_core::git::run(repo, cmd, timeout) {
        Ok(out) if out.status == 0 => Ok(out.stdout),
        Ok(out) => Err(other(String::from_utf8_lossy(&out.stderr).trim())),
        Err(GitError::Timeout) => Err(ProbeError::Timeout),
        Err(e) => Err(other(e)),
    }
}

/// One `git status --porcelain=v2` line.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct StatusEntry {
    /// '1', '2', 'u', '?' or '!'.
    pub kind: char,
    /// Porcelain v2 `<sub>` field ("N..." or "S..."); empty for '?' and '!'.
    pub sub: String,
    pub path: String,
    /// Original path of a rename/copy ('2' lines).
    pub orig: Option<String>,
}

impl StatusEntry {
    pub fn tracked(&self) -> bool {
        matches!(self.kind, '1' | '2' | 'u')
    }
}

pub(crate) fn parse_status(out: &[u8]) -> Vec<StatusEntry> {
    let text = String::from_utf8_lossy(out);
    text.lines()
        .filter_map(|line| {
            let kind = line.chars().next()?;
            // Number of space-separated fields before the path.
            let skip = match kind {
                '1' => 8,
                '2' => 9,
                'u' => 10,
                '?' | '!' => 1,
                _ => return None,
            };
            let mut parts = line.splitn(skip + 1, ' ');
            let fields: Vec<&str> = parts.by_ref().take(skip).collect();
            let rest = parts.next()?;
            let sub = if skip > 1 {
                fields[2].to_string()
            } else {
                String::new()
            };
            let (path, orig) = match rest.split_once('\t') {
                Some((p, o)) if kind == '2' => (unquote(p), Some(unquote(o))),
                _ => (unquote(rest), None),
            };
            Some(StatusEntry {
                kind,
                sub,
                path,
                orig,
            })
        })
        .collect()
}

/// Undo git's C-style path quoting (`core.quotePath`).
pub(crate) fn unquote(s: &str) -> String {
    let Some(inner) = s.strip_prefix('"').and_then(|s| s.strip_suffix('"')) else {
        return s.to_string();
    };
    let b = inner.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] != b'\\' || i + 1 == b.len() {
            out.push(b[i]);
            i += 1;
            continue;
        }
        let octal = b
            .get(i + 1..i + 4)
            .filter(|d| d.iter().all(|c| (b'0'..=b'7').contains(c)));
        if let Some(d) = octal {
            let v = d.iter().fold(0u16, |v, c| v * 8 + u16::from(c - b'0'));
            out.push(v as u8);
            i += 4;
            continue;
        }
        out.push(match b[i + 1] {
            b'n' => b'\n',
            b't' => b'\t',
            b'r' => b'\r',
            b'a' => 7,
            b'b' => 8,
            b'f' => 12,
            b'v' => 11,
            other => other,
        });
        i += 2;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Spawn a program without a shell, feed `stdin`, wait at most `timeout`.
/// Returns (exit code, stdout capped at 1 MiB). Kills the child on timeout.
pub(crate) fn run_cmd(
    cmd: &mut Command,
    stdin: Option<&[u8]>,
    timeout: Duration,
) -> Result<(Option<i32>, Vec<u8>), ProbeError> {
    cmd.stdin(if stdin.is_some() {
        Stdio::piped()
    } else {
        Stdio::null()
    })
    .stdout(Stdio::piped())
    .stderr(Stdio::null());
    let mut child = cmd.spawn().map_err(other)?;
    if let (Some(input), Some(mut pipe)) = (stdin, child.stdin.take()) {
        // A probe that exits without reading stdin is not an error by itself.
        let _ = pipe.write_all(input);
    }
    let mut stdout = child.stdout.take().expect("piped");
    let reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stdout.by_ref().take(1 << 20).read_to_end(&mut buf);
        let _ = std::io::copy(&mut stdout, &mut std::io::sink());
        buf
    });
    let start = Instant::now();
    let status = loop {
        match child.try_wait().map_err(other)? {
            Some(s) => break s,
            None if start.elapsed() >= timeout => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(ProbeError::Timeout);
            }
            None => std::thread::sleep(Duration::from_millis(5)),
        }
    };
    let out = reader.join().unwrap_or_default();
    Ok((status.code(), out))
}

#[cfg(test)]
mod tests {
    use super::*;
    use withsay_core::{ClaimObject, ClaimState, ClaimType, Harness, Source};

    pub(crate) fn claim(t: ClaimType, object: ClaimObject) -> Claim {
        Claim {
            id: "01TEST".into(),
            claim_type: t,
            text_sha256: String::new(),
            excerpt: String::new(),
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

    #[test]
    fn status_lines() {
        let out = b"1 .M N... 100644 100644 100644 aa bb src/a.rs\n\
2 R. N... 100644 100644 100644 aa bb R100 new name.rs\told.rs\n\
1 .M S.M. 160000 160000 160000 aa bb sub\n\
u UU N... 100644 100644 100644 100644 aa bb cc c.rs\n\
? \"caf\\303\\251.txt\"\n\
! target/\n\
# branch.oid abc\n";
        let e = parse_status(out);
        assert_eq!(e.len(), 6);
        assert_eq!(e[0].path, "src/a.rs");
        assert_eq!(e[0].sub, "N...");
        assert_eq!(e[1].path, "new name.rs");
        assert_eq!(e[1].orig.as_deref(), Some("old.rs"));
        assert_eq!(e[2].sub, "S.M.");
        assert_eq!(e[3].path, "c.rs");
        assert!(e[3].tracked());
        assert_eq!(e[4].path, "café.txt");
        assert!(!e[4].tracked());
        assert_eq!(e[5].kind, '!');
        assert_eq!(e[5].path, "target/");
    }

    #[test]
    fn unquote_escapes() {
        assert_eq!(unquote("plain"), "plain");
        assert_eq!(unquote(r#""a\"b\\c\td""#), "a\"b\\c\td");
        assert_eq!(unquote(r#""\303\251""#), "é");
    }

    #[test]
    fn registry_order_and_select() {
        let mut config = Config::default();
        let env = Env::default();
        let kinds: Vec<_> = registry(&config, &env).iter().map(|p| p.kind()).collect();
        assert_eq!(
            kinds,
            [
                "git.ls_remote",
                "git.head",
                "git.status",
                "files.hash",
                "github.pull",
                "github.checks"
            ]
        );
        config.probes.test.command = Some("cargo test".into());
        let probes = registry(&config, &env);
        let pick = |t, o| select(&probes, &claim(t, o)).map(|p| p.kind());
        assert_eq!(
            pick(ClaimType::GitPush, ClaimObject::default()),
            Some("git.ls_remote")
        );
        assert_eq!(
            pick(ClaimType::TestPass, ClaimObject::default()),
            Some("tests.rerun")
        );
        assert_eq!(pick(ClaimType::FileWrite, ClaimObject::default()), None);
        let path = ClaimObject {
            path: Some("a.rs".into()),
            ..Default::default()
        };
        assert_eq!(pick(ClaimType::FileWrite, path), Some("files.hash"));
        assert_eq!(pick(ClaimType::DeployLive, ClaimObject::default()), None);
    }

    #[test]
    fn run_cmd_timeout_and_output() {
        let (code, out) = run_cmd(
            Command::new("cat").arg("-"),
            Some(b"hi\n"),
            Duration::from_secs(5),
        )
        .unwrap();
        assert_eq!((code, out.as_slice()), (Some(0), b"hi\n".as_slice()));
        let err = run_cmd(
            Command::new("sleep").arg("5"),
            None,
            Duration::from_millis(100),
        );
        assert_eq!(err, Err(ProbeError::Timeout));
    }
}
