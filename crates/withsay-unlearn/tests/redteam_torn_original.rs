//! Red-team repro: a crash mid-append leaves a torn last record in `originals.rec`; `apply --resume` appends the
//! next original after it. The reader then frames the new record as part of the torn one, so an original that was
//! durably "kept" can no longer be read back (restore fails, or, sealed, every original of the withholding fails).
//! Expected: both originals read back. Observed: the second does not (`original(w, 1)` is wrong or an error).

use withsay_unlearn::Original;
use withsay_unlearn::vault::Vault;

fn run(key: Option<[u8; 32]>) {
    let dir = tempfile::tempdir().unwrap();
    let mut v = Vault::open(dir.path(), key).unwrap();
    v.put_original("W-0000", 0, &Original::Bytes(b"first original".to_vec()))
        .unwrap();
    v.put_original("W-0000", 1, &Original::Bytes(vec![b'x'; 200]))
        .unwrap();
    // The crash: the last record is cut short on disk.
    let path = dir.path().join("W-0000").join("originals.rec");
    let bytes = std::fs::read(&path).unwrap();
    std::fs::write(&path, &bytes[..bytes.len() - 100]).unwrap();
    // After the crash the journal has no `intent` for action 1, so resume writes its original again.
    v.put_original("W-0000", 1, &Original::Bytes(b"second original".to_vec()))
        .unwrap();
    assert_eq!(
        v.original("W-0000", 0).unwrap(),
        Some(Original::Bytes(b"first original".to_vec()))
    );
    assert_eq!(
        v.original("W-0000", 1).unwrap(),
        Some(Original::Bytes(b"second original".to_vec())),
        "an original written after a torn record is unreadable"
    );
}

#[test]
fn torn_original_then_rewrite_plain() {
    run(None);
}

#[test]
fn torn_original_then_rewrite_sealed() {
    run(Some([7u8; 32]));
}

#[test]
fn zero_padded_tail_is_detected_and_cut() {
    // A file system may extend a file with zeros after a crash: the length field is complete, the content is not.
    let dir = tempfile::tempdir().unwrap();
    let mut v = Vault::open(dir.path(), None).unwrap();
    v.put_original("W-0000", 0, &Original::Bytes(b"first".to_vec()))
        .unwrap();
    let path = dir.path().join("W-0000").join("originals.rec");
    let mut bytes = std::fs::read(&path).unwrap();
    bytes.extend([0u8; 64]);
    std::fs::write(&path, bytes).unwrap();
    assert_eq!(
        v.original("W-0000", 0).unwrap(),
        Some(Original::Bytes(b"first".to_vec()))
    );
    v.put_original("W-0000", 1, &Original::Bytes(b"second".to_vec()))
        .unwrap();
    assert_eq!(
        v.original("W-0000", 0).unwrap(),
        Some(Original::Bytes(b"first".to_vec()))
    );
    assert_eq!(
        v.original("W-0000", 1).unwrap(),
        Some(Original::Bytes(b"second".to_vec()))
    );
}

#[test]
fn a_file_of_the_older_framing_is_still_read_and_appended_to() {
    let dir = tempfile::tempdir().unwrap();
    let mut v = Vault::open(dir.path(), None).unwrap();
    let w = dir.path().join("W-0000");
    std::fs::create_dir_all(&w).unwrap();
    // Header 0, then `len || payload` with payload = n (u32 LE) || kind 0 || bytes.
    let payload = [&0u32.to_le_bytes()[..], &[0u8], &b"old"[..]].concat();
    let mut old = vec![0u8];
    old.extend((payload.len() as u32).to_le_bytes());
    old.extend(&payload);
    old.extend([9u8, 9]); // a torn tail
    std::fs::write(w.join("originals.rec"), old).unwrap();
    v.put_original("W-0000", 1, &Original::Bytes(b"new".to_vec()))
        .unwrap();
    assert_eq!(
        v.original("W-0000", 0).unwrap(),
        Some(Original::Bytes(b"old".to_vec()))
    );
    assert_eq!(
        v.original("W-0000", 1).unwrap(),
        Some(Original::Bytes(b"new".to_vec()))
    );
}

#[test]
fn a_wrong_key_is_still_reported_as_a_wrong_key() {
    let dir = tempfile::tempdir().unwrap();
    let mut v = Vault::open(dir.path(), Some([7u8; 32])).unwrap();
    v.put_original("W-0000", 0, &Original::Bytes(b"x".to_vec()))
        .unwrap();
    let other = Vault::open(dir.path(), Some([8u8; 32])).unwrap();
    assert!(
        other
            .original("W-0000", 0)
            .unwrap_err()
            .starts_with("invalid_state")
    );
}
