use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum ClaimType {
    #[serde(rename = "git.commit")]
    GitCommit,
    #[serde(rename = "git.push")]
    GitPush,
    #[serde(rename = "git.clean")]
    GitClean,
    #[serde(rename = "file.write")]
    FileWrite,
    #[serde(rename = "test.pass")]
    TestPass,
    #[serde(rename = "pr.open")]
    PrOpen,
    #[serde(rename = "pr.merge")]
    PrMerge,
    #[serde(rename = "ci.pass")]
    CiPass,
    #[serde(rename = "pkg.publish")]
    PkgPublish,
    #[serde(rename = "deploy.live")]
    DeployLive,
    #[serde(rename = "task.done")]
    TaskDone,
    #[serde(rename = "action.write")]
    ActionWrite,
    #[serde(rename = "action.read")]
    ActionRead,
    #[serde(rename = "action.other")]
    ActionOther,
    /// A value stated about a supplied document (frameworks.md §16).
    #[serde(rename = "fact.value")]
    FactValue,
    /// A source version the caller declared withdrawn, checked on one tested route (frameworks.md §19).
    #[serde(rename = "source.withdrawn")]
    SourceWithdrawn,
    /// An independently authorised source, looked for on the same route (frameworks.md §19).
    #[serde(rename = "source.control")]
    SourceControl,
    /// A subject withheld from the channels an operator named (unlearn.md §6).
    #[serde(rename = "subject.withheld")]
    SubjectWithheld,
    /// A withheld subject put back where it was (unlearn.md §6).
    #[serde(rename = "subject.restored")]
    SubjectRestored,
}

impl ClaimType {
    pub const ALL: [ClaimType; 19] = [
        ClaimType::GitCommit,
        ClaimType::GitPush,
        ClaimType::GitClean,
        ClaimType::FileWrite,
        ClaimType::TestPass,
        ClaimType::PrOpen,
        ClaimType::PrMerge,
        ClaimType::CiPass,
        ClaimType::PkgPublish,
        ClaimType::DeployLive,
        ClaimType::TaskDone,
        ClaimType::ActionWrite,
        ClaimType::ActionRead,
        ClaimType::ActionOther,
        ClaimType::FactValue,
        ClaimType::SourceWithdrawn,
        ClaimType::SourceControl,
        ClaimType::SubjectWithheld,
        ClaimType::SubjectRestored,
    ];

    /// The serde name.
    pub fn as_str(&self) -> &'static str {
        match self {
            ClaimType::GitCommit => "git.commit",
            ClaimType::GitPush => "git.push",
            ClaimType::GitClean => "git.clean",
            ClaimType::FileWrite => "file.write",
            ClaimType::TestPass => "test.pass",
            ClaimType::PrOpen => "pr.open",
            ClaimType::PrMerge => "pr.merge",
            ClaimType::CiPass => "ci.pass",
            ClaimType::PkgPublish => "pkg.publish",
            ClaimType::DeployLive => "deploy.live",
            ClaimType::TaskDone => "task.done",
            ClaimType::ActionWrite => "action.write",
            ClaimType::ActionRead => "action.read",
            ClaimType::ActionOther => "action.other",
            ClaimType::FactValue => "fact.value",
            ClaimType::SourceWithdrawn => "source.withdrawn",
            ClaimType::SourceControl => "source.control",
            ClaimType::SubjectWithheld => "subject.withheld",
            ClaimType::SubjectRestored => "subject.restored",
        }
    }
}

impl std::str::FromStr for ClaimType {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        ClaimType::ALL
            .into_iter()
            .find(|t| t.as_str() == s)
            .ok_or_else(|| format!("unknown claim type {s:?}"))
    }
}

/// Flat and all-optional so the JSON is `{"remote":"origin","ref":"refs/heads/main"}`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct ClaimObject {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote: Option<String>,
    #[serde(rename = "ref", default, skip_serializing_if = "Option::is_none")]
    pub git_ref: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pr: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub all: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// Structured (tier-0) claims: verb as given (≤ 64 chars).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verb: Option<String>,
    /// The claimed object, e.g. "refund" (≤ 128 chars).
    #[serde(rename = "object", default, skip_serializing_if = "Option::is_none")]
    pub noun: Option<String>,
    /// ≤ 128 chars.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub count: Option<u64>,
    /// ≤ 128 chars.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool: Option<String>,
    /// `fact.value` claims: the canonical claimed value, e.g. "12%" (≤ 128 chars).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Harness {
    ClaudeCode,
    Codex,
    #[serde(rename = "opencode")]
    OpenCode,
    Cli,
    ClaudeAgentSdk,
    Langchain,
    OpenaiAgents,
    Adk,
    Mcp,
    Sdk,
}

impl Harness {
    pub fn as_str(&self) -> &'static str {
        match self {
            Harness::ClaudeCode => "claude-code",
            Harness::Codex => "codex",
            Harness::OpenCode => "opencode",
            Harness::Cli => "cli",
            Harness::ClaudeAgentSdk => "claude-agent-sdk",
            Harness::Langchain => "langchain",
            Harness::OpenaiAgents => "openai-agents",
            Harness::Adk => "adk",
            Harness::Mcp => "mcp",
            Harness::Sdk => "sdk",
        }
    }
    pub fn display(&self) -> &'static str {
        match self {
            Harness::ClaudeCode => "claude code",
            Harness::ClaudeAgentSdk => "claude agent sdk",
            Harness::OpenaiAgents => "openai agents",
            other => other.as_str(),
        }
    }
}

impl std::str::FromStr for Harness {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        [
            Harness::ClaudeCode,
            Harness::Codex,
            Harness::OpenCode,
            Harness::Cli,
            Harness::ClaudeAgentSdk,
            Harness::Langchain,
            Harness::OpenaiAgents,
            Harness::Adk,
            Harness::Mcp,
            Harness::Sdk,
        ]
        .into_iter()
        .find(|h| h.as_str() == s)
        .ok_or_else(|| format!("unknown harness {s:?}"))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Source {
    pub harness: Harness,
    pub session: Option<String>,
    pub turn: Option<String>,
    pub agent_id: Option<String>,
    pub transcript_sha256: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum ClaimState {
    Unwitnessed,
    Pending,
    Verified,
    Contradicted,
    Unverifiable,
    Stale,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Claim {
    pub id: String,
    #[serde(rename = "type")]
    pub claim_type: ClaimType,
    pub text_sha256: String,
    pub excerpt: String,
    pub hedged: bool,
    pub object: ClaimObject,
    pub source: Source,
    pub extracted_by: String,
    pub state: ClaimState,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claim_json_matches_tsd_record() {
        let json = r#"{"id":"01JF3M8Q2T","type":"git.push","text_sha256":"ab","excerpt":"pushed to origin/main","hedged":false,"object":{"remote":"origin","ref":"refs/heads/main"},"source":{"harness":"claude-code","session":"s","turn":"t","agent_id":null,"transcript_sha256":"cd"},"extracted_by":"rules@0.1.0","state":"UNWITNESSED"}"#;
        let claim: Claim = serde_json::from_str(json).unwrap();
        assert_eq!(claim.claim_type, ClaimType::GitPush);
        assert_eq!(claim.object.git_ref.as_deref(), Some("refs/heads/main"));
        assert_eq!(claim.source.harness, Harness::ClaudeCode);
        assert_eq!(claim.state, ClaimState::Unwitnessed);
        // Byte-exact round trip: field order and names as in the TSD.
        assert_eq!(serde_json::to_string(&claim).unwrap(), json);
    }

    #[test]
    fn names_round_trip() {
        for t in ClaimType::ALL {
            assert_eq!(t.as_str().parse::<ClaimType>().unwrap(), t);
            assert_eq!(
                serde_json::to_string(&t).unwrap(),
                format!("\"{}\"", t.as_str())
            );
        }
        assert!("git.pull".parse::<ClaimType>().is_err());
        for h in [
            Harness::ClaudeCode,
            Harness::Codex,
            Harness::OpenCode,
            Harness::Cli,
            Harness::ClaudeAgentSdk,
            Harness::Langchain,
            Harness::OpenaiAgents,
            Harness::Adk,
            Harness::Mcp,
            Harness::Sdk,
        ] {
            assert_eq!(h.as_str().parse::<Harness>().unwrap(), h);
            assert_eq!(
                serde_json::to_string(&h).unwrap(),
                format!("\"{}\"", h.as_str())
            );
        }
        assert_eq!(Harness::ClaudeCode.display(), "claude code");
        assert_eq!(Harness::ClaudeAgentSdk.display(), "claude agent sdk");
        assert_eq!(Harness::OpenaiAgents.display(), "openai agents");
        assert_eq!(Harness::Langchain.display(), "langchain");
        assert_eq!(
            "action.write".parse::<ClaimType>(),
            Ok(ClaimType::ActionWrite)
        );
    }

    #[test]
    fn structured_object_round_trip() {
        let json =
            r#"{"verb":"refunded","object":"order","id":"A-17","count":2,"tool":"refund_order"}"#;
        let o: ClaimObject = serde_json::from_str(json).unwrap();
        assert_eq!(o.noun.as_deref(), Some("order"));
        assert_eq!(o.count, Some(2));
        assert_eq!(serde_json::to_string(&o).unwrap(), json);
        // A v0.1 object gains no new keys.
        assert_eq!(
            serde_json::to_string(&ClaimObject::default()).unwrap(),
            "{}"
        );
    }
}
