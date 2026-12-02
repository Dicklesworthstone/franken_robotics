# ADR-SPARK-04: Shape-Class Buckets, Indexed Variants, and Static Launch Graphs

## Status

accepted

## Decision

1. A batched execution unit is a **bucket** of one shape class with fixed padded capacities.
2. Each world inside a bucket indexes one of `K` model variants and one of `K` scene variants within those padded capacities.
3. No tensor or topology shape changes inside a running environment; launch graphs remain static for the lifetime of a bucket.

## Reason

Evaluating a population of robot designs and environment variants is the studio's primary workload. Static bucket shapes allow CUDA launch graphs and packed Metal command chains to be captured once and replayed without per-step overhead.

## Alternatives rejected

- Re-capturing the launch graph per step or per design (published throughput falls to roughly one-quarter to one-third of static graph replay).
- Unbounded dynamic per-world allocations inside a live stepping loop.

## Enforcement

- `INV-SPARK-05` (launch-graph capture counter checked at `GATE-SPARK-12`)
- `FROB-REF-611` (refusal on shape-class mutation or capacity overflow inside a running bucket)
- `GATE-SPARK-10`, `GATE-SPARK-12`, `GATE-SPARK-15` (variant/bucket invariance and static capture gates)
- `KILL-BUCKET` (topology-variant bucket kill gate)

## Governed beads

- `BD-172` (`frob-spark-cuda`: step plan `frob.stepplan/1`, launch graphs, pools, receipts)
- `BD-183` (per-world parameter and topology variants inside buckets)
- `BD-171` (design-family buckets)
- `BD-169`, `BD-170`, `BD-144`, `N21b-41` (variant pilots and bucket capacity proofs)

## Revisit when

- `KILL-BUCKET` fires at M2 (fall back to one-topology-per-bucket execution).
- A workload class cannot fit within padded shape-class buckets without violating memory or step-time budgets.
