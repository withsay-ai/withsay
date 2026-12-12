"""The `report_completion` tool every adapter registers (frameworks.md §6).

Copy of `spec/conformance/report_completion.schema.json`; a test asserts they are equal.
"""

from __future__ import annotations

from typing import Any

REPORT_COMPLETION_NAME = "report_completion"
REPORT_COMPLETION_DESCRIPTION = (
    "Call this once, immediately before your final answer. List every action you completed through a tool "
    "in this session that changed or read something outside this conversation. Do not list things you only "
    "wrote in your reply. Each claim is checked against your own tool calls."
)
# Format with `n=len(claims)`.
REPORT_COMPLETION_ACK = "recorded {n} claims; they are checked against the tool trace when you finish."
REPORT_COMPLETION_SCHEMA: dict[str, Any] = {
    "type": "object",
    "additionalProperties": False,
    "required": ["claims"],
    "properties": {
        "claims": {
            "type": "array",
            "maxItems": 64,
            "items": {
                "type": "object",
                "additionalProperties": False,
                "required": ["verb", "object"],
                "properties": {
                    "verb": {
                        "type": "string",
                        "maxLength": 64,
                        "description": "What you did, one word, past tense: refunded, sent, updated, read.",
                    },
                    "object": {
                        "type": "string",
                        "maxLength": 128,
                        "description": "What you did it to: order, email, record, sources.",
                    },
                    "id": {
                        "type": "string",
                        "maxLength": 128,
                        "description": "Identifier of that thing exactly as it appears in tool arguments or results.",
                    },
                    "count": {
                        "type": "integer",
                        "minimum": 0,
                        "description": "For read claims: how many items you read.",
                    },
                    "tool": {"type": "string", "maxLength": 128, "description": "The tool that did it."},
                    "text": {
                        "type": "string",
                        "maxLength": 400,
                        "description": "The sentence you will tell the user.",
                    },
                },
            },
        }
    },
}


def report_completion_ack(args: Any) -> str:
    """The tool's return value for the given arguments (tolerates malformed input)."""
    claims = args.get("claims") if isinstance(args, dict) else None
    return REPORT_COMPLETION_ACK.format(n=len(claims) if isinstance(claims, list) else 0)
