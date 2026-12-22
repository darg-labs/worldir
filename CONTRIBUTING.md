# Contributing to worldir

Thanks for helping. worldir is a small Rust workspace with offline tests, so most changes can be
built, tested and reviewed on a laptop without downloading any CAD.

## Set up and test (three commands)

```sh
git clone https://github.com/darg-labs/worldir && cd worldir
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings && cargo fmt --all -- --check
```

That runs every unit test and the end-to-end tests over the synthetic fixtures, including the
MCP server over stdio. You need a stable Rust toolchain (1.89 or newer) and nothing else.

To run the benchmark gates on the real corpus (about 72 MB to download, 430 MB unpacked; CPU only):

```sh
scripts/fetch-catalog.sh && scripts/fetch-corpus.sh
scripts/run-gates.sh receipts/$(date +%F)-my-run
```

## Where to start

New to worldir? Pick an issue from one of these lists; each names the files involved and what "done" means. [ROADMAP.md](ROADMAP.md) groups every open issue by Now, Next and Later.

- **[Good first issues](https://github.com/darg-labs/worldir/issues?q=is%3Aissue+is%3Aopen+label%3A%22good+first+issue%22)**: small, self-contained, with the files to read named in the issue. Across every Darg Labs repository: [org-wide search](https://github.com/issues?q=is%3Aissue+is%3Aopen+org%3Adarg-labs+label%3A%22good+first+issue%22).
- **[Help wanted](https://github.com/darg-labs/worldir/issues?q=is%3Aissue+is%3Aopen+label%3A%22help+wanted%22)**: larger pieces where outside expertise (robotics, simulation, hardware) helps most.
- **[Research](https://github.com/darg-labs/worldir/issues?q=is%3Aissue+is%3Aopen+label%3A%22research%22)** and **[benchmark](https://github.com/darg-labs/worldir/issues?q=is%3Aissue+is%3Aopen+label%3A%22benchmark%22)** issues: each states what to measure and keeps a sealed split for the final run.
- **By track.** Every issue carries exactly one `track:` label, so you can follow the area you know:
  [`track: robotics-integration`](https://github.com/darg-labs/worldir/issues?q=is%3Aissue+is%3Aopen+label%3A%22track%3A+robotics-integration%22) (ROS 2, LeRobot, hardware, CAD and simulator adapters),
  [`track: benchmarks-and-data`](https://github.com/darg-labs/worldir/issues?q=is%3Aissue+is%3Aopen+label%3A%22track%3A+benchmarks-and-data%22) (sealed evaluation, datasets, baselines, receipts and licensing),
  [`track: curation`](https://github.com/darg-labs/worldir/issues?q=is%3Aissue+is%3Aopen+label%3A%22track%3A+curation%22) (no-code: docs review, lists, dataset and licence checks).
  The same labels are used in every Darg Labs repository; see the [roadmap board](https://github.com/orgs/darg-labs/projects/1) and the [track threads](https://github.com/orgs/darg-labs/discussions/9).

**To claim an issue, comment on it** saying you are taking it. If you go quiet for two weeks we
may hand it to someone else; say so if you need longer. For anything bigger than the issue
describes, start a thread in [Discussions](https://github.com/orgs/darg-labs/discussions) first.

## The quality bar

worldir answers questions an agent or an engineer may act on, so it holds itself to a few rules.

- **Receipts for every number.** A number in the README needs a row in [CLAIMS.md](CLAIMS.md)
  pointing at a committed receipt under `receipts/`, produced by `scripts/run-gates.sh` from a
  clean commit. Never edit a receipt; produce a new one.
- **Held-out data is never used for selection.** An assembly added as a test is the
  equivalent of a sealed seed: run it once, after the change is final, and report what it gives.
  Do not compare variants on it, and do not tune on a benchmark assembly and then quote that
  assembly.
- **Abstain rather than guess.** When the evidence does not decide something, the output says
  `unknown` or lists an abstention with its reason. A pass that fills a gap with a plausible
  default is a bug.
- **Determinism.** Same file, same output, byte for byte. `worldir determinism` checks it.
  Changing what is hashed or how ids are laid out needs an IR version bump.
- **Keep "What doesn't work yet" honest.** If your change removes a limitation, update that
  section of the README. If it adds one, write it down there.
- **No third-party CAD in the repository.** Tests use the synthetic fixtures from
  `scripts/make-fixtures.py`. Real assemblies are fetched by script, pinned by SHA-256, with
  their licence recorded in [NOTICE](NOTICE).

## Pull requests

- **CI must be green**: fmt, clippy with `-D warnings`, tests, the fixture check and the MCP smoke
  test.
- **Keep PRs small** and about one thing. A refactor and a behaviour change are two PRs.
- Add a test for every behaviour change. End-to-end tests live in `crates/cli/tests/e2e.rs`.
- If you change a JSON output, update [docs/json-output.md](docs/json-output.md). Adding a field
  is fine within `v1`; renaming or removing one needs a new schema version.
- British spelling and plain words in docs and messages.

## Licence

There is no CLA and no DCO sign-off. Unless you explicitly state otherwise, any contribution
intentionally submitted for inclusion in the work by you, as defined in the Apache-2.0 license,
shall be dual licensed under MIT OR Apache-2.0, as in the [README](README.md#licence), without
any additional terms or conditions.

By taking part you agree to follow the [Code of Conduct](CODE_OF_CONDUCT.md). Report security
issues privately as described in [SECURITY.md](SECURITY.md).
