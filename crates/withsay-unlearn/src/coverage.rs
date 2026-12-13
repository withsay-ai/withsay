//! Which other active holds still cover an original (unlearn design §21.2). Pure, over the guard's own scan and the
//! salted tag hashes: no original is kept or indexed anywhere for it.

use crate::guard;
use crate::model::ActiveMarker;
use std::collections::BTreeSet;

/// The ids among `markers` and `tags` (both already without the hold being restored) that match the original's text or
/// version, sorted. A scan cut at a bound cannot say "not covered", so every hold it was asked about covers.
pub fn covered_by(
    text: &str,
    version: Option<&str>,
    markers: &[ActiveMarker],
    tags: &[(String, String)],
    salt: &[u8; 32],
) -> Vec<String> {
    let (hits, truncated) = guard::scan(&[text], markers, salt);
    let mut ids: BTreeSet<&str> = hits.iter().map(|h| h.id.as_str()).collect();
    if truncated {
        ids.extend(markers.iter().map(|m| m.id.as_str()));
    }
    if let Some(v) = version {
        let h = crate::hs(salt, v);
        ids.extend(tags.iter().filter(|t| t.1 == h).map(|t| t.0.as_str()));
    }
    ids.into_iter().map(String::from).collect()
}

#[cfg(test)]
mod tests {
    use super::covered_by;
    use crate::model::ActiveMarker;

    const SALT: [u8; 32] = [7; 32];

    #[test]
    fn a_marker_or_a_tag_of_another_hold_covers() {
        // As the plan hashes a marker: folded, then `hs`.
        let folded = crate::folded_words("Zorvane acquisition price");
        let h = crate::hs(&SALT, &folded.join(" "));
        let h = std::array::from_fn(|i| u8::from_str_radix(&h[2 * i..2 * i + 2], 16).unwrap());
        let active = [ActiveMarker {
            id: "W-0002".into(),
            marker: 0,
            words: folded.len() as u32,
            h,
        }];
        let tags = [("W-0003".to_string(), crate::hs(&SALT, "v1"))];
        let text = "The Zorvane acquisition price is secret.";
        assert_eq!(covered_by(text, None, &active, &tags, &SALT), ["W-0002"]);
        assert_eq!(
            covered_by(text, Some("v1"), &active, &tags, &SALT),
            ["W-0002", "W-0003"]
        );
        assert!(covered_by("Nothing held.", Some("v2"), &active, &tags, &SALT).is_empty());
    }
}
