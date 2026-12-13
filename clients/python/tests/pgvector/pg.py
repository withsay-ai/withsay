"""A PostgreSQL to test against: `WITHSAY_PG_DSN`, else a scratch cluster made by the `initdb` on `PATH`, listening
on a Unix socket in its own temporary directory only and removed afterwards; else the caller's tests skip."""

from __future__ import annotations

import contextlib
import os
import shlex
import shutil
import subprocess
import sys
import tempfile
from collections.abc import Iterator
from pathlib import Path

import pytest

PORT = 54329  # names the socket file; nothing listens on TCP
SOCKET_PATH_LIMIT = 103  # bytes in `sun_path` on macOS, less the NUL


@contextlib.contextmanager
def server() -> Iterator[str]:
    """The DSN of a server that is up for the duration of the block."""
    if dsn := os.environ.get("WITHSAY_PG_DSN"):
        yield dsn
        return
    initdb, pg_ctl = shutil.which("initdb"), shutil.which("pg_ctl")
    if sys.platform == "win32" or initdb is None or pg_ctl is None:
        pytest.skip("no PostgreSQL: set WITHSAY_PG_DSN, or put initdb and pg_ctl on PATH")
    with tempfile.TemporaryDirectory(prefix="wspg-") as root:
        if len(os.fsencode(f"{root}/.s.PGSQL.{PORT}")) > SOCKET_PATH_LIMIT:
            pytest.skip("the temporary directory is too long for a Unix socket: set a shorter TMPDIR")
        data, log = Path(root, "data"), Path(root, "log")
        subprocess.run(
            [initdb, "-A", "trust", "--no-sync", "-U", "postgres", "-E", "UTF8", "--locale=C", "-D", str(data)],
            check=True, capture_output=True,
        )  # fmt: skip
        options = f"-k {shlex.quote(root)} -c listen_addresses='' -p {PORT}"
        try:
            # output goes to files, not pipes: the server inherits them and would hold a pipe open
            started = subprocess.run(
                [pg_ctl, "-D", str(data), "-l", str(log), "-o", options, "-w", "start"],
                stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
            )  # fmt: skip
            if started.returncode != 0:
                raise RuntimeError(f"PostgreSQL did not start: {log.read_text() if log.exists() else 'no log'}")
            yield f"host='{root}' port={PORT} user=postgres dbname=postgres"
        finally:
            subprocess.run(
                [pg_ctl, "-D", str(data), "-m", "immediate", "-w", "stop"],
                stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
            )  # fmt: skip
