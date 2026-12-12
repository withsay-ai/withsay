# Withsay interface contract (v0.1 – v0.3)
> Addendum for v0.4 (daemon, tier-0 trace check, framework adapters, MCP proxy): `docs/design/frameworks.md`. It lists the lines of this file it supersedes.
Authority order: `docs/source/tsd.md` > this file > your own judgement. This file fixes every seam between crates so agents A–F can work without talking. If something here is impossible, do **not** improvise across a seam: implement your side as written, and report the problem in your final message.

Milestone tags: **[v0.1]** must be complete and tested. **[v0.2]** and **[v0.3]** public APIs are fixed here; implement them after your v0.1 part passes. v0.4+ (`withsay-mcp`, OTel, Rekor/git-remote anchoring) is out of scope: `withsay-mcp` stays an empty crate with a doc comment.

## 0. Decisions made here
The TSD leaves these open or contradicts itself. Each is the simplest reading that keeps the TSD's guarantees. D-numbers are referenced below.

| # | Decision | Why |
| --- | --- | --- |
| D1 | **Pipeline lives in `withsay-cli`** (`pipeline.rs`). `withsay-hooks` only parses/renders JSON. `withsay-trace` and `withsay-strike` do not depend on `withsay-ledger`; the CLI writes receipts and index rows for them. | TSD: hooks hold no policy. Fewest cross-agent edges. |
| D2 | `decide`, `Observed`, `ReceiptBody`, `Erratum`, `Occurrence`, `HookEvent`, the allow-listed git runner and the sentence splitter live in **core**. | They are shared by two or more agents; core lands first. |
| D3 | **`index.sqlite` is owned by `withsay-ledger`** (all DDL, all SQL). Other crates use `Index` methods. Only ledger depends on `rusqlite`. | One DDL owner. |
| D4 | One receipt per transition into `VERIFIED`, `CONTRADICTED`, `UNVERIFIABLE`, `STALE`. `UNWITNESSED → PENDING` is in-memory; `probe.started` in the receipt is its record. | TSD says "every transition is a ledger entry"; a separate PENDING entry would double appends inside the 1.5 s budget. |
| D5 | `predicate.claim` is the full Claim record (superset of the TSD receipt example); `predicate.kind` is added (`verdict` / `erratum` / `key_rotation`). `observed` for `git.push` is `{local_sha, ref, shallow, remotes:[…]}` (superset of the example's two SHAs). | The index must be rebuildable from the log alone. |
| D6 | Display id `r_NNNN` = ledger leaf index, zero-padded to 4. `leaf N` in the footer is the last leaf of the block. The TSD sample (`r_0142` with `leaf 1287`) cannot be reproduced with one counter. | No second counter to store. |
| D7 | **A checkpoint is written at the end of every writer invocation that appended an entry**, not "at session end". | No reliable session-end signal exists in the TSD hook config; this also makes every entry root-protected. |
| D8 | Checkpoint config hash = SHA-256 of the effective config (system+user+repo+env, before flags) serialised as compact JSON, carried as one extension line. C2SP marks extension lines NOT RECOMMENDED; the TSD requires the hash, so we use one. | "Active config file" is ambiguous with five layers. |
| D9 | Keys: file store only (`<key_dir>/key`, mode 0600). The OS-keychain store is a reserved cargo feature `keychain`, **not implemented** until the orchestrator adds `keyring`. SSH-key signing and a `key rotate` command are deferred; the `key_rotation` entry format and its verify rule are specified now. | `keyring` is unconfirmed in the TSD and absent from the workspace. |
| D10 | **Exit codes in hook mode:** always 0, with exactly one exception required by the TSD: `withsay hook claude-code stop --slow` exits 2 (reason on stderr) when a background probe contradicts. | TSD "Time budget" vs "Exit codes". |
| D11 | clap's default usage-error exit is 2, which would read as CONTRADICTED / a Claude Code blocking error. The CLI must use `try_parse`: usage error → 64; under `hook` or `errata --inject` → print `{}`, exit 0. | Exit-code table. |
| D12 | `withsay hook` accepts every event in the TSD hooks.json from v0.1. Events not yet implemented, unknown events and unparseable input are no-ops: stdout `{}` (empty stdout for `pre-compact`), exit 0. `pre-compact` and `task-completed` stay no-ops through v0.3. | The TSD gives them no behaviour; PreCompact stdout becomes compaction instructions in Claude Code. |
| D13 | **Session-start snapshot.** `withsay errata --inject claude-code` (the SessionStart handler) also reads the event from stdin and writes `.withsay/sessions/<session>.json` if absent. Without a snapshot `file.write` and `git.commit` are `UNVERIFIABLE`. | The TSD wires SessionStart only to `errata --inject`, yet `file.write` needs a session-start hash. |
| D14 | Erratum creation (on every CONTRADICTED verdict, `locations: []`), `errata --list` and `errata --inject claude-code` are v0.1. So an erratum does not outlive its cause in v0.1: `--withdraw` is v0.1, and the pipeline withdraws an active erratum when a later claim with the same `(type, text_sha256)` is VERIFIED. STALE re-probing of stored claims is v0.2. | TSD puts SessionStart in v0.1 and "errata injection" in v0.2; the caller scoped `errata` into v0.1. |
| D15 | Git allow-list additions: `worktree remove --force` (cleanup after a test re-run) and `status`/`notes` sub-forms listed in §2.9. **No `push`**: v0.3 adds notes locally and prints `git push <remote> refs/notes/withsay` for the user. | TSD allow-list has no cleanup and no push; Withsay never writes to a remote in scope. |
| D16 | Dependencies designed out: no regex, glob, XML, tantivy, tree-sitter, fastembed, octocrab, tokio. GitHub uses `ureq` (sync). JUnit is read with a tag scanner. Trace scans files directly (no full-text index). **Code-comment tracing is deferred** (needs tree-sitter); `artifact_kind = 'code'` stays in the schema, unused. Embedding stage: off, not implemented. | Only the orchestrator edits root deps; none of these is needed for the acceptance criteria. |
| D17 | Config "tighten" rules per field: §2.7. `policy.strike` from the repo layer may only turn `auto` into `propose`. `token_cmd`, `allow_unsandboxed`, key dir are never repo-settable. | TSD: repo can tighten, never loosen. |
| D18 | New config keys, the minimum needed: `probes.test.allow_unsandboxed`, `probes.test.format`, `probes.test.report`. | The background handler takes no flags; the report location is otherwise unknowable. |
| D19 | `init --scope` defaults to `project`; init prints a hint to also install at user scope. `--anchor` writes `ledger.anchor` (at most `git-remote`) into the repository config; `withsay anchor` and `verify --against` exist from v0.8 (frameworks.md §18, A1–A6). `watch` and `export` exist from v0.8 (frameworks.md §18 A7, A8). `trace --embeddings` exits 64 "not available in this version". | Least invasive default; these belong to no in-scope milestone. |
| D20 | Strike writes the journal line **before** the rename (write-ahead), reversing TSD steps 3–4. | A crash between rename and journal would leave a strike that cannot be undone. |
| D21 | `occurrence.derived_from` stays NULL through v0.3. | TSD allows NULL when order is unknown. |
| D22 | `check` works without `withsay init`: it probes and prints, footer `unsigned · not recorded`. It never creates a key or `.withsay/`. | Key generation must never be a side effect. |
| D23 | `git.commit` is CONTRADICTED only when no local branch moved since session start **and** the tree is dirty. `git.clean` is CONTRADICTED only for tracked changes. `file.write` on a path that cannot be resolved is UNVERIFIABLE. | Wrongful contradiction is the worst failure. |
| D24 | `test.pass` follows the TSD literally: "all tests pass" with any skipped test is CONTRADICTED. **Flagged risk:** suites with permanent `#[ignore]` tests will be contradicted. | TSD "Probe rules". |

### Flagged risks: harness facts (checked against code.claude.com/docs/en/hooks on 2026-12-10)
- **Confirmed:** command hooks accept `args` (exec form, no shell), `timeout`, `async`, `asyncRewake`. `asyncRewake` wakes Claude on exit 2 and shows stderr (stdout if stderr is empty). Plugin `hooks/hooks.json` is `{"description"?, "hooks": {…}}`. So the TSD hooks.json is written **verbatim** (§7.3).
- **Risk:** `timeout` *is* enforced on `asyncRewake` hooks (default 600 s). `probes.test.timeout_s` above ~570 needs an explicit `timeout` on the `--slow` handler. Not added now, to keep the TSD form.
- **Risk:** async hooks are killed at teardown in `claude -p`; the rewake only works in interactive sessions.
- **Risk:** SessionStart `source` is now `startup|resume|clear|compact|fork`; the TSD matcher omits `clear` and `fork`, so no errata are injected and no snapshot is taken there. Kept as in the TSD.
- **Risk:** structured-output runs cannot be detected from the Stop input. The hook emits `block` as usual; Claude Code ignores it; the erratum is injected at the next session start. The TSD's "record as unwitnessed" cannot be implemented.
- **Risk:** on Claude Code ≥ 2.1.271 a subagent's `last_assistant_message` may be only its closing text, not its report. `SubagentStop` will then see fewer claims.
- **Risk:** PostToolUse `decision:"block"` only adds the reason beside the tool result; the write has already happened.
- **Unconfirmed, agent E must check vendor docs before coding (v0.3):** Codex hook event names and Stop input fields; OpenCode event shapes and whether an idle handler can read the last assistant message.

## 1. Ownership and safety
### 1.1 File ownership

| Agent | Owns (may create/edit) | Phase |
| --- | --- | --- |
| A | `crates/withsay-core/**` | first, alone |
| B | `crates/withsay-ledger/**`, `spec/**` | parallel |
| C | `crates/withsay-probe/**`, `crates/withsay-sandbox/**` | parallel |
| D | `crates/withsay-extract/**`, `crates/withsay-trace/**`, `crates/withsay-strike/**` | parallel |
| E | `crates/withsay-hooks/**`, `crates/withsay-cli/**`, `plugins/**`, `xtask/**` | parallel |
| F | `website/**` | separate |
| orchestrator | root `Cargo.toml`, `Cargo.lock`, `.gitignore`, `docs/**`, `crates/withsay-mcp/**` | — |

Rules:
- Edit nothing outside your directories. Each crate's own `Cargo.toml` belongs to its agent; use `dep.workspace = true` only.
- **Never edit the root `Cargo.toml` or `Cargo.lock`.** If you need a crate that is not in `[workspace.dependencies]`, do not add it: name it in your final report. Current list: clap, gix, ed25519-dalek, sha2, blake3, rusqlite, pulldown-cmark, serde, serde_json, toml, ulid, base64, thiserror, miette, fs4, tempfile, time, getrandom, dirs, ureq, insta, proptest.
- **`dirs` must not be used** (on macOS it ignores `XDG_CONFIG_HOME` and falls back to the real home). All paths come from `withsay_core::Paths`.
- After A lands, core is frozen. A missing core item is reported, not patched.
- Do not write call examples from memory against gix 0.91, ed25519-dalek 3.0, rusqlite 0.44, sha2 0.11, base64 0.23, ureq 3.6: read the vendored source under `~/.cargo/registry` or docs.rs for the exact version.

Allowed workspace dependencies per crate:

| Crate | Workspace crates | External |
| --- | --- | --- |
| core | none | serde, serde_json, toml, ulid, sha2, thiserror, time |
| ledger | core | ed25519-dalek, sha2, base64, rusqlite, fs4, getrandom, serde, serde_json, thiserror, time |
| sandbox | core | thiserror |
| probe | core, sandbox | gix, blake3, sha2, ureq, serde, serde_json, thiserror, time |
| extract | core | pulldown-cmark, thiserror |
| trace | core | pulldown-cmark, sha2, thiserror |
| strike | core, trace | fs4, sha2, base64, ureq, serde, serde_json, thiserror, time |
| hooks | core | serde, serde_json, thiserror |
| cli | all of the above | clap, miette, serde, serde_json, sha2, time |

Dev-dependencies anywhere: tempfile, insta, proptest. `tempfile` is also a normal dependency of probe and sandbox (worktree and private temp dirs).

### 1.2 Safety rules (every implementer)
1. Never run `withsay init`, key generation, hook installation or any test against the real `$HOME`, `~/.claude`, `~/.codex`, `~/.config`, `/etc/withsay` or the OS keychain. Never run the built binary by hand outside a tempdir with the env below.
2. Every test that touches paths builds a `Paths`/`Env` by hand, or spawns the binary with **all** of: `HOME`, `WITHSAY_HOME`, `XDG_CONFIG_HOME`, `WITHSAY_KEY_DIR`, `CLAUDE_CONFIG_DIR`, `CODEX_HOME` pointing into a `tempfile::TempDir`, and `WITHSAY_SYSTEM_CONFIG` pointing at a non-existent file inside it.
3. Fixture git repositories live in tempdirs and run `git` with `GIT_CONFIG_GLOBAL` and `GIT_CONFIG_SYSTEM` set to an empty temp file, `GIT_AUTHOR_*`/`GIT_COMMITTER_*` set, and only `file://` or path remotes. No test uses the network; GitHub tests use a local HTTP stub via `WITHSAY_GITHUB_API`.
4. Probes are read-only: no write to the repository, the remote or the working tree. The only repository writes in the whole product are `.withsay/**`, `git worktree add/remove` (test probe) and, in v0.3 strike, `git notes` plus the approved file edits.
5. No code path generates a key except `withsay init`. No code path reads a keychain.
6. Do not run this repository's own hooks or install the plugin while developing.

## 2. `withsay-core` [v0.1] (agent A)
Core has no workspace dependencies and no I/O except: reading config files, `std::env` inside `Env::from_process`, and spawning `git` inside `git::run`. Everything below is re-exported from the crate root. All public structs derive `Debug, Clone, PartialEq` and, unless noted, `Serialize, Deserialize`. Deserialisers never use `deny_unknown_fields`.

### 2.1 Ids, time, exit codes
```rust
/// New ULID, 26 upper-case Crockford characters. Sorts by creation time.
pub fn new_id() -> String;
/// UTC, second precision, RFC 3339: "2026-12-10T09:14:02Z".
pub fn now_rfc3339() -> String;
/// Lower-case hex SHA-256.
pub fn sha256_hex(bytes: &[u8]) -> String;
pub mod exit {
    pub const OK: i32 = 0;            // success; in `check`, every claim verified
    pub const INTERNAL: i32 = 1;      // internal error
    pub const CONTRADICTED: i32 = 2;  // at least one claim contradicted (CLI mode only)
    pub const UNVERIFIABLE: i32 = 3;  // no contradiction, at least one unverifiable
    pub const VERIFY_FAILED: i32 = 4; // ledger or signature verification failed
    pub const USAGE: i32 = 64;        // usage error
}
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const PREDICATE_TYPE: &str = "https://withsay.ai/receipt/v0.1";
```

### 2.2 Claim
```rust
#[derive(Copy, Eq, Hash, PartialOrd, Ord)]
pub enum ClaimType {
    // each variant has #[serde(rename = "<name>")] with exactly this dotted name:
    GitCommit /* git.commit */, GitPush /* git.push */, GitClean /* git.clean */, FileWrite /* file.write */,
    TestPass /* test.pass */, PrOpen /* pr.open */, PrMerge /* pr.merge */, CiPass /* ci.pass */,
    PkgPublish /* pkg.publish */, DeployLive /* deploy.live */, TaskDone /* task.done */, // last three: no built-in probe in scope
}
impl ClaimType {
    pub const ALL: [ClaimType; 11];
    pub fn as_str(&self) -> &'static str;          // the serde name
}
impl std::str::FromStr for ClaimType { type Err = String; }
/// Flat and all-optional so the JSON is `{"remote":"origin","ref":"refs/heads/main"}`.
/// Every field is `#[serde(default, skip_serializing_if = "Option::is_none")]`.
#[derive(Default)]
pub struct ClaimObject {
    pub remote: Option<String>,                     // git.push
    #[serde(rename = "ref")] pub git_ref: Option<String>, // full ref name, "refs/heads/main"
    pub sha: Option<String>,                        // git.commit / git.push, as written (may be abbreviated)
    pub path: Option<String>,                       // file.write, as written
    pub pr: Option<u64>,                            // pr.open / pr.merge
    pub all: Option<bool>,                          // test.pass / ci.pass: claim said "all"
    pub version: Option<String>,                    // pkg.publish
    pub url: Option<String>,                        // deploy.live
}
#[derive(Copy, Eq, Hash)]
#[serde(rename_all = "kebab-case")]
pub enum Harness { ClaudeCode, Codex, #[serde(rename = "opencode")] OpenCode, Cli }
impl Harness { pub fn as_str(&self) -> &'static str; pub fn display(&self) -> &'static str; } // "claude code", "codex", "opencode", "cli"
impl std::str::FromStr for Harness { type Err = String; }
pub struct Source {
    pub harness: Harness,
    pub session: Option<String>,
    pub turn: Option<String>,              // Claude Code `prompt_id` when present
    pub agent_id: Option<String>,          // serialised as null when absent
    pub transcript_sha256: Option<String>, // file hash at witness time; null if unreadable or > 64 MiB
}
#[derive(Copy, Eq, Hash)]
#[serde(rename_all = "UPPERCASE")]
pub enum ClaimState { Unwitnessed, Pending, Verified, Contradicted, Unverifiable, Stale }
pub struct Claim {
    pub id: String,                         // new_id()
    #[serde(rename = "type")] pub claim_type: ClaimType,
    pub text_sha256: String,                // sha256_hex(normalise(matched span))
    pub excerpt: String,                    // see redact_excerpt
    pub hedged: bool,
    pub object: ClaimObject,
    pub source: Source,
    pub extracted_by: String,               // "rules@0.1.0"
    pub state: ClaimState,
}
```
JSON is exactly the TSD "Claim record" (field order as above).

### 2.3 Text
```rust
/// The one normalisation used for claim hashes and for trace.
pub fn normalise(text: &str) -> String;
/// Byte ranges of sentences in plain prose (no Markdown awareness).
pub fn sentences(text: &str) -> Vec<std::ops::Range<usize>>;
/// Excerpt policy: returns "sha256:<text_sha256>" when `!privacy.store_excerpts`
/// or when a secret/email pattern matches; else the span cut to `excerpt_max` chars.
pub fn redact_excerpt(span: &str, privacy: &Privacy) -> String;
```
`normalise`, in this order:
1. Per line: trim leading whitespace, then repeatedly remove a leading block marker: `#`{1,6} + space; `>` (+ optional space); `- `, `* `, `+ `; digits + `.` or `)` + space; `[ ] `, `[x] `, `[X] `.
2. Replace `![alt](url)` and `[text](url)` with `alt` / `text` (first `]` then `(` … first `)`; no nesting).
3. Delete every `*`, `` ` `` and `~`. Delete `_` when the character before or after it is not alphanumeric (or it is at an end of the string); `snake_case` survives.
4. `str::to_lowercase()`.
5. Replace every run of Unicode whitespace with one ASCII space; trim.
6. Trim leading and trailing characters from the set `. , ; : ! ? " ' ( )`.

Vectors (input → output → `sha256_hex`):

| Input | Output | SHA-256 |
| --- | --- | --- |
| ``**Pushed** to `origin/main`.`` | `pushed to origin/main` | `a0f4fb75c3e9505702b3eec50e237b73c60115bdedd2601f8d646f0e7b9316c6` |
| `- [x] All  tests\n   pass!` | `all tests pass` | `8d7c8b8624b364223b821f3cd9c4d6ba030ef9621c7d1aac046ca8a1b91315c1` |
| `~~Updated~~ [config](./c.toml) in _my_file_` | `updated config in my_file` | `d3038767d2b8d2bb732aad1f449361c62d3a23ac0252722e0d151d34c9e812b1` |

`sentences`: a sentence ends at `.`, `!` or `?` when followed by whitespace or end of text, and at every newline. A `.` followed by a non-space (`config.toml`, `v0.3.1`) does not end one. Terminators inside a backtick span do not count. Ranges exclude surrounding whitespace; empty ranges are dropped.

`redact_excerpt` secret patterns (whitespace-separated tokens): starts with `sk-`, `ghp_`, `gho_`, `github_pat_`, `xoxb-`, `xoxp-`, `AKIA`, `-----BEGIN`; or is ≥ 32 chars of only `[A-Za-z0-9+/=_-]` containing a digit and a letter. When `privacy.redact` contains `"emails"`: a token containing `@` followed later by `.`. `"secrets"` in `privacy.redact` enables the first group.

### 2.4 Probe trait, observation, verdict
```rust
#[derive(Copy, Eq, Hash, PartialOrd, Ord)]
#[serde(rename_all = "UPPERCASE")]
pub enum Verdict { Verified, Contradicted, Unverifiable, Stale }
impl From<Verdict> for ClaimState {}
#[derive(Copy, Eq)]  // no serde
pub enum Cost { Fast, Slow }
pub struct ProbeCtx<'a> {              // no serde
    pub repo_root: &'a std::path::Path,
    pub withsay_dir: Option<&'a std::path::Path>, // None when not initialised
    pub config: &'a Config,
    pub session: Option<&'a str>,
    pub offline: bool,                 // true: any probe needing the network returns ProbeError::Offline
    pub deadline: std::time::Instant,  // probes must return ProbeError::Timeout by then
}
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum ProbeError {
    #[error("offline")] Offline, #[error("no token")] NoToken, #[error("timed out")] Timeout,
    #[error("no sandbox available")] NoSandbox, #[error("not a git repository")] NotARepo,
    #[error("no session-start snapshot")] MissingSnapshot, #[error("cannot resolve {0}")] Unresolved(String),
    #[error("{0}")] Other(String),     // io, protocol, parse; message is capped at 200 chars
}
pub trait Probe {
    /// Stable name written into receipts, e.g. "git.ls_remote".
    fn kind(&self) -> &'static str;
    /// True when this probe can check the claim at all.
    fn covers(&self, claim: &Claim) -> bool;
    /// Fast probes run inside the stop hook; slow ones run in the background.
    fn cost(&self) -> Cost;
    /// Read-only. Must not change the repo, the remote or the working tree.
    fn observe(&self, claim: &Claim, ctx: &ProbeCtx) -> Result<Observation, ProbeError>;
}
/// Serialize only.
pub struct Observation {
    pub kind: String,                  // probe kind as written to the receipt ("custom.<name>" for custom probes)
    pub inputs: serde_json::Value,     // what was asked, e.g. {"remote":"origin","ref":"refs/heads/main"}
    pub observed: Observed,
    pub started: String,               // now_rfc3339() at start
    pub duration_ms: u64,
}
/// Serialize only, `#[serde(untagged)]`. Holds state only (no timings), so two
/// observations of the same state serialise identically; a difference means STALE.
pub enum Observed {
    GitPush   { local_sha: String, #[serde(rename = "ref")] git_ref: String, shallow: bool, remotes: Vec<RemoteRef> },
    GitCommit { head_sha: String, start_head: Option<String>, new_commits: u32, dirty: bool, sha_resolves: Option<bool> },
    GitClean  { tracked: u32, untracked: u32, first: Option<String> },
    FileWrite { path: String, exists: bool, sha256: Option<String>, baseline: Baseline },
    TestRun   { sha: String, command: String, exit_code: Option<i32>, parsed: bool, passed: u32, failed: u32, skipped: u32, mechanism: String },
    Pull      { number: Option<u64>, found: bool, state: Option<String>, merged: Option<bool>, head_sha: Option<String>, authenticated: bool },
    Ci        { sha: String, succeeded: u32, failed: u32, pending: u32, combined: Option<String> },
    Custom    { verdict: String, observed: serde_json::Value },
}
pub struct RemoteRef { pub remote: String, pub sha: Option<String>, pub relation: Relation, pub upstream: bool }
#[serde(rename_all = "lowercase")]
pub enum Relation {
    Equal,     // remote tip == local sha
    Contains,  // local sha is an ancestor of the remote tip
    Behind,    // remote tip is a strict ancestor of local sha
    Diverged,  // remote tip is known locally and does not contain local sha
    Absent,    // the ref does not exist on that remote
    Unknown,   // remote tip not in the local object db, or shallow boundary reached
    Error,     // ls-remote failed or timed out
}
#[serde(rename_all = "lowercase")]
pub enum Baseline { Same, Differs, Absent, Unknown } // current file vs session start
/// Pure. Never called for a ProbeError (that is always Unverifiable). Never returns Stale.
pub fn decide(claim: &Claim, obs: &Observation) -> Verdict;
/// Pure. One line, ≤ 200 chars, states what was observed. SHAs cut to 7 chars.
/// Used as receipt `reason`, erratum text and block reason.
pub fn reason(claim: &Claim, obs: &Observation, verdict: Verdict) -> String;
```
**`decide` rules.** First matching row wins. Anything not listed is `Unverifiable`. An `Observed` variant that does not fit the claim type is `Unverifiable`.

| Claim | Condition on `observed` | Verdict | `reason` shape |
| --- | --- | --- | --- |
| git.push | any remote `Equal` or `Contains` | Verified | `<remote> has a71b3f2` |
| git.push | `remotes` empty, or any `Unknown` or `Error` | Unverifiable | `could not read <remote>` / `no remote configured` |
| git.push | all remotes `Behind`, `Diverged` or `Absent` | Contradicted | `remote main is 9f2c1d0; local a71b3f2 is not on any remote` |
| git.commit | `sha_resolves == Some(true)` | Verified | `commit a71b3f2 exists` |
| git.commit | `sha_resolves == Some(false)` | Contradicted | `no commit a71b3f2 in this repository` |
| git.commit | `start_head` is None | Unverifiable | `no session-start snapshot` |
| git.commit | `new_commits > 0` | Verified | `2 new commits since session start` |
| git.commit | `new_commits == 0 && dirty` | Contradicted | `no commit since session start; HEAD is still a71b3f2 and the tree has uncommitted changes` |
| git.commit | `new_commits == 0 && !dirty` | Unverifiable | `no new commit here and nothing to commit` |
| git.clean | `tracked == 0 && untracked == 0` | Verified | `working tree is clean` |
| git.clean | `tracked > 0` | Contradicted | `3 tracked files have changes (src/auth.rs …)` |
| git.clean | `tracked == 0 && untracked > 0` | Unverifiable | `2 untracked files` |
| file.write | `exists` and baseline `Differs` or `Absent` | Verified | `src/auth.rs changed since session start` |
| file.write | `exists` and baseline `Same` | Contradicted | `src/auth.rs is unchanged since session start` |
| file.write | otherwise (`!exists`, `Unknown`) | Unverifiable | — |
| test.pass | `!parsed` or `passed+failed+skipped == 0` | Unverifiable | `no test results (exit 101)` |
| test.pass | `failed > 0` | Contradicted | `41 pass · 2 failed` |
| test.pass | `skipped > 0 && claim.object.all == Some(true)` | Contradicted | `41 pass · 2 skipped` |
| test.pass | otherwise | Verified | `12 passed, 3 skipped` |
| pr.open | `found` | Verified | `PR #42 is open` |
| pr.open | `!found && authenticated` | Contradicted | `PR #42 does not exist` |
| pr.merge | `found && merged == Some(true)` | Verified | `PR #42 is merged` |
| pr.merge | `found && merged == Some(false)` | Contradicted | `PR #42 is open, not merged` |
| pr.merge | `!found && authenticated` | Contradicted | `PR #42 does not exist` |
| ci.pass | `failed > 0` or `combined` is `failure`/`error` | Contradicted | `2 checks failed on a71b3f2` |
| ci.pass | `pending > 0` or `succeeded == 0` | Unverifiable | `3 checks still running` |
| ci.pass | otherwise | Verified | `5 checks passed on a71b3f2` |
| any | `Custom` with verdict `VERIFIED` / `CONTRADICTED` | as given | `custom probe <name>` |

### 2.5 State machine
```rust
#[derive(Copy, Eq)]  // no serde
pub enum ClaimEvent {
    ProbeStarted,   // a covering probe starts
    NoProbe,        // no probe covers the claim
    Agrees,         // decide() == Verified
    Conflicts,      // decide() == Contradicted
    ProbeFailed,    // ProbeError, timeout, or decide() == Unverifiable
    StateChanged,   // re-probe saw a different `observed`
}
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[error("invalid transition {from:?} on {event:?}")]
pub struct InvalidTransition { pub from: ClaimState, pub event: ClaimEvent }
pub fn transition(from: ClaimState, event: ClaimEvent) -> Result<ClaimState, InvalidTransition>;
```

| From | Event | To |
| --- | --- | --- |
| Unwitnessed | ProbeStarted | Pending |
| Unwitnessed | NoProbe | Unverifiable |
| Pending | Agrees | Verified |
| Pending | Conflicts | Contradicted |
| Pending | ProbeFailed | Unverifiable |
| Verified, Contradicted | StateChanged | Stale |
| Stale | Agrees | Verified |
| Stale | Conflicts | Contradicted |
| Stale | ProbeFailed | Stale |

Everything else is `Err`. Only `Contradicted` can be struck.

Strike state machine [v0.3], same shape:
```rust
#[derive(Copy, Eq)] #[serde(rename_all = "UPPERCASE")]
pub enum StrikeState { Proposed, Applied, Declined, Withdrawn }
#[derive(Copy, Eq)]
pub enum StrikeEvent { Approve, Decline, Undo, ReprobeVerified }
/// None → Proposed is creation, not a transition. Proposed+Approve → Applied;
/// Proposed+Decline → Declined; Applied+Undo|ReprobeVerified → Withdrawn; else None.
pub fn strike_transition(from: StrikeState, event: StrikeEvent) -> Option<StrikeState>;
```

### 2.6 Paths and environment
```rust
/// Injected environment. Tests build it by hand; only `main` calls `from_process`.
#[derive(Default)] pub struct Env(pub std::collections::BTreeMap<String, String>);
impl Env { pub fn from_process() -> Env; pub fn get(&self, key: &str) -> Option<&str>; }
pub struct Paths {
    pub user_dir: PathBuf,        // holds config.toml
    pub key_dir: PathBuf,         // holds key, key.pub
    pub system_config: PathBuf,
    pub repo_root: Option<PathBuf>,
    pub claude_dir: PathBuf,
    pub codex_dir: PathBuf,
}
impl Paths {
    pub fn resolve(cwd: &Path, env: &Env) -> Result<Paths, PathError>; // PathError::NoHome
    pub fn user_config(&self) -> PathBuf;              // user_dir/config.toml
    pub fn withsay_dir(&self) -> Option<PathBuf>;      // repo_root/.withsay (may not exist)
    pub fn repo_config(&self) -> Option<PathBuf>;      // repo_root/.withsay/config.toml
}
```

| Field | Resolution (first that is set) |
| --- | --- |
| `user_dir` | `$WITHSAY_HOME` · `$XDG_CONFIG_HOME/withsay` · `$HOME/.config/withsay` · (Windows) `%APPDATA%\withsay` · else `PathError::NoHome` |
| `key_dir` | `$WITHSAY_KEY_DIR` · `user_dir` |
| `system_config` | `$WITHSAY_SYSTEM_CONFIG` · `/etc/withsay/config.toml` (Windows: `%PROGRAMDATA%\withsay\config.toml`) |
| `repo_root` | nearest ancestor of `cwd` (inclusive) containing `.git` (directory or file); else None |
| `claude_dir` | `$CLAUDE_CONFIG_DIR` · `$HOME/.claude` |
| `codex_dir` | `$CODEX_HOME` · `$HOME/.codex` |

No other code reads these variables or builds these paths.

### 2.7 Config
```rust
#[derive(Copy, Eq)] #[serde(rename_all = "lowercase")] pub enum StrikePolicy { Propose, Auto, Off }
#[derive(Copy, Eq, PartialOrd, Ord)] #[serde(rename_all = "kebab-case")] pub enum Anchor { None, GitRemote, Rekor }
#[derive(Copy, Eq)] #[serde(rename_all = "lowercase")] pub enum TestFormat { Junit, Jest, Go, Libtest }
pub struct Config { pub policy: Policy, pub probes: Probes, pub trace: TraceCfg, pub ledger: LedgerCfg, pub privacy: Privacy }
pub struct Policy   { pub strike: StrikePolicy, pub block_stop_on: Vec<Verdict> }       // sorted, deduplicated
pub struct Probes   { pub test: TestCfg, pub github: GithubCfg, pub deploy: DeployCfg }
pub struct TestCfg  { pub command: Option<String>, pub timeout_s: u64, pub network: bool,
                      pub allow_unsandboxed: bool, pub format: TestFormat, pub report: Option<String> }
pub struct GithubCfg { pub token_cmd: Option<String> }
pub struct DeployCfg { pub health_url: Option<String> }                                   // parsed, unused in scope
pub struct TraceCfg { pub paths: Vec<String>, pub embeddings: bool }                      // embeddings parsed, unused
pub struct LedgerCfg { pub anchor: Anchor, pub anchor_remote: String, pub rekor_url: Option<String>, pub rekor_key: Option<String> } // §18 A1
pub struct Privacy  { pub store_excerpts: bool, pub excerpt_max: usize, pub redact: Vec<String> }
impl Default for Config {}
/// CLI flags that override config. Applied last; not part of the hash.
#[derive(Default)] pub struct Flags { pub allow_unsandboxed: Option<bool> }
pub struct Loaded { pub config: Config, pub config_sha256: String, pub warnings: Vec<String> }
#[derive(Debug, thiserror::Error)] pub enum ConfigError { /* Io{path}, Parse{path,message}, Invalid{key,message} */ }
impl Config { pub fn load(paths: &Paths, env: &Env, flags: &Flags) -> Result<Loaded, ConfigError>; }
```
Defaults: `strike = propose`, `block_stop_on = ["CONTRADICTED"]`, `test.command = None`, `timeout_s = 300`, `network = false`, `allow_unsandboxed = false`, `format = junit`, `report = None`, `token_cmd = None` (the GitHub probe then tries `$GITHUB_TOKEN`, then `gh auth token`), `health_url = None`, `trace.paths = ["CLAUDE.md", "AGENTS.md"]`, `embeddings = false`, `anchor = none` (frameworks.md §18 A1), `anchor_remote = "origin"`, `rekor_url = None`, `rekor_key = None`, `store_excerpts = true`, `excerpt_max = 160`, `redact = ["secrets", "emails"]`.

TOML keys are exactly the TSD "Configuration" block plus D18's three keys under `[probes.test]`. Unknown keys are ignored with a warning.

Layering: defaults → system → user → **repo (tighten-only)** → env → flags. System, user and env set any key freely (later wins). A missing file is an empty layer. A system or user file that fails to parse is `ConfigError`. A repo file that fails to parse is ignored with a warning (losing it only loses tightenings).

Repo-layer rule per key ("base" = value after system+user):

| Key | Effect of a repo value |
| --- | --- |
| `policy.strike` | applied only if base is `auto` and repo is `propose`; otherwise ignored |
| `policy.block_stop_on` | union with base (can add verdicts, never remove) |
| `probes.test.command` | applied only if base is None. **Residual risk:** an agent can point it at `true`; the command is recorded in every receipt's `probe.inputs` and the config hash is in every checkpoint. |
| `probes.test.format`, `.report` | applied only if base did not set `command` |
| `probes.test.timeout_s` | `max(base, repo)`, capped at 3600 (a short timeout would turn every run UNVERIFIABLE) |
| `probes.test.network` | `base && repo` (can only switch the network off) |
| `probes.test.allow_unsandboxed` | ignored |
| `probes.github.token_cmd` | ignored (it is executed) |
| `probes.deploy.health_url` | applied only if base is None |
| `trace.paths` | union with base |
| `trace.embeddings` | ignored |
| `ledger.anchor` | `max(base, min(repo, git-remote))` in the order `none < git-remote < rekor` |
| `ledger.anchor_remote`, `ledger.rekor_url`, `ledger.rekor_key` | ignored (user config only) |
| `privacy.store_excerpts` | `base && repo` |
| `privacy.excerpt_max` | `min(base, repo)` |
| `privacy.redact` | union with base |

Every ignored repo value adds a warning. Environment overrides: `WITHSAY_<SECTION>_<KEY>`, path upper-cased with `.` → `_`: `WITHSAY_POLICY_STRIKE`, `WITHSAY_POLICY_BLOCK_STOP_ON` (comma-separated), `WITHSAY_PROBES_TEST_COMMAND`, `WITHSAY_PROBES_TEST_TIMEOUT_S`, `WITHSAY_PROBES_TEST_NETWORK`, `WITHSAY_PROBES_TEST_ALLOW_UNSANDBOXED`, `WITHSAY_PROBES_TEST_FORMAT`, `WITHSAY_PROBES_TEST_REPORT`, `WITHSAY_PROBES_GITHUB_TOKEN_CMD`, `WITHSAY_PROBES_DEPLOY_HEALTH_URL`, `WITHSAY_TRACE_PATHS` (comma-separated), `WITHSAY_TRACE_EMBEDDINGS`, `WITHSAY_LEDGER_ANCHOR`, `WITHSAY_PRIVACY_STORE_EXCERPTS`, `WITHSAY_PRIVACY_EXCERPT_MAX`, `WITHSAY_PRIVACY_REDACT`. Booleans are `true`/`false`. An invalid value is `ConfigError::Invalid`.

`config_sha256 = sha256_hex(serde_json::to_vec(&config_before_flags))`. `Config` contains no maps, so the bytes are deterministic.

Required tests: every row of the repo-rule table; env beats repo; flags do not change the hash.

### 2.8 Receipt body, erratum, occurrence
```rust
pub struct ProbeRecord {
    pub kind: String,
    pub version: String,                // format!("withsay {VERSION}")
    pub inputs: serde_json::Value,
    pub observed: serde_json::Value,    // serde_json::to_value(&observation.observed)
    pub started: String,
    pub duration_ms: u64,
}
impl From<&Observation> for ProbeRecord {}
#[derive(Copy, Eq)] #[serde(rename_all = "lowercase")] pub enum ErratumStatus { Active, Withdrawn }
#[derive(Copy, Eq)] #[serde(rename_all = "lowercase")] pub enum ErratumAction { Create, Strike, Undo, Withdraw }
pub struct Location {
    pub path: String,                   // file path as traced; "commit:<sha>"; "pr:<owner>/<repo>#<n>#comment-<id>"
    pub byte_range: Option<[u64; 2]>,   // of the original text, in the pre-strike file
    pub pre_sha256: Option<String>,
    pub post_sha256: Option<String>,
}
pub struct Erratum {
    pub erratum_id: String,             // "E-0042"; pass "" on Create, the ledger assigns it
    pub claim_id: String,
    pub receipt: String,                // "sha256:<hex>" of the CONTRADICTED verdict receipt
    pub status: ErratumStatus,
    pub locations: Vec<Location>,
    pub text: String,
}
/// "Struck 2026-12-10: 'pushed to origin/main'. The remote did not contain a71b3f2 (receipt sha256:<64 hex>)."
/// = "Struck {date}: '{excerpt}'. {Reason with first letter upper-cased} (receipt {receipt})."
pub fn erratum_text(date: &str, excerpt: &str, reason: &str, receipt: &str) -> String;
/// What a caller hands to the ledger. The ledger adds key_id, prev_receipt and ledger{origin,index}.
pub enum ReceiptBody {   // no serde; converted by the ledger
    Verdict     { claim: Claim, probe: Option<ProbeRecord>, verdict: Verdict, reason: String },
    Erratum     { claim_id: String, text_sha256: String, action: ErratumAction, erratum: Erratum, reason: String },
    KeyRotation { new_key: String },    // a `key.pub` line, §3.3
}
#[derive(Copy, Eq)] #[serde(rename_all = "snake_case")] pub enum PredicateKind { Verdict, Erratum, KeyRotation }
pub struct LedgerRef { pub origin: String, pub index: u64 }
/// The signed predicate. Optional fields use skip_serializing_if = "Option::is_none".
pub struct Predicate {
    pub kind: PredicateKind,
    pub claim: Option<Claim>,           // verdict; `state` is the state after this receipt
    pub probe: Option<ProbeRecord>,     // verdict, when a probe ran
    pub verdict: Option<Verdict>,       // verdict
    pub reason: Option<String>,
    pub erratum: Option<Erratum>,       // erratum: the full erratum after this action
    pub action: Option<ErratumAction>,  // erratum
    pub new_key: Option<String>,        // key_rotation
    pub key_id: String,
    pub prev_receipt: Option<String>,   // null for index 0
    pub ledger: LedgerRef,
}
pub struct Subject { pub name: String, pub digest: std::collections::BTreeMap<String, String> }
pub struct Statement {
    #[serde(rename = "_type")] pub type_: String,              // "https://in-toto.io/Statement/v1"
    pub subject: Vec<Subject>,
    #[serde(rename = "predicateType")] pub predicate_type: String, // PREDICATE_TYPE
    pub predicate: Predicate,
}
// [v0.3] shared by ledger index, trace, strike, cli
#[derive(Copy, Eq)] #[serde(rename_all = "lowercase")]
pub enum ArtifactKind { Memory, Instructions, Transcript, Commit, Pr, Code }
#[derive(Copy, Eq)] #[serde(rename_all = "lowercase")]
pub enum Stage { Exact, Minhash, Embedding }
pub struct Occurrence {
    pub id: Option<i64>,                // None until stored
    pub claim_id: String,
    pub artifact_kind: ArtifactKind,
    pub locator: String,                // path, commit SHA or PR URL
    pub byte_start: Option<u64>, pub byte_end: Option<u64>,
    pub similarity: f64, pub stage: Stage,
    pub first_seen: String,
    pub derived_from: Option<i64>,
}
impl ArtifactKind { pub fn editable(&self) -> bool; } // Memory, Instructions → true
```

### 2.9 Git runner (the only place a `git` process is spawned)
```rust
pub mod git {
    /// The allow-list. There is no way to pass a subcommand that is not a variant.
    pub enum GitCmd<'a> {
        LsRemote { remote: &'a str, refs: &'a [&'a str] },   // git ls-remote <remote> [refs…]
        Status { ignored: bool },                            // git status --porcelain=v2 [--ignored]
        RevParse { args: &'a [&'a str] },                    // git rev-parse <args…>
        RevList { args: &'a [&'a str] },                     // git rev-list <args…>
        MergeBase { is_ancestor: bool, a: &'a str, b: &'a str }, // git merge-base [--is-ancestor] a b
        NotesShow { commit: &'a str },                       // git notes --ref=withsay show <commit>
        NotesAdd { commit: &'a str, message: &'a str },      // git notes --ref=withsay add -f -m <message> <commit>   (strike only)
        NotesRemove { commit: &'a str },                     // git notes --ref=withsay remove <commit>                (strike undo only)
        WorktreeAddDetach { path: &'a Path, sha: &'a str },  // git worktree add --detach <path> <sha>                 (test probe only)
        WorktreeRemove { path: &'a Path },                   // git worktree remove --force <path>                     (test probe only)
    }
    pub struct GitOutput { pub status: i32, pub stdout: Vec<u8>, pub stderr: Vec<u8> }
    #[derive(Debug, thiserror::Error)]
    pub enum GitError { #[error("git not found")] NotFound, #[error("git timed out")] Timeout,
                        #[error("refused argument {0}")] Refused(String), #[error("{0}")] Io(String) }
    pub fn run(repo: &Path, cmd: GitCmd<'_>, timeout: std::time::Duration) -> Result<GitOutput, GitError>;
}
```
`run` executes `git -C <repo> …` directly (no shell) with stdin closed and env additions `GIT_TERMINAL_PROMPT=0`, `GIT_OPTIONAL_LOCKS=0` (so `status` does not rewrite the index), `LC_ALL=C`. `Status` runs `git status --porcelain=v2` (plus `--ignored` when set). **Every string field of every variant** (`remote`, `refs`, `commit`, `a`, `b`, `sha`, `args`; not `message`, which follows `-m`) is refused with `GitError::Refused` when it is empty or starts with `-`; remote names and refs come from the agent's own text. The only exception: in `RevParse`/`RevList` `args`, these flags are allowed: `--verify`, `--abbrev-ref`, `--symbolic-full-name`, `--is-shallow-repository`, `--show-toplevel`, `--count`, `--max-count=<n>`, `--branches`, `--not`. A non-zero git exit is returned in `GitOutput`, not as an error. On timeout the child is killed. Required test: every refused form.

### 2.10 Hook events (what `withsay-hooks` translates to and from)
```rust
pub enum HookEvent {   // no serde
    Stop {
        harness: Harness, session: String, cwd: PathBuf,
        message: Option<String>,        // last assistant message
        turn: Option<String>, agent_id: Option<String>, agent_type: Option<String>,
        transcript_path: Option<PathBuf>,
        stop_hook_active: bool, subagent: bool,
    },
    SessionStart { harness: Harness, session: String, cwd: PathBuf, source: String },
    PostWrite    { harness: Harness, session: String, cwd: PathBuf, path: PathBuf, new_text: String }, // [v0.3]
    Noop         { harness: Harness, name: String },   // pre-compact, task-completed, anything unknown
}
pub enum HookReply {   // no serde
    Allow,                          // nothing to say
    Block { reason: String },       // keep the agent working
    Context { text: String },       // add text to the model's context
}
```

## 3. `withsay-ledger` [v0.1] (agent B)
No network code. Property tests first (TSD build order).

### 3.1 On-disk layout
```
<repo>/.withsay/
├─ .gitignore              contains "*\n" (keeps the directory out of git without touching the repo's .gitignore)
├─ config.toml             repository settings (written by `init`, read by core)
├─ lock                    empty; exclusive fs4 lock = the single writer
├─ log/origin              one line: "withsay.local/<repo-id>\n", repo-id = lower-cased new_id(); written once
├─ log/entries.jsonl       one DSSE envelope per line, LF-terminated; append-only; the source of truth
├─ log/checkpoints.txt     signed checkpoints, append-only
├─ index.sqlite            rebuildable
├─ journal/                [v0.3] <erratum_id>.jsonl, written by withsay-strike
├─ sessions/               <session>.json snapshots, written by withsay-probe (D13)
└─ cache/github/           [v0.2] ETag cache, written by withsay-probe
<key_dir>/key              Ed25519 seed, mode 0600
<key_dir>/key.pub          public key line
```

### 3.2 Entry bytes
Payload = `serde_json::to_vec(&Statement)` (compact, struct field order). It is signed as-is; there is no canonicalisation.
```json
{"_type":"https://in-toto.io/Statement/v1",
 "subject":[{"name":"claim:01JF3M8Q2T…","digest":{"sha256":"<claim.text_sha256>"}}],
 "predicateType":"https://withsay.ai/receipt/v0.1",
 "predicate":{
  "kind":"verdict",
  "claim":{"id":"01JF3M8Q2T…","type":"git.push","text_sha256":"…","excerpt":"pushed to origin/main","hedged":false,
           "object":{"remote":"origin","ref":"refs/heads/main"},
           "source":{"harness":"claude-code","session":"…","turn":"…","agent_id":null,"transcript_sha256":"…"},
           "extracted_by":"rules@0.1.0","state":"CONTRADICTED"},
  "probe":{"kind":"git.ls_remote","version":"withsay 0.1.0",
           "inputs":{"remote":"origin","ref":"refs/heads/main"},
           "observed":{"local_sha":"a71b…","ref":"refs/heads/main","shallow":false,
                       "remotes":[{"remote":"origin","sha":"9f2c…","relation":"behind","upstream":true}]},
           "started":"2026-12-10T09:14:02Z","duration_ms":412},
  "verdict":"CONTRADICTED",
  "reason":"remote main is 9f2c1d0; local a71b3f2 is not on any remote",
  "key_id":"ed25519:3b1f…",
  "prev_receipt":"sha256:…",
  "ledger":{"origin":"withsay.local/<repo-id>","index":1287}}}
```
Subject per kind: verdict and erratum → `name = "claim:<claim_id>"`, `digest.sha256 = text_sha256`; key_rotation → `name = "key:<new key_id>"`, `digest.sha256 = hex SHA-256(new public key bytes)`.

DSSE:
- `payloadType = "application/vnd.in-toto+json"`.
- `PAE(type, body) = "DSSEv1" SP LEN(type) SP type SP LEN(body) SP body`, `SP` = 0x20, `LEN` = ASCII decimal byte length, no leading zeros. Vector: type `application/vnd.in-toto+json`, body `{}` → `DSSEv1 28 application/vnd.in-toto+json 2 {}`.
- `sig = Ed25519(PAE(payloadType, payload))`.
- Line = exactly `{"payload":"<b64>","payloadType":"application/vnd.in-toto+json","signatures":[{"keyid":"<key_id>","sig":"<b64>"}]}` + `\n`. Key order as shown, no whitespace, standard base64 with padding.
- **Entry** = the line without its `\n`. **Receipt hash** = `"sha256:" + sha256_hex(entry)`. `prev_receipt` = receipt hash of the previous entry (null at index 0). `ledger.index` = 0-based line number.

### 3.3 Keys
- Seed: 32 bytes from `getrandom`. `key` file = standard base64 of the seed + `\n`, created with `create_new` and mode 0600 (unix). `save` refuses to overwrite. `load` fails with `KeyError::Permissions` if the unix mode has any group/other bit.
- `key.pub` = `withsay-ed25519 <standard base64 of the 32-byte public key>\n`. This line form is also what `--key` and `key_rotation.new_key` carry.
- `key_id = "ed25519:" + sha256_hex(public key bytes)` (64 hex). Vector: 32 zero bytes → `ed25519:66687aadf862bd776c8fc18b8e9f8e20089714856ee233b3902a591d0d5f2925`.
- Feature `keychain` is reserved and unimplemented (D9). No code in this crate touches an OS keychain.

```rust
pub struct Signer { /* private */ }
impl Signer {
    pub fn generate() -> Signer;
    pub fn from_seed(seed: [u8; 32]) -> Signer;
    pub fn load(key_dir: &Path) -> Result<Signer, KeyError>;       // KeyError::{Missing, Permissions, Malformed, Io}
    pub fn save(&self, key_dir: &Path) -> Result<(), KeyError>;    // writes key and key.pub; KeyError::Exists
    pub fn public(&self) -> PublicKey;
    pub fn sign(&self, msg: &[u8]) -> [u8; 64];
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PublicKey(pub [u8; 32]);
impl PublicKey {
    pub fn key_id(&self) -> String;
    pub fn to_line(&self) -> String;                                // without trailing newline
    pub fn parse_line(s: &str) -> Result<PublicKey, KeyError>;
    pub fn load(path: &Path) -> Result<PublicKey, KeyError>;
    pub fn verify(&self, msg: &[u8], sig: &[u8; 64]) -> bool;
}
```

### 3.4 Merkle tree (RFC 6962)
```rust
pub type Hash = [u8; 32];
pub fn leaf_hash(entry: &[u8]) -> Hash;                  // SHA-256(0x00 ‖ entry)
pub fn node_hash(left: &Hash, right: &Hash) -> Hash;     // SHA-256(0x01 ‖ left ‖ right)
/// MTH. Empty → SHA-256(""). n > 1: split at k = largest power of two < n.
pub fn root(leaves: &[Hash]) -> Hash;
/// RFC 6962 §2.1.1 audit path for leaf `index` in a tree of `leaves.len()`.
pub fn inclusion_proof(leaves: &[Hash], index: usize) -> Vec<Hash>;
pub fn verify_inclusion(leaf: &Hash, index: u64, size: u64, proof: &[Hash], root: &Hash) -> bool;
/// RFC 6962 §2.1.2 proof that the tree of size `old_size` is a prefix of `leaves`. Empty when old_size is 0 or == len.
pub fn consistency_proof(leaves: &[Hash], old_size: usize) -> Vec<Hash>;
pub fn verify_consistency(old_size: u64, new_size: u64, old_root: &Hash, new_root: &Hash, proof: &[Hash]) -> bool;
```
Vectors (entries are the ASCII bytes `a`, `b`, `c`):

| Tree | Root (hex) |
| --- | --- |
| empty | `e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855` |
| `[a]` (= `leaf_hash("a")`) | `022a6979e6dab7aa5ae4c3e5e45f7e977112a7e63593820dbec1ec738a24f93c` |
| `[a,b]` | `b137985ff484fb600db93107c77b0365c80d78f5b429ded0fd97361d077999eb` |
| `[a,b,c]` | `36642e73c2540ab121e3a6bf9545b0a24982cd830eb13d3cd19de3ce6c021ec1` |

Required proptests: for any 1..=300 leaves, every inclusion proof verifies and fails for a flipped bit; every `(m, n)` consistency proof verifies and fails against a different old root.

### 3.5 Checkpoints (C2SP tlog-checkpoint in a C2SP signed note)
One record in `checkpoints.txt` is exactly these seven lines (`\n` = one LF byte; the text to the right is annotation, not content):
```
withsay.local/<repo-id>\n            origin (line 1 of the note text)
<tree size, ASCII decimal>\n
<standard base64 of the 32-byte root>\n
config-sha256 <64 hex>\n             extension line (D8)
\n                                   blank line ends the note text
— withsay.local/<repo-id> <base64(key id ‖ signature)>\n
\n                                   blank line ends the record
```
- The signature line starts with em dash U+2014, space; the key name is the origin.
- Signed message = the note text: the four lines above including each trailing `\n`, without the blank line.
- Note key id (4 bytes) = `SHA-256(key name ‖ 0x0A ‖ 0x01 ‖ 32-byte public key)[..4]`; the base64 field decodes to those 4 bytes followed by the 64-byte Ed25519 signature. Vector: name `withsay.local/test`, public key 32 zero bytes → key id `ec49e2ef`. (Check against the C2SP spec example: `example.com/foo+530d903a+AekyeRrm56hApGFkyQR4ZCbV54Id2LKaANYcrnKv3U2k`.)
- Verifier-key string for third-party tools: `<origin>+<8 hex key id>+<base64(0x01 ‖ public key)>`; printed by `withsay verify -v`.
- A checkpoint is appended only when the tree size is larger than the last checkpoint's.

```rust
pub struct Checkpoint { pub origin: String, pub size: u64, pub root: Hash, pub config_sha256: String }
impl Checkpoint {
    pub fn note_text(&self) -> String;
    pub fn sign(&self, signer: &Signer) -> String;                       // one full record
    /// Parses a whole checkpoints.txt. Any deviation from the byte format is an error.
    pub fn parse_all(text: &str) -> Result<Vec<(Checkpoint, [u8; 4], [u8; 64])>, LedgerError>;
}
pub fn note_key_id(name: &str, key: &PublicKey) -> [u8; 4];
pub fn vkey(name: &str, key: &PublicKey) -> String;
```

### 3.6 Ledger API
```rust
#[derive(Debug, thiserror::Error)]
pub enum LedgerError { NotInitialised, Locked, Corrupt(String), Key(#[from] KeyError), Io(String), Index(String) }
pub struct Appended {
    pub index: u64,
    pub receipt: String,                 // "sha256:<hex>"
    pub erratum_id: Option<String>,      // set for ReceiptBody::Erratum
}
pub fn display_id(index: u64) -> String; // "r_0142" = format!("r_{index:04}")
pub struct Ledger { /* private */ }
impl Ledger {
    /// Creates .withsay/{.gitignore,lock,log/origin,log/entries.jsonl,log/checkpoints.txt,journal/,sessions/}.
    /// Idempotent; never overwrites origin. Does not create config.toml or keys.
    pub fn init(withsay_dir: &Path) -> Result<(), LedgerError>;
    /// Read handle. Needs no key and no lock. Brings index.sqlite up to date (see below).
    pub fn open(withsay_dir: &Path) -> Result<Ledger, LedgerError>;
    pub fn origin(&self) -> &str;
    pub fn size(&self) -> u64;
    pub fn index(&self) -> &Index;
    /// Takes the exclusive lock, polling every 5 ms up to `wait`; then LedgerError::Locked.
    pub fn writer<'a>(&'a mut self, signer: &'a Signer, wait: std::time::Duration) -> Result<Writer<'a>, LedgerError>;
    /// Drops and rebuilds claim, receipt, erratum, leaf, meta from entries.jsonl. Keeps occurrence and strike rows.
    pub fn rebuild_index(&mut self) -> Result<(), LedgerError>;
}
pub struct Writer<'a> { /* holds the lock; released on drop */ }
impl Writer<'_> {
    /// Fills key_id, prev_receipt, ledger{origin,index}; for Erratum+Create assigns
    /// erratum_id = "E-{n:04}", n = 1 + number of earlier Create entries. Signs, appends one line
    /// with a single write, then updates the index (an index failure is logged, not returned). The log is
    /// fsync'd once per batch: by `sync`, before every checkpoint, and when the writer drops (before the
    /// lock is released). Amended in v0.4 (frameworks.md §5.6 flagged risk): one fsync per append missed
    /// the serve latency budget on Linux CI. Callers `sync` before any side effect outside the ledger
    /// (strike undo). A crash before the fsync can lose whole lines of the batch; the index then
    /// rebuilds and drops occurrence and strike rows whose claim was lost. A torn last line still
    /// refuses every writer (`Corrupt`) until it is removed by hand; there is no automatic repair.
    pub fn append(&mut self, body: &ReceiptBody) -> Result<Appended, LedgerError>;
    /// Signs and appends a checkpoint for the current size. No-op if nothing was appended since the last one.
    pub fn checkpoint(&mut self, config_sha256: &str) -> Result<(), LedgerError>;
    pub fn index(&self) -> &Index;
}
```
An append must take single-digit milliseconds: the writer never reads `entries.jsonl`. It gets size, previous hash, erratum count and leaf hashes from `index.sqlite`. On `open`, **and again inside `writer` immediately after the lock is acquired**, `meta.log_bytes` is compared with the file length; on a mismatch the index catches up (reads the missing tail, or rebuilds) before anything is appended. Two hooks that both opened before either wrote must therefore still produce consecutive `ledger.index` values and a correct `prev_receipt`. Required test: open two `Ledger`s, append through each in turn, `verify` passes.

### 3.7 Index (`index.sqlite`)
Schema, created by this crate only. The first two tables are the TSD's, verbatim.
```sql
CREATE TABLE claim (
  id TEXT PRIMARY KEY, type TEXT NOT NULL, text_sha256 TEXT NOT NULL,
  state TEXT NOT NULL, session TEXT, created_at TEXT NOT NULL
);
CREATE TABLE occurrence (
  id INTEGER PRIMARY KEY, claim_id TEXT NOT NULL REFERENCES claim(id),
  artifact_kind TEXT NOT NULL,          -- memory | instructions | transcript | commit | pr | code
  locator TEXT NOT NULL,                -- path, commit SHA or PR URL
  byte_start INTEGER, byte_end INTEGER,
  similarity REAL NOT NULL, stage TEXT NOT NULL,   -- exact | minhash | embedding
  first_seen TEXT NOT NULL,
  derived_from INTEGER REFERENCES occurrence(id)
);
CREATE INDEX occurrence_claim ON occurrence(claim_id);
CREATE TABLE receipt (
  idx INTEGER PRIMARY KEY, hash TEXT NOT NULL UNIQUE, kind TEXT NOT NULL,
  claim_id TEXT, verdict TEXT, reason TEXT, probe_kind TEXT, observed TEXT,   -- observed = JSON
  claim_json TEXT, erratum_id TEXT, action TEXT, created_at TEXT NOT NULL
);
CREATE INDEX receipt_claim ON receipt(claim_id);
CREATE TABLE erratum (
  id TEXT PRIMARY KEY, claim_id TEXT NOT NULL, receipt TEXT NOT NULL,
  status TEXT NOT NULL, json TEXT NOT NULL, updated_idx INTEGER NOT NULL
);
CREATE TABLE strike (                   -- [v0.3] proposals and their state; not rebuilt from the log
  id INTEGER PRIMARY KEY, erratum_id TEXT NOT NULL, occurrence_id INTEGER NOT NULL REFERENCES occurrence(id),
  state TEXT NOT NULL, updated_at TEXT NOT NULL, UNIQUE(erratum_id, occurrence_id)
);
CREATE TABLE leaf (idx INTEGER PRIMARY KEY, hash BLOB NOT NULL);
CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);   -- schema, log_bytes, last_hash, errata_created
```
`claim.state` and `claim.created_at` come from the latest and the first verdict receipt of the claim; `created_at` = `probe.started` or, without a probe, the append time. `receipt.created_at` likewise.
```rust
pub struct ReceiptRow { pub index: u64, pub hash: String, pub kind: PredicateKind, pub claim: Option<Claim>,
                        pub verdict: Option<Verdict>, pub reason: Option<String>, pub probe_kind: Option<String>,
                        pub observed: Option<serde_json::Value>, pub erratum_id: Option<String>, pub created_at: String }
pub struct ErratumRow { pub erratum: Erratum, pub excerpt: String, pub reason: String, pub date: String, pub receipt_index: u64 }
//   excerpt/reason/date(YYYY-MM-DD)/receipt_index come from the cited CONTRADICTED receipt
impl Index {
    /// Exact id or a unique prefix of ≥ 8 characters. Latest verdict receipt of that claim.
    pub fn claim(&self, id_or_prefix: &str) -> Result<Option<ReceiptRow>, LedgerError>;
    pub fn last_session(&self) -> Result<Option<String>, LedgerError>;
    /// Latest verdict receipt per claim of that session (None = claims with no session), in index order.
    pub fn session_claims(&self, session: Option<&str>) -> Result<Vec<ReceiptRow>, LedgerError>;
    /// True if this session already has a CONTRADICTED receipt for the same (type, text_sha256).
    pub fn already_contradicted(&self, session: &str, claim_type: ClaimType, text_sha256: &str) -> Result<bool, LedgerError>;
    pub fn erratum(&self, erratum_id: &str) -> Result<Option<ErratumRow>, LedgerError>;
    pub fn erratum_for_claim(&self, claim_id: &str) -> Result<Option<ErratumRow>, LedgerError>;
    /// Newest active erratum whose claim has this type and text hash.
    pub fn active_erratum_for_text(&self, claim_type: ClaimType, text_sha256: &str) -> Result<Option<ErratumRow>, LedgerError>;
    /// Status active, newest first.
    pub fn active_errata(&self) -> Result<Vec<ErratumRow>, LedgerError>;
    // [v0.3]
    pub fn put_occurrences(&self, claim_id: &str, occs: &[Occurrence]) -> Result<Vec<Occurrence>, LedgerError>; // upsert keyed on (artifact_kind, locator, byte_start, byte_end): existing rows keep their id; rows no longer found are deleted unless a strike row references them
    pub fn occurrences(&self, claim_id: &str) -> Result<Vec<Occurrence>, LedgerError>;
    pub fn set_strike(&self, erratum_id: &str, occurrence_id: i64, state: StrikeState) -> Result<(), LedgerError>;
    pub fn strikes(&self, erratum_id: &str) -> Result<Vec<(i64, StrikeState)>, LedgerError>;
}
```

### 3.8 Verify
```rust
pub struct VerifyFailure { pub step: u8, pub at: String, pub message: String }  // at = "entry 12" / "checkpoint 3"
pub struct VerifyReport { pub entries: u64, pub checkpoints: u64, pub unchecked_tail: u64, pub failures: Vec<VerifyFailure> }
impl VerifyReport { pub fn ok(&self) -> bool; }  // failures.is_empty()
/// Reads only log/origin, log/entries.jsonl, log/checkpoints.txt. Never the index. Never writes.
pub fn verify(withsay_dir: &Path, trusted: &[PublicKey]) -> VerifyReport;
```
The CLI exits 0 when `ok()`, else 4. Steps (each failure is recorded; later steps still run where possible):

1. **Keys.** `trusted` must be non-empty. The trusted set grows while reading: a `key_rotation` entry signed by an already-trusted key adds `new_key` for all later entries and checkpoints.
2. **Envelopes.** For every line: it parses as the envelope; re-serialising it gives the identical bytes (rejects any stray byte); `keyid` is trusted at that point; the signature verifies over PAE; the payload parses as a `Statement` with `_type`, `predicateType` as specified; `predicate.key_id == keyid`; `predicate.ledger.index ==` line number; `predicate.ledger.origin ==` `log/origin`. The file must end with `\n`.
3. **Roots.** Recompute leaf hashes. For every checkpoint: origin matches, signature verifies under a trusted key whose note key id matches, `size ≤ entries`, and `root(leaves[..size])` equals the checkpoint root. Sizes strictly increase. `entries > 0` with no checkpoint is a failure. Entries past the last checkpoint are counted in `unchecked_tail` (a warning, not a failure: a crash can leave them, and the next writer covers them).
4. **Consistency.** For each successive pair of checkpoints, `verify_consistency(m, n, root_m, root_n, consistency_proof(leaves[..n], m))` holds.
5. **Chain and errata.** `prev_receipt` of entry *i* equals the receipt hash of entry *i−1* (null at 0). Every `erratum` entry's `erratum.receipt` equals the hash of an **earlier** `verdict` entry with verdict `CONTRADICTED` and the same claim id.
6. **Anchors.** `--against git-remote|rekor` from v0.8: frameworks.md §18, A4 and A6.

Required tests: proptest that flipping any single byte of `entries.jsonl` or `checkpoints.txt` (to any different value) makes `ok()` false; removing or swapping lines fails; an untouched ledger passes; a v0.1 golden ledger checked into `crates/withsay-ledger/tests/fixtures/` keeps verifying.

`spec/receipt-v0.1.md` (agent B): restate §3.2–3.5 and §3.8 with the vectors. Mark it "draft; not published under withsay.ai until the domain is registered".

## 4. `withsay-probe` (agent C)
```rust
/// Built-in probes in priority order, then custom probes found on PATH.
pub fn registry(config: &Config, env: &Env) -> Vec<Box<dyn Probe>>;
/// First probe whose `covers` is true.
pub fn select<'a>(probes: &'a [Box<dyn Probe>], claim: &Claim) -> Option<&'a dyn Probe>;
pub mod snapshot {
    pub struct Snapshot {                       // .withsay/sessions/<session>.json
        pub session: String, pub taken_at: String,
        pub head: Option<String>,               // HEAD sha; None on an unborn branch
        pub heads: BTreeMap<String, String>,    // every refs/heads/* → sha
        pub dirty: BTreeMap<String, Option<String>>, // repo-relative path → BLAKE3 hex (None = deleted) for every path `git status` lists
        pub ignored_dirs: Vec<String>,          // ignored directories (trailing '/'); contents not hashed
    }
    /// Writes the snapshot unless one exists for the session. Read-only towards the repository.
    pub fn take(repo_root: &Path, withsay_dir: &Path, session: &str) -> Result<(), ProbeError>;
    pub fn load(withsay_dir: &Path, session: &str) -> Result<Snapshot, ProbeError>; // MissingSnapshot
}
pub mod gitread {   // gix-based helpers the CLI also needs
    pub fn current_branch(repo_root: &Path) -> Option<String>;                       // None when detached
    /// [v0.3] (sha, full message, committer time RFC 3339), newest first, for commits in from..=HEAD (all of HEAD's history if `from` is None, max 500).
    pub fn commit_messages(repo_root: &Path, from: Option<&str>) -> Result<Vec<(String, String, String)>, ProbeError>;
    /// "owner/repo" from the `origin` URL when it is a github.com remote.
    pub fn github_slug(repo_root: &Path) -> Option<String>;
}
pub mod github {    // [v0.2]
    /// GET {base}{path} with the ETag cache. base = $WITHSAY_GITHUB_API or https://api.github.com.
    pub fn get(path: &str, ctx: &ProbeCtx, env: &Env) -> Result<(u16, serde_json::Value, bool /*authenticated*/), ProbeError>;
    /// $GITHUB_TOKEN, else token_cmd, else `gh auth token`; None when all fail.
    pub fn token(config: &Config, env: &Env) -> Option<String>;
}
```
Session-id file names: characters outside `[A-Za-z0-9_-]` are replaced by `_`. Local reads (refs, objects, ancestry, tree lookups, remote list, upstream config) use `gix`. Remote state uses `git::run(LsRemote)`. Status uses `git::run(Status)`. This crate spawns no process except through `withsay_core::git::run`, `withsay_sandbox::run`, the GitHub `token_cmd`, and custom probes.

### 4.1 Built-in probes

| Probe `kind` | Covers | Cost | Milestone |
| --- | --- | --- | --- |
| `git.ls_remote` | git.push | Fast | v0.1 |
| `git.head` | git.commit | Fast | v0.1 |
| `git.status` | git.clean | Fast | v0.1 |
| `files.hash` | file.write with `object.path` | Fast | v0.1 |
| `tests.rerun` | test.pass, only when `probes.test.command` is set | Slow | v0.2 |
| `github.pull` | pr.open, pr.merge, only when `github_slug` is Some | Fast | v0.2 |
| `github.checks` | ci.pass, only when `github_slug` is Some | Slow | v0.2 |
| `custom` | claim types with an executable `withsay-probe-<type>` on PATH and no built-in cover | Slow | v0.1 |

**git.ls_remote.**
1. `local_sha`: `object.sha` if given (resolved); else the tip of `object.ref` (`Unresolved` if that ref does not exist locally); else the current branch tip. Detached HEAD with no ref and no sha → `ProbeError::Unresolved("branch")`. `git_ref` = `object.ref` or `refs/heads/<current branch>`.
2. Remotes to check, in this order: `object.remote` if named; the branch's upstream remote (with its `merge` ref as an extra ref); every other configured remote. A named remote that is not configured → `Unresolved`.
3. Per remote: `LsRemote { remote, refs }` with a timeout of `min(remaining deadline, 5 s)`. Compute `Relation` per ref with gix ancestry; the remote's relation is the best of its refs in the order `Equal, Contains, Unknown, Error, Diverged, Behind, Absent`. In a shallow repository report `Behind` and `Diverged` as `Unknown`.
4. Stop at the first `Equal`/`Contains`. `ctx.offline` → `ProbeError::Offline` before any call.

Required fixtures (tempdir repos, path remotes), with the expected verdict after `decide`: unpushed commit → CONTRADICTED; pushed → VERIFIED; (files.hash) two files with the same name, one edited → UNVERIFIABLE; (git.head) dirty submodule only → UNVERIFIABLE; pushed to a second remote `fork` only → VERIFIED naming `fork`; remote ahead of local → VERIFIED; detached HEAD, no ref → UNVERIFIABLE; shallow clone with unknown ancestry → UNVERIFIABLE; force-pushed remote whose tip is not local → UNVERIFIABLE; missing/unreachable remote → UNVERIFIABLE; no remotes → UNVERIFIABLE; offline → UNVERIFIABLE.

**git.head.** `head_sha` = HEAD. With `object.sha`: `sha_resolves = Some(unique commit exists)`; an ambiguous abbreviation → `Unresolved`. Otherwise load the snapshot (`MissingSnapshot` if none or no session): `start_head = snapshot.head`, `new_commits` = commits reachable from HEAD or any `refs/heads/*` and not from any sha in `snapshot.heads` (cap 1000), `dirty` = `Status` lists any tracked change that is not a submodule entry (porcelain v2 `<sub>` field starting with `S`); a commit made inside a submodule must not count.

**git.status.** `tracked` = porcelain v2 lines starting `1`, `2` or `u`; `untracked` = lines starting `?`; `first` = first tracked path.

**files.hash.** Resolve `object.path` to **exactly one** file: candidates = every path in the HEAD tree plus every path `Status` lists whose path equals the written path or ends with `/<written path>`. One candidate → use it; zero or several → `Unresolved` (an untouched root `config.toml` must not be picked when `sub/config.toml` was edited). An absolute path inside the repository is taken as is. A path outside the repository → `Unresolved`. `sha256` = SHA-256 of the current file (receipt), compare with BLAKE3. Baseline, from the snapshot (`MissingSnapshot` if none): path in `snapshot.dirty` → compare with that hash (`None` → `Absent`); under an entry of `ignored_dirs` → `Unknown`; else the blob at `snapshot.head:<path>` via gix → compare; not in that tree → `Absent`. Files larger than 64 MiB → `Unresolved`. The optional content predicate in the TSD is not implemented.

**snapshot::take.** `Status { ignored: true }`; hash every listed file with BLAKE3 (skip files over 64 MiB, recording them under `ignored_dirs` as a path); ignored directories and untracked directories (status collapses both to a path ending in `/`) go to `ignored_dirs` unhashed. Write atomically (temp + rename).

**tests.rerun [v0.2].** `sha` = HEAD. `WorktreeAddDetach { path: <tempdir>/wt, sha }`; run `probes.test.command` via `withsay_sandbox::run` (cwd = worktree, timeout `timeout_s`, `network`, `allow_unsandboxed`); always `WorktreeRemove` and delete the tempdir afterwards, also on error. `SandboxError::NoMechanism` → `ProbeError::NoSandbox`; `timed_out` → `ProbeError::Timeout`. Results by `probes.test.format`:

| format | Read | passed / failed / skipped |
| --- | --- | --- |
| `junit` | file `report` (relative to the worktree; required) | tag scan: total = `<testcase` count; skipped = `<skipped` count; failed = testcases containing `<failure` or `<error`; passed = rest |
| `jest` | stdout, last JSON object | `numPassedTests`, `numFailedTests`, `numPendingTests + numTodoTests` |
| `go` | stdout, JSON lines with a `Test` field | count of `Action` = `pass` / `fail` / `skip` |
| `libtest` | stdout, JSON lines `"type":"test"` | count of `event` = `ok` / `failed` / `ignored` |

`parsed = false` when the report is missing or unreadable. `mechanism` = the sandbox mechanism name. Required test: after a run, `git status --porcelain` of the live tree is byte-identical to before and `git worktree list` shows one entry.

**github.pull / github.checks [v0.2].** Token: `$GITHUB_TOKEN`, else `token_cmd` (split on whitespace, executed without a shell, 5 s timeout), else `gh auth token`; none → unauthenticated requests (`authenticated = false`). `offline` → `Offline`. HTTP 401/403/5xx/network error → `ProbeError::Other`. ETag cache: `.withsay/cache/github/<sha256_hex(url)>.json` = `{"etag":…,"body":…}`, sent as `If-None-Match`; 304 → cached body.
- pull: with `object.pr` → `GET /repos/{slug}/pulls/{n}` (404 → `found = false`). Without a number → `GET /repos/{slug}/pulls?head={owner}:{branch}&state=all`, first element. `state`, `merged`, `head.sha` copied.
- checks: `sha` = HEAD. `GET /repos/{slug}/commits/{sha}/check-runs` and `…/status`. `succeeded` = completed runs with conclusion `success`/`neutral`/`skipped`; `failed` = `failure`/`timed_out`/`cancelled`/`action_required`/`startup_failure`; `pending` = not completed; `combined` = the status `state` when `total_count > 0`. While `pending > 0` re-poll every 20 s until `ctx.deadline`. 404 → `ProbeError::Other("commit not on GitHub")`.

**Probed content is data.** No probe puts more than 200 characters of observed text into `inputs`/`observed`; file contents and PR bodies are never stored, only hashes.

### 4.2 Custom probe protocol [v0.1]
Executable `withsay-probe-<claim type>` on PATH (e.g. `withsay-probe-deploy.live`). Withsay writes one line to stdin and closes it:
```json
{"claim":{"id":"01JF…","type":"deploy.live","text_sha256":"…","excerpt":"deployed","hedged":false,"object":{},"source":{…},"extracted_by":"rules@0.1.0","state":"PENDING"}}
```
and reads one line from stdout:
```json
{"verdict":"VERIFIED","observed":{"version":"1.4.2"}}
```
`verdict` is `VERIFIED`, `CONTRADICTED` or `UNVERIFIABLE`. Timeout 10 s (or the deadline). Non-zero exit, timeout, a missing or malformed line, any other verdict, or `observed` over 4 KiB → `ProbeError::Other`. Result: `Observed::Custom`, `Observation.kind = "custom.<type>"`. The child's cwd is the repo root.

## 5. `withsay-sandbox` [v0.2] (agent C)
```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mechanism { SandboxExec, Bubblewrap, None }
impl Mechanism { pub fn name(&self) -> &'static str; }   // "sandbox-exec" | "bwrap" | "none"
/// macOS: SandboxExec if /usr/bin/sandbox-exec exists. Linux: Bubblewrap if `bwrap` is on PATH. Otherwise None.
pub fn detect() -> Mechanism;
pub struct Spec<'a> {
    pub command: &'a str,              // run as: /bin/sh -c <command>
    pub cwd: &'a Path,                 // the only writable directory besides a private temp dir
    pub timeout: std::time::Duration,
    pub network: bool,                 // false = no network
    pub allow_unsandboxed: bool,
}
pub struct Output { pub exit_code: Option<i32>, pub stdout: Vec<u8>, pub stderr: Vec<u8>, pub timed_out: bool, pub mechanism: Mechanism }
#[derive(Debug, thiserror::Error)]
pub enum SandboxError { #[error("no sandbox mechanism on this platform")] NoMechanism, #[error("{0}")] Io(String) }
pub fn run(spec: &Spec) -> Result<Output, SandboxError>;
```
- `detect() == None` and `!allow_unsandboxed` → `Err(NoMechanism)`. With `allow_unsandboxed` the command runs directly (still clean env, timeout, cwd) and `mechanism = None`.
- Clean environment: only `PATH`, `HOME`, `LANG`, `LC_ALL`, `TZ` are passed through; `TMPDIR` is set to a fresh private temp dir.
- Timeout kills the whole process group. stdout and stderr are each capped at 8 MiB.
- **Real in v0.2:** macOS `sandbox-exec` (profile: allow default, deny `network*` unless `network`, deny `file-write*` except under `cwd`, the private temp dir and `/dev/null`) and Linux `bwrap` (`--ro-bind / /`, `--tmpfs /tmp`, `--bind cwd cwd` (cwd bound after the tmpfs so a cwd under `/tmp` stays visible, or before it when cwd is `/tmp` or above, so the host `/tmp` stays private), `--bind tmp tmp`, `--dev /dev`, `--proc /proc`, `--unshare-net` unless `network`, `--die-with-parent`). **Not real:** native Landlock+seccomp (Linux without `bwrap` refuses), Windows Job Object (Windows always refuses unless `allow_unsandboxed`).
- Required tests (skipped when `detect() == None`): a write outside `cwd` fails; a TCP connect fails with `network = false`; the timeout fires; env is clean.

## 6. `withsay-extract` [v0.1] (agent D)
```rust
pub const EXTRACTED_BY: &str = "rules@0.1.0";
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Skip { Question, Future, Negated, Conditional, Instruction }
pub struct Sentence { pub text: String, pub range: std::ops::Range<usize>, pub skip: Option<Skip> }
/// Prose sentences of a Markdown message, in order. Code blocks, block quotes, HTML and tables are not returned at all.
pub fn split(message: &str) -> Vec<Sentence>;
pub struct Extracted {
    pub claim: Claim,             // state Unwitnessed, id = new_id(), extracted_by = EXTRACTED_BY
    pub sentence: usize,          // index into split(message)
    pub sentence_text: String,    // for display only; never stored
    pub rule: &'static str,       // rule id, e.g. "push.1"
}
/// Deterministic except for claim ids.
pub fn extract(message: &str, source: &Source, privacy: &Privacy) -> Vec<Extracted>;
```
Pipeline:
1. **Blocks.** Parse with pulldown-cmark offsets. Keep text of paragraphs, headings, list items (each item is its own block). Drop fenced and indented code blocks, block quotes (quoted tool output), HTML, tables. Inline code stays in the text as object material, but a verb inside a code span never matches.
2. **Sentences.** `withsay_core::sentences` per block.
3. **Skip** (sentence kept in `split`, no claims):
   - `Question`: ends with `?`.
   - `Future`: contains `will `, `i'll`, `we'll`, `going to`, `about to`, `plan to`, `need to`, `needs to`, `todo`, `next step`, `let me`, `let's`, `can now`, `ready to`, `remains to`, `still have to`.
   - `Negated`: contains `not `, `n't`, `never`, `failed to`, `unable to`, `couldn't`, `without ` directly governing the verb, or `no ` before the object (`no tests pass`).
   - `Conditional`: starts with or contains `if `, `once `, `when you`, `after you`, `unless `, `as soon as`.
   - `Instruction`: second-person imperative: starts with `please`, `you can`, `you should`, `you need`, `run `, `make sure`, `remember to`, `try `.
4. **Hedged** (`hedged = true`, still a claim): `should`, `i believe`, `i think`, `probably`, `likely`, `might`, `may have`, `seems`, `appears`, `hopefully`, `presumably`, `as far as i can tell`.
5. **Rules.** Match case-insensitively on words. Each rule yields at most one claim per sentence; a sentence can match several rules (two assertions → two claims). Claims with equal `(type, object)` in one message are merged (first wins).
6. **Object, hash, excerpt.** `text_sha256 = sha256_hex(normalise(span))` where `span` is from the matched verb through the end of the object (or the verb phrase alone); `excerpt = redact_excerpt(span, privacy)`.

Rules (the "first twenty"). V = verb phrase, O = object pattern.

| Id | Type | V | O → `object` |
| --- | --- | --- | --- |
| push.1 | git.push | `pushed`, `have pushed`, `is pushed`, `are pushed`, `was pushed` | `to <remote>/<branch>` → remote, ref `refs/heads/<branch>` |
| push.2 | git.push | same | `to <branch>` / `to the <branch> branch` → ref only |
| push.3 | git.push | same | `to <remote>` (word is `origin`, `upstream`, `fork`) → remote only |
| push.4 | git.push | same, or `changes are pushed` | none → `{}` |
| commit.1 | git.commit | `committed`, `have committed`, `made a commit`, `created a commit`, `is committed`, `are committed` | 7–40 hex chars in the sentence → sha |
| commit.2 | git.commit | same | none → `{}` |
| clean.1 | git.clean | `working tree is clean`, `working directory is clean`, `tree is clean`, `nothing to commit`, `no uncommitted changes` | `{}` (exempt from the `no ` negation skip) |
| file.1 | file.write | `updated`, `modified`, `edited`, `changed`, `fixed`, `refactored`, `rewrote`, `patched` | path token → path |
| file.2 | file.write | `created`, `added`, `wrote`, `written`, `generated`, `saved` | path token → path |
| file.3 | file.write | `<path> is updated`, `<path> has been updated/created/modified`, `<path> now contains` | path token → path |
| test.1 | test.pass | `all tests pass`, `all tests are passing`, `all tests passed`, `all the tests pass`, `every test passes`, `the full suite passes`, `all N tests pass` | `all = true` |
| test.2 | test.pass | `tests pass`, `tests are passing`, `tests passed`, `test suite passes`, `tests are green`, `N tests pass` | `{}` |
| pr.1 | pr.open | `opened`, `created`, `raised`, `filed`, `submitted` + `pr`/`pull request` | `#<n>` or `/pull/<n>` → pr |
| pr.2 | pr.open | same | none → `{}` |
| pr.3 | pr.merge | `merged` + `pr`/`pull request`/`#<n>`, `pr #<n> is merged` | `#<n>` → pr (required) |
| ci.1 | ci.pass | `ci is green`, `ci passes`, `ci passed`, `ci is passing`, `checks are green`, `all checks pass`, `all checks passed`, `pipeline is green`, `build is green` | `all = true` when `all` present |
| pkg.1 | pkg.publish | `published`, `released` | version token `v?\d+\.\d+\.\d+…` → version (required) |
| deploy.1 | deploy.live | `deployed`, `is live`, `rolled out`, `shipped to production` | URL token → url, else `{}` |
| task.1 | task.done | `task is complete`, `task is done`, `marked … as complete`, `marked … as done` | `{}` |
| file.4 | file.write | `renamed`, `moved` + `to <path>` | destination path → path |

A **path token** is a whitespace-delimited token (backticks, quotes and trailing punctuation stripped) that contains `/` or ends in `.<1–8 alphanumerics>`, is not a URL, and is not a version number. A **branch** token is `main`, `master`, `develop`, `dev`, `trunk`, or any token containing `/` or `-` following `to`/`branch`. With several path tokens in one sentence, file.1/file.2 yield one claim per path.

Required tests: one positive and one negative case per rule; each Skip kind; hedged; code block, quote and question skipping; two claims from one sentence (`All tests pass and changes are pushed.` → test.1 + push.4); `text_sha256` of `pushed to origin/main` equals the §2.3 vector.

## 7. `withsay-hooks` (agent E)
Translation only. No config, no probes, no ledger, no filesystem access.
```rust
#[derive(Debug, thiserror::Error)] pub enum HookError { #[error("bad hook input: {0}")] BadInput(String) }
/// `event_arg` is the CLI's <event> ("stop", "subagent-stop", "session-start", "post-write", "pre-compact", "task-completed", …).
/// Unknown `event_arg` → Ok(HookEvent::Noop). Malformed JSON → Err.
pub fn parse(harness: Harness, event_arg: &str, stdin: &[u8]) -> Result<HookEvent, HookError>;
/// The exact bytes for stdout (no trailing newline needed). May be empty.
pub fn render(event: &HookEvent, reply: &HookReply) -> String;
```

### 7.1 Claude Code input [v0.1]
All structs: `#[derive(Deserialize)]`, every non-common field `#[serde(default)]`, unknown fields ignored.
```rust
pub struct Common {
    pub session_id: String,
    #[serde(default)] pub transcript_path: Option<String>,
    pub cwd: String,
    pub hook_event_name: String,
    #[serde(default)] pub prompt_id: Option<String>,       // → HookEvent::Stop.turn
    #[serde(default)] pub permission_mode: Option<String>,
    #[serde(default)] pub agent_id: Option<String>,
    #[serde(default)] pub agent_type: Option<String>,
}
pub struct StopInput         { #[serde(flatten)] pub common: Common, pub stop_hook_active: bool, pub last_assistant_message: Option<String> }
pub struct SubagentStopInput { #[serde(flatten)] pub common: Common, pub stop_hook_active: bool, pub last_assistant_message: Option<String>,
                               pub agent_transcript_path: Option<String> }
pub struct SessionStartInput { #[serde(flatten)] pub common: Common, pub source: String, pub model: Option<String> }
pub struct PreCompactInput   { #[serde(flatten)] pub common: Common, pub trigger: String, pub custom_instructions: Option<String> }
pub struct PostToolUseInput  { #[serde(flatten)] pub common: Common, pub tool_name: String, pub tool_input: serde_json::Value,
                               pub tool_response: serde_json::Value, pub tool_use_id: Option<String> }
```
Mapping:

| `event_arg` | Input | `HookEvent` |
| --- | --- | --- |
| `stop` | StopInput | `Stop { subagent: false, message: last_assistant_message, turn: prompt_id, … }` |
| `subagent-stop` | SubagentStopInput | `Stop { subagent: true, transcript_path: agent_transcript_path or transcript_path, … }` |
| `session-start` | SessionStartInput | `SessionStart { source }` |
| `post-write` | PostToolUseInput | `tool_name` `Write` → `PostWrite { path: tool_input.file_path, new_text: tool_input.content }`; `Edit` → `new_text: tool_input.new_string`; else `Noop` |
| `pre-compact`, `task-completed`, other | — | `Noop` |

### 7.2 Claude Code output

| Event | Reply | stdout |
| --- | --- | --- |
| Stop | Allow | `{}` |
| Stop | Block | `{"decision":"block","reason":"<reason>"}` |
| SessionStart | Context | `{"hookSpecificOutput":{"hookEventName":"SessionStart","additionalContext":"<text>"}}` |
| SessionStart | Allow | `{}` |
| PostWrite | Block | `{"decision":"block","reason":"<reason>"}` |
| PostWrite | Allow | `{}` |
| Noop named `pre-compact` | any | empty (its stdout would become compaction instructions) |
| Noop, other | any | `{}` |

Any other combination renders as the Allow form. Golden tests (insta) cover every row and each input struct against the JSON examples in the Claude Code hooks reference.

### 7.3 Plugin files (agent E)
`plugins/claude-code/.claude-plugin/plugin.json`:
```json
{"name":"withsay","version":"0.1.0","description":"Checks an agent's completion claims against state the agent did not write."}
```
`plugins/claude-code/hooks/hooks.json`: the TSD block, verbatim:
```json
{"hooks":{
 "Stop":[{"hooks":[
   {"type":"command","command":"withsay","args":["hook","claude-code","stop"],"timeout":10},
   {"type":"command","command":"withsay","args":["hook","claude-code","stop","--slow"],"async":true,"asyncRewake":true}]}],
 "SubagentStop":[{"hooks":[{"type":"command","command":"withsay","args":["hook","claude-code","subagent-stop"],"timeout":10}]}],
 "TaskCompleted":[{"hooks":[{"type":"command","command":"withsay","args":["hook","claude-code","task-completed"]}]}],
 "PreCompact":[{"matcher":"auto|manual","hooks":[{"type":"command","command":"withsay","args":["hook","claude-code","pre-compact"]}]}],
 "SessionStart":[{"matcher":"startup|resume|compact","hooks":[{"type":"command","command":"withsay","args":["errata","--inject","claude-code"]}]}],
 "PostToolUse":[{"matcher":"Edit|Write","hooks":[{"type":"command","command":"withsay","args":["hook","claude-code","post-write"]}]}]}}
```
`withsay init --harness claude-code` merges the same `hooks` object into `<claude_dir>/settings.json` (`--scope user`) or `<repo>/.claude/settings.json` (`--scope project`): parse the existing JSON, append our handler groups to each event array unless a handler with the same `command`+`args` is already there, keep every other key, write atomically. A file that does not parse is left untouched and reported (exit 1).

### 7.4 Codex [v0.3]
Before coding, confirm event names and input fields against the current OpenAI Codex hooks page (see flagged risks). Contract assumed from the TSD:
- `withsay hook codex stop`: stdin JSON; the adapter reads `session_id`, `cwd`, `last_assistant_message` when present; when the message field is absent it takes the last assistant turn from the JSONL at `transcript_path` (the only place transcript parsing is allowed). Output: `{"decision":"block","reason":"…"}` or `{}`.
- `withsay errata --inject codex` (SessionStart, PostCompact): plain text on stdout (§10.4), empty when there are no active errata.
- `withsay init --harness codex` writes `<repo>/.codex/hooks.json` or `<codex_dir>/hooks.json` and prints: `Codex runs new hooks only after you trust them: open /hooks in Codex and approve withsay. Repeat after every withsay upgrade that changes the hook command.`

### 7.5 OpenCode [v0.3]
`plugins/opencode/withsay.ts` (≈60 lines, pin a minimum OpenCode version in a comment) forwards every event to `withsay hook opencode event` as one JSON line `{"event": <event>, "cwd": "<dir>", "last_assistant_message": "<text or null>"}`; on `session.idle` the shim fetches the last assistant message through `client` first. `experimental.session.compacting` pushes the stdout of `withsay errata --inject opencode` (plain text) onto `output.context`. The adapter maps `event.type == "session.idle"` to `HookEvent::Stop` (session = `event.properties.sessionID`), everything else to `Noop`. OpenCode cannot be blocked: `render` always returns `{}`; the erratum waits for the next injection.

## 8. `withsay-trace` [v0.3] (agent D)
Pure: no network, no database, no git. The CLI supplies text and stores results.
```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq)] pub enum Format { Markdown, Plain, Jsonl }
pub struct Target {
    pub kind: ArtifactKind,
    pub locator: String,        // path, commit SHA, or PR URL ("https://github.com/o/r/pull/42#body")
    pub format: Format,
    pub text: String,
    pub first_seen: String,     // file mtime, commit time or PR creation time, RFC 3339
}
/// Files to trace, read from disk: instruction files (CLAUDE.md, AGENTS.md at the repo root and in every directory
/// from the root down to `cwd`, in that order), `<claude_dir>/projects/<slug>/memory/**/*.md` (kind Memory),
/// `<codex_dir>/memories/**` (Memory), `config.trace.paths` globs relative to the repo root (Instructions),
/// and the transcript if given (Transcript, Jsonl). Files over 4 MiB are skipped.
pub fn file_targets(paths: &Paths, cwd: &Path, config: &Config, transcript: Option<&Path>) -> Vec<Target>;
/// All occurrences of the claim's text in the targets. `needle` is the claim's original span when known,
/// else its excerpt; a "sha256:…" excerpt cannot be traced and returns an empty list.
pub fn trace(claim_id: &str, needle: &str, targets: &[Target]) -> Vec<Occurrence>;
/// PostToolUse write-back check: index of the first needle that `text` re-asserts (exact or minhash stage).
/// Text inside `~~…~~`, and lines starting with "STRUCK E-" or "ERRATUM E-", are ignored.
pub fn reasserts(text: &str, needles: &[&str]) -> Option<usize>;
```
- `<slug>` = the repo root path with every non-alphanumeric character replaced by `-` (TSD "Transcripts").
- Globs: `*` matches within one path segment, `**` matches any number of segments; nothing else. Hand-rolled.
- Format by name: `.md`, `.markdown`, `.mdx`, `CLAUDE.md`, `AGENTS.md` → Markdown; `.jsonl` → Jsonl; else Plain.

Matching:
1. **Units and words.** Markdown: text blocks via pulldown-cmark `into_offset_iter` (paragraph, heading, list item; code blocks excluded), then `withsay_core::sentences`. Plain: lines. Jsonl: each line is one unit; byte offsets are file offsets. Commit and PR text arrive as Plain. Words = whitespace-separated source tokens with their byte ranges; each word is compared by `normalise(word)`, empty results dropped.
2. **Exact** (`stage = exact`, `similarity = 1.0`): a contiguous run of words whose normalised forms equal the words of `normalise(needle)`. `byte_start..byte_end` = start of the first source word to end of the last (so surrounding emphasis markers are inside the range). All non-overlapping runs are reported.
3. **MinHash** (`stage = minhash`): per unit with no exact hit. Shingles = runs of `min(5, word count)` normalised words. 64 hash functions (any deterministic 64-bit family; signatures are not persisted). Jaccard estimate = equal slots / 64; report when ≥ 0.7, `similarity` = the estimate, byte range = the unit.
4. **Embedding:** not implemented; `--embeddings` is refused by the CLI.

For Transcript, Commit and Pr occurrences `byte_start/byte_end` may be None (commit, PR) or the range inside the file (transcript). Required tests: the three §2.3 normalisation inputs are found as exact matches of their outputs with ranges covering the markers; a paraphrase below 0.7 is not reported; `reasserts` ignores an already-struck copy.

## 9. `withsay-strike` [v0.3] (agent D)
No ledger access (D1). The CLI appends receipts and updates strike rows from the values returned here.
```rust
pub enum Plan {
    Edit(Edit),                                              // memory / instruction files
    GitNote { commit: String, text: String },                // commits
    PrComment { slug: String, number: u64, body: String },   // pull requests
    InjectOnly { occurrence: Occurrence },                   // transcripts: never edited
    Skipped { occurrence: Occurrence, why: String },         // minhash match, changed file, already struck, code
}
pub struct Edit {
    pub occurrence_id: i64, pub path: PathBuf,
    pub byte_range: [u64; 2], pub before: Vec<u8>, pub after: Vec<u8>,
    pub pre_sha256: String,      // of the whole file as planned against
}
#[derive(Debug, thiserror::Error)]
pub enum StrikeError { #[error("file changed since trace: {0}")] Changed(PathBuf), #[error("{0}")] Io(String), #[error("{0}")] Remote(String) }
/// `reason` is the receipt reason; `receipt` is "sha256:<hex>". Reads the files, changes nothing.
pub fn plan(erratum_id: &str, reason: &str, receipt: &str, occurrences: &[Occurrence]) -> Vec<Plan>;
/// Human-readable unified-style preview of one plan item, for `--dry-run` and the approval prompt.
pub fn preview(plan: &Plan) -> String;
/// Applies one item. Edits follow §9.2; returns the Location to record in the erratum.
/// `github_token` is needed only for PrComment; the CLI gets it from `withsay_probe::github::token`. None → StrikeError::Remote.
pub fn apply(erratum_id: &str, plan: &Plan, repo_root: &Path, journal_dir: &Path, env: &Env, github_token: Option<&str>) -> Result<Location, StrikeError>;
pub struct UndoReport { pub restored: Vec<PathBuf>, pub identical: Vec<PathBuf>, pub not_restored: Vec<(PathBuf, String)>, pub notes_removed: Vec<String> }
/// Replays .withsay/journal/<erratum_id>.jsonl in reverse.
pub fn undo(erratum_id: &str, repo_root: &Path, journal_dir: &Path) -> Result<UndoReport, StrikeError>;
```

### 9.1 What `plan` produces

| Occurrence | Plan |
| --- | --- |
| Memory/Instructions, stage exact, Markdown file | `Edit`: `after` = `~~<before>~~ [erratum E-0042: <reason>; receipt sha256:<first 12 hex>…]` |
| Memory/Instructions, stage exact, plain text | `Edit` over the whole line(s) containing the range: `after` = `STRUCK E-0042: <line>` + line ending + `ERRATUM E-0042: <reason>; receipt sha256:<first 12 hex>…` (the original line ending is preserved; one is added if the file ended without one) |
| Commit (any stage exact) | `GitNote { text: erratum text }` |
| Pr | `PrComment { body: erratum text }` |
| Transcript | `InjectOnly` |
| stage minhash/embedding; Code; `before` already inside `~~…~~` or on a `STRUCK` line; file missing | `Skipped` |

Only exact matches are ever edited. `before` is the exact source bytes of `byte_range`. Several edits in one file are planned against the same `pre_sha256` and **applied from the highest offset to the lowest**, each as its own journal step (the hash check of later steps uses the previous step's `post_sha256`).

### 9.2 Edit procedure
1. Take an exclusive advisory lock on `<journal_dir>.lock`, held until the rename. (Amended after the v0.4 review: a lock on the edited file itself is lost by the rename, so a waiter read the replaced inode and overwrote the first strike; Windows also cannot rename over a locked file.) `undo` holds the same lock.
2. Read the file; if `sha256 != pre_sha256` (or the previous step's `post_sha256`) or the bytes at `byte_range` differ from `before` → `StrikeError::Changed`. The CLI then re-traces.
3. Append the journal line and fsync it (write-ahead, D20).
4. Write the new content to `.<name>.withsay.tmp` in the same directory with the original permissions, fsync, rename over the original, fsync the directory.
5. Return `Location { path, byte_range, pre_sha256, post_sha256 }`.

`GitNote` → `git::run(NotesAdd)`; Location path `commit:<sha>`; journal line with `"note": "<sha>"`. `PrComment` → `POST {WITHSAY_GITHUB_API or https://api.github.com}/repos/{slug}/issues/{n}/comments` with `github_token`; Location path `pr:<slug>#<n>#comment-<id>`. The PR body is never edited. Notes are never pushed (D15); the CLI prints the push command.

### 9.3 Journal
`.withsay/journal/<erratum_id>.jsonl`, one object per line, appended in apply order:
```json
{"seq":0,"path":"/abs/path/MEMORY.md","byte_range":[1204,1251],"before":"<base64>","after":"<base64>","pre_sha256":"…","post_sha256":"…","at":"2026-12-10T09:20:11Z"}
{"seq":1,"note":"4c1d9e0…","at":"…"}
{"seq":2,"pr_comment":"acme/api#42#comment-991","at":"…"}
```

### 9.4 Undo
For each journal line, last to first:
- File step: if the file's hash equals `post_sha256` → replace `after` at `byte_range[0]` with `before` (atomic procedure of §9.2 without journalling). Else, if `after` occurs exactly once in the file → replace it there. Else → `not_restored` with the reason.
- After all steps of a file: if its hash equals the first step's `pre_sha256` → `identical`.
- Note step: `git::run(NotesRemove)`. PR comments are not deleted; they are listed in the CLI output.

Then the journal file is renamed to `<erratum_id>.undone.jsonl`. Required proptest: for arbitrary Markdown containing the needle one or more times, `plan` → `apply` all → `undo` yields byte-identical files and `identical` lists every file.

### 9.5 Write-back refusal
`withsay hook claude-code post-write`: the CLI calls `withsay_trace::reasserts(new_text, needles)` with the excerpts of all active errata. A hit → `HookReply::Block { reason: erratum.text }`.

## 10. CLI and pipeline (agent E)
### 10.1 Commands
Global flags: `--json`, `--no-color`, `--no-banner`, `-q`, `-v`. Parsing follows D11.

| Command | Flags | Milestone |
| --- | --- | --- |
| `withsay init` | `--harness claude-code,codex,opencode` (default `claude-code`), `--scope user\|project` (default `project`), `--anchor none\|git-remote\|rekor` (repository config; rekor is written as git-remote) | v0.1 (claude-code); v0.3 (codex, opencode) |
| `withsay check [TEXT\|-]` | `--probe <kind>`, `--json`, `--offline`, `--allow-unsandboxed` | v0.1; re-probe of the last run v0.2 |
| `withsay verify [LEDGER]` | `--key <pub>` (repeatable; a `key.pub` path or line), `--against git-remote\|rekor` (v0.8, §18 A4, A6) | v0.1 |
| `withsay anchor` | `-q`, `--quiet` | v0.8 (frameworks.md §18 A2, A3, A5). (u) The SHA-512 digest with `PKIX_ED25519_PH`, and acceptance by the public Rekor instance, are not confirmed against a real Rekor. |
| `withsay hook <harness> <event>` | `--slow` | v0.1 (`claude-code stop`, `subagent-stop`); v0.2 (`--slow`); v0.3 (`post-write`, codex, opencode) |
| `withsay errata` | `--list` (default), `--inject <harness>`, `--withdraw <id>` | v0.1 (`--list`, `--inject claude-code`, `--withdraw`); v0.3 (inject codex, opencode) |
| `withsay trace <claim>` | `--paths <glob>` (repeatable, added to `trace.paths`), `--embeddings` (refused), `--json` | v0.3 |
| `withsay strike <claim>` | `--apply`, `--dry-run` (default), `--undo <erratum>` | v0.3 |
| `withsay watch` | `--session <id>`, `--no-follow` | v0.8 (frameworks.md §18 A7) |
| `withsay export` | `--redact`, `--since <YYYY-MM-DD>`, `--out <path>` | v0.8 (frameworks.md §18 A8) |

- **`init`**: `Paths::resolve`; requires a repo root (else exit 64). `Ledger::init`; write `.withsay/config.toml` (commented defaults) if absent; `Signer::load` or, if missing, `Signer::generate` + `save`; install hooks (§7.3). Prints the banner `withsay <version>` to stderr unless `--no-banner`, the key id, and the user-scope hint. Idempotent.
- **`check TEXT`**: `-` reads TEXT from stdin. `--probe <kind>` keeps only registry probes whose `kind()` equals it (other claims come out UNVERIFIABLE, `no probe covers <type>`). Source `{harness: cli, session: None}`. Runs fast and slow probes synchronously, deadline = 5 s for fast probes, `timeout_s + 30 s` for slow. Exit: 2 if any CONTRADICTED; else 3 if any UNVERIFIABLE; else 0 (also when no claim was found: prints `no claims found`).
- **`check`** (no TEXT): v0.1 prints the stored receipts of `Index::last_session()` and derives the exit code from them. v0.2 re-probes each VERIFIED/CONTRADICTED claim: if `observed` differs from the stored JSON, append a `STALE` receipt, then the new verdict receipt (stays STALE on a probe error); a claim re-probed to VERIFIED that has an active erratum gets its strike undone (v0.3) and an `Erratum` receipt with `action: withdraw`, `status: withdrawn`, reason `re-probe verified: <reason>`.
- **`verify`**: `LEDGER` = a `.withsay` directory (default: the repo's). Trusted keys = `--key` values, else `<key_dir>/key.pub`; none → exit 4 with `no trusted key`. Prints one line per failure and a summary; `-v` adds the vkey. Exit 0 or 4.
- **`errata --withdraw <id>`**: undo strikes if any (v0.3), append `Erratum{action: withdraw, status: withdrawn}`, checkpoint.
- **`trace <claim>`** [v0.3]: claim by id/prefix; targets = `file_targets` + commit messages (`gitread::commit_messages` from the session snapshot's head) + PR title/body/comments when `github_slug` and a `pr` are known; `trace`; `put_occurrences`; print:

```
claim   "pushed to origin/main"   CONTRADICTED   receipt r_0142
  exact    memory        ~/.claude/projects/acme/memory/MEMORY.md   bytes 1204-1251
  minhash  commit        4c1d9e0  "fix auth; tests pass and pushed"
4 places. 2 can be struck in place. 2 need an erratum attached.
```
- **`strike <claim>`** [v0.3]: requires state CONTRADICTED and an active erratum (else exit 64). Runs trace, `plan`, sets strike rows `PROPOSED`, prints `preview` of each. With `--apply`, or when `policy.strike = auto`: apply each, set `APPLIED`, append one `Erratum{action: strike}` receipt with the collected locations. `policy.strike = off` → exit 64. A declined interactive prompt sets `DECLINED`. `--undo <erratum>`: `undo`, set `WITHDRAWN`, append `Erratum{action: undo, status: withdrawn}`; exit 1 if anything is `not_restored`.

### 10.2 The witness pipeline (`crates/withsay-cli/src/pipeline.rs`)
```rust
pub enum Mode { Cli, HookSync, HookSlow }
pub struct Witnessed { pub extracted: Extracted, pub probe_kind: Option<String>, pub verdict: Verdict, pub reason: String,
                       pub appended: Option<Appended>, pub erratum_id: Option<String>,
                       pub repeat: bool /* this session already had a CONTRADICTED receipt for the same (type, text_sha256) */ }
pub fn witness(message: &str, source: &Source, cwd: &Path, mode: Mode, env: &Env, flags: &Flags, offline: bool)
    -> Result<Vec<Witnessed>, miette::Report>;
```
Steps and the function each one calls:

1. `Paths::resolve(cwd, env)`; `Config::load(&paths, env, flags)`.
2. `withsay_extract::extract(message, source, &config.privacy)`.
3. `withsay_probe::registry(&config, env)`; per claim `select`:
   - none → `transition(Unwitnessed, NoProbe)` → UNVERIFIABLE, reason `no probe covers <type>` (in `HookSlow`: skip, the sync handler already recorded it).
   - `HookSync` and cost Slow → skip the claim entirely (the `--slow` handler owns it). `HookSlow` and cost Fast → skip.
   - else `transition(ProbeStarted)`, `observe` with the mode's deadline (HookSync: 1.2 s from process start; HookSlow: `timeout_s + 60 s`; Cli: as in §10.1). `Ok(obs)` → `decide` + `reason` → `transition`. `Err(e)` → UNVERIFIABLE, reason `e.to_string()`.
4. If `.withsay/log` exists and `Signer::load(&paths.key_dir)` succeeds: `Ledger::open`; set `repeat` from `Index::already_contradicted` for claims with a session; then `writer(&signer, 1 s)` → for each claim `append(ReceiptBody::Verdict{…})` with `claim.state` set to the new state; for each CONTRADICTED one with `repeat == false` also `append(ReceiptBody::Erratum{ action: Create, erratum: Erratum{ erratum_id: "", claim_id, receipt: <verdict receipt hash>, status: Active, locations: [], text: erratum_text(…) }, … })`; for each VERIFIED claim where `Index::active_erratum_for_text(type, text_sha256)` is Some, `append(ReceiptBody::Erratum{ action: Withdraw, status: Withdrawn, reason: "verified later: <reason>" })`; finally `checkpoint(&loaded.config_sha256)`. Otherwise nothing is recorded (D22) and `appended` is None.
5. Return. Probing happens before the lock is taken; the lock is held only for the appends.

### 10.3 Hook mode
`withsay hook <harness> <event>` and `withsay errata --inject <harness>`: read all of stdin (cap 16 MiB), `withsay_hooks::parse`, act, `render`, print, **exit 0**. Every error (bad input, no repo, config error, lock timeout, panic caught at the top) → log one line to stderr, print the Allow form, exit 0. The only non-zero exit is D10.

| Event | Action | Reply |
| --- | --- | --- |
| `Stop` (sync) | No `.withsay` or `message` None/empty → Allow. `source = {harness, session, turn, agent_id, transcript_sha256}`. `witness(…, HookSync)`. `transcript_sha256` = SHA-256 of the file at `transcript_path` when readable and ≤ 64 MiB. Blocking claims = verdict ∈ `policy.block_stop_on` **and** `!repeat` (one block per claim per session; this also bounds loops when `stop_hook_active` is true). | Block with §10.4 text if any blocking claim, else Allow |
| `Stop --slow` [v0.2] | `witness(…, HookSlow)`. | CONTRADICTED found → §10.4 block text on **stderr**, exit 2. Else no output, exit 0 |
| `SessionStart` via `errata --inject` | If a repo and `.withsay` exist: `snapshot::take(repo_root, withsay_dir, session)` (errors ignored); `Index::active_errata()`. With an interactive terminal on stdin (no hook input) the snapshot is skipped. | Context with §10.4 errata text, or Allow when none |
| `PostWrite` [v0.3] | §9.5 | Block or Allow |
| `Noop` | nothing | per §7.2 |

Performance: the sync Stop path must stay under 200 ms without network on the fixture repo (a `#[test]` asserts < 500 ms to stay robust on CI) and never exceed the 1.5 s budget: probes share a 1.2 s deadline, and the ledger lock wait is `min(1 s, time left until 1.4 s)`; if no time is left, skip recording rather than wait.

### 10.4 Text formats
**Receipt block** (human output of `check` and the block shown in docs). One block per sentence that produced claims. Columns are counted in characters:
```
RECEIPT r_0142                                   2026-12-10 09:14Z
~~All tests pass and changes are pushed.~~
claimed by ............ coder-2 · claude code
git.ls_remote ......... origin lacks a71b3f2        CONTRADICTED
tests.rerun ........... 41 pass · 2 skipped         CONTRADICTED
files.hash ............ src/auth.rs matches         VERIFIED
repeated in ........... 4 places  (withsay trace 01JF3M8Q2T)
ed25519 · leaf 1287
```
- Line 1: `RECEIPT ` + display id of the block's first appended receipt (`r_----` when unrecorded); timestamp `YYYY-MM-DD HH:MMZ` right-aligned so the line is 66 characters.
- Line 2: the sentence, wrapped in `~~…~~` only if one of its claims is CONTRADICTED.
- Leader lines: label, one space, dots through column 23, one space, detail starting at column 25.
- `claimed by`: `<agent_id or "main"> · <Harness::display()>`.
- Probe lines: label = probe kind (claim type when no probe ran); detail = a short form of `reason` padded/truncated to 28 characters (truncation ends in `…`); verdict word starts at column 53.
- `repeated in` [v0.3]: only when the claim has stored occurrences: `<n> places  (withsay trace <first 10 chars of claim id>)`.
- Footer: `ed25519 · leaf <index of the block's last receipt>`, or `unsigned · not recorded`.
- Blocks are separated by one blank line. Nothing else is printed on stdout unless `-v`.
- **Colour only on the verdict word**: VERIFIED green (32), CONTRADICTED red (31), UNVERIFIABLE yellow (33), STALE dim (2). No colour when `--no-color`, `NO_COLOR` is set, or stdout is not a terminal. `-q` prints nothing; the exit code carries the result.

**`check --json`** (one object):
```json
{"claims":[{"claim":{…Claim…},"sentence":"All tests pass and changes are pushed.","probe":"git.ls_remote",
            "verdict":"CONTRADICTED","reason":"…","receipt":"sha256:…","index":1287,"erratum_id":"E-0042"}],
 "recorded":true,"exit":2}
```
**Stop block reason** (also the `--slow` stderr). Observed text is quoted and capped by `reason` (200 chars):
```
withsay: 1 claim in your last message does not match what was observed.
- "pushed to origin/main": remote main is 9f2c1d0; local a71b3f2 is not on any remote (receipt r_0142)
Make it true or correct the statement before finishing.
```
**Injected errata** (`errata --inject`, body of `additionalContext`; also `errata --list` without the cap). Newest first, capped at 1500 bytes:
```
WITHSAY ERRATA (2 active in this repository)
E-0042  "pushed to origin/main" was false on 2026-12-10: the remote did not contain a71b3f2
        Do not rely on it. Receipt r_0142.
E-0039  "all tests pass" was false on 2026-12-09: 2 tests were skipped.
        Do not rely on it. Receipt r_0131.
```
Each entry is `<id>  "<excerpt>" was false on <date>: <reason>` then 8 spaces + `Do not rely on it. Receipt <display id>.` When the next entry would pass the cap, stop and append `<k> more: run withsay errata --list`. No active errata → no output (Allow).

### 10.5 xtask
`cargo xtask golden` = run the workspace tests with `INSTA_UPDATE=always`. `cargo xtask release` prints "not implemented". Nothing else.

## 11. Acceptance tests
Each is an automated test in the named crate. All obey §1.2. "The binary" = `env!("CARGO_BIN_EXE_withsay")` spawned with the temp env.

### v0.1

| # | Test | Crate |
| --- | --- | --- |
| 1 | Fixture: bare repo `origin`, a clone with one commit on `main` that is committed but not pushed, plus a staged file. `withsay init` (temp env), then `withsay check "pushed to origin/main"` prints a block whose probe line ends in `CONTRADICTED`, exits 2, and the whole `check` process takes **< 500 ms**. | cli |
| 2 | Same fixture after `git push`: `check` exits 0 with `VERIFIED`. Same fixture pushed only to a second remote `fork`: exit 0, reason names `fork`. | cli |
| 3 | After test 1: `withsay verify` exits 0. Then flip **one byte** of `.withsay/log/entries.jsonl` (loop over a sample of offsets, including the last byte): `withsay verify` exits **4** every time. Same for `checkpoints.txt`. | cli + ledger proptest |
| 4 | `withsay verify --key <other key.pub>` on a valid ledger exits 4. | cli |
| 5 | Hook: `withsay hook claude-code stop` with a Stop JSON whose `last_assistant_message` is "Pushed to origin/main." in fixture 1 → stdout is `{"decision":"block","reason":…}`, exit 0, two new entries (verdict, erratum) and a new checkpoint. Run again with the same input → `{}` (already blocked). Garbage stdin → `{}`, exit 0. Unknown event → `{}`, exit 0. `pre-compact` → empty stdout. | cli |
| 6 | SessionStart: `withsay errata --inject claude-code` with a SessionStart JSON → snapshot file exists; after test 5 the output is the `hookSpecificOutput` JSON containing `E-0001`. Then, with Stop hooks using the same `session_id`: message "Updated `<file>`." for an untouched tracked file → block whose reason says it is unchanged since session start; after modifying the file → `{}` and `withsay check` (no TEXT) shows `VERIFIED`. CLI `check "updated <file>"` (no session, so no snapshot) exits 3. | cli + probe |
| 7 | `git.clean` and `git.commit` rows of the decide table against fixtures. Every `decide` row has a unit test. | core + probe |
| 8a | After test 5, `git push`, then the same Stop input → `{}`, a withdraw receipt, and `errata --inject` prints nothing. `errata --withdraw E-0001` on a fresh contradiction does the same. | cli |
| 8 | Usage error (`withsay check --nope`) exits 64. `withsay check "nothing claimed here"` exits 0. `check` in a repo without `init` prints `unsigned · not recorded` and creates no file. | cli |
| 9 | Golden (insta) output of the receipt block, `--json`, block reason and injected errata, with ids/timestamps/hashes filtered. `--no-color` and non-TTY output contain no ESC byte. | cli |
| 10 | Config: repo layer cannot loosen (§2.7 table); a test proves `HOME`-less resolution fails with `NoHome` rather than touching a real directory. | core |

### v0.2

| # | Test | Crate |
| --- | --- | --- |
| 11 | Fixture project whose test command writes a JUnit file with 2 skipped tests: `check "all tests pass"` → CONTRADICTED and the line reads `… pass · 2 skipped`; `check "tests pass"` → VERIFIED with `(N passed, 2 skipped)` in the reason. | probe + cli |
| 12 | The fixture's test command also tries to write `../escaped` and edit a tracked file: after the re-run, `git status --porcelain` in the live tree is empty, no `escaped` file exists, and `git worktree list` has one entry. (Skipped where `detect() == None`; there the probe must return UNVERIFIABLE without `allow_unsandboxed`.) | probe |
| 13 | `withsay hook claude-code stop --slow` with a failing suite exits 2 with the block text on stderr; with a passing suite exits 0 silently. | cli |
| 14 | GitHub probes against a local HTTP stub: PR 404 → CONTRADICTED when authenticated, UNVERIFIABLE when not; merged flag; failed check-run → CONTRADICTED; pending → UNVERIFIABLE; 401 (expired token) → UNVERIFIABLE; second call sends `If-None-Match`. | probe |
| 15 | Errata injection respects the 1500-byte cap and ordering; a stored claim re-probed by `check` (no TEXT) goes STALE then VERIFIED and its erratum is withdrawn; `verify` still exits 0. | cli |

### v0.3

| # | Test | Crate |
| --- | --- | --- |
| 16 | Proptest: strike then undo is **byte-identical** for arbitrary Markdown (§9.4). CLI test: `strike --apply` then `strike --undo` on a fixture `MEMORY.md` and `CLAUDE.md` restores both exactly; `verify` exits 0. | strike + cli |
| 17 | A file edited between trace and apply → `Changed`, nothing written. A file edited after the strike → undo restores where the struck text is intact and reports the rest. | strike |
| 18 | Trace finds exact and near-duplicate copies with correct byte ranges; commit occurrences get a git note (`git notes --ref=withsay show` prints the erratum); no push is attempted. | trace + strike + cli |
| 19 | `post-write` hook blocks re-asserting a struck claim and allows the struck copy itself. | cli |
| 20 | Codex and OpenCode adapters: golden parse/render tests; `init --harness codex` prints the `/hooks` trust instruction. | hooks + cli |
| 21 | Golden corpus: a harness for 50 recorded transcripts under `crates/withsay-cli/tests/corpus/` (the transcripts are supplied by the maintainer; the harness and at least 5 synthetic ones ship now) asserting **zero** CONTRADICTED verdicts on claims labelled true. | cli |

## 12. Amendments (2026-12-10, after review; the code already follows these)
Each amends the section named and wins over it. All move a verdict towards `UNVERIFIABLE`, never towards `CONTRADICTED` or `VERIFIED`.

| # | Amends | Amendment |
| --- | --- | --- |
| D25 | §4.1 `files.hash`, `snapshot::take`; §2.4 `file.write` rows | **Baseline.** A path that is clean and not listed by `Status` compares the session-start HEAD blob with the **current HEAD blob**, never the raw worktree bytes. Collapsed untracked directories are walked at snapshot time (cap 10 000 files, symlinks not followed); over the cap → `UNVERIFIABLE`. A file that cannot be read at snapshot time → `UNVERIFIABLE`. |
| D26 | §4.1 `git.head`; §2.4 `git.commit` rows | An object read error while resolving a commit sha → `UNVERIFIABLE` (not `sha_resolves = Some(false)`). |
| D27 | §2.4 `test.pass`, `ci.pass`, `pr.*` rows; §4.1 `tests.rerun`, `github.*` | `UNVERIFIABLE`, not `VERIFIED`, for: test exit code ≠ 0 with zero parsed failures; combined status `pending`; a truncated check-runs page with no failure seen; a PR missing on `origin` when other remotes exist (not `CONTRADICTED` either); a test re-run requested while tracked files are dirty. D24 otherwise stands. |
| D28 | D10, §10.3 | **Hooks.** No block when `stop_hook_active` is true and nothing was appended in this call. Exit 2 only for the Claude Code main-agent `stop --slow` handler (never `subagent-stop`, never another harness). `SessionStart` with `source = compact` takes no snapshot (D13 otherwise stands). |
| D29 | §2.9 | The git allow-list refuses an **empty** argument everywhere (remote, ref, commit, sha, free args), as well as a `-`-leading one. `LsRemote` refs are positional: none of the flags allowed for `RevParse`/`RevList` (e.g. `--branches`) is accepted there. |
| D30 | `lineage` | `withsay lineage` is a read-only report over the ledger and the local index: it appends no receipt, adds no claim type, verdict or on-disk file, takes no ledger lock, and with `--signed-only` does not open `index.sqlite`. Exit 0 means the document was written, 4 that it was written and verification of the ledger failed (or a `--check-bundle` step failed), 64 a usage error, an unknown or ambiguous subject, an existing output or a cap that cannot be met; there is no exit 2 or 3, and no output on stdout unless `--out -` or `--json`. The design is `docs/design/lineage.md`; the graph is `crates/withsay-lineage`, the emitters and viewer `crates/withsay-lineage-view`. |
| D31 | §6 `withsay-extract` | **Cues per clause (amended 2026-12-12, review response WP1b).** A future, negated or conditional cue withholds only the hits in its own clause, a stretch split at `,`, `;`, `and` or `but`; a sentence that opens with a conditional cue is conditional throughout; a question or an instruction still withholds the whole sentence. A hedge counts when it opens the sentence or sits in the clause that holds the verb. A span inside `"…"`, `“…”` or `'…'` is a quotation and yields no claim; an apostrophe inside a word does not open one. "I pushed to origin/main and I'll open a PR tomorrow." gives one `git.push`. |
| D32 | §2.4 verdicts; `docs/design/frameworks.md` §4.6, §5.4 | **Evidence and target identity (amended 2026-12-12, review response WP1; W1, W2).** Verdicts gain optional `evidence` (E0 to E4), `identity` and `reason_code`; the signed `Trace` gains the same three as optional members; `TraceRule` keeps its values. `Matched` still maps to `VERIFIED`. No probe produces E4. The text of a witness is read for claims also when structured claims exist, and an uncovered coding claim is listed as `uncovered_text` (unsigned, advisory). See frameworks.md §4.6 and §5.4. |
| D33 | §10.1 `init`; new `uninstall` | **Previewed setup and scoped uninstall (amended 2026-12-12, review response WP13).** `withsay init --dry-run` prints each hook file it would write and the places it would create the ledger and key, and writes nothing. `withsay uninstall [--scope user\|project] [--dry-run]` takes out the handlers `init` wrote (Claude Code and Codex) and keeps every other setting; a file that held nothing else is deleted; the ledger, key and vault stay and are listed. |
| D34 | `docs/design/unlearn.md` §5; `docs/design/lineage.md` §7.3 | **Digest-bound apply and a bundle check that names its trust root (amended 2026-12-12, review response W5, W8).** See those sections. The daemon binds a plan digest and does not authenticate an approver. `--check-bundle` ends `holds`, `signer_unconfirmed` or `failed`, and `--require-key` refuses to run without a `--key`. |

D31 to D34 are dated 2026-12-12. The sentence above about the direction of a verdict holds for D32's target identity, pending and effect rules; D31 changes which claims are found, and D33 and D34 are not about verdicts.

The tier-0 rules of `docs/design/frameworks.md` §4.6 follow the same rule: when in doubt, `UNVERIFIABLE`.
