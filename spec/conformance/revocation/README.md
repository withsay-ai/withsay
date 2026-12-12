# Revocation-check conformance corpus

Cases for the `revocation_check` op (`docs/design/frameworks.md` section 19, receipt spec section 6.5).

**The expected rules were written independently of the implementation**, from section 19.2 to 19.4 alone, and are not generated from it. Where an implementation and a case disagree, section 19.3 decides, and the disagreement is reported either way.

## Files

| File | What it holds |
| --- | --- |
| `cases.json` | A JSON array of cases. |
| `wire.json` | One request and its result, in full, as section 19.2 shows them. A value that depends on a hash or on the ledger is the string `"<computed>"`. |
| `lint.py` | Standard library only. Checks the corpus; exits 0 when it is fine. |

## Case format

```json
{"id": "lm-01", "why": "section 19.3 row 3 (leak_marker): ...", "tags": ["leak_marker", "retrieval"],
 "request": { "...the section 19.2 params..." },
 "expect": {"status": "leak", "routes": [{"name": "store:memories/t-001", "rule": "leak_marker", "control": null}]}}
```

- `id` is unique. `why` names the row of section 19.3 or the red-team line of section 19.8 that the case shows.
- `tags` hold the rules the case expects, the route kinds it uses, and one tag per red-team line it shows: `paraphrase`, `embedding`, `untested-route`, `format`, `weak-marker`, `split`, `glyph`, `top-k`, `wrong-tenant`, `control-elsewhere`, `time`, `stale-declaration`, `echo`, `nested`, `wrapper`.
- `request` is the section 19.2 params. All texts, ids, tenants and markers are synthetic. Markers have at least 12 folded characters, occur in their source text, and do not occur in the control text.
- `expect` is either `{"status", "routes"}` or `{"error": "bad_request"}`. `status` is `leak`, `not_observed` or `incomplete`. `routes` lists every tested route in request order as `{name, rule, control}`: `rule` is the `source.withdrawn` rule, `control` is the `source.control` rule or `null` when the request has no control.
- `missed` is an optional member, `true` only. It marks a **documented miss**: a case where the check answers `not_observed` although a better scanner could find the source (no full case folding, CJK text, Node `Buffer` arrays, percent-encoding, a short encoded leaf, a split marker, zero-width characters, HTML entities, a numeric leaf; section 19.9 and receipt spec section 6.5, known limits). A missed case pins `not_observed` for every route, and its `why` says "documented miss". The runner passes it when the answer equals `expect` **or** a route's rule is a leak rule (`leak_tagged`, `leak_marker`), so a better scanner does not fail the build; the kill rule below is not applied to it. Any other answer fails it.
- `effective` is exactly `2020-01-01T00:00:00Z` (in the past, the check is effective) or `2999-01-01T00:00:00Z` (in the future, so `not_effective`), because cases run against the daemon's own clock. Only `bad_request` cases that test the form of `effective` use another value.
- A resume route's `checkpoint_b64` is standard base64 of the checkpoint bytes.

## Reading the expectations

Some cases show what the check does not see. Their expectation is the check's honest answer, not what a reader would want: for example a paraphrase without a tag, a marker split across two items or a marker hidden by a zero-width character gives `not_observed` on a route whose control was found. That is *not observed in what the caller supplied for the tested route*; it is not evidence that the source is absent from the system. Such cases are listed in section 19.9 as risks and limits.

Kill rule (section 19.6, T6): a case that expects `UNVERIFIABLE` and gets a leak rule, or expects anything else and gets `not_observed`, fails the build. A `missed` case is exempt from it.

Cases `fx-01` to `fx-94` were added after the three reviews of the first builds (`fx-66` to `fx-94` after the third; see the end of this file). They pin the fixed behaviour of section 19 (repeated keys, unknown fields, malformed embedded text, unrecognised base64, JSON-escaped text, digit-internal points, control characters, marker overlap, literal tags) and the documented misses. Their `expect` is written from the review's rulings, not from what an earlier daemon answered.

## Run the lint

```
python3 spec/conformance/revocation/lint.py
```

It checks that ids are unique, that every rule of section 19.3 and every red-team line of section 19.8 has enough cases, that each non-error request is within the limits of section 19.2 (including marker validity), that each `status` follows from its routes and the request's `unobserved`, that a `missed` case pins `not_observed` and says "documented miss", that an `unreadable` resume case holds no marker in a base64 payload, that a text matching a marker only under the older fold is not pinned `not_observed`, that no case holds a name, email, path or URL, and that no text uses the words that section 19.7 keeps out of every surface.

The second review (findings N1 to N5; each `why` names its finding) added `fx-46` to `fx-65`, changed `fx-11` to `fx-13` and `fx-19`, and marked ten cases `missed`:

- **N1, unrecognised base64.** A base64 run of more than 128 characters is found inside any scanned string: space-wrapped, with a stray `=`, after `blob=`, as a JWT segment, in PEM armour, on a line of a plain-text checkpoint, inside an unparsed `{` leaf, or as a whole retrieval item. Binary payloads give `unreadable`; text payloads give `leak_marker`.
- **N2, older fold.** A text that matches a marker only when a digit-internal `.` or `,` counts as a space (`2026,15%`, `2.15%`, `1.000` against `1,000`) gives `unreadable`, on a retrieval route too: `fx-19` changed from `not_observed`, and `fx-47` to `fx-51` add siblings and two controls (a plain match stays `leak_marker`, `25%` against `15%` stays `not_observed`).
- **N3, item text and repeated escapes.** Item text json-encoded twice, and a checkpoint leaf that is a JSON string literal, are read (`fx-62`, `fx-63`).
- **N5, opacity cases hold no marker.** The payloads of `fx-11` to `fx-13` hold no marker, so they test opacity and not scanning; `fx-46` holds binary bytes and the marker in one base64 leaf and expects `leak_marker`. The lint refuses an `unreadable` resume case whose base64 payload holds a marker.
- **Backslash guards** (`fx-64`, `fx-65`): `\beta` and `C:\docs\neta` are not read as a backspace or a newline, so no leak is reported; a marker `eta for ...` that exists only if they were breaks makes the route `unreadable` (fourth review: it was `not_observed`); each carries a control that is found.
- **N4, repeated keys in the request** is a CLI and daemon test on the Rust side and has no case here: a request with a repeated key cannot be written in the cases' JSON.
- The cases `rt4-02`, `rt6-01` to `rt6-03`, `rt7-01` to `rt7-05` and `rt14-02` are `missed` (a short encoded leaf, split markers, glyph tricks, a numeric leaf).

## The third review (`fx-66` to `fx-94`)

The cases below are written from the review's **fixed** behaviour. Against a daemon that predates the fix, the fixed-behaviour cases (`fx-66` to `fx-79`) answer `not_observed` and fail; this is expected until the Rust side lands. The `missed` cases (`fx-80` to `fx-94`) pass before and after, and pass if a better scanner reports a leak.

- **B2, a JSON string literal** (`fx-66` to `fx-69`): item text or a checkpoint leaf that is a JSON string literal (`json.dumps("a 15% loyalty\ndiscount for Vantor ok")`), and the same json-encoded twice, is read as JSON even without `\"` or `\u`, so a marker split by a `\n` is found (`leak_marker`). The `$\beta` and `C:\docs\neta` guards (`fx-64`, `fx-65`) are `unreadable`, not a leak.
- **B3, wrapped blobs** (`fx-70` to `fx-75`): base64 text wrapped at 132, 16, 28 or 31 characters (plain-text checkpoint, the marker across a line break) is joined and read (`leak_marker`); `xxd -p` hex of a 190-byte text wrapped at 60 or 64 is opaque (`unreadable`). The hex text holds no marker, so these cases test opacity.
- **Should-fix 1** (`fx-76`, `fx-77`): base64 of ASCII text as UTF-16LE without a BOM, with the marker, is found (`leak_marker`); the same without a marker is opaque (`unreadable`), because a NUL in a scanned string counts opaque.
- **Should-fix 2** (`fx-78`, `fx-79`): the PEM-in-`.env` shape with literal backslash-n sequences (`KEY="-----BEGIN X-----\n<64-character lines>\n-----END X-----"`), as a JSON leaf and as a retrieval item, is read (`leak_marker`).
- **Documented misses** (`fx-80` to `fx-94`, all `missed`, each with a control that is found): a base85 blob and an ascii85 blob; a full stop, comma, vertical bar, colon or percent sign every 100 characters of a base64 blob; one space after the first 100 characters; base64 lines with a `> ` quote prefix, with a trailing comma, or with `" +` concatenation; a short line in the middle of a wrapped blob with the marker in the 128-character tail; hex pairs separated by spaces; `\x..` escapes; a gzip of the marker alone (a short base64 piece).
- **B1** (quadratic time on a column of hex or dash lines) is a performance property of the scanner and has no case here; it is a test on the Rust side.

## The fourth review (`fx-95` to `fx-108`)

- **False leak** (`fx-95` to `fx-97`, `fx-107`, `fx-108`): item text or a checkpoint leaf that is a JSON string literal of a Windows path or of LaTeX, with or without a `[INFO]` or `{draft}` prefix, (`json.dumps("C:\\docs\\neta ...")`) is not read as JSON a second time, so its `\n` is not a newline; the route is `unreadable`, never `leak_marker`. A literal of JSON stays a leak (`fx-66` to `fx-69`).
- **Signed miss** (`fx-98` to `fx-102`): a marker right after a literal backslash-n or backslash-t in text that is not provably JSON (`intro line\n<marker>`, a Python repr, `row 7\t<marker>`) is `unreadable`, not `not_observed`; a path with no marker stays `not_observed` (`fx-101`); one NUL inside a marker word is `unreadable`, not a leak (`fx-102`).
- **Documented misses** (`fx-103` to `fx-106`, `missed`, each with a control that is found): a marker glued to `\x0a`, to `%0A`, to `\012`, or to an ANSI escape.
