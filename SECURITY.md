# Security policy

## Supported versions

withsay is an early release (0.x). Fixes land on `main` and ship in the next release; they are not backported.

| Version | Supported |
| --- | --- |
| `main` | yes |
| latest release | until the next release |
| older releases | no |

## Reporting a vulnerability

Please report security problems privately, not in a public issue, pull request or discussion.

Use GitHub's private vulnerability reporting: open <https://github.com/withsay-ai/withsay/security/advisories/new> (or the repository's **Security** tab, then **Report a vulnerability**). Include what you found, the commit you tested, steps to reproduce, and what an attacker gains.

If private reporting is not available, open a public issue that only asks the maintainer for a private channel, with no details of the problem.

You can expect an acknowledgement, an assessment, and a fix or a mitigation published as a GitHub security advisory, with credit to you unless you ask otherwise. Please give the project a reasonable time to fix the problem before you disclose it.

## Scope

withsay's threat model is in the reference section [What it does not defend against](REFERENCE.md#what-it-does-not-defend-against). It is built for agents that are mistaken or over-confident; an agent with unrestricted shell access as the same user can defeat any local tool, and withsay aims to make such tampering leave evidence rather than prevent it.

Reports we especially want:

- a forged or altered receipt, ledger entry or checkpoint that `withsay verify` accepts
- a probe that writes to the repository, the remote or the working tree, or reaches the network when it should not
- a way for checked content (a claim, a tool result, a trace, an MCP message) to run code, read files it should not, or change a verdict it should not
- the signing key leaking into the repository, a receipt, a log or an exported OpenTelemetry span
- injection through the pgvector connector's identifiers or values, or other memory connectors writing outside what they were given
