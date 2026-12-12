//! C2SP tlog-checkpoint in a C2SP signed note (contract §3.5, D8).
use crate::LedgerError;
use crate::keys::{PublicKey, Signer};
use crate::merkle::Hash;
use base64::prelude::*;
use sha2::{Digest, Sha256};

const DASH: &str = "\u{2014} ";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checkpoint {
    pub origin: String,
    pub size: u64,
    pub root: Hash,
    pub config_sha256: String,
}

impl Checkpoint {
    pub fn note_text(&self) -> String {
        format!(
            "{}\n{}\n{}\nconfig-sha256 {}\n",
            self.origin,
            self.size,
            BASE64_STANDARD.encode(self.root),
            self.config_sha256
        )
    }

    pub fn sign(&self, signer: &Signer) -> String {
        let kid = note_key_id(&self.origin, &signer.public());
        self.record(&kid, &signer.sign(self.note_text().as_bytes()))
    }

    fn record(&self, kid: &[u8; 4], sig: &[u8; 64]) -> String {
        let mut blob = kid.to_vec();
        blob.extend_from_slice(sig);
        format!(
            "{}\n{DASH}{} {}\n\n",
            self.note_text(),
            self.origin,
            BASE64_STANDARD.encode(blob)
        )
    }

    /// Parses a whole checkpoints.txt. Any deviation from the byte format is an error.
    #[allow(clippy::type_complexity)] // signature fixed by the contract
    pub fn parse_all(text: &str) -> Result<Vec<(Checkpoint, [u8; 4], [u8; 64])>, LedgerError> {
        let lines: Vec<&str> = text.split_inclusive('\n').collect();
        if !lines.len().is_multiple_of(7) {
            return Err(bad(lines.len() / 7 + 1, "truncated record"));
        }
        lines
            .chunks(7)
            .enumerate()
            .map(|(i, rec)| parse_record(rec).ok_or_else(|| bad(i + 1, "malformed record")))
            .collect()
    }
}

fn bad(n: usize, msg: &str) -> LedgerError {
    LedgerError::Corrupt(format!("checkpoint {n}: {msg}"))
}

fn parse_record(rec: &[&str]) -> Option<(Checkpoint, [u8; 4], [u8; 64])> {
    let line = |i: usize| rec[i].strip_suffix('\n');
    let cp = Checkpoint {
        origin: line(0)?.to_string(),
        size: line(1)?.parse().ok()?,
        root: BASE64_STANDARD.decode(line(2)?).ok()?.try_into().ok()?,
        config_sha256: line(3)?.strip_prefix("config-sha256 ")?.to_string(),
    };
    let (_, b64) = line(5)?.rsplit_once(' ')?;
    let blob = BASE64_STANDARD.decode(b64).ok()?;
    if blob.len() != 68 {
        return None;
    }
    let kid: [u8; 4] = blob[..4].try_into().ok()?;
    let sig: [u8; 64] = blob[4..].try_into().ok()?;
    let hex64 = cp.config_sha256.len() == 64
        && cp
            .config_sha256
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    // Re-rendering must give the identical bytes: rejects "+1", leading zeros, stray spaces, etc.
    (hex64 && cp.record(&kid, &sig) == rec.concat()).then_some((cp, kid, sig))
}

/// `SHA-256(name ‖ 0x0A ‖ 0x01 ‖ public key)[..4]`.
pub fn note_key_id(name: &str, key: &PublicKey) -> [u8; 4] {
    let h = Sha256::new()
        .chain_update(name.as_bytes())
        .chain_update([0x0A, 0x01])
        .chain_update(key.0)
        .finalize();
    [h[0], h[1], h[2], h[3]]
}

/// `<name>+<8 hex key id>+<base64(0x01 ‖ public key)>`.
pub fn vkey(name: &str, key: &PublicKey) -> String {
    let id: String = note_key_id(name, key)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let mut raw = vec![0x01];
    raw.extend_from_slice(&key.0);
    format!("{name}+{id}+{}", BASE64_STANDARD.encode(raw))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_id_vectors() {
        assert_eq!(
            note_key_id("withsay.local/test", &PublicKey([0; 32])),
            [0xec, 0x49, 0xe2, 0xef]
        );
        let raw = BASE64_STANDARD
            .decode("AekyeRrm56hApGFkyQR4ZCbV54Id2LKaANYcrnKv3U2k")
            .unwrap();
        let key = PublicKey(raw[1..].try_into().unwrap());
        assert_eq!(
            vkey("example.com/foo", &key),
            "example.com/foo+530d903a+AekyeRrm56hApGFkyQR4ZCbV54Id2LKaANYcrnKv3U2k"
        );
    }

    #[test]
    fn sign_parse_roundtrip_and_strictness() {
        let s = Signer::from_seed([9; 32]);
        let cp = Checkpoint {
            origin: "withsay.local/abc".into(),
            size: 3,
            root: [4; 32],
            config_sha256: "a".repeat(64),
        };
        let rec = cp.sign(&s);
        assert_eq!(rec.lines().count(), 7);
        assert!(rec.contains("\n\n\u{2014} withsay.local/abc "));
        let two = format!("{rec}{rec}");
        let parsed = Checkpoint::parse_all(&two).unwrap();
        assert_eq!(parsed.len(), 2);
        let (p, kid, sig) = &parsed[0];
        assert_eq!(p, &cp);
        assert_eq!(*kid, note_key_id(&cp.origin, &s.public()));
        assert!(s.public().verify(cp.note_text().as_bytes(), sig));
        assert!(Checkpoint::parse_all("").unwrap().is_empty());
        for broken in [
            rec.replacen("\n3\n", "\n03\n", 1),
            rec.replacen("\n\n", "\n \n", 1),
            rec[..rec.len() - 1].to_string(),
        ] {
            assert!(Checkpoint::parse_all(&broken).is_err(), "{broken:?}");
        }
    }
}
