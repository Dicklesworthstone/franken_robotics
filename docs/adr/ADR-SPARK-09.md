# ADR-SPARK-09: Metal Access Exclusively Through `ft-kernel-metal` and No Grid-Wide Barriers

## Status

accepted

## Decision

1. Metal devices are accessed exclusively through FrankenTorch's sanctioned gateway `ft-kernel-metal` (`INT-FT-01`).
2. Missing gateway features are tracked and implemented upstream in FrankenTorch's repository (`FD-FT-01`), never via a local fork patch or a second Metal binding inside FrankenRobotics; until upstream features land, Spark operates within the gateway's present limits.
3. Spark kernels never use a grid-wide barrier or `while`/`do` spin-wait barrier across threadgroups. Any stage requiring every world to complete before the next stage begins is split into two kernel launches.

## Reason

Changing the Metal gateway where it lives keeps unsafe Metal FFI consolidated in one audited boundary across the suite. In addition, the suite's own renderer stalls on grid-wide barriers roughly once per few hundred launches, making multi-launch staging the only reliable synchronization mechanism.

## Alternatives rejected

- Writing a second Metal binding inside FrankenRobotics beside `ft-kernel-metal` (explicitly requires an owner decision via `OPEN-SPARK-5` / `N21b-09`).
- Using a persistent single-launch megakernel with a grid-wide barrier across threadgroups.

## Enforcement

- `FROB-REF-251` (shared-dialect lint rule 6 refusing grid-wide barriers and spin-wait loops)
- `INT-FT-01` (upstream `ft-kernel-metal` gateway admission gate)
- `GATE-SPARK-04`, `GATE-SPARK-12` (Metal throughput/readback and launch-hygiene gates)
- `KILL-METAL` (Metal rollout-tier kill gate)

## Governed beads

- `BD-174` (`frob-spark-metal`: full batched step on M5 Ultra)
- `BD-016` (`INT-FT-01` gateway admission)
- `BD-013` (shared-dialect lint rule 6)
- `N21b-04`, `N21b-08`, `N21b-09`, `BD-217`, `FD-FT-01` (Metal pilot, `KILL-METAL`, `OPEN-SPARK-5`, upstream gateway work)

## Revisit when

- `OPEN-SPARK-5` (`N21b-09`) is invoked if `INT-FT-01` fails or upstream `FD-FT-01` work cannot meet M2 timing.
- `KILL-METAL` (`N21b-08`) fires, demoting Metal from a rollout tier to a development and replay tier.
- `FD-FT-01` lands requested gateway capabilities upstream in FrankenTorch.
