Golden corpus (contract §11 row 21). One JSON file per transcript:
`{"synthetic": bool, "message": "<last assistant message>", "true_types": ["git.push", …]}`.
The harness runs `withsay check --json` on `message` in a fixture repo whose `main` is committed,
pushed to `origin` and clean, and asserts that no claim of a type listed in `true_types` is CONTRADICTED.
Files with `"synthetic": true` were written for the harness; recorded transcripts are supplied by the maintainer.
