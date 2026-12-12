use crate::ClaimState;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClaimEvent {
    /// A covering probe starts.
    ProbeStarted,
    /// No probe covers the claim.
    NoProbe,
    /// decide() == Verified.
    Agrees,
    /// decide() == Contradicted.
    Conflicts,
    /// ProbeError, timeout, or decide() == Unverifiable.
    ProbeFailed,
    /// Re-probe saw a different `observed`.
    StateChanged,
}

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[error("invalid transition {from:?} on {event:?}")]
pub struct InvalidTransition {
    pub from: ClaimState,
    pub event: ClaimEvent,
}

pub fn transition(from: ClaimState, event: ClaimEvent) -> Result<ClaimState, InvalidTransition> {
    use ClaimEvent as E;
    use ClaimState as S;
    match (from, event) {
        (S::Unwitnessed, E::ProbeStarted) => Ok(S::Pending),
        (S::Unwitnessed, E::NoProbe) => Ok(S::Unverifiable),
        (S::Pending | S::Stale, E::Agrees) => Ok(S::Verified),
        (S::Pending | S::Stale, E::Conflicts) => Ok(S::Contradicted),
        (S::Pending, E::ProbeFailed) => Ok(S::Unverifiable),
        (S::Verified | S::Contradicted, E::StateChanged) => Ok(S::Stale),
        (S::Stale, E::ProbeFailed) => Ok(S::Stale),
        _ => Err(InvalidTransition { from, event }),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum StrikeState {
    Proposed,
    Applied,
    Declined,
    Withdrawn,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum StrikeEvent {
    Approve,
    Decline,
    Undo,
    ReprobeVerified,
}

/// None → Proposed is creation, not a transition. Proposed+Approve → Applied;
/// Proposed+Decline → Declined; Applied+Undo|ReprobeVerified → Withdrawn; else None.
pub fn strike_transition(from: StrikeState, event: StrikeEvent) -> Option<StrikeState> {
    use StrikeEvent as E;
    use StrikeState as S;
    match (from, event) {
        (S::Proposed, E::Approve) => Some(S::Applied),
        (S::Proposed, E::Decline) => Some(S::Declined),
        (S::Applied, E::Undo | E::ReprobeVerified) => Some(S::Withdrawn),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ClaimEvent as E;
    use ClaimState as S;

    #[test]
    fn claim_transitions_exhaustive() {
        let states = [
            S::Unwitnessed,
            S::Pending,
            S::Verified,
            S::Contradicted,
            S::Unverifiable,
            S::Stale,
        ];
        let events = [
            E::ProbeStarted,
            E::NoProbe,
            E::Agrees,
            E::Conflicts,
            E::ProbeFailed,
            E::StateChanged,
        ];
        let allowed = [
            (S::Unwitnessed, E::ProbeStarted, S::Pending),
            (S::Unwitnessed, E::NoProbe, S::Unverifiable),
            (S::Pending, E::Agrees, S::Verified),
            (S::Pending, E::Conflicts, S::Contradicted),
            (S::Pending, E::ProbeFailed, S::Unverifiable),
            (S::Verified, E::StateChanged, S::Stale),
            (S::Contradicted, E::StateChanged, S::Stale),
            (S::Stale, E::Agrees, S::Verified),
            (S::Stale, E::Conflicts, S::Contradicted),
            (S::Stale, E::ProbeFailed, S::Stale),
        ];
        for from in states {
            for event in events {
                let want = allowed
                    .iter()
                    .find(|(f, e, _)| *f == from && *e == event)
                    .map(|(_, _, to)| *to)
                    .ok_or(InvalidTransition { from, event });
                assert_eq!(transition(from, event), want, "{from:?} {event:?}");
            }
        }
        assert_eq!(
            transition(S::Verified, E::Agrees).unwrap_err().to_string(),
            "invalid transition Verified on Agrees"
        );
    }

    #[test]
    fn strike_transitions_exhaustive() {
        use StrikeEvent::*;
        use StrikeState::*;
        let mut ok = 0;
        for from in [Proposed, Applied, Declined, Withdrawn] {
            for event in [Approve, Decline, Undo, ReprobeVerified] {
                let got = strike_transition(from, event);
                let want = match (from, event) {
                    (Proposed, Approve) => Some(Applied),
                    (Proposed, Decline) => Some(Declined),
                    (Applied, Undo) | (Applied, ReprobeVerified) => Some(Withdrawn),
                    _ => None,
                };
                assert_eq!(got, want);
                ok += got.is_some() as u32;
            }
        }
        assert_eq!(ok, 4);
    }
}
