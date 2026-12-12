"""The paired cases against Mem0 OSS (`mem0.Memory`). Skipped with a stated reason unless `WITHSAY_LIVE_MEM0_OSS=1` and
`OPENAI_API_KEY` are set and `mem0` is importable. Mem0's default embedder and vector store are used unless
`WITHSAY_LIVE_MEM0_OSS_CONFIG` names a JSON file for `Memory.from_config`. `MEM0_DIR` points at a temporary
directory and telemetry is off while it runs. With `WITHSAY_LIVE_DOUBLE=1` it runs on the strict fake of `Memory`
and the run is a double, not a Mem0 run."""

from __future__ import annotations

import json
import os
from collections.abc import Iterator
from pathlib import Path

import pytest

from tests.live import support
from tests.live.mem0_glue import harness
from tests.live.paired import Paired, PairedNativeSearch, PairedWriteGuard
from tests.live.support import provider_home  # noqa: F401  (fixture)
from tests.test_strike import Harness

support.gate("mem0-oss", env=("WITHSAY_LIVE_MEM0_OSS", "OPENAI_API_KEY"), package="mem0", double_ok=True)


@pytest.fixture
def h(provider_home: str) -> Iterator[Harness]:  # noqa: F811
    if support.is_double():
        from tests.mem0.conftest import FakeMemory

        yield from harness(FakeMemory(), platform=False)
        return
    mem0 = support.load("mem0")
    config = os.environ.get("WITHSAY_LIVE_MEM0_OSS_CONFIG")
    memory = mem0.Memory.from_config(json.loads(Path(config).read_text("utf-8"))) if config else mem0.Memory()
    yield from harness(memory, platform=False)


class TestMem0Oss(Paired, PairedWriteGuard, PairedNativeSearch):
    pass
