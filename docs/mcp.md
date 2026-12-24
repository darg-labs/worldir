# MCP server

`worldir mcp` is a small, read-only [Model Context Protocol](https://modelcontextprotocol.io)
server over stdio. It is part of the same binary as the CLI, so it adds no dependencies: no
SDK and no async runtime, only newline-delimited JSON-RPC 2.0 on stdin and stdout.
Diagnostics go to stderr.

```sh
worldir mcp                          # each tool call names a file with `path`
worldir mcp assembly.step            # `path` becomes optional and defaults to this file
worldir --catalog DIR mcp            # global flags (--catalog, --identity, --identities,
                                     # --strip-names) apply to every call
```

The server compiles a file the first time a tool asks for it, then answers later calls from
memory until the file's size or modification time changes. It never writes anything and never
uses the network.

## Tools

All tools are annotated `readOnlyHint: true`, `idempotentHint: true`, `openWorldHint: false`.
Every tool takes an optional `path`.

| Tool | Extra arguments | Returns | Schema |
|---|---|---|---|
| `summary` | | counts per IR layer, determinism aggregate, abstentions. Call this first. | `worldir.compile.v1` |
| `parts` | `offset`, `limit` (default 50) | unique parts with shape hash, measured dimensions, instances, identity | `worldir.parts.v1` |
| `features` | `part`, `limit` (default 200) | holes and shafts, with what fastener each hole is drilled for | `worldir.features.v1` |
| `interfaces` | `limit` (default 200) | coaxial relations with fits, fastener stacks, bearing seats | `worldir.interfaces.v1` |
| `fastener_operations` | | drive this screw along this direction to this depth with this tool, after placing these parts | `worldir.ops.v1` |
| `cell_requirements` | | reach, payload, repeatability, degrees of freedom, drivers, which robot classes qualify | `worldir.cell.v1` |
| `dfm_findings` | `limit` (default 100) | design-for-manufacture findings on made parts, each with its threshold | `worldir.dfm.v1` |
| `fastener_advice` | `limit` (default 50) | screws too short for their measured grip, and where fewer screw lengths would do | `worldir.advise.v1` |
| `explain` | `entity` (required) | one entity by id or unique prefix: its fields, related ids, and why it exists | `worldir.explain.v1` |

Each result carries the JSON twice: as `structuredContent`, and as text in `content[0].text`
for clients that only read text. The objects are the ones the CLI prints, documented in
[json-output.md](json-output.md).

## Evidence and abstention

Two rules hold for every answer, and the server's `instructions` tell the client about them:

1. **Cite ids.** Every part, instance, feature, relation and stack in an answer carries its IR
   id. An agent can pass any of them to `explain` to show the evidence behind a claim.
2. **Abstain rather than guess.** Whatever the evidence does not support is listed under
   `abstentions` with a reason: payload (STEP stores no volume), a full assembly order, collision
   and reachability, wall thickness. Values a pass could not settle are `"unknown"` or
   `"not_computed"`, never a number.

A failed call (missing file, unparseable STEP, unknown entity) returns a normal result with
`isError: true` and the reason as text, so the agent can read it and recover. Protocol errors
use the standard JSON-RPC codes (`-32700`, `-32600`, `-32601`, `-32602`).

## Protocol

Supported methods: `initialize`, `notifications/initialized`, `ping`, `tools/list`,
`tools/call`. Batches are accepted. Protocol versions `2025-06-18`, `2025-03-26` and
`2024-11-05` are accepted; the server answers with the client's version if it knows it and
`2025-06-18` otherwise.

A minimal session:

```text
→ {"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"demo","version":"0"}}}
← {"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2025-06-18","capabilities":{"tools":{"listChanged":false}},"serverInfo":{"name":"worldir","version":"0.1.0"},"instructions":"…"}}
→ {"jsonrpc":"2.0","method":"notifications/initialized"}
→ {"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"fastener_operations","arguments":{"path":"tests/fixtures/step/plate_bracket.step"}}}
← {"jsonrpc":"2.0","id":2,"result":{"content":[{"type":"text","text":"{…}"}],"structuredContent":{"schema":"worldir.ops.v1",…},"isError":false}}
```

The end-to-end test `mcp_server_answers_over_stdio_with_cited_ids` in `crates/cli/tests/e2e.rs` runs this
exchange on every CI build.

The same session is also run through the official MCP client libraries on every CI build: the
Python SDK (`mcp` 1.30.0 and 2.4.1) and the TypeScript SDK (`@modelcontextprotocol/sdk` 1.32.3),
in [`tests/mcp-clients/`](../tests/mcp-clients). Both SDKs offer a newer protocol version
than the server knows (`2025-11-25`); the server answers `2025-06-18` and both accept it.

To connect the server to Claude Code, Claude Desktop, VS Code, Cursor, Codex, Gemini CLI or
another client, see [agents.md](agents.md); copy-paste configs are in
[`examples/mcp-clients/`](../examples/mcp-clients).
