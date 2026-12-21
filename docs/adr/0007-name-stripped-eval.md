# ADR-0007: name-stripped evaluation

**Status:** accepted, measured

## Context

Scoring standard-part identification and BOM extraction needs ground truth on real assemblies.
Hand-labelling is slow and does not scale past a handful of machines.

## Observation

Open-source machine assemblies arrive labelled. In the Voron 2.4 and Trident files the designer
named every bought part (`M3x8 SHCS`, `M3 Threaded Insert`, `625 2RS`, `F695 ZZ`). Those labels
are free supervision, present in many public assemblies.

## Decision

```text
1. HARVEST   labels from PRODUCT names, normalised to a catalogue id
2. AUDIT     drop any label that does not parse to a catalogue id (counted, not guessed)
3. STRIP     delete every name before any pass runs
4. COMPILE   name-stripped STEP to IR
5. RECOVER   identity from geometry alone
6. SCORE     against the harvested labels
```

Step 3 is enforced **at the parser**: with `--strip-names`, instance names and part labels are
dropped before any pass sees them. No pass can read what it is being asked to recover. The
discipline is structural, not a matter of care.

## Consequences

Good:

- Ground truth at no labelling cost, scaling to every labelled public assembly.
- Honest: the compiler never sees the answer.
- The audit step keeps it defensible: an unresolvable label is excluded and counted, so the
  tool is not scored against a guess.

Bad:

- **Scores are a lower bound.** On a file with names, labels can and should be used. Any
  published score must say it was measured with names stripped.
- Parts with no standard-part label are excluded from scoring rather than assumed to be custom,
  which narrows what is evaluated.
- A designer's mislabel passes the audit if it parses. Labels are not checked against geometry
  beyond what the matcher itself does.
- Naming conventions leak. A matcher tuned on one vendor's naming has learned a project, not
  engineering. New assemblies should be held out and run once.

## Alternatives rejected

- **A hand-labelled gold set.** Higher quality, does not scale.
- **Train on names, test on names.** Leaks the answer and measures string parsing, not geometry.
- **Synthetic assemblies from catalogue parts.** Perfect labels, no realism: no dirty geometry and
  no modelling quirks. Good for unit fixtures, which is how `tests/fixtures/` uses them, and
  useless as a benchmark.
