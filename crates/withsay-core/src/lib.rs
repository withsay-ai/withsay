//! withsay-core: shared types, pure policy and the allow-listed git runner.

mod claim;
mod config;
pub mod git;
mod hook;
mod receipt;
mod state;
mod text;
mod verdict;

pub use claim::*;
pub use config::*;
pub use hook::*;
pub use receipt::*;
pub use state::*;
pub use text::*;
pub use verdict::*;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const PREDICATE_TYPE: &str = "https://withsay.ai/receipt/v0.1";

pub mod exit {
    pub const OK: i32 = 0; // success; in `check`, every claim verified
    pub const INTERNAL: i32 = 1; // internal error
    pub const CONTRADICTED: i32 = 2; // at least one claim contradicted (CLI mode only)
    pub const UNVERIFIABLE: i32 = 3; // no contradiction, at least one unverifiable
    pub const VERIFY_FAILED: i32 = 4; // ledger or signature verification failed
    pub const USAGE: i32 = 64; // usage error
}

/// New ULID, 26 upper-case Crockford characters. Sorts by creation time.
pub fn new_id() -> String {
    ulid::Ulid::generate().to_string()
}

/// UTC, second precision, RFC 3339: "2026-12-10T09:14:02Z".
pub fn now_rfc3339() -> String {
    let now = time::OffsetDateTime::now_utc();
    let now = now.replace_nanosecond(0).unwrap_or(now);
    now.format(&time::format_description::well_known::Rfc3339)
        .unwrap_or_default()
}

/// Unix seconds of an RFC 3339 time with an offset (`2026-12-10T09:14:02Z`, `...+02:00`); `None` for any other text.
pub fn parse_rfc3339(s: &str) -> Option<i64> {
    time::OffsetDateTime::parse(s, &time::format_description::well_known::Rfc3339)
        .ok()
        .map(|t| t.unix_timestamp())
}

/// `1 route`, `2 routes`: a count with its regular noun, for the sentences receipts and reasons are made of.
pub fn plural(n: impl TryInto<u64>, noun: &str) -> String {
    let n = n.try_into().unwrap_or(u64::MAX);
    format!("{n} {noun}{}", if n == 1 { "" } else { "s" })
}

/// Lower-case hex SHA-256.
pub fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::Digest;
    use std::fmt::Write;
    sha2::Sha256::digest(bytes)
        .iter()
        .fold(String::with_capacity(64), |mut s, b| {
            let _ = write!(s, "{b:02x}");
            s
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc3339_parses_with_an_offset_and_nothing_else() {
        assert_eq!(parse_rfc3339("1970-01-01T00:00:10Z"), Some(10));
        assert_eq!(parse_rfc3339("1970-01-01T02:00:10+02:00"), Some(10));
        assert_eq!(parse_rfc3339("1970-01-01"), None);
        assert_eq!(parse_rfc3339("tomorrow"), None);
    }

    #[test]
    fn ids_time_hash() {
        let a = new_id();
        assert_eq!(a.len(), 26);
        assert_eq!(a, a.to_uppercase());
        let t = now_rfc3339();
        assert_eq!(t.len(), 20, "{t}");
        assert!(t.ends_with('Z'));
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn exit_codes() {
        assert_eq!(
            [
                exit::OK,
                exit::INTERNAL,
                exit::CONTRADICTED,
                exit::UNVERIFIABLE,
                exit::VERIFY_FAILED,
                exit::USAGE
            ],
            [0, 1, 2, 3, 4, 64]
        );
    }
}
