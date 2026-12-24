# Using worldir from an AI agent

`worldir` gives agents three ways in. All of them run the same local, offline compiler and return
the same JSON ([json-output.md](json-output.md)).

| Surface | What it is | Best for |
|---|---|---|
| MCP server | `worldir mcp`, nine read-only tools over stdio ([mcp.md](mcp.md)) | any MCP client: Claude Code, Claude Desktop, Codex, Cursor, VS Code, Gemini CLI |
| Agent Skill | [`skills/worldir/SKILL.md`](../skills/worldir/SKILL.md): when to reach for worldir and how to read its answers | agents that load skills, with or without MCP |
| CLI | `worldir <command> FILE.step --json` | shells, scripts, CI, agents with only a terminal |

First, install the binary and, for fastener identity, fetch the tables:

```sh
cargo install --path crates/cli        # puts `worldir` on PATH
scripts/fetch-catalog.sh               # FreeCAD FastenersWB tables into ~/.cache/worldir/catalog
```

## Claude Code

This repository is a Claude Code plugin. [`.claude-plugin/plugin.json`](../.claude-plugin/plugin.json)
describes it, [`.mcp.json`](../.mcp.json) starts `worldir mcp`, and `skills/worldir/` holds the
skill. Install it from a clone:

```text
/plugin marketplace add ./path/to/worldir
/plugin install worldir@worldir
```

Or add only the MCP server to a project:

```sh
claude mcp add worldir -- worldir mcp
```

Working inside this repository, Claude Code picks up `.mcp.json` by itself and asks before
enabling the server.

## Codex

Register the server in `~/.codex/config.toml`:

```toml
[mcp_servers.worldir]
command = "worldir"
args = ["mcp"]
```

and paste the snippet from [AGENTS.md](../AGENTS.md#using-worldir-from-another-project-codex)
into the `AGENTS.md` of the project that holds your CAD, so Codex knows when to use it.

## Claude Desktop

Claude Desktop starts servers listed in `claude_desktop_config.json` (Settings → Developer →
Edit Config): `~/Library/Application Support/Claude/claude_desktop_config.json` on macOS,
`%APPDATA%\Claude\claude_desktop_config.json` on Windows. Desktop apps do not see your shell's
`PATH`, so give the absolute path (`which worldir`, usually `~/.cargo/bin/worldir`, written out
in full):

```json
{
  "mcpServers": {
    "worldir": { "command": "/ABSOLUTE/PATH/TO/worldir", "args": ["mcp"] }
  }
}
```

Restart Claude Desktop after editing. File: [`examples/mcp-clients/claude_desktop_config.json`](../examples/mcp-clients/claude_desktop_config.json).

## VS Code (GitHub Copilot agent mode)

Put this in `.vscode/mcp.json` in the workspace that holds your CAD (or run **MCP: Add Server**
from the command palette). VS Code uses a `servers` key and an explicit `type`:

```json
{
  "servers": {
    "worldir": { "type": "stdio", "command": "worldir", "args": ["mcp"] }
  }
}
```

File: [`examples/mcp-clients/vscode-mcp.json`](../examples/mcp-clients/vscode-mcp.json).

## Cursor

Project-level `.cursor/mcp.json`, or `~/.cursor/mcp.json` for every project:

```json
{ "mcpServers": { "worldir": { "command": "worldir", "args": ["mcp"] } } }
```

File: [`examples/mcp-clients/cursor-mcp.json`](../examples/mcp-clients/cursor-mcp.json).

## Gemini CLI

Add the server to `~/.gemini/settings.json` (or `.gemini/settings.json` in a project):

```json
{ "mcpServers": { "worldir": { "command": "worldir", "args": ["mcp"] } } }
```

File: [`examples/mcp-clients/gemini-settings.json`](../examples/mcp-clients/gemini-settings.json).
The Codex snippet above is also in [`examples/mcp-clients/codex-config.toml`](../examples/mcp-clients/codex-config.toml).

## MCP Inspector

To poke at the tools by hand in a browser, run the official inspector against the binary:

```sh
npx @modelcontextprotocol/inspector worldir --catalog tests/fixtures/catalog mcp
```

## What is tested

CI drives the server with the official MCP client libraries, the ones most of the apps above are
built on: the Python SDK (`mcp` 1.30.0 and 2.4.1, including 2.x's high-level `mcp.Client`) and
the TypeScript SDK (`@modelcontextprotocol/sdk` 1.32.3). Each one completes the handshake, lists
the nine tools, calls `fastener_operations`, resolves a cited id with `explain` and gets an
`isError` result for a missing file
([`tests/mcp-clients/`](../tests/mcp-clients)). CI also checks that every example config above
parses and starts `worldir mcp`. The desktop and editor apps themselves are not run in CI; their
config formats follow each app's documentation.

## Any other MCP client

The server is a plain stdio command. Most clients take the same shape:

```json
{ "mcpServers": { "worldir": { "command": "worldir", "args": ["mcp"] } } }
```

Pass a file to pin the server to one assembly (`"args": ["mcp", "/abs/path/assembly.step"]`),
and global flags before `mcp` to change identity (`"args": ["--catalog", "/abs/dir", "mcp"]`).

## What a good agent answer looks like

Asked "how would a robot put the bracket on?", an agent using worldir should answer along these
lines, with every claim traceable:

> Two M3x8 socket-head cap screws (`iso4762:M3x8`, stacks `00002200…0000` and `00002200…0001`)
> clamp the bracket (`f4c80200…0001`) to the base plate, which is tapped M3. Place the plate and
> the bracket, then drive each screw straight down (direction [0, 0, −1]) 8 mm with a 2.5 mm hex
> driver. Both screws share one direction, so a 4-axis SCARA is enough. Repeatability needs to be
> ±0.1 mm, set by the 3.4 mm clearance holes around the 3.0 mm screws. Payload is not stated:
> STEP files carry no volume, so worldir does not guess a mass.

That is `worldir ops` and `worldir cell` on `tests/fixtures/step/plate_bracket.step`, run with
`--catalog tests/fixtures/catalog`.
