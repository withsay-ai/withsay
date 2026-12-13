"""F11 (unlearn.md §21.4): an approval can name the plan it was given for. It stays declared by the caller and not
authenticated; a daemon with `approval_binding` refuses one that does not fit, and nothing is written."""

from __future__ import annotations

from pathlib import Path
from typing import Any

import pytest

from tests.langgraph_store.conftest import FakeStore
from withsay import Client, WithsayError
from withsay.langgraph_store import LangGraphStoreConnector
from withsay.testing import Daemon
from withsay.unlearn import Plan, Subject, apply, plan

NS = ("memories", "u1")
FACT = "Per the memo we apply the 15% loyalty discount for Globex to this renewal."
VALUE: dict[str, Any] = {"data": {"text": FACT}}
SUBJECT = Subject(id="globex-pricing", text=FACT, markers=["15% loyalty discount for Globex"])
BASE = {"approver": "dana", "policy_version": "2026-12", "expires_at": "2099-01-01T00:00:00Z"}


@pytest.fixture
def bound(client: Client) -> Client:
    if "approval_binding" not in client.capabilities():
        pytest.skip("this daemon has no approval_binding (unlearn.md §21.4)")
    return client


def _planned(client: Client, *, act: str = "placeholder", recovery: bool = True) -> tuple[FakeStore, Any, Plan]:
    store = FakeStore()
    store.allow_delete = True
    store.put(NS, "k1", VALUE)
    c: Any = LangGraphStoreConnector(store, namespace=NS, text_key="data.text", session=None, client=client)
    c.mode = act
    return store, c, plan(client, SUBJECT, [c], recovery=recovery)


def _refused(client: Client, approval: dict[str, str], **kw: Any) -> str:
    store, c, p = _planned(client, **kw)
    with pytest.raises(WithsayError) as refused:
        apply(client, p, [c], approval={**BASE, **approval})
    assert refused.value.code == "invalid_state", refused.value
    assert store.value(NS, "k1") == VALUE
    return str(refused.value)


@pytest.mark.parametrize(
    ("approval", "kw"),
    [
        ({"plan_sha256": "0" * 64}, {}),
        ({"scope": "org"}, {}),
        ({"action_class": "reversible"}, {"act": "delete"}),
        ({"action_class": "reversible"}, {"recovery": False}),
    ],
    ids=["another_plan", "another_scope", "reversible_but_deletes", "reversible_but_no_copy"],
)
def test_an_approval_that_does_not_fit_the_plan_applies_nothing(
    bound: Client, approval: dict[str, str], kw: dict[str, Any]
) -> None:
    assert _refused(bound, approval, **kw).endswith("preview the plan again")


@pytest.mark.parametrize(
    ("config", "approval"),
    [
        ('revoked_approvers = ["dana"]', {}),
        ("require_reviewer = true", {}),
        ("require_reviewer = true", {"reviewer": "dana"}),
    ],
    ids=["revoked_approver", "no_reviewer", "reviewer_is_the_approver"],
)
def test_the_hosts_approval_policy_applies_nothing(
    bound: Client, daemon: Daemon, config: str, approval: dict[str, str]
) -> None:
    path = Path(daemon.env["WITHSAY_HOME"]) / "config.toml"
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text((path.read_text() if path.exists() else "") + f"\n[unlearn]\n{config}\n")
    _refused(bound, approval, act="delete")


def test_an_approval_that_fits_is_recorded_as_declared(bound: Client) -> None:
    _, c, p = _planned(bound)
    approval = {**BASE, "plan_sha256": p.plan_sha256, "scope": "local", "action_class": "reversible",
                "reviewer": "lee"}  # fmt: skip
    applied = apply(bound, p, [c], approval=approval)
    assert applied.status == "applied"
    assert applied.approval_declared is not None and applied.approval_declared["reviewer"] == "lee"


def test_a_daemon_that_cannot_bind_is_not_sent_the_new_members(
    client: Client, monkeypatch: pytest.MonkeyPatch
) -> None:
    older = client.capabilities() - {"approval_binding"}
    monkeypatch.setattr(client, "capabilities", lambda: older)
    store, c, p = _planned(client)
    with pytest.raises(WithsayError, match="this daemon cannot bind an approval") as refused:
        apply(client, p, [c], approval={**BASE, "plan_sha256": p.plan_sha256})
    assert refused.value.code == "unsupported" and store.value(NS, "k1") == VALUE
    assert apply(client, p, [c], approval=BASE).status == "applied"  # the three members it has always taken
