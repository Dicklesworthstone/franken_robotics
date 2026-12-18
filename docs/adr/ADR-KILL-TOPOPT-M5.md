# ADR-KILL-TOPOPT-M5: Kill-Gate Decision for `KILL-TOPOPT`

> Enacted fail-closed in Wave 1 (`RCB-09A`, `WP-84`) under `N40-03` / `KNOWN_DRIFTS.md` Conventions 4, 10, and 15. `PILOT-FOUNDRY-03` (`N31b-06`, stage-1 3D topology optimization of the quadruped lower-leg link) completed two byte-identical runs within the E0 envelope (`1,398.4 s` and `1,392.0 s`, receipt `f6f8f85e...`) and recorded an honest `verdict = "inconclusive"` (`inconclusive: tool`) with `meshed = false` AND pre-meshed optimizer masses `+96.6%` to `+259.2%` heavier than the hand-sized `1.2 mm` AA6061-T6 baseline tube (`0.061561 kg`). Under Convention 10 and the `RCB-09A` fail-closed rule, we never guess `falsifier-rejected`; `KILL-TOPOPT` fails closed onto beam-rung catalogue sizing while preserving the `N40-03` reopening path (`docs/adr/ADR-KILL-TOPOPT-M5-reopened.md`) if upstream `FD-FSIM-28` and `FD-FSIM-30` (`N31b-24`) later resolve the tool bottleneck and pass a fresh stage-1 pilot.
>
> **Registry sync note:** The exact `decision` entry for `registries/gates.toml` is specified in `## Downstream Changes` and lands alongside `cargo xtask check-generated --write` once `RCB-01` clears the upstream sibling workspace lock.

## Metadata

- **Kill gate:** `KILL-TOPOPT`
- **Milestone:** `M5`
- **Reading:** `primary`
- **Scope (if `scope_kind` set):** `whole-row`
- **Date (ISO-8601 UTC):** `2026-12-18T07:38:00Z`
- **Recording session:** `sess-rcb09a-independent-20261218`
- **Implementer sessions excluded:** `sess-n31b06-foundry-structure-stage1-20261214, hz3-pilot-author`

## Trigger and Amendments Applied

- **Trigger as registered:** `GATE-FOUNDRY-05 fails: saving under 7%, no convergence, or over budget`
- **Amendments applied (`[[amendment]]`):** `none`

## Measured Values and Receipts

| Read Gate / Pilot | Trigger Bound | Measured Value | Receipt Hash (`receipts/gates/` or `receipts/pilots/`) |
|---|---|---|---|
| `PILOT-FOUNDRY-03` (`meshed` & E0 grid resolution) | `meshed == true`, `s >= 0.05` (§31.19) and `s >= 0.07` (`KILL-TOPOPT`), `f_opt >= 259.683794 Hz`, `U_opt <= 0.010954`, `wall_time <= 3600 s` E0 | `verdict = "inconclusive"` (`inconclusive: tool`, `meshed = false`, `mesh_error = "extracted level-0.5 solid shell does not connect knee boss to foot boss (w_foot=-0.0000)"`; `IdentityPrecond` CG caps E0 grid at `h = 7.5..10 mm > r_min/2 = 2.25 mm` in `1398.4 s` / `1392.0 s` byte-identical across 2 runs on `hz3`) — **FAIL-CLOSED TO FALLBACK** | `f6f8f85e989fe9821fb4ab31079134a0acf5c51eb4a3f79201df01cd6003b34a` |
| `PILOT-FOUNDRY-03` (`pre-meshed optimizer_mass_kg` vs `m_tube_kg`) | `m_opt <= 0.93 * m_tube_kg = 0.057252 kg` (`7%` saving) | `m_tube_kg = 0.061561 kg`, `optimizer_mass_kg = 0.082230..0.221104 kg` across attempts `0..3` (`attempt 1 = 0.1210 kg` at `263.1 Hz`, `+96.6%` heavier; `attempt 3 = 0.221104 kg` at `462.1 Hz`, `+259.2%` heavier; all known answers and controls passed: cantilever `ok=true`, two-bar `45.42 deg`, planted overstress `1.2358`, solid-rod potency `0.4483`, null relaxed constraints `0.0994 < 0.2211 kg`, edited-protocol refused exit `3`) — **FAIL-CLOSED TO FALLBACK** | `f6f8f85e989fe9821fb4ab31079134a0acf5c51eb4a3f79201df01cd6003b34a` |

Protocol provenance: `docs/pilots/foundry-structure-stage1.md` (`blake3:8e3dbb290985cf4cbdcc4b0b56f9a2ae2e71cebf2325c66b5e56b0ba6ec86de2`, frozen `2026-12-13`, `ledger_seq = "0001"` — untouched), registered under schema `frob.gauntlet.pilot/1` in `crates/frob-conformance/registry/pilots.toml`, linked against `frankensim@c680e2250e1689ad392a75469b573a001c18a59b`.

Fail-closed diagnostic (Convention 10 & Convention 15): under E0 bounds, unpreconditioned `CutElasticity3` (`IdentityPrecond`) cannot refine to `h <= r_min/2 = 2.25 mm` without blowing past the `3600 s` E0 wall-time ceiling, leaving a Q1 edge-hinge disconnection (`w_foot = 0.0000`) before `fs-mesh::volumetricize` can form a connected tetrahedral solid. In addition, enforcing `r_min = 4.5 mm` inside a `15 mm` keep-in cylinder yielded pre-meshed masses `+96.6%..+259.2%` heavier than the `1.2 mm` thin-walled tube. Because neither a meshed feasible candidate nor `s >= 0.05`/`0.07` exists under E0, `KILL-TOPOPT` fails closed to the named fallback; no unmeshed surrogate was substituted and `falsifier-rejected` was never guessed.

## Outcome

- **Outcome:** `fired`
- **If `deferred`:** `n/a`
- **Fallback in force (if `fired`):** `Beam-rung sizing supplies mass and inertia feedback; three-dimensional optimization becomes an offline option or is dropped; A-15 is unaffected`
- **Capability name carried from now on:** `beam-rung catalogue sizing (§31.7 fallback; 3D topology optimization blocked pending FD-FSIM-28 / FD-FSIM-30)`

## Beads Re-Read

Every gated bead for `PILOT-FOUNDRY-03` / `KILL-TOPOPT` carries an explicit disposition per `N40-03` step 6 and `N41-17` rule 5:

- `N31b-07`: `withdrawn before this decision` (`stage-2 1000-episode topology loop is unfunded while PILOT-FOUNDRY-03 remains inconclusive/fail-closed pending FD-FSIM-28 and FD-FSIM-30`)
- `N31a-15`: `stands on the fallback` (`Foundry structure loop uses beam-rung catalogue sizing for mass and inertia feedback; 3D topology optimization is excluded from the online loop`)
- `BD-403`: `stands on the fallback` (`Foundry I structure qualification verifies beam-rung catalogue sizing; re-enabling 3D topology optimization requires passing a fresh stage-1 pilot and recording docs/adr/ADR-KILL-TOPOPT-M5-reopened.md`)

## Downstream Changes

- **Gates becoming `killed` or `superseded`:** `GATE-FOUNDRY-05` (3D topology optimization `>= 7%` mass-saving clause) becomes `superseded` by beam-rung catalogue sizing while `FD-FSIM-28` / `FD-FSIM-30` / `OPEN-FOUNDRY-1` remain unresolved; `KILL-TOPOPT` records `outcome = "fired"` with `adr = "docs/adr/ADR-KILL-TOPOPT-M5.md"` and `receipts = ["f6f8f85e989fe9821fb4ab31079134a0acf5c51eb4a3f79201df01cd6003b34a"]` in `registries/gates.toml` once `cargo xtask check-generated --write` runs post-`RCB-01`.
- **Release cells withdrawn:** `none` (`A-15` and quadruped/biped/wheeled release cells are unaffected; beam-rung catalogue sizing supplies mass and inertia feedback).
- **Wording removed from README and reports:** Replace any unqualified claim of *"online 3D topology optimization"* with *"beam-rung catalogue sizing (fail-closed fallback pending FD-FSIM-28 / FD-FSIM-30, ADR-KILL-TOPOPT-M5)"* in `README.md`, `docs/delivery/pilots.md`, `docs/delivery/risks.md`, and `docs/delivery/register/REGISTER.md`.
- **Rolling re-read line (if `mode = "rolling"` and exit > `decided`):** `n/a (mode = "exit", decided = "M5"; may reopen via docs/adr/ADR-KILL-TOPOPT-M5-reopened.md only after FD-FSIM-28 and FD-FSIM-30 clear and a fresh E0 stage-1 pilot produces meshed=true with s >= 0.07)`.
