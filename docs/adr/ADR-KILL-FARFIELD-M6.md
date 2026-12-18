# ADR-KILL-FARFIELD-M6: Kill-Gate Decision for `KILL-FARFIELD`

> Enacted early in Wave 1 (`RCB-09A`, `WP-84`) under `N40-03` / `KNOWN_DRIFTS.md` Conventions 4 and 10 because `PILOT-FARFIELD-01` (`N19c-33`, `mode = "pilot-before-funding"`) already ran and recorded `verdict = "falsifier-holds"` on the bookkeeping overhead falsifier clause (`b <= 5%`) on both two-room variants. Enacting this ADR now blocks wasted M1–M5 investment in per-tile dependency-tracked far-field reuse.
>
> **Registry sync note:** The exact `decision` entry for `registries/gates.toml` is specified in `## Downstream Changes` and lands alongside `cargo xtask check-generated --write` once `RCB-01` clears the upstream sibling workspace lock.

## Metadata

- **Kill gate:** `KILL-FARFIELD`
- **Milestone:** `M6`
- **Reading:** `primary`
- **Scope (if `scope_kind` set):** `whole-row`
- **Date (ISO-8601 UTC):** `2026-12-18T07:38:00Z`
- **Recording session:** `sess-rcb09a-independent-20261218`
- **Implementer sessions excluded:** `sess-n19c33-farfield-pilot-20261213, ts1-pilot-author`

## Trigger and Amendments Applied

- **Trigger as registered:** `one digest mismatch that survives a repair cycle; or the pilot's falsifier; or no admitted living-world fixture reaches a ≥ 0.8`
- **Amendments applied (`[[amendment]]`):** `none`

## Measured Values and Receipts

| Read Gate / Pilot | Trigger Bound | Measured Value | Receipt Hash (`receipts/gates/` or `receipts/pilots/`) |
|---|---|---|---|
| `PILOT-FARFIELD-01` (`two_room_dry_pooled_b`) | `<= 0.0500` (`5.0%` bookkeeping fraction) | `0.305001` (`30.50%`, median `0.306414`, range `[0.239146, 0.331007]`, `6.1x` over threshold) — **FALSIFIER HOLDS** | `165c381a1839ca2f1769c18920f4656072b301aeeb8fe788a0d7f427920b22dd` |
| `PILOT-FARFIELD-01` (`two_room_wet_pooled_b`) | `<= 0.0500` (`5.0%` bookkeeping fraction) | `0.301789` (`30.18%`, median `0.302819`, range `[0.290647, 0.314698]`, `6.0x` over threshold; `two_room_dry/wet_pooled_d = 0.00035094 <= 0.0421`, `total_digest_mismatches = 0` across `393,216,000` tile digests, `total_cone_violations = 0`, all 3 negative controls and `CXH-C` passed) — **FALSIFIER HOLDS** | `165c381a1839ca2f1769c18920f4656072b301aeeb8fe788a0d7f427920b22dd` |

Protocol provenance: `docs/pilots/habitat-farfield.md` (`blake3:14c1ba099a7ff076bb7b9290a840b51f12a74ee7a86b245f7f020f5c912fa799`, frozen `2026-12-13`, `ledger_seq = "0001"`), registered under schema `frob.gauntlet.pilot/1` in `crates/frob-conformance/registry/pilots.toml`, measured on `ts1` (`tools/pilots/farfield`, `N19c-33-v1`, `blake3 1.8.7` SIMD, `256x256` tiles × `16x16` cells/tile × `100` forks × `20` substeps, peak store `7.82 MiB <= 16 GiB` E0).

Root cause established directly by the pilot: even with AVX2 SIMD `blake3`, forming a 232-byte `TileKey` and probing a hash table across all `65,536` tiles on every substep consumes `~30.34%` of dense `16x16` integer thin-film update time, capping whole-fork speedup at `~2.78x` regardless of how small `d` (`0.0351%`) becomes unless keying is redesigned hierarchically or amortized over a far heavier per-tile physics kernel.

## Outcome

- **Outcome:** `fired`
- **If `deferred`:** `n/a`
- **Fallback in force (if `fired`):** `the full-replay forks of §27.3, which are exact and need no dependency tracking.`
- **Capability name carried from now on:** `exact full-replay forks (§27.3 fallback, zero per-tile dependency tracking)`

## Beads Re-Read

Every gated and decision bead for `PILOT-FARFIELD-01` / `KILL-FARFIELD` carries an explicit disposition per `N40-03` step 6 and `N41-17` rule 5:

- `N19c-34`: `withdrawn before this decision` (`pilot-before-funding gate PILOT-FARFIELD-01 recorded falsifier-holds; per-tile TileKey far-field reuse engine is unfunded`)
- `N19c-35`: `withdrawn before this decision` (`pilot-before-funding gate PILOT-FARFIELD-01 recorded falsifier-holds; far-field cache eviction and dirty-cone tracker are unfunded`)
- `N19c-36`: `superseded by this ADR` (`GATE-HAB-15 far-field reuse qualification is superseded by exact full-replay fork parity under §27.3`)
- `N19cp1-02`: `superseded by this ADR` (`KILL-FARFIELD stage A decision enacted from verified PILOT-FARFIELD-01 receipt 165c381a...`)
- `N19c-37`: `stands on the fallback` (`KILL-FARFIELD stage B confirms exact full-replay forks remain in force unless a future hierarchical-keying pilot re-opens under ADR-KILL-FARFIELD-M6-reopened.md`)

## Downstream Changes

- **Gates becoming `killed` or `superseded`:** `GATE-HAB-15` becomes `killed` (per-tile far-field reuse clause unfunded after `PILOT-FARFIELD-01` `falsifier-holds`); `KILL-FARFIELD` records `outcome = "fired"` with `adr = "docs/adr/ADR-KILL-FARFIELD-M6.md"` and `receipts = ["165c381a1839ca2f1769c18920f4656072b301aeeb8fe788a0d7f427920b22dd"]` in `registries/gates.toml` once `cargo xtask check-generated --write` runs post-`RCB-01`.
- **Release cells withdrawn:** `none` (counterfactual Habitat forks ship via exact §27.3 full-replay forks; correctness is preserved without dependency tracking).
- **Wording removed from README and reports:** Remove any claim of *"10x far-field tile reuse across forks"* or *"content-addressed per-tile far-field cache"* and replace with *"exact full-replay forks (§27.3 fallback, ADR-KILL-FARFIELD-M6)"* in `README.md`, `docs/delivery/pilots.md`, `docs/delivery/risks.md`, and `docs/delivery/register/REGISTER.md`.
- **Rolling re-read line (if `mode = "rolling"` and exit > `decided`):** `n/a (mode = "pilot-before-funding", decided = "M6")`.
