// Drive `worldir mcp` with the official MCP TypeScript SDK client, the SDK most
// desktop and editor MCP clients build on.
// Usage: node client.mjs WORLDIR_BINARY REPO_ROOT   (CI: .github/workflows/ci.yml)
import assert from "node:assert/strict";
import { resolve } from "node:path";
import { Client } from "@modelcontextprotocol/sdk/client/index.js";
import { StdioClientTransport } from "@modelcontextprotocol/sdk/client/stdio.js";
import { CallToolResultSchema } from "@modelcontextprotocol/sdk/types.js";

const [binary, root] = process.argv.slice(2).map((p) => resolve(p));
const step = `${root}/tests/fixtures/step/plate_bracket.step`;

const transport = new StdioClientTransport({
  command: binary,
  args: ["--catalog", `${root}/tests/fixtures/catalog`, "mcp"],
  stderr: "inherit",
});
const client = new Client({ name: "worldir-ci", version: "0" });
await client.connect(transport);

const info = client.getServerVersion();
assert.equal(info.name, "worldir");
assert.ok(client.getServerCapabilities().tools);
console.log(`  handshake ok: server ${info.name} ${info.version}`);

const { tools } = await client.listTools();
assert.equal(tools.length, 9);
for (const t of tools) {
  assert.equal(t.inputSchema.type, "object");
  assert.equal(t.annotations?.readOnlyHint, true, t.name);
}
console.log(`  tools/list ok: ${tools.length} tools, all read-only`);

const res = await client.callTool(
  { name: "fastener_operations", arguments: { path: step } },
  CallToolResultSchema,
);
assert.notEqual(res.isError, true);
const ops = res.structuredContent;
assert.equal(ops.schema, "worldir.ops.v1");
assert.deepEqual(JSON.parse(res.content[0].text), ops);
assert.equal(ops.screw_operations.length, 2);
console.log(`  tools/call fastener_operations ok: ${ops.screw_operations.length} screw operations`);

const ex = await client.callTool({
  name: "explain",
  arguments: { path: step, entity: ops.screw_operations[0].stack },
});
assert.notEqual(ex.isError, true);
assert.equal(ex.structuredContent.schema, "worldir.explain.v1");
console.log("  tools/call explain ok: cited id resolves");

const bad = await client.callTool({ name: "summary", arguments: { path: "does/not/exist.step" } });
assert.equal(bad.isError, true);
console.log("  tools/call on a missing file ok: isError result");

await client.close();
console.log("TypeScript SDK client: OK");
