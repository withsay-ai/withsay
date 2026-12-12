// The TypeScript client has a Mem0 connector only. The LangGraph store, Graphiti and pgvector have Python connectors, so
// these three live modules exist in Python (clients/python/tests/live/) and are skipped here with that reason. Nothing
// runs in this file.
import { skipped } from './harness.js';

for (const provider of ['langgraph-store', 'graphiti', 'pgvector']) {
  skipped(provider, `${provider}: this client has no connector for it; the Python client does (clients/python/tests/live/)`);
}
