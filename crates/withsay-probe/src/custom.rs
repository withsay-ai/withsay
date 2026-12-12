//! Custom probe protocol (contract §4.2): `withsay-probe-<claim type>` on PATH,
//! one JSON line in, one JSON line out.

use crate::git_probes::timed;
use crate::{other, remaining, run_cmd};
use serde_json::json;
use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;
use withsay_core::{
    Claim, ClaimType, Cost, Env, Observation, Observed, Probe, ProbeCtx, ProbeError,
};

const TIMEOUT: Duration = Duration::from_secs(10);
const MAX_OBSERVED: usize = 4096;

pub struct CustomProbe {
    pub claim_type: ClaimType,
    pub exe: PathBuf,
}

/// One probe per claim type that has an executable `withsay-probe-<type>` on `$PATH`.
pub(crate) fn discover(env: &Env) -> Vec<CustomProbe> {
    let Some(path) = env.get("PATH") else {
        return Vec::new();
    };
    ClaimType::ALL
        .into_iter()
        .filter_map(|t| {
            let name = format!("withsay-probe-{}", t.as_str());
            std::env::split_paths(path)
                .map(|dir| dir.join(&name))
                .find(|p| is_executable(p))
                .map(|exe| CustomProbe { claim_type: t, exe })
        })
        .collect()
}

#[cfg(unix)]
fn is_executable(p: &std::path::Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn is_executable(p: &std::path::Path) -> bool {
    p.is_file()
}

impl Probe for CustomProbe {
    fn kind(&self) -> &'static str {
        "custom"
    }
    fn covers(&self, claim: &Claim) -> bool {
        claim.claim_type == self.claim_type
    }
    fn cost(&self) -> Cost {
        Cost::Slow
    }
    fn observe(&self, claim: &Claim, ctx: &ProbeCtx) -> Result<Observation, ProbeError> {
        let kind = format!("custom.{}", self.claim_type.as_str());
        timed(&kind, || {
            let mut line = serde_json::to_vec(&json!({ "claim": claim })).map_err(other)?;
            line.push(b'\n');
            let mut cmd = Command::new(&self.exe);
            cmd.current_dir(ctx.repo_root);
            let (code, out) = run_cmd(&mut cmd, Some(&line), remaining(ctx.deadline).min(TIMEOUT))?;
            if code != Some(0) {
                return Err(other(format!("{kind} exited with {code:?}")));
            }
            let observed = parse_reply(&out)?;
            Ok((
                json!({ "exe": crate::cap(&self.exe.display().to_string()) }),
                observed,
            ))
        })
    }
}

/// `{"verdict":"VERIFIED"|"CONTRADICTED"|"UNVERIFIABLE","observed":…}` on the first line.
pub(crate) fn parse_reply(out: &[u8]) -> Result<Observed, ProbeError> {
    let text = String::from_utf8_lossy(out);
    let line = text.lines().next().filter(|l| !l.trim().is_empty());
    let line = line.ok_or_else(|| other("custom probe printed nothing"))?;
    let mut v: serde_json::Value =
        serde_json::from_str(line).map_err(|e| other(format!("custom probe reply: {e}")))?;
    let verdict = v
        .get("verdict")
        .and_then(|x| x.as_str())
        .unwrap_or_default()
        .to_string();
    if !["VERIFIED", "CONTRADICTED", "UNVERIFIABLE"].contains(&verdict.as_str()) {
        return Err(other(format!("custom probe verdict {verdict:?}")));
    }
    let observed = v
        .get_mut("observed")
        .map(serde_json::Value::take)
        .unwrap_or_default();
    if observed.to_string().len() > MAX_OBSERVED {
        return Err(other("custom probe observed is over 4 KiB"));
    }
    Ok(Observed::Custom { verdict, observed })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reply_parsing() {
        let ok =
            parse_reply(b"{\"verdict\":\"VERIFIED\",\"observed\":{\"v\":1}}\nignored\n").unwrap();
        assert_eq!(
            ok,
            Observed::Custom {
                verdict: "VERIFIED".into(),
                observed: json!({"v": 1})
            }
        );
        assert!(parse_reply(b"{\"verdict\":\"UNVERIFIABLE\"}").is_ok());
        for bad in [
            &b""[..],
            b"\n",
            b"not json",
            b"{\"verdict\":\"STALE\"}",
            b"{\"verdict\":\"verified\"}",
            b"{\"observed\":{}}",
        ] {
            assert!(
                parse_reply(bad).is_err(),
                "{:?}",
                String::from_utf8_lossy(bad)
            );
        }
        let big = format!(
            "{{\"verdict\":\"VERIFIED\",\"observed\":\"{}\"}}",
            "x".repeat(5000)
        );
        assert!(parse_reply(big.as_bytes()).is_err());
    }
}
