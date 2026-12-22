# ADR-WS-10: Commissary Kitchen Showcase Boundary, M0/M1 Freeze, and Asset-Harvest Convergence

**Status:** Accepted  
**Date:** 2026-12-18  
**Bead:** `RCB-06` (`WP-84`, Reality-Check Bridge Program)  
**Decision Owner:** Project owner (Jeffrey)

## Context

The repository hosts a rich interactive browser demonstration — the Commissary Kitchen showcase under `web/` and `tools/kitchen_demo/` (backed by Three.js, ONNX Runtime Web, and 228+ TypeScript/Node tests covering `tsc --noEmit`, `test:recordings`, `test:shifts`, and `test:patrol`). During early M0 development, Kitchen polish beads competed directly with core Rust product-spine work (`BD-006`, `NFp4-01`, `BD-007`, `BD-009`, `BD-022`, `BD-024`, `frob-fsim`, `frob-chronicle`, `frob-verbs`, `frob-conformance`) for swarm slots and `rch` build-transfer bandwidth (notably 3.8+ GB of `web/out/kitchen/badas/` weights and 1.3 GB of `web/node_modules/`).

At the same time, `tools/kitchen_demo/` already implements genuinely valuable embodied-robotics engineering primitives — notably `WorldShrinker` (minimal failing counterfactual trace shrinking), `HindsightLog` / `CausalBlame`, and the `kitchen-safety-labels/3` ISO/TS 15066 contact-severity rubric — that belong inside the canonical Rust verification spine (`frob-chronicle`, `frob-autopsy`, `frob-shield`) rather than being duplicated or discarded.

## Decision

1. **Maintained Showcase Freeze during M0/M1:**
   - The Commissary Kitchen (`web/` and `tools/kitchen_demo/`) is officially classified as a **Maintained Showcase**.
   - During Milestones `M0` and `M1`, new Kitchen feature development is **frozen** (only P0 crash, build-breakage, or security fixes are admitted).
   - Zero files or tests are deleted (`AGENTS.md` Rule 6). All 228+ existing web/Kitchen test cases (`bun run tsc --noEmit`, `bun run test:recordings`, `bun run test:shifts`, `bun run test:patrol`) remain maintained and green as regression invariants.
2. **Swarm & Transfer Quarantine (`RCB-03`, `RCB-10`):**
   - `scripts/lib/swarm_frontier.py` assigns Kitchen showcase beads `w_prod = 0` during M0/M1 frontier scheduling so 100% of product-spine swarm slots execute M0/M1 critical-path Rust crates, oracle checks, and vertical-slice beads.
   - `.rch/config.toml` excludes `web/out/kitchen/badas/` and `web/node_modules/` from `rch` Cargo build transfers while preserving all built-in secret defaults (`*.pem`, `*.key`, `.aws/credentials`, etc.) and 100% of workspace Rust sources, manifests, and registries.
3. **Asset-Harvest Boundary (`RCB-12`):**
   - `tools/kitchen_demo/` concepts (`WorldShrinker`, `HindsightLog`, `CausalBlame`, and `kitchen-safety-labels/3` ISO/TS 15066 contact tiers) are harvested cleanly into canonical Rust types and Chronicle/Autopsy/Shield records in `RCB-12` via explicit schema contracts (`frob.e2elog/1` / canonical JSON), NEVER by linking JavaScript/TypeScript runtimes into Rust crates.
4. **Post-M1 Airlock Convergence:**
   - Once the M1 vertical slice (`BD-024`, `sim.run --tier referee`, `frob-chronicle`, `frob-verbs`, `frob-cert`) is green and gated, the Kitchen showcase converges onto real `frob-fsim` / `frob-chronicle` receipts as a pure visualization surface over canonical Rust artifacts.

## Rejected Alternatives

- **Deleting the Kitchen showcase:** Violates `AGENTS.md` Rule 6 (no file deletion without explicit owner permission) and destroys a working visual showcase plus 228 regression tests and harvestable `WorldShrinker` / ISO/TS 15066 safety rubrics.
- **Allowing unconstrained Kitchen feature sprints during M0/M1:** Starves the M0/M1 Rust spine (`RISK-33`: breadth starves the spine) and inflates `verification_debt` with non-spine changes.

## Verification

- `scripts/e2e/bridge_docs_sync.sh` verifies this ADR is linked from `README.md` and `docs/provenance/REVIEW_LOG.md`, `.rch/config.toml` excludes `web/out/kitchen/badas/` and `web/node_modules/`, and `cd web && bun run tsc --noEmit` exits 0 without deleting any Kitchen tests.
- `scripts/e2e/rcb_swarm_frontier.sh` (`RCB-10`) verifies all Kitchen beads are deterministically quarantined from M0/M1 product-spine assignments.

## Reaffirmed (2026-12-21)

**The freeze holds.** The project owner delegated the open reality-check decisions to the session `AmberForest` on 2026-12-21. Eighteen commits touched `web/` or `tools/kitchen_demo/` between 2026-12-18 and 2026-12-20, so the boundary is restated:

- Kitchen Beads already in `batch_pending` or `rework` on 2026-12-21 may be finished and closed.
- No other Kitchen Bead is claimed until `RC2-01` (a robot stands on the ground) and `RC2-02` (the README's wheel question) are closed. Crash, build and security fixes stay exempt.
- After that the Kitchen moves onto the same `frob-fsim` contact adapter (`ADR-WS-12`), so there is one contact model to keep right.
