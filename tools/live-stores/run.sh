#!/usr/bin/env bash
# Starts the local stores, waits until they answer, runs the Python live modules that use them, and stops them.
# Usage: tools/live-stores/run.sh [pytest arguments]
# It sets only the variables for the two containers in compose.yml. It never sets WITHSAY_LIVE_MEM0_PLATFORM,
# MEM0_API_KEY, OPENAI_API_KEY or any other variable that would reach a hosted service.
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
root="$(cd "$here/../.." && pwd)"
compose=(docker compose -f "$here/compose.yml" -p withsay-live)

stop() { "${compose[@]}" down --volumes --timeout 5 >/dev/null 2>&1 || true; }
trap stop EXIT

"${compose[@]}" up --detach --wait --wait-timeout 180

export WITHSAY_LIVE_PGVECTOR_DSN="postgresql://withsay:withsay-live-local@127.0.0.1:55432/withsay_live"
export WITHSAY_LIVE_GRAPHITI_URI="bolt://127.0.0.1:57687"
export WITHSAY_LIVE_GRAPHITI_USER="neo4j"
export WITHSAY_LIVE_GRAPHITI_PASSWORD="withsay-live-local"

cd "$root/clients/python"
python -m pytest -q -rs -p no:cacheprovider tests/live/test_pgvector.py tests/live/test_graphiti.py "$@"
