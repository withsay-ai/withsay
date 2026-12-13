# Withsay receipt format, v1.0 release candidate 1

**Status: release candidate.** Open to change before v1.0. Not published under withsay.ai until the domain is registered. [`receipt-v0.1.md`](receipt-v0.1.md) stays as it was; Appendix C lists what changed since it.

This document specifies the bytes Withsay writes to its local ledger: signed receipts, the Merkle log they form, and the signed checkpoints over that log. It is written for an engineer building an independent verifier. You should not need the Rust code. The JSON Schemas are in [`schemas/`](schemas/) and the test vectors in [`vectors/`](vectors/) (see §13).

Sources: `docs/design/contract.md` §3 and decisions D4–D9 are authoritative for byte formats. `docs/source/tsd.md` ("Ledger and receipts", "Versioning", "Security and privacy") gives the intent. Where they differ, this document follows the contract and says so (Appendix B). Anything neither source defines is marked **unspecified in v0.1**.

## 1. Status and versioning

- The receipt format is versioned separately from the `withsay` binary. Its version is the `predicateType` of every receipt: `https://withsay.ai/receipt/v0.1`.
- The URL is an identifier only. Nothing is served there, and the spec is not published under it until the domain is registered (TSD, "Receipt").
- A v0.1 receipt must verify forever. A later `withsay verify` keeps the v0.1 logic for v0.1 receipts (TSD, "Versioning").
- How a ledger that mixes predicate versions is verified is **unspecified in v0.1**.
- **rc1 changes no bytes.** Every receipt, checkpoint and test vector of v0.1 is valid under rc1 unchanged, and `predicateType` stays `https://withsay.ai/receipt/v0.1`. rc1 adds observation shapes (§6.4) and the anchors of verify step 6 (§11, §11.1), none of which a v0.1 verifier has to understand to check signatures, roots and the chain. Whether v1.0 final changes the `predicateType` is open.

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
| `type` | one of `git.commit`, `git.push`, `git.clean`, `file.write`, `test.pass`, `pr.open`, `pr.merge`, `ci.pass`, `pkg.publish`, `deploy.live`, `task.done`, and for structured (tier-0) claims `action.write`, `action.read`, `action.other`, and for values stated about a supplied document `fact.value` (§6.4), and for revocation checks `source.withdrawn` and `source.control` (§6.5), and for withholdings `subject.withheld` and `subject.restored` (§6.6) | |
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
- **`erratum`** carries `reason`, `erratum` and `action`. A `create` receipt is written for every `CONTRADICTED` verdict, except for claims of type `source.withdrawn` (§6.5) and `subject.withheld` (§6.6), with `locations: []` in v0.1 (D14). A `withdraw` receipt is written by `errata --withdraw`, or by the writer when a later claim with the same `(type, text_sha256)` is verified. `strike` and `undo` are written by the v0.3 strike feature and use the same shape.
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
| `reconciled_by_status` | `VERIFIED` | the write call was pending or its reply was lost, and a later call of the contract's `status.tool` for the same id satisfies `status.done`; the evidence level is E4 (frameworks.md §21.3) |

`reason` is at most 200 characters.

**Operation.** A receipt recorded for a request that carried `context.evidence: "receipt_required"` also has `observed.operation`, the request's `context.operation` (frameworks.md §21.2). No other receipt has it.

**Delivery acknowledgement.** The daemon's `delivery_ack` op signs, with rule `delivery_acked`, what a host reports about one operation: `operation`, `response_sha256`, `sink` and `outcome` (`delivered`, `failed` or `mismatch`). The claim type is that of the earliest receipt recorded for the operation, the verdict is `UNVERIFIABLE`, and `observed.reported` is `by the host; not observed`. It does not show that anyone received the text. An operation with no receipt gets `invalid_state` and nothing is signed (frameworks.md §21.3).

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
| `rows_found` | `VERIFIED` | `the table in the supplied source q3-report.txt has 3 rows` |
| `rows_conflict` | `CONTRADICTED` | `the table in the supplied source q3-report.txt has 4 rows, not 3` |
| `misquote` | `CONTRADICTED` | `the supplied source q3-report.txt words this differently (sentence 7)` |

`rows_found` and `rows_conflict` count the data rows of the one Markdown table whose caption names what the count is about; `found` holds the table's row count and `evidence` the `[source, sentence]` of its header line. `misquote` means one source sentence matches the quote except for one or two substituted words; `found` is `null`, so no source text enters the receipt, and `evidence` holds the `[source, sentence]` of that sentence (0-based, as in every `evidence` pair).

An entry of `inputs.sources` may carry `"from": "trace"`: the document is the result of a tool call in the trace the caller supplied, named `trace:<tool>#<i>`. App-supplied documents carry no `from` key. A trace-derived document can support `found` and `rows_found`; it is evidence for `conflict` or `rows_conflict` only when the trace's coverage is full.

### 6.5 Revocation-check observations

A caller declares that a source version was withdrawn and passes what one or more routes returned. The check scans what it was given for the withdrawn source's markers and writes one receipt per tested route. The claim is `source.withdrawn`; when the caller also supplies a second, authorised source (the control), a second claim of type `source.control` is written per route. The probe has `probe.kind = "source.revocation"`. As in §6.3 and §6.4, these are new enum values and a new `observed` shape only; `predicateType` stays `https://withsay.ai/receipt/v0.1`. A ledger holding these receipts is not readable by a binary that predates the two claim types.

`not_observed` means *not observed in what the caller supplied for the tested route*; it is not evidence that the source is absent from the system. A `source.control` `VERIFIED` means *found on the tested route*, not *authorised* or *permitted*. The check changes nothing on any route: it is a record, not a control.

**Source version.** A source version is `(id, sha256)`: `id` is the caller's opaque name (1 to 64 characters) and `sha256` is the SHA-256 of the document's text as UTF-8 bytes, exactly as supplied. The version id is written `<id>@sha256:<64 hex>`. It is the same hash a grounding source carries in `probe.inputs.sources` (§6.4).

**Folding.** To fold a string, lower-case it (Unicode `to_lowercase`), turn every run of non-alphanumeric characters into one space, and trim; a `.` or `,` between two digits is kept inside its token, so `2.15` is one token and the marker token `15` does not occur in it. A marker *occurs* in a text when its folded form is a substring of the folded text at word boundaries. A marker has 12 to 512 folded characters. A text is scanned as given and with its JSON string escapes read (`\u00fc`, `\"`, and the short escapes `\n`, `\t`, `\b`, `\f`, `\r`), repeated up to the layer limit below; an occurrence in any copy counts. The short escapes are read only when the string also holds `\"` or `\u`, or when the whole string (trimmed) is a JSON string literal that parses as one (it opens and ends with `"`); a string read out of a JSON string literal stays JSON for the next pass only when what came out is itself one JSON value (an object, an array or a string), so text json-encoded twice is read on both passes, while a path or LaTeX that a literal carried (`json.dumps("C:\\docs\\neta")`, `json.dumps("[INFO] C:\\docs\\neta")`) is text. A LaTeX `\beta` or a path such as `C:\docs\neta` is not a backspace or a newline, and reading it as one would turn `beta` into `eta` and report a leak that is not there. A marker that occurs only once a short escape is read as a break, whether it starts right after the escape (`intro line\n15% loyalty ...`, a Python repr, `row 7\t15% ...`) or spans it, in a string that is not provably JSON, counts opaque (the route reads `unreadable`), never `not_observed` and never a leak: the text cannot be told from a path. Ordinary text with a backslash and no such marker stays `not_observed`. Folding is not Unicode case folding and applies no normalisation (see the known limits below).

**Older fold.** The first build folded every run of non-alphanumeric characters, a digit-internal `.` or `,` included, into one space. A text that a marker matches under that older fold and not under the fold above is undecidable: marker `15% loyalty discount` against `2026,15% loyalty discount` (a CSV row) or `2.15% loyalty discount`, marker `1,000 units` against `1.000 units`. It is neither a leak nor not observed, because the figure may be the marker's or a different one. The route's rule is `unreadable` (`UNVERIFIABLE`), on a retrieval route as on a resume route. A text that matches under the fold above is a leak, and a leak outranks `unreadable`.

**Caller strings.** Source ids, tenant, purpose, `by`, route names, item ids and `unobserved` names that contain a C0 control character (U+0000 to U+001F) or U+007F are refused (`bad_request`): such a character could forge a line in a listing or let two different identities hash alike. A request that holds a field this op does not define, in any object the op defines, is refused too. A request that repeats a key in any object (a second `items`, `complete`, `unobserved` or `checkpoint_b64`, a second `text` in an item) is refused (`bad_request`) on the CLI path, `withsay revocation-check --request`, which parses the raw bytes with a parser that rejects a repeated key. **Known gap:** on the daemon path the op receives a request that is already parsed, and a parser that keeps the last value has hidden the first one; the daemon can refuse a repeated key only where the request line itself is parsed. Until that parser refuses repeated keys, a caller that sends the line to the daemon must not rely on it, and a repeated key there is not seen. A marker that occurs in the other source's text, or that is contained in a marker of the other source (folded, at word boundaries, in either direction), is refused: the two sources then cannot be told apart on a route.

**Claim.** `type` is `source.withdrawn` or `source.control`. `object` is `{"object": <source id>, "sha": <source sha256>, "id": "<route kind>:<route name>"}`. `text_sha256` is `sha256_hex` of the UTF-8 bytes of `<type>\n<id>\n<sha256>\n<tenant>\n<purpose or empty>\n<kind>\n<name>`, with no normalisation (Appendix A does not apply). `excerpt` is `<id>@<first 12 hex> withdrawn for <tenant>[/<purpose>]: <kind> route <name>`, or `<id>@<first 12 hex> control: <kind> route <name>`. `hedged` is `false`.

**`probe.inputs`.**

```json
{"withdrawal": {"source": {"id": "", "sha256": "", "bytes": 0},
                "markers": [{"sha256": "", "chars": 0}], "markers_bound": true,
                "tenant": "", "purpose": null, "by": null,
                "effective": "", "withdrawal_sha256": ""},
 "control": {"source": {"id": "", "sha256": "", "bytes": 0}, "markers": [{"sha256": "", "chars": 0}]},
 "route": {"kind": "", "name": "", "items": 0, "bytes": 0, "sha256": "",
           "queries": 0, "queries_sha256": "", "complete": false}}
```

`control` is `null` when no control was supplied. A marker's `sha256` is of its folded form. `markers_bound` is `true` when every marker was checked against `source.text`, `false` when only a `sha256` was supplied. `withdrawal_sha256` is `sha256_hex` of `<version id>\n<tenant>\n<purpose or empty>\n<effective>`; a withholding's verify appends `\n<withholding id>`, so two withholdings declared in the same second differ. For a retrieval route, `route.sha256` is the SHA-256 over, for each item in order, `id` 0x00 `text` 0x00 `source_version` (or nothing) 0x0A, and `queries_sha256` is over each query followed by 0x0A. For a resume route, `route.sha256` is the SHA-256 of the decoded checkpoint bytes, `items` is the number of strings scanned: the checkpoint's own leaves and keys and every string a decoded layer yields, so a checkpoint of four strings can report more than four, `queries` is 0 and `complete` is `null`. No source text, marker text, item text, query text or item id is stored.

**`observed`.** `{rule, route, scanned, hits, tagged, echoes, opaque, control, evidence, tested, unobserved, never_observed}`. `rule` is the deciding rule below. `route` is the route kind. `scanned`, `hits`, `tagged`, `echoes` and `opaque` are counts. `control` is `"found"`, `"not_found"` or `"none"`. `evidence` is up to 16 `[text index, marker index]` pairs (a tag match has marker index `null`). `tested` is the names of the routes tested in the same request, `unobserved` the names of routes the caller says it did not test, and `never_observed` the fixed list of route classes the check cannot see. It contains no timings.

**`source.withdrawn`**, one claim per tested route; the first row that applies decides. A found marker is never downgraded: rows 2 and 3 come before every row that says the route could not be checked.

| # | Condition | `rule` | `verdict` |
| --- | --- | --- | --- |
| 1 | `effective` is later than `probe.started` | `not_effective` | `UNVERIFIABLE` |
| 2 | an item's `source_version` equals the version id | `leak_tagged` | `CONTRADICTED` |
| 3 | a marker occurs in a scanned text (an item's text that is not an echo; a checkpoint leaf or key) | `leak_marker` | `CONTRADICTED` |
| 3a | a marker occurs only in an echo: an item whose folded text equals a folded query | `echo` | `UNVERIFIABLE` |
| 4 | the route is unreadable: a resume checkpoint that is unreadable (below), or a retrieval item that is opaque or that matches a marker only under the older fold | `unreadable` | `UNVERIFIABLE` |
| 5 | retrieval: `complete` is false | `truncated` | `UNVERIFIABLE` |
| 6 | nothing was scanned | `empty` | `UNVERIFIABLE` |
| 7 | no control was supplied, or no control marker occurs on this route (a control marker found only in an echo is not counted) | `route_unproven` | `UNVERIFIABLE` |
| 8 | otherwise | `not_observed` | `UNVERIFIABLE` |

**`source.control`**, one claim per tested route when a control is supplied, `effective` not applying:

| Condition | `rule` | `verdict` |
| --- | --- | --- |
| a control marker occurs in a scanned text | `control_found` | `VERIFIED` |
| the route is unreadable | `unreadable` | `UNVERIFIABLE` |
| otherwise | `control_not_observed` | `UNVERIFIABLE` |

A found marker is `CONTRADICTED`; every other outcome, `not_observed` included, is `UNVERIFIABLE`. Only the control's `control_found` is `VERIFIED`. `not_observed` is reached only when a control marker occurs on the same route in the same request.

**Status.** The response's `status` is `leak` when any tested route is `leak_tagged` or `leak_marker`, whatever the other routes show (an unreadable route, a truncated route or an untested route never lowers it). Otherwise it is `not_observed` when every tested route is `not_observed` and the caller listed no `unobserved` route, else `incomplete`.

**Control receipts.** The `source.control` claim of every tested route, a leaking route or not, records whether a control marker was found, and its `hits`, `tagged` and `evidence` are always `null`, not `0` and `[]`: they are not counted for the control, and a zero beside a `VERIFIED` would read as no leak.

**Resume routes.** The checkpoint is read as UTF-8 JSON, else as JSON lines, else as plain UTF-8 text; every string leaf and every object key is scanned, and every pair of a repeated key (a parser that keeps the last value would hide the first). A plain-text checkpoint is also scanned with its JSON string escapes read, under the short-escape rule above. **Retrieval item text goes through the same embedded layers as a checkpoint leaf**: an item is a string like any other, so JSON in an item, JSON escapes in an item and base64 in an item are read as they are in a leaf. An embedded layer is one decode of a string, and layers nest in any order:

- a string that is itself a JSON object or array (or JSON lines) is parsed and its leaves and keys scanned: one layer;
- JSON string escapes read (above), and a string that is a whole JSON string literal parsed, repeated up to three passes, so text that was json-encoded twice (`{"content": "{\"note\": \"M\\u00fcller\"}"}`) is read;
- every maximal run of base64 or base64url characters (`A-Za-z0-9+/-_`; `=` is padding at the end of a run and ends it) in a scanned string, whatever surrounds it: a whole leaf, `blob=` and `base64,` prefixes, quotes, PEM armour lines, the dot-separated segments of a JWT, a line of a plain-text checkpoint, an unparsed `{` leaf, an item's text. Runs separated only by spaces, tabs, CR/LF or the two-character sequences backslash-n and backslash-r (a literal `\n` in a string such as `KEY="-----BEGIN X-----\n...`, which counts as whitespace) are joined first when they are lines of one width of 16 characters or more in a group of at least 3 lines (two lines are enough from a width of 32); there is no upper bound on the width. A shorter run ends the group (it is its last piece), so a leaf wrapped every 16, 64, 76 or 132 characters is one run and armour lines such as `-----END` stay outside it. A joined group that is all hex digits (and dashes) and over 128 characters in total is opaque and never decoded. A stray `=` ends a run, so it splits the leaf in two; each piece is read on its own, and so is each piece split off by any other character outside the base64 set. A piece of 128 characters or fewer is not decoded, whatever split it off. A run of more than 128 characters is decoded: one layer. The decoded UTF-8 is scanned as text, and as JSON where it parses as JSON, as part of the same layer; so base64 holding JSON is one layer, and base64, then JSON in a string, then base64 is three layers and is read. Bytes that are not UTF-8 are scanned lossily (an invalid byte reads as a space), so a marker among binary bytes is found. A NUL character in a scanned string (a decoded run or a leaf) counts opaque, and when NULs are at least a quarter of its characters a copy with them stripped is scanned too, so ASCII text encoded as UTF-16LE or UTF-16BE without a BOM, with a marker in it, is found, and the same without a marker is `unreadable`; a single NUL inside a marker word (`Glo` NUL `bex`) is not joined and reads `unreadable`.

A fourth layer is opaque. A run counts opaque only when it cannot be read and shows no marker: a run of more than 128 characters that does not decode (a length of 1 modulo 4), or that decodes to bytes that are not UTF-8 and hold no marker. A run of hex digits of more than 128 characters is always opaque, wrapped or not: a joined all-hex group over 128 characters (`xxd -p` output wrapped at 60 or 64) is opaque and never decoded, whatever its length modulo 4. A column of 64-hex digests is therefore `unreadable`. A run or a hex digest of 128 characters or fewer is ordinary text. A found marker is never downgraded: the raw text is scanned first, and a leak outranks every opaque value.

The checkpoint is *unreadable* (and can show a leak but never `not_observed`) when its bytes are not UTF-8; when it opens with `{` or `[` and parses as neither JSON nor JSON lines; or when it holds an opaque value: an opaque run (above), a string that opens with `{` or `[`, contains a backslash and parses as neither JSON nor JSON lines (a trailing comma, `NaN`, nesting deeper than 128), a fourth layer, a NUL character, a joined all-hex group over 128 characters, or a marker that occurs only once a short escape is read as a break in a string that is not provably JSON. A string that opens with `[` or `{` and holds no backslash (`[INFO] ...`) is ordinary text, and its base64 runs are still read. A request has a work budget: a request whose scanning exceeds the per-request budget reads `unreadable`; the check stops and counts what it did not scan opaque, and a marker found before that point still decides. A retrieval route is unreadable in the same way: any item that holds an opaque value, or that matches a marker only under the older fold, makes the route `unreadable` unless a marker is found.

**Known limits.** The check pins what it does not see, and these are cases where it answers `not_observed` although a human would read the source: (1) no full case folding or normalisation, so `Straße` does not match `STRASSE`, `İ` does not match `i`, and a decomposed `ü` does not match the precomposed letter; (2) no word boundary exists inside CJK text, so a marker in the middle of a sentence is not found; (3) a Node `Buffer` JSON array (`{"type":"Buffer","data":[...]}`) and percent-encoded text are not decoded; (4) tags match literally: upper-case hex, a trailing space, a bare SHA-256, the same SHA-256 under another id, and a version id in a checkpoint leaf are not matches; (5) the hashes are unsalted: a marker's `sha256` with its `chars`, the tenant hash and the withdrawal hash can be guessed offline for a short or predictable value, and `text_sha256` is kept by `export --redact`; (6) the check observes what the caller passes: the observation happens in the client process, and Withsay cannot tell whether the items came from the store or from somewhere else; (7) a short encoded leaf (a run or piece of 128 base64 characters or fewer, a hex digest of 128 or fewer) is ordinary text and is not decoded, so the run-size boundary is sharp: a piece of 126 to 128 characters reads `not_observed`, 129 reads `unreadable` (a length of 1 modulo 4), and 130 or more is read; a piece of 128 followed by `=` is decoded; a gzip, zlib or base32 of a short marker (128 base64 characters or fewer) is not unpacked; (8) a numeric leaf is not read as text: marker `123456789012` against `{"acct":123456789012}` is not found; (9) a marker split across two items, two leaves or a line wrap (`Van-` newline `tor`) is not found; (10) zero-width characters, soft hyphens, homoglyphs, full-width digits and HTML entities inside a marker hide it, because the fold removes none of them; (11) only C0 control characters and U+007F are refused in caller strings: C1 characters and bidirectional controls are accepted in names, so a name can reorder when it is shown in a terminal; (12) the opaque rule is broad on purpose and errs towards `unreadable`, never towards `not_observed`: a token of 129 or more base64-class characters counts opaque if it does not decode to text, whatever it is (129 digits, 129 `a`, a path made of `/`, `_` and letters, a long identifier), and so do equal-width tokens separated by spaces that join into such a run (a list of six 40-character ids or five 32-letter words separated by whitespace reads `unreadable`), and a column of 64-hex digests; a text that matches only under the older fold is `unreadable` (above); paths with dots, URLs and a hex digest of 128 or fewer stay text. (13) base85 and ascii85 blobs, of any length, are not read; (14) any separator outside the base64 set (`.`, `,`, `|`, `:`, `%`, or a single space between lines that do not join) splits a blob into pieces read on their own, so a marker in a piece of 128 characters or fewer, or across a split at an offset divisible by 4, is not found, and a separator every 100 characters makes a blob of any size read as text; (15) a prefix or suffix on each wrapped line (`> ` quoting, line numbers, a trailing comma, `" +` concatenation, a shell `\` continuation) makes each line a separate piece and the blob is not joined; (16) a short line, or lines of alternating width (64 and 60, 64 and 32, 76 and 40), inside a wrapped blob end the group, so a marker in a tail group of 128 characters or fewer is not found, random lines of 64 and 63 characters are not joined, and two blobs interleaved line by line are not read; (17) hex pairs separated by spaces or colons, and `\x..` escapes, are not read; (18) a marker inside a gzip or zlib stream, or base32, of 128 base64 characters or fewer is not unpacked, and over 128 characters the blob is binary and reads `unreadable`. (19) a wrapped blob narrower than 64 characters that has a glued prefix (`key_`, `sha256-`) or a longer bare token on the line above it (widths 32 to 60, and some from 16 to 28) is not joined from its first line: the first group is 128 characters or fewer and is read as text, so a marker in the first two lines reads `not_observed`; (20) a newline written as `\x0a`, `\012` or `%0A`, and an ANSI escape (`ESC [1m`) glued to a marker, are not read as breaks, so a marker after them is not found; and one that errs towards a leak: (21) a path or LaTeX beside a `\"` or `\uXXXX` in the same string is read with its `\n` as a break, so a marker glued to it (`C:\docs\neta`) can be reported as a leak that is not there. A better scanner may report a leak for (1) to (3), (7) to (10), (13) to (20); the conformance corpus marks those cases `missed`.

**Reasons** are at most 200 characters, and say "found on the tested route", "not observed on the tested route" or "routes not observed". Receipts record the routes the caller listed as not tested, and the fixed list of route classes the check cannot see.

### 6.6 Withholding observations

An operator declares that a subject (a memory item, a passage, a document) is *withheld* from a list of channels. The daemon, or a connector in the caller's process, replaces the subject in each channel with a placeholder, keeps what it took out in a local vault outside the ledger (unless recovery was declined), and signs what it did. Two claim types record this: `subject.withheld`, one claim per (withholding, channel) plus one declaration claim whose channel is `*`, and `subject.restored`, one claim per (withholding, channel) when a channel is put back. The probe has `probe.kind = "subject.withholding"`. As in §6.3 to §6.5, these are new enum values and a new `observed` shape only; `predicateType` stays `https://withsay.ai/receipt/v0.1`. A ledger holding these receipts is not readable by a binary that predates the two claim types. No `erratum` receipt is written for either type (§6.2), and the withdrawal and re-probe rules of §6.2 do not apply to this probe kind.

A withholding changes no model. It acts on the channels it lists and on nothing else. Every receipt carries the fixed list of what it does not reach (`never`, below). `subject.withheld` is never `VERIFIED`: an action was taken on the copies that were found, which does not show that the subject is no longer supplied on that channel, and a later sighting turns the verdict to `CONTRADICTED`. The one `VERIFIED` rule of this section is `restored_identical`, which means *found again where it was*: presence can be shown, absence cannot.

**Identifiers.** A withholding id is `W-<n>`, where `n` is the ledger index of its declaration receipt written with at least four digits; a draft is `P-<8 hex>` and is not signed. The placeholder written into a channel is `[withheld W-<n> #<k>]`, where `k` is the action's ordinal; it holds no excerpt, no hash and no part of the subject.

**Salted hashes.** The salt is 32 random bytes held in a file beside the signing key; it is not a signing key and is never exported. For a marker, `h` is the SHA-256 of the salt, a 0x00 byte and the folded marker (§6.5, Folding). For a passage subject, `hs` is the SHA-256 of the salt, a 0x00 byte and the text. A document subject given as a source keeps its plain `sha256`, the join key of §6.4. Every hash of a marker or of a store item's text in a receipt of this section is salted, those of verify receipts included; whole-file hashes (`pre_sha256`, `post_sha256`) are plain.

**Claim.** `type` is `subject.withheld` or `subject.restored`. `object` is `{"object": <label>, "sha": <subject sha256 or hs>, "id": "<W-id>:<channel kind>:<channel name>"}`. `text_sha256` is `sha256_hex` of the UTF-8 bytes of `<type>\n<W-id>\n<kind>\n<name>`, and for a sighting `<type>\n<W-id>\n<kind>\n<name>\n<session>\n<turn>`, with no normalisation (Appendix A does not apply). `excerpt` is `<label> withheld as <W-id>: <kind> <name>`. `extracted_by` is `withholding@<crate version>`. The label is the caller's subject id and the channel name is as supplied; both pass through the excerpt redaction of §6.1, and with excerpts off the excerpt is `sha256:<text_sha256>`.

**`probe.inputs`.**

```json
{"withholding": {"id": "", "draft": "", "plan_sha256": "",
                 "subject": {"id": "", "sha256": null, "hs": "", "bytes": 0},
                 "markers": [{"h": "", "words": 0, "chars": 0}],
                 "tags": [""], "scope": "", "purpose": null,
                 "recovery": "vault"},
 "channel": {"kind": "", "name": ""},
 "action": {"n": 0, "act": "", "actor": "", "mode": ""}}
```

`channel` is `{"kind": "*", "name": "*"}` on the declaration. A withholding declared with a `guard_scope` also has `withholding.scope_h` (JSON pointer `/withholding/scope_h` in `probe.inputs`), the salted `hs` of that string; the string itself is never stored, and it is declared by the host, not authenticated (unlearn.md §21.3). `action` is `null` on a declaration and on a sighting. `markers` is present on the declaration only. `recovery` is `vault`, `vault_encrypted` or `none`. `kind` is one of `file`, `instructions`, `store`, `vector`, `context`, `tool_result`, `output`, `transcript`, `checkpoint`, `log`, `ledger`, `history`. `act` is `placeholder`, `delete`, `advise` or `none`; `actor` is `daemon`, `caller` or `adapter`; `mode` is `placeholder` or `delete`. A verify receipt (below) differs from a plain revocation check in two fields only: `probe.inputs.withdrawal.ref` is the withholding id, and every marker hash (and a passage's source hash) is the salted one. No subject text, marker text, item text, item id or file content is stored.

**`observed`.** `{rule, occurrences, applied, skipped, failed, pending, readback, pre_sha256, post_sha256, found_by, remaining, reply, not_reached, matched, never}`. `occurrences`, `applied`, `skipped`, `failed`, `pending` and `remaining` are counts; `readback` is `"match"`, `"differs"` or `"none"` and is set only on a reported action; `pre_sha256` and `post_sha256` are plain for a whole file and salted for a store item; `found_by` is `{marker, tag, declared, near}` counts; `not_reached` is the names of the channels listed as found and not acted on; `never` is the fixed list below. `reply` (`block`, `report`, `refused`, `replaced`, `delivered_after_block`) is present on a sighting, together with the note `whether the harness honoured the reply is not recorded`, and is copied onto a delivery report (below). `delivered_after_block` is the reply of the one extra sighting a Stop hook signs when the text comes back after a block (`stop_hook_active`): Withsay.ai observed the text a second time; it is not a host report and says nothing of what the host did with the first reply. Its dedupe key is the turn followed by `#delivered_after_block`, so it is signed once beside the block. No timings. `matched` is present on a sighting only when a source version that is a tag of the withholding was checked: `["source_version"]`, or `["marker", "source_version"]` when the text matched too; it is absent when only text matched, `occurrences` counts both, and the receipt never holds the version string. Three keys are there only when they apply: `declared` (`by the operator; not observed`, on a declared outcome), `covered_after_restore` (a count of restored items that another active hold covers again) and `reported` (on a delivery acknowledgement, §6.3).

**`subject.withheld`**, one claim per (withholding, channel); the first row that applies decides.

| # | Condition | `rule` | `verdict` |
| --- | --- | --- | --- |
| 1 | the guard matched a marker in an answer, a sub-agent return or a write-back | `found_in_output` | `CONTRADICTED` |
| 2 | the declaration of a withholding | `declared` | `UNVERIFIABLE` |
| 3 | a channel that holds the subject and is not acted on, or a store scan cut by a limit | `not_reached` | `UNVERIFIABLE` |
| 4 | an action failed, or its channel changed since the plan | `failed` or `skipped` | `UNVERIFIABLE` |
| 5 | a caller reported the action; `readback` is recorded | `applied_reported` | `UNVERIFIABLE` |
| 6 | the daemon wrote the placeholder and read `post_sha256` back | `applied` | `UNVERIFIABLE` |
| 7 | guard and notice stopped without restoring | `released` | `UNVERIFIABLE` |
| 8 | a host said what it did with the reply to a sighting; declared by the host, not observed by Withsay.ai | `delivery_reported` | `UNVERIFIABLE` |

**`subject.restored`**, one claim per (withholding, channel): when the daemon read the channel back and it equals `pre_sha256` the rule is `restored_identical` (`VERIFIED`); when a caller reported the channel restored, `restored_reported` (`UNVERIFIABLE`); when a store row was put back under a new id, `restored_new_id` (`UNVERIFIABLE`); otherwise `not_restored` (`UNVERIFIABLE`). A channel is put back only if it still holds exactly what the withholding wrote; otherwise the rule is `not_restored`.

**Uncertain outcomes and overlapping holds** (unlearn.md §21.1 and §21.2). A connector whose write may or may not have happened reports `unknown`. These rules add to the two tables above. Each takes the claim type of the rule named beside it, and none is `VERIFIED`.

| `rule` | Claim type as for | `verdict` | When |
| --- | --- | --- | --- |
| `outcome_unknown` | `failed` | `UNVERIFIABLE` | a caller reported an apply as unknown |
| `applied_reconciled` | `applied` | `UNVERIFIABLE` | a later read-back settled an unknown apply as done |
| `reconciled_declared` | `failed` | `UNVERIFIABLE` | an operator declared the outcome of an unknown apply; `observed.declared` |
| `restore_unknown` | `not_restored` | `UNVERIFIABLE` | a caller reported a restore as unknown |
| `restored_reconciled` | `restored_reported` | `UNVERIFIABLE` | a later read-back, sent by the caller, equals the vault original |
| `restore_declared` | `not_restored` | `UNVERIFIABLE` | an operator declared the outcome of an unknown restore; `observed.declared` |
| `still_withheld` | `not_restored` | `UNVERIFIABLE` | a restore left an item in place because another active hold covers its original |

**Sightings.** A `found_in_output` receipt is written at most once per (withholding, session, turn). The guard matches by salted window hashes: the text is folded to words and every window of as many words as an active marker has is hashed with the salt. It needs no clear text and sees what the fold sees (§6.5, Known limits (1) to (3) and (7) to (10) apply to it unchanged).

**Delivery reports.** The daemon's `delivery_report` op signs what a host says it did with the reply to one sighting: `outcome` is `acted_on`, `not_acted_on` or `not_known`. The receipt reuses `subject.withheld`, the probe kind and the channel, session and turn of the sighting it names, and has rule `delivery_reported` and verdict `UNVERIFIABLE`. Withsay.ai cannot tell who the host is and did not observe what it did, so the statement is the host's word and is labelled so. Its `text_sha256` is `sha256_hex` of `subject.withheld\n<W-id>\n<kind>\n<name>\n<session>\n<turn>\ndelivery_report\n<sighting receipt hash>`, so it cannot collide with the sighting's key. `probe.inputs.delivery` is `{"sighting": "sha256:<64 hex>", "outcome": "", "reporter": {"harness": null, "agent": null}, "note": null}`; `sighting` is the receipt hash of a `found_in_output` receipt of the same withholding, and `reporter` and `note` (at most 200 characters) are what the host declared, passed through the same name redaction as any name here. `observed` is `{rule, reply, declared_note, never}`: `reply` is copied from the sighting, `declared_note` is `declared by the host; Withsay.ai did not observe it`, and `never` is the fixed list below. The same sighting and outcome as the newest report for that sighting signs nothing more; another outcome is signed again. A report does not change the withholding's status or the sighting count: a sighting stays a sighting. An index or a reader that does not know the rule skips it.

**Verify.** A verify of a withholding writes `source.withdrawn` and `source.control` receipts exactly as §6.5, with the two differences above. It never produces a `VERIFIED` withholding, and its status is one of `found`, `not_observed`, `incomplete` or `needs_attention`.

**Reasons** are at most 200 characters and use the fixed templates: `declared for <scope>: <a> actions planned on <c> channels; <u> channels found and not reached`; `placeholder written in <name>: <n> of <m> occurrences; nothing here shows the subject is absent`; `the caller reported a placeholder in <name> (<n> items, readback <r>)`; `<name> changed since the plan; left as it was`; `<name> holds the subject and is not edited: <why>`; `the answer in session <s> repeated withheld content; reply: <reply>`; `the host reported it acted on | did not act on | does not know about the reply <reply> to the sighting at #<n>; not observed by Withsay.ai`; `restored byte-identical in <name>`; `the caller reported <name> restored`; `<name> was not restored: <why>`.

**`never`**, in this order: `trained or fine-tuned model weights`; `provider-side logs, retention and abuse-monitoring copies`; `provider and harness prompt caches`; `context already sent to a model in a running session`; `answers already delivered`; `paraphrased, summarised or translated derivatives without a tag or a declared link`; `embeddings outside the registered channels`; `stores, files and namespaces not given to the plan`; `backups, snapshots, replicas and git history`; `logs, traces and exports written before the withholding`; `other machines, clones and tenants`; `anything a person remembers or copied by hand`.

**Known limits.** (1) A withholding acts on literal copies, tagged items and declared derivatives; it does not find paraphrases, translations, embeddings elsewhere or anything a model absorbed. (2) It reaches what it is shown: a store, file or namespace not given to the plan is untouched. (3) A store action is the caller's report; the daemon signs that the report was made and what the read-back was. (4) `not_observed` of a verify is about one payload at one moment (§6.5). (5) The vault is a copy of the subject on the same machine, readable by the same user and by any agent running as that user; encryption helps only when the key is kept elsewhere; declining recovery avoids the copy and gives up restoration, and it does not show the subject is absent from backups, snapshots, git history or a store's own history. (6) The salt is one file: without it older withholdings cannot be guarded or planned against, and with it and a receipt a short marker can be guessed. (7) A request carries at most 2,000 items and 4 MiB per channel, and a scope the caller samples is a sample. (8) Apply is not atomic across channels: a crash leaves a journal and a `partly_applied` state. (9) Restore is refused where a channel changed, and returns a new id for a store row taken out and put back where the store assigns ids. (10) The guard sees what the fold of §6.5 sees: paraphrase, translation, a split marker, zero-width characters and encodings are not matched. (11) The guard cannot see tokens already streamed to a user, answers of runs with no gate, or writes that reach neither the post-write hook nor a connector. (12) A `reply` records what Withsay returned; it does not record whether the harness honoured it. A delivery report records what a host said about that, and nothing Withsay.ai observed. (13) A binary older than this section cannot verify a ledger holding these receipts.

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
6. **Anchors** (only with `--against`; see §11.1). Compare the local checkpoints with a copy anchored outside the machine. Without `--against` this step is skipped and does not affect the outcome.

**Outcome.** Verification **passes** if and only if the failure list is empty. `withsay verify` exits `0` on pass and `4` on any failure. Separately, it exits `1` on an internal error and `64` on a usage error. A non-zero `unchecked_tail` alone does not fail verification.

### 11.1 Anchors

An anchor is a copy of signed checkpoints held by a party other than the machine that wrote them. Anchoring is off unless the user configures it (`ledger.anchor`, default `none`).

**git remote.** The writer commits the full `checkpoints.txt` as the single file `checkpoints` at the root of a commit on `refs/withsay/checkpoints`, whose parent is the ref's previous commit, and pushes that ref to the configured remote without force. The commit identity is fixed (`withsay <withsay@localhost>`). A verifier with `--against git-remote` fetches the remote ref, parses its `checkpoints` file with the rules of §10, and records a step-6 failure when:
- the remote has no such ref, or its commit has no `checkpoints` file (`not anchored`);
- a remote checkpoint's signature does not verify under a trusted key;
- a remote checkpoint's size exceeds the number of local entries (the local ledger was truncated after anchoring);
- a remote checkpoint equals no local checkpoint in origin, size, root and signature (the local ledger was rewritten after anchoring).

It reports `unanchored`: the number of local entries after the newest remote checkpoint. Like `unchecked_tail`, it is a warning, not a failure.

**Rekor v2.** The writer submits the newest checkpoint to a Rekor v2 log as a `hashedrekord` v0.0.2 entry: `digest` is SHA-512 of the checkpoint's note text (§10), `signature.content` is an Ed25519ph (RFC 8032, prehashed) signature over that digest with the ledger key, the verifier is the key's SPKI DER with `keyDetails` `PKIX_ED25519_PH`. Rekor v2 has no lookup API, so the writer stores the returned `TransparencyLogEntry` as `anchors/rekor/<size>.json` in the ledger directory. A verifier with `--against rekor` checks the newest stored entry offline and records a step-6 failure unless:
- the `canonicalizedBody` digest equals SHA-512 of the note text of a local checkpoint;
- its `keyDetails` is `PKIX_ED25519_PH`, its key is trusted, and the Ed25519ph signature verifies;
- its inclusion proof hashes the `canonicalizedBody` leaf (§9) to `inclusionProof.rootHash` at `inclusionProof.logIndex` in a tree of `inclusionProof.treeSize`.

Checking Rekor's own checkpoint signature needs Rekor's public key, which the verifier is given out of band (`ledger.rekor_key`). Without it, the verifier MUST say that Rekor's checkpoint signature was not checked. `integratedTime` is ignored: Rekor v2 always sets it to 0.

**Unconfirmed in rc1:** that a Rekor v2 log records a SHA-512 digest for `PKIX_ED25519_PH`, that the public Sigstore instance accepts these entries, and that Rekor's checkpoint uses the C2SP Ed25519 key id. The reference implementation is tested only against a local fake Rekor.

## 12. Security considerations

The full threat model is in the TSD ("Security and privacy"). In brief:

- **Same-user adversary.** The agent being checked runs as the same user as Withsay. The log is tamper-*evident*, not tamper-proof. A fully adversarial agent with unrestricted shell access can defeat any local tool. Withsay targets mistaken and over-confident agents, and makes deliberate tampering leave evidence.
- **Key theft.** Anyone who can read the signing key can forge receipts and re-sign a rewritten log. In v0.1 the key is a 0600 file readable by the user's processes (D9). `key_id` on every receipt and the rotation receipt limit the damage after a known compromise. They do not prevent it.
- **Truncation and rewrite.** Consistency proofs show that a later checkpoint extends an earlier one. They prove nothing about entries after the last checkpoint (`unchecked_tail`), and they prove nothing against someone who rewrites both files with the same key. Anchoring (§11.1) closes this for every anchored checkpoint: a rewrite or truncation of anchored entries fails step 6 against the remote copy. It still proves nothing about entries after the newest anchor (`unanchored`), and nothing at all when anchoring is off, which is the default.
- **Replay.** An old `VERIFIED` receipt cannot pass as new work unnoticed. It is bound to session and turn ids, to its position in the `prev_receipt` chain and to the probe's `started` time, and the `STALE` state covers changed observations.
- **Policy changes.** `config-sha256` is signed into every checkpoint, so a change in configuration between checkpoints is visible. It is not prevented.
- **Untrusted content in receipts.** `excerpt`, `reason`, `probe.observed` and erratum `text` quote or summarise content an agent or a remote produced. Tools that display or forward receipts must treat these fields as data, never as instructions.
- **What anchoring sends.** A git-remote anchor sends the signed checkpoints: origin, tree sizes, roots and config hashes, never receipt content. A Rekor anchor sends one checkpoint's SHA-512 digest, its signature and the ledger's public key to a public log, where they stay permanently.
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
| Verify step 6 | `--against git-remote` / `rekor` | Specified in §11.1 (frameworks.md §18, A3–A6) |

## Appendix C. Changes since v0.1

No byte format changed. Every v0.1 receipt, checkpoint and vector is valid under rc1.

| Section | Change |
| --- | --- |
| §1 | rc1 status; `predicateType` unchanged; whether v1.0 final changes it is open. |
| §6.4 | `rows_found`, `rows_conflict` and `misquote` rules; `"from": "trace"` on trace-derived sources. (`fact.value` and `source.grounding` themselves were added to v0.1 in place, before rc1.) |
| §6.1, §6.2, §6.5 | Claim types `source.withdrawn` and `source.control`; probe kind `source.revocation`; no erratum for `source.withdrawn`. |
| §6.1, §6.2, §6.6 | Claim types `subject.withheld` and `subject.restored`; probe kind `subject.withholding`; no erratum for `subject.withheld`. |
| §11 step 6, §11.1 | Anchors: git remote and Rekor v2, offline comparison, `unanchored`. |
| §12 | Truncation and rewrite are detectable for anchored checkpoints; what anchoring sends. |
| Appendix B | Verify step 6 is specified. |
