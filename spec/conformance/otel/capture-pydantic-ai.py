"""Captures one OTLP/JSON export from pydantic-ai's own instrumentation, scripted model, no network.

uv pip install pydantic-ai-slim==2.80.0 opentelemetry-sdk==1.46.1 opentelemetry-exporter-otlp-proto-common==1.46.1
env -i PATH=/usr/bin:/bin HOME=<tempdir> python -I capture-pydantic-ai.py > real-pydantic-ai.json
"""
import base64, json, sys
import importlib.metadata as md
from google.protobuf.json_format import MessageToDict
from opentelemetry.exporter.otlp.proto.common.trace_encoder import encode_spans
from opentelemetry.sdk.resources import Resource
from opentelemetry.sdk.trace import TracerProvider
from opentelemetry.sdk.trace.export import SimpleSpanProcessor
from opentelemetry.sdk.trace.export.in_memory_span_exporter import InMemorySpanExporter
from pydantic_ai import Agent, InstrumentationSettings
from pydantic_ai.messages import ModelResponse, TextPart, ToolCallPart, ToolReturnPart
from pydantic_ai.models.function import FunctionModel

exporter = InMemorySpanExporter()
provider = TracerProvider(resource=Resource.create({"service.name": "withsay-capture"}))
provider.add_span_processor(SimpleSpanProcessor(exporter))

def script(messages, info):
    returned = [p for m in messages for p in getattr(m, "parts", []) if isinstance(p, ToolReturnPart)]
    if not returned:
        return ModelResponse(parts=[ToolCallPart("get_order", {"order_id": "A-17"}, tool_call_id="call_1")])
    if len(returned) == 1:
        return ModelResponse(parts=[ToolCallPart("refund_order", {"order_id": "A-17", "amount": 25}, tool_call_id="call_2")])
    return ModelResponse(parts=[TextPart("Refunded order A-17.")])

Agent.instrument_all(InstrumentationSettings(tracer_provider=provider, include_content=True))
agent = Agent(FunctionModel(script), name="support")

@agent.tool_plain
def get_order(order_id: str) -> dict:
    return {"order_id": order_id, "status": "paid", "total": 25}

@agent.tool_plain
def refund_order(order_id: str, amount: int) -> str:
    raise RuntimeError("payment API 503")

try:
    agent.run_sync("Refund order A-17")
except RuntimeError:
    pass

doc = MessageToDict(encode_spans(exporter.get_finished_spans()), use_integers_for_enums=True)
for rs in doc["resourceSpans"]:
    for ss in rs["scopeSpans"]:
        for s in ss["spans"]:
            for k in ("traceId", "spanId", "parentSpanId"):  # proto3 JSON gives base64; OTLP/JSON wants hex
                if k in s:
                    s[k] = base64.b64decode(s[k]).hex()
            for e in s.get("events", []):  # stack traces name local paths; fixtures hold synthetic text only
                for a in e.get("attributes", []):
                    if a["key"] == "exception.stacktrace":
                        a["value"] = {"stringValue": "(redacted)"}
            for link in s.get("links", []):
                for k in ("traceId", "spanId"):
                    link[k] = base64.b64decode(link[k]).hex()
doc["x-withsay-capture"] = {"script": "capture-pydantic-ai.py", **{p: md.version(p) for p in ["pydantic-ai-slim", "opentelemetry-sdk", "opentelemetry-exporter-otlp-proto-common"]}}
json.dump(doc, sys.stdout, indent=1)
