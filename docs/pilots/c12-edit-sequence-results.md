# Pilot Results: PILOT-C-12 — Modular Quadruped 64-Edit Incremental Compilation & Invalidation Controls

- **Pilot ID:** `PILOT-C-12`
- **Bead:** `N10a-19` (Milestone `M1`, Work Package `WP-07`)
- **Pre-registration commit:** `ab240b12` (`ledger_seq = 0001`, `status = registered`)
- **Frozen protocol:** `docs/pilots/c12-edit-sequence.md` (`blake3:354da01801996cf0455c44a2567f64c8a28d3a377893ccb0f304d97600833bbf`)
- **Pinned tool:** `pilots/c12-edit-sequence/pilot_c12.py` (`blake3:9eb6fc51067a9abb0bdc7ede159af8e3447e32a089a4400b13fcd88fcb360f21`)
- **Committed receipt:** `receipts/pilots/836150e239309da6f7f66e0f7be1c3d0b20f5e44e3e84cdefad600e1fabb571e.json` (`blake3:836150e239309da6f7f66e0f7be1c3d0b20f5e44e3e84cdefad600e1fabb571e`)
- **Result date:** `2026-12-21` (`ledger_seq = 0002`)
- **Origin label:** `synthetic = true` (standalone exact-rational prototype outside the production compiler)
- **Verdict:** `falsifier-rejected`
- **Decision:** satisfies the `PILOT-C-12` input for memoized incremental compilation (`BD-063`) and module substitution (`BD-077`) under `KILL-SKEL-SUBST` (`BD-077` also requires `PILOT-SKEL-01` under `N14a-15`)

## 1. Per-Edit-Class Sub-Term Recomputation Results (64 Edits, 29 Sub-Terms Full)

Across all 64 edits (`edit_sequence_sha256 = b0b18424fe6338df2b903ac2be6bc5863b7917601ce3669c30da30a1eea34743`), incremental evaluation matched independent full from-scratch recompilation byte-for-byte on all `64 × 29 = 1,856` product checks (`stale_count = 0`):

| Edit class | Edits | Mean recomputed | Max recomputed | Min recomputed | Recomputed share | Implied `r` |
|---|---:|---:|---:|---:|---:|---:|
| `leaf_local` | 24 | `133/24` (`5.5417`) | 8 | 0 | `133/696` (`19.11%`) | `696/133` (`5.233x`) |
| `mirror_swap` | 12 | `139/12` (`11.5833`) | 18 | 0 | `139/348` (`39.94%`) | `348/139` (`2.504x`) |
| `shared_resource` | 12 | `23/12` (`1.9167`) | 3 | 0 | `23/348` (`6.61%`) | `348/23` (`15.130x`) |
| `torso` | 8 | `10` (`10.0000`) | 10 | 10 | `10/29` (`34.48%`) | `29/10` (`2.900x`) |
| `cross_branch_closure` | 4 | `8` (`8.0000`) | 12 | 0 | `8/29` (`27.59%`) | `29/8` (`3.625x`) |
| `no_read` | 4 | `0` (`0.0000`) | 0 | 0 | `0` (`0.00%`) | `inf` |
| **All 64 edits** | **64** | **`407/64` (`6.3594`)** | **18** | **0** | **`407/1856` (`21.93%`)** | **`1856/407` (`4.5602x`)** |

- `leaf_local` recomputed at most `8/29` sub-terms on every edit (`max = 8 < 29`).
- `no_read` recomputed `0/29` sub-terms on every edit (`max = 0`).
- Under the pre-registered ceiling `1 / (1 − f + f/r + h)`, the measured sub-term ratio `r = 1856/407 ≈ 4.5602` bounds only the compilation share `f` of a design loop; `f` is measured separately in the loop's own phase ledger.

### Sensitivity Breakdown (57 Changed Designs; 7 Frozen No-Op Commands Disclosed)

Independent replay of `build_64_edit_sequence()` against `deepcopy(before) != after` (and `flatten_fields(before) != flatten_fields(after)`) shows that **7 of the 64 frozen commands leave every design field unchanged** (1-based edit indices `4` `shared_resource/set_bus_i_max`, `14` `cross_branch_closure/remove_closure` before the rear closure is added, `15` `leaf_local/set_leg_field`, `19` `leaf_local/set_leg_foot`, `22` `shared_resource/set_bus_i_max`, `26` `shared_resource/set_bus_i_max`, `56` `leaf_local/set_leg_field`); in addition, one `mirror_swap` swaps legs with equal physical fields, changing only comments/display names. The frozen 64-command table above remains the pre-registered primary measurement (`ab240b12`), and the changed-only sensitivity figures over the 57 effective design changes are disclosed for `BD-063` planning:

| Edit class | Effective edits | Mean recomputed (changed-only) | Recomputed share | Implied `r` |
|---|---:|---:|---:|---:|
| `leaf_local` | 21 | `133/21 = 19/3` (`6.3333`) | `19/87` (`21.84%`) | `87/19` (`4.579x`) |
| `mirror_swap` | 12 | `139/12` (`11.5833`) | `139/348` (`39.94%`) | `348/139` (`2.504x`) |
| `shared_resource` | 9 | `23/9` (`2.5556`) | `23/261` (`8.81%`) | `261/23` (`11.348x`) |
| `torso` | 8 | `80/8 = 10` (`10.0000`) | `10/29` (`34.48%`) | `29/10` (`2.900x`) |
| `cross_branch_closure` | 3 | `32/3` (`10.6667`) | `32/87` (`36.78%`) | `87/32` (`2.719x`) |
| `no_read` | 4 | `0/4 = 0` (`0.0000`) | `0` (`0.00%`) | `inf` |
| **All 57 changed** | **57** | **`407/57` (`7.1404`)** | **`407/1653` (`24.62%`)** | **`1653/407` (`4.0614x`)** |

## 2. Four Invalidation Controls (`KA-079`, `KA-080`, `C-12.S6`)

1. **Mirror swap reuse (`KA-079`):** swapping `FL ↔ FR` reused all `8/8` hind-leg (`RL`, `RR`) local products from the memo table and matched full recomputation byte-for-byte on all 29 products.
2. **Shared bus invalidation (`KA-079`, narrow budget-global control):** lowering `bus.i_max` to `19` invalidated and recomputed `bud.electrical`, `bud.thermal`, and `bud.global` while reusing `kin`/`geo`/`dyn`/`sym`/`wiring.global` and leg-local products, matching full recomputation byte-for-byte on all 29 products. Note: this exercises the narrow budget-global invalidation control (not `docs/math/C-12.md:154-159`'s broader all-global conservative invalidation rule).
3. **Reversed port sign (`C-12.S6`):** reversing `wire_elec_FL_hip` (`out -> out`) was refused with `FROB-REF-108` (`reversed-port-sign:out->out`).
4. **Two-finger unit-current bus (`KA-080`):** exact joint time-indexed enumeration yielded `0` one-tick schedules, `2` two-tick schedules, and `feasible = true` (task retained).

## 3. Potency and A/A Controls (`CX-036`, `CX-037`, `N10a-19`)

1. **`omit-bus-influence`:** stripping `bus.i_max` from `bud.thermal`'s influence record served a stale `bud.thermal` product on a bus edit; the shadow byte comparison flagged `stale_count > 0` (`verdict = falsifier-holds`).
2. **`hash-only-reuse` (`CX-037`):** attempting reuse from a matching hash without a verified implication record was refused with `FROB-REF-835` (`verdict = falsifier-holds`).
3. **`no-memo-aa` (A/A control):** disabling memoization caused all 64 edits to recompute `29/29` sub-terms (`0` reused, `0` stale).
4. **`additive-peak-bus` (`CX-036`):** adding independent peak demands falsely pruned the two-finger bus fixture (`feasible = false`, caught against reference).

## 4. Limits and Follow-On

- This pilot is a synthetic exact-rational prototype (`synthetic = true`) checking invalidation logic and sub-term reuse structure; it does not prove soundness of the production compiler (`BD-063`) or `module.substitute` (`BD-077`), which must replay this frozen 64-edit protocol (`edit_sequence_sha256 = b0b18424...`) and re-verify all four invalidation controls at `GATE-SKEL-06`.
- **No-op sensitivity:** 7 of the 64 frozen commands (`4, 14, 15, 19, 22, 26, 56`) leave every field unchanged (e.g., op 14 removes the rear closure before it is added); excluding those 7 no-ops shifts overall recomputed share from `407/1856` (`21.93%`, `r = 4.56x`) to `407/1653` (`24.62%`, `r = 4.06x`), and `leaf_local` mean from `133/24` (`5.54`) to `133/21 = 19/3` (`6.33`).
- **Global invalidation scope:** Control 2 (`bus.i_max = 19`) tests narrow budget-global invalidation (`bud.electrical`, `bud.thermal`, `bud.global`) while reusing non-budget global products whose canonical bytes match full recomputation; it does not claim coverage of `docs/math/C-12.md:154-159`'s all-global conservative invalidation rule.
- Real edit streams dominated by torso or cross-branch closure edits reduce `r` toward `2.7x–3.6x`, and compile-time share `f` remains small once simulation rollouts dominate loop wall time.
- `BD-077` (`module.substitute`) also requires `PILOT-SKEL-01` (`N14a-15`), which attaches this record to its module-substitution worksheet so `KILL-SKEL-SUBST` reads both pilots together.
