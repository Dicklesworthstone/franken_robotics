+++
[[row]]
id = "KA-784"
tests = ["xtask::plants::plant_matrix_diagonal", "xtask::plants::every_finding_id_has_one_owner", "xtask::plants::plant_5_on_real_tree_scratch_copy"]
carrier = "BD-003, N34-03, N34-07, BD-004, N34-08, N33a-05, N34-14"
pending = "N34-14"
+++

# KA-784 — Workspace plants

The §34.3 case lists six deliberate violations. **Gate extends the case.**
GATE-WS-01 adds a seventh plant, a stale stack lock. Changing one
`git_rev` in `franken-stack.lock` while retaining the original receipt
must yield `stack.pin` from `check-stack` (N33a-05) alone.

| Plant | Owning check | Finding |
|---|---|---|
| Upward edge | `check-layers` | `L-1.upward` |
| Intra-layer edge against rank | `check-layers` | `L-1.rank` |
| Second asupersync package | `check-deps` | `asup.duplicate` |
| Unregistered capsule | `check-unsafe` | `capsule.unregistered` |
| Edited generated file | `check-generated` | `gen.differs` |
| Contract missing a section | `check-contracts` | `contract.section-missing` |
| Stale stack lock | `check-stack` | `stack.pin` |

For the first three plants refresh the scratch lockfile and receipt so
that the changed dependency graph does not also trip the stack check.
Each of the seven rows has one owning check among six, hence exactly
7 detections and 35 clean results across 42 cells. All six checks must
pass on the original tree. The miniature matrix tests this invariant.
N34-14 owns the full workspace run for `ka:KA-784@host` at M0.
