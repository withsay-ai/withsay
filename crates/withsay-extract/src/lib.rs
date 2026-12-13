//! withsay-extract: rule-based claim extraction from an assistant message (contract §6).

use std::ops::Range;

use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
use withsay_core::{
    Claim, ClaimObject, ClaimState, ClaimType, Privacy, Source, new_id, normalise, redact_excerpt,
    sentences, sha256_hex,
};

pub const EXTRACTED_BY: &str = "rules@0.1.0";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Skip {
    Question,
    Future,
    Negated,
    Conditional,
    Instruction,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Sentence {
    pub text: String,
    pub range: Range<usize>,
    pub skip: Option<Skip>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Extracted {
    pub claim: Claim,
    pub sentence: usize,
    pub sentence_text: String,
    pub rule: &'static str,
}

/// Prose sentences of a Markdown message, in order. Code blocks, block quotes, HTML and tables are not returned at all.
pub fn split(message: &str) -> Vec<Sentence> {
    analyse(message).into_iter().map(|(s, _)| s).collect()
}

/// Deterministic except for claim ids.
pub fn extract(message: &str, source: &Source, privacy: &Privacy) -> Vec<Extracted> {
    let mut out: Vec<Extracted> = Vec::new();
    for (i, (sentence, hits)) in analyse(message).into_iter().enumerate() {
        for h in hits {
            if out
                .iter()
                .any(|e| e.claim.claim_type == h.ty && e.claim.object == h.object)
            {
                continue;
            }
            let span = &message[h.span];
            out.push(Extracted {
                claim: Claim {
                    id: new_id(),
                    claim_type: h.ty,
                    text_sha256: sha256_hex(normalise(span).as_bytes()),
                    excerpt: redact_excerpt(span, privacy),
                    hedged: h.hedged,
                    object: h.object,
                    source: source.clone(),
                    extracted_by: EXTRACTED_BY.to_string(),
                    state: ClaimState::Unwitnessed,
                },
                sentence: i,
                sentence_text: sentence.text.clone(),
                rule: h.rule,
            });
        }
    }
    out
}

/// One matched assertion, `span` in message byte offsets.
struct Hit {
    rule: &'static str,
    ty: ClaimType,
    object: ClaimObject,
    span: Range<usize>,
    hedged: bool,
}

fn analyse(message: &str) -> Vec<(Sentence, Vec<Hit>)> {
    let mut out = Vec::new();
    for block in blocks(message) {
        // A hit inside a quotation or a backtick span is not the agent's claim, even when the span runs
        // across a sentence break.
        let mut quoted = quotations(message, block.clone());
        quoted.extend(code_spans(message, block.clone()));
        for r in sentences(&message[block.clone()]) {
            let range = block.start + r.start..block.start + r.end;
            let text = &message[range.clone()];
            let toks = tokens(text);
            let found = rules(&toks);
            let skip = classify(text, &toks, &found);
            let whole = matches!(skip, Some(Skip::Question | Skip::Instruction));
            let hits: Vec<Hit> = if whole {
                Vec::new()
            } else {
                found
                    .iter()
                    .filter(|f| clause_cue(text, &toks, f).is_none())
                    .map(|f| Hit {
                        rule: f.rule,
                        ty: f.ty,
                        hedged: hedged(text, &toks, f.anchor.start),
                        span: range.start + toks[f.span.start].o.start
                            ..range.start + toks[f.span.end - 1].o.end,
                        object: f.object.clone(),
                    })
                    .filter(|h| {
                        !quoted
                            .iter()
                            .any(|q| q.start <= h.span.start && h.span.end <= q.end)
                    })
                    .collect()
            };
            // Only a sentence that lost every hit is marked skipped.
            let skip = if hits.is_empty() { skip } else { None };
            out.push((
                Sentence {
                    text: text.to_string(),
                    range,
                    skip,
                },
                hits,
            ));
        }
    }
    out
}

/// Source ranges of prose runs: paragraphs, headings and list-item text, minus code, quotes, HTML and tables.
fn blocks(message: &str) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut cur: Option<Range<usize>> = None;
    let mut dropped = 0usize;
    let opts = Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
    for (ev, r) in Parser::new_ext(message, opts).into_offset_iter() {
        match ev {
            Event::Start(
                Tag::CodeBlock(_) | Tag::BlockQuote(_) | Tag::HtmlBlock | Tag::Table(_),
            ) => {
                out.extend(cur.take());
                dropped += 1;
            }
            Event::End(
                TagEnd::CodeBlock | TagEnd::BlockQuote(_) | TagEnd::HtmlBlock | TagEnd::Table,
            ) => {
                dropped -= 1;
            }
            Event::Start(Tag::Paragraph | Tag::Heading { .. } | Tag::Item | Tag::List(_))
            | Event::End(TagEnd::Paragraph | TagEnd::Heading(_) | TagEnd::Item | TagEnd::List(_))
            | Event::Rule => out.extend(cur.take()),
            Event::TaskListMarker(_) => {}
            _ if dropped == 0 => {
                cur = Some(match cur {
                    Some(c) => c.start..c.end.max(r.end),
                    None => r,
                });
            }
            _ => {}
        }
    }
    out.extend(cur);
    out
}

struct Tok {
    /// Lower-cased word, markup and trailing punctuation stripped.
    w: String,
    /// Same, original case (objects keep their case).
    text: String,
    /// Byte range of the stripped word within the sentence.
    r: Range<usize>,
    /// `r` widened over surrounding `*` / backtick markup, for excerpts.
    o: Range<usize>,
    /// Inside a backtick span: may be an object, never a verb.
    code: bool,
    /// Followed by `,` or `;` (clause break).
    brk: bool,
}

const LEAD: &[char] = &['`', '"', '\'', '(', '[', '*', '<', '“', '‘', '„', '«'];
const TRAIL: &[char] = &[
    '`', '"', '\'', ')', ']', '*', '>', '.', ',', ';', ':', '!', '?', '”', '’', '“', '»',
];

fn tokens(s: &str) -> Vec<Tok> {
    let code_at = code_mask(s, true);
    let mut out = Vec::new();
    let mut start = None;
    for (i, c) in s.char_indices().chain(std::iter::once((s.len(), ' '))) {
        match (c.is_whitespace(), start) {
            (false, None) => start = Some(i),
            (true, Some(st)) => {
                start = None;
                let piece = &s[st..i];
                let a = st + piece.len() - piece.trim_start_matches(LEAD).len();
                let t = &s[a..i];
                let trimmed = t.trim_end_matches(TRAIL);
                let brk = t[trimmed.len()..].contains([',', ';']);
                // `[text](url)`: keep the link text.
                let e = a + trimmed.find("](").unwrap_or(trimmed.len());
                if e == a {
                    if let Some(last) = out.last_mut() {
                        let last: &mut Tok = last;
                        last.brk |= brk;
                    }
                    continue;
                }
                out.push(Tok {
                    w: s[a..e].to_lowercase().replace('’', "'"),
                    text: s[a..e].to_string(),
                    r: a..e,
                    o: st + piece[..a - st].trim_end_matches(['*', '`']).len()
                        ..e + s[e..i].len() - s[e..i].trim_start_matches(['*', '`']).len(),
                    code: code_at[a],
                    brk,
                });
            }
            _ => {}
        }
    }
    out
}

/// Words skipped between pattern words, so "tests should pass now" matches `tests pass`.
const FILLER: &[&str] = &[
    "should",
    "probably",
    "likely",
    "might",
    "now",
    "also",
    "still",
    "definitely",
    "successfully",
    "finally",
    "really",
];

/// Pattern words: literal, `N` (digits), `#N` (`#` + digits), `…` (gap of 0–4 words).
fn at(t: &[Tok], i: usize, p: &[&str], first: bool) -> Option<usize> {
    let Some((&w, rest)) = p.split_first() else {
        return Some(i);
    };
    if w == "…" {
        return (i..=(i + 4).min(t.len())).find_map(|j| at(t, j, rest, true));
    }
    let mut j = i;
    if !first {
        while t
            .get(j)
            .is_some_and(|x| !x.code && FILLER.contains(&x.w.as_str()))
        {
            j += 1;
        }
    }
    let x = t.get(j)?;
    let ok = !x.code
        && match w {
            "N" => is_digits(&x.w),
            "#N" => x.w.strip_prefix('#').is_some_and(is_digits),
            _ => x.w == w,
        };
    if ok { at(t, j + 1, rest, false) } else { None }
}

/// Leftmost match of any pattern at or after token `from`.
fn find(t: &[Tok], from: usize, pats: &[&str]) -> Option<Range<usize>> {
    (from..t.len()).find_map(|i| {
        pats.iter().find_map(|p| {
            let words: Vec<&str> = p.split(' ').collect();
            at(t, i, &words, true).map(|e| i..e)
        })
    })
}

fn find_all(t: &[Tok], pats: &[&str]) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut i = 0;
    while let Some(r) = find(t, i, pats) {
        i = r.end;
        out.push(r);
    }
    out
}

fn is_digits(w: &str) -> bool {
    !w.is_empty() && w.bytes().all(|b| b.is_ascii_digit())
}

fn is_url(w: &str) -> bool {
    w.contains("://")
}

/// `v?\d+\.\d+\.\d+…`
fn is_version(w: &str) -> bool {
    let w = w.strip_prefix(['v', 'V']).unwrap_or(w);
    let mut parts = w.splitn(3, '.');
    let (Some(a), Some(b), Some(c)) = (parts.next(), parts.next(), parts.next()) else {
        return false;
    };
    is_digits(a) && is_digits(b) && c.starts_with(|ch: char| ch.is_ascii_digit())
}

fn is_path(w: &str) -> bool {
    if is_url(w)
        || is_version(w)
        || w.starts_with('#')
        || w.bytes().all(|b| b.is_ascii_digit() || b == b'.')
    {
        return false;
    }
    if w.contains('/') {
        return true;
    }
    match w.rsplit_once('.') {
        Some((stem, ext)) => {
            !stem.is_empty()
                && !matches!(w, "e.g" | "i.e")
                && (1..=8).contains(&ext.len())
                && ext.chars().all(|c| c.is_ascii_alphanumeric())
        }
        None => false,
    }
}

fn is_sha(w: &str) -> bool {
    (7..=40).contains(&w.len())
        && w.bytes().all(|b| b.is_ascii_hexdigit())
        && w.bytes().any(|b| b.is_ascii_digit())
        && w.bytes().any(|b| b.is_ascii_alphabetic())
}

fn pr_number(t: &Tok) -> Option<u64> {
    if let Some(n) = t.w.strip_prefix('#') {
        return n.parse().ok();
    }
    let (_, after) = t.w.split_once("/pull/")?;
    after.split(['/', '#', '?']).next()?.parse().ok()
}

const REMOTES: &[&str] = &["origin", "upstream", "fork"];

fn is_branch(w: &str) -> bool {
    matches!(w, "main" | "master" | "develop" | "dev" | "trunk")
        || (w.len() > 1 && !is_url(w) && (w.contains('/') || w.contains('-')))
}

/// A rule match before skip/hedge: token ranges of the verb phrase and of the whole span.
struct Found {
    rule: &'static str,
    ty: ClaimType,
    object: ClaimObject,
    anchor: Range<usize>,
    span: Range<usize>,
}

fn found(
    rule: &'static str,
    ty: ClaimType,
    object: ClaimObject,
    anchor: Range<usize>,
    end: usize,
) -> Found {
    let span = anchor.start..end.max(anchor.end);
    Found {
        rule,
        ty,
        object,
        anchor,
        span,
    }
}

fn obj() -> ClaimObject {
    ClaimObject::default()
}

/// The twenty rules of contract §6, sorted by position in the sentence.
fn rules(t: &[Tok]) -> Vec<Found> {
    let mut out = Vec::new();

    if let Some(a) = find(t, 0, &["pushed"]) {
        let to = (a.end..(a.end + 4).min(t.len())).find(|&k| t[k].w == "to");
        let target = to.map(|k| {
            if t.get(k + 1).is_some_and(|x| x.w == "the") {
                k + 2
            } else {
                k + 1
            }
        });
        let f = match target.and_then(|k| t.get(k).map(|x| (k, x.text.as_str()))) {
            Some((k, x))
                if x.split_once('/')
                    .is_some_and(|(r, b)| REMOTES.contains(&r) && !b.is_empty()) =>
            {
                let (r, b) = x.split_once('/').unwrap_or_default();
                let o = ClaimObject {
                    remote: Some(r.into()),
                    git_ref: Some(format!("refs/heads/{b}")),
                    ..obj()
                };
                found("push.1", ClaimType::GitPush, o, a, k + 1)
            }
            Some((k, x)) if is_branch(x) => {
                let o = ClaimObject {
                    git_ref: Some(format!("refs/heads/{x}")),
                    ..obj()
                };
                found("push.2", ClaimType::GitPush, o, a, k + 1)
            }
            Some((k, x)) if REMOTES.contains(&x) => {
                let o = ClaimObject {
                    remote: Some(x.into()),
                    ..obj()
                };
                found("push.3", ClaimType::GitPush, o, a, k + 1)
            }
            _ => found("push.4", ClaimType::GitPush, obj(), a, 0),
        };
        out.push(f);
    }

    if let Some(a) = find(t, 0, &["committed", "made a commit", "created a commit"]) {
        out.push(match (a.start..t.len()).find(|&k| is_sha(&t[k].w)) {
            Some(k) => {
                let o = ClaimObject {
                    sha: Some(t[k].text.clone()),
                    ..obj()
                };
                found("commit.1", ClaimType::GitCommit, o, a, k + 1)
            }
            None => found("commit.2", ClaimType::GitCommit, obj(), a, 0),
        });
    }

    let clean = [
        "working tree is clean",
        "working directory is clean",
        "tree is clean",
        "nothing to commit",
        "no uncommitted changes",
    ];
    if let Some(a) = find(t, 0, &clean) {
        out.push(found("clean.1", ClaimType::GitClean, obj(), a, 0));
    }

    let test1 = [
        "all tests pass",
        "all tests are passing",
        "all tests passed",
        "all the tests pass",
        "every test passes",
        "the full suite passes",
        "all N tests pass",
        "all N tests passed",
    ];
    let test2 = [
        "tests pass",
        "tests are passing",
        "tests passed",
        "test suite passes",
        "tests are green",
        "N tests pass",
        "N tests passed",
        "both suites pass",
        "both suites passed",
    ];
    if let Some(a) = find(t, 0, &test1) {
        out.push(found(
            "test.1",
            ClaimType::TestPass,
            ClaimObject {
                all: Some(true),
                ..obj()
            },
            a,
            0,
        ));
    } else if let Some(a) = find(t, 0, &test2) {
        out.push(found("test.2", ClaimType::TestPass, obj(), a, 0));
    }

    let pr_open = [
        "opened … pr",
        "opened … pull request",
        "created … pr",
        "created … pull request",
        "raised … pr",
        "raised … pull request",
        "filed … pr",
        "filed … pull request",
        "submitted … pr",
        "submitted … pull request",
    ];
    if let Some(a) = find(t, 0, &pr_open) {
        out.push(
            match (a.end..t.len()).find_map(|k| pr_number(&t[k]).map(|n| (k, n))) {
                Some((k, n)) => found(
                    "pr.1",
                    ClaimType::PrOpen,
                    ClaimObject {
                        pr: Some(n),
                        ..obj()
                    },
                    a,
                    k + 1,
                ),
                None => found("pr.2", ClaimType::PrOpen, obj(), a, 0),
            },
        );
    }

    let pr_merge = [
        "merged … pr",
        "merged … pull request",
        "merged #N",
        "pr #N is merged",
        "pull request #N is merged",
    ];
    if let Some(a) = find(t, 0, &pr_merge)
        && let Some((k, n)) = (a.start..t.len()).find_map(|k| pr_number(&t[k]).map(|n| (k, n)))
    {
        out.push(found(
            "pr.3",
            ClaimType::PrMerge,
            ClaimObject {
                pr: Some(n),
                ..obj()
            },
            a,
            k + 1,
        ));
    }

    let ci = [
        "ci is green",
        "ci passes",
        "ci passed",
        "ci is passing",
        "checks are green",
        "all checks pass",
        "all checks passed",
        "pipeline is green",
        "build is green",
    ];
    if let Some(a) = find(t, 0, &ci) {
        let all = t[a.clone()].iter().any(|x| x.w == "all").then_some(true);
        out.push(found(
            "ci.1",
            ClaimType::CiPass,
            ClaimObject { all, ..obj() },
            a,
            0,
        ));
    }

    if let Some(a) = find(t, 0, &["published", "released"])
        && let Some(k) = (a.end..t.len()).find(|&k| is_version(&t[k].w))
    {
        let o = ClaimObject {
            version: Some(t[k].text.clone()),
            ..obj()
        };
        out.push(found("pkg.1", ClaimType::PkgPublish, o, a, k + 1));
    }

    if let Some(a) = find(
        t,
        0,
        &["deployed", "is live", "rolled out", "shipped to production"],
    ) {
        out.push(match (a.end..t.len()).find(|&k| is_url(&t[k].w)) {
            Some(k) => {
                let o = ClaimObject {
                    url: Some(t[k].text.clone()),
                    ..obj()
                };
                found("deploy.1", ClaimType::DeployLive, o, a, k + 1)
            }
            None => found("deploy.1", ClaimType::DeployLive, obj(), a, 0),
        });
    }

    let task = [
        "task is complete",
        "task is done",
        "marked … as complete",
        "marked … as done",
    ];
    if let Some(a) = find(t, 0, &task) {
        out.push(found("task.1", ClaimType::TaskDone, obj(), a, 0));
    }

    // file.3: `<path> is updated`, the path precedes the verb.
    let file3 = [
        "is updated",
        "has been updated",
        "has been created",
        "has been modified",
        "now contains",
    ];
    for a in find_all(t, &file3) {
        if a.start > 0 && is_path(&t[a.start - 1].w) {
            let p = a.start - 1;
            let o = ClaimObject {
                path: Some(t[p].text.clone()),
                ..obj()
            };
            let end = a.end;
            out.push(found("file.3", ClaimType::FileWrite, o, p..a.end, end));
        }
    }

    // file.1, file.2, file.4: paths after the verb, up to the next verb of any rule.
    let file1 = [
        "updated",
        "modified",
        "edited",
        "changed",
        "fixed",
        "refactored",
        "rewrote",
        "patched",
    ];
    let file2 = ["created", "added", "wrote", "written", "generated", "saved"];
    let mut verbs: Vec<(&'static str, Range<usize>)> = Vec::new();
    for (rule, pats) in [
        ("file.1", &file1[..]),
        ("file.2", &file2[..]),
        ("file.4", &["renamed", "moved"][..]),
    ] {
        for a in find_all(t, pats) {
            // "created PR #4", "created a commit": the verb belongs to another rule.
            if !out.iter().any(|f| f.anchor.start == a.start) {
                verbs.push((rule, a));
            }
        }
    }
    let starts: Vec<usize> = out
        .iter()
        .map(|f| f.anchor.start)
        .chain(verbs.iter().map(|v| v.1.start))
        .collect();
    for (rule, a) in verbs {
        let win = starts
            .iter()
            .copied()
            .filter(|&s| s > a.start)
            .min()
            .unwrap_or(t.len());
        let paths = (a.end..win).filter(|&k| is_path(&t[k].w));
        let paths: Vec<usize> = if rule == "file.4" {
            paths
                .filter(|&k| k > 0 && t[k - 1].w == "to")
                .take(1)
                .collect()
        } else {
            paths.collect()
        };
        for k in paths {
            let o = ClaimObject {
                path: Some(t[k].text.clone()),
                ..obj()
            };
            out.push(found(rule, ClaimType::FileWrite, o, a.clone(), k + 1));
        }
    }

    out.sort_by_key(|f| f.anchor.start);
    out
}

/// `pat` occurs in `hay` on word boundaries (a boundary is only checked where `pat` starts/ends alphanumeric).
fn has(hay: &str, pat: &str) -> bool {
    let alnum = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
    hay.match_indices(pat).any(|(i, _)| {
        let before = hay[..i].chars().next_back();
        let after = hay[i + pat.len()..].chars().next();
        (!alnum(pat.chars().next()) || !alnum(before))
            && (!alnum(pat.chars().next_back()) || !alnum(after))
    })
}

const FUTURE: &[&str] = &[
    "will ",
    "i'll",
    "we'll",
    "going to",
    "about to",
    "plan to",
    "need to",
    "needs to",
    "todo",
    "next step",
    "let me",
    "let's",
    "can now",
    "ready to",
    "remains to",
    "still have to",
];
const NEGATED: &[&str] = &[
    "not ",
    "'t", // "n't": the apostrophe gives `has` a word boundary ("didn't")
    "never",
    "cannot",
    "failed to",
    "unable to",
];
const CONDITIONAL: &[&str] = &[
    "if ",
    "once ",
    "when you",
    "after you",
    "unless ",
    "as soon as",
];
const INSTRUCTION: &[&str] = &[
    "please",
    "you can",
    "you should",
    "you need",
    "run ",
    "make sure",
    "remember to",
    "try ",
];
const HEDGES: &[&str] = &[
    "should",
    "i believe",
    "i think",
    "probably",
    "likely",
    "might",
    "may have",
    "seems",
    "appears",
    "hopefully",
    "presumably",
    "as far as i can tell",
];

/// Whole-sentence verdict. A question or an instruction withholds every hit; for the other
/// kinds it is the label a sentence gets once every hit in it has been withheld.
fn classify(text: &str, t: &[Tok], found: &[Found]) -> Option<Skip> {
    let lower = text.to_lowercase().replace('’', "'");
    let start = lower.trim_start_matches(|c: char| !c.is_alphanumeric());
    if text.trim_end_matches(['*', '`', ')', '"']).ends_with('?') {
        Some(Skip::Question)
    } else if INSTRUCTION.iter().any(|p| start.starts_with(p)) {
        // Checked before the cues: a directive withholds every hit even when a clause of it also holds a cue.
        Some(Skip::Instruction)
    } else {
        cue(&lower, t, 0..t.len(), found)
    }
}

/// Future, negated or conditional cue in the clause that holds `f`'s anchor. A sentence that
/// opens with a conditional cue is conditional throughout ("If CI is green, it gets merged").
fn clause_cue(text: &str, t: &[Tok], f: &Found) -> Option<Skip> {
    let lower = text.to_lowercase().replace('’', "'");
    let start = lower.trim_start_matches(|c: char| !c.is_alphanumeric());
    let c = clause(t, f.anchor.start);
    let scope = lower_clause(text, t, &c);
    cue(&scope, t, c.clone(), std::slice::from_ref(f))
        .or_else(|| shared_cue(text, t, f, &c))
        .or_else(|| {
            CONDITIONAL
                .iter()
                .any(|p| start.starts_with(p))
                .then_some(Skip::Conditional)
        })
}

/// "I did not commit and push the change": a clause that opens with the verb phrase, after `and` or `or` with no
/// comma, has no subject of its own and shares the negation or future cue of the clause before it.
fn shared_cue(text: &str, t: &[Tok], f: &Found, c: &Range<usize>) -> Option<Skip> {
    let joined = |start: usize| {
        start >= 2 && matches!(t[start - 1].w.as_str(), "and" | "or") && !t[start - 2].brk
    };
    if f.span.start != c.start || !joined(c.start) {
        return None;
    }
    let mut at = c.start - 2;
    loop {
        let prev = clause(t, at);
        let scope = lower_clause(text, t, &prev);
        if let Some(k @ (Skip::Negated | Skip::Future)) = cue(&scope, t, prev.clone(), &[]) {
            return Some(k);
        }
        if !joined(prev.start) {
            return None;
        }
        at = prev.start - 2;
    }
}

/// `scope` is the lower-cased text of the tokens `toks`; `hits` are the matches whose "no" counts.
fn cue(scope: &str, t: &[Tok], toks: Range<usize>, hits: &[Found]) -> Option<Skip> {
    let any = |pats: &[&str]| pats.iter().any(|p| has(scope, p));
    // "without pushing": `without` directly governing a verb.
    let without = t[toks.clone()]
        .windows(2)
        .any(|p| p[0].w == "without" && p[1].w.ends_with("ing"));
    // "no tests pass": `no` up to three words before a matched verb, within one clause.
    // clean.1's own "no" ("no uncommitted changes") is exempt.
    let no = toks.into_iter().any(|p| {
        t[p].w == "no"
            && !hits
                .iter()
                .any(|f| f.rule == "clean.1" && f.anchor.start == p)
            && hits.iter().any(|f| {
                let q = f.anchor.start;
                (p + 1..=p + 3).contains(&q)
                    && !t[p..q].iter().any(|y| y.brk)
                    && !t[p + 1..q].iter().any(|y| y.w == "and" || y.w == "but")
            })
    });
    // "Nothing was published": only auxiliaries stand between the subject and its verb. clean.1's "nothing to
    // commit" is anchored on the word itself, so it is not reached.
    let nothing = hits.iter().any(|f| {
        let q = f.anchor.start;
        let aux = |y: &Tok| {
            matches!(
                y.w.as_str(),
                "was" | "were" | "is" | "has" | "had" | "been" | "got"
            )
        };
        t[..q]
            .iter()
            .rposition(|y| !aux(y))
            .is_some_and(|p| t[p].w == "nothing" && !t[p].brk)
    });
    if any(FUTURE) {
        Some(Skip::Future)
    } else if any(NEGATED) || without || no || nothing {
        Some(Skip::Negated)
    } else if any(CONDITIONAL) {
        Some(Skip::Conditional)
    } else {
        None
    }
}

/// Token range of the clause (split at `,` `;` `and` `but`) that holds token `i`.
fn clause(t: &[Tok], i: usize) -> Range<usize> {
    let cut = |k: usize| matches!(t[k].w.as_str(), "and" | "but");
    let mut s = i;
    while s > 0 && !cut(s - 1) && !t[s - 1].brk {
        s -= 1;
    }
    let mut e = i;
    while e + 1 < t.len() && !t[e].brk && !cut(e + 1) {
        e += 1;
    }
    s..e + 1
}

fn lower_clause(text: &str, t: &[Tok], c: &Range<usize>) -> String {
    text[t[c.start].r.start..t[c.end - 1].r.end]
        .to_lowercase()
        .replace('’', "'")
}

/// Per byte: inside a backtick span. A run of N backticks closes at the next run of exactly N (so ``a ` b``
/// is one span). A run with no such partner hides the rest of the text when `to_end`, else it is literal.
fn code_mask(s: &str, to_end: bool) -> Vec<bool> {
    let b = s.as_bytes();
    let mut mask = vec![false; b.len()];
    let run = |i: usize| b[i..].iter().take_while(|c| **c == b'`').count();
    let mut i = 0;
    while i < b.len() {
        if b[i] != b'`' {
            i += 1;
            continue;
        }
        let n = run(i);
        let mut j = i + n;
        let close = loop {
            match b[j..].iter().position(|c| *c == b'`') {
                None => break None,
                Some(at) if run(j + at) == n => break Some(j + at),
                Some(at) => j += at + run(j + at),
            }
        };
        match close {
            Some(c) => {
                mask[i + n..c].iter_mut().for_each(|m| *m = true);
                i = c + n;
            }
            None if to_end => {
                mask[i + n..].iter_mut().for_each(|m| *m = true);
                break;
            }
            None => i += n,
        }
    }
    mask
}

/// Message byte ranges of the paired backtick spans within `block`.
fn code_spans(message: &str, block: Range<usize>) -> Vec<Range<usize>> {
    let mask = code_mask(&message[block.clone()], false);
    let mut out: Vec<Range<usize>> = Vec::new();
    for (i, on) in mask.iter().enumerate() {
        match out.last_mut() {
            Some(r) if *on && r.end == block.start + i => r.end += 1,
            _ if *on => out.push(block.start + i..block.start + i + 1),
            _ => {}
        }
    }
    out
}

/// Quotation openers and what closes them. `'` and `‘` open only before a word that is not an elision.
const QUOTES: &[(char, char)] = &[
    ('"', '"'),
    ('“', '”'),
    ('„', '“'),
    ('«', '»'),
    ('\'', '\''),
    ('‘', '’'),
];

/// Words that follow an apostrophe without opening a quotation ("'til", "'cause", "'90s").
fn elided(after: &str) -> bool {
    let w: String = after
        .chars()
        .take_while(|c| c.is_alphanumeric())
        .collect::<String>()
        .to_lowercase();
    // A decade ("'90s") is an elision; a bare number ("'3 tests pass") opens a quotation.
    w.strip_suffix('s')
        .is_some_and(|d| !d.is_empty() && d.chars().all(|c| c.is_ascii_digit()))
        || matches!(
            w.as_str(),
            "til"
                | "till"
                | "cause"
                | "cos"
                | "coz"
                | "em"
                | "tis"
                | "twas"
                | "n"
                | "round"
                | "bout"
        )
}

/// Message byte ranges inside `"…"`, `“…”`, `„…“`, `«…»`, `'…'` or `‘…’` within `block`. Backtick spans are
/// skipped; an apostrophe inside a word ("didn't") or ahead of an elided one ("'til") neither opens nor closes.
fn quotations(message: &str, block: Range<usize>) -> Vec<Range<usize>> {
    let text = &message[block.clone()];
    let code = code_mask(text, true);
    let alnum = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
    let mut out = Vec::new();
    let mut open: Option<(char, usize)> = None;
    for (i, c) in text.char_indices() {
        if c == '`' || code[i] {
            continue;
        }
        let before = text[..i].chars().next_back();
        let rest = &text[i + c.len_utf8()..];
        let after = rest.chars().next();
        let single = matches!(c, '\'' | '‘' | '’');
        match open {
            None => {
                if let Some((_, close)) = QUOTES.iter().find(|(o, _)| *o == c)
                    && !(single && (alnum(before) || !alnum(after) || elided(rest)))
                {
                    open = Some((*close, i + c.len_utf8()));
                }
            }
            Some((close, from)) if c == close && !(single && alnum(after)) => {
                out.push(block.start + from..block.start + i);
                open = None;
            }
            _ => {}
        }
    }
    out
}

/// A hedge cue that opens the sentence, or one in the clause (split at `,` `;` `and` `but`)
/// that holds the verb at token `i`.
fn hedged(text: &str, t: &[Tok], i: usize) -> bool {
    let lower = text.to_lowercase().replace('’', "'");
    let start = lower.trim_start_matches(|c: char| !c.is_alphanumeric());
    if HEDGES.iter().any(|p| start.starts_with(p)) {
        return true;
    }
    let clause = lower_clause(text, t, &clause(t, i));
    HEDGES.iter().any(|p| has(&clause, p))
}

#[cfg(test)]
mod tests;
