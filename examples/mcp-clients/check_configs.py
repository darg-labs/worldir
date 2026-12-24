"""Check the example MCP client configs parse and start `worldir mcp` (CI).

Usage: python -I check_configs.py
"""

import json
import sys
import tomllib
from pathlib import Path

here = Path(__file__).parent
entries = {
    "claude_desktop_config.json": json.loads((here / "claude_desktop_config.json").read_text())[
        "mcpServers"
    ]["worldir"],
    "vscode-mcp.json": json.loads((here / "vscode-mcp.json").read_text())["servers"]["worldir"],
    "cursor-mcp.json": json.loads((here / "cursor-mcp.json").read_text())["mcpServers"]["worldir"],
    "gemini-settings.json": json.loads((here / "gemini-settings.json").read_text())["mcpServers"][
        "worldir"
    ],
    "codex-config.toml": tomllib.loads((here / "codex-config.toml").read_text())["mcp_servers"][
        "worldir"
    ],
}
for name, e in entries.items():
    assert Path(e["command"]).name == "worldir", (name, e)
    assert e["args"][-1] == "mcp", (name, e)
assert entries["vscode-mcp.json"]["type"] == "stdio"
print(f"{len(entries)} client configs OK")
sys.exit(0)
