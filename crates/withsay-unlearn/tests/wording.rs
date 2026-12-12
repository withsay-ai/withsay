//! T16 for this crate: no string constant holds a word the design rules out (§1, §16).

use std::fs;

const BANNED: &[&str] = &[
    "forgotten",
    "forgot",
    "forget",
    "forgets",
    "forgetting",
    "erased",
    "purged",
    "clean",
    "compliant",
    "compliance",
    "safe",
    "passed",
    "contained",
    "gone",
    "unlearned",
    "unlearn",
    "removed",
    "deleted",
];

/// The text of every string literal in `src`, comments and the test module left out.
fn literals(src: &str) -> Vec<String> {
    let src = src.split("#[cfg(test)]").next().unwrap_or(src);
    let c: Vec<char> = src.chars().collect();
    let (mut i, mut out) = (0, Vec::new());
    while i < c.len() {
        match c[i] {
            '/' if c.get(i + 1) == Some(&'/') => {
                while i < c.len() && c[i] != '\n' {
                    i += 1;
                }
            }
            '\'' => {
                // a char literal ('"', '\n') is skipped; a lifetime is not
                if c.get(i + 1) == Some(&'\\') {
                    i += 2;
                    while i < c.len() && c[i] != '\'' {
                        i += 1;
                    }
                } else if c.get(i + 2) == Some(&'\'') {
                    i += 2;
                }
                i += 1;
            }
            '"' => {
                let mut s = String::new();
                i += 1;
                while i < c.len() && c[i] != '"' {
                    if c[i] == '\\' {
                        i += 1;
                    }
                    s.push(c[i.min(c.len() - 1)]);
                    i += 1;
                }
                out.push(s);
                i += 1;
            }
            _ => i += 1,
        }
    }
    out
}

#[test]
fn no_string_in_the_crate_holds_a_banned_word() {
    let mut checked = 0;
    for entry in fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/src")).unwrap() {
        let path = entry.unwrap().path();
        if path.file_name().is_some_and(|n| n == "tests.rs") {
            continue;
        }
        for lit in literals(&fs::read_to_string(&path).unwrap()) {
            // Design §3.4's own text (frozen in model.rs) holds "passed" in one entry; reported to the coordinator.
            if withsay_unlearn::NOT_REACHED.contains(&lit.as_str()) {
                continue;
            }
            checked += 1;
            let lower = lit.to_lowercase();
            for w in lower.split(|c: char| !c.is_alphanumeric()) {
                assert!(!BANNED.contains(&w), "{path:?}: {lit:?} holds {w:?}");
            }
        }
    }
    assert!(checked > 50, "the scan read too little: {checked}");
}

#[test]
fn the_fixed_text_is_the_design_text() {
    use withsay_unlearn::*;
    assert_eq!(placeholder("W-0042", 3), "[withheld W-0042 #3]");
    assert!(NO_COPY.starts_with("no copy was kept; restoration is not possible."));
    let ch = Channel {
        kind: ChannelKind::File,
        name: "notes/a.md".into(),
    };
    let c = Counts {
        scope: "t-001".into(),
        planned: 3,
        channels: 2,
        unreached: 1,
        applied: 2,
        occurrences: 3,
        items: 4,
        readback: Readback::Match,
        reply: Some("block".into()),
        session: Some("s1".into()),
        ..Counts::default()
    };
    let r = |rule, why| reason(rule, &ch, &c, why);
    assert_eq!(
        r(Rule::Declared, None),
        "declared for t-001: 3 actions planned on 2 channels; 1 channel found and not reached"
    );
    assert_eq!(
        r(Rule::Applied, None),
        "placeholder written in notes/a.md: 2 of 3 occurrences; nothing here shows the subject is absent"
    );
    assert_eq!(
        r(Rule::AppliedReported, None),
        "the caller reported a placeholder in notes/a.md (4 items, readback match)"
    );
    assert_eq!(
        r(Rule::Skipped, None),
        "notes/a.md changed since the plan; left as it was"
    );
    assert_eq!(
        r(Rule::NotReached, Some("transcripts are never edited")),
        "notes/a.md holds the subject and is not edited: transcripts are never edited"
    );
    assert_eq!(
        r(Rule::FoundInOutput, None),
        "the answer in session s1 repeated withheld content; reply: block"
    );
    let rep = |o: &str| Counts {
        outcome: Some(o.into()),
        sighting_index: Some(41),
        ..c.clone()
    };
    for (o, w) in [
        ("acted_on", "acted on"),
        ("not_acted_on", "did not act on"),
        ("not_known", "does not know about"),
    ] {
        assert_eq!(
            reason(Rule::DeliveryReported, &ch, &rep(o), None),
            format!(
                "the host reported it {w} the reply block to the sighting at #41; not observed by Withsay.ai"
            )
        );
    }
    assert_eq!(
        r(Rule::RestoredIdentical, None),
        "restored byte-identical in notes/a.md"
    );
    assert_eq!(
        r(Rule::RestoredReported, None),
        "the caller reported notes/a.md restored"
    );
    assert_eq!(
        r(Rule::NotRestored, Some("changed since it was withheld")),
        "notes/a.md was not restored: changed since it was withheld"
    );
    let long = "x".repeat(500);
    assert_eq!(r(Rule::NotRestored, Some(&long)).chars().count(), 200);
}
