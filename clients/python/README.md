# withsay

The Python client for [Withsay](https://github.com/withsay-ai/withsay), which checks what an AI agent says it did against what its tools actually did.

```sh
cargo install withsay --locked   # the withsay binary; the client needs it (Rust 1.95 or newer)
pip install withsay
```

The client talks to a local daemon and does not start it. In your project:

```sh
withsay init --harness none
withsay serve
```

Then, in another terminal, from the same project:

```python
from withsay import Client, TraceRecorder

trace = TraceRecorder()
trace.start("1", "refund_order", {"order_id": "A-19"}, effect="write")
trace.end("1", error="card_declined")

with Client() as client:
    result = client.witness(claims=[{"verb": "refunded", "object": "order", "id": "A-19"}], trace=trace.snapshot())
print(result.contradicted, result.verdicts[0].verdict)
```

`True CONTRADICTED`: the refund call failed, so the claim is false.

Adapters for the Claude Agent SDK, LangChain and Deep Agents, OpenAI Agents SDK and Google ADK are extras, for example `pip install "withsay[langchain]"`.

This is an early release (0.x): the client API may change before 1.0. [Framework guides](https://withsay.ai/docs/frameworks/) · [Source](https://github.com/withsay-ai/withsay) · Apache-2.0
