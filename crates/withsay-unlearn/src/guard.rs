//! The output guard (§8): salted window hashes, so it needs no clear text and works under `--no-recovery`.

use crate::fold::words;
use crate::model::{ActiveMarker, Sighting};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// Bytes of one text that are scanned; the rest is not read and the result says `truncated` (§8, op bound).
pub const MAX_TEXT: usize = 8 << 20;
/// Active markers that are matched, in (id, marker) order; a marker past it is not matched and is `truncated`.
/// `apply` refuses a withholding that would pass it.
pub const MAX_ACTIVE: usize = 1 << 10;
/// Window hashes one call may compute (words × distinct marker word counts, summed over the texts). When the next
/// piece of text would pass it, the scan stops there: every word count is covered on the text read, none is skipped.
pub const MAX_HASHES: u64 = 12_000_000;
/// A text is read in pieces of about this many bytes, cut at whitespace, each carrying the last `k - 1` words of the
/// one before (k the longest marker in words) so that a marker over a cut is still seen once.
const CHUNK: usize = 1 << 20;

/// What a declaration carries so that a later change of the salt file is told apart from the salt it was made with:
/// a salted hash of a constant.
pub fn salt_check(salt: &[u8; 32]) -> String {
    crate::hs(salt, "withsay salt check 1")
}

/// The ids with a marker past `MAX_ACTIVE`: `active` in the order the index gives it (id, marker).
pub fn beyond_bound(active: &[ActiveMarker]) -> Vec<String> {
    let ids: BTreeSet<&str> = active
        .iter()
        .skip(MAX_ACTIVE)
        .map(|m| m.id.as_str())
        .collect();
    ids.into_iter().map(String::from).collect()
}

/// The hits, and whether a text, the work or the active set was cut at a bound (`truncated`).
pub fn scan(texts: &[&str], active: &[ActiveMarker], salt: &[u8; 32]) -> (Vec<Sighting>, bool) {
    scan_in(texts, active, salt, (CHUNK, MAX_TEXT, MAX_HASHES))
}

/// `scan` with its piece size, text bound and work bound given (the tests make them small).
fn scan_in(
    texts: &[&str],
    active: &[ActiveMarker],
    salt: &[u8; 32],
    (chunk, max_text, max_hashes): (usize, usize, u64),
) -> (Vec<Sighting>, bool) {
    let mut truncated = active.len() > MAX_ACTIVE;
    type Owners<'a> = HashMap<[u8; 32], Vec<(&'a str, u32)>>;
    let mut by_k: BTreeMap<u32, Owners> = BTreeMap::new();
    for m in active.iter().take(MAX_ACTIVE).filter(|m| m.words > 0) {
        by_k.entry(m.words)
            .or_default()
            .entry(m.h)
            .or_default()
            .push((&m.id, m.marker));
    }
    let mut hits = Vec::new();
    let Some(&max_k) = by_k.keys().last() else {
        return (hits, truncated);
    };
    let base = Sha256::new().chain_update(salt).chain_update([0u8]);
    let mut budget = max_hashes;
    'texts: for (ti, full) in texts.iter().enumerate() {
        let mut end = full.len().min(max_text);
        if end < full.len() {
            truncated = true;
            while !full.is_char_boundary(end) {
                end -= 1;
            }
        }
        let text = &full[..end];
        let (mut from, mut carry) = (0usize, 0usize);
        while from < text.len() {
            // Cut at whitespace so no word is split (a text with none to its end is read as one piece), and take
            // more text until the piece holds more words than a marker can span, so the next piece moves on.
            let cut = |at: usize| {
                let mut at = at.min(text.len());
                while !text.is_char_boundary(at) {
                    at += 1;
                }
                at + text[at..]
                    .find(char::is_whitespace)
                    .unwrap_or(text.len() - at)
            };
            let mut to = cut(from + chunk);
            let mut ws = words(&text[from..to]);
            while to < text.len() && ws.len() <= max_k as usize {
                to = cut(to + chunk);
                ws = words(&text[from..to]);
            }
            let cost = |ws: &[crate::fold::Word]| -> u64 {
                by_k.keys()
                    .map(|&k| ws.len().saturating_sub(k as usize - 1) as u64)
                    .sum()
            };
            // Past the work bound: read what the rest of it pays for, every word count over it, and stop.
            let spent = cost(&ws) > budget;
            if spent {
                truncated = true;
                ws.truncate((budget / by_k.len() as u64) as usize + max_k as usize - 1);
            }
            budget = budget.saturating_sub(cost(&ws));
            for (&k, set) in &by_k {
                let k = k as usize;
                // A window ending among the carried words was seen in the piece before.
                for win in ws.windows(k).skip((carry + 1).saturating_sub(k)) {
                    let mut h = base.clone();
                    for (j, w) in win.iter().enumerate() {
                        if j > 0 {
                            h.update(b" ");
                        }
                        h.update(w.text.as_bytes());
                    }
                    let digest: [u8; 32] = h.finalize().into();
                    if let Some(ids) = set.get(&digest) {
                        let range = [(from + win[0].start) as u64, (from + win[k - 1].end) as u64];
                        for &(id, marker) in ids {
                            hits.push(Sighting {
                                text: ti as u32,
                                id: id.to_string(),
                                marker,
                                range,
                            });
                        }
                    }
                }
            }
            if spent {
                break 'texts;
            }
            if to >= text.len() {
                break;
            }
            carry = (max_k as usize - 1).min(ws.len());
            from = if carry > 0 {
                from + ws[ws.len() - carry].start
            } else {
                to
            };
        }
    }
    hits.sort_by(|a, b| {
        (a.text, a.range, &a.id, a.marker).cmp(&(b.text, b.range, &b.id, b.marker))
    });
    (hits, truncated)
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    const SALT: [u8; 32] = [3; 32];

    fn marker(id: &str, i: u32, text: &str) -> ActiveMarker {
        let ws = words(text);
        let mut h = Sha256::new();
        h.update(SALT);
        h.update([0u8]);
        for (j, w) in ws.iter().enumerate() {
            if j > 0 {
                h.update(b" ");
            }
            h.update(w.text.as_bytes());
        }
        ActiveMarker {
            id: id.into(),
            marker: i,
            words: ws.len() as u32,
            h: h.finalize().into(),
        }
    }

    #[test]
    fn a_marker_over_a_cut_is_seen_once() {
        let a = [marker("W-1", 0, "alpha beta gamma")];
        for chunk in 1..30 {
            let text = "word word word alpha beta gamma word word word alpha beta gamma";
            let (hits, _) = scan_in(&[text], &a, &SALT, (chunk, MAX_TEXT, MAX_HASHES));
            assert_eq!(hits.len(), 2, "chunk {chunk}");
        }
    }

    #[test]
    fn past_the_text_bound_the_rest_is_not_read_and_the_result_says_so() {
        let a = [marker("W-1", 0, "alpha beta gamma")];
        let text = "alpha beta gamma w w w w w w w w w w alpha beta gamma";
        let (hits, cut) = scan_in(&[text], &a, &SALT, (16, 30, MAX_HASHES));
        assert!(cut);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].range, [0, 16]);
        let (hits, cut) = scan_in(
            &["w w w w w w w w w w w w w w w w"],
            &a,
            &SALT,
            (16, 30, MAX_HASHES),
        );
        assert!(cut && hits.is_empty());
    }

    #[test]
    fn work_past_the_bound_cuts_the_text_not_a_word_count() {
        // Three word counts over about 60 words is far over 40 hashes: the scan reads a prefix with every count.
        let a = [
            marker("W-1", 0, "alpha beta gamma"),
            marker("W-2", 0, "one two three four five six"),
            marker("W-3", 0, "one two"),
        ];
        let text = format!(
            "one two three four five six alpha beta gamma {}",
            "w ".repeat(60)
        );
        let (hits, cut) = scan_in(&[&text], &a, &SALT, (1 << 20, MAX_TEXT, 40));
        assert!(cut);
        let ids: Vec<_> = hits.iter().map(|h| h.id.as_str()).collect();
        assert_eq!(ids, ["W-3", "W-2", "W-1"]);
    }

    proptest! {
        // Reading in small pieces finds exactly what one pass finds, at the same byte ranges.
        #[test]
        fn pieces_equal_one_pass(
            text in prop::collection::vec("[ab]{1,2}|[.,;!] |\\n|  ", 0..120),
            chunk in 1usize..40,
        ) {
            let text = text.join(" ");
            let a = [
                marker("W-1", 0, "a b ab"),
                marker("W-1", 1, "ab, b"),
                marker("W-2", 0, "a b a b a b a b a b"),
            ];
            prop_assert_eq!(scan_in(&[&text], &a, &SALT, (chunk, MAX_TEXT, MAX_HASHES)), scan_in(&[&text], &a, &SALT, (1 << 30, MAX_TEXT, MAX_HASHES)));
        }
    }
}
