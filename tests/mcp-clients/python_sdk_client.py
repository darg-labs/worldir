"""Drive `worldir mcp` with the official MCP Python SDK, as a client application would.

Usage: python python_sdk_client.py WORLDIR_BINARY REPO_ROOT

Run in CI against the SDK's 1.x and 2.x lines (see .github/workflows/ci.yml). It
checks what the hand-written JSON-RPC tests cannot: that the SDK accepts the
server's handshake, protocol version, tool list and results under its own
validation. Exits non-zero on the first failure.
"""

from __future__ import annotations

import asyncio
import importlib.metadata
import json
import sys
from pathlib import Path

from mcp import ClientSession, StdioServerParameters
from mcp.client.stdio import stdio_client

EXPECTED_TOOLS = {
    "summary",
    "parts",
    "features",
    "interfaces",
    "fastener_operations",
    "cell_requirements",
    "dfm_findings",
    "fastener_advice",
    "explain",
}


def as_json(obj) -> dict:
    """SDK model -> wire-format dict (camelCase), the same on SDK 1.x and 2.x."""
    return obj.model_dump(by_alias=True, mode="json", exclude_none=True)


async def run_session(params: StdioServerParameters, step: str) -> None:
    async with stdio_client(params) as (read, write), ClientSession(read, write) as session:
        init = as_json(await session.initialize())
        assert init["serverInfo"]["name"] == "worldir", init
        assert init["capabilities"].get("tools") is not None, init
        assert init["protocolVersion"] == "2025-06-18", init["protocolVersion"]
        print(f"  handshake ok: protocol {init['protocolVersion']}")

        tools = {t["name"]: t for t in (as_json(t) for t in (await session.list_tools()).tools)}
        assert set(tools) == EXPECTED_TOOLS, sorted(tools)
        for t in tools.values():
            assert t["inputSchema"]["type"] == "object", t
            assert t.get("annotations", {}).get("readOnlyHint") is True, t["name"]
        print(f"  tools/list ok: {len(tools)} tools, all read-only")

        res = as_json(await session.call_tool("fastener_operations", {"path": step}))
        assert res.get("isError") is not True, res
        ops = res["structuredContent"]
        assert ops["schema"] == "worldir.ops.v1", ops.get("schema")
        assert json.loads(res["content"][0]["text"]) == ops, "text and structured content differ"
        screws = ops["screw_operations"]
        assert len(screws) == 2, screws
        print(f"  tools/call fastener_operations ok: {len(screws)} screw operations")

        # every answer cites ids; explain resolves one of them
        stack = screws[0]["stack"]
        ex = as_json(await session.call_tool("explain", {"path": step, "entity": stack}))
        assert ex.get("isError") is not True, ex
        assert ex["structuredContent"]["schema"] == "worldir.explain.v1"
        print("  tools/call explain ok: cited id resolves")

        # a failed call is a normal result with isError, not a protocol error
        bad = as_json(await session.call_tool("summary", {"path": "does/not/exist.step"}))
        assert bad.get("isError") is True, bad
        print("  tools/call on a missing file ok: isError result")


async def run_high_level(params: StdioServerParameters, step: str) -> None:
    """SDK 2.x's high-level `mcp.Client`, which probes for the newer stateless protocol
    before falling back to the initialize handshake."""
    from mcp import Client

    async with Client(params) as client:
        print(f"  mcp.Client connected: protocol {client.protocol_version}")
        assert len((await client.list_tools()).tools) == len(EXPECTED_TOOLS)
        res = as_json(await client.call_tool("cell_requirements", {"path": step}))
        assert res.get("isError") is not True, res
        assert res["structuredContent"]["schema"] == "worldir.cell.v1"
        print("  mcp.Client tools/call cell_requirements ok")


def main() -> int:
    binary, root = Path(sys.argv[1]).resolve(), Path(sys.argv[2]).resolve()
    step = str(root / "tests/fixtures/step/plate_bracket.step")
    params = StdioServerParameters(
        command=str(binary), args=["--catalog", str(root / "tests/fixtures/catalog"), "mcp"]
    )
    print(f"mcp (Python SDK) {importlib.metadata.version('mcp')}")
    asyncio.run(run_session(params, step))
    import mcp

    if hasattr(mcp, "Client"):  # SDK 2.x
        asyncio.run(run_high_level(params, step))
    print("Python SDK client: OK")
    return 0


if __name__ == "__main__":
    sys.exit(main())
