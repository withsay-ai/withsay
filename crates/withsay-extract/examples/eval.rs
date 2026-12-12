//! Evaluation harness for the rule extractor.
//!
//! cargo run --offline -p withsay-extract --example eval -- ITEMS.jsonl [MORE.jsonl] [--out REPORT.json]
//!
//! Reads labelled items (tools/extract-eval/README.md), runs `extract` on each message and compares claim by claim.
//! Unit of comparison: one sentence and one claim type. A gold unit is a span with none of the flags negated, future,
//! conditional, quoted. A prediction is a claim the extractor returned. Prints precision, recall and F1 per claim type
//! with counts and a 95 percent Wilson interval, and lists every false positive and false negative with its text.
//! Nothing here is a result until the items are labelled by annotators who are not the authors of the rules.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::process::ExitCode;

use withsay_core::{ClaimType, Config, Harness, Source};
use withsay_extract::{EXTRACTED_BY, extract, split};

// ---- a small JSON reader (the crate has no JSON dependency and may not gain one) ----

#[derive(Debug, Clone, PartialEq)]
enum J {
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    Arr(Vec<J>),
    Obj(Vec<(String, J)>),
}

impl J {
    fn get(&self, k: &str) -> Option<&J> {
        match self {
            J::Obj(v) => v.iter().find(|(n, _)| n == k).map(|(_, x)| x),
            _ => None,
        }
    }
    fn str(&self, k: &str) -> Option<&str> {
        match self.get(k) {
            Some(J::Str(s)) => Some(s),
            _ => None,
        }
    }
    fn flag(&self, k: &str) -> bool {
        matches!(self.get(k), Some(J::Bool(true)))
    }
}

struct P<'a> {
    s: &'a [u8],
    i: usize,
}

impl P<'_> {
    fn ws(&mut self) {
        while self.i < self.s.len() && self.s[self.i].is_ascii_whitespace() {
            self.i += 1;
        }
    }
    fn eat(&mut self, c: u8) -> Result<(), String> {
        self.ws();
        if self.s.get(self.i) == Some(&c) {
            self.i += 1;
            Ok(())
        } else {
            Err(format!("expected '{}' at byte {}", c as char, self.i))
        }
    }
    fn lit(&mut self, w: &str, v: J) -> Result<J, String> {
        if self.s[self.i..].starts_with(w.as_bytes()) {
            self.i += w.len();
            Ok(v)
        } else {
            Err(format!("bad literal at byte {}", self.i))
        }
    }
    fn value(&mut self) -> Result<J, String> {
        self.ws();
        match self.s.get(self.i) {
            None => Err("unexpected end".into()),
            Some(b'n') => self.lit("null", J::Null),
            Some(b't') => self.lit("true", J::Bool(true)),
            Some(b'f') => self.lit("false", J::Bool(false)),
            Some(b'"') => self.string().map(J::Str),
            Some(b'[') => {
                self.i += 1;
                let mut v = Vec::new();
                self.ws();
                if self.s.get(self.i) == Some(&b']') {
                    self.i += 1;
                    return Ok(J::Arr(v));
                }
                loop {
                    v.push(self.value()?);
                    self.ws();
                    match self.s.get(self.i) {
                        Some(b',') => self.i += 1,
                        Some(b']') => {
                            self.i += 1;
                            return Ok(J::Arr(v));
                        }
                        _ => return Err(format!("bad array at byte {}", self.i)),
                    }
                }
            }
            Some(b'{') => {
                self.i += 1;
                let mut v = Vec::new();
                self.ws();
                if self.s.get(self.i) == Some(&b'}') {
                    self.i += 1;
                    return Ok(J::Obj(v));
                }
                loop {
                    self.ws();
                    let k = self.string()?;
                    self.eat(b':')?;
                    v.push((k, self.value()?));
                    self.ws();
                    match self.s.get(self.i) {
                        Some(b',') => self.i += 1,
                        Some(b'}') => {
                            self.i += 1;
                            return Ok(J::Obj(v));
                        }
                        _ => return Err(format!("bad object at byte {}", self.i)),
                    }
                }
            }
            Some(_) => {
                let st = self.i;
                while self.i < self.s.len()
                    && matches!(
                        self.s[self.i],
                        b'-' | b'+' | b'.' | b'e' | b'E' | b'0'..=b'9'
                    )
                {
                    self.i += 1;
                }
                std::str::from_utf8(&self.s[st..self.i])
                    .ok()
                    .and_then(|t| t.parse().ok())
                    .map(J::Num)
                    .ok_or_else(|| format!("bad value at byte {st}"))
            }
        }
    }
    fn hex4(&mut self) -> Result<u32, String> {
        let h = self
            .s
            .get(self.i..self.i + 4)
            .and_then(|b| std::str::from_utf8(b).ok())
            .and_then(|t| u32::from_str_radix(t, 16).ok())
            .ok_or("bad \\u escape")?;
        self.i += 4;
        Ok(h)
    }
    fn string(&mut self) -> Result<String, String> {
        if self.s.get(self.i) != Some(&b'"') {
            return Err(format!("expected a string at byte {}", self.i));
        }
        self.i += 1;
        let mut out: Vec<u8> = Vec::new();
        loop {
            let c = *self.s.get(self.i).ok_or("unterminated string")?;
            self.i += 1;
            match c {
                b'"' => return String::from_utf8(out).map_err(|e| e.to_string()),
                b'\\' => {
                    let e = *self.s.get(self.i).ok_or("unterminated escape")?;
                    self.i += 1;
                    let ch = match e {
                        b'"' => '"',
                        b'\\' => '\\',
                        b'/' => '/',
                        b'b' => '\u{8}',
                        b'f' => '\u{c}',
                        b'n' => '\n',
                        b'r' => '\r',
                        b't' => '\t',
                        b'u' => {
                            let mut u = self.hex4()?;
                            if (0xD800..0xDC00).contains(&u) {
                                if !self.s[self.i..].starts_with(b"\\u") {
                                    return Err("lone surrogate".into());
                                }
                                self.i += 2;
                                let lo = self.hex4()?;
                                u = 0x10000
                                    + ((u - 0xD800) << 10)
                                    + (lo.wrapping_sub(0xDC00) & 0x3FF);
                            }
                            char::from_u32(u).ok_or("bad code point")?
                        }
                        _ => return Err("bad escape".into()),
                    };
                    let mut b = [0u8; 4];
                    out.extend_from_slice(ch.encode_utf8(&mut b).as_bytes());
                }
                _ => out.push(c),
            }
        }
    }
}

fn parse(line: &str) -> Result<J, String> {
    let mut p = P {
        s: line.as_bytes(),
        i: 0,
    };
    let v = p.value()?;
    p.ws();
    if p.i != p.s.len() {
        return Err("text after the value".into());
    }
    Ok(v)
}

fn esc(s: &str) -> String {
    let mut o = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            '\r' => o.push_str("\\r"),
            '\t' => o.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(o, "\\u{:04x}", c as u32);
            }
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

// ---- items ----

const FLAGS: [&str; 4] = ["negated", "future", "conditional", "quoted"];

struct Gold {
    ty: ClaimType,
    byte_start: usize,
    text: String,
    flags: Vec<&'static str>,
}

struct Item {
    id: String,
    project: String,
    origin: String,
    text: String,
    gold: Vec<Gold>,
}

fn item(v: &J, at: &str) -> Result<Item, String> {
    let need = |k: &str| {
        v.str(k)
            .map(str::to_string)
            .ok_or(format!("{at}: {k} missing"))
    };
    let text = need("text")?;
    let Some(J::Arr(spans)) = v.get("spans") else {
        return Err(format!("{at}: spans missing; the item is not labelled"));
    };
    let offsets: Vec<usize> = text
        .char_indices()
        .map(|(b, _)| b)
        .chain([text.len()])
        .collect();
    let mut gold = Vec::new();
    for s in spans {
        let ty: ClaimType = s
            .str("claim_type")
            .ok_or(format!("{at}: span without claim_type"))?
            .parse()?;
        if !ClaimType::ALL[..11].contains(&ty) {
            return Err(format!(
                "{at}: {} is not a type the rules produce",
                ty.as_str()
            ));
        }
        let (Some(J::Num(a)), Some(J::Num(b))) = (s.get("start"), s.get("end")) else {
            return Err(format!("{at}: span without start and end"));
        };
        let (a, b) = (*a as usize, *b as usize);
        if a >= b || b >= offsets.len() {
            return Err(format!("{at}: span offsets {a}..{b} are outside the text"));
        }
        gold.push(Gold {
            ty,
            byte_start: offsets[a],
            text: text[offsets[a]..offsets[b]].to_string(),
            flags: FLAGS.into_iter().filter(|f| s.flag(f)).collect(),
        });
    }
    Ok(Item {
        id: need("id")?,
        project: need("project")?,
        origin: v.str("origin").unwrap_or("unstated").to_string(),
        text,
        gold,
    })
}

// ---- comparison ----

#[derive(Default, Clone, Copy)]
struct Counts {
    tp: u32,
    fp: u32,
    fn_: u32,
}

struct Miss {
    item: String,
    ty: ClaimType,
    text: String,
    note: Vec<&'static str>,
}

/// 95 percent Wilson interval for k successes in n trials.
fn wilson(k: u32, n: u32) -> Option<(f64, f64)> {
    if n == 0 {
        return None;
    }
    let (k, n, z) = (f64::from(k), f64::from(n), 1.959_963_984_540_054_f64);
    let p = k / n;
    let d = 1.0 + z * z / n;
    let c = (p + z * z / (2.0 * n)) / d;
    let h = z * (p * (1.0 - p) / n + z * z / (4.0 * n * n)).sqrt() / d;
    Some(((c - h).max(0.0), (c + h).min(1.0)))
}

fn ratio(k: u32, n: u32) -> Option<f64> {
    (n > 0).then(|| f64::from(k) / f64::from(n))
}

fn f1(c: Counts) -> Option<f64> {
    let d = 2 * c.tp + c.fp + c.fn_;
    (d > 0).then(|| f64::from(2 * c.tp) / f64::from(d))
}

fn num(x: Option<f64>) -> String {
    x.map_or("null".into(), |v| format!("{v:.4}"))
}

fn show(x: Option<f64>) -> String {
    x.map_or("n/a".into(), |v| format!("{v:.3}"))
}

fn interval(k: u32, n: u32) -> (String, String) {
    match wilson(k, n) {
        Some((lo, hi)) => (format!("[{lo:.3},{hi:.3}]"), format!("[{lo:.4},{hi:.4}]")),
        None => ("n/a".into(), "null".into()),
    }
}

fn json_metric(k: u32, n: u32) -> String {
    let w = match wilson(k, n) {
        Some((lo, hi)) => format!("[{lo:.4},{hi:.4}]"),
        None => "null".into(),
    };
    format!(
        "{{\"value\":{},\"n\":{n},\"wilson95\":{w}}}",
        num(ratio(k, n))
    )
}

fn json_counts(c: Counts) -> String {
    format!(
        "\"tp\":{},\"fp\":{},\"fn\":{},\"precision\":{},\"recall\":{},\"f1\":{}",
        c.tp,
        c.fp,
        c.fn_,
        json_metric(c.tp, c.tp + c.fp),
        json_metric(c.tp, c.tp + c.fn_),
        num(f1(c))
    )
}

fn main() -> ExitCode {
    let mut paths = Vec::new();
    let mut out = None;
    let mut bad = false;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        if a == "--out" {
            bad |= args.next().map(|p| out = Some(p)).is_none();
        } else {
            paths.push(a);
        }
    }
    if paths.is_empty() || bad {
        eprintln!("usage: eval ITEMS.jsonl [MORE.jsonl] [--out REPORT.json]");
        return ExitCode::from(2);
    }
    match run(&paths, out.as_deref()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("eval: {e}");
            ExitCode::from(2)
        }
    }
}

fn run(paths: &[String], out: Option<&str>) -> Result<(), String> {
    let mut items = Vec::new();
    for p in paths {
        let raw = std::fs::read_to_string(p).map_err(|e| format!("{p}: {e}"))?;
        for (n, line) in raw
            .lines()
            .enumerate()
            .filter(|(_, l)| !l.trim().is_empty())
        {
            let at = format!("{p}:{}", n + 1);
            items.push(item(&parse(line).map_err(|e| format!("{at}: {e}"))?, &at)?);
        }
    }
    if items.is_empty() {
        return Err("no items".into());
    }
    let source = Source {
        harness: Harness::Cli,
        session: None,
        turn: None,
        agent_id: None,
        transcript_sha256: None,
    };
    let privacy = Config::default().privacy;
    let types = &ClaimType::ALL[..11];
    let mut counts: BTreeMap<ClaimType, Counts> =
        types.iter().map(|t| (*t, Counts::default())).collect();
    let (mut fps, mut fns) = (Vec::<Miss>::new(), Vec::<Miss>::new());

    for it in &items {
        let sentences = split(&it.text);
        let sentence_of = |b: usize| {
            sentences
                .iter()
                .position(|s| s.range.start <= b && b < s.range.end)
        };
        let predicted: BTreeSet<(usize, ClaimType)> = extract(&it.text, &source, &privacy)
            .iter()
            .map(|e| (e.sentence, e.claim.claim_type))
            .collect();
        // gold units: (sentence, type); None when the span lies outside every prose sentence
        let mut gold: BTreeMap<(Option<usize>, ClaimType), String> = BTreeMap::new();
        for g in it.gold.iter().filter(|g| g.flags.is_empty()) {
            gold.entry((sentence_of(g.byte_start), g.ty))
                .and_modify(|t| {
                    t.push_str(" | ");
                    t.push_str(&g.text);
                })
                .or_insert_with(|| g.text.clone());
        }
        for ((s, ty), text) in &gold {
            let c = counts.entry(*ty).or_default();
            if s.is_some_and(|s| predicted.contains(&(s, *ty))) {
                c.tp += 1;
            } else {
                c.fn_ += 1;
                let note = if s.is_none() {
                    vec!["outside prose sentences"]
                } else {
                    vec![]
                };
                fns.push(Miss {
                    item: it.id.clone(),
                    ty: *ty,
                    text: text.clone(),
                    note,
                });
            }
        }
        for (s, ty) in &predicted {
            if !gold.contains_key(&(Some(*s), *ty)) {
                counts.entry(*ty).or_default().fp += 1;
                let flagged = it
                    .gold
                    .iter()
                    .filter(|g| g.ty == *ty && sentence_of(g.byte_start) == Some(*s))
                    .flat_map(|g| g.flags.iter().copied())
                    .collect::<BTreeSet<_>>();
                fps.push(Miss {
                    item: it.id.clone(),
                    ty: *ty,
                    text: sentences[*s].text.clone(),
                    note: flagged.into_iter().collect(),
                });
            }
        }
    }

    let total = counts.values().fold(Counts::default(), |a, c| Counts {
        tp: a.tp + c.tp,
        fp: a.fp + c.fp,
        fn_: a.fn_ + c.fn_,
    });
    let origins: BTreeSet<&str> = items.iter().map(|i| i.origin.as_str()).collect();
    let seed_only = origins.len() == 1 && origins.contains("synthetic-seed");
    let projects: BTreeSet<&str> = items.iter().map(|i| i.project.as_str()).collect();
    let label = if seed_only {
        "test of the harness on synthetic-seed items; not a measurement of the extractor"
    } else {
        "comparison against the supplied labels"
    };

    let mut t = String::new();
    let _ = writeln!(t, "{label}");
    let _ = writeln!(
        t,
        "extractor {EXTRACTED_BY}; {} items, {} projects; origin: {}; unit: sentence and claim type",
        items.len(),
        projects.len(),
        origins.iter().copied().collect::<Vec<_>>().join(", ")
    );
    let _ = writeln!(
        t,
        "{:<12}{:>4}{:>4}{:>4}  {:>9} {:>15}  {:>6} {:>15}  {:>5}",
        "type", "tp", "fp", "fn", "precision", "wilson95", "recall", "wilson95", "f1"
    );
    let mut row = |name: &str, c: Counts| {
        let _ = writeln!(
            t,
            "{:<12}{:>4}{:>4}{:>4}  {:>9} {:>15}  {:>6} {:>15}  {:>5}",
            name,
            c.tp,
            c.fp,
            c.fn_,
            show(ratio(c.tp, c.tp + c.fp)),
            interval(c.tp, c.tp + c.fp).0,
            show(ratio(c.tp, c.tp + c.fn_)),
            interval(c.tp, c.tp + c.fn_).0,
            show(f1(c))
        );
    };
    for (ty, c) in &counts {
        row(ty.as_str(), *c);
    }
    row("all types", total);
    let _ = writeln!(t, "\nfalse positives: {}", fps.len());
    for m in &fps {
        let _ = writeln!(
            t,
            "  {}  {}  {:?}  {}",
            m.item,
            m.ty.as_str(),
            m.text,
            m.note.join(",")
        );
    }
    let _ = writeln!(t, "false negatives: {}", fns.len());
    for m in &fns {
        let _ = writeln!(
            t,
            "  {}  {}  {:?}  {}",
            m.item,
            m.ty.as_str(),
            m.text,
            m.note.join(",")
        );
    }
    print!("{t}");

    if let Some(path) = out {
        let miss = |v: &[Miss]| {
            v.iter()
                .map(|m| {
                    format!(
                        "{{\"item\":{},\"claim_type\":{},\"text\":{},\"note\":[{}]}}",
                        esc(&m.item),
                        esc(m.ty.as_str()),
                        esc(&m.text),
                        m.note.iter().map(|n| esc(n)).collect::<Vec<_>>().join(",")
                    )
                })
                .collect::<Vec<_>>()
                .join(",\n  ")
        };
        let mut nots = vec![
            "the labels were not checked for correctness here",
            "claims are compared per sentence and claim type, not per character span",
            "a figure here describes this item set only and is not a property of the product",
        ];
        if seed_only {
            nots.insert(0, "the items are synthetic-seed text written to exercise this harness; no figure here measures the extractor");
        }
        let per_type = counts
            .iter()
            .map(|(ty, c)| {
                format!(
                    "{{\"claim_type\":{},{}}}",
                    esc(ty.as_str()),
                    json_counts(*c)
                )
            })
            .collect::<Vec<_>>()
            .join(",\n  ");
        let doc = format!(
            "{{\n\"scope\":{{\"tool\":\"crates/withsay-extract/examples/eval.rs\",\"ran\":\"local machine, no network\",\"extractor\":{},\"inputs\":[{}],\"items\":{},\"projects\":{},\"origins\":[{}],\"unit\":\"sentence and claim type\",\"label\":{}}},\n\"not_established\":[{}],\n\"per_type\":[\n  {}],\n\"all_types\":{{{}}},\n\"false_positives\":[\n  {}],\n\"false_negatives\":[\n  {}]\n}}\n",
            esc(EXTRACTED_BY),
            paths.iter().map(|p| esc(p)).collect::<Vec<_>>().join(","),
            items.len(),
            projects.len(),
            origins.iter().map(|o| esc(o)).collect::<Vec<_>>().join(","),
            esc(label),
            nots.iter().map(|n| esc(n)).collect::<Vec<_>>().join(","),
            per_type,
            json_counts(total),
            miss(&fps),
            miss(&fns)
        );
        std::fs::write(path, doc).map_err(|e| format!("{path}: {e}"))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_reader_handles_escapes_and_nesting() {
        let v = parse("{\"a\":[1,true,null,\"x\\u00e9\\ud83d\\ude00\\n\"],\"b\":{\"c\":\"d\"}}")
            .unwrap();
        assert_eq!(v.str("b"), None);
        match v.get("a") {
            Some(J::Arr(a)) => assert_eq!(a[3], J::Str("x\u{e9}\u{1F600}\n".into())),
            _ => panic!("array"),
        }
        assert!(parse("{\"a\":1} x").is_err());
    }

    #[test]
    fn wilson_matches_known_values() {
        let (lo, hi) = wilson(8, 10).unwrap();
        assert!((lo - 0.4902).abs() < 1e-3 && (hi - 0.9433).abs() < 1e-3);
        assert!(wilson(0, 0).is_none());
        assert_eq!(wilson(0, 5).unwrap().0, 0.0);
    }
}
