"""Shared glue of the live-provider modules (owner-actions-build.md P-O3).

Each module in this directory runs the paired cases of `spec/conformance/clients` through one provider's own store
and the public connector. It is skipped, with a stated reason, unless its variables are set
(`tools/live-stores/README.md` lists them). The daemon is the in-process `StubServer`: what these modules exercise
is the store, not the daemon.

`WITHSAY_LIVE_DOUBLE=1` runs the modules that can on the strict fakes of this repository instead of a provider, to
exercise the glue in this directory. A run made that way is a double, never a provider run, and its results file
must say so (`tools/live-stores/results.py --kind double`).
"""

from __future__ import annotations

import importlib
import importlib.util
import os
import time
from collections.abc import Callable, Iterator
from typing import Any

import pytest

DOUBLE = "WITHSAY_LIVE_DOUBLE"
README = "tools/live-stores/README.md"


def is_double() -> bool:
    return os.environ.get(DOUBLE) == "1"


def importable(name: str) -> bool:
    """True when `name` can be found, without importing it (an import may write under the home directory)."""
    try:
        return importlib.util.find_spec(name) is not None
    except ModuleNotFoundError:
        return False


def gate(provider: str, *, env: tuple[str, ...], package: str | None, double_ok: bool) -> None:
    """Skip the calling module, with the reason stated, unless it can run: its variables set and its package found."""
    if is_double():
        if not double_ok:
            pytest.skip(
                f"{provider}: its glue talks to the provider's driver directly, which this repository's doubles "
                f"cannot carry, so {DOUBLE}=1 does not run it",
                allow_module_level=True,
            )
        return
    missing = [n for n in env if not os.environ.get(n)]
    if missing:
        pytest.skip(f"{provider}: not run; set {', '.join(missing)} (see {README})", allow_module_level=True)
    if package is not None and not importable(package):
        pytest.skip(
            f"{provider}: not run; the package {package!r} is not importable here (see {README})",
            allow_module_level=True,
        )


def load(module: str) -> Any:
    """Import a provider package only now, after `gate` has let the module run (`mem0` writes beside the home)."""
    return importlib.import_module(module)


class Counting:
    """A store handle that counts calls to the named write methods and passes everything else through.

    The glue seeds through `.inner`, so only what the connector writes is counted."""

    def __init__(self, inner: Any, writes: tuple[str, ...]) -> None:
        self.inner = inner
        self._writes = writes
        self.count = 0

    def __getattr__(self, name: str) -> Any:
        attr = getattr(self.inner, name)
        if name not in self._writes:
            return attr

        def counted(*args: Any, **kwargs: Any) -> Any:
            self.count += 1
            return attr(*args, **kwargs)

        return counted


def settle(probe: Callable[[], bool], what: str, seconds: float = 30.0) -> None:
    """Wait for a store that applies writes after it replies (a hosted platform); fail with `what` if it never does."""
    end = time.monotonic() + seconds
    while not probe():
        if time.monotonic() > end:
            raise AssertionError(f"{what} did not appear within {seconds:.0f} s")
        time.sleep(0.5)


@pytest.fixture(scope="session")
def provider_home(tmp_path_factory: pytest.TempPathFactory) -> Iterator[str]:
    """A throwaway directory for a package that writes beside the home directory (`MEM0_DIR`), telemetry off."""
    path = str(tmp_path_factory.mktemp("provider-home"))
    saved = {k: os.environ.get(k) for k in ("MEM0_DIR", "MEM0_TELEMETRY")}
    os.environ["MEM0_DIR"], os.environ["MEM0_TELEMETRY"] = path, "False"
    yield path
    for k, v in saved.items():
        if v is None:
            os.environ.pop(k, None)
        else:
            os.environ[k] = v
