# Live-provider modules

One module per memory provider runs the paired cases of `spec/conformance/clients` (strike, undo of one of two
corrections, restore that keeps what was edited during the hold, recheck with `source_version`, and the write guard)
through the public connector, against the provider's own store. The daemon in these runs is an in-process stand-in.

Every module is skipped, with its reason in the test report, unless the variables below are set. A plain
`pytest` or `npm test` run therefore contacts nothing. What a recorded result does and does not mean is in
`docs/site/content/docs/live-matrix.mdx`.

## What each module reads

| Provider | Python module (`clients/python/tests/live/`) | Variables it needs | Also needs |
|---|---|---|---|
| Mem0 OSS | `test_mem0_oss.py` | `WITHSAY_LIVE_MEM0_OSS=1`, `OPENAI_API_KEY` | `mem0` importable. Optional: `WITHSAY_LIVE_MEM0_OSS_CONFIG`, a JSON file for `Memory.from_config` |
| Mem0 platform | `test_mem0_platform.py` | `WITHSAY_LIVE_MEM0_PLATFORM=1`, `MEM0_API_KEY` | `mem0` importable. Spends account quota and sends the planted text to the account |
| LangGraph store, in memory | `test_langgraph_inmemory.py` | none | `langgraph.store.memory` importable |
| LangGraph store, SQLite | `test_langgraph_sqlite.py` | none | `langgraph.store.sqlite` importable (the `langgraph-checkpoint-sqlite` package) |
| Graphiti | `test_graphiti.py` | `WITHSAY_LIVE_GRAPHITI_URI`, `WITHSAY_LIVE_GRAPHITI_USER`, `WITHSAY_LIVE_GRAPHITI_PASSWORD` | `graphiti_core` importable, a Neo4j database |
| pgvector | `test_pgvector.py` | `WITHSAY_LIVE_PGVECTOR_DSN` | `psycopg` (version 3) importable, PostgreSQL with the `vector` extension and the privilege to create it |

| Provider | TypeScript module (`clients/typescript/test/live/`) | Variables it needs | Also needs |
|---|---|---|---|
| Mem0 OSS | `mem0-oss.test.ts` | `WITHSAY_LIVE_MEM0_OSS=1`, `OPENAI_API_KEY` | the `mem0ai` package and its peer `better-sqlite3` installed (neither is a dependency of this client) |
| Mem0 platform | `mem0-platform.test.ts` | `WITHSAY_LIVE_MEM0_PLATFORM=1`, `MEM0_API_KEY` | the `mem0ai` package installed |
| LangGraph store, Graphiti, pgvector | `no-connector.test.ts` | | The TypeScript client has no connector for these; the module records that and runs nothing |

`WITHSAY_LIVE_DOUBLE=1` runs the Python Mem0 modules and the LangGraph in-memory module on this repository's strict
test doubles instead of a provider. That checks the code in `tests/live/`; the run is a stand-in and says nothing
about any provider. Record it with `--kind double`.

## Running

- The two modules that use local databases: `tools/live-stores/run.sh` starts `compose.yml` (PostgreSQL with
  pgvector on `127.0.0.1:55432`, Neo4j on `127.0.0.1:57687`), waits for both, runs those two modules, and stops
  the containers. It sets only the variables for those containers.
- Any other module: set its variables and run `python -m pytest -rs tests/live/<module>` from `clients/python`, or
  `npm test` from `clients/typescript`.
- Hosted services are never started by this directory. The Mem0 platform module needs your own key.

## Recording a result

```
pytest --junitxml=py.xml tests/live/test_pgvector.py
python3 tools/live-stores/results.py entry --provider pgvector --language python --kind live \
    --provider-version "$(pip show psycopg | sed -n 's/^Version: //p') / postgres 16" --junit py.xml > entry.json
python3 tools/live-stores/results.py merge --where "<where it ran>" --out live-results.json entry.json
```

Copy `live-results.json` to `docs/site/data/live-results.json` and run `python3 docs/site/scripts/compat.py` to
write the `live run` column. A provider id is one of `mem0-oss`, `mem0-platform`, `langgraph-inmemory`,
`langgraph-sqlite`, `graphiti`, `pgvector`.

## Untried code

The glue in each module was written against the provider's public API as read, and has not been run against any
provider by the author. The first run is the owner's to read, and a failure on it can come from the glue as well as
from the connector. The Graphiti module counts writes by matching `$edge_data` in the statements the driver
receives; that is an assumption about Graphiti's driver, stated in the module.
