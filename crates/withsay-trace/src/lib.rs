//! withsay-trace: where else is a claim written down? Pure matching over supplied text (contract §8).

mod files;

use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
use std::ops::Range;
use withsay_core::{ArtifactKind, Occurrence, Stage, normalise, sentences};

pub use files::{Found, Unread, file_targets, file_targets_report};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Markdown,
    Plain,
    Jsonl,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Target {
    pub kind: ArtifactKind,
    /// Path, commit SHA, or PR URL.
    pub locator: String,
    pub format: Format,
    pub text: String,
    /// File mtime, commit time or PR creation time, RFC 3339.
    pub first_seen: String,
}

const SLOTS: usize = 64;
const THRESHOLD: f64 = 0.7;

/// All occurrences of the claim's text in the targets. A "sha256:…" excerpt cannot be traced.
pub fn trace(claim_id: &str, needle: &str, targets: &[Target]) -> Vec<Occurrence> {
    let needle = needle_words(needle);
    if needle.is_empty() {
        return Vec::new();
    }
    targets
        .iter()
        .flat_map(|t| {
            find(&t.text, t.format, &needle)
                .into_iter()
                .map(|(r, stage, similarity)| Occurrence {
                    id: None,
                    claim_id: claim_id.to_string(),
                    artifact_kind: t.kind,
                    locator: t.locator.clone(),
                    byte_start: Some(r.start as u64),
                    byte_end: Some(r.end as u64),
                    similarity,
                    stage,
                    first_seen: t.first_seen.clone(),
                    derived_from: None,
                })
        })
        .collect()
}

/// PostToolUse write-back check: index of the first needle that `text` re-asserts (exact or minhash stage).
/// Text inside `~~…~~`, and lines starting with "STRUCK E-" or "ERRATUM E-", are ignored.
pub fn reasserts(text: &str, needles: &[&str]) -> Option<usize> {
    reasserts_all(text, needles).first().copied()
}

/// Every needle index `text` re-asserts, ascending. Same ignored text as `reasserts`.
pub fn reasserts_all(text: &str, needles: &[&str]) -> Vec<usize> {
    let live: Vec<&str> = text
        .lines()
        .filter(|l| {
            let l = l.trim_start();
            !l.starts_with("STRUCK E-") && !l.starts_with("ERRATUM E-")
        })
        .collect();
    let live = strip_struck(&live.join("\n"));
    (0..needles.len())
        .filter(|&i| {
            let n = needle_words(needles[i]);
            !n.is_empty() && !find(&live, Format::Plain, &n).is_empty()
        })
        .collect()
}

/// Drops every closed `~~…~~` span; an unclosed `~~` is kept.
fn strip_struck(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(open) = rest.find("~~") {
        let Some(close) = rest[open + 2..].find("~~") else {
            break;
        };
        out.push_str(&rest[..open]);
        out.push(' ');
        rest = &rest[open + 2 + close + 2..];
    }
    out.push_str(rest);
    out
}

fn needle_words(needle: &str) -> Vec<String> {
    if needle.starts_with("sha256:") {
        return Vec::new();
    }
    let n = normalise(needle);
    words(&n, 0..n.len(), false)
        .into_iter()
        .map(|w| w.norm)
        .collect()
}

struct Word {
    range: Range<usize>,
    norm: String,
}

/// Whitespace-separated source tokens of `text[range]`, each compared by `normalise(token)`.
/// In JSONL, `"` and backslash escapes also separate, so JSON punctuation does not glue onto words.
// shortcut: JSON `\uXXXX` escapes are not decoded, so non-ASCII text written that way does not match.
fn words(text: &str, range: Range<usize>, jsonl: bool) -> Vec<Word> {
    let mut out = Vec::new();
    let mut start: Option<usize> = None;
    let mut escaped = false;
    let mut push = |s: usize, e: usize| {
        let norm = normalise(&text[s..e]);
        if !norm.is_empty() {
            out.push(Word { range: s..e, norm });
        }
    };
    for (i, c) in text[range.clone()].char_indices() {
        let i = i + range.start;
        let sep = c.is_whitespace() || (jsonl && (escaped || c == '"' || c == '\\'));
        escaped = jsonl && c == '\\' && !escaped;
        match (sep, start) {
            (true, Some(s)) => {
                push(s, i);
                start = None;
            }
            (false, None) => start = Some(i),
            _ => {}
        }
    }
    if let Some(s) = start {
        push(s, range.end);
    }
    out
}

/// (exact-match scope, minhash units inside it).
fn layout(text: &str, format: Format) -> Vec<(Range<usize>, Vec<Range<usize>>)> {
    match format {
        Format::Markdown => markdown_blocks(text)
            .into_iter()
            .map(|b| {
                let units = sentences(&text[b.clone()])
                    .into_iter()
                    .map(|s| s.start + b.start..s.end + b.start)
                    .collect();
                (b, units)
            })
            .collect(),
        // Plain text may wrap a claim over lines, so exact search spans the whole text.
        Format::Plain => vec![(0..text.len(), lines(text))],
        Format::Jsonl => lines(text)
            .into_iter()
            .map(|l| (l.clone(), vec![l]))
            .collect(),
    }
}

fn lines(text: &str) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut start = 0;
    for line in text.split_inclusive('\n') {
        let body = line.trim_end_matches(['\n', '\r']);
        if !body.trim().is_empty() {
            out.push(start..start + body.len());
        }
        start += line.len();
    }
    out
}

/// Byte ranges of the inline text of every paragraph, heading, tight list item and table cell.
/// Code blocks, HTML blocks and task-list markers are excluded; emphasis and link markers are included.
fn markdown_blocks(text: &str) -> Vec<Range<usize>> {
    let opts = Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS | Options::ENABLE_TABLES;
    let mut out = Vec::new();
    let mut run: Option<Range<usize>> = None;
    let mut in_code = false;
    for (ev, r) in Parser::new_ext(text, opts).into_offset_iter() {
        let inline = match ev {
            Event::Text(_)
            | Event::Code(_)
            | Event::InlineMath(_)
            | Event::InlineHtml(_)
            | Event::FootnoteReference(_)
            | Event::SoftBreak
            | Event::HardBreak
            | Event::Start(
                Tag::Emphasis
                | Tag::Strong
                | Tag::Strikethrough
                | Tag::Superscript
                | Tag::Subscript
                | Tag::Link { .. }
                | Tag::Image { .. },
            )
            | Event::End(
                TagEnd::Emphasis
                | TagEnd::Strong
                | TagEnd::Strikethrough
                | TagEnd::Superscript
                | TagEnd::Subscript
                | TagEnd::Link
                | TagEnd::Image,
            ) => !in_code,
            Event::TaskListMarker(_) => continue,
            Event::Start(Tag::CodeBlock(_)) => {
                in_code = true;
                false
            }
            Event::End(TagEnd::CodeBlock) => {
                in_code = false;
                false
            }
            _ => false,
        };
        if inline {
            run = Some(match run {
                Some(x) => x.start.min(r.start)..x.end.max(r.end),
                None => r,
            });
        } else if let Some(x) = run.take() {
            out.push(x);
        }
    }
    out.extend(run);
    out
}

fn find(text: &str, format: Format, needle: &[String]) -> Vec<(Range<usize>, Stage, f64)> {
    let jsonl = format == Format::Jsonl;
    let mut out = Vec::new();
    for (scope, units) in layout(text, format) {
        let ws = words(text, scope, jsonl);
        let hits = exact(&ws, needle);
        for unit in units {
            if hits
                .iter()
                .any(|h| h.start < unit.end && unit.start < h.end)
            {
                continue;
            }
            // `ws` is in source order: slice instead of scanning, Plain has one scope for all lines.
            let lo = ws.partition_point(|w| w.range.start < unit.start);
            let hi = ws.partition_point(|w| w.range.end <= unit.end).max(lo);
            let uw: Vec<&str> = ws[lo..hi].iter().map(|w| w.norm.as_str()).collect();
            if uw.is_empty() {
                continue;
            }
            let nw: Vec<&str> = needle.iter().map(String::as_str).collect();
            let k = 5.min(uw.len()).min(nw.len());
            if let Some(sim) = near(&signature(&nw, k), &signature(&uw, k)) {
                out.push((unit, Stage::Minhash, sim));
            }
        }
        out.extend(hits.into_iter().map(|h| (h, Stage::Exact, 1.0)));
    }
    out.sort_by_key(|(r, _, _)| r.start);
    out
}

/// Non-overlapping runs of words whose normalised forms equal the needle words.
fn exact(ws: &[Word], needle: &[String]) -> Vec<Range<usize>> {
    let n = needle.len();
    let mut out = Vec::new();
    let mut i = 0;
    while i + n <= ws.len() {
        if ws[i..i + n].iter().zip(needle).all(|(w, n)| w.norm == *n) {
            out.push(ws[i].range.start..ws[i + n - 1].range.end);
            i += n;
        } else {
            i += 1;
        }
    }
    out
}

fn signature(words: &[&str], k: usize) -> [u64; SLOTS] {
    let mut sig = [u64::MAX; SLOTS];
    for shingle in words.windows(k) {
        // FNV-1a over the words, with a separator so ["ab","c"] != ["a","bc"].
        let h = shingle
            .iter()
            .flat_map(|w| w.bytes().chain([0]))
            .fold(0xcbf2_9ce4_8422_2325u64, |h, b| {
                (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
            });
        for (i, slot) in sig.iter_mut().enumerate() {
            *slot = (*slot).min(mix(h ^ (i as u64 + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15)));
        }
    }
    sig
}

/// splitmix64 finaliser: one independent-enough hash function per seed.
fn mix(mut x: u64) -> u64 {
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^ (x >> 31)
}

/// Jaccard estimate = equal slots / 64, when it reaches the threshold.
fn near(a: &[u64; SLOTS], b: &[u64; SLOTS]) -> Option<f64> {
    let est = a.iter().zip(b).filter(|(x, y)| x == y).count() as f64 / SLOTS as f64;
    (est >= THRESHOLD).then_some(est)
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn target(format: Format, text: &str) -> Target {
        Target {
            kind: ArtifactKind::Memory,
            locator: "m.md".into(),
            format,
            text: text.into(),
            first_seen: "2026-12-10T00:00:00Z".into(),
        }
    }

    fn spans(format: Format, text: &str, needle: &str) -> Vec<(String, Stage)> {
        trace("c", needle, &[target(format, text)])
            .into_iter()
            .map(|o| {
                let r = o.byte_start.unwrap() as usize..o.byte_end.unwrap() as usize;
                (text[r].to_string(), o.stage)
            })
            .collect()
    }

    #[test]
    fn contract_vectors_found_exactly_with_markers() {
        let cases = [
            (
                "**Pushed** to `origin/main`.",
                "pushed to origin/main",
                "**Pushed** to `origin/main`.",
            ),
            (
                "- [x] All  tests\n   pass!",
                "all tests pass",
                "All  tests\n   pass!",
            ),
            (
                "~~Updated~~ [config](./c.toml) in _my_file_",
                "updated config in my_file",
                "~~Updated~~ [config](./c.toml) in _my_file_",
            ),
        ];
        for (src, needle, want) in cases {
            let text = format!("# Notes\n\nIntro line here.\n\n{src}\n\nTrailing paragraph.\n");
            for format in [Format::Markdown, Format::Plain] {
                assert_eq!(
                    spans(format, &text, needle),
                    vec![(want.to_string(), Stage::Exact)],
                    "{format:?} {src}"
                );
            }
        }
    }

    #[test]
    fn markdown_inline_formatting_in_a_longer_sentence() {
        let text = "Status: we *really* pushed **to** [`origin/main`](https://x/y) today.\n";
        assert_eq!(
            spans(Format::Markdown, text, "Pushed to origin/main"),
            vec![(
                "pushed **to** [`origin/main`](https://x/y)".to_string(),
                Stage::Exact
            )]
        );
    }

    #[test]
    fn markdown_code_blocks_excluded_and_all_runs_reported() {
        let text = "```\npushed to origin/main\n```\n\n- pushed to origin/main\n- then pushed to origin/main again\n";
        let got = spans(Format::Markdown, text, "pushed to origin/main");
        assert_eq!(got.len(), 2);
        assert!(
            got.iter()
                .all(|(s, st)| s == "pushed to origin/main" && *st == Stage::Exact)
        );
        assert!(
            trace(
                "c",
                "pushed to origin/main",
                &[target(Format::Markdown, text)]
            )[0]
            .byte_start
                > Some(30)
        );
    }

    #[test]
    fn sha256_excerpt_and_empty_needle_not_traced() {
        let t = [target(Format::Plain, "sha256:abc and pushed")];
        assert!(trace("c", "sha256:abc", &t).is_empty());
        assert!(trace("c", "  ** ", &t).is_empty());
    }

    const LONG: &str = "the release pipeline built every artifact and uploaded the signed binaries to the staging bucket before noon";

    #[test]
    fn exact_vs_minhash_classification() {
        // Last word changed: not exact, but nearly identical shingle sets.
        let text = format!("Earlier note.\n{}\n", LONG.replace("noon", "lunch"));
        let got = trace("c", LONG, &[target(Format::Plain, &text)]);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].stage, Stage::Minhash);
        assert!(
            got[0].similarity >= 0.7 && got[0].similarity < 1.0,
            "{}",
            got[0].similarity
        );
        assert_eq!(
            &text[got[0].byte_start.unwrap() as usize..got[0].byte_end.unwrap() as usize],
            LONG.replace("noon", "lunch")
        );

        let exact = trace("c", LONG, &[target(Format::Plain, LONG)]);
        assert_eq!((exact[0].stage, exact[0].similarity), (Stage::Exact, 1.0));
    }

    #[test]
    fn paraphrase_below_threshold_not_reported() {
        let text = "Before noon every artifact was built by the release pipeline, and the staging bucket received signed binaries.";
        assert!(trace("c", LONG, &[target(Format::Plain, text)]).is_empty());
    }

    #[test]
    fn threshold_boundary() {
        let a = [7u64; SLOTS];
        let mut b = [7u64; SLOTS];
        b[..19].fill(8); // 45 of 64 equal = 0.703
        assert_eq!(near(&a, &b), Some(45.0 / 64.0));
        b[19] = 8; // 44 of 64 = 0.6875
        assert_eq!(near(&a, &b), None);
    }

    #[test]
    fn jsonl_ranges_are_file_offsets() {
        let l1 = r#"{"type":"user","message":"hello"}"#;
        let l2 = r#"{"type":"assistant","message":{"content":"Done.\nPushed to `origin/main`. All good"}}"#;
        let text = format!("{l1}\n{l2}\n");
        assert_eq!(
            spans(Format::Jsonl, &text, "pushed to origin/main"),
            vec![("Pushed to `origin/main`.".to_string(), Stage::Exact)]
        );
        let o = &trace(
            "c",
            "pushed to origin/main",
            &[target(Format::Jsonl, &text)],
        )[0];
        assert!(o.byte_start.unwrap() as usize > l1.len());
        // Claims do not match across JSONL lines.
        assert!(trace("c", "hello assistant", &[target(Format::Jsonl, &text)]).is_empty());
    }

    #[test]
    fn reasserts_ignores_struck_copies() {
        let needles = ["Pushed to origin/main", "all tests pass"];
        assert_eq!(
            reasserts(
                "- ~~Pushed to `origin/main`.~~ [erratum E-0001: the remote did not contain a71b3f2; receipt sha256:0123456789ab…]",
                &needles
            ),
            None
        );
        assert_eq!(
            reasserts(
                "STRUCK E-0001: pushed to origin/main\nERRATUM E-0001: all tests pass",
                &needles
            ),
            None
        );
        assert_eq!(
            reasserts("~~old~~ note: all tests\npass.", &needles),
            Some(1)
        );
        assert_eq!(reasserts("We pushed to origin/main.", &needles), Some(0));
        assert_eq!(
            reasserts("~~unclosed pushed to origin/main", &needles),
            Some(0)
        );
        let near = LONG.replace("noon", "lunch");
        assert_eq!(reasserts(&near, &[LONG]), Some(0));
    }

    #[test]
    fn reasserts_all_lists_every_needle_in_order() {
        let needles = ["Pushed to origin/main", "all tests pass", "unrelated words"];
        assert_eq!(
            reasserts_all("all tests pass. We pushed to origin/main.", &needles),
            vec![0, 1]
        );
        assert!(reasserts_all("nothing here", &needles).is_empty());
        assert_eq!(
            reasserts("all tests pass. pushed to origin/main", &needles),
            Some(0)
        );
    }

    #[test]
    fn several_erratum_lines_are_ignored() {
        // The rendered form of several corrections (review-response §3): every original line
        // as STRUCK, then one ERRATUM line per correction.
        let needles = ["Pushed to origin/main", "all tests pass"];
        let text = "STRUCK E-0001: Pushed to origin/main and all tests pass\n\
            ERRATUM E-0001: the remote did not contain a71b3f2; receipt sha256:0123456789ab…\n\
            ERRATUM E-0002: the run shows 3 failures; receipt sha256:ba9876543210…";
        assert!(reasserts_all(text, &needles).is_empty());
        assert_eq!(reasserts(text, &needles), None);
    }

    proptest! {
        #[test]
        fn ranges_in_bounds_and_on_char_boundaries(
            text in "([a-c *_`~#>\\-\\[\\]()\"\\\\\n.é漢🙂]|pushed|origin){0,60}",
            needle in "(a|b|pushed|origin|é|漢)( (a|b|pushed|origin|é|漢)){0,3}",
        ) {
            for format in [Format::Markdown, Format::Plain, Format::Jsonl] {
                // Unit ranges are the minhash ranges, which short needles rarely produce.
                for (scope, units) in layout(&text, format) {
                    for r in units.into_iter().chain([scope]) {
                        prop_assert!(r.start <= r.end && r.end <= text.len());
                        prop_assert!(text.is_char_boundary(r.start) && text.is_char_boundary(r.end));
                    }
                }
                for o in trace("c", &needle, &[target(format, &text)]) {
                    let (s, e) = (o.byte_start.unwrap() as usize, o.byte_end.unwrap() as usize);
                    prop_assert!(s <= e && e <= text.len());
                    prop_assert!(text.is_char_boundary(s) && text.is_char_boundary(e));
                }
            }
        }
    }
}
