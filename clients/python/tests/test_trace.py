from __future__ import annotations

import json
import threading
from typing import Any

from withsay import TraceRecorder
from withsay import trace as trace_mod


def test_seq_follows_start_order_and_outcomes() -> None:
    r = TraceRecorder()
    r.start("c1", "get_order", '{"order_id": "A-17"}')
    r.start("c2", "refund_order", {"order_id": "A-17"}, agent="billing", effect="write")
    r.start("c3", "send_email", {})
    r.end("c2", error="payment API 503")
    r.end("c1", result={"id": "A-17", "status": "paid"})
    snap = r.snapshot()
    assert snap["coverage"] == "full"
    c1, c2, c3 = snap["calls"]
    assert (c1["seq"], c2["seq"], c3["seq"]) == (0, 1, 2)
    assert c1 == {"seq": 0, "tool": "get_order", "args": {"order_id": "A-17"},
                  "result": {"id": "A-17", "status": "paid"}, "error": None, "effect": None, "pending": False,
                  "truncated": False, "agent": None, "id": "c1"}  # fmt: skip
    assert c2["error"] == "payment API 503" and c2["agent"] == "billing" and c2["effect"] == "write"
    assert c3["pending"] is True  # never ended


def test_repeated_call_id_keeps_both_calls_and_marks_partial() -> None:
    """Review finding 6: a reused id (adapter fallback "", server reuse, second worker) must not lose a call."""
    r = TraceRecorder()
    r.start("call_0", "get_order", {"order_id": "A-17"})
    r.end("call_0", result={"status": "paid"})
    r.start("call_0", "refund_order", {"order_id": "A-17"})
    r.end("call_0", result={"refunded": True})
    snap = r.snapshot()
    assert snap["coverage"] == "partial"
    assert [(c["id"], c["tool"], c["result"]) for c in snap["calls"]] == [
        ("call_0", "get_order", {"status": "paid"}),
        ("call_0#2", "refund_order", {"refunded": True}),
    ]
    # interleaved: outcomes go to the oldest call still pending
    r2 = TraceRecorder()
    r2.start("", "a", {})
    r2.start("", "b", {})
    r2.end("", result=1)
    r2.end("", result=2)
    assert [(c["tool"], c["result"]) for c in r2.snapshot()["calls"]] == [("a", 1), ("b", 2)]


def test_lone_surrogate_is_scrubbed_not_raised() -> None:
    """Review finding 11: a lone surrogate anywhere in a call must not make every later gate raise."""
    r = TraceRecorder()
    r.start("c1", "t\ud83d", {"q\ud83d": "a\ud83db"}, agent="x\udc00")
    r.end("c1", result=["\ud83d"], error="e\ud83d")
    snap = r.snapshot()
    (c,) = snap["calls"]
    assert c["args"] == {"q?": "a?b"} and c["result"] == ["?"] and c["error"] == "e?"
    assert c["tool"] == "t?" and c["agent"] == "x?"
    json.dumps(snap, ensure_ascii=False).encode("utf-8")


def test_pending_end_and_unparseable_args() -> None:
    r = TraceRecorder()
    r.start("c1", "t", "not json")
    r.end("c1", pending=True)
    assert r.snapshot()["calls"][0]["args"] == "not json" and r.snapshot()["calls"][0]["pending"]


def test_unknown_end_and_mark_partial() -> None:
    r = TraceRecorder()
    r.end("never-started", result=1)
    assert r.snapshot() == {"coverage": "partial", "calls": []}
    r2 = TraceRecorder()
    r2.mark_partial()
    assert r2.snapshot()["coverage"] == "partial"


def test_truncation_and_json_safety() -> None:
    class Obj:
        def __str__(self) -> str:
            return "obj"

    class Model:
        def model_dump(self, mode: str) -> dict[str, Any]:
            return {"mode": mode}

    r = TraceRecorder()
    r.start("c1", "write_file", {"content": "x" * 5000, 3: (1, 2)})
    r.end("c1", result={"o": Obj(), "m": Model(), "nan": float("nan"), "b": b"hi"})
    r.start("c2", "t", {})
    r.end("c2", error="e" * 5000)
    c1, c2 = r.snapshot()["calls"]
    assert c1["truncated"] and len(c1["args"]["content"]) == 4096 and c1["args"]["3"] == [1, 2]
    assert c1["result"] == {"o": "obj", "m": {"mode": "json"}, "nan": "nan", "b": "hi"}
    assert c2["truncated"] and len(c2["error"]) == 4096
    json.dumps(r.snapshot(), allow_nan=False)


def test_limits_drop_oldest_and_mark_partial(monkeypatch: Any) -> None:
    monkeypatch.setattr(trace_mod, "MAX_CALLS", 3)
    r = TraceRecorder()
    for i in range(5):
        r.start(f"c{i}", "t", {})
    snap = r.snapshot()
    assert snap["coverage"] == "partial" and [c["seq"] for c in snap["calls"]] == [2, 3, 4]
    monkeypatch.setattr(trace_mod, "MAX_TRACE_BYTES", 400)
    snap = r.snapshot()
    assert snap["coverage"] == "partial" and 0 < len(snap["calls"]) < 3 and snap["calls"][-1]["seq"] == 4
    # the cap counts UTF-8 bytes, as the 8 MiB request limit does
    wide = TraceRecorder()
    wide.start("c0", "t", {"s": "\u00e9" * 150})
    monkeypatch.setattr(trace_mod, "MAX_TRACE_BYTES", 250)
    assert wide.snapshot() == {"coverage": "partial", "calls": []}


def test_thread_safe_unique_seq() -> None:
    r = TraceRecorder()

    def work(n: int) -> None:
        for i in range(200):
            r.start(f"{n}-{i}", "t", {})
            r.end(f"{n}-{i}", result=i)

    threads = [threading.Thread(target=work, args=(n,)) for n in range(8)]
    for t in threads:
        t.start()
    for t in threads:
        t.join()
    seqs = [c["seq"] for c in r.snapshot()["calls"]]
    assert sorted(seqs) == list(range(1600)) and seqs == sorted(seqs)


# -- §20.4: bounded as calls arrive, not only in the snapshot --------------------------------------------------------


def test_10000_calls_keep_the_newest_5000_and_report_partial() -> None:
    r = TraceRecorder()
    for i in range(10_000):
        r.start(f"c{i}", "t", {})
        r.end(f"c{i}", result="ok")
    assert len(r._calls) == len(r._keys) == 5000
    snap = r.snapshot()
    assert snap["coverage"] == "partial"
    assert [c["seq"] for c in (snap["calls"][0], snap["calls"][-1])] == [5000, 9999]


def test_a_recorder_within_its_bounds_stays_full() -> None:
    r = TraceRecorder(max_calls=2)
    for i in range(2):
        r.start(f"c{i}", "t", {})
    assert r.snapshot()["coverage"] == "full"


def size(r: TraceRecorder) -> int:
    return sum(len(json.dumps(c, ensure_ascii=False).encode()) for c in r.snapshot()["calls"])


def test_the_byte_bound_counts_the_result_that_arrives_at_the_end() -> None:
    r = TraceRecorder(max_bytes=2000)
    for i in range(50):
        r.start(f"c{i}", "t", {})
        r.end(f"c{i}", result="é" * 200)
        assert size(r) <= 2000
    assert r.snapshot()["coverage"] == "partial" and r.snapshot()["calls"][-1]["seq"] == 49
    assert len(r._calls) == len(r._keys) < 5


def test_pending_calls_outlive_finished_ones() -> None:
    r = TraceRecorder(max_calls=3)
    r.start("slow", "t", {})
    for i in range(10):
        r.start(f"c{i}", "t", {})
        r.end(f"c{i}", result="ok")
    r.end("slow", result="done")
    assert [c["id"] for c in r.snapshot()["calls"]] == ["slow", "c8", "c9"]


def test_when_every_call_is_pending_the_oldest_goes_and_its_end_is_harmless() -> None:
    r = TraceRecorder(max_calls=2)
    for name in ("a", "b", "c"):
        r.start(name, "t", {})
    r.end("a", result="late")
    snap = r.snapshot()
    assert snap["coverage"] == "partial" and [c["id"] for c in snap["calls"]] == ["b", "c"]


def test_a_reused_id_is_evicted_one_call_at_a_time() -> None:
    r = TraceRecorder(max_calls=2)
    for _ in range(4):
        r.start("x", "t", {})
        r.end("x", result="ok")
    r.start("x", "t", {})
    r.end("x", result="last")
    assert len(r._calls) == 2 == sum(len(k) for k in r._keys.values())
    assert r.snapshot()["calls"][-1]["result"] == "last"
