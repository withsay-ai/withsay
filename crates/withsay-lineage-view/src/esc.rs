//! The only three sinks for ledger text (design L15). Nothing else writes ledger text into a page.

fn hazard(c: char) -> bool {
    c.is_control()
        || matches!(
            c as u32,
            0x180E | 0x200B..=0x200F | 0x2028..=0x202E | 0x2060..=0x2064 | 0x2066..=0x2069 | 0xFEFF
        )
}

fn push(out: &mut String, c: char) {
    match c {
        '&' => out.push_str("&amp;"),
        '<' => out.push_str("&lt;"),
        '>' => out.push_str("&gt;"),
        '"' => out.push_str("&quot;"),
        '\'' => out.push_str("&#39;"),
        '\t' => out.push_str("&#9;"),
        '\n' => out.push_str("&#10;"),
        '\r' => out.push_str("&#13;"),
        // Invisible or control characters are made visible; a numeric reference would be invalid XML for NUL.
        c if hazard(c) => out.push_str(&format!("\\u{{{:X}}}", c as u32)),
        c => out.push(c),
    }
}

/// Text nodes (HTML and SVG).
pub fn text(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    s.chars().for_each(|c| push(&mut out, c));
    out
}

/// Attribute values (always written inside double quotes).
pub fn attr(s: &str) -> String {
    text(s)
}

fn island_fix(json: &str) -> String {
    let mut out = String::with_capacity(json.len() + 16);
    for c in json.chars() {
        match c {
            '<' => out.push_str("\\u003c"),
            '>' => out.push_str("\\u003e"),
            '&' => out.push_str("\\u0026"),
            '\u{2028}' => out.push_str("\\u2028"),
            '\u{2029}' => out.push_str("\\u2029"),
            c => out.push(c),
        }
    }
    out
}

/// The JSON island: compact JSON with `<`, `>`, `&`, U+2028 and U+2029 written as `\uXXXX`.
pub fn json_island(doc: &withsay_lineage::Doc) -> String {
    island_fix(&serde_json::to_string(doc).expect("Doc serialises"))
}

/// One string as it appears inside the island (with its quotes).
pub fn json_str(s: &str) -> String {
    island_fix(&serde_json::to_string(s).expect("string serialises"))
}

/// Cut to `n` characters with a single ellipsis; the cut depends on length only.
pub fn cut(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        let mut t: String = s.chars().take(n.saturating_sub(1)).collect();
        t.push('…');
        t
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_dangerous_comes_out_raw() {
        let nasty = "<>&\"'\u{2028}\u{2029}\0\u{202E}\u{200B}\n";
        for f in [text, attr] {
            let o = f(nasty);
            for bad in [
                '<', '>', '"', '\'', '\u{2028}', '\u{2029}', '\0', '\u{202E}', '\u{200B}', '\n',
            ] {
                assert!(!o.contains(bad), "{bad:?} raw in {o}");
            }
            assert!(o.contains("&lt;") && o.contains("\\u{0}") && o.contains("\\u{2028}"));
        }
        let j = json_str(nasty);
        for bad in ['<', '>', '&', '\u{2028}', '\u{2029}', '\0'] {
            assert!(!j.contains(bad), "{bad:?} raw in {j}");
        }
        assert_eq!(cut("abcdef", 4), "abc…");
        assert_eq!(cut("abc", 4), "abc");
    }
}
