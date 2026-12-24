# Roadmap

Every line here is an open issue. Progress across all Darg Labs projects is on the
[Darg Labs roadmap board](https://github.com/orgs/darg-labs/projects/1). To pick something up,
comment on its issue (see [CONTRIBUTING.md](CONTRIBUTING.md)).

## Now

- Detect counterbores and countersinks, so the hole `entry` field and the DFM counterbore rule work. [#1](https://github.com/darg-labs/worldir/issues/1)
- Explain the four T1 misses, where cap screws are matched one standard length short. [#2](https://github.com/darg-labs/worldir/issues/2)
- Fuzz the STEP parser, so no malformed file can crash or hang it. [#3](https://github.com/darg-labs/worldir/issues/3)
- Find openly licensed STEP assemblies from other vendors to hold out as a test set. [#4](https://github.com/darg-labs/worldir/issues/4)
- Write a worked example that reads every output on the plate-and-bracket fixture. [#5](https://github.com/darg-labs/worldir/issues/5)
- Document every CLI argument, so `--help` explains files, paging flags and entity prefixes. [#18](https://github.com/darg-labs/worldir/issues/18)
- Add a through-bolt fixture with a nut, so nut-ended fastener stacks are tested end to end. [#20](https://github.com/darg-labs/worldir/issues/20)
- Call all nine MCP tools in the end-to-end test, with their arguments and error cases. [#21](https://github.com/darg-labs/worldir/issues/21)
- Run CI on macOS and Windows and check that ids and determinism hashes match across platforms. [#22](https://github.com/darg-labs/worldir/issues/22)
- Record peak memory per command in the gate receipts. [#23](https://github.com/darg-labs/worldir/issues/23)
- Commit a full JSON example for every command, kept current by a test. [#24](https://github.com/darg-labs/worldir/issues/24)
- Write a tutorial on planning a screw-driving cell with worldir from Claude Code or Codex. [#25](https://github.com/darg-labs/worldir/issues/25)
- Cover `--offset`, `--part`, `--strip-names` and `bench` in the end-to-end tests. [#26](https://github.com/darg-labs/worldir/issues/26)

## Next

- Compute part volume from the B-rep, so `cell` can state a payload instead of abstaining. [#6](https://github.com/darg-labs/worldir/issues/6)
- Score assembly order against build manuals, so `ops` can claim more than place-before-drive. [#7](https://github.com/darg-labs/worldir/issues/7)
- Hand-label fastener joints on one subassembly, so T3 is scored against physical truth. [#8](https://github.com/darg-labs/worldir/issues/8)
- Accept STL in the CLI, using the mesh front end the workspace already has. [#9](https://github.com/darg-labs/worldir/issues/9)
- Export URDF or MJCF, with rigid groups from fastener stacks and joints from bearing seats. [#10](https://github.com/darg-labs/worldir/issues/10)
- Python bindings that return the same JSON objects as the CLI. [#12](https://github.com/darg-labs/worldir/issues/12)
- Generate shell completions from the clap definition. [#19](https://github.com/darg-labs/worldir/issues/19)
- Tessellate analytic B-rep faces into per-part meshes for the URDF, MJCF and USD exports. [#27](https://github.com/darg-labs/worldir/issues/27)
- Identify inch fasteners (ASME socket head cap screws and hex nuts), under the admission rule. [#31](https://github.com/darg-labs/worldir/issues/31)
- Check cell requirements against a specific arm, from a URDF or a small robot file. [#32](https://github.com/darg-labs/worldir/issues/32)
- Run the gates once on a held-out assembly from another vendor, on a frozen commit. [#33](https://github.com/darg-labs/worldir/issues/33)
- Measure whether identity survives re-export through other CAD tools and STEP schemas. [#34](https://github.com/darg-labs/worldir/issues/34)

## Later

- Generate MuJoCo and Isaac Sim screw-insertion tasks from screw operations. [#11](https://github.com/darg-labs/worldir/issues/11)
- Let identity providers run as external processes, for in-house part libraries. [#13](https://github.com/darg-labs/worldir/issues/13)
- Read AP242 tolerances and report stated fits next to measured ones. [#14](https://github.com/darg-labs/worldir/issues/14)
- Emit screw operations as calls to packaged robot skills. [#15](https://github.com/darg-labs/worldir/issues/15)
- An optional `worldir cloud` client for shared WorldIR workspaces, off by default. [#16](https://github.com/darg-labs/worldir/issues/16)
- Export an assembly to OpenUSD with physics and fastener metadata for Isaac Sim. [#28](https://github.com/darg-labs/worldir/issues/28)
- A FreeCAD workbench that runs worldir on the open document and highlights cited entities. [#29](https://github.com/darg-labs/worldir/issues/29)
- Fetch Onshape assemblies as STEP through its REST API, pinned to a version, and compile them. [#30](https://github.com/darg-labs/worldir/issues/30)
- Serve the MCP tools over Streamable HTTP (`worldir mcp --http`), loopback by default. [#37](https://github.com/darg-labs/worldir/issues/37)
- Measure whether agents answer assembly questions better with worldir's MCP tools. [#35](https://github.com/darg-labs/worldir/issues/35)
- Find out whether set screws can be told apart from dowel pins by geometry. [#36](https://github.com/darg-labs/worldir/issues/36)
