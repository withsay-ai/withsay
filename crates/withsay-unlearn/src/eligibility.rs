//! Which actions still hold a placeholder, which a restore may take up, and the state of a hold (§1, §3.3). Pure.

use crate::model::*;

/// Still holds a placeholder (or awaits a caller's report of one, or a reconciliation).
pub fn held(s: &ActionState) -> bool {
    matches!(
        s,
        ActionState::Applied
            | ActionState::Intent
            | ActionState::NotRestored(_)
            | ActionState::Unknown { .. }
    )
}

pub fn restored(s: &ActionState) -> bool {
    matches!(s, ActionState::Restored | ActionState::RestoredNewId)
}

/// An action a restore may take up: its placeholder went in, and no restore has finished it.
pub fn restorable(s: &ActionState) -> bool {
    matches!(s, ActionState::Applied | ActionState::NotRestored(_))
}

/// §1 and §3.3: computed from the actions, never stored. A released guard answers `released` only while nothing
/// was put back (§21.2).
pub fn compute_state(actions: &[Action], released: bool) -> State {
    if actions.is_empty() {
        return if released {
            State::Released
        } else {
            State::NoActions
        };
    }
    // A restore whose outcome is unknown is a restore under way.
    let under_way = |s: &ActionState| {
        restored(s)
            || matches!(
                s,
                ActionState::Unknown {
                    phase: Phase::Restore,
                    ..
                }
            )
    };
    if actions.iter().any(|a| under_way(&a.state)) {
        return if actions.iter().any(|a| held(&a.state)) {
            State::PartlyRestored
        } else {
            State::Restored
        };
    }
    if released {
        State::Released
    } else if actions
        .iter()
        .all(|a| matches!(a.state, ActionState::Applied))
    {
        State::Applied
    } else {
        State::PartlyApplied
    }
}

pub fn remaining(actions: &[Action]) -> u32 {
    actions.iter().filter(|a| held(&a.state)).count() as u32
}
