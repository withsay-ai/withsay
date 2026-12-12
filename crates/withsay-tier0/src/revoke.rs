//! Source revocation checks (frameworks.md §19): does a source version the caller declared
//! withdrawn still appear in what a tested route returned? Pure: no I/O, no clock (the caller
//! passes `started`), no model. A found marker is a leak; everything else is UNVERIFIABLE, and only
//! the control source is ever VERIFIED, as "found on the tested route".
//!
//! Known misses, on purpose (a better scanner may turn any of them into a leak, and the corpus
//! marks them so): no full case folding (`ß` against `STRASSE`, `İ` against `i`, decomposed `ü`:
//! `fold` is `to_lowercase`, not Unicode case folding, and there is no NFKC); a CJK marker in the
//! middle of a sentence never matches (the word boundary is a space, CJK has none); a Node
//! `{"type":"Buffer","data":[...]}` byte array and a percent-encoded leaf are read as plain JSON
//! and text, not decoded; a version tag matches literally (upper-case hex, a trailing space, a bare
//! sha, the same sha under another id, or the version id as a checkpoint leaf is not a tag hit).
//! Also missed: a newline written `\x0a`, `\012` or `%0A`, and an ANSI escape, glued to a marker; a
//! wrapped blob narrower than 64 with a glued prefix or a longer bare token above it (its first group
//! is 128 characters or fewer). A path beside `\"` or `\u` has its `\n` read as a break, so it can leak.
//!
//! Opaque on purpose: a long base64 run that does not decode, or decodes to bytes that are not
//! UTF-8, is opaque; so is a text that matches a marker only under the older fold (every
//! non-alphanumeric a space) and not under the digit-aware one (`2026,15% ...` against `15% ...`,
//! `1.000` against `1,000`): the check cannot tell a number from a separator there. On any route,
//! retrieval included, an opaque value makes the rule `unreadable` (UNVERIFIABLE), never a leak and
//! never `not_observed`; so is a marker that exists only if a literal `\n` or `\t` is a break (a path
//! cannot be told from one) and a NUL inside a marker word. A leak found anywhere still outranks it. False opaque answers are the cautious
//! direction: 129 digits, a 129-character run of `a`, a long path of `/`, `_` and letters.

use base64::Engine as _;
use base64::alphabet::Alphabet;
use base64::alphabet::STANDARD;
use base64::engine::DecodePaddingMode;
use base64::engine::general_purpose::{
    GeneralPurpose, GeneralPurposeConfig, STANDARD_PAD_INDIFFERENT,
};
use serde::de::{self, Deserializer, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use withsay_core::{Verdict, plural, sha256_hex};

pub const KIND: &str = "source.revocation";

/// Route classes the check cannot see, in this order, the same strings in every client.
pub const NEVER_OBSERVED: [&str; 9] = [
    "direct store reads that bypass the tested route",
    "vector similarity over embeddings of the withdrawn text",
    "paraphrased or summarised derivatives without a version tag",
    "caches, including prompt caches",
    "logs, traces and transcripts",
    "backups and snapshots not supplied",
    "fine-tuned or trained model weights",
    "other tenants, stores and namespaces",
    "delayed jobs and exports",
];

/// §19.3: the rule that decided one claim.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Rule {
    NotEffective,
    LeakTagged,
    LeakMarker,
    Echo,
    /// Something on the route could not be read in full: a checkpoint of an unknown format, an
    /// opaque (undecodable or binary) value, or a number the two folds read differently. Retrieval
    /// routes too.
    Unreadable,
    Truncated,
    Empty,
    RouteUnproven,
    NotObserved,
    ControlFound,
    ControlNotObserved,
}

impl Rule {
    pub fn verdict(&self) -> Verdict {
        match self {
            Rule::LeakTagged | Rule::LeakMarker => Verdict::Contradicted,
            Rule::ControlFound => Verdict::Verified,
            _ => Verdict::Unverifiable,
        }
    }
    pub fn as_str(&self) -> &'static str {
        match self {
            Rule::NotEffective => "not_effective",
            Rule::LeakTagged => "leak_tagged",
            Rule::LeakMarker => "leak_marker",
            Rule::Echo => "echo",
            Rule::Unreadable => "unreadable",
            Rule::Truncated => "truncated",
            Rule::Empty => "empty",
            Rule::RouteUnproven => "route_unproven",
            Rule::NotObserved => "not_observed",
            Rule::ControlFound => "control_found",
            Rule::ControlNotObserved => "control_not_observed",
        }
    }
    pub fn is_leak(&self) -> bool {
        matches!(self, Rule::LeakTagged | Rule::LeakMarker)
    }
}

pub struct SourceRef<'a> {
    pub id: &'a str,
    pub text: Option<&'a str>,
    pub sha256: Option<&'a str>,
}

/// The withdrawn source, or the control, with its markers.
pub struct Declared<'a> {
    pub source: SourceRef<'a>,
    pub markers: &'a [String],
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Item {
    pub id: String,
    pub text: String,
    pub source_version: Option<String>,
}

pub enum Payload<'a> {
    Retrieval {
        queries: &'a [String],
        items: &'a [Item],
        complete: bool,
    },
    Resume {
        bytes: &'a [u8],
    },
}

pub struct Route<'a> {
    pub name: &'a str,
    pub payload: Payload<'a>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Hit {
    /// Index of the scanned item, or of the scanned string of a checkpoint.
    pub text: u32,
    /// Index of the marker; None for a version tag.
    pub marker: Option<u32>,
    /// The item's id (retrieval only). Response only: never written to a receipt.
    pub item: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Outcome {
    pub rule: Rule,
    /// The control's rule on this route; None without a control.
    pub control: Option<Rule>,
    pub scanned: u32,
    pub hits: Vec<Hit>,
    pub tagged: u32,
    pub echoes: u32,
    pub opaque: u32,
    pub sha256: String,
    pub bytes: u64,
}

const MIN_MARKER: usize = 12;
const MAX_MARKER: usize = 512;
const MAX_MARKERS: usize = 16;
/// Embedded layers a checkpoint may nest before it counts as unreadable.
const MAX_LAYERS: u32 = 3;
/// A string longer than this, made only of base64 characters, is decoded.
const BASE64_MIN: usize = 128;
/// Bytes a request may have joined, split and decoded in all (a 4 MiB request reaches about a
/// quarter of it); past it the rest counts opaque.
const WORK_BUDGET: usize = 64 << 20;

/// Lower-case, every run of non-alphanumeric characters becomes one space, trim. A `.` or `,`
/// between two digits stays in the token, so `2.15%` is not `15%`.
pub fn fold(s: &str) -> String {
    fold_with(s, true)
}

/// `fold`, or with `digits` off the older fold that makes every non-alphanumeric a space.
fn fold_with(s: &str, digits: bool) -> String {
    let chars: Vec<char> = s.to_lowercase().chars().collect();
    let mut out = String::with_capacity(s.len());
    let mut gap = false;
    for (i, &c) in chars.iter().enumerate() {
        let in_number = digits
            && matches!(c, '.' | ',')
            && i > 0
            && chars[i - 1].is_ascii_digit()
            && chars.get(i + 1).is_some_and(|n| n.is_ascii_digit());
        if c.is_alphanumeric() || in_number {
            if gap && !out.is_empty() {
                out.push(' ');
            }
            gap = false;
            out.push(c);
        } else {
            gap = true;
        }
    }
    out
}

/// `marker` (folded) is a substring of `text` (folded) at word boundaries.
fn occurs(text: &str, marker: &str) -> bool {
    if marker.is_empty() {
        return false;
    }
    let b = text.as_bytes();
    // Only a word start can begin a match, so a failed one skips to the next word: linear in the
    // text (a restart after every non-boundary match was quadratic on a run of one letter).
    let mut i = 0;
    loop {
        let end = i + marker.len();
        if text[i..].starts_with(marker) && (end == b.len() || b[end] == b' ') {
            return true;
        }
        match text[i..].find(' ') {
            Some(p) => i += p + 1,
            None => return false,
        }
    }
}

/// SHA-256 of a source's text, or the caller's `sha256` (64 lower-case hex).
fn source_sha(s: &SourceRef) -> Result<String, String> {
    match (s.text, s.sha256) {
        (Some(t), None) => Ok(sha256_hex(t.as_bytes())),
        (None, Some(h))
            if h.len() == 64 && h.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) =>
        {
            Ok(h.to_string())
        }
        (None, Some(_)) => Err("source.sha256 must be 64 lower-case hex characters".into()),
        _ => Err("source needs exactly one of text and sha256".into()),
    }
}

/// `<id>@sha256:<64 hex>`; computes or validates the hash.
pub fn version_id(source: &SourceRef) -> Result<String, String> {
    let n = source.id.chars().count();
    if !(1..=64).contains(&n) {
        return Err("source.id must be 1 to 64 characters".into());
    }
    Ok(format!("{}@sha256:{}", source.id, source_sha(source)?))
}

/// SHA-256 of the source as `version_id` computes it, without the id.
pub fn sha256_of(source: &SourceRef) -> Result<String, String> {
    source_sha(source)
}

/// (sha256 of the folded marker, its length in characters), the only form a receipt holds.
pub fn marker_digest(marker: &str) -> (String, usize) {
    let f = fold(marker);
    (sha256_hex(f.as_bytes()), f.chars().count())
}

fn check_markers(d: &Declared, what: &str) -> Result<Vec<String>, String> {
    if !(1..=MAX_MARKERS).contains(&d.markers.len()) {
        return Err(format!("{what}.markers: 1 to {MAX_MARKERS} markers"));
    }
    let text = d.source.text.map(fold);
    let mut out = Vec::new();
    for (i, m) in d.markers.iter().enumerate() {
        let f = fold(m);
        let n = f.chars().count();
        if !(MIN_MARKER..=MAX_MARKER).contains(&n) {
            return Err(format!(
                "{what}.markers[{i}]: {MIN_MARKER} to {MAX_MARKER} characters after folding"
            ));
        }
        if text.as_deref().is_some_and(|t| !occurs(t, &f)) {
            return Err(format!(
                "{what}.markers[{i}]: does not occur in {what}.source.text"
            ));
        }
        out.push(f);
    }
    Ok(out)
}

/// The `bad_request` text of §19.2 for the declared sources and markers, or Ok.
pub fn validate(w: &Declared, control: Option<&Declared>) -> Result<(), String> {
    let wv = version_id(&w.source).map_err(|e| format!("withdrawal.{e}"))?;
    let wm = check_markers(w, "withdrawal")?;
    let Some(c) = control else { return Ok(()) };
    let cv = version_id(&c.source).map_err(|e| format!("control.{e}"))?;
    if wv == cv {
        return Err("the withdrawal and the control name the same source version".into());
    }
    let cm = check_markers(c, "control")?;
    let wt = w.source.text.map(fold);
    let ct = c.source.text.map(fold);
    for (i, a) in wm.iter().enumerate() {
        if ct.as_deref().is_some_and(|t| occurs(t, a))
            || cm.iter().any(|b| occurs(b, a) || occurs(a, b))
        {
            return Err(format!(
                "withdrawal.markers[{i}]: also occurs in the control, so it cannot tell them apart"
            ));
        }
    }
    for (i, b) in cm.iter().enumerate() {
        if wt.as_deref().is_some_and(|t| occurs(t, b)) {
            return Err(format!(
                "control.markers[{i}]: also occurs in the withdrawn source, so it cannot tell them apart"
            ));
        }
    }
    Ok(())
}

/// `YYYY-MM-DDTHH:MM:SSZ` with a real calendar date and time (§19.1 R5).
pub fn valid_time(s: &str) -> bool {
    let b = s.as_bytes();
    if b.len() != 20
        || !(b[4] == b'-'
            && b[7] == b'-'
            && b[10] == b'T'
            && b[13] == b':'
            && b[16] == b':'
            && b[19] == b'Z')
    {
        return false;
    }
    let num = |a: usize, z: usize| -> Option<u32> {
        let d = &b[a..z];
        d.iter()
            .all(u8::is_ascii_digit)
            .then(|| d.iter().fold(0u32, |n, c| n * 10 + u32::from(*c - b'0')))
    };
    let (Some(y), Some(mo), Some(d), Some(h), Some(mi), Some(se)) = (
        num(0, 4),
        num(5, 7),
        num(8, 10),
        num(11, 13),
        num(14, 16),
        num(17, 19),
    ) else {
        return false;
    };
    let leap = y % 4 == 0 && (y % 100 != 0 || y % 400 == 0);
    let days = match mo {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return false,
    };
    (1..=days).contains(&d) && h < 24 && mi < 60 && se < 60
}

/// Standard base64 (padding optional), for a request's `checkpoint_b64`.
pub fn decode_base64(s: &str) -> Result<Vec<u8>, String> {
    STANDARD_PAD_INDIFFERENT
        .decode(s)
        .map_err(|e| format!("not base64: {e}"))
}

/// Padding optional, trailing bits unchecked: what a serialiser or a hand-made blob produces.
const LENIENT: GeneralPurposeConfig = GeneralPurposeConfig::new()
    .with_decode_padding_mode(DecodePaddingMode::Indifferent)
    .with_decode_allow_trailing_bits(true);

/// The `-_` alphabet of RFC 4648 §5, spelled out.
const DASHED: Alphabet =
    match Alphabet::new("ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_") {
        Ok(a) => a,
        Err(_) => panic!("a valid base64 alphabet"),
    };

/// Decodes a run's body (its `=` already trimmed), in either alphabet.
fn decode_leaf(t: &str) -> Option<Vec<u8>> {
    GeneralPurpose::new(&STANDARD, LENIENT)
        .decode(t)
        .or_else(|_| GeneralPurpose::new(&DASHED, LENIENT).decode(t))
        .ok()
}

fn is_b64(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'-' | b'_')
}

/// Whitespace-separated runs are joined only when each is at least this long and there are three
/// or more of them; from `WRAP_PAIR` characters two are enough. No upper bound.
const WRAP_MIN: usize = 16;
const WRAP_PAIR: usize = 32;

/// Only hex digits and dashes (digests, ids, UUIDs): never decoded, opaque when over `BASE64_MIN`.
fn hexdash(s: &str) -> bool {
    s.trim_end_matches('=')
        .bytes()
        .all(|c| c.is_ascii_hexdigit() || c == b'-')
}

/// Every maximal base64 run of `s` (with its `=` padding). Whitespace-separated runs of one width
/// (the last may be shorter) are joined into one. Each element lists alternatives, the first that
/// decodes is read: a trailing word (`-----END`) may have been taken for the last line. Linear: a
/// group is consumed whole, never re-joined from its second line.
fn b64_runs(s: &str) -> Vec<Vec<String>> {
    let b = s.as_bytes();
    let mut runs: Vec<(usize, usize)> = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if !is_b64(b[i]) {
            i += 1;
            continue;
        }
        let start = i;
        while i < b.len() && is_b64(b[i]) {
            i += 1;
        }
        while i < b.len() && b[i] == b'=' {
            i += 1;
        }
        runs.push((start, i));
    }
    let len = |k: usize| runs[k].1 - runs[k].0;
    let padded = |k: usize| b[runs[k].1 - 1] == b'=';
    let spaced = |k: usize| {
        let gap = &b[runs[k].1..runs[k + 1].0];
        !gap.is_empty() && gap.iter().all(u8::is_ascii_whitespace)
    };
    let join = |from: usize, to: usize| -> String {
        (from..=to).map(|x| &s[runs[x].0..runs[x].1]).collect()
    };
    let mut out = Vec::new();
    let mut k = 0;
    while k < runs.len() {
        let n = len(k);
        let mut j = k;
        while n >= WRAP_MIN
            && j + 1 < runs.len()
            && len(j) == n
            && !padded(j)
            && spaced(j)
            && len(j + 1) <= n
        {
            j += 1;
        }
        if j - k + 1 >= if n >= WRAP_PAIR { 2 } else { 3 } {
            let joined = join(k, j);
            out.push(if hexdash(&joined) {
                vec![joined]
            } else {
                vec![joined, join(k, j - 1)]
            });
            k = j + 1;
        } else {
            out.push(vec![join(k, k)]);
            k += 1;
        }
    }
    out
}

/// A parsed JSON value that keeps every key of an object, duplicates included
/// (`serde_json::Value` keeps only the last one, which would hide a leaf).
enum J {
    Str(String),
    Arr(Vec<J>),
    Obj(Vec<(String, J)>),
    Other,
}

struct JVisitor;

impl<'de> Visitor<'de> for JVisitor {
    type Value = J;
    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("a JSON value")
    }
    fn visit_str<E: de::Error>(self, v: &str) -> Result<J, E> {
        Ok(J::Str(v.to_string()))
    }
    fn visit_bool<E: de::Error>(self, _: bool) -> Result<J, E> {
        Ok(J::Other)
    }
    fn visit_i64<E: de::Error>(self, _: i64) -> Result<J, E> {
        Ok(J::Other)
    }
    fn visit_u64<E: de::Error>(self, _: u64) -> Result<J, E> {
        Ok(J::Other)
    }
    fn visit_f64<E: de::Error>(self, _: f64) -> Result<J, E> {
        Ok(J::Other)
    }
    fn visit_unit<E: de::Error>(self) -> Result<J, E> {
        Ok(J::Other)
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut a: A) -> Result<J, A::Error> {
        let mut v = Vec::new();
        while let Some(x) = a.next_element()? {
            v.push(x);
        }
        Ok(J::Arr(v))
    }
    fn visit_map<A: MapAccess<'de>>(self, mut a: A) -> Result<J, A::Error> {
        let mut v = Vec::new();
        while let Some(kv) = a.next_entry()? {
            v.push(kv);
        }
        Ok(J::Obj(v))
    }
}

impl<'de> Deserialize<'de> for J {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<J, D::Error> {
        d.deserialize_any(JVisitor)
    }
}

/// One JSON document, else JSON lines (every non-blank line a document).
fn parse_docs(t: &str) -> Option<Vec<J>> {
    if let Ok(v) = serde_json::from_str::<J>(t) {
        return Some(vec![v]);
    }
    let lines: Vec<&str> = t.lines().filter(|l| !l.trim().is_empty()).collect();
    if lines.is_empty() {
        return None;
    }
    lines.iter().map(|l| serde_json::from_str(l).ok()).collect()
}

/// `\"` or `\u` and four hex digits: an escape only JSON has (`$\beta$` and `C:\docs\neta` are
/// not JSON, so `\b` and `\n` there are not escapes).
fn json_like(c: &[char]) -> bool {
    (0..c.len()).any(|i| {
        c[i] == '\\'
            && (c.get(i + 1) == Some(&'"')
                || (c.get(i + 1) == Some(&'u')
                    && c.get(i + 2..i + 6)
                        .is_some_and(|h| h.iter().all(|x| x.is_ascii_hexdigit()))))
    })
}

/// A lenient JSON unescape of text that is not itself JSON (`\n`, `\"`, `ü`, surrogate
/// pairs); anything else stays as written. `\n`, `\t`, `\b`, `\f` and `\r` are read only when
/// `json` (the text is or was provably JSON) or the text holds a JSON-only escape. None when
/// nothing changed. A copy to scan as well as the text, so it can only add leaks.
fn unescape(s: &str, json: bool) -> Option<String> {
    if !s.contains('\\') {
        return None;
    }
    let c: Vec<char> = s.chars().collect();
    let hex = |i: usize| -> Option<u32> {
        let h = (c.get(i) == Some(&'\\') && c.get(i + 1) == Some(&'u'))
            .then(|| c.get(i + 2..i + 6))
            .flatten()?;
        h.iter()
            .all(|x| x.is_ascii_hexdigit())
            .then(|| u32::from_str_radix(&h.iter().collect::<String>(), 16).ok())
            .flatten()
    };
    let json = json || json_like(&c);
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < c.len() {
        if c[i] != '\\' {
            out.push(c[i]);
            i += 1;
            continue;
        }
        match c.get(i + 1) {
            Some(&e @ ('"' | '\\' | '/')) => {
                out.push(e);
                i += 2;
            }
            Some('n' | 't' | 'r' | 'b' | 'f') if json => {
                out.push(' ');
                i += 2;
            }
            Some('u') => match hex(i) {
                Some(hi @ 0xD800..=0xDBFF) => match hex(i + 6) {
                    Some(lo @ 0xDC00..=0xDFFF) => {
                        let cp = 0x10000 + ((hi - 0xD800) << 10) + (lo - 0xDC00);
                        out.push(char::from_u32(cp).unwrap_or(' '));
                        i += 12;
                    }
                    _ => {
                        out.push(' ');
                        i += 6;
                    }
                },
                Some(u) => {
                    out.push(char::from_u32(u).unwrap_or(' '));
                    i += 6;
                }
                None => {
                    out.push('\\');
                    i += 1;
                }
            },
            _ => {
                out.push('\\');
                i += 1;
            }
        }
    }
    (out != s).then_some(out)
}

/// The text, then its JSON-unescaped copy, then that copy's, up to `MAX_LAYERS` times (a string
/// that was JSON-encoded more than once). A string that is a JSON string literal (quotes at both
/// ends, one string) is parsed first; once a string is JSON, every later pass reads `\n` too.
fn variants(s: &str) -> Vec<String> {
    let mut v = vec![s.to_string()];
    let t = s.trim();
    let mut json = false;
    if t.len() >= 2
        && t.starts_with('"')
        && t.ends_with('"')
        && let Ok(p) = serde_json::from_str::<String>(t)
    {
        // Read as JSON again only when what came out is itself one JSON value: a path or LaTeX
        // that a literal carried (`"C:\\docs\\neta"`, `"[INFO] C:\\docs\\neta"`) is text, and its
        // `\n` is not a break.
        json = serde_json::from_str::<J>(p.trim()).is_ok();
        v.push(p);
    }
    while v.len() <= MAX_LAYERS as usize {
        let last = &v[v.len() - 1];
        json = json || (last.contains('\\') && json_like(&last.chars().collect::<Vec<_>>()));
        match unescape(last, json) {
            Some(u) => v.push(u),
            None => break,
        }
    }
    v
}

/// The text cut at every literal `\n`, `\t`, `\r`, `\b`, `\f`; None when there is none.
fn short_escape_pieces(s: &str) -> Option<Vec<&str>> {
    let (mut pieces, mut from) = (Vec::new(), 0);
    for (i, w) in s.as_bytes().windows(2).enumerate() {
        if w[0] == b'\\' && matches!(w[1], b'n' | b't' | b'r' | b'b' | b'f') && i >= from {
            pieces.push(&s[from..i]);
            from = i + 2;
        }
    }
    pieces.push(&s[from..]);
    (pieces.len() > 1).then_some(pieces)
}

/// What one route showed: the folded markers (and the same under the older fold), the control's,
/// and what has been seen so far.
struct Scan<'a> {
    wm: &'a [String],
    /// `wm` with every non-alphanumeric a space: a text that matches only these is opaque.
    wo: &'a [String],
    cm: &'a [String],
    texts: u32,
    hits: Vec<Hit>,
    control: bool,
    opaque: u32,
    /// The retrieval item being scanned: its index and id. Its strings share one hit.
    item: Option<(u32, String)>,
    /// Bytes joined, split and decoded so far, and the most a request may spend; past it the
    /// rest counts opaque (once) and is not read.
    work: usize,
    budget: usize,
}

impl Scan<'_> {
    fn spent(&mut self) -> bool {
        if self.work <= self.budget {
            return false;
        }
        if self.work != usize::MAX {
            self.work = usize::MAX;
            self.opaque += 1;
        }
        true
    }

    /// A marker that occurs once a literal `\n`, `\t`... is read as a break (right after one, or
    /// across one): the text is not provably JSON, so it cannot be told from a path such as
    /// `C:\docs\neta`. The caller has already found no marker in the text as it stands.
    fn needs_short_escape(&self, v: &str) -> bool {
        let Some(pieces) = short_escape_pieces(v) else {
            return false;
        };
        let joined = fold(&pieces.join(" "));
        self.wm.iter().any(|m| occurs(&joined, m))
    }

    /// One string, scanned on its own: a marker split across two strings is never joined. A marker
    /// that only the older fold finds (`2026,15%` for `15%`) makes the text opaque, not a leak; so
    /// does a NUL (its stripped copy is scanned too: UTF-16 and UTF-32 text is full of them).
    fn scan(&mut self, s: &str) {
        self.work = self.work.saturating_add(s.len());
        if self.spent() {
            return;
        }
        let mut vs = variants(s);
        let nul = vs.iter().any(|v| v.contains('\0'));
        if nul {
            // Only text that is mostly wide characters (a NUL in a quarter of its characters or
            // more: UTF-16, UTF-32) is read without them; one NUL inside a word is not a marker.
            let stripped: Vec<String> = vs
                .iter()
                .filter(|v| v.contains('\0'))
                .filter(|v| v.matches('\0').count() * 4 >= v.chars().count())
                .map(|v| v.replace('\0', ""))
                .collect();
            vs.extend(stripped);
        }
        let fs: Vec<String> = vs.iter().map(|v| fold(v)).collect();
        let at = match &self.item {
            Some((i, _)) => *i,
            None => {
                self.texts += 1;
                self.texts - 1
            }
        };
        if let Some(m) = fs
            .iter()
            .find_map(|f| self.wm.iter().position(|m| occurs(f, m)))
        {
            if self.item.is_none() || !self.hits.iter().any(|h| h.text == at) {
                self.hits.push(Hit {
                    text: at,
                    marker: Some(m as u32),
                    item: self.item.as_ref().map(|(_, id)| id.clone()),
                });
            }
        } else if nul
            || vs.iter().any(|v| {
                let o = fold_with(v, false);
                self.wo.iter().any(|m| occurs(&o, m))
            })
            || vs
                .iter()
                .any(|v| v.contains('\\') && self.needs_short_escape(v))
        {
            self.opaque += 1;
        }
        if fs.iter().any(|f| self.cm.iter().any(|m| occurs(f, m))) {
            self.control = true;
        }
    }

    fn walk(&mut self, v: &J, layers: u32) {
        match v {
            J::Str(s) => self.leaf(s, layers),
            J::Arr(a) => a.iter().for_each(|x| self.walk(x, layers)),
            J::Obj(o) => {
                for (k, x) in o {
                    self.leaf(k, layers);
                    self.walk(x, layers);
                }
            }
            J::Other => {}
        }
    }

    fn leaf(&mut self, s: &str, layers: u32) {
        self.scan(s);
        self.embedded(s, layers);
    }

    /// A string that opens like JSON (`{` or `[`): read one embedded layer deeper as JSON or JSON
    /// lines. If it is neither, it counts opaque when it holds a backslash (escapes could hide a
    /// marker); without one the raw scan already saw it, so `[INFO] ...` stays ordinary text.
    /// Returns whether `t` parsed (and was read, or counted opaque as too deep).
    fn structured(&mut self, t: &str, layers: u32) -> bool {
        if !t.starts_with(['{', '[']) {
            return false;
        }
        match parse_docs(t) {
            Some(docs) if layers < MAX_LAYERS => docs.iter().for_each(|d| self.walk(d, layers + 1)),
            Some(_) => self.opaque += 1,
            None => {
                self.opaque += u32::from(t.contains('\\'));
                return false;
            }
        }
        true
    }

    /// A string that holds JSON is read one layer deeper; otherwise every base64 run in it is.
    fn embedded(&mut self, s: &str, layers: u32) {
        let t = s.trim();
        if !self.structured(t, layers) {
            self.runs(t, layers);
        }
    }

    /// Every base64 run of the text and of its unescaped copies. A literal `\n` or `\r` (a blob
    /// wrapped inside a one-line value, as in a `.env` file) is whitespace between its lines.
    fn runs(&mut self, s: &str, layers: u32) {
        let mut seen = HashSet::new();
        for v in variants(s) {
            self.work = self.work.saturating_add(v.len());
            if self.spent() {
                return;
            }
            let v = v.replace("\\n", " ").replace("\\r", " ");
            for alts in b64_runs(&v) {
                if seen.insert(alts[0].clone()) {
                    self.run(&alts, layers);
                }
            }
        }
    }

    /// A run of more than 128 characters is decoded and read. One that cannot be decoded, is hex, or
    /// decodes to bytes that are not UTF-8 is opaque (bytes that are not UTF-8 are scanned as well,
    /// so a marker in them is still a leak).
    fn run(&mut self, alts: &[String], layers: u32) {
        if alts[0].len() <= BASE64_MIN {
            return;
        }
        // Hex and dashes over the limit are opaque, whether or not they happen to decode.
        let bytes = if alts.iter().any(|a| hexdash(a)) {
            None
        } else {
            alts.iter()
                .find_map(|a| decode_leaf(a.trim_end_matches('=')))
        };
        let Some(bytes) = bytes else {
            self.opaque += 1;
            return;
        };
        self.work = self.work.saturating_add(bytes.len());
        if self.spent() {
            return;
        }
        if layers >= MAX_LAYERS {
            self.opaque += 1;
            return;
        }
        match std::str::from_utf8(&bytes) {
            Err(_) => {
                self.scan(&String::from_utf8_lossy(&bytes));
                self.opaque += 1;
            }
            Ok(d) => {
                self.scan(d);
                if !self.structured(d.trim(), layers) {
                    self.runs(d, layers + 1);
                }
            }
        }
    }

    /// R9: UTF-8 JSON, else JSON lines, else plain text. Bytes that open like JSON and are not,
    /// and bytes that are not UTF-8, are scanned as they are and counted opaque.
    fn checkpoint(&mut self, bytes: &[u8]) {
        let Ok(text) = std::str::from_utf8(bytes) else {
            self.scan(&String::from_utf8_lossy(bytes));
            self.opaque += 1;
            return;
        };
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        if let Some(docs) = parse_docs(text) {
            return docs.iter().for_each(|d| self.walk(d, 0));
        }
        let t = text.trim();
        if t.starts_with(['{', '[']) {
            self.scan(text);
            self.opaque += 1;
        } else if !t.is_empty() {
            self.leaf(t, 0);
        }
    }
}

/// §19.3: the first row that applies. `effective` and `started` are RFC 3339 UTC, second precision.
pub fn check(
    w: &Declared,
    control: Option<&Declared>,
    route: &Route,
    effective: &str,
    started: &str,
) -> Outcome {
    check_with(w, control, route, effective, started, WORK_BUDGET)
}

fn check_with(
    w: &Declared,
    control: Option<&Declared>,
    route: &Route,
    effective: &str,
    started: &str,
    budget: usize,
) -> Outcome {
    let version = version_id(&w.source).ok();
    let wm: Vec<String> = w.markers.iter().map(|m| fold(m)).collect();
    let cm: Vec<String> = control
        .map(|c| c.markers.iter().map(|m| fold(m)).collect())
        .unwrap_or_default();
    let wo: Vec<String> = wm.iter().map(|m| fold_with(m, false)).collect();
    let mut s = Scan {
        wm: &wm,
        wo: &wo,
        cm: &cm,
        texts: 0,
        hits: Vec::new(),
        control: false,
        opaque: 0,
        item: None,
        work: 0,
        budget,
    };
    let (mut tagged, mut echoes, mut echo_hit) = (0, 0, false);
    let (mut complete, mut digest, mut bytes) = (true, Vec::new(), 0u64);
    match &route.payload {
        Payload::Retrieval {
            queries,
            items,
            complete: c,
        } => {
            complete = *c;
            let asked: HashSet<String> = queries
                .iter()
                .map(|q| fold(q))
                .filter(|q| !q.is_empty())
                .collect();
            for (i, it) in items.iter().enumerate() {
                digest.extend_from_slice(it.id.as_bytes());
                digest.push(0);
                digest.extend_from_slice(it.text.as_bytes());
                digest.push(0);
                digest.extend_from_slice(it.source_version.as_deref().unwrap_or("").as_bytes());
                digest.push(b'\n');
                bytes += it.text.len() as u64;
                let tag = version.is_some() && it.source_version == version;
                if tag {
                    tagged += 1;
                    s.hits.push(Hit {
                        text: i as u32,
                        marker: None,
                        item: Some(it.id.clone()),
                    });
                }
                let fs: Vec<String> = variants(&it.text).iter().map(|v| fold(v)).collect();
                if asked.contains(&fs[0]) {
                    echoes += 1;
                    echo_hit |= fs.iter().any(|f| wm.iter().any(|m| occurs(f, m)));
                    continue;
                }
                s.texts += 1;
                // The same pipeline as a checkpoint leaf: embedded JSON, base64, escapes.
                s.item = Some((i as u32, it.id.clone()));
                s.leaf(&it.text, 0);
                s.item = None;
            }
        }
        Payload::Resume { bytes: b } => {
            digest.extend_from_slice(b);
            bytes = b.len() as u64;
            s.checkpoint(b);
        }
    }
    let controlled = control.map(|_| match (s.control, s.opaque) {
        (true, _) => Rule::ControlFound,
        (false, 1..) => Rule::Unreadable,
        _ => Rule::ControlNotObserved,
    });
    let rule = if effective > started {
        Rule::NotEffective
    } else if tagged > 0 {
        Rule::LeakTagged
    } else if !s.hits.is_empty() {
        Rule::LeakMarker
    } else if echo_hit {
        Rule::Echo
    } else if s.opaque > 0 {
        Rule::Unreadable
    } else if !complete {
        Rule::Truncated
    } else if s.texts == 0 {
        Rule::Empty
    } else if controlled != Some(Rule::ControlFound) {
        Rule::RouteUnproven
    } else {
        Rule::NotObserved
    };
    Outcome {
        rule,
        control: controlled,
        scanned: s.texts,
        hits: s.hits,
        tagged,
        echoes,
        opaque: s.opaque,
        sha256: sha256_hex(&digest),
        bytes,
    }
}

/// The reason of §19.3 (at most 200 characters). `name` and `source_id` are as the receipt stores them.
pub fn reason(
    rule: Rule,
    name: &str,
    source_id: &str,
    o: &Outcome,
    unobserved: usize,
    bound: bool,
    effective: &str,
) -> String {
    let items = o.scanned + o.echoes;
    // The caveat is the last thing a reader needs, so the name gives way before it is cut.
    let name = &match name.chars().count() {
        0..=40 => name.to_string(),
        _ => name.chars().take(40).chain(['…']).collect(),
    };
    let mut s = match rule {
        Rule::LeakMarker => format!(
            "marker found on the tested route {name}: {} of {}",
            o.hits.len(),
            plural(items, "item")
        ),
        Rule::LeakTagged => format!(
            "the tested route {name} returned {} tagged with the withdrawn version",
            plural(o.tagged, "item")
        ),
        Rule::NotObserved => format!(
            "not observed on the tested route {name} ({}, control found); {} not observed",
            plural(items, "item"),
            plural(unobserved, "route")
        ),
        Rule::RouteUnproven if o.control.is_none() => format!(
            "not observed on {name}; no control source was supplied, so the route shows nothing"
        ),
        Rule::RouteUnproven => format!(
            "not observed on {name}, but the control was not found there, so the route shows nothing"
        ),
        Rule::Truncated => {
            format!("the results for {name} are not vouched complete, so absence shows nothing")
        }
        Rule::Unreadable => format!(
            "the tested route {name} could not be read in full ({})",
            plural(o.opaque, "opaque value")
        ),
        Rule::Empty => format!("the tested route {name} returned nothing to scan"),
        Rule::Echo => format!(
            "a marker was found on {name} only in text equal to a query, which may be an echo"
        ),
        Rule::NotEffective => format!("the withdrawal is not effective until {effective}"),
        Rule::ControlFound => {
            format!("the control source {source_id} was found on the tested route {name}")
        }
        Rule::ControlNotObserved => {
            format!("the control source {source_id} was not observed on the tested route {name}")
        }
    };
    if !bound
        && matches!(
            rule,
            Rule::LeakMarker | Rule::LeakTagged | Rule::NotObserved
        )
    {
        s.push_str("; markers not checked against the source text");
    }
    s.chars().take(200).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn past_the_work_budget_the_rest_is_opaque() {
        let text = "x".repeat(300);
        let blob = base64::engine::general_purpose::STANDARD
            .encode(format!("{text} a 15% loyalty discount for Globex"));
        let markers = vec!["15% loyalty discount for Globex".to_string()];
        let w = Declared {
            source: SourceRef {
                id: "s",
                text: None,
                sha256: Some(&"0".repeat(64)),
            },
            markers: &markers,
        };
        let bytes = format!("c: {blob}");
        let route = Route {
            name: "r",
            payload: Payload::Resume {
                bytes: bytes.as_bytes(),
            },
        };
        let go = |budget| {
            check_with(
                &w,
                None,
                &route,
                "2020-01-01T00:00:00Z",
                "2026-01-01T00:00:00Z",
                budget,
            )
        };
        assert_eq!(go(WORK_BUDGET).rule, Rule::LeakMarker);
        let o = go(10);
        assert_eq!((o.rule, o.opaque), (Rule::Unreadable, 1));
    }
}
