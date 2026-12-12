//! DSSE envelope lines (contract §3.2).
use crate::keys::Signer;
use base64::prelude::*;
use serde::{Deserialize, Serialize};
use withsay_core::sha256_hex;

pub const PAYLOAD_TYPE: &str = "application/vnd.in-toto+json";
pub const STATEMENT_TYPE: &str = "https://in-toto.io/Statement/v1";

/// `"DSSEv1" SP LEN(type) SP type SP LEN(body) SP body`.
pub fn pae(payload_type: &str, body: &[u8]) -> Vec<u8> {
    let mut out = format!(
        "DSSEv1 {} {} {} ",
        payload_type.len(),
        payload_type,
        body.len()
    )
    .into_bytes();
    out.extend_from_slice(body);
    out
}

/// Field order is the wire order; serde_json writes it compact.
#[derive(Serialize, Deserialize)]
pub(crate) struct Envelope {
    pub payload: String,
    #[serde(rename = "payloadType")]
    pub payload_type: String,
    pub signatures: Vec<Sig>,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct Sig {
    pub keyid: String,
    pub sig: String,
}

/// The entry (one line without its `\n`).
pub(crate) fn seal(payload: &[u8], signer: &Signer) -> Vec<u8> {
    let env = Envelope {
        payload: BASE64_STANDARD.encode(payload),
        payload_type: PAYLOAD_TYPE.into(),
        signatures: vec![Sig {
            keyid: signer.public().key_id(),
            sig: BASE64_STANDARD.encode(signer.sign(&pae(PAYLOAD_TYPE, payload))),
        }],
    };
    serde_json::to_vec(&env).expect("envelope serialises")
}

/// Decodes the payload without checking the signature (index, `watch`, `export`).
pub fn open_unverified(entry: &[u8]) -> Option<withsay_core::Statement> {
    let env: Envelope = serde_json::from_slice(entry).ok()?;
    serde_json::from_slice(&BASE64_STANDARD.decode(env.payload).ok()?).ok()
}

pub fn receipt_hash(entry: &[u8]) -> String {
    format!("sha256:{}", sha256_hex(entry))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pae_vector() {
        assert_eq!(
            pae(PAYLOAD_TYPE, b"{}"),
            b"DSSEv1 28 application/vnd.in-toto+json 2 {}"
        );
    }

    #[test]
    fn seal_line_shape() {
        let s = Signer::from_seed([3; 32]);
        let e = String::from_utf8(seal(b"{}", &s)).unwrap();
        let want = format!(
            r#"{{"payload":"e30=","payloadType":"application/vnd.in-toto+json","signatures":[{{"keyid":"{}","sig":""#,
            s.public().key_id()
        );
        assert!(e.starts_with(&want), "{e}");
        assert!(e.ends_with("\"}]}") && !e.contains(' ') && !e.contains('\n'));
    }
}
