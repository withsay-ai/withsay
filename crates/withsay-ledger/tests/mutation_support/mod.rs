//! Hand-rolled byte mutators and a progress watchdog for the parser mutation suites
//! (`mutation_ledger.rs` here and `mutation_bundle.rs` in withsay-cli, which includes this file by path).
//!
//! Everything is deterministic: a case is fixed by `SEED`, the file and the round. `ROUNDS` sets how many random
//! rounds each suite runs. No dependency beyond the standard library.
#![allow(dead_code)]

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// xorshift64*.
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Rng {
        // Mix so that nearby seeds and rounds give unrelated streams, and the state is never zero.
        let mut z = seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        Rng((z ^ (z >> 31)) | 1)
    }

    pub fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    pub fn below(&mut self, n: usize) -> usize {
        if n == 0 {
            0
        } else {
            (self.next() % n as u64) as usize
        }
    }
}

pub fn env_u64(name: &str, default: u64) -> u64 {
    std::env::var(name)
        .ok()
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(default)
}

fn lines(b: &[u8]) -> Vec<&[u8]> {
    b.split_inclusive(|&c| c == b'\n').collect()
}

fn digit_runs(b: &[u8]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i].is_ascii_digit() {
            let s = i;
            while i < b.len() && b[i].is_ascii_digit() {
                i += 1;
            }
            out.push((s, i));
        } else {
            i += 1;
        }
    }
    out
}

fn find_all(b: &[u8], pat: &[u8]) -> Vec<usize> {
    if pat.is_empty() || b.len() < pat.len() {
        return Vec::new();
    }
    (0..=b.len() - pat.len())
        .filter(|&i| &b[i..i + pat.len()] == pat)
        .collect()
}

const NUMBERS: &[&str] = &[
    "-0",
    "-0.0",
    "0.0",
    "1e999",
    "-1e999",
    "1E400",
    "18446744073709551615",
    "18446744073709551616",
    "9223372036854775808",
    "-9223372036854775809",
    "4294967296",
    "99999999999999999999999999999999999999",
    "-1",
    "+1",
    "00",
    "01",
    "0x10",
    "1_0",
    "1.5",
    "NaN",
    "Infinity",
];

const BAD_UTF8: &[&[u8]] = &[
    &[0xFF],
    &[0xC0, 0x80],
    &[0xC1, 0xBF],
    &[0xED, 0xA0, 0x80],
    &[0xF4, 0x90, 0x80, 0x80],
    &[0xE2, 0x80],
    &[0x80],
    &[0xEF, 0xBB, 0xBF],
];

const SPECIAL: &[&[u8]] = &[
    b"\0",
    b"\r",
    b"\n",
    b"\r\n",
    b" ",
    b"\t",
    b"\\",
    b"\"",
    b"\xE2\x80\x94 ",
];

/// `depth` levels of a valid nested value, so the document stays well formed.
pub fn nested(depth: usize, object: bool) -> Vec<u8> {
    let mut v = Vec::with_capacity(depth * 6);
    for _ in 0..depth {
        v.extend_from_slice(if object { b"{\"a\":" } else { b"[" });
    }
    v.extend_from_slice(b"0");
    for _ in 0..depth {
        v.extend_from_slice(if object { b"}" } else { b"]" });
    }
    v
}

fn splice(b: &[u8], start: usize, end: usize, with: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(b.len() - (end - start) + with.len());
    out.extend_from_slice(&b[..start]);
    out.extend_from_slice(with);
    out.extend_from_slice(&b[end..]);
    out
}

pub const KINDS: usize = 17;

/// One random mutation of `b`. The label names the kind and where it landed.
pub fn mutate(b: &[u8], rng: &mut Rng) -> (String, Vec<u8>) {
    let n = b.len();
    let kind = rng.below(KINDS);
    match kind {
        0 if n > 0 => {
            let i = rng.below(n);
            let mut o = b.to_vec();
            o[i] ^= 1 + rng.below(255) as u8;
            (format!("flip-byte@{i}"), o)
        }
        1 if n > 0 => {
            let i = rng.below(n);
            let bit = rng.below(8);
            let mut o = b.to_vec();
            o[i] ^= 1 << bit;
            (format!("flip-bit@{i}.{bit}"), o)
        }
        2 => {
            let at = rng.below(n + 1);
            (format!("truncate@{at}"), b[..at].to_vec())
        }
        3 if n > 0 => {
            let s = rng.below(n);
            let e = (s + 1 + rng.below(64)).min(n);
            (format!("drop-range@{s}..{e}"), splice(b, s, e, b""))
        }
        4 if n > 0 => {
            let s = rng.below(n);
            let e = (s + 1 + rng.below(256)).min(n);
            let copy = b[s..e].to_vec();
            (format!("repeat-range@{s}..{e}"), splice(b, e, e, &copy))
        }
        5 => {
            let ls = lines(b);
            if ls.is_empty() {
                return ("repeat-line(empty)".into(), b.to_vec());
            }
            let i = rng.below(ls.len());
            let mut o = Vec::new();
            for (j, l) in ls.iter().enumerate() {
                o.extend_from_slice(l);
                if j == i {
                    o.extend_from_slice(l);
                }
            }
            (format!("repeat-line@{i}"), o)
        }
        6 => {
            let mut ls = lines(b);
            if ls.len() < 2 {
                return ("swap-lines(short)".into(), b.to_vec());
            }
            let (i, j) = (rng.below(ls.len()), rng.below(ls.len()));
            ls.swap(i, j);
            (format!("swap-lines@{i},{j}"), ls.concat())
        }
        7 => {
            let at = rng.below(n + 1);
            let bad = BAD_UTF8[rng.below(BAD_UTF8.len())];
            (format!("invalid-utf8@{at}"), splice(b, at, at, bad))
        }
        8 => {
            let runs = digit_runs(b);
            if runs.is_empty() {
                return ("number(none)".into(), b.to_vec());
            }
            let (s, e) = runs[rng.below(runs.len())];
            let tok = NUMBERS[rng.below(NUMBERS.len())];
            (format!("number@{s}={tok}"), splice(b, s, e, tok.as_bytes()))
        }
        9 => {
            let at = rng.below(n + 1);
            let len = [1usize << 10, 1 << 16, 1 << 20][rng.below(3)];
            let fill = b"A09= "[rng.below(5)];
            (
                format!("oversize@{at}x{len}"),
                splice(b, at, at, &vec![fill; len]),
            )
        }
        10 => {
            // Replace a literal null, [] or {} with a deeply nested valid value.
            let mut spots: Vec<(usize, usize)> = Vec::new();
            for pat in [&b"null"[..], b"[]", b"{}", b"false", b"true"] {
                spots.extend(find_all(b, pat).into_iter().map(|i| (i, i + pat.len())));
            }
            if spots.is_empty() {
                return ("nest(none)".into(), b.to_vec());
            }
            let (s, e) = spots[rng.below(spots.len())];
            let depth = [64, 127, 129, 1000, 100_000, 400_000][rng.below(6)];
            let obj = rng.below(2) == 1;
            (
                format!("nest@{s}x{depth}{}", if obj { "o" } else { "a" }),
                splice(b, s, e, &nested(depth, obj)),
            )
        }
        11 => {
            // An unterminated run of openers, in place of a whole line.
            let ls = lines(b);
            let i = rng.below(ls.len().max(1));
            let depth = [200usize, 5000, 300_000][rng.below(3)];
            let open = if rng.below(2) == 0 { b'[' } else { b'{' };
            let mut o = Vec::new();
            for (j, l) in ls.iter().enumerate() {
                if j == i {
                    o.extend(std::iter::repeat_n(open, depth));
                    o.push(b'\n');
                } else {
                    o.extend_from_slice(l);
                }
            }
            (format!("openers@{i}x{depth}"), o)
        }
        12 => {
            // Repeat the first `"key":value` pair of a JSON object, so a key occurs twice.
            let starts = find_all(b, b"{\"");
            if starts.is_empty() {
                return ("dup-key(none)".into(), b.to_vec());
            }
            let s = starts[rng.below(starts.len())] + 1;
            let mut e = s;
            let mut in_str = false;
            while e < n {
                match b[e] {
                    b'\\' if in_str => e += 1,
                    b'"' => in_str = !in_str,
                    b',' | b'}' if !in_str => break,
                    _ => {}
                }
                e += 1;
            }
            let e = e.min(n);
            let mut pair = b[s..e].to_vec();
            // Half the time the copy holds another value, so the two readings of a repeated key differ.
            let differs = rng.below(2) == 1;
            if differs {
                match pair.last().copied() {
                    Some(c) if c.is_ascii_digit() => {
                        while pair.last().is_some_and(u8::is_ascii_digit) {
                            pair.pop();
                        }
                        pair.extend_from_slice(b"999");
                    }
                    Some(b'"') => {
                        pair.pop();
                        pair.extend_from_slice(b"X\"");
                    }
                    _ => {}
                }
            }
            pair.push(b',');
            let kind = if differs { "dup-key-other" } else { "dup-key" };
            (format!("{kind}@{s}"), splice(b, s, s, &pair))
        }
        13 => {
            let at = rng.below(n + 1);
            let sp = SPECIAL[rng.below(SPECIAL.len())];
            (format!("insert-special@{at}"), splice(b, at, at, sp))
        }
        14 => {
            // A line from elsewhere in the file written over another line.
            let ls = lines(b);
            if ls.len() < 2 {
                return ("copy-line(short)".into(), b.to_vec());
            }
            let (i, j) = (rng.below(ls.len()), rng.below(ls.len()));
            let mut o = Vec::new();
            for (k, l) in ls.iter().enumerate() {
                o.extend_from_slice(if k == i { ls[j] } else { l });
            }
            (format!("copy-line@{j}->{i}"), o)
        }
        15 => {
            let ls = lines(b);
            if ls.is_empty() {
                return ("drop-line(empty)".into(), b.to_vec());
            }
            let i = rng.below(ls.len());
            let o: Vec<u8> = ls
                .iter()
                .enumerate()
                .filter(|(k, _)| *k != i)
                .flat_map(|(_, l)| l.iter().copied())
                .collect();
            (format!("drop-line@{i}"), o)
        }
        _ => {
            // Half the time empty, half the time a lone LF or an unrelated token.
            let v: &[u8] = [&b""[..], b"\n", b"{}\n", b"null\n", b"[]"][rng.below(5)];
            (format!("replace-all({})", v.len()), v.to_vec())
        }
    }
}

/// Reports a stuck case: if `tick` does not move for `stall`, print the label held in `label` and exit.
/// Set the returned flag when the suite is done, so the check ends with it.
pub fn watchdog(
    tick: Arc<AtomicU64>,
    label: Arc<Mutex<String>>,
    stall: Duration,
) -> Arc<AtomicBool> {
    let stop = Arc::new(AtomicBool::new(false));
    let flag = stop.clone();
    std::thread::spawn(move || {
        let mut last = tick.load(Ordering::Relaxed);
        loop {
            std::thread::sleep(stall);
            if flag.load(Ordering::Relaxed) {
                return;
            }
            let now = tick.load(Ordering::Relaxed);
            if now == last {
                let l = label.lock().map(|g| g.clone()).unwrap_or_default();
                eprintln!("HANG: no progress for {stall:?} in case {l}");
                std::process::exit(3);
            }
            last = now;
        }
    });
    stop
}
