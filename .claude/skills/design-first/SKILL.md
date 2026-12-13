---
name: design-first
description: Draft the docs/design change for a new or changed public interface, receipt format, verdict rule, safety rule, adapter or connector, before any implementation.
---

# Design before code

1. Read the relevant files in `docs/design/` (contract.md, frameworks.md, framework-apis/) and find
   the section numbers the change touches.
2. Draft the change as a pull request against withsay-docs `design/`, citing the sections it adds or
   replaces. Commit subject like `design: v0.x <topic> (§N) ...`.
3. For a third-party framework, add or update its note in `design/framework-apis/` with the version read.
4. Stop and ask the user to agree the design before writing the implementation. Code comments and
   tests then cite the same section numbers.
