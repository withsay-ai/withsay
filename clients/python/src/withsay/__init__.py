"""Client for the `withsay serve` daemon. Importing this package imports no agent framework."""

from ._proto import (
    Errata,
    Erratum,
    ScanResult,
    Verdict,
    WithsayContradicted,
    WithsayError,
    WithsayIncomplete,
    WithsayUnavailable,
    WitnessResult,
)
from .claims import (
    REPORT_COMPLETION_ACK,
    REPORT_COMPLETION_DESCRIPTION,
    REPORT_COMPLETION_NAME,
    REPORT_COMPLETION_SCHEMA,
)
from .client import AsyncClient, Client
from .trace import TraceRecorder

__version__ = "0.4.0"
__all__ = [
    "REPORT_COMPLETION_ACK",
    "REPORT_COMPLETION_DESCRIPTION",
    "REPORT_COMPLETION_NAME",
    "REPORT_COMPLETION_SCHEMA",
    "AsyncClient",
    "Client",
    "Errata",
    "Erratum",
    "ScanResult",
    "TraceRecorder",
    "Verdict",
    "WithsayContradicted",
    "WithsayError",
    "WithsayIncomplete",
    "WithsayUnavailable",
    "WitnessResult",
]
