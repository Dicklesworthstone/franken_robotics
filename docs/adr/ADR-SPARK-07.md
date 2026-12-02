# ADR-SPARK-07: Machine Roles and Seeds-Only Cross-Machine Transfer

## Status

accepted

## Decision

1. The two primary machines hold distinct operational roles (the Linux dual-RTX-4090 host and the macOS M5 Ultra Mac Studio).
2. Only compact canonical artifacts — seeds, recipes, design differences, policy/model weights, receipts, and summaries — cross between machines. Compiled scene fields, live world states, and rollout buffers never cross the network boundary.

## Reason

Deterministic regeneration from a seed and recipe is bit-exact and vastly cheaper in wall time and bandwidth than serializing and shipping compiled scene fields, live world state, or dense rollout buffers between hosts.

## Alternatives rejected

- Shipping compiled scene fields, raw world state snapshots, or uncompressed rollout buffers across machines.
- Treating heterogeneous hosts as an undifferentiated shared-memory cluster.

## Enforcement

- `INV-SPARK-10` (transfer-class meter enforcing seeds/recipes/diffs/weights/receipts/summaries only)
- `FROB-REF-618` (refusal on forbidden cross-machine payload class)
- `GATE-SPARK-13` (cross-machine scene identity and transfer-budget gate)
- `KILL-FLEET` (fleet scheduler kill gate; fallback keeps machines standalone under the same seeds-only rule)

## Governed beads

- `BD-370` (verb `fleet.plan` and fleet scheduler at `GATE-SPARK-13` and final `KILL-FLEET` reading)
- `N21c-10` (pilot: fleet scheduler phase ledger)
- `N21c-11` (first reading of `KILL-FLEET`)

## Revisit when

- `KILL-FLEET` fires (machines remain standalone under the role table and seeds-only transfer rule).
- Measured receipts demonstrate a workload whose regeneration cost exceeds transfer cost under a new interconnect envelope.
