//! tests.rerun [v0.2]: re-run the configured test command in a sandboxed, detached worktree.

use crate::git_probes::timed;
use crate::{cap, git_ok, open, other, remaining};
use serde_json::json;
use std::path::{Path, PathBuf};
use std::time::Duration;
use withsay_core::git::GitCmd;
use withsay_core::{
    Claim, ClaimType, Cost, Observation, Observed, Probe, ProbeCtx, ProbeError, TestFormat,
};
use withsay_sandbox::{SandboxError, Spec};

pub struct TestsRerun;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TestCounts {
    pub passed: u32,
    pub failed: u32,
    pub skipped: u32,
}

impl Probe for TestsRerun {
    fn kind(&self) -> &'static str {
        "tests.rerun"
    }
    fn covers(&self, claim: &Claim) -> bool {
        claim.claim_type == ClaimType::TestPass
    }
    fn cost(&self) -> Cost {
        Cost::Slow
    }
    fn observe(&self, _claim: &Claim, ctx: &ProbeCtx) -> Result<Observation, ProbeError> {
        let cfg = &ctx.config.probes.test;
        let command = cfg
            .command
            .clone()
            .ok_or_else(|| ProbeError::Unresolved("probes.test.command".into()))?;
        timed(self.kind(), || {
            let repo = open(ctx.repo_root)?;
            let sha = repo
                .head_id()
                .map_err(|_| ProbeError::Unresolved("HEAD".into()))?
                .to_string();
            // The re-run checks out HEAD; with uncommitted changes it would test other code.
            // shortcut: untracked files are not counted, they rarely change a test result.
            if crate::git_probes::tracked_dirty(&crate::git_probes::status(ctx)?) {
                return Err(ProbeError::Unresolved(
                    "uncommitted changes: a re-run of HEAD would not test the working tree".into(),
                ));
            }
            let inputs = json!({ "command": cap(&command), "format": cfg.format, "sha": sha });
            let tmp = tempfile::tempdir().map_err(other)?;
            let wt = tmp.path().join("wt");
            git_ok(
                ctx.repo_root,
                GitCmd::WorktreeAddDetach {
                    path: &wt,
                    sha: &sha,
                },
                remaining(ctx.deadline).min(Duration::from_secs(120)),
            )?;
            // Removes the worktree on every exit path, including panics; `tmp` is dropped after it.
            let _guard = Worktree {
                repo: ctx.repo_root,
                path: wt.clone(),
            };
            let spec = Spec {
                command: &command,
                cwd: &wt,
                timeout: Duration::from_secs(cfg.timeout_s).min(remaining(ctx.deadline)),
                network: cfg.network,
                allow_unsandboxed: cfg.allow_unsandboxed,
            };
            let out = withsay_sandbox::run(&spec).map_err(|e| match e {
                SandboxError::NoMechanism => ProbeError::NoSandbox,
                SandboxError::Io(m) => other(m),
            })?;
            if out.timed_out {
                return Err(ProbeError::Timeout);
            }
            let counts = match cfg.format {
                TestFormat::Junit => cfg
                    .report
                    .as_deref()
                    .and_then(|r| std::fs::read(wt.join(r)).ok())
                    .map(|b| parse_junit(&String::from_utf8_lossy(&b))),
                TestFormat::Jest => parse_jest(&String::from_utf8_lossy(&out.stdout)),
                TestFormat::Go => parse_go(&String::from_utf8_lossy(&out.stdout)),
                TestFormat::Libtest => parse_libtest(&String::from_utf8_lossy(&out.stdout)),
            };
            let c = counts.unwrap_or_default();
            let observed = Observed::TestRun {
                sha: sha.clone(),
                command: cap(&command),
                exit_code: out.exit_code,
                parsed: counts.is_some(),
                passed: c.passed,
                failed: c.failed,
                skipped: c.skipped,
                mechanism: out.mechanism.name().into(),
            };
            Ok((inputs, observed))
        })
    }
}

struct Worktree<'a> {
    repo: &'a Path,
    path: PathBuf,
}

impl Drop for Worktree<'_> {
    fn drop(&mut self) {
        let cmd = GitCmd::WorktreeRemove { path: &self.path };
        let _ = withsay_core::git::run(self.repo, cmd, Duration::from_secs(60));
    }
}

/// JUnit XML by tag scan (D16): each `<testcase>` is failed if it holds `<failure` or `<error`,
/// else skipped if it holds `<skipped`, else passed.
pub fn parse_junit(xml: &str) -> TestCounts {
    let mut c = TestCounts::default();
    let mut rest = xml;
    while let Some(i) = find_tag(rest, "<testcase") {
        rest = &rest[i + "<testcase".len()..];
        let open_end = rest.find('>').unwrap_or(rest.len());
        let body = if rest[..open_end].ends_with('/') {
            ""
        } else {
            let body = &rest[open_end.min(rest.len())..];
            &body[..body.find("</testcase").unwrap_or(body.len())]
        };
        if find_tag(body, "<failure").is_some() || find_tag(body, "<error").is_some() {
            c.failed += 1;
        } else if find_tag(body, "<skipped").is_some() {
            c.skipped += 1;
        } else {
            c.passed += 1;
        }
        rest = &rest[open_end.min(rest.len())..];
    }
    c
}

/// Position of `<name` followed by a non-name character (so `<testcase` does not match `<testcases`).
fn find_tag(s: &str, tag: &str) -> Option<usize> {
    let mut from = 0;
    while let Some(i) = s[from..].find(tag) {
        let at = from + i;
        match s[at + tag.len()..].chars().next() {
            Some(c) if c.is_alphanumeric() || c == '-' || c == '_' => from = at + tag.len(),
            _ => return Some(at),
        }
    }
    None
}

/// Jest (and vitest's jest-compatible) `--json`: the last JSON object on stdout.
pub fn parse_jest(stdout: &str) -> Option<TestCounts> {
    let n = |v: &serde_json::Value, k: &str| v.get(k).and_then(|x| x.as_u64()).unwrap_or(0) as u32;
    let summary = |v: serde_json::Value| {
        v.get("numPassedTests").is_some().then(|| TestCounts {
            passed: n(&v, "numPassedTests"),
            failed: n(&v, "numFailedTests"),
            skipped: n(&v, "numPendingTests") + n(&v, "numTodoTests"),
        })
    };
    stdout
        .lines()
        .rev()
        .filter(|l| l.trim_start().starts_with('{'))
        .find_map(|l| serde_json::from_str(l).ok().and_then(summary))
        .or_else(|| serde_json::from_str(stdout.trim()).ok().and_then(summary))
}

/// `go test -json`: events with a `Test` field, counted by `Action`.
pub fn parse_go(stdout: &str) -> Option<TestCounts> {
    count_events(
        stdout,
        |v| v.get("Test").is_some(),
        "Action",
        ["pass", "fail", "skip"],
    )
}

/// libtest `--format json`: `"type":"test"` events, counted by `event`.
pub fn parse_libtest(stdout: &str) -> Option<TestCounts> {
    count_events(
        stdout,
        |v| v.get("type").and_then(|t| t.as_str()) == Some("test"),
        "event",
        ["ok", "failed", "ignored"],
    )
}

/// None when no matching event line was found.
fn count_events(
    stdout: &str,
    is_test: impl Fn(&serde_json::Value) -> bool,
    field: &str,
    [pass, fail, skip]: [&str; 3],
) -> Option<TestCounts> {
    let mut c = TestCounts::default();
    let mut seen = false;
    for v in stdout
        .lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
    {
        if !is_test(&v) {
            continue;
        }
        seen = true;
        match v.get(field).and_then(|a| a.as_str()) {
            Some(a) if a == pass => c.passed += 1,
            Some(a) if a == fail => c.failed += 1,
            Some(a) if a == skip => c.skipped += 1,
            _ => {}
        }
    }
    seen.then_some(c)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tc(passed: u32, failed: u32, skipped: u32) -> TestCounts {
        TestCounts {
            passed,
            failed,
            skipped,
        }
    }

    #[test]
    fn junit() {
        let xml = r#"<?xml version="1.0"?>
<testsuites><testsuite name="s" tests="6">
  <testcase name="a" classname="x"/>
  <testcase name="b"><failure message="boom">trace</failure></testcase>
  <testcase name="c"><skipped/></testcase>
  <testcase name="d"><skipped message="later"></skipped></testcase>
  <testcase name="e"><error type="x"/></testcase>
  <testcase name="f"><system-out>ok</system-out></testcase>
</testsuite></testsuites>"#;
        assert_eq!(parse_junit(xml), tc(2, 2, 2));
        assert_eq!(parse_junit(""), tc(0, 0, 0));
        assert_eq!(
            parse_junit("<testcases><testcase/></testcases>"),
            tc(1, 0, 0)
        );
        // pytest writes <error> for errors and <skipped> for skips the same way.
        assert_eq!(
            parse_junit("<testcase name=\"t\"><errors/></testcase>"),
            tc(1, 0, 0)
        );
    }

    #[test]
    fn jest() {
        let out = "PASS x\n{\"numPassedTests\":5,\"numFailedTests\":1,\"numPendingTests\":2,\"numTodoTests\":1}\n";
        assert_eq!(parse_jest(out), Some(tc(5, 1, 3)));
        let multi = "{\n \"numPassedTests\": 3,\n \"numFailedTests\": 0\n}";
        assert_eq!(parse_jest(multi), Some(tc(3, 0, 0)));
        assert_eq!(parse_jest("no json here"), None);
        assert_eq!(parse_jest("{\"other\":1}"), None);
    }

    #[test]
    fn go() {
        let out = r#"{"Action":"run","Test":"TestA"}
{"Action":"pass","Test":"TestA"}
{"Action":"fail","Test":"TestB"}
{"Action":"skip","Test":"TestC"}
{"Action":"pass","Package":"p"}
not json"#;
        assert_eq!(parse_go(out), Some(tc(1, 1, 1)));
        assert_eq!(parse_go("{\"Action\":\"pass\",\"Package\":\"p\"}"), None);
    }

    #[test]
    fn libtest() {
        let out = r#"{ "type": "suite", "event": "started", "test_count": 3 }
{ "type": "test", "event": "started", "name": "a" }
{ "type": "test", "name": "a", "event": "ok" }
{ "type": "test", "name": "b", "event": "failed" }
{ "type": "test", "name": "c", "event": "ignored" }
{ "type": "suite", "event": "failed", "passed": 1 }"#;
        assert_eq!(parse_libtest(out), Some(tc(1, 1, 1)));
        assert_eq!(parse_libtest(""), None);
    }
}
