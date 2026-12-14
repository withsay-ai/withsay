//! Text hygiene (§6.5) and the typed text slots that make redaction a rendering switch (§6.4).
//!
//! The builder never writes a ledger value into a label, field or id directly. It writes a *slot*
//! (a marker between U+0001 and U+0002) and `Res::out` renders every slot once, either in clear or
//! redacted. A value that is dropped in redaction (`f`) makes the whole string `None`.
use std::collections::BTreeMap;

const OPEN: char = '\u{1}';
const CLOSE: char = '\u{2}';
const SEP: char = '\u{3}';

/// Category of a replaced value (`file #3`, `tenant #1`, ...).
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub(crate) enum Cat {
    Session,
    File,
    Route,
    Tenant,
    Purpose,
    By,
    Source,
    Erratum,
    Claim,
    Occ,
    Loc,
    Withholding,
    Subject,
    Channel,
}

const CATS: [(Cat, &str); 14] = [
    (Cat::Session, "session"),
    (Cat::File, "file"),
    (Cat::Route, "route"),
    (Cat::Tenant, "tenant"),
    (Cat::Purpose, "purpose"),
    (Cat::By, "by"),
    (Cat::Source, "source"),
    (Cat::Erratum, "erratum"),
    (Cat::Claim, "claim"),
    (Cat::Occ, "occurrence"),
    (Cat::Loc, "location"),
    (Cat::Withholding, "withholding"),
    (Cat::Subject, "subject"),
    (Cat::Channel, "channel"),
];

fn cat_code(c: Cat) -> char {
    (b'a' + CATS.iter().position(|x| x.0 == c).unwrap_or(0) as u8) as char
}

fn cat_of(code: char) -> Cat {
    CATS[(code as u8 - b'a') as usize % CATS.len()].0
}

fn cat_word(c: Cat) -> &'static str {
    CATS.iter().find(|x| x.0 == c).map_or("item", |x| x.1)
}

/// §6.5: control, bidirectional, zero-width and line-separator characters become a visible `\u{XXXX}`.
pub(crate) fn hyg(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        let bad = c.is_control()
            || matches!(c as u32,
                0x200B..=0x200F | 0x2028 | 0x2029 | 0x202A..=0x202E | 0x2060 | 0x2066..=0x2069 | 0xFEFF);
        if bad {
            out.push_str(&format!("\\u{{{:04X}}}", c as u32));
        } else {
            out.push(c);
        }
    }
    out
}

/// Cuts to `max` characters with `… (+N)`; the result is never longer than `max`.
/// The rules and route kinds the ledger's own writers produce. Anything else is ledger text: shown
/// escaped in clear mode, and not shown at all when redacted.
const VOCAB: [&str; 21] = [
    "not_effective",
    "leak_tagged",
    "leak_marker",
    "echo",
    "unreadable",
    "truncated",
    "empty",
    "route_unproven",
    "not_observed",
    "control_found",
    "control_not_observed",
    "hedged",
    "found",
    "absent",
    "conflict",
    "ambiguous",
    "rows_found",
    "rows_conflict",
    "misquote",
    "retrieval",
    "resume",
];

pub(crate) fn vocab(s: &str, redact: bool) -> String {
    if redact && !VOCAB.contains(&s) {
        "unrecognised".to_string()
    } else {
        hyg(s)
    }
}

/// The rules, replies, recoveries and channel kinds a withholding's receipts carry (unlearn design sections 3 and 6).
const WVOCAB: [&str; 43] = [
    "declared",
    "applied",
    "applied_reported",
    "skipped",
    "failed",
    "not_reached",
    "released",
    "found_in_output",
    "delivery_reported",
    "delivered_after_block",
    "acted_on",
    "not_acted_on",
    "not_known",
    "restored_identical",
    "restored_reported",
    "restored_new_id",
    "not_restored",
    "outcome_unknown",
    "restore_unknown",
    "applied_reconciled",
    "restored_reconciled",
    "reconciled_declared",
    "restore_declared",
    "still_withheld",
    "block",
    "report",
    "refused",
    "replaced",
    "vault",
    "vault_encrypted",
    "none",
    "file",
    "instructions",
    "store",
    "vector",
    "context",
    "tool_result",
    "output",
    "transcript",
    "checkpoint",
    "log",
    "ledger",
    "history",
];

/// Like `vocab`, for the words of a withholding's receipts.
pub(crate) fn wvocab(s: &str, redact: bool) -> String {
    if redact && !WVOCAB.contains(&s) && !VOCAB.contains(&s) {
        "unrecognised".to_string()
    } else {
        hyg(s)
    }
}

pub(crate) fn cut(s: &str, max: usize) -> String {
    let n = s.chars().count();
    if n <= max {
        return s.to_string();
    }
    let mut keep = max;
    for _ in 0..3 {
        let suffix = format!("… (+{})", n - keep);
        keep = max.saturating_sub(suffix.chars().count());
    }
    let suffix = format!("… (+{})", n - keep);
    let mut out: String = s.chars().take(keep).collect();
    out.push_str(&suffix);
    out
}

// Slot constructors. Raw values must already have passed `hyg`.
pub(crate) fn idx(n: u64) -> String {
    format!("{OPEN}I{n}{CLOSE}")
}
/// A name that renders as itself in clear and as `<category> #k` redacted.
pub(crate) fn name(c: Cat, raw: &str) -> String {
    format!("{OPEN}N{}{raw}{CLOSE}", cat_code(c))
}
/// A name used after a literal word or inside an id: renders as `raw` or `#k`. `display` is what clear shows.
pub(crate) fn key(c: Cat, k: &str, display: &str) -> String {
    format!("{OPEN}K{}{k}{SEP}{display}{CLOSE}", cat_code(c))
}
/// Dropped when redacted.
pub(crate) fn free(raw: &str) -> String {
    format!("{OPEN}F{raw}{CLOSE}")
}
/// A time: the day only when redacted.
pub(crate) fn time(raw: &str) -> String {
    format!("{OPEN}D{raw}{CLOSE}")
}

/// A ledger free-text value after §6.4's clear-mode policy: secrets and emails, and values the receipt
/// already holds as `sha256:…`, show as "stored as a hash"; everything else is hygiene-cleaned.
pub(crate) fn clean(raw: &str) -> (String, bool) {
    let p = withsay_core::Privacy {
        store_excerpts: true,
        excerpt_max: 4096,
        redact: vec!["secrets".into(), "emails".into()],
    };
    let is_hash = raw
        .strip_prefix("sha256:")
        .is_some_and(|h| h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit()));
    let r = withsay_core::redact_excerpt(raw, &p);
    if is_hash || (r.starts_with("sha256:") && r != raw) {
        ("stored as a hash".into(), true)
    } else {
        (hyg(&r), false)
    }
}

pub(crate) fn day(t: &str) -> &str {
    t.get(..10).unwrap_or(t)
}

/// Strips every slot to its clear value (used for ordering, never for output).
pub(crate) fn clear(s: &str) -> String {
    Res::default().render(s, false).unwrap_or_default()
}

#[derive(Default)]
pub(crate) struct Res {
    pub redact: bool,
    /// Sorted absolute indices of the document's signed evidence.
    pub ranks: Vec<u64>,
    names: BTreeMap<(Cat, String), usize>,
    next: BTreeMap<Cat, usize>,
}

impl Res {
    pub fn new(redact: bool, ranks: Vec<u64>) -> Res {
        Res {
            redact,
            ranks,
            ..Res::default()
        }
    }

    pub fn rank(&self, i: u64) -> u64 {
        self.ranks.partition_point(|x| *x < i) as u64
    }

    fn segments<'a>(s: &'a str, mut f: impl FnMut(Result<&'a str, (char, &'a str)>)) {
        let mut rest = s;
        while let Some(p) = rest.find(OPEN) {
            if p > 0 {
                f(Ok(&rest[..p]));
            }
            let after = &rest[p + 1..];
            let end = after.find(CLOSE).unwrap_or(after.len());
            let body = &after[..end];
            let mut cs = body.chars();
            let tag = cs.next().unwrap_or('F');
            f(Err((tag, cs.as_str())));
            rest = after.get(end + 1..).unwrap_or("");
        }
        if !rest.is_empty() {
            f(Ok(rest));
        }
    }

    /// Registers the names a redacted rendering of `s` will show, in order of first appearance.
    pub fn scan(&mut self, s: &str) {
        if !self.redact {
            return;
        }
        let mut found = Vec::new();
        Res::segments(s, |seg| {
            if let Err((tag @ ('N' | 'K'), body)) = seg {
                let mut cs = body.chars();
                let c = cat_of(cs.next().unwrap_or('a'));
                let k = cs.as_str().split(SEP).next().unwrap_or("").to_string();
                found.push((tag, c, k));
            }
        });
        for (_, c, k) in found {
            let next = self.next.entry(c).or_insert(0);
            let n = self.names.entry((c, k)).or_insert_with(|| {
                *next += 1;
                *next
            });
            let _ = n;
        }
    }

    fn number(&self, c: Cat, k: &str) -> usize {
        self.names.get(&(c, k.to_string())).copied().unwrap_or(0)
    }

    /// `None` when the string holds a value that is dropped in redaction.
    pub fn render(&self, s: &str, redact: bool) -> Option<String> {
        let mut out = String::with_capacity(s.len());
        let mut dropped = false;
        Res::segments(s, |seg| match seg {
            Ok(t) => out.push_str(t),
            Err((tag, body)) => match tag {
                'I' => {
                    let n: u64 = body.parse().unwrap_or(0);
                    out.push_str(&(if redact { self.rank(n) } else { n }).to_string());
                }
                'D' => out.push_str(if redact { day(body) } else { body }),
                'F' => {
                    if redact {
                        dropped = true;
                    } else {
                        out.push_str(body);
                    }
                }
                'N' | 'K' => {
                    let mut cs = body.chars();
                    let c = cat_of(cs.next().unwrap_or('a'));
                    let rest = cs.as_str();
                    let (k, shown) = rest.split_once(SEP).unwrap_or((rest, rest));
                    if !redact {
                        out.push_str(shown);
                    } else if tag == 'N' {
                        out.push_str(&format!("{} #{}", cat_word(c), self.number(c, k)));
                    } else {
                        out.push_str(&format!("#{}", self.number(c, k)));
                    }
                }
                _ => {}
            },
        });
        (!dropped).then_some(out)
    }

    pub fn out(&self, s: &str) -> Option<String> {
        self.render(s, self.redact)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hygiene_and_cut() {
        assert_eq!(
            hyg("a\u{202E}b\nc\u{200B}"),
            "a\\u{202E}b\\u{000A}c\\u{200B}"
        );
        assert_eq!(hyg("plain ünï"), "plain ünï");
        let long = "x".repeat(200);
        let c = cut(&long, 80);
        assert!(
            c.chars().count() <= 80 && c.contains("… (+") && c.ends_with(')'),
            "{c}"
        );
        assert_eq!(cut("short", 80), "short");
    }

    #[test]
    fn slots_render_both_ways() {
        let s = format!(
            "{} {} {}",
            name(Cat::File, "a.md"),
            key(Cat::File, "a.md", "h16"),
            idx(7)
        );
        assert_eq!(clear(&s), "a.md h16 7");
        let mut r = Res::new(true, vec![3, 7, 9]);
        r.scan(&s);
        assert_eq!(r.out(&s).unwrap(), "file #1 #1 1");
        assert!(r.out(&free("secret")).is_none());
    }
}
