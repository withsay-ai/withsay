# Configuration

## Layers

Settings are applied in this order, later layers winning:

1. Built-in defaults
2. System: `$WITHSAY_SYSTEM_CONFIG`, else `/etc/withsay/config.toml`
3. User: `<user config dir>/config.toml` (see [Install](install.md#where-files-go))
4. Repository: `<repo>/.withsay/config.toml`, **tighten-only**
5. Environment: `WITHSAY_*` variables
6. Flags

System, user and environment may set any key. A missing file is an empty layer. A system or user file that does not parse is an error. A repository file that does not parse is ignored with a warning, which only loses its tightenings. Unknown keys are ignored with a warning.

A SHA-256 of the effective configuration (all layers except flags) is signed into every checkpoint, so a later change of policy is visible in the ledger.

## Every key

```toml
[policy]
strike = "propose"                 # propose | auto | off                       [v0.3]
block_stop_on = ["CONTRADICTED"]   # verdicts that keep the agent working
withheld = "block"                 # block | report | off: what the guard does with an answer that repeats withheld content

[probes.test]                      # [v0.2]
command = "cargo nextest run --profile ci"   # default: unset; test.pass is then UNVERIFIABLE
timeout_s = 300
network = false
allow_unsandboxed = false
format = "junit"                   # junit | jest | go | libtest
report = "path/to/junit.xml"       # junit only; relative to the test worktree

[probes.github]                    # [v0.2]
token_cmd = "gh auth token"        # default: unset

[probes.deploy]
health_url = "https://example.com/healthz"   # parsed, unused in v0.1–v0.3

[trace]                            # [v0.3]
paths = ["CLAUDE.md", "AGENTS.md", "docs/progress/**"]
embeddings = false                 # parsed, not implemented

[ledger]
anchor = "none"                    # none | git-remote | rekor (rekor: user config only)

[privacy]
store_excerpts = true
excerpt_max = 160
redact = ["secrets", "emails"]

[unlearn]
vault_key_env = "WITHSAY_VAULT_KEY"   # user config only; default: unset (vault records are not encrypted)
```

| Key | Default | Meaning |
| --- | --- | --- |
| `policy.strike` | `propose` | `propose` shows strikes and waits; `auto` applies them; `off` refuses to strike |
| `policy.block_stop_on` | `["CONTRADICTED"]` | Verdicts that make the stop hook keep the agent working |
| `policy.withheld` | `block` | What the output guard does when an answer repeats content a withholding names: `block` sends it back, `report` records it only, `off` does nothing |
| `probes.test.command` | unset | Shell command for the test re-run; without it `test.pass` has no probe |
| `probes.test.timeout_s` | `300` | Test re-run timeout in seconds |
| `probes.test.network` | `false` | Allow network inside the sandbox |
| `probes.test.allow_unsandboxed` | `false` | Run the test command without a sandbox where none exists |
| `probes.test.format` | `junit` | How to read results: `junit` (the `report` file), `jest` (stdout JSON), `go` (`go test -json`), `libtest` (libtest JSON) |
| `probes.test.report` | unset | JUnit report path, relative to the worktree; required for `junit` |
| `probes.github.token_cmd` | unset | Command that prints a GitHub token. Lookup order: `$GITHUB_TOKEN`, then this command, then `gh auth token`; none means unauthenticated requests |
| `probes.deploy.health_url` | unset | Reserved for a `deploy.live` probe; unused in v0.1–v0.3 |
| `trace.paths` | `["CLAUDE.md", "AGENTS.md"]` | Extra files for trace; `*` matches within a path segment, `**` across segments |
| `trace.embeddings` | `false` | Paraphrase matching; not implemented |
| `ledger.anchor` | `none` | Checkpoint anchoring: `none`, `git-remote` or `rekor` (see [The ledger](ledger.md)) |
| `ledger.anchor_remote` | `origin` | The git remote `withsay anchor` pushes to and `verify --against git-remote` reads |
| `ledger.rekor_url` | unset | Rekor v2 base URL, for example `https://log2025-1.rekor.sigstore.dev`; there is no default. (u) The SHA-512 digest with `PKIX_ED25519_PH`, and acceptance by the public Rekor instance, are not confirmed against a real Rekor. |
| `ledger.rekor_key` | unset | Rekor's log public key (base64 of the raw key or of SPKI DER, or a path to a file holding it, PEM allowed), to check Rekor's checkpoint signature |
| `privacy.store_excerpts` | `true` | Store a short excerpt of each claim; `false` stores only its hash |
| `privacy.excerpt_max` | `160` | Maximum excerpt length in characters |
| `privacy.redact` | `["secrets", "emails"]` | Patterns that replace an excerpt with its hash |
| `unlearn.vault_key_env` | unset | The name of an environment variable holding 64 hex characters. When set, vault records are sealed with XChaCha20-Poly1305. Read from the user config only |

## The repository layer can tighten, never loosen

An agent can edit files in the repository, so `.withsay/config.toml` cannot switch Withsay.ai off or weaken it. "Base" below is the value after the system and user layers. Every ignored repository value produces a warning.

| Key | Effect of a repository value |
| --- | --- |
| `policy.strike` | Applied only to change `auto` into `propose`; otherwise ignored |
| `policy.block_stop_on` | Added to the base list; nothing is removed |
| `policy.withheld` | Applied only towards `block` (`off` < `report` < `block`); otherwise ignored |
| `probes.test.command` | Applied only if the base has no command |
| `probes.test.format`, `probes.test.report` | Applied only if the base did not set `command` |
| `probes.test.timeout_s` | The larger of base and repository, capped at 3600 |
| `probes.test.network` | `base && repo`: can only switch the network off |
| `probes.test.allow_unsandboxed` | Ignored |
| `probes.github.token_cmd` | Ignored (it is executed) |
| `probes.deploy.health_url` | Applied only if the base has none |
| `trace.paths` | Added to the base list |
| `trace.embeddings` | Ignored |
| `ledger.anchor` | The stronger of base and repository, in the order `none < git-remote`; a repository `rekor` counts as `git-remote` |
| `ledger.anchor_remote`, `ledger.rekor_url`, `ledger.rekor_key` | Ignored: where ledger data is sent is the user's choice |
| `privacy.store_excerpts` | `base && repo`: can only switch excerpts off |
| `privacy.excerpt_max` | The smaller of base and repository |
| `privacy.redact` | Added to the base list |
| `unlearn.vault_key_env` | Ignored with a warning: it is read from the user config only |

Residual risk: when no test command is set at user or system level, a repository can set one, including one that always succeeds. The command is recorded in every test receipt's probe inputs, and the config hash is in every checkpoint. Set `probes.test.command` at user level to close this.

## Environment variables

Each key can be set as `WITHSAY_<SECTION>_<KEY>`, upper-cased with `.` replaced by `_`. Booleans are `true` or `false`; lists are comma-separated. An invalid value is an error.

`WITHSAY_POLICY_STRIKE`, `WITHSAY_POLICY_BLOCK_STOP_ON`, `WITHSAY_PROBES_TEST_COMMAND`, `WITHSAY_PROBES_TEST_TIMEOUT_S`, `WITHSAY_PROBES_TEST_NETWORK`, `WITHSAY_PROBES_TEST_ALLOW_UNSANDBOXED`, `WITHSAY_PROBES_TEST_FORMAT`, `WITHSAY_PROBES_TEST_REPORT`, `WITHSAY_PROBES_GITHUB_TOKEN_CMD`, `WITHSAY_PROBES_DEPLOY_HEALTH_URL`, `WITHSAY_TRACE_PATHS`, `WITHSAY_TRACE_EMBEDDINGS`, `WITHSAY_LEDGER_ANCHOR`, `WITHSAY_LEDGER_ANCHOR_REMOTE`, `WITHSAY_LEDGER_REKOR_URL`, `WITHSAY_LEDGER_REKOR_KEY`, `WITHSAY_PRIVACY_STORE_EXCERPTS`, `WITHSAY_PRIVACY_EXCERPT_MAX`, `WITHSAY_PRIVACY_REDACT`.

Path variables (not config keys): `WITHSAY_HOME`, `WITHSAY_KEY_DIR`, `WITHSAY_SYSTEM_CONFIG`, `XDG_CONFIG_HOME`, `CLAUDE_CONFIG_DIR`, `CODEX_HOME`. `WITHSAY_GITHUB_API` overrides the GitHub API base URL.

## Flags

`--allow-unsandboxed` on `withsay check` overrides `probes.test.allow_unsandboxed` for that run. Flags are applied last and are not part of the config hash.
