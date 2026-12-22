# Security policy

## Reporting a vulnerability

Please report vulnerabilities privately through **GitHub private vulnerability reporting**. Open
the **Security** tab of this repository and choose **Report a vulnerability**
(`https://github.com/darg-labs/worldir/security/advisories/new`). Only maintainers can see the
report. Do not put vulnerability details in public issues, pull requests or discussions.

Please include the commit you tested, the command or MCP tool involved, a file that reproduces
the problem if you can share it (or a description of how to build one), and the impact you
expect. We acknowledge reports on the advisory thread and credit you in the published advisory
unless you prefer to stay anonymous.

## Supported versions

worldir is early research software with no tagged releases. Fixes land on `main`, so please
reproduce on `main` before reporting.

## What to know before you rely on it

- **STEP files are untrusted input.** `worldir` parses files an agent may have found anywhere.
  The parser must never panic, hang or exhaust memory on a malformed file; a file that does is a
  bug worth reporting (and [#3](https://github.com/darg-labs/worldir/issues/3) adds fuzzing).
  The whole file is read into memory, so set limits accordingly when you run it as a service.
- **The binary never uses the network.** `worldir` and `worldir mcp` read local files only. The
  scripts in `scripts/` download pinned, SHA-256-checked data when you run them, and nothing else
  does.
- **The MCP server can read any file the user running it can read.** Tools take a `path`
  argument. Run it with the permissions you would give the agent that calls it. It never writes.
- **Output names come from your CAD.** Part and instance labels are copied from the file into
  JSON. Treat them as untrusted text if you render them in a web page or pass them to a model.
- **Recommendations are not certification.** Cell requirements, DFM findings and screw-length
  advice are computed from nominal geometry with stated assumptions. They are not a safety
  assessment of a robot cell.

## Scope

In scope: code, configuration, CI workflows and dependency pins in this repository. Out of scope:
vulnerabilities in upstream dependencies or in the third-party data the scripts fetch (please
report those upstream; we will still update affected pins).
