---
name: companion-change
description: Make a change in a companion repository (withsay-docs in docs/, withsay-examples in examples/, withsay-bench in tools/) from the core workspace, following REPOSITORIES.md.
---

# Change a companion repository

1. Pick the owner from the table in REPOSITORIES.md. Never commit companion files from core.
2. `git -C <submodule> fetch origin main && git -C <submodule> switch -c <branch> origin/main`
   (submodules start detached).
3. Edit and commit inside the submodule. Test from the workspace root with `/check`.
4. A new example also needs a core CI `examples` matrix entry and a recording in withsay-docs.
5. Push the submodule branch and open its PR against that companion repo. Link any core PR.
6. After it merges, use `/pin-bump`. Until then, core still uses the old pin on a clean clone.
