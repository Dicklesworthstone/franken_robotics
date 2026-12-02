# ADR-SPARK-05: Per-Stage Placement Planning, Receipts, and Strict Backend Failure

## Status

accepted

## Decision

1. Execution placement is planned and receipted per stage (`frob.placement/1`), recording both the requested backend and the actual backend selected for every stage.
2. A strict backend request fails with `FROB-REF-604` before any scoring or simulation step runs if any required stage lacks an eligible kernel on the requested backend.

## Reason

An agent or audit must always be able to distinguish genuine hardware acceleration from a silent CPU fallback. Failing before scoring prevents wasted compute and misattributed performance or parity receipts.

## Alternatives rejected

- Best-effort silent fallback to CPU without a placement receipt or explicit opt-in.
- Whole-job placement that hides per-stage backend splits.

## Enforcement

- `INV-SPARK-07` (requested-versus-actual placement receipt invariant)
- `GATE-SPARK-09` (placement planner and withheld-kernel strict refusal gate)
- `FROB-REF-604` (strict backend missing-kernel refusal)

## Governed beads

- `BD-178` (verb `spark.place`: placement planner, strict backends, requested-versus-actual receipts `frob.placement/1`)

## Revisit when

- Multi-device or pipelined heterogeneous stage placement requires extending `frob.placement/1` with inter-stage transfer receipts.
