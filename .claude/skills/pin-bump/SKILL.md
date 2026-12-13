---
name: pin-bump
description: Update core's submodule pin for docs, examples or tools to a merged companion commit, on a core branch. Use after a companion pull request merges.
---

# Pin a merged companion commit

1. Work on a core branch, never on `main` (a push to core main can redeploy withsay.ai).
2. Find the merged commit on the companion's public `main`:
   `git -C <submodule> fetch origin main && git -C <submodule> log --oneline -5 origin/main`.
3. `git -C <submodule> switch --detach <FULL_COMMIT_ID>`
4. Show the user `git diff --submodule=log` and confirm it is only the expected change.
5. `git add <submodule>` and commit `Use reviewed <repo> revision`, together with any core change
   that depends on it. Run `/check`, then open the core PR.
6. To undo: revert the core commit and run `git submodule update --init --recursive`.
