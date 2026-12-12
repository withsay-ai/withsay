# Rekor readback vectors

`vectors.json` holds readback records for `withsay anchor readback`: what was sent, what a log returned when asked
for the entry again, the log key, and the checks that must fail. Label: `synthetic-seed`. Every key, time and signature
is built from a fixed seed by `generate.mjs`, from the public description of the Rekor v1 read API and RFC 6962. No log
was called. The signature content in the request is 64 synthetic bytes; readback compares it with the stored one and
does not check it (node:crypto has no Ed25519ph).

```
node spec/anchor/generate.mjs > spec/anchor/vectors.json
```

Ed25519 signatures are deterministic, so the file is byte-stable except for the `ecdsa_timestamp` case, whose signature
is new on each run.

Each case has `expect.failed` (the names of the checks that must be `fail`, in order) and `expect.result`. Both readers
are tested against this one file: `crates/withsay-ledger/src/readback.rs` (unit test) and
`spec/verifier/anchor.test.mjs`. The `ecdsa_timestamp` case is read by Node only (`implementations: ["node"]`); the Rust
reader takes Ed25519 log keys only.

| Case | The log returns | Fails |
|---|---|---|
| `honest` | every read agrees | none |
| `wrong_proof` | a proof whose first hash is not the sibling | `inclusion_proof` |
| `wrong_key` | checkpoint, timestamp and tree head signed by another key | `entry_checkpoint_signature`, `signed_entry_timestamp`, `tree_head_signature` |
| `other_content` | a valid entry for a different digest | `by_uuid_answers_the_request`, `body_matches_submitted`, `agrees_with_post` |
| `stale_head` | a signed head of 3 entries for a tree of 6 | `tree_head_not_stale` |
| `truncated_response` | a reply that ended early (`by_uuid_error`) | `by_uuid_fetched` |
| `truncated_body_field` | the stored body cut to half | five checks, see the file |
| `timestamp_tampered` | one bit changed in the entry timestamp | `signed_entry_timestamp` |
| `index_disagrees` | a different valid entry by index | `by_index_same_entry` |
| `head_root_forked` | a head of the same size with another root | `tree_head_root` |
| `head_larger_than_proof` | a head of 8 entries | none; result `incomplete` |
| `ecdsa_timestamp` | an entry timestamp under an ECDSA P-256 key | none; result `incomplete` |

Not established: that a live log serves these shapes, and that the public instance accepts the posted entry.
