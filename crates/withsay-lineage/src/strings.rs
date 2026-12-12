//! Every user-facing string constant of this crate (design §10 T12 lists them from here).
//! `{}` marks a slot filled by `fill`.

// §4.7 statements.
pub const ST_STRUCK: &str = "struck at {} signed locations; erratum active";
pub const ST_ERRATUM_ACTIVE: &str = "erratum active; no strike recorded";
pub const ST_TAKEN_BACK: &str = "correction taken back at #{}; the receipt gives the reason";
pub const ST_UNDONE: &str = "strike undone; whether each file was restored is not recorded";
pub const ST_CONTRADICTED: &str = "contradicted; no erratum recorded";
pub const ST_NO_CONTRADICTION: &str = "no CONTRADICTED verdict is recorded for this claim";
pub const ST_FOUND: &str = "found on a tested route at the newest check";
pub const ST_NOT_OBSERVED: &str =
    "not observed on the tested routes; this does not show the source is gone";
pub const ST_INCOMPLETE: &str = "at least one route was not tested or could not be checked";
pub const ST_NO_CHECK: &str = "no revocation check is recorded for this source version";
pub const ST_LISTED: &str = "{} claims have a receipt or index row naming this path";
pub const ST_OVERVIEW: &str = "{} subject{}: {} claim{}, {} source{}";

// Statements of a withholding (unlearn design section 12). The first status that applies.
pub const ST_WH_FOUND_AGAIN: &str =
    "found again after the newest action: {} sighting{} and {} leaking check{} are newer than it";
pub const ST_WH_UNVERIFIABLE: &str = "unverifiable: the ledger holds no receipt for {}";
pub const ST_WH_WITHHELD_PARTLY: &str =
    "withheld on {} of {} channels found (signed{}); the rest were not reached or not acted on";
pub const ST_WH_WITHHELD: &str =
    "withheld on {} channel{} (signed{}); nothing here shows the subject is absent elsewhere";
pub const ST_WH_RESTORED_PARTLY: &str = "restored on {} of {} channels; the rest are not restored";
pub const ST_WH_RESTORED: &str = "restored on {} channel{}; {} read back byte-identical";
pub const ST_WH_RELEASED: &str =
    "released: the guard and the notice stopped; the channels were left as they were";
pub const ST_WH_DECLARED: &str = "declared; no placeholder is recorded on any channel";
pub const ST_OVERVIEW_WH: &str = ", {} withholding{}";

// Story of a withholding.
pub const SY_WH_DECLARED: &str = "A caller declared a withholding of {} for {}. Withsay records the declaration; it does not check who made it.";
pub const SY_WH_DECLARED_NONE: &str =
    "No declaration of this withholding is recorded in this ledger.";
pub const SY_WH_DOC: &str = "The subject is a document; its hash is {}.";
pub const SY_WH_CHANNEL: &str = "On {}: {}. (Receipt #{}.)";
pub const SY_WH_SIGHT: &str = "At #{} the guard matched it in {}; the reply was {}. Whether the harness honoured the reply is not recorded.";
pub const SY_WH_SIGHT_STATED: &str = "At #{} the guard matched it in {}; the reply was {}.";
pub const SY_WH_HOST: &str = "At #{} the host reported it {} the reply {} to the sighting at #{}. Declared by the host; not observed by Withsay.ai.";
pub const SY_WH_RELEASED: &str =
    "At #{} the guard and the notice were stopped; the channels were left as they were.";
pub const SY_WH_NEVER: &str = "Places this withholding never reaches: {}.";
pub const SY_WH_NEVER_HIDDEN: &str = "Places this withholding never reaches are not shown.";

// Labels and fields of a withholding.
pub const L_WH: &str = "withholding {}";
pub const L_WH_CHANNEL: &str = "{} {}";
pub const L_WH_SIGHT: &str = "found again in {} at #{}";
pub const L_WH_ACT: &str = "{} at #{}";
pub const L_WH_REPORTED: &str = "reported by the caller";
pub const L_WH_HOST: &str = "host reported: {}, at #{}";
pub const WH_DECLARED_BY_HOST: &str = "declared by the host; not observed by Withsay.ai";
pub const L_WH_NOT_REACHED: &str = "found, not reached";
pub const NEVER_REACHED_FIELD: &str = "never reached";

// Gap variants and labels.
pub const NO_OCC_SIGNED_ONLY: &str = "The local index was not read.";
pub const NEVER_OBSERVED_FIELD: &str = "never observed";

// §9.4 story templates.
pub const SY_CLAIM: &str = "In a {} session, the agent wrote: '{}'.";
pub const SY_CLAIM_HIDDEN: &str =
    "In a {} session, the agent made a {} claim; its text is not shown.";
pub const SY_VERDICT: &str = "Withsay checked it with {} and recorded {}: {}. (Receipt #{}.)";
pub const SY_VERDICT_HIDDEN: &str = "Withsay recorded {} for it. (Receipt #{}.)";
pub const SY_ERRATUM: &str = "Because it was contradicted, erratum {} was recorded and is {}.";
pub const SY_BLOCK: &str =
    "Whether the answer was sent back to the agent is not recorded in the ledger.";
pub const SY_OCC: &str =
    "A trace found the same text in {} place{} ({}). This list is unsigned and was not re-read.";
pub const SY_STRIKE: &str =
    "It was struck at {} locations; each keeps the original text readable and cites the receipt.";
pub const SY_UNDO: &str = "The strike was undone; whether each file was restored is not recorded.";
pub const SY_SEEN: &str = "The same text hash was witnessed again in {} later session{}: {}.";
pub const SY_TAKEN_BACK: &str = "The correction was taken back at #{}. The receipt's reason: '{}'.";
pub const SY_TAKEN_BACK_HIDDEN: &str = "The correction was taken back at #{}.";
pub const SY_SOURCE: &str =
    "Source version {}@{} was supplied to {} grounding check{} in {} session{}.";
pub const SY_SOURCE_NONE: &str = "No grounding check in this ledger names this source version.";
pub const SY_DECLARED: &str = "A caller declared it withdrawn for {}, effective {}. Withsay records the declaration; it does not check who made it.";
pub const SY_CHECK: &str = "On route {} at #{}: {}.";
pub const SY_EARLIER: &str = "Earlier, at #{}: {}.";
pub const SY_CHECK_HIDDEN: &str = "On route {} at #{}: {}.";
pub const SY_CONTROL: &str = "The control source was {} on that route.";
pub const SY_UNTESTED: &str =
    "Routes declared not tested: {}. Route classes this check never sees: {}.";
pub const SY_UNTESTED_HIDDEN: &str =
    "Routes declared not tested: {}. Route classes this check never sees are not shown.";
pub const SY_NEVER: &str = "Route classes this check never sees: {}.";
pub const SY_NEVER_HIDDEN: &str = "Route classes this check never sees are not shown.";
pub const SY_FILE: &str = "{} claims have a receipt or index row naming this path.";
pub const SY_CLOSE: &str = "{}. Withsay changes no model and deletes nothing. An empty space here is not evidence of absence.";

// Labels and field values.
pub const L_AT: &str = "{} at #{}";
pub const L_LATER: &str = "{} at #{} in a later session";
pub const L_STRUCK: &str = "struck at {} locations (signed)";
pub const L_UNDO: &str = "strike undone; whether each file was restored is not recorded";
pub const L_TAKEN_BACK: &str = "correction taken back at #{}";
pub const L_ACTIVE: &str = "active";
pub const L_TAKEN_BACK_WORD: &str = "correction taken back";
pub const L_UNDONE_WORD: &str = "strike undone";
pub const L_FOUND_IN_SOURCE: &str = "found in the supplied source";
pub const L_NOT_TESTED: &str = "declared by the caller as not tested";
pub const L_UNSIGNED_CLOCK: &str = "placed by an unsigned clock";
pub const L_BOUNDARY: &str = "{} earlier receipts of this subject are outside the window";
pub const L_DECLARED: &str = "declared withdrawn for {}, effective {}";
pub const L_AGG: &str = "+{} {} not shown";
pub const L_CHECK_FOUND: &str = "found";
pub const L_CHECK_NOT_OBSERVED: &str = "not observed";

pub const ALL: &[&str] = &[
    ST_STRUCK,
    ST_ERRATUM_ACTIVE,
    ST_TAKEN_BACK,
    ST_UNDONE,
    ST_CONTRADICTED,
    ST_NO_CONTRADICTION,
    ST_FOUND,
    ST_NOT_OBSERVED,
    ST_INCOMPLETE,
    ST_NO_CHECK,
    ST_LISTED,
    ST_OVERVIEW,
    NO_OCC_SIGNED_ONLY,
    NEVER_OBSERVED_FIELD,
    SY_CLAIM,
    SY_CLAIM_HIDDEN,
    SY_VERDICT,
    SY_VERDICT_HIDDEN,
    SY_ERRATUM,
    SY_BLOCK,
    SY_OCC,
    SY_STRIKE,
    SY_UNDO,
    SY_SEEN,
    SY_TAKEN_BACK,
    SY_TAKEN_BACK_HIDDEN,
    SY_SOURCE,
    SY_SOURCE_NONE,
    SY_DECLARED,
    SY_CHECK,
    SY_EARLIER,
    SY_CHECK_HIDDEN,
    SY_UNTESTED_HIDDEN,
    SY_NEVER,
    SY_NEVER_HIDDEN,
    SY_CONTROL,
    SY_UNTESTED,
    SY_FILE,
    SY_CLOSE,
    L_AT,
    L_LATER,
    L_STRUCK,
    L_UNDO,
    L_TAKEN_BACK,
    L_ACTIVE,
    L_TAKEN_BACK_WORD,
    L_UNDONE_WORD,
    L_FOUND_IN_SOURCE,
    L_NOT_TESTED,
    L_UNSIGNED_CLOCK,
    L_BOUNDARY,
    L_DECLARED,
    L_AGG,
    L_CHECK_FOUND,
    L_CHECK_NOT_OBSERVED,
    ST_WH_FOUND_AGAIN,
    ST_WH_UNVERIFIABLE,
    ST_WH_WITHHELD_PARTLY,
    ST_WH_WITHHELD,
    ST_WH_RESTORED_PARTLY,
    ST_WH_RESTORED,
    ST_WH_RELEASED,
    ST_WH_DECLARED,
    ST_OVERVIEW_WH,
    SY_WH_DECLARED,
    SY_WH_DECLARED_NONE,
    SY_WH_DOC,
    SY_WH_CHANNEL,
    SY_WH_SIGHT,
    SY_WH_RELEASED,
    SY_WH_NEVER,
    SY_WH_NEVER_HIDDEN,
    L_WH,
    L_WH_CHANNEL,
    L_WH_SIGHT,
    L_WH_ACT,
    L_WH_REPORTED,
    L_WH_NOT_REACHED,
    NEVER_REACHED_FIELD,
];

/// Fills each `{}` of `t`, left to right.
pub fn fill(t: &str, args: &[&str]) -> String {
    let mut out = String::with_capacity(t.len() + 16);
    let mut it = args.iter();
    let mut rest = t;
    while let Some(p) = rest.find("{}") {
        out.push_str(&rest[..p]);
        out.push_str(it.next().copied().unwrap_or(""));
        rest = &rest[p + 2..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fill_slots() {
        assert_eq!(
            fill(ST_OVERVIEW, &["3", "s", "2", "s", "1", ""]),
            "3 subjects: 2 claims, 1 source"
        );
        assert_eq!(fill("a{}b", &[]), "ab");
    }
}
