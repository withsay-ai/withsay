---
name: new-example
description: Scaffold a new Withsay example in examples/ that follows the house rules (offline, scripted model, temp HOME) and wire it into CI.
---

# Add an example

Read examples/README.md and copy the closest existing example of the same framework and language.

Rules every example keeps:
- One command runs it: `sh run.sh`, `npm ci && npm start`, or `uv run --locked main.py`.
- Offline: scripted model, no API key, no network beyond package installs.
- Starts its own daemon with a temporary `HOME`; writes nothing outside a temp dir, `.venv/` or `node_modules/`.
- Uses the local client from `../../clients/`, and `WITHSAY_BIN` for the binary.
- Checks its own scenarios and exits non-zero when one fails.

Then:
1. Add a row to the table in examples/README.md.
2. Add the directory to the `examples` matrix in core `.github/workflows/ci.yml`.
3. Note that withsay-docs needs a recording for it (`examples/record.py`, `docs/site` recordings check).
4. Run it once from the workspace root and report the output. Follow `/companion-change` to land it.
