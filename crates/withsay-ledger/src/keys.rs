//! Ed25519 file key store (contract §3.3, D9: no keychain).
use base64::prelude::*;
use ed25519_dalek::{Digest as _, Signer as _, SigningKey, VerifyingKey};
use std::fs;
use std::io::Write;
use std::path::Path;
use withsay_core::sha256_hex;

const PUB_PREFIX: &str = "withsay-ed25519 ";

#[derive(Debug, thiserror::Error)]
pub enum KeyError {
    #[error("no signing key found")]
    Missing,
    #[error("signing key file is readable by group or others (chmod 600)")]
    Permissions,
    #[error("malformed key: {0}")]
    Malformed(String),
    #[error("a signing key already exists")]
    Exists,
    #[error("key io: {0}")]
    Io(String),
}

pub struct Signer {
    key: SigningKey,
}

impl Signer {
    pub fn generate() -> Signer {
        let mut seed = [0u8; 32];
        getrandom::fill(&mut seed).expect("OS random number generator failed");
        Signer::from_seed(seed)
    }

    pub fn from_seed(seed: [u8; 32]) -> Signer {
        Signer {
            key: SigningKey::from_bytes(&seed),
        }
    }

    pub fn load(key_dir: &Path) -> Result<Signer, KeyError> {
        let path = key_dir.join("key");
        let text = match fs::read_to_string(&path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(KeyError::Missing),
            Err(e) => return Err(KeyError::Io(e.to_string())),
        };
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&path)
                .map_err(|e| KeyError::Io(e.to_string()))?
                .permissions()
                .mode();
            if mode & 0o077 != 0 {
                return Err(KeyError::Permissions);
            }
        }
        let seed = decode_32(text.strip_suffix('\n').unwrap_or(&text))?;
        Ok(Signer::from_seed(seed))
    }

    pub fn save(&self, key_dir: &Path) -> Result<(), KeyError> {
        let io = |e: std::io::Error| KeyError::Io(e.to_string());
        fs::create_dir_all(key_dir).map_err(io)?;
        let mut opts = fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
        let mut f = match opts.open(key_dir.join("key")) {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                return Err(KeyError::Exists);
            }
            Err(e) => return Err(io(e)),
        };
        f.write_all(format!("{}\n", BASE64_STANDARD.encode(self.key.to_bytes())).as_bytes())
            .and_then(|_| f.sync_all())
            .map_err(io)?;
        fs::write(
            key_dir.join("key.pub"),
            format!("{}\n", self.public().to_line()),
        )
        .map_err(io)
    }

    pub fn public(&self) -> PublicKey {
        PublicKey(self.key.verifying_key().to_bytes())
    }

    pub fn sign(&self, msg: &[u8]) -> [u8; 64] {
        self.key.sign(msg).to_bytes()
    }

    /// Ed25519ph (RFC 8032 §5.1, SHA-512 prehash, empty context): the Rekor anchor's signature.
    pub fn sign_ph(&self, msg: &[u8]) -> [u8; 64] {
        let h = ed25519_dalek::Sha512::default().chain_update(msg);
        self.key
            .sign_prehashed(h, None)
            .expect("an empty context is always valid")
            .to_bytes()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PublicKey(pub [u8; 32]);

impl PublicKey {
    pub fn key_id(&self) -> String {
        format!("ed25519:{}", sha256_hex(&self.0))
    }

    pub fn to_line(&self) -> String {
        format!("{PUB_PREFIX}{}", BASE64_STANDARD.encode(self.0))
    }

    pub fn parse_line(s: &str) -> Result<PublicKey, KeyError> {
        let b64 = s
            .trim_end()
            .strip_prefix(PUB_PREFIX)
            .ok_or_else(|| KeyError::Malformed(format!("expected '{PUB_PREFIX}<base64>'")))?;
        Ok(PublicKey(decode_32(b64)?))
    }

    pub fn load(path: &Path) -> Result<PublicKey, KeyError> {
        match fs::read_to_string(path) {
            Ok(t) => PublicKey::parse_line(&t),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Err(KeyError::Missing),
            Err(e) => Err(KeyError::Io(e.to_string())),
        }
    }

    pub fn verify(&self, msg: &[u8], sig: &[u8; 64]) -> bool {
        VerifyingKey::from_bytes(&self.0).is_ok_and(|k| {
            k.verify_strict(msg, &ed25519_dalek::Signature::from_bytes(sig))
                .is_ok()
        })
    }

    /// Checks an Ed25519ph signature over `msg` (see `Signer::sign_ph`).
    pub fn verify_ph(&self, msg: &[u8], sig: &[u8; 64]) -> bool {
        let h = ed25519_dalek::Sha512::default().chain_update(msg);
        VerifyingKey::from_bytes(&self.0).is_ok_and(|k| {
            k.verify_prehashed_strict(h, None, &ed25519_dalek::Signature::from_bytes(sig))
                .is_ok()
        })
    }

    /// SubjectPublicKeyInfo DER (RFC 8410): a fixed 12-byte prefix, then the key.
    pub fn spki_der(&self) -> Vec<u8> {
        [&SPKI_PREFIX[..], &self.0].concat()
    }

    pub fn from_spki_der(der: &[u8]) -> Option<PublicKey> {
        der.strip_prefix(&SPKI_PREFIX[..])?
            .try_into()
            .ok()
            .map(PublicKey)
    }
}

const SPKI_PREFIX: [u8; 12] = [
    0x30, 0x2a, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x03, 0x21, 0x00,
];

fn decode_32(b64: &str) -> Result<[u8; 32], KeyError> {
    BASE64_STANDARD
        .decode(b64)
        .ok()
        .and_then(|v| v.try_into().ok())
        .ok_or_else(|| KeyError::Malformed("expected base64 of 32 bytes".into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_id_vector() {
        assert_eq!(
            PublicKey([0; 32]).key_id(),
            "ed25519:66687aadf862bd776c8fc18b8e9f8e20089714856ee233b3902a591d0d5f2925"
        );
    }

    #[test]
    fn sign_verify_and_line_roundtrip() {
        let s = Signer::from_seed([7; 32]);
        let sig = s.sign(b"hi");
        assert!(s.public().verify(b"hi", &sig));
        assert!(!s.public().verify(b"ho", &sig));
        let line = s.public().to_line();
        assert_eq!(PublicKey::parse_line(&line).unwrap(), s.public());
        assert!(PublicKey::parse_line("ssh-ed25519 AAAA").is_err());
        assert!(PublicKey::parse_line("withsay-ed25519 AAAA").is_err());
    }

    #[test]
    fn save_load_permissions_and_no_overwrite() {
        let dir = tempfile::tempdir().unwrap();
        let kd = dir.path().join("keys");
        assert!(matches!(Signer::load(&kd), Err(KeyError::Missing)));
        let s = Signer::from_seed([1; 32]);
        s.save(&kd).unwrap();
        assert!(matches!(s.save(&kd), Err(KeyError::Exists)));
        assert_eq!(Signer::load(&kd).unwrap().public(), s.public());
        assert_eq!(PublicKey::load(&kd.join("key.pub")).unwrap(), s.public());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let p = kd.join("key");
            assert_eq!(
                fs::metadata(&p).unwrap().permissions().mode() & 0o777,
                0o600
            );
            fs::set_permissions(&p, fs::Permissions::from_mode(0o640)).unwrap();
            assert!(matches!(Signer::load(&kd), Err(KeyError::Permissions)));
            fs::set_permissions(&p, fs::Permissions::from_mode(0o600)).unwrap();
        }
        fs::write(kd.join("key"), "garbage\n").unwrap();
        assert!(matches!(Signer::load(&kd), Err(KeyError::Malformed(_))));
    }
}
