use crate::{Privacy, sha256_hex};
use std::ops::Range;

/// The one normalisation used for claim hashes and for trace.
pub fn normalise(text: &str) -> String {
    // 1. Block markers per line.
    let stripped: Vec<&str> = text.lines().map(strip_block_markers).collect();
    // 2. Links and images.
    let linked = unlink(&stripped.join("\n"));
    // 3. Emphasis and code marks.
    let chars: Vec<char> = linked
        .chars()
        .filter(|c| !matches!(c, '*' | '`' | '~'))
        .collect();
    let alnum = |i: Option<usize>| {
        i.and_then(|i| chars.get(i))
            .is_some_and(|c| c.is_alphanumeric())
    };
    let marked: String = chars
        .iter()
        .enumerate()
        .filter(|&(i, &c)| c != '_' || (alnum(i.checked_sub(1)) && alnum(Some(i + 1))))
        .map(|(_, c)| c)
        .collect();
    // 4-6. Lower-case, collapse whitespace, trim punctuation.
    let lower = marked.to_lowercase();
    let collapsed = lower.split_whitespace().collect::<Vec<_>>().join(" ");
    collapsed
        .trim_matches(|c| ". ,;:!?\"'()".contains(c))
        .to_string()
}

fn strip_block_markers(line: &str) -> &str {
    let mut s = line.trim_start();
    loop {
        let before = s.len();
        let hashes = s.bytes().take_while(|&b| b == b'#').count();
        if (1..=6).contains(&hashes) && s[hashes..].starts_with(' ') {
            s = &s[hashes + 1..];
        } else if let Some(rest) = s.strip_prefix('>') {
            s = rest.strip_prefix(' ').unwrap_or(rest);
        } else if let Some(rest) = ["- ", "* ", "+ ", "[ ] ", "[x] ", "[X] "]
            .iter()
            .find_map(|m| s.strip_prefix(m))
        {
            s = rest;
        } else {
            let digits = s.bytes().take_while(u8::is_ascii_digit).count();
            let rest = &s[digits..];
            if digits > 0 && (rest.starts_with(". ") || rest.starts_with(") ")) {
                s = &rest[2..];
            }
        }
        if s.len() == before {
            return s;
        }
    }
}

/// `[text](url)` → `text`, `![alt](url)` → `alt`. No nesting.
fn unlink(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(open) = rest.find('[') {
        let link = rest[open + 1..].find(']').and_then(|close| {
            let after = &rest[open + 1 + close + 1..];
            let end = after.strip_prefix('(')?.find(')')?;
            Some((close, open + 1 + close + 1 + 1 + end + 1))
        });
        match link {
            Some((close, end)) => {
                let head = &rest[..open];
                out.push_str(head.strip_suffix('!').unwrap_or(head));
                out.push_str(&rest[open + 1..open + 1 + close]);
                rest = &rest[end..];
            }
            None => {
                out.push_str(&rest[..=open]);
                rest = &rest[open + 1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// Byte ranges of sentences in plain prose (no Markdown awareness).
pub fn sentences(text: &str) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut in_code = false;
    let mut push = |start: usize, end: usize| {
        let piece = &text[start..end];
        let lead = piece.len() - piece.trim_start().len();
        let trimmed = piece.trim();
        if !trimmed.is_empty() {
            out.push(start + lead..start + lead + trimmed.len());
        }
    };
    let mut iter = text.char_indices().peekable();
    while let Some((i, c)) = iter.next() {
        match c {
            '`' => in_code = !in_code,
            '\n' => {
                push(start, i);
                start = i + 1;
                in_code = false;
            }
            '.' | '!' | '?' if !in_code && iter.peek().is_none_or(|(_, n)| n.is_whitespace()) => {
                push(start, i + 1);
                start = i + 1;
            }
            _ => {}
        }
    }
    push(start, text.len());
    out
}

/// Excerpt policy: returns "sha256:<text_sha256>" when `!privacy.store_excerpts`
/// or when a secret/email pattern matches; else the span cut to `excerpt_max` chars.
pub fn redact_excerpt(span: &str, privacy: &Privacy) -> String {
    let on = |name: &str| privacy.redact.iter().any(|r| r == name);
    let hit = span
        .split_whitespace()
        .any(|t| (on("secrets") && is_secret(t)) || (on("emails") && is_email(t)));
    if !privacy.store_excerpts || hit {
        format!("sha256:{}", sha256_hex(normalise(span).as_bytes()))
    } else {
        span.chars().take(privacy.excerpt_max).collect()
    }
}

fn is_secret(t: &str) -> bool {
    const PREFIXES: [&str; 8] = [
        "sk-",
        "ghp_",
        "gho_",
        "github_pat_",
        "xoxb-",
        "xoxp-",
        "AKIA",
        "-----BEGIN",
    ];
    PREFIXES.iter().any(|p| t.starts_with(p))
        || (t.len() >= 32
            && t.chars()
                .all(|c| c.is_ascii_alphanumeric() || "+/=_-".contains(c))
            && t.chars().any(|c| c.is_ascii_digit())
            && t.chars().any(|c| c.is_ascii_alphabetic()))
}

fn is_email(t: &str) -> bool {
    t.find('@').is_some_and(|at| t[at..].contains('.'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalise_vectors() {
        for (input, output, hash) in [
            (
                "**Pushed** to `origin/main`.",
                "pushed to origin/main",
                "a0f4fb75c3e9505702b3eec50e237b73c60115bdedd2601f8d646f0e7b9316c6",
            ),
            (
                "- [x] All  tests\n   pass!",
                "all tests pass",
                "8d7c8b8624b364223b821f3cd9c4d6ba030ef9621c7d1aac046ca8a1b91315c1",
            ),
            (
                "~~Updated~~ [config](./c.toml) in _my_file_",
                "updated config in my_file",
                "d3038767d2b8d2bb732aad1f449361c62d3a23ac0252722e0d151d34c9e812b1",
            ),
        ] {
            let n = normalise(input);
            assert_eq!(n, output);
            assert_eq!(sha256_hex(n.as_bytes()), hash);
        }
    }

    #[test]
    fn normalise_markers_and_links() {
        assert_eq!(normalise("## > 1. Done"), "done");
        assert_eq!(normalise("3) step"), "step");
        assert_eq!(normalise("#hashtag stays"), "#hashtag stays");
        assert_eq!(
            normalise("see ![a pic](x.png) and [b]"),
            "see a pic and [b]"
        );
        assert_eq!(normalise("[no link] (x)"), "[no link] (x");
        assert_eq!(normalise("ÄB\t\u{a0} c"), "äb c");
    }

    #[test]
    fn sentence_split() {
        let t = "Updated config.toml to v0.3.1. Pushed!  Ran `a. b` ok?\nnext line\n\n";
        let got: Vec<&str> = sentences(t).into_iter().map(|r| &t[r]).collect();
        assert_eq!(
            got,
            [
                "Updated config.toml to v0.3.1.",
                "Pushed!",
                "Ran `a. b` ok?",
                "next line"
            ]
        );
        assert!(sentences("  \n ").is_empty());
    }

    #[test]
    fn redaction() {
        let p = Privacy {
            store_excerpts: true,
            excerpt_max: 6,
            redact: vec!["secrets".into(), "emails".into()],
        };
        assert_eq!(redact_excerpt("pushed to main", &p), "pushed");
        let hashed = format!("sha256:{}", sha256_hex(b"key is sk-abc"));
        assert_eq!(redact_excerpt("key is sk-abc", &p), hashed);
        assert!(redact_excerpt("mail a@b.io now", &p).starts_with("sha256:"));
        assert!(redact_excerpt("tok abcdefghijklmnopqrstuvwxyz012345", &p).starts_with("sha256:"));
        // 32 letters without a digit is not a secret.
        assert_eq!(
            redact_excerpt("abcdefghijklmnopqrstuvwxyzabcdef", &p),
            "abcdef"
        );
        let emails_off = Privacy {
            redact: vec!["secrets".into()],
            ..p.clone()
        };
        assert_eq!(redact_excerpt("a@b.io", &emails_off), "a@b.io");
        let off = Privacy {
            store_excerpts: false,
            ..p
        };
        assert!(redact_excerpt("hi", &off).starts_with("sha256:"));
    }
}
