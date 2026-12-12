//! Property tests (TSD "Test layers", Property row; contract §3.4, §3.5, §3.8).
//! Every path is explicit and inside a TempDir: nothing here reads HOME or a key dir.

use std::path::{Path, PathBuf};
use std::time::Duration;

use proptest::prelude::*;
use tempfile::TempDir;
use withsay_core::ReceiptBody;
use withsay_ledger::{
    Checkpoint, Hash, Ledger, Signer, consistency_proof, inclusion_proof, leaf_hash, note_key_id,
    root, verify, verify_consistency, verify_inclusion,
};

const CONFIG_SHA: &str = "0000000000000000000000000000000000000000000000000000000000000000";

/// No regression files: this test must not write into the crate.
fn config(cases: u32) -> ProptestConfig {
    ProptestConfig {
        cases,
        failure_persistence: None,
        ..ProptestConfig::default()
    }
}

/// Field-wise: the contract does not promise `PartialEq` on `Checkpoint`.
fn same(a: &Checkpoint, b: &Checkpoint) -> bool {
    a.origin == b.origin
        && a.size == b.size
        && a.root == b.root
        && a.config_sha256 == b.config_sha256
}

fn signer() -> Signer {
    Signer::from_seed([7; 32])
}

/// One appended entry per `(seed, checkpoint_after)`; a checkpoint always closes the log.
fn build(plan: &[(u8, bool)]) -> (TempDir, PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join(".withsay");
    Ledger::init(&dir).unwrap();
    let signer = signer();
    let mut ledger = Ledger::open(&dir).unwrap();
    let mut w = ledger.writer(&signer, Duration::from_secs(5)).unwrap();
    for &(seed, cp) in plan {
        let new_key = Signer::from_seed([seed; 32]).public().to_line();
        w.append(&ReceiptBody::KeyRotation { new_key }).unwrap();
        if cp {
            w.checkpoint(CONFIG_SHA).unwrap();
        }
    }
    w.checkpoint(CONFIG_SHA).unwrap();
    drop(w);
    (tmp, dir)
}

fn ok(dir: &Path) -> bool {
    verify(dir, &[signer().public()]).ok()
}

fn hashes(leaves: &[Vec<u8>]) -> Vec<Hash> {
    leaves.iter().map(|l| leaf_hash(l)).collect()
}

fn plan() -> impl Strategy<Value = Vec<(u8, bool)>> {
    prop::collection::vec((any::<u8>(), any::<bool>()), 1..=8)
}

proptest! {
    #![proptest_config(config(64))]

    /// (1) Every inclusion proof verifies (and not for a flipped bit); every consistency proof
    /// for 0 ≤ m ≤ n verifies (and not against a different old root).
    #[test]
    fn merkle_proofs_verify(
        leaves in prop::collection::vec(prop::collection::vec(any::<u8>(), 0..16), 1..=64),
        bit in 0usize..256,
    ) {
        let hs = hashes(&leaves);
        let n = hs.len();
        let roots: Vec<Hash> = (0..=n).map(|k| root(&hs[..k])).collect();
        for (i, leaf) in hs.iter().enumerate() {
            let proof = inclusion_proof(&hs, i);
            prop_assert!(verify_inclusion(leaf, i as u64, n as u64, &proof, &roots[n]));
            let mut bad = *leaf;
            bad[bit / 8] ^= 1 << (bit % 8);
            prop_assert!(!verify_inclusion(&bad, i as u64, n as u64, &proof, &roots[n]));
        }
        for new in 1..=n {
            for old in 0..=new {
                let proof = consistency_proof(&hs[..new], old);
                prop_assert!(verify_consistency(old as u64, new as u64, &roots[old], &roots[new], &proof),
                    "consistency {old}->{new}");
                if old > 0 {
                    let mut bad = roots[old];
                    bad[bit / 8] ^= 1 << (bit % 8);
                    prop_assert!(!verify_consistency(old as u64, new as u64, &bad, &roots[new], &proof),
                        "bad old root accepted {old}->{new}");
                }
            }
        }
    }

    /// (3) A signed checkpoint parses back to itself with a valid signature; any single-byte
    /// change to the record is rejected (parse error, other checkpoint, or bad signature).
    #[test]
    fn checkpoint_round_trip_and_tamper(
        id in "[0-9a-z]{26}",
        size in 1u64..,
        root_bytes in any::<[u8; 32]>(),
        config in "[0-9a-f]{64}",
        pos in any::<prop::sample::Index>(),
        xor in 1u8..,
    ) {
        let signer = signer();
        let key = signer.public();
        let cp = Checkpoint { origin: format!("withsay.local/{id}"), size, root: root_bytes, config_sha256: config };
        let record = cp.sign(&signer);

        let parsed = Checkpoint::parse_all(&record).unwrap();
        prop_assert_eq!(parsed.len(), 1);
        let (got, kid, sig) = &parsed[0];
        prop_assert!(same(got, &cp));
        prop_assert_eq!(*kid, note_key_id(&cp.origin, &key));
        prop_assert!(key.verify(cp.note_text().as_bytes(), sig));

        let mut bytes = record.into_bytes();
        let i = pos.index(bytes.len());
        bytes[i] ^= xor;
        let accepted = String::from_utf8(bytes).ok()
            .and_then(|t| Checkpoint::parse_all(&t).ok())
            .is_some_and(|all| all.len() == 1 && same(&all[0].0, &cp)
                && all[0].1 == note_key_id(&cp.origin, &key)
                && key.verify(all[0].0.note_text().as_bytes(), &all[0].2));
        prop_assert!(!accepted, "tampered byte {} accepted", i);
    }
}

proptest! {
    // Each case builds a real ledger (sqlite + fsync per append), so fewer cases.
    #![proptest_config(config(32))]

    /// (1) through the Ledger: the appended lines hash to the checkpointed roots, and verify passes.
    #[test]
    fn ledger_appends_match_checkpoints(plan in plan()) {
        let (_tmp, dir) = build(&plan);
        prop_assert!(ok(&dir));
        let entries = std::fs::read_to_string(dir.join("log/entries.jsonl")).unwrap();
        let hs: Vec<Hash> = entries.lines().map(|l| leaf_hash(l.as_bytes())).collect();
        prop_assert_eq!(hs.len(), plan.len());
        let cps = Checkpoint::parse_all(&std::fs::read_to_string(dir.join("log/checkpoints.txt")).unwrap()).unwrap();
        prop_assert_eq!(cps.last().unwrap().0.size, plan.len() as u64);
        for (cp, _, _) in &cps {
            prop_assert_eq!(root(&hs[..cp.size as usize]), cp.root);
        }
    }

    /// (2) Any single-byte change to entries.jsonl fails verify.
    #[test]
    fn entry_byte_flip_fails(plan in plan(), pos in any::<prop::sample::Index>(), xor in 1u8..) {
        let (_tmp, dir) = build(&plan);
        flip(&dir.join("log/entries.jsonl"), pos, xor);
        prop_assert!(!ok(&dir));
    }

    /// (3) Any single-byte change to checkpoints.txt fails verify.
    #[test]
    fn checkpoint_byte_flip_fails(plan in plan(), pos in any::<prop::sample::Index>(), xor in 1u8..) {
        let (_tmp, dir) = build(&plan);
        flip(&dir.join("log/checkpoints.txt"), pos, xor);
        prop_assert!(!ok(&dir));
    }

    /// (4) Swapping two entries fails verify.
    #[test]
    fn entry_swap_fails(
        plan in prop::collection::vec((any::<u8>(), any::<bool>()), 2..=8),
        a in any::<prop::sample::Index>(),
        b in any::<prop::sample::Index>(),
    ) {
        let (_tmp, dir) = build(&plan);
        let path = dir.join("log/entries.jsonl");
        let text = std::fs::read_to_string(&path).unwrap();
        let mut lines: Vec<&str> = text.lines().collect();
        let (i, mut j) = (a.index(lines.len()), b.index(lines.len()));
        if i == j {
            j = (i + 1) % lines.len();
        }
        lines.swap(i, j);
        std::fs::write(&path, lines.join("\n") + "\n").unwrap();
        prop_assert!(!ok(&dir));
    }
}

fn flip(path: &Path, pos: prop::sample::Index, xor: u8) {
    let mut bytes = std::fs::read(path).unwrap();
    let i = pos.index(bytes.len());
    bytes[i] ^= xor;
    std::fs::write(path, bytes).unwrap();
}
