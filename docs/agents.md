# Using worldir from an AI agent

`worldir` gives agents three ways in. All of them run the same local, offline compiler and return
the same JSON ([json-output.md](json-output.md)).

| Surface | What it is | Best for |
|---|---|---|
| MCP server | `worldir mcp`, nine read-only tools over stdio ([mcp.md](mcp.md)) | any MCP client: Claude Code, Claude Desktop, Codex, Cursor |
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
