//! `revoke::fold`, kept with each word's byte span in the original text (§8).

/// One folded word and where it sits in the text it came from, in bytes.
pub(crate) struct Word {
    pub text: String,
    pub start: usize,
    pub end: usize,
}

/// The words of `withsay_tier0::revoke::fold(s)`, each with its span in `s`. Joined by one space they equal that fold.
pub(crate) fn words(s: &str) -> Vec<Word> {
    let lowered: Vec<char> = s.to_lowercase().chars().collect();
    // A char may lower-case to several; they all map back to the one source char's span.
    let mut spans: Vec<(usize, usize)> = Vec::with_capacity(lowered.len());
    for (b, c) in s.char_indices() {
        for _ in 0..c.to_lowercase().count() {
            spans.push((b, b + c.len_utf8()));
        }
    }
    let span = |i: usize| spans.get(i).or(spans.last()).copied().unwrap_or((0, 0));
    let mut out = Vec::new();
    let mut cur: Option<Word> = None;
    let mut gap = false;
    for (i, &c) in lowered.iter().enumerate() {
        let in_number = matches!(c, '.' | ',')
            && i > 0
            && lowered[i - 1].is_ascii_digit()
            && lowered.get(i + 1).is_some_and(|n| n.is_ascii_digit());
        if c.is_alphanumeric() || in_number {
            let (b, e) = span(i);
            if gap {
                out.extend(cur.take());
            }
            gap = false;
            match &mut cur {
                Some(w) => {
                    w.text.push(c);
                    w.end = e;
                }
                None => {
                    cur = Some(Word {
                        text: c.to_string(),
                        start: b,
                        end: e,
                    })
                }
            }
        } else {
            gap = true;
        }
    }
    out.extend(cur);
    out
}

/// Where each folded marker occurs in `text` by the guard's own word split: (marker index, byte span). Every copy
/// the guard and `verify` match is here, whatever punctuation sits between its words.
pub fn marker_spans(text: &str, folded: &[String]) -> Vec<(u32, [u64; 2])> {
    let ws = words(text);
    let mut out = Vec::new();
    for (i, f) in folded.iter().enumerate() {
        let mw: Vec<&str> = f.split(' ').filter(|w| !w.is_empty()).collect();
        if mw.is_empty() || ws.len() < mw.len() {
            continue;
        }
        for win in ws.windows(mw.len()) {
            if win.iter().zip(&mw).all(|(a, b)| a.text == *b) {
                out.push((
                    i as u32,
                    [win[0].start as u64, win[mw.len() - 1].end as u64],
                ));
            }
        }
    }
    out.sort();
    out
}

/// `needle` occurs in `hay` at word boundaries; both are already folded.
pub(crate) fn contains_words(hay: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return false;
    }
    let b = hay.as_bytes();
    hay.match_indices(needle).any(|(i, m)| {
        (i == 0 || b[i - 1] == b' ') && (i + m.len() == b.len() || b[i + m.len()] == b' ')
    })
}
