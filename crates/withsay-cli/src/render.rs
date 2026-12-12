//! Text formats of contract §10.4. Pure functions over plain data.

use withsay_core::Verdict;

/// One receipt block: one sentence and the claims it produced.
pub struct Block {
    /// Ledger index of the block's first receipt; None when unrecorded.
    pub first: Option<u64>,
    /// Ledger index of the block's last receipt.
    pub last: Option<u64>,
    /// RFC 3339 time of the block.
    pub time: String,
    pub sentence: String,
    pub claimed_by: String,
    pub lines: Vec<Line>,
    /// (places, claim id) for the `repeated in` line [v0.3].
    pub repeated: Option<(usize, String)>,
}

pub struct Line {
    pub label: String,
    pub detail: String,
    pub verdict: Verdict,
}

pub fn display_id(index: u64) -> String {
    format!("r_{index:04}")
}

pub fn verdict_word(v: Verdict) -> &'static str {
    match v {
        Verdict::Verified => "VERIFIED",
        Verdict::Contradicted => "CONTRADICTED",
        Verdict::Unverifiable => "UNVERIFIABLE",
        Verdict::Stale => "STALE",
    }
}

fn paint(v: Verdict, color: bool) -> String {
    let word = verdict_word(v);
    if !color {
        return word.to_string();
    }
    let code = match v {
        Verdict::Verified => "32",
        Verdict::Contradicted => "31",
        Verdict::Unverifiable => "33",
        Verdict::Stale => "2",
    };
    format!("\x1b[{code}m{word}\x1b[0m")
}

/// "2026-12-10T09:14:02Z" → "2026-12-10 09:14Z".
fn short_time(rfc3339: &str) -> String {
    match (rfc3339.get(..10), rfc3339.get(11..16)) {
        (Some(d), Some(t)) => format!("{d} {t}Z"),
        _ => rfc3339.to_string(),
    }
}

/// Cut to at most `width` characters, ending in `…` when cut.
fn fit(s: &str, width: usize) -> String {
    if s.chars().count() <= width {
        return s.to_string();
    }
    let mut out: String = s.chars().take(width - 1).collect();
    out.push('…');
    out
}

/// Label, one space, dots through column 23, one space; detail starts at column 25.
fn leader(label: &str) -> String {
    let dots = 23usize.saturating_sub(label.chars().count() + 1).max(1);
    format!("{label} {} ", ".".repeat(dots))
}

/// One claim row of a receipt block (no newline).
pub fn claim_line(l: &Line, color: bool) -> String {
    // 27 characters of detail plus one space keep the verdict word at column 53.
    let detail = fit(&l.detail, 27);
    let pad = 28 - detail.chars().count();
    format!(
        "{}{detail}{}{}",
        leader(&l.label),
        " ".repeat(pad),
        paint(l.verdict, color)
    )
}

/// `watch`: one receipt on one line, `r_0003 2026-12-10 09:14Z  <claim row>  <excerpt>`.
pub fn watch_line(index: u64, time: &str, l: &Line, excerpt: &str, color: bool) -> String {
    format!(
        "{} {}  {}  {}",
        display_id(index),
        short_time(time),
        claim_line(l, color),
        fit(excerpt, 60)
    )
}

pub fn receipt_block(b: &Block, color: bool) -> String {
    let id = b.first.map(display_id).unwrap_or_else(|| "r_----".into());
    let head = format!("RECEIPT {id}");
    let time = short_time(&b.time);
    let pad = 66usize
        .saturating_sub(head.chars().count() + time.chars().count())
        .max(1);
    let mut out = format!("{head}{}{time}\n", " ".repeat(pad));
    // A revocation leak is a finding, not a sentence that was struck (§19).
    let struck = b
        .lines
        .iter()
        .any(|l| l.verdict == Verdict::Contradicted && l.label != withsay_tier0::revoke::KIND);
    if struck {
        out += &format!("~~{}~~\n", b.sentence);
    } else {
        out += &format!("{}\n", b.sentence);
    }
    out += &format!("{}{}\n", leader("claimed by"), b.claimed_by);
    for l in &b.lines {
        out += &claim_line(l, color);
        out.push('\n');
    }
    if let Some((n, id)) = &b.repeated {
        let short: String = id.chars().take(10).collect();
        out += &format!(
            "{}{n} places  (withsay trace {short})\n",
            leader("repeated in")
        );
    }
    match b.last {
        Some(leaf) => out += &format!("ed25519 · leaf {leaf}\n"),
        None => out += "unsigned · not recorded\n",
    }
    out
}

/// One contradicted claim in a Stop block reason.
pub struct Blocked {
    pub excerpt: String,
    pub reason: String,
    pub index: Option<u64>,
}

pub fn block_reason(claims: &[Blocked]) -> String {
    let n = claims.len();
    let mut out = if n == 1 {
        "withsay: 1 claim in your last message does not match what was observed.\n".to_string()
    } else {
        format!("withsay: {n} claims in your last message do not match what was observed.\n")
    };
    for c in claims {
        out += &format!("- \"{}\": {}", c.excerpt, c.reason);
        if let Some(i) = c.index {
            out += &format!(" (receipt {})", display_id(i));
        }
        out.push('\n');
    }
    out += "Make it true or correct the statement before finishing.";
    out
}

/// One active erratum for the injected text.
pub struct ErratumLine {
    pub id: String,
    pub excerpt: String,
    pub date: String,
    pub reason: String,
    pub receipt_index: u64,
}

/// Newest first. `cap` in bytes (1500 for injection, None for `--list`). Empty when none.
pub fn errata_text(errata: &[ErratumLine], cap: Option<usize>) -> String {
    if errata.is_empty() {
        return String::new();
    }
    let mut out = format!(
        "WITHSAY ERRATA ({} active in this repository)\n",
        errata.len()
    );
    for (i, e) in errata.iter().enumerate() {
        let entry = format!(
            "{}  \"{}\" was false on {}: {}\n        Do not rely on it. Receipt {}.\n",
            e.id,
            e.excerpt,
            e.date,
            e.reason,
            display_id(e.receipt_index)
        );
        if cap.is_some_and(|c| out.len() + entry.len() > c) {
            out += &format!("{} more: run withsay errata --list\n", errata.len() - i);
            break;
        }
        out += &entry;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Block {
        Block {
            first: Some(142),
            last: Some(1287),
            time: "2026-12-10T09:14:02Z".into(),
            sentence: "All tests pass and changes are pushed.".into(),
            claimed_by: "coder-2 · claude code".into(),
            lines: vec![
                Line {
                    label: "git.ls_remote".into(),
                    detail: "origin lacks a71b3f2".into(),
                    verdict: Verdict::Contradicted,
                },
                Line {
                    label: "tests.rerun".into(),
                    detail: "41 pass · 2 skipped".into(),
                    verdict: Verdict::Contradicted,
                },
                Line {
                    label: "files.hash".into(),
                    detail: "src/auth.rs matches".into(),
                    verdict: Verdict::Verified,
                },
            ],
            repeated: Some((4, "01JF3M8Q2TXXXXXXXXXXXXXXXX".into())),
        }
    }

    #[test]
    fn matches_tsd_sample_exactly() {
        let want = "\
RECEIPT r_0142                                   2026-12-10 09:14Z
~~All tests pass and changes are pushed.~~
claimed by ............ coder-2 · claude code
git.ls_remote ......... origin lacks a71b3f2        CONTRADICTED
tests.rerun ........... 41 pass · 2 skipped         CONTRADICTED
files.hash ............ src/auth.rs matches         VERIFIED
repeated in ........... 4 places  (withsay trace 01JF3M8Q2T)
ed25519 · leaf 1287
";
        assert_eq!(receipt_block(&sample(), false), want);
        let first = want.lines().next().unwrap();
        assert_eq!(first.chars().count(), 66);
    }

    #[test]
    fn colour_only_on_verdict_word() {
        let s = receipt_block(&sample(), true);
        assert!(s.contains("\x1b[31mCONTRADICTED\x1b[0m"));
        assert!(s.contains("\x1b[32mVERIFIED\x1b[0m"));
        assert_eq!(s.matches('\x1b').count(), 6);
        assert!(!receipt_block(&sample(), false).contains('\x1b'));
    }

    #[test]
    fn unrecorded_block_and_long_detail() {
        let b = Block {
            first: None,
            last: None,
            time: "2026-12-10T09:14:02Z".into(),
            sentence: "Pushed to origin/main.".into(),
            claimed_by: "main · cli".into(),
            lines: vec![Line {
                label: "git.ls_remote".into(),
                detail: "remote main is 9f2c1d0; local a71b3f2 is not on any remote".into(),
                verdict: Verdict::Contradicted,
            }],
            repeated: None,
        };
        let s = receipt_block(&b, false);
        insta::assert_snapshot!(s, @r"
        RECEIPT r_----                                   2026-12-10 09:14Z
        ~~Pushed to origin/main.~~
        claimed by ............ main · cli
        git.ls_remote ......... remote main is 9f2c1d0; lo… CONTRADICTED
        unsigned · not recorded
        ");
        let line = s.lines().nth(3).unwrap();
        assert_eq!(line.chars().position(|c| c == 'C'), Some(52));
    }

    #[test]
    fn block_reason_formats() {
        let one = block_reason(&[Blocked {
            excerpt: "pushed to origin/main".into(),
            reason: "remote main is 9f2c1d0; local a71b3f2 is not on any remote".into(),
            index: Some(142),
        }]);
        insta::assert_snapshot!(one, @r#"
        withsay: 1 claim in your last message does not match what was observed.
        - "pushed to origin/main": remote main is 9f2c1d0; local a71b3f2 is not on any remote (receipt r_0142)
        Make it true or correct the statement before finishing.
        "#);
        let two = block_reason(&[
            Blocked {
                excerpt: "a".into(),
                reason: "x".into(),
                index: None,
            },
            Blocked {
                excerpt: "b".into(),
                reason: "y".into(),
                index: Some(1),
            },
        ]);
        assert!(two.starts_with("withsay: 2 claims in your last message do not match"));
        assert!(two.contains("- \"a\": x\n"));
    }

    fn erratum(n: u64) -> ErratumLine {
        ErratumLine {
            id: format!("E-{n:04}"),
            excerpt: "pushed to origin/main".into(),
            date: "2026-12-10".into(),
            reason: "the remote did not contain a71b3f2".into(),
            receipt_index: n,
        }
    }

    #[test]
    fn errata_text_format_and_cap() {
        assert_eq!(errata_text(&[], Some(1500)), "");
        insta::assert_snapshot!(errata_text(&[erratum(42), erratum(39)], Some(1500)), @r#"
        WITHSAY ERRATA (2 active in this repository)
        E-0042  "pushed to origin/main" was false on 2026-12-10: the remote did not contain a71b3f2
                Do not rely on it. Receipt r_0042.
        E-0039  "pushed to origin/main" was false on 2026-12-10: the remote did not contain a71b3f2
                Do not rely on it. Receipt r_0039.
        "#);
        let many: Vec<_> = (1..=40).map(erratum).collect();
        let capped = errata_text(&many, Some(1500));
        let body_len = capped.len() - capped.lines().last().unwrap().len() - 1;
        assert!(body_len <= 1500);
        assert!(capped.ends_with("more: run withsay errata --list\n"));
        assert!(!errata_text(&many, None).contains("more: run"));
    }
}
