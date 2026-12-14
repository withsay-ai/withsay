//! What a later read-back says about a write whose outcome is unknown (unlearn design §21.1, the table). Pure: the
//! caller compares the text and says which of three it is.

use crate::model::Phase;

/// What the item reads as now. `Placeholder` is this action's own; `Original` is the text the plan saw.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Text {
    Placeholder,
    Original,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Applied,
    Restored,
    /// The write did not happen: the action is pending again and is sent under the same operation id.
    Resend,
    /// Another writer's text: the apply is skipped, the restore is not made. The vault copy is kept.
    Conflict,
    /// Nothing can be concluded.
    Unknown,
}

pub fn classify(
    phase: Phase,
    delete: bool,
    available: bool,
    present: bool,
    text: Option<Text>,
) -> Outcome {
    if !available {
        return Outcome::Unknown;
    }
    if !present {
        return match (delete, phase) {
            (true, Phase::Apply) => Outcome::Applied,
            (true, Phase::Restore) => Outcome::Resend,
            (false, _) => Outcome::Unknown,
        };
    }
    match (phase, text) {
        (_, None) => Outcome::Unknown,
        (Phase::Apply, Some(Text::Placeholder)) => Outcome::Applied,
        (Phase::Apply, Some(Text::Original)) => Outcome::Resend,
        (Phase::Restore, Some(Text::Original)) => Outcome::Restored,
        (Phase::Restore, Some(Text::Placeholder)) => Outcome::Resend,
        (_, Some(Text::Other)) => Outcome::Conflict,
    }
}

#[cfg(test)]
mod tests {
    use super::{Outcome as O, Text as T, classify};
    use crate::model::Phase::{Apply as A, Restore as R};

    #[test]
    fn every_row_of_the_table() {
        for (phase, delete, available, present, text, want) in [
            (A, false, true, true, Some(T::Placeholder), O::Applied),
            (A, false, true, true, Some(T::Original), O::Resend),
            (A, false, true, true, Some(T::Other), O::Conflict),
            (A, false, true, false, None, O::Unknown),
            (A, true, false, false, None, O::Unknown),
            (A, true, true, false, None, O::Applied),
            (R, false, true, true, Some(T::Original), O::Restored),
            (R, false, true, true, Some(T::Placeholder), O::Resend),
            (R, false, true, true, Some(T::Other), O::Conflict),
            (R, true, true, false, None, O::Resend),
            (R, false, true, false, None, O::Unknown),
            (R, false, false, true, Some(T::Original), O::Unknown),
            (A, false, true, true, None, O::Unknown),
        ] {
            assert_eq!(
                classify(phase, delete, available, present, text),
                want,
                "{phase:?} {delete} {available} {present} {text:?}"
            );
        }
    }
}
