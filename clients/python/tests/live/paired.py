"""The paired cases of review-response.md WP6 to WP8, once, for every live module.

A module defines a fixture `h` (a `tests.test_strike.Harness` over one real store) and a subclass of `Paired`, plus
`PairedWriteGuard` where the store takes a plain write. Strike, undo of one of two corrections, withdrawal in every
order, restore that keeps what was edited during the hold, and recheck that carries `source_version` are the cases of
`spec/conformance/clients/{strike,restore,recheck}.json`; `PairedWriteGuard` is the `write` column of `scan.json`.
The recheck cases hand the connector rows through a `search=` the harness supplies, so they check the connector's
reading of a row; `PairedNativeSearch` rechecks through the store's own search.
"""

from __future__ import annotations

import uuid
from typing import Any

import pytest

from tests.live import support
from tests.test_strike import (
    RECHECK,
    RESTORE,
    SCAN,
    STRIKE,
    Harness,
    check_daemon_without_all_corrections,
    check_legacy,
    check_older_daemon_undo,
    check_recheck,
    check_restore,
    check_scan_write,
    check_strict_truncated_scan,
    check_strike_writes_the_fixture,
    check_undo_one_correction,
    check_withdraw,
    ids_of,
)


class Paired:
    @pytest.mark.parametrize("case", STRIKE["render"], ids=ids_of(STRIKE["render"]))
    def test_strike_writes_the_fixture(self, h: Harness, case: dict[str, Any]) -> None:
        check_strike_writes_the_fixture(h, case)

    @pytest.mark.parametrize("case", STRIKE["withdraw"], ids=ids_of(STRIKE["withdraw"]))
    def test_withdraw_in_every_order(self, h: Harness, case: dict[str, Any]) -> None:
        check_withdraw(h, case)

    @pytest.mark.parametrize("case", STRIKE["legacy"], ids=ids_of(STRIKE["legacy"]))
    def test_item_without_a_digest(self, h: Harness, case: dict[str, Any]) -> None:
        check_legacy(h, case)

    def test_undo_takes_back_one_correction(self, h: Harness) -> None:
        check_undo_one_correction(h)

    def test_a_daemon_that_sends_one_correction_says_so(self, h: Harness) -> None:
        check_daemon_without_all_corrections(h)

    def test_a_daemon_that_sends_one_correction_restores_on_undo(self, h: Harness) -> None:
        check_older_daemon_undo(h)

    @pytest.mark.parametrize("case", RESTORE, ids=ids_of(RESTORE))
    def test_restore_keeps_what_was_edited(self, h: Harness, case: dict[str, Any]) -> None:
        check_restore(h, case)

    @pytest.mark.parametrize("case", RECHECK, ids=ids_of(RECHECK))
    def test_recheck_carries_the_version_tag(self, h: Harness, case: dict[str, Any]) -> None:
        check_recheck(h, case)


class PairedWriteGuard:
    @pytest.mark.parametrize("mode", ["proceed", "stop"])
    @pytest.mark.parametrize("case", SCAN, ids=ids_of(SCAN))
    def test_write_waits_on_an_incomplete_check(self, h: Harness, case: dict[str, Any], mode: str) -> None:
        check_scan_write(h, case, mode)

    def test_strict_write_with_a_truncated_scan(self, h: Harness) -> None:
        check_strict_truncated_scan(h)


class PairedNativeSearch:
    """Recheck through the store's own search, not through a `search=` the harness supplies."""

    def test_recheck_through_the_native_search(self, h: Harness) -> None:
        if support.is_double():
            pytest.skip("the strict fake has no search, so the double does not run this case")
        text = f"Order {uuid.uuid4().hex[:10]} was refunded."
        item = h.seed(text, {})
        support.settle(
            lambda: h.locator(item) in {r["id"] for r in h.make().reprobe([text])["items"]}, "the seeded item in search"
        )
