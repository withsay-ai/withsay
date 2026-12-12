//! `guard::scan` (§8): equivalent to "folded substring at word boundaries", with byte ranges in the text as sent.

use proptest::prelude::*;
use withsay_tier0::revoke::fold;
use withsay_unlearn::{ActiveMarker, folded_words, guard, hs};

const SALT: [u8; 32] = [3; 32];

fn active(id: &str, i: u32, marker: &str, salt: &[u8; 32]) -> ActiveMarker {
    let f = fold(marker);
    let h = hs(salt, &f);
    let mut raw = [0u8; 32];
    for (k, b) in raw.iter_mut().enumerate() {
        *b = u8::from_str_radix(&h[2 * k..2 * k + 2], 16).unwrap();
    }
    ActiveMarker {
        id: id.into(),
        marker: i,
        words: f.split(' ').count() as u32,
        h: raw,
    }
}

fn reference(text: &str, marker: &str) -> usize {
    let (t, m) = (folded_words(text), folded_words(marker));
    t.windows(m.len()).filter(|w| *w == m.as_slice()).count()
}

proptest! {
    #[test]
    fn the_fold_with_spans_equals_the_revoke_fold(s in "\\PC{0,80}") {
        prop_assert_eq!(folded_words(&s).join(" "), fold(&s));
    }

    #[test]
    fn hits_are_exactly_the_word_boundary_matches(
        text in prop::collection::vec("[abc]{1,2}|[.,;!] |ÀB|\\n", 0..40),
        marker in prop::collection::vec("[abc]{1,2}", 1..4),
    ) {
        let text = text.join(" ");
        let marker = marker.join(", ");
        let a = [active("W-1", 0, &marker, &SALT)];
        let (hits, cut) = guard::scan(&[&text], &a, &SALT);
        prop_assert!(!cut);
        prop_assert_eq!(hits.len(), reference(&text, &marker));
        for h in &hits {
            let span = &text[h.range[0] as usize..h.range[1] as usize];
            prop_assert_eq!(fold(span), fold(&marker));
        }
    }

    #[test]
    fn a_marker_added_at_word_boundaries_is_always_found(
        pre in "[a-z ]{0,30}", post in "[a-z ]{0,30}", sep in "[ ,.;\\n]{1,3}",
    ) {
        let marker = "alpha beta gamma delta";
        let text = format!("{pre}{sep}Alpha, BETA {sep} gamma delta{sep}{post}");
        let (hits, _) = guard::scan(&[&text], &[active("W-1", 2, marker, &SALT)], &SALT);
        prop_assert!(!hits.is_empty());
        prop_assert_eq!(hits[0].marker, 2);
    }
}

#[test]
fn a_different_salt_or_a_split_marker_finds_nothing() {
    let m = "the quarterly loyalty discount";
    let text = "see the quarterly loyalty discount today";
    let a = [active("W-1", 0, m, &SALT)];
    assert_eq!(guard::scan(&[text], &a, &SALT).0.len(), 1);
    assert!(guard::scan(&[text], &a, &[4; 32]).0.is_empty());
    assert!(
        guard::scan(&["the quarterly loyalty"], &a, &SALT)
            .0
            .is_empty()
    );
    assert!(
        guard::scan(&["the quarterly loyalty discounts"], &a, &SALT)
            .0
            .is_empty()
    );
    assert!(guard::scan(&[text], &[], &SALT).0.is_empty());
}

#[test]
fn several_texts_several_markers_and_byte_ranges() {
    let a = [
        active("W-1", 0, "alpha beta gamma", &SALT),
        active("W-2", 1, "beta gamma delta", &SALT),
    ];
    let t0 = "nothing here";
    let t1 = "é alpha beta gamma delta";
    let (hits, cut) = guard::scan(&[t0, t1], &a, &SALT);
    assert!(!cut);
    assert_eq!(hits.len(), 2);
    assert!(hits.iter().all(|h| h.text == 1));
    let at = |i: usize| &t1[hits[i].range[0] as usize..hits[i].range[1] as usize];
    assert_eq!(at(0), "alpha beta gamma");
    assert_eq!(at(1), "beta gamma delta");
}

#[test]
fn a_long_text_is_scanned_whole_up_to_the_bound_and_says_so_beyond_it() {
    let a = [active("W-1", 0, "alpha beta gamma", &SALT)];
    // Over a MiB, under the bound: a marker at either end is found, a marker over a piece boundary too.
    let filler = "word ".repeat(230_000);
    for text in [
        format!("alpha beta gamma {filler}"),
        format!("{filler}alpha beta gamma"),
        format!(
            "{}alpha beta gamma {}",
            "word ".repeat(209_714),
            "word ".repeat(1000)
        ),
    ] {
        let (hits, cut) = guard::scan(&[&text], &a, &SALT);
        assert!(!cut);
        assert_eq!(hits.len(), 1, "text of {} bytes", text.len());
        assert_eq!(
            &text[hits[0].range[0] as usize..hits[0].range[1] as usize],
            "alpha beta gamma"
        );
    }
}

#[test]
fn every_distinct_word_count_is_matched() {
    // 40 withholdings with markers of 2..=41 words: none is ignored (there was a cap of 16 word counts).
    let words = |k: usize, p: &str| {
        (0..k)
            .map(|i| format!("{p}{i}x"))
            .collect::<Vec<_>>()
            .join(" ")
    };
    let a: Vec<ActiveMarker> = (2..42)
        .map(|k| active(&format!("W-{k}"), 0, &words(k, "m"), &SALT))
        .collect();
    let text = (2..42)
        .map(|k| words(k, "m"))
        .collect::<Vec<_>>()
        .join(" | ");
    let (hits, cut) = guard::scan(&[&text], &a, &SALT);
    assert!(!cut);
    let ids: std::collections::BTreeSet<_> = hits.iter().map(|h| h.id.as_str()).collect();
    assert_eq!(ids.len(), 40);
}

#[test]
fn ids_past_the_active_bound_are_named() {
    let many: Vec<ActiveMarker> = (0..1030)
        .map(|i| {
            active(
                if i < 1024 { "W-1" } else { "W-2" },
                i,
                &format!("marker number {i} here"),
                &SALT,
            )
        })
        .collect();
    assert_eq!(guard::beyond_bound(&many), ["W-2"]);
    assert!(guard::beyond_bound(&many[..1024]).is_empty());
}

#[test]
fn more_active_markers_than_the_bound_is_reported() {
    let many: Vec<ActiveMarker> = (0..1025)
        .map(|i| active("W-1", i, &format!("marker number {i} here"), &SALT))
        .collect();
    let (_, cut) = guard::scan(&["x"], &many, &SALT);
    assert!(cut);
    let (_, cut) = guard::scan(&["x"], &many[..1024], &SALT);
    assert!(!cut);
}
