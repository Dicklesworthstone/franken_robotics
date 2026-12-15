# Carried metamorphic relations

| Relation | Statement | Source | Sites | Comparison | Mutation | Control | Feature |
|---|---|---|---|---|---|---|---|
| MR-C01 | Applying a symmetry to the initial state and actions gives the same transformed result. | C-09 | referee, strict, lockstep | Bits. Signed coordinate permutations compare bitwise. Other elements use the tier envelope. | Rotate the coordinates but omit the limb permutation. | NC-0577 | nc-0577 |
| MR-C02 | A horizontal translation and yaw leave invariant observations unchanged. | C-09 | referee, strict, lockstep, cuda, metal | Bound. Tier envelope. Exact for a translation by an integer number of anchored cells. | Include world-frame base heading in an invariant observation. | NC-0578 | nc-0578 |
| MR-C03 | Changing the body frame preserves powers and energies. | C-02 | host, referee | Bound. Relative error at most 1e-12 in f64. | Apply the adjoint to the wrench in place of the coadjoint. | NC-0579 | nc-0579 |
| MR-C04 | Changing units preserves dimensionless outputs. | C-14 | host, strict, lockstep | Bits. Power-of-two scales compare bitwise. Other scales use the tier envelope. | Set gravity to the bare scalar 9.81 in the kernel. | NC-0580 | nc-0580 |
| MR-C05 | Halving the step size recovers the declared integrator order. | C-05 | referee, strict | Order. abs(log2(norm(x(h) - x(h/2)) / norm(x(h/2) - x(h/4))) - p) <= 0.2 | Replace one stage of the second-order step with a first-order update. | NC-0581 | nc-0581 |
| MR-C06 | Permuting world indices only permutes results. | Batched step | strict, lockstep, cuda, metal | Bits. Compare each world after undoing the permutation. | Key the random stream by slot index instead of world address. | NC-0582 | nc-0582 |
| MR-C07 | Inactive worlds and spare capacity leave every active digest unchanged. | Batched step | strict, lockstep, cuda, metal | Bits. Compare active world digests including signed zero. | Pad a reduction with +0.0 in place of -0.0. | NC-0583 | nc-0583 |
| MR-C08 | Refining the scene field changes contact results within the interpolation bound. | Scene compiler | strict, lockstep | Bound. Use the field's declared interpolation bound at that resolution. | Use nearest-neighbour sampling in place of the declared interpolation. | NC-0584 | nc-0584 |
| MR-C09 | Resuming a snapshot gives the same result as an uninterrupted rollout. | Replay and forks | referee, strict, lockstep, cuda, metal | Bits. Compare the complete rollout digest. | Omit packet queues from the snapshot. | NC-0585 | nc-0585 |
| MR-C10 | An edit and its inverse restore the design identity. | Design edits | host | Exact. Compare canonical design hashes. | Retain member insertion order during canonicalization. | NC-0586 | nc-0586 |
| MR-C11 | A mirrored design equals its hand expansion. | C-12 | host | Exact. Compare expanded identity hashes including revolute axes. | Reflect positions but leave revolute axis signs unchanged. | NC-0587 | nc-0587 |
