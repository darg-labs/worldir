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

## Next

- Compute part volume from the B-rep, so `cell` can state a payload instead of abstaining. [#6](https://github.com/darg-labs/worldir/issues/6)
- Score assembly order against build manuals, so `ops` can claim more than place-before-drive. [#7](https://github.com/darg-labs/worldir/issues/7)
- Hand-label fastener joints on one subassembly, so T3 is scored against physical truth. [#8](https://github.com/darg-labs/worldir/issues/8)
- Accept STL in the CLI, using the mesh front end the workspace already has. [#9](https://github.com/darg-labs/worldir/issues/9)
- Export URDF or MJCF, with rigid groups from fastener stacks and joints from bearing seats. [#10](https://github.com/darg-labs/worldir/issues/10)
- Python bindings that return the same JSON objects as the CLI. [#12](https://github.com/darg-labs/worldir/issues/12)

## Later

- Generate MuJoCo and Isaac Sim screw-insertion tasks from screw operations. [#11](https://github.com/darg-labs/worldir/issues/11)
- Let identity providers run as external processes, for in-house part libraries. [#13](https://github.com/darg-labs/worldir/issues/13)
- Read AP242 tolerances and report stated fits next to measured ones. [#14](https://github.com/darg-labs/worldir/issues/14)
- Emit screw operations as calls to packaged robot skills. [#15](https://github.com/darg-labs/worldir/issues/15)
- An optional `worldir cloud` client for shared WorldIR workspaces, off by default. [#16](https://github.com/darg-labs/worldir/issues/16)
