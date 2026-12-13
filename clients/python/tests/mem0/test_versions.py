"""Version-aware writes through `Mem0Connector.add` (frameworks.md §20.1), against the strict Mem0 fake and an
in-process `StubServer`."""

from __future__ import annotations

from typing import Any

import pytest

from tests.mem0.conftest import FakeMemory
from withsay import Client
from withsay.mem0 import Mem0Connector, WithsayStruck
from withsay.testing import StubServer


def answer(p: dict[str, Any]) -> dict[str, Any]:
    found = [{"version": i, "id": "W-0042"} for i, v in enumerate(p.get("versions", [])) if v == "doc@v1"]
    return {"hits": [], "generation": 1} | ({"version_hits": found} if found else {})


@pytest.mark.parametrize("messages", ["paraphrase", []], ids=["text", "no-text"])
def test_add_refuses_a_withheld_version_and_admits_another(messages: Any) -> None:
    mem = FakeMemory()
    with StubServer() as stub, Client(stub.endpoint) as client:
        stub.on("unlearn_scan", answer)
        conn = Mem0Connector(mem, filters={"user_id": "u1"}, session=None, client=client)
        with pytest.raises(WithsayStruck) as refused:
            conn.add(messages, user_id="u1", metadata={"source_version": "doc@v1"}, infer=False)
        assert refused.value.withheld_id == "W-0042"
        conn.add("paraphrase", user_id="u1", metadata={"source_version": "doc@v2"}, infer=False)
        conn.add("paraphrase", user_id="u1", infer=False)
    assert len(mem.get_all(filters={"user_id": "u1"})["results"]) == 2
