# ADR-DEC-N38b-35: Pinned Development-Oracle Release & Comparator Link (`OPEN-GAUNT-4`)

- **ID:** `ADR-DEC-N38b-35`
- **Status:** `accepted (2026-12-21)`
- **Governing bead:** `N38b-35` (`frob-n38b-35-8b7q`)
- **Open question:** `OPEN-GAUNT-4` (blocks `GATE-GAUNT-05` and pre-M1 dynamics pilots)
- **Downstream impact:** 2,321 open beads
- **First milestone:** `M0`
- **Plan references:** `ADR-GAUNT-04`, `ADR-DEC-N36-25` (comparator half), `N38a-04`, `N38a-06`, `N38b-24`, `RCB-05C`

## Context & Verified Ground Truth

1. `ADR-GAUNT-04` prohibits linking foreign simulators into product binaries; any foreign engine runs strictly out-of-process, under an exact pin, on script-captured fixtures.
2. `OPEN-GAUNT-4` has two halves:
   - **Comparator half:** Governed by `ADR-DEC-N36-25` (`OPEN-PERF-2`, `N36-25`), cited by reference here (one decision, zero duplication).
   - **Development-oracle half (this ADR):** Selects one pinned out-of-process simulator for paper-scale pre-M1 dynamics pilots before FrankenRobotics' own CPU referee exists. Every output carries the mandatory label `development-oracle`, funds/kills work packages only, **supports zero milestone gates**, and is re-run on the CPU referee once M1 lands.
3. The repository already includes `tools/oracle/mujoco-c-f64/` and `scripts/admission/tests/test_robot_dynamics.py`; `RCB-05C` provisions the hermetic pinned MuJoCo f64 venv (`scripts/admission/mujoco_env.sh` + `scripts/admission/requirements-oracle.lock`).

## Recommended Decision

**Adopt pinned out-of-process `MuJoCo` C/Python `f64` (`tools/oracle/mujoco-c-f64`, exact wheel & SHA-256 lock in `scripts/admission/requirements-oracle.lock`) as the sole `development-oracle` for pre-M1 dynamics pilots, and cite `docs/adr/ADR-DEC-N36-25-open-perf-2-comparators.md` for the comparator-set half of `OPEN-GAUNT-4`.**

- Strictly out-of-process (zero FFI/Cargo dependency in core or annex crates).
- Every generated fixture/pilot output records exact MuJoCo version, wheel SHA-256, capture script path, UTC date, and `provenance = "development-oracle"`.
- Zero milestone gates (`GATE-*`) may cite a `development-oracle` receipt (`record_gate` refuses non-referee provenance).

## Fail-Closed Interim Posture (Until Owner Ratification)

Matches `registries/open.toml` row `OPEN-GAUNT-4`: `no development oracle`; pre-M1 dynamics pilots wait for the CPU referee, and unfrozen comparator arms report `not run`.

## Alternatives Excluded

- **Unpinned system `pip install mujoco`:** Non-reproducible across machines (`GATE-GAUNT-05` violation).
- **Allowing `development-oracle` outputs to pass milestone gates:** Violates `ADR-GAUNT-04` and self-sovereign verification.

## Enforced by

- `GATE-GAUNT-05` oracle-hygiene checks (pin, date, capture script present on every fixture).
- `N38a-04` (`registry/oracles.toml` loader) and `N38b-24` kill gate.
- `RCB-05C` hermetic oracle smoke (`scripts/e2e/rcb_05c_mujoco_oracle.sh`).

## Revisit when

- FrankenRobotics M1 CPU referee (`frob-fsim` + `frob-dyn`) passes `GATE-GAUNT-01` and retires the pre-M1 development oracle for pilot runs.

## Ratification (2026-12-21)

**Accepted as recommended.** The project owner delegated the open reality-check decisions to the session `AmberForest` on 2026-12-21.

- The oracle is the MuJoCo release pinned in `scripts/admission/requirements-oracle.lock`, whatever number other documents give.
- `RC2-37` compares the M1 referee with it and reports the differences. That comparison supports no gate either.
