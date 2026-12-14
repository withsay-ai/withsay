//! Phase-0 checks on the frozen types: the fixed strings, the rule table and the wire text forms.

use withsay_core::{ClaimType, Verdict};
use withsay_unlearn::*;

#[test]
fn fixed_strings_are_the_design_text() {
    assert_eq!(KIND, "subject.withholding");
    assert_eq!(NOT_REACHED.len(), 12);
    assert_eq!(NOT_REACHED[0], "trained or fine-tuned model weights");
    assert_eq!(
        NOT_REACHED[11],
        "anything a person remembers or copied by hand"
    );
    assert!(HEADER.starts_with("Withsay changes no model."));
}

#[test]
fn only_a_byte_identical_restore_is_verified_and_a_sighting_is_contradicted() {
    use Rule::*;
    let all = [
        FoundInOutput,
        Declared,
        NotReached,
        Failed,
        Skipped,
        AppliedReported,
        Applied,
        Released,
        DeliveryReported,
        RestoredIdentical,
        RestoredReported,
        RestoredNewId,
        NotRestored,
        OutcomeUnknown,
        RestoreUnknown,
        AppliedReconciled,
        RestoredReconciled,
        ReconciledDeclared,
        RestoreDeclared,
        StillWithheld,
    ];
    for r in all {
        let want = match r {
            FoundInOutput => Verdict::Contradicted,
            RestoredIdentical => Verdict::Verified,
            _ => Verdict::Unverifiable,
        };
        assert_eq!(r.verdict(), want, "{r:?}");
        assert_eq!(serde_json::to_value(r).unwrap(), r.as_str());
        let restored = matches!(
            r,
            RestoredIdentical
                | RestoredReported
                | RestoredNewId
                | NotRestored
                | RestoreUnknown
                | RestoredReconciled
                | RestoreDeclared
                | StillWithheld
        );
        assert_eq!(
            r.claim_type(),
            if restored {
                ClaimType::SubjectRestored
            } else {
                ClaimType::SubjectWithheld
            }
        );
    }
}

#[test]
fn the_two_claim_types_round_trip() {
    assert_eq!(ClaimType::ALL.len(), 19);
    for (t, s) in [
        (ClaimType::SubjectWithheld, "subject.withheld"),
        (ClaimType::SubjectRestored, "subject.restored"),
    ] {
        assert_eq!(t.as_str(), s);
        assert_eq!(s.parse::<ClaimType>().unwrap(), t);
        assert_eq!(serde_json::to_value(t).unwrap(), s);
    }
}

#[test]
fn found_by_has_a_text_form() {
    for (f, s) in [
        (FoundBy::Marker(0), "marker:0"),
        (FoundBy::Tag, "tag"),
        (FoundBy::Declared, "declared"),
        (FoundBy::Near(812), "near:812"),
    ] {
        assert_eq!(serde_json::to_value(f).unwrap(), s);
        assert_eq!(serde_json::from_value::<FoundBy>(s.into()).unwrap(), f);
    }
    assert!(serde_json::from_value::<FoundBy>("marker:x".into()).is_err());
}

#[test]
fn channel_and_enum_wire_names() {
    let c = Channel {
        kind: ChannelKind::ToolResult,
        name: "mcp:search".into(),
    };
    assert_eq!(
        serde_json::to_value(&c).unwrap(),
        serde_json::json!({"kind": "tool_result", "name": "mcp:search"})
    );
    assert_eq!(c.label(), "tool_result:mcp:search");
    assert_eq!(
        serde_json::to_value(RecoveryMode::VaultEncrypted).unwrap(),
        "vault_encrypted"
    );
    assert_eq!(
        serde_json::to_value(State::PartlyApplied).unwrap(),
        "partly_applied"
    );
    assert_eq!(
        serde_json::to_value(ActionState::Skipped("changed".into())).unwrap(),
        serde_json::json!({"skipped": "changed"})
    );
    assert_eq!(
        serde_json::to_value(ActionState::Applied).unwrap(),
        "applied"
    );
}

#[test]
fn a_plan_round_trips_through_json() {
    let ch = Channel {
        kind: ChannelKind::File,
        name: "notes/acme.md".into(),
    };
    let plan = Plan {
        draft: "P-3f9a2c41".into(),
        plan_sha256: "00".repeat(32),
        recovery: RecoveryMode::None,
        subject_hs: "11".repeat(32),
        markers: vec![MarkerHash {
            h: "22".repeat(32),
            words: 5,
            chars: 31,
        }],
        occurrences: vec![Occurrence {
            n: 0,
            channel: ch.clone(),
            locator: "notes/acme.md".into(),
            range: Some([120, 151]),
            pre: "33".repeat(32),
            found_by: FoundBy::Marker(0),
        }],
        actions: vec![Action {
            n: 0,
            occurrence: 0,
            act: Act::Placeholder,
            actor: Actor::Daemon,
            placeholder: "[withheld W-0042 #0]".into(),
            state: ActionState::Planned,
            post: None,
        }],
        not_reached: vec![(ch, "transcripts are never edited".into())],
        sessions: vec![],
    };
    let back: Plan = serde_json::from_str(&serde_json::to_string(&plan).unwrap()).unwrap();
    assert_eq!(back, plan);
}

#[test]
fn subject_defaults_match_the_wire() {
    let s: Subject =
        serde_json::from_str(r#"{"id":"x","markers":["a marker of twelve+"]}"#).unwrap();
    assert_eq!(s.scope, "local");
    assert!(s.text.is_none() && s.tags.is_empty() && s.derived.is_empty());
}

/// §21.5 row 5: a manifest written by core `ddb6a9a` (its states and members) is still read.
#[test]
fn a_manifest_written_before_the_unknown_state_still_opens() {
    let m: withsay_unlearn::vault::Manifest =
        serde_json::from_str(include_str!("fixtures/manifest-ddb6a9a.json")).unwrap();
    assert_eq!(m.operation_id.as_deref(), Some("old-1"));
    assert_eq!(
        m.actions
            .iter()
            .map(|a| a.state.clone())
            .collect::<Vec<_>>(),
        [ActionState::Applied, ActionState::Intent]
    );
}
