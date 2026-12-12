# Withsay receipt format, v0.1

**Status: draft.** Not published under withsay.ai until the domain is registered.

This document specifies the bytes Withsay writes to its local ledger: signed receipts, the Merkle log they form, and the signed checkpoints over that log. It is written for an engineer building an independent verifier. You should not need the Rust code. The JSON Schemas are in [`schemas/`](schemas/) and the test vectors in [`vectors/`](vectors/) (see §13).

Sources: `docs/design/contract.md` §3 and decisions D4–D9 are authoritative for byte formats. `docs/source/tsd.md` ("Ledger and receipts", "Versioning", "Security and privacy") gives the intent. Where they differ, this document follows the contract and says so (Appendix B). Anything neither source defines is marked **unspecified in v0.1**.

## 1. Status and versioning

- The receipt format is versioned separately from the `withsay` binary. Its version is the `predicateType` of every receipt: `https://withsay.ai/receipt/v0.1`.
- The URL is an identifier only. Nothing is served there, and the spec is not published under it until the domain is registered (TSD, "Receipt").
- A v0.1 receipt must verify forever. A later `withsay verify` keeps the v0.1 logic for v0.1 receipts (TSD, "Versioning").
- How a ledger that mixes predicate versions is verified is **unspecified in v0.1**.

## 2. Conventions and terminology

The key words MUST, MUST NOT, SHOULD and MAY are used as in RFC 2119 and RFC 8174, and only where the contract makes a rule mandatory.

| Term | Meaning |
| --- | --- |
| `‖` | Byte concatenation. |
| LF | The single byte 0x0A. |
| SP | The single byte 0x20. |
| base64 | Standard alphabet (RFC 4648 §4), with `=` padding. Never URL-safe, never unpadded. |
| hex | Lower-case hexadecimal. |
| `sha256_hex(x)` | Lower-case hex of SHA-256(x), 64 characters. |
| ULID | 26 upper-case Crockford base32 characters. |
| Entry | One line of `log/entries.jsonl` without its LF. An entry is a DSSE envelope. |
| Receipt | The in-toto Statement inside an entry, together with its signature. |
| Receipt hash | `"sha256:" + sha256_hex(entry)`. |
| Leaf index | The 0-based line number of an entry. It is also `predicate.ledger.index`. |
| Origin | The log's name, `withsay.local/<repo-id>`. |
| Writer | The `withsay` process that appends entries and checkpoints. |
| Verifier | Any program that runs the procedure in §11. |

The writer shows receipts to users as `r_NNNN`, which is the leaf index zero-padded to 4 digits (D6). This is a display form only and is never stored.

## 3. Files on disk

A verifier reads exactly three files under the repository's `.withsay/` directory and nothing else (contract §3.8). It never reads `index.sqlite` and never writes.

| Path | Content |
| --- | --- |
| `.withsay/log/origin` | One line: `withsay.local/<repo-id>` + LF. `<repo-id>` is a lower-cased ULID. Written once. |
| `.withsay/log/entries.jsonl` | One DSSE envelope per line, each terminated by LF. Append-only. This file is the source of truth. |
| `.withsay/log/checkpoints.txt` | Signed checkpoints (§10), concatenated. Append-only. |

The rest of the directory is not part of the format. It holds `index.sqlite` (rebuildable from `entries.jsonl`), `lock`, `config.toml`, `journal/`, `sessions/` and `cache/`.

The signing key lives outside the repository in `<key_dir>/key`: the base64 of a 32-byte Ed25519 seed plus LF, file mode 0600. The public key is in `<key_dir>/key.pub` (§4). A verifier only needs public keys.

## 4. Keys and key ids

Every signature is Ed25519 (RFC 8032), and every public key is 32 raw bytes.

- **Public key line.** The form is `withsay-ed25519 <base64 of the 32-byte public key>`, written without a trailing LF. `key.pub` holds this line plus LF. The same line form is used for trusted keys given to the verifier and for `predicate.new_key`.
- **Receipt key id.** `key_id = "ed25519:" + sha256_hex(public key bytes)`. It appears in `signatures[0].keyid` and in `predicate.key_id`.
- **Note key id.** Checkpoints identify the key by 4 bytes: `SHA-256(key name ‖ 0x0A ‖ 0x01 ‖ public key)[0..4]`. The key name is the origin. This is the C2SP signed-note key id for Ed25519.
- **Verifier key string.** Third-party note tools take `<origin>+<8 hex note key id>+<base64(0x01 ‖ public key)>`. `withsay verify -v` prints it.

Worked values, all reproduced by `vectors/gen.py`:

| Input | Output |
| --- | --- |
| public key = 32 zero bytes | `key_id` = `ed25519:66687aadf862bd776c8fc18b8e9f8e20089714856ee233b3902a591d0d5f2925` |
| name `withsay.local/test`, public key = 32 zero bytes | note key id `ec49e2ef`; vkey `withsay.local/test+ec49e2ef+AQAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA` |
| C2SP example vkey `example.com/foo+530d903a+AekyeRrm56hApGFkyQR4ZCbV54Id2LKaANYcrnKv3U2k` | recomputed note key id `530d903a` (matches) |

**Rotation** (D9). A `key_rotation` receipt signed by a key the verifier already trusts adds `new_key` to the trusted set for all later entries and checkpoints (§11, step 1). v0.1 writes no other kind of key change. The `withsay key rotate` command, SSH-key signing and OS-keychain storage are deferred. Withdrawing or revoking a key is **unspecified in v0.1**, so the trusted set only grows.

## 5. DSSE envelope and PAE

Each entry is a DSSE envelope (DSSE v1.0) around the bytes of an in-toto Statement.

**Payload.** `payloadType` is always `application/vnd.in-toto+json`. The payload is the Statement serialised as compact UTF-8 JSON, with no whitespace and fields in the order this document lists them. It is signed exactly as written. There is no canonicalisation step: a verifier checks the signature over the decoded payload bytes as they are and MUST NOT re-serialise the payload before checking. Payload key order is a writer convention, not something a verifier checks.

**PAE.** The pre-authentication encoding is:

```
PAE(type, body) = "DSSEv1" SP LEN(type) SP type SP LEN(body) SP body
```

`LEN` is the byte length written in ASCII decimal with no leading zeros. `type` is the UTF-8 bytes of `payloadType`.

**Signature.** `sig = Ed25519-Sign(seed, PAE(payloadType, payload))`, 64 bytes.

**Worked example** (contract vector). Here type = `application/vnd.in-toto+json` (28 bytes) and body = `{}` (2 bytes):

```
PAE = "DSSEv1 28 application/vnd.in-toto+json 2 {}"     (43 bytes)

offset  bytes
0       44 53 53 45 76 31                               "DSSEv1"
6       20                                              SP
7       32 38                                           "28"
9       20                                              SP
10      61 70 70 6c 69 63 61 74 69 6f 6e 2f 76 6e 64 2e
        69 6e 2d 74 6f 74 6f 2b 6a 73 6f 6e             "application/vnd.in-toto+json"
38      20                                              SP
39      32                                              "2"
40      20                                              SP
41      7b 7d                                           "{}"
```

The full hex is `445353457631203238206170706c69636174696f6e2f766e642e696e2d746f746f2b6a736f6e2032207b7d`.

In the golden ledger (§13), entry 0 has a 1423-byte payload, so its PAE starts `DSSEv1 28 application/vnd.in-toto+json 1423 {"_type":…`.

**Envelope line.** An entry MUST be exactly the following bytes, followed by one LF in the file:

```
{"payload":"<base64(payload)>","payloadType":"application/vnd.in-toto+json","signatures":[{"keyid":"<key_id>","sig":"<base64(sig)>"}]}
```

The key order is as shown. There is no whitespace, there is exactly one signature, and both base64 fields are standard with padding. A verifier enforces this by decoding the envelope, re-encoding it in this form and comparing bytes (§11, step 2). That one check rejects extra fields, reordered keys, whitespace, a second signature and non-canonical base64. Schema: [`schemas/envelope.schema.json`](schemas/envelope.schema.json). The byte rule is stricter than the schema.

Because the envelope is standard DSSE carrying an in-toto Statement, existing in-toto and cosign tooling can read it (TSD). Those tools do not apply the ledger rules in §8–§11.

## 6. The in-toto Statement and predicate

The payload is an in-toto Statement v1. Schema: [`schemas/statement.schema.json`](schemas/statement.schema.json). Readers ignore unknown fields: Withsay's own deserialisers never reject them (contract §2), so the schemas leave objects open.

```json
{"_type":"https://in-toto.io/Statement/v1",
 "subject":[{"name":"claim:<claim id>","digest":{"sha256":"<claim.text_sha256>"}}],
 "predicateType":"https://withsay.ai/receipt/v0.1",
 "predicate":{ … }}
```

| Field | Value |
| --- | --- |
| `_type` | `https://in-toto.io/Statement/v1` |
| `subject` | One subject, set by kind: see below. |
| `predicateType` | `https://withsay.ai/receipt/v0.1` |
| `predicate` | The object below. |

**Subject by kind.**

| `predicate.kind` | `subject[0].name` | `subject[0].digest.sha256` |
| --- | --- | --- |
| `verdict`, `erratum` | `claim:<claim id>` | the claim's `text_sha256` (Appendix A) |
| `key_rotation` | `key:<key_id of new_key>` | `sha256_hex(new public key bytes)` |

### 6.1 Predicate fields

The fields appear in this order. A field that does not apply to the kind is omitted, not set to null. The exception is `prev_receipt`, which is always present.

| Field | Type | Present for | Meaning |
| --- | --- | --- | --- |
| `kind` | `"verdict"` \| `"erratum"` \| `"key_rotation"` | all | Receipt kind (D5). |
| `claim` | Claim object | verdict | The full claim record. `claim.state` is the state *after* this receipt. |
| `probe` | Probe object | verdict, when a probe ran | What was observed. |
| `verdict` | `"VERIFIED"` \| `"CONTRADICTED"` \| `"UNVERIFIABLE"` \| `"STALE"` | verdict | The outcome. |
| `reason` | string | verdict, erratum | One line stating what was observed (built-in probes cap it at 200 characters). |
| `erratum` | Erratum object (§7) | erratum | The full erratum *after* this action. |
| `action` | `"create"` \| `"strike"` \| `"undo"` \| `"withdraw"` | erratum | What this receipt did to the erratum. |
| `new_key` | public key line (§4) | key_rotation | The key being added. |
| `key_id` | `ed25519:<64 hex>` | all | MUST equal the envelope's `keyid`. |
| `prev_receipt` | `sha256:<64 hex>` or `null` | all | The receipt hash of the previous entry. `null` at index 0. |
| `ledger` | `{"origin": string, "index": integer}` | all | MUST equal the content of `log/origin` and the entry's line number. |

**One receipt per transition** (D4). A verdict receipt is written for each transition into `VERIFIED`, `CONTRADICTED`, `UNVERIFIABLE` or `STALE`. The `UNWITNESSED → PENDING` step is not logged; `probe.started` records it.

**Claim object** (contract §2.2). Its fields appear in this order:

| Field | Type | Notes |
| --- | --- | --- |
| `id` | ULID | |
| `type` | one of `git.commit`, `git.push`, `git.clean`, `file.write`, `test.pass`, `pr.open`, `pr.merge`, `ci.pass`, `pkg.publish`, `deploy.live`, `task.done`, and for structured (tier-0) claims `action.write`, `action.read`, `action.other`, and for values stated about a supplied document `fact.value` (§6.4) | |
| `text_sha256` | 64 hex | `sha256_hex(normalise(matched text))`, Appendix A |
| `excerpt` | string | The quoted text. It is `"sha256:<text_sha256>"` when excerpts are off or a secret or email pattern matched. |
| `hedged` | boolean | |
| `object` | object | Flat. Only the keys that are set appear: `remote`, `ref`, `sha`, `path`, `pr` (integer), `all` (boolean), `version`, `url`; structured claims add `verb` (≤ 64 chars), `object` (≤ 128), `id` (≤ 128), `count` (integer), `tool` (≤ 128). |
| `source` | object | `harness` (`claude-code` \| `codex` \| `opencode` \| `cli` \| `claude-agent-sdk` \| `langchain` \| `openai-agents` \| `adk` \| `mcp` \| `sdk`), then `session`, `turn`, `agent_id`, `transcript_sha256`. The last four are strings or `null`. |
| `extracted_by` | string | For example `rules@0.1.0`. |
| `state` | `UNWITNESSED` \| `PENDING` \| `VERIFIED` \| `CONTRADICTED` \| `UNVERIFIABLE` \| `STALE` | |

**Probe object** (contract §2.8):

| Field | Type | Notes |
| --- | --- | --- |
| `kind` | string | For example `git.ls_remote`, or `custom.<name>` for a custom probe. |
| `version` | string | `withsay <version>` |
| `inputs` | any JSON | What was asked. |
| `observed` | object | Probe-specific state. It contains no timings, so two observations of the same state serialise identically. For `git.push` it is `{local_sha, ref, shallow, remotes:[{remote, sha, relation, upstream}]}` (D5). The other shapes are listed in contract §2.4 and are not needed for verification. |
| `started` | string | RFC 3339 UTC, second precision: `2026-12-10T09:14:02Z`. |
| `duration_ms` | integer ≥ 0 | |

The verifier does not interpret `claim`, `probe`, `verdict` or `reason`. It checks only what §11 lists. These fields are specified here so that other tools can read receipts.

### 6.2 Kinds

- **`verdict`** carries `claim`, optionally `probe`, then `verdict` and `reason`.
- **`erratum`** carries `reason`, `erratum` and `action`. A `create` receipt is written for every `CONTRADICTED` verdict, with `locations: []` in v0.1 (D14). A `withdraw` receipt is written by `errata --withdraw`, or by the writer when a later claim with the same `(type, text_sha256)` is verified. `strike` and `undo` are written by the v0.3 strike feature and use the same shape.
- **`key_rotation`** carries `new_key` and is signed by an already-trusted key (§4).

### 6.3 Tier-0 observations

A claim checked against the agent run's own tool trace (no world probe) has `probe.kind = "trace.consistency"`. These are new enum values and a new `observed` shape only; `predicateType` stays `https://withsay.ai/receipt/v0.1` and nothing above changes. A tier-0 `VERIFIED` means *consistent with the run's own tool calls*, not *observed in the world*.

`observed` is `{rule, coverage, calls, writes, reads, unknown, matched, failed, claimed, counted, tool, error}`: `rule` is the deciding rule below; `coverage` is `"full"`, `"path"` or `"partial"`; `calls`, `writes`, `reads`, `unknown`, `failed` are call counts; `matched` lists the sequence numbers of matching calls (first 16); `claimed` and `counted` are integers or `null`; `tool` is a tool name or `null`; `error` is an error excerpt of at most 80 characters or `null`. Tool arguments and results are never stored.

| `rule` | `verdict` | `reason` shape |
| --- | --- | --- |
| `no_calls` | `CONTRADICTED` | `no tool was called in this run` |
| `tool_not_called` | `CONTRADICTED` | `send_email was never called` |
| `read_only` | `CONTRADICTED` | `no write call in this run: 3 read calls, 0 writes` |
| `all_failed` | `CONTRADICTED` | `refund_order returned an error: "payment API 503"` |
| `empty_result` | `CONTRADICTED` | `get_order returned nothing` |
| `count_short` | `CONTRADICTED` | `claimed 40, trace shows at most 12` |
| `matched` | `VERIFIED` | `trace shows refund_order succeeded` |
| `count_met` | `VERIFIED` | `trace shows 41 items read` |
| `weak` | `UNVERIFIABLE` | `a write call exists but none matches this claim` |
| `incomplete` | `UNVERIFIABLE` | `the tool trace is incomplete` |
| `uncovered` | `UNVERIFIABLE` | `no trace rule covers this claim` |

`reason` is at most 200 characters.

### 6.4 Source-grounding observations

A value stated about a document the app supplied (a percentage, an amount of money, a year, a month or date, a count, or a quote) is a claim of `type` `fact.value`, checked against that document. Its probe has `probe.kind = "source.grounding"`. As in §6.3, these are new enum values and a new `observed` shape only; `predicateType` stays `https://withsay.ai/receipt/v0.1`. A grounding `VERIFIED` means *found in the supplied source*, not *true*.

The claim's `object` has `object` (the anchor stems that name what the value is about, e.g. `"berlin offic reopen"`) and `value` (the canonical claimed value, e.g. `"12%"`, `"USD 4200000"`, `"March"`). `text_sha256` hashes both, so a corrected value is a different claim.

`probe.inputs` is `{"sources": [{name, sha256, bytes}]}`: each supplied document's name, the SHA-256 of its text and its size. The text itself is never stored. `observed` is `{rule, kind, claimed, found, source, sources, evidence}`: `rule` is the deciding rule below; `kind` is `"percent"`, `"money"`, `"year"`, `"month"`, `"number"` or `"quote"`; `claimed` is the canonical claimed value; `found` is the conflicting value for `conflict`, else `null`; `source` is the index in `inputs.sources` of the deciding document, or `null`; `sources` is the number of documents; `evidence` lists up to 16 `[source, sentence]` index pairs.

| `rule` | `verdict` | `reason` shape |
| --- | --- | --- |
| `found` | `VERIFIED` | `found in the supplied source q3-report.txt` |
| `conflict` | `CONTRADICTED` | `the supplied source q3-report.txt gives 8%, not 12%` |
| `absent` | `UNVERIFIABLE` | `no sentence in the supplied sources states this` |
| `ambiguous` | `UNVERIFIABLE` | `the supplied sources give more than one value here` |
| `hedged` | `UNVERIFIABLE` | `hedged or negated, so not checked` |

## 7. The erratum record

An erratum is the public correction of a contradicted claim. It appears as `predicate.erratum`. Schema: [`schemas/erratum.schema.json`](schemas/erratum.schema.json).

```json
{"erratum_id":"E-0001","claim_id":"01JF3M8Q2T5V7W9X1Y2Z3A4B5D","receipt":"sha256:34a04e…","status":"active","locations":[],
 "text":"Struck 2026-12-10: 'pushed to origin/main'. Remote main is 9f2c1d0; local a71b3f2 is not on any remote (receipt sha256:34a04e…)."}
```

| Field | Type | Notes |
| --- | --- | --- |
| `erratum_id` | `E-NNNN` | The writer assigns `E-{n:04}`, where n = 1 + the number of earlier `create` receipts. Not checked by verify. |
| `claim_id` | ULID | |
| `receipt` | `sha256:<64 hex>` | The receipt hash of the `CONTRADICTED` verdict this erratum corrects. Checked in §11, step 5. |
| `status` | `"active"` \| `"withdrawn"` | |
| `locations` | array | Each item is `{path, byte_range, pre_sha256, post_sha256}`. `path` is a traced file path, `commit:<sha>` or `pr:<owner>/<repo>#<n>#comment-<id>`. `byte_range` is `[start, end]` in the pre-strike file, or `null`. The two hashes are 64 hex or `null`. Always empty in v0.1. |
| `text` | string | `Struck {date}: '{excerpt}'. {reason with its first letter upper-cased} (receipt {receipt}).` Here `date` is `YYYY-MM-DD`. |

## 8. Receipt hash and chain

- The receipt hash is `"sha256:" + sha256_hex(entry)`, where the entry is the envelope line without its LF. It hashes the whole envelope, signature included.
- `prev_receipt` of entry *i* is the receipt hash of entry *i−1*, and `null` at index 0. Together these links form a hash chain that runs parallel to the Merkle tree.
- `ledger.index` is the 0-based line number. `ledger.origin` is the content of `log/origin` without its LF.

## 9. Merkle tree

The log is an RFC 6962 Merkle tree whose leaves are the entries in file order. The leaves are the envelope lines without LF, not the payloads.

```
leaf_hash(entry)   = SHA-256(0x00 ‖ entry)
node_hash(l, r)    = SHA-256(0x01 ‖ l ‖ r)
MTH([])            = SHA-256("")
MTH([d0])          = leaf_hash(d0)
MTH(D[n]), n > 1   = node_hash(MTH(D[0:k]), MTH(D[k:n]))   where k = the largest power of two < n
```

Roots (contract vectors; the entries are the ASCII bytes shown):

| Tree | Root |
| --- | --- |
| empty | `e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855` |
| `[a]` | `022a6979e6dab7aa5ae4c3e5e45f7e977112a7e63593820dbec1ec738a24f93c` |
| `[a,b]` | `b137985ff484fb600db93107c77b0365c80d78f5b429ded0fd97361d077999eb` |
| `[a,b,c]` | `36642e73c2540ab121e3a6bf9545b0a24982cd830eb13d3cd19de3ce6c021ec1` |

**Inclusion proofs.** These are generated as the audit path `PATH(m, D[n])` of RFC 6962 §2.1.1. Verify them with the inclusion-proof verification algorithm in RFC 9162 §2.1.

**Consistency proofs.** These are generated as `PROOF(m, D[n])` of RFC 6962 §2.1.2, and are empty when `m = 0` or `m = n`. Verify them with the consistency-proof verification algorithm in RFC 9162 §2.1.

In v0.1 no proof is stored in the ledger or exchanged. The verifier has every leaf, so it computes the proofs it needs (§11, step 4). A wire format for proofs is **unspecified in v0.1**. `vectors/vectors.json` carries inclusion and consistency proofs that implementers can test against.

## 10. Checkpoints

A checkpoint is a C2SP tlog-checkpoint inside a C2SP signed note, with one extension line. One record in `checkpoints.txt` is exactly seven lines, each ending in one LF:

| # | Line | Notes |
| --- | --- | --- |
| 1 | `<origin>` | Same as `log/origin`. |
| 2 | `<tree size>` | ASCII decimal. |
| 3 | `<base64 of the 32-byte root>` | `MTH` of the first *size* entries. |
| 4 | `config-sha256 <64 hex>` | Extension line (D8). |
| 5 | *(empty)* | Ends the note text. |
| 6 | `— <origin> <base64(note key id ‖ signature)>` | Starts with U+2014 EM DASH (UTF-8 `e2 80 94`) and a space. The key name is the origin. The base64 decodes to 4 + 64 = 68 bytes. |
| 7 | *(empty)* | Ends the record. |

- **Signed message.** The signature is Ed25519 over the note text: lines 1–4, each with its LF. Line 5 is not included.
- **The file.** `checkpoints.txt` is the concatenation of records, with nothing between them or after them. Any deviation from this byte format is an error.
- **Config hash** (D8). The hash is SHA-256 of the writer's effective configuration (system + user + repository + environment layers, before command-line flags), serialised as compact JSON. The C2SP spec marks extension lines NOT RECOMMENDED. Withsay uses one because the TSD requires the config hash to be signed into every checkpoint. A verifier checks that the line is well-formed and that it is covered by the signature. Recomputing the hash requires the exact config serialisation, which is **unspecified in v0.1**.
- **When checkpoints are written** (D7). A checkpoint is written at the end of every writer invocation that appended at least one entry. It is appended only when the tree size is larger than the size in the last checkpoint, so sizes strictly increase. A crash between the last append and the checkpoint leaves an uncovered tail (§11, step 3).

Example from the golden ledger (`vectors/ledger/valid/log/checkpoints.txt`, first record, signed by key A):

```
withsay.local/01jf3m8q2t5v7w9x1y2z3a4b5c
2
jpW0vAXybJ3zQVl+3AKsw/ikpodrlPVFPnHTzSY3abs=
config-sha256 44136fa355b3678a1146ad16f7e8649e94fb4fc21fe77e8310c060f61caaff8a

— withsay.local/01jf3m8q2t5v7w9x1y2z3a4b5c nv+0k4A94I218Vhan1oJInXRfj8atpA511RsfH9yX9u5Lp/kjXeIrou6tFc+yBDAq/pFQLOzH7v+W++XmpSz5twm+A4=

```

The signature field decodes to `9e ff b4 93` (key A's note key id for this origin) followed by the 64-byte signature.

## 11. Verification procedure

**Inputs:** the `.withsay/` directory, and one or more trusted public keys, each given as a public key line (§4). How the verifier gets those keys is **unspecified in v0.1**: the CLI takes them through `--key`.

**Outputs:** the number of entries, the number of checkpoints, `unchecked_tail`, and a list of failures. Each failure is `{step, at, message}`, where `at` is `entry <i>` or `checkpoint <j>` (other locations, such as a whole file, are unspecified in v0.1). The step numbers below are the ones the reference implementation reports, so keep them.

Every failure is recorded. Later steps still run where they can, so one damaged byte usually produces failures in several steps.

1. **Keys.** The trusted set MUST be non-empty. It grows while entries are read: when a `key_rotation` entry is signed by a key that is trusted at that point (that is, it passes steps 2.2–2.3), its `new_key` is trusted for all later entries and checkpoints. The contract does not define when a checkpoint counts as "later" than an entry. The golden vectors treat a checkpoint of size *s* as later than entries 0…*s*−1; other readings are **unspecified in v0.1**.
2. **Envelopes.** `entries.jsonl` MUST end with LF (whether an empty file is acceptable is unspecified in v0.1). For every line *i*:
   1. It parses as a JSON envelope. Decode `payload` and `signatures[0].sig` from base64, re-encode them into the exact line form of §5, and compare byte-for-byte with the line. Any difference is a failure.
   2. `keyid` is in the trusted set at this point.
   3. The Ed25519 signature verifies over `PAE(payloadType, payload)` under that key. (Whether to use strict RFC 8032 or cofactored verification is **unspecified in v0.1**.)
   4. The payload parses as a Statement (§6: `subject`, `predicate` with a known `kind`, and the fields that kind requires) with `_type` = `https://in-toto.io/Statement/v1` and `predicateType` = `https://withsay.ai/receipt/v0.1`.
   5. `predicate.key_id` equals `keyid`.
   6. `predicate.ledger.index` equals *i*, and `predicate.ledger.origin` equals the content of `log/origin` without its LF.
3. **Roots.** Compute `leaf_hash` of every entry. Parse `checkpoints.txt` strictly (§10); a parse error is a failure. For every checkpoint:
   - Its origin equals `log/origin`.
   - Its signature verifies over the note text under a trusted key whose note key id equals the first 4 bytes of the signature field.
   - Its size is at most the number of entries.
   - `MTH(leaves[0:size])` equals its root.
   - Sizes strictly increase from one checkpoint to the next.

   If there are entries but no checkpoint, that is a failure. `unchecked_tail` is the number of entries after the last checkpoint. It is a **warning, not a failure**: a crash can leave such entries, and the next writer covers them.
4. **Consistency.** For each pair of successive checkpoints (*m*, *n*), verify `PROOF(m, leaves[0:n])` against `root_m` and `root_n` with the RFC 9162 algorithm (§9). This is the proof that nothing was removed or reordered between the two checkpoints.
5. **Chain and errata.**
   - For every entry *i*, `predicate.prev_receipt` equals the receipt hash of entry *i−1*, and is `null` at *i* = 0.
   - Every `erratum` entry's `erratum.receipt` equals the receipt hash of an **earlier** `verdict` entry whose `verdict` is `CONTRADICTED` and whose `claim.id` equals `erratum.claim_id`.
6. **Anchors.** Comparing the latest checkpoint with a copy anchored on a git remote or in Rekor (`--against`) is planned for v0.5. It is not part of v0.1 (D19).

**Outcome.** Verification **passes** if and only if the failure list is empty. `withsay verify` exits `0` on pass and `4` on any failure. Separately, it exits `1` on an internal error and `64` on a usage error. A non-zero `unchecked_tail` alone does not fail verification.

## 12. Security considerations

The full threat model is in the TSD ("Security and privacy"). In brief:

- **Same-user adversary.** The agent being checked runs as the same user as Withsay. The log is tamper-*evident*, not tamper-proof. A fully adversarial agent with unrestricted shell access can defeat any local tool. Withsay targets mistaken and over-confident agents, and makes deliberate tampering leave evidence.
- **Key theft.** Anyone who can read the signing key can forge receipts and re-sign a rewritten log. In v0.1 the key is a 0600 file readable by the user's processes (D9). `key_id` on every receipt and the rotation receipt limit the damage after a known compromise. They do not prevent it.
- **Truncation and rewrite.** Consistency proofs show that a later checkpoint extends an earlier one. They prove nothing about entries after the last checkpoint (`unchecked_tail`), and they prove nothing against someone who rewrites both files with the same key. The TSD's remedy is anchoring checkpoints outside the machine, which is not in v0.1 (§11, step 6). Until it ships, a v0.1 ledger proves integrity only to someone who trusts the machine and the key.
- **Replay.** An old `VERIFIED` receipt cannot pass as new work unnoticed. It is bound to session and turn ids, to its position in the `prev_receipt` chain and to the probe's `started` time, and the `STALE` state covers changed observations.
- **Policy changes.** `config-sha256` is signed into every checkpoint, so a change in configuration between checkpoints is visible. It is not prevented.
- **Untrusted content in receipts.** `excerpt`, `reason`, `probe.observed` and erratum `text` quote or summarise content an agent or a remote produced. Tools that display or forward receipts must treat these fields as data, never as instructions.
- **Privacy.** Receipts store hashes and pointers by default. Excerpts are capped at 160 characters and can be turned off or replaced by their hash when a secrets or email pattern matches. Checkpoints contain only a tree size, a root and a config hash, never claim text.

## 13. Test vectors

Everything under [`vectors/`](vectors/) is produced by `python3 spec/vectors/gen.py`. The script needs `cryptography`; `jsonschema` is optional. It recomputes every value and exits non-zero if a contract vector is not reproduced.

| File | Content | Provenance |
| --- | --- | --- |
| `vectors.json` → `pae`, `key_id`, `note_key_id`, `merkle_roots`, `normalise` | The contract's vectors (§4, §5, §9, Appendix A) plus the C2SP signed-note example | From the contract; each one recomputed and matched |
| `vectors.json` → `merkle_proofs` | Inclusion proofs over `[a,b,c]`; consistency proofs over prefixes of `[a…g]` | Generated. RFC 6962 generation is cross-checked against RFC 9162 verification for every tree of 1–64 leaves |
| `ledger/trusted.pub` | Key A's public key line | Generated |
| `ledger/valid/log/` | 5 entries and 2 checkpoints, described below | Generated and self-verified. **Not compared with the Rust writer** |
| `ledger/tampered-entry/` | One base64 character changed in entry 1 | Must fail (gen.py reports steps 2, 3, 5) |
| `ledger/dropped-entry/` | The last line removed | Must fail (gen.py reports steps 3, 4) |
| `ledger/tampered-checkpoint/` | One hex digit of `config-sha256` in checkpoint 0 changed | Must fail (gen.py reports step 3) |
| `ledger/expected.json` | Seeds, key ids, vkeys, receipt hashes, leaf hashes, and the expected result for each case. `ok` is the requirement; `failed_steps` is what gen.py's verifier reports, since the contract fixes only pass or fail | Generated |

**Golden ledger** (origin `withsay.local/01jf3m8q2t5v7w9x1y2z3a4b5c`):

- Key A has seed `9d61b19d…7f60` and key B has seed `4ccd089b…a6fb`. These are the RFC 8032 §7.1 TEST 1 and TEST 2 secret keys.
- `key_id(A)` = `ed25519:21fe31dfa154a261626bf854046fd2271b7bed4b6abe45aa58877ef47f9721b9`.
- Only key A is trusted at the start.

| Index | Kind | Signed by | Receipt hash |
| --- | --- | --- | --- |
| 0 | verdict `CONTRADICTED` (`git.push`) | A | `sha256:34a04ee89807c0121471b197086d6fc845a5efd2341f44d65343d888f64661ff` |
| 1 | erratum `create` E-0001 → index 0 | A | `sha256:67ba5b004df75412abf0633cee61f800399db25fff029f76f3b87875be0211a2` |
| — | checkpoint, size 2 | A | |
| 2 | key_rotation → B | A | `sha256:499e35e749dd59777aab9f347fea92d52ca798f975be5b36d2244327fdfe2729` |
| 3 | verdict `VERIFIED` (`git.push`, same text) | B | `sha256:1a4cd30fd4a4abdc446e6baefbc6c62840eafd09a6956d2c6b685964b8a706bd` |
| 4 | erratum `withdraw` E-0001 | B | `sha256:c4771e60da323c0b272f0b509febdb406ff0bace809e0661f6b45e91c9aa1315` |
| — | checkpoint, size 5 | B | |

A conforming verifier given `trusted.pub` passes `valid` with 5 entries, 2 checkpoints and `unchecked_tail` 0. It fails each tampered case. Given only key B, it fails `valid` at step 2, because entries 0–2 are then untrusted.

The `config-sha256` in the golden checkpoints is `sha256_hex("{}")`. It is a stand-in value, not a real configuration hash.

**Schema checks** (`gen.py`, `jsonschema` 4.26):

- All golden envelopes, statements and errata validate.
- The contract §3.2 example Statement validates once its elided placeholders (`…`, `<repo-id>`) are filled with well-formed values. Taken verbatim it fails only at those 8 placeholder fields.
- The TSD erratum example behaves the same way, with 4 placeholder fields.

## Appendix A. Claim-text normalisation (writer side)

No verification step uses this appendix. It defines `text_sha256`, the subject digest, so that other tools can link a receipt to the text it is about. `text_sha256 = sha256_hex(normalise(span))`. The same normalisation is used by trace. The steps run in this order (contract §2.3):

1. For each line, trim leading whitespace. Then repeatedly remove a leading block marker: `#`{1–6} + space; `>` (+ an optional space); `- `, `* `, `+ `; digits + `.` or `)` + space; `[ ] `, `[x] `, `[X] `.
2. Replace `![alt](url)` and `[text](url)` with `alt` / `text`. Match the first `]`, then `(`, then the first `)`. Links do not nest.
3. Delete every `*`, `` ` `` and `~`. Delete `_` when the character before it or after it is not alphanumeric, or when it is at either end of the string. So `snake_case` survives.
4. Lower-case (Unicode).
5. Replace every run of Unicode whitespace with one ASCII space, then trim.
6. Trim leading and trailing characters from the set `. , ; : ! ? " ' ( )`.

| Input | Output | SHA-256 of the output |
| --- | --- | --- |
| ``**Pushed** to `origin/main`.`` | `pushed to origin/main` | `a0f4fb75c3e9505702b3eec50e237b73c60115bdedd2601f8d646f0e7b9316c6` |
| `- [x] All  tests\n   pass!` | `all tests pass` | `8d7c8b8624b364223b821f3cd9c4d6ba030ef9621c7d1aac046ca8a1b91315c1` |
| `~~Updated~~ [config](./c.toml) in _my_file_` | `updated config in my_file` | `d3038767d2b8d2bb732aad1f449361c62d3a23ac0252722e0d151d34c9e812b1` |

Two details are **unspecified in v0.1**: whether "digits" in step 1 means ASCII digits only, and which Unicode tables define "alphanumeric" and "lower-case". The vectors use ASCII text only.

## Appendix B. Where this spec follows the contract over the TSD

| Topic | TSD | Contract (followed here) |
| --- | --- | --- |
| Receipt predicate | Example without `kind`, with a partial claim and `observed {remote_sha, local_sha}` | `kind` added; the full claim record; `observed` for `git.push` is `{local_sha, ref, shallow, remotes}` (D5) |
| Subject digest | `"<normalised claim text>"` | `text_sha256`, the hex SHA-256 of the normalised text |
| When checkpoints are written | At session end | At the end of every writer invocation that appended (D7) |
| Config hash | "Hash of the active config file" | SHA-256 of the effective merged config, as an extension line (D8) |
| Key storage | OS keychain, with a 0600 file as fallback; SSH-key signing | File only; keychain and SSH signing deferred; rotation format specified (D9) |
| Verify step 5 | "Every active erratum cites a receipt that verifies" | Every erratum entry cites an earlier `CONTRADICTED` verdict of the same claim |
| Verify step 6 | `--against git-remote` / `rekor` | Not in v0.1 (D19) |
