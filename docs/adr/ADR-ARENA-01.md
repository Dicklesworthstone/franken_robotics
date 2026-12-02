# ADR-ARENA-01: Requirements Decide Acceptance; Reward Terms Train

- **ID:** `ADR-ARENA-01`
- **Status:** `accepted`
- **Governing bead:** `N24a-01`
- **First milestone:** `M1`
- **Plan references:** §24.1, §24.2, `INV-ARENA-01`
- **Enforced-by:** `INV-ARENA-01`, `verdict_module_has_no_reward_type`

## Decision

Requirements decide acceptance (`Verdict`); reward terms train policies (`frob-learn`). A `Verdict` is a pure function of a committed trace digest and a `TaskId`, and no reward type is importable from or accepted by `frob_spec::verdict`.

## Reason

As an evaluation metric a requirement is close to definitional: a pass or a fail with a distance to the boundary. As the only training signal the margin is the weak baseline: FACT (source register, temporal-logic reinforcement learning) decomposing a formula into timed subgoals and invariant constraints raised task success by an average of 31.6% over the best baseline in a field where earlier methods used margins as sparse terminal rewards; margin-only optimizers reached between 6.67% and 29.9% success in a study of robustness metrics for robot tasks.

## Alternative excluded

Using scalar return as the acceptance test, or training solely on the sparse terminal requirement margin.

## Enforced by

- `INV-ARENA-01`: a verdict is a pure function of the trace and the `TaskId`; it never depends on a reward term.
- `verdict_module_has_no_reward_type` (`crates/frob-spec/tests/conformance.rs` and `tests/compile_fail/verdict_rejects_reward.rs`): compile-fail and source proof that no reward type can enter `Verdict::from_trace`.
