"""The paired cases against the hosted Mem0 platform (`mem0.MemoryClient`). It spends the owner's account quota and
sends the planted text to that account, so it needs two variables this repository never sets:
`WITHSAY_LIVE_MEM0_PLATFORM=1` and `MEM0_API_KEY`. Skipped with a stated reason otherwise, and when `mem0` is not
importable. The platform may apply a write after it replies, so the glue waits up to 30 s for what it planted. With
`WITHSAY_LIVE_DOUBLE=1` it runs on the strict fake of `MemoryClient` and the run is a double, not a Mem0 run."""

from __future__ import annotations

import os
from collections.abc import Iterator

import pytest

from tests.live import support
from tests.live.mem0_glue import harness
from tests.live.paired import Paired, PairedNativeSearch, PairedWriteGuard
from tests.live.support import provider_home  # noqa: F401  (fixture)
from tests.test_strike import Harness

support.gate("mem0-platform", env=("WITHSAY_LIVE_MEM0_PLATFORM", "MEM0_API_KEY"), package="mem0", double_ok=True)


@pytest.fixture
def h(provider_home: str) -> Iterator[Harness]:  # noqa: F811
    if support.is_double():
        from tests.mem0.conftest import FakePlatform

        yield from harness(FakePlatform(), platform=True)
        return
    yield from harness(support.load("mem0").MemoryClient(api_key=os.environ["MEM0_API_KEY"]), platform=True)


class TestMem0Platform(Paired, PairedWriteGuard, PairedNativeSearch):
    pass
