# Spark Mechanism Tier Register

This register records the maturity tier, kill gate, pilot bead, and governing beads for all nineteen Spark mechanisms (`N21a-03`, §21.4). It pairs with the gate-derived Spark mechanism register in `crates/frob-kernels/CONTRACT.md` (`N21c-32`): every Frontier (`[F]`) or Moonshot (`[M]`) row names a kill gate registered in `registries/gates.toml` and a pilot bead, except the single `[M], reserved` row which names its CPU-only pilot and states why it carries no kill gate yet.

Tier vocabulary:
- **Solid (`[S]`):** the required engineering spine.
- **Frontier (`[F]`):** requires a paper-scale pilot with a falsifier, a ceiling stated before any test, and a kill gate with a fallback; the pilot runs before full funding.
- **Moonshot (`[M]`):** behind an explicit flag and off every critical path.
- **HYPOTHESIS:** an empirical claim tested against a registered kill gate (`KILL-D1`).

Prior-art notice: "one kernel source for several backends" is prior art and not a project claim. The narrower claim (arithmetic derived once, emitted for three backends, disagreement stored per kernel) may be made only after `GATE-SPARK-02` passes.

| Mechanism | Tier | Kill gate | Bead |
|---|---|---|---|
| Annex backends, receipts, CPU reference, kernel manifests | [S] | — | N21a-01, N21a-02, BD-014 |
| Hand-written skeletons in the shared dialect | [S] | — | BD-013, N21a-10 |
| Derived arithmetic through the kernel IR | [F] | KILL-KIR | BD-018, N21a-13 (pilot), N21a-16, BD-221 |
| Exact-integer kernels; guarded single precision with exact fallback | [S] | — | BD-030, BD-053, N21a-17 |
| CUDA backend, launch graphs, stream-ordered pools | [S] | — | BD-172 |
| Metal backend as a rollout tier | [F] | KILL-METAL | N21b-04 (pilot), BD-174, BD-217 |
| Arena, leases, binary kernel cache | [S] | — | BD-173 |
| Per-world parameter variants | [S] | — | BD-169, BD-183 |
| Topology variants in one bucket; design-family buckets | [F] | KILL-BUCKET | BD-144 and N21b-41 (pilots), BD-170, BD-171, BD-183 |
| Persistent environments with slot dispatch | [F] | KILL-SLOT | N21b-20 (pilot), BD-295 |
| Placement planner and receipts; strict backends | [S] | — | BD-178 |
| CPU-versus-device check and divergence ledger | [S] | — | BD-176 |
| Bit equality of floating kernels across CPU, CUDA and Metal | HYPOTHESIS | KILL-D1 | BD-017, BD-176, N21a-21, N21b-36 |
| Hardware fingerprint | [S] | — | BD-029 |
| Division of labour as policy | [S] | — | BD-370 |
| Fleet scheduler across the two machines | [F] | KILL-FLEET | N21c-10 (pilot), BD-370 |
| Specialized kernels for survivors | [F] | KILL-SPECIALIZE | N21c-17 (pilot), N21c-18 (first reading), then BD-371 |
| Fused per-world step kernel | [M] | KILL-MEGA | N21c-21 (pilot), BD-441 |
| Fixed-point types for an embedded target | [M], reserved | — (reserved: parsed, never lowered; no kill gate until an embedded target is planned) | N21a-26 (CPU-only pilot) |
