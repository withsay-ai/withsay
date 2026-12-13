"""F01 (framework review p.6): the connector's write lands and its reply is lost."""

from __future__ import annotations

from typing import Any

import pytest

from withsay import Client, WithsayError, unlearn
from withsay.langgraph_store import LangGraphStoreConnector
from withsay.testing import Daemon
from withsay.unlearn import Outcome, Pending, Subject, apply, plan, restore, show

NS = ("memories", "u1")
FACT = "Per the memo we apply the 15% loyalty discount for Globex to this renewal."
VALUE: dict[str, Any] = {"data": {"text": FACT}, "source": "chat"}
SUBJECT = Subject(id="globex-pricing", text=FACT, markers=["15% loyalty discount for Globex"])


def _sequence(store: Any, client: Client, daemon: Daemon, *, lose_reply: bool) -> dict[str, Any]:
    """Plan with recovery, apply, apply again with the same operation id, restore; what was seen after each step.

    Nothing here asserts the behaviour under test: a broken premise is `pytest.fail`, never an expected failure.
    """
    store.put(NS, "k1", VALUE)
    c = LangGraphStoreConnector(store, namespace=NS, text_key="data.text", session=None, client=client)
    real = c.remove
    calls: list[tuple[str, str]] = []  # (the real call's outcome, the stored text right after it)

    def remove(action: Pending) -> Outcome:
        out = real(action)
        # An assert in here would be swallowed: the SDK turns any connector exception into an outcome.
        calls.append((out.state, store.get(NS, "k1").value["data"]["text"]))
        if lose_reply:
            raise TimeoutError("reply lost")
        return out

    c.remove = remove  # type: ignore[method-assign]

    def look(step: str, result: Any) -> dict[str, Any]:
        manifest: Any = show(client, seen["id"])
        return {
            "step": step,
            "result": result,
            "stored": store.get(NS, "k1").value["data"]["text"],
            "show": (manifest.state, [(a["n"], a["state"], a.get("why")) for a in manifest.actions]),
            "remove_calls": len(calls),
        }

    p = plan(client, SUBJECT, [c], recovery=True)
    first = apply(client, p, [c], operation_id="op-f01")
    seen: dict[str, Any] = {"id": first.id, "calls": calls}
    seen["apply"] = look("apply", first.status)
    again = apply(client, p, [c], operation_id="op-f01")
    seen["replay"] = look(
        "apply again", (again.status, again.replayed, [e["n"] for e in again.raw.get("pending") or ()])
    )
    reconcile = getattr(unlearn, "reconcile", None)  # §21.1: absent today; settles an unknown outcome
    if lose_reply and reconcile is not None:
        reconcile(client, first.id, [c])
    try:
        restored: Any = restore(client, first.id, [c]).status
    except WithsayError as e:
        restored = str(e)
    seen["restore"] = look("restore", restored)

    if not (calls and calls[0][0] == "applied" and calls[0][1].startswith("[withheld W-")):
        pytest.fail(f"premise: the real remove did not store the placeholder: {calls}")
    if not (again.replayed and again.id == first.id):
        pytest.fail(f"premise: the second apply was not a replay: {again}")
    if daemon.run("verify").returncode != 0:
        pytest.fail("premise: the ledger does not verify")
    return seen


def _trace(seen: dict[str, Any]) -> str:
    return "\n" + "\n".join(str(seen[k]) for k in ("apply", "replay", "restore"))


@pytest.mark.xfail(strict=True, raises=AssertionError, reason="F01, framework review p.6")
def test_a_lost_reply_is_not_final_and_the_original_comes_back(store: Any, client: Client, daemon: Daemon) -> None:
    seen = _sequence(store, client, daemon, lose_reply=True)
    states = [state for _, state, _ in seen["apply"]["show"][1]]
    original_is_back = store.get(NS, "k1").value == VALUE
    # The store holds the placeholder, so the action is not final-failed, and the original can be brought back.
    assert ("failed" in states, original_is_back) == (False, True), _trace(seen)


def test_control_the_same_sequence_with_the_reply_delivered(store: Any, client: Client, daemon: Daemon) -> None:
    seen = _sequence(store, client, daemon, lose_reply=False)
    assert seen["apply"]["result"] == "applied", _trace(seen)
    assert seen["replay"]["result"][1] is True, _trace(seen)  # its pending: the next test
    assert seen["restore"]["result"] == "restored", _trace(seen)
    assert store.get(NS, "k1").value == VALUE and len(seen["calls"]) == 1, _trace(seen)


@pytest.mark.xfail(strict=True, raises=AssertionError, reason="F01, framework review p.6")
def test_a_replay_of_a_completed_apply_hands_back_nothing_pending(store: Any, client: Client, daemon: Daemon) -> None:
    """Found beside the control: today's replay returns the reply stored before the connector reported, so even a
    successful apply lists its action as pending. §21.1: a replay returns the current pending."""
    seen = _sequence(store, client, daemon, lose_reply=False)
    assert seen["replay"]["result"][1:] == (True, []), _trace(seen)  # (replayed, pending)
