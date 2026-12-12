use crate::{Claim, Observation, VERSION, Verdict};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProbeRecord {
    pub kind: String,
    pub version: String,
    pub inputs: serde_json::Value,
    pub observed: serde_json::Value,
    pub started: String,
    pub duration_ms: u64,
}

impl From<&Observation> for ProbeRecord {
    fn from(o: &Observation) -> ProbeRecord {
        ProbeRecord {
            kind: o.kind.clone(),
            version: format!("withsay {VERSION}"),
            inputs: o.inputs.clone(),
            observed: serde_json::to_value(&o.observed).unwrap_or_default(),
            started: o.started.clone(),
            duration_ms: o.duration_ms,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ErratumStatus {
    Active,
    Withdrawn,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ErratumAction {
    Create,
    Strike,
    Undo,
    Withdraw,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Location {
    pub path: String,
    pub byte_range: Option<[u64; 2]>,
    pub pre_sha256: Option<String>,
    pub post_sha256: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Erratum {
    /// "E-0042"; pass "" on Create, the ledger assigns it.
    pub erratum_id: String,
    pub claim_id: String,
    /// "sha256:<hex>" of the CONTRADICTED verdict receipt.
    pub receipt: String,
    pub status: ErratumStatus,
    pub locations: Vec<Location>,
    pub text: String,
}

/// "Struck {date}: '{excerpt}'. {Reason with first letter upper-cased} (receipt {receipt})."
pub fn erratum_text(date: &str, excerpt: &str, reason: &str, receipt: &str) -> String {
    let mut chars = reason.chars();
    let reason: String = chars
        .next()
        .map(|c| c.to_uppercase().chain(chars).collect())
        .unwrap_or_default();
    format!("Struck {date}: '{excerpt}'. {reason} (receipt {receipt}).")
}

/// What a caller hands to the ledger. The ledger adds key_id, prev_receipt and ledger{origin,index}.
// Shape fixed by the contract; not boxed.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq)]
pub enum ReceiptBody {
    Verdict {
        claim: Claim,
        probe: Option<ProbeRecord>,
        verdict: Verdict,
        reason: String,
    },
    Erratum {
        claim_id: String,
        text_sha256: String,
        action: ErratumAction,
        erratum: Erratum,
        reason: String,
    },
    KeyRotation {
        new_key: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PredicateKind {
    Verdict,
    Erratum,
    KeyRotation,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LedgerRef {
    pub origin: String,
    pub index: u64,
}

/// The signed predicate.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Predicate {
    pub kind: PredicateKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claim: Option<Claim>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub probe: Option<ProbeRecord>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verdict: Option<Verdict>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub erratum: Option<Erratum>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<ErratumAction>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub new_key: Option<String>,
    pub key_id: String,
    /// null for index 0.
    pub prev_receipt: Option<String>,
    pub ledger: LedgerRef,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Subject {
    pub name: String,
    pub digest: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Statement {
    /// "https://in-toto.io/Statement/v1"
    #[serde(rename = "_type")]
    pub type_: String,
    pub subject: Vec<Subject>,
    /// PREDICATE_TYPE
    #[serde(rename = "predicateType")]
    pub predicate_type: String,
    pub predicate: Predicate,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ArtifactKind {
    Memory,
    Instructions,
    Transcript,
    Commit,
    Pr,
    Code,
}

impl ArtifactKind {
    pub fn editable(&self) -> bool {
        matches!(self, ArtifactKind::Memory | ArtifactKind::Instructions)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Stage {
    Exact,
    Minhash,
    Embedding,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Occurrence {
    /// None until stored.
    pub id: Option<i64>,
    pub claim_id: String,
    pub artifact_kind: ArtifactKind,
    /// Path, commit SHA or PR URL.
    pub locator: String,
    pub byte_start: Option<u64>,
    pub byte_end: Option<u64>,
    pub similarity: f64,
    pub stage: Stage,
    pub first_seen: String,
    pub derived_from: Option<i64>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn erratum_text_format() {
        assert_eq!(
            erratum_text(
                "2026-12-10",
                "pushed to origin/main",
                "the remote did not contain a71b3f2",
                "sha256:ab"
            ),
            "Struck 2026-12-10: 'pushed to origin/main'. The remote did not contain a71b3f2 (receipt sha256:ab)."
        );
    }

    #[test]
    fn predicate_skips_absent_fields_but_keeps_prev_null() {
        let p = Predicate {
            kind: PredicateKind::KeyRotation,
            claim: None,
            probe: None,
            verdict: None,
            reason: None,
            erratum: None,
            action: None,
            new_key: Some("k".into()),
            key_id: "id".into(),
            prev_receipt: None,
            ledger: LedgerRef {
                origin: "o".into(),
                index: 0,
            },
        };
        let json = serde_json::to_string(&p).unwrap();
        assert_eq!(
            json,
            r#"{"kind":"key_rotation","new_key":"k","key_id":"id","prev_receipt":null,"ledger":{"origin":"o","index":0}}"#
        );
        assert_eq!(serde_json::from_str::<Predicate>(&json).unwrap(), p);
        assert!(ArtifactKind::Memory.editable() && !ArtifactKind::Code.editable());
    }
}
