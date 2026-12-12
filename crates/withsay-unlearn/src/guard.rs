//! The output guard (§8): salted window hashes, so it needs no clear text and works under `--no-recovery`.

use crate::fold::words;
use crate::model::{ActiveMarker, Sighting};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap};

/// Bytes of one text that are scanned; a longer text is scanned from its tail (§8, op bound).
const MAX_TEXT: usize = 1 << 20;
/// Distinct marker word counts, and active markers, that are matched; more is `truncated`.
const MAX_K: usize = 16;
const MAX_ACTIVE: usize = 1024;

/// The hits, and whether a text or the active set was cut at a bound (`truncated`).
pub fn scan(texts: &[&str], active: &[ActiveMarker], salt: &[u8; 32]) -> (Vec<Sighting>, bool) {
    let mut truncated = active.len() > MAX_ACTIVE;
    type Owners<'a> = HashMap<[u8; 32], Vec<(&'a str, u32)>>;
    let mut by_k: BTreeMap<u32, Owners> = BTreeMap::new();
    for m in active.iter().take(MAX_ACTIVE).filter(|m| m.words > 0) {
        if by_k.len() >= MAX_K && !by_k.contains_key(&m.words) {
            truncated = true;
            continue;
        }
        by_k.entry(m.words)
            .or_default()
            .entry(m.h)
            .or_default()
            .push((&m.id, m.marker));
    }
    let mut hits = Vec::new();
    if by_k.is_empty() {
        return (hits, truncated);
    }
    for (ti, text) in texts.iter().enumerate() {
        let mut from = 0;
        if text.len() > MAX_TEXT {
            truncated = true;
            from = text.len() - MAX_TEXT;
            while !text.is_char_boundary(from) {
                from += 1;
            }
        }
        let ws = words(&text[from..]);
        for (&k, set) in &by_k {
            let k = k as usize;
            if ws.len() < k {
                continue;
            }
            for win in ws.windows(k) {
                let mut h = Sha256::new();
                h.update(salt);
                h.update([0u8]);
                for (j, w) in win.iter().enumerate() {
                    if j > 0 {
                        h.update(b" ");
                    }
                    h.update(w.text.as_bytes());
                }
                let digest: [u8; 32] = h.finalize().into();
                if let Some(ids) = set.get(&digest) {
                    let range = [(from + win[0].start) as u64, (from + win[k - 1].end) as u64];
                    for &(id, marker) in ids {
                        hits.push(Sighting {
                            text: ti as u32,
                            id: id.to_string(),
                            marker,
                            range,
                        });
                    }
                }
            }
        }
    }
    hits.sort_by(|a, b| {
        (a.text, a.range, &a.id, a.marker).cmp(&(b.text, b.range, &b.id, b.marker))
    });
    (hits, truncated)
}
