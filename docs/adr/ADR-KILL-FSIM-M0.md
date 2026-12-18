# ADR-KILL-FSIM-M0: Kill-Gate Assessment and Rolling Fallback Decision for `KILL-FSIM`

> Prepared under `BD-044` / `RCB-05` (`WP-84` Reality-Check Bridge) using live empirical evidence from `RCB-01` (`scripts/admission/fsim_candidate.py --solve-stack`) and `RCB-11` (`scripts/admission/canary_drift.py`). Strictly obeys `N40-03` schema and `AGENTS.md` honesty rules: no `exited` or `pass` status is claimed where upstream `FD-FSIM-*` / `FD-ASUP-01` obligations remain open.

## Metadata

- **Kill gate:** `KILL-FSIM`
- **Milestone:** `M0`
- **Reading:** `primary`
- **Scope (if `scope_kind` set):** `whole-row`
- **Date (ISO-8601 UTC):** `2026-12-18T08:15:00Z`
- **Recording session:** `sess-rcb05-m0-convergence-20261218`
- **Implementer sessions excluded:** `sess-frob-fsim-author, sess-frankensim-upstream`

## Trigger and Amendments Applied

- **Trigger as registered:** `INT-FSIM-01 cannot pass within two weeks of M0 effort, or its cold check exceeds the machine envelope, or upstream breakage exceeds 20% of working days in any four-week window (BET-04)`
- **Amendments applied (`[[amendment]]`):** `none`

## Measured Values and Receipts

| Read Gate / Check | Trigger Bound | Measured Value | Evidence / Artifact |
|---|---|---|---|
| `INT-FSIM-01` (unified path-dependency admission on nightly `T`) | Cold workspace check within E0 (`<= 16 GiB RAM, <= 8 cores, <= 1h`) and `0` conflicting sibling pins | **Blocked by upstream $H^1$ cohomology obstruction:** `asupersync` 3-way split across `frankensim`, `frankensqlite`, `fastmcp_rust`; `frankensim` local HEAD `08e9195c` classified `api-breaking` on `fs-mbd`/`fs-contact` (`canary_drift.py`: `on-pin=0, ff-ok=6, api-breaking=7, lock-conflicting=0, missing=1`) | `scripts/admission/fsim_candidate.py --solve-stack`, `scripts/admission/canary_drift.py` (`39e0c0d9`) |
| `INT-FSIM-18` (remote airlock boundary & worker isolation) | `frob-fsim --no-default-features --features mode-remote` compiles with zero volatile `fs-mbd`/`fs-contact` deps; worker binary excluded from root workspace | Root `Cargo.toml` excludes `"worker"`; `frob-fsim` `mode-remote` depends strictly on `frob-core`, `fs-blake3`, `fs-ga`; non-mutating canary passes (`rcb_canary_worker.sh` 11/11 PASS); compiled `worker/` binary (`BD-038`) remains open pending owner ratification | `crates/frob-fsim/Cargo.toml`, `scripts/e2e/rcb_canary_worker.sh` (`39e0c0d9`), `docs/adr/OWNER_DECISION_PACKET_WP84.md` (`34a2b48a`) |

## Outcome

- **Outcome:** `deferred` (provisional Track 1 airlock-readiness active; owner ratification of `DEC-01` in `docs/adr/OWNER_DECISION_PACKET_WP84.md` selects between completing unified `FD-FSIM` / `FD-ASUP-01` admission or formally firing `KILL-FSIM` onto Fallback (a))
- **If `deferred`:** Re-evaluated at `BD-044` final M0 exit once `DEC-01` is ratified and `FD-ASUP-01` / `FD-FSIM` upstream alignment completes or formally fires `KILL-FSIM`.
- **Fallback in force (if `fired`):** `(a) One pinned FrankenSim worker process per device exchanging whole jobs through the airlock traits. (b) Only if (a) fails INT-FSIM-18 or the pin can no longer be built: lift the minimal referee set with provenance headers and golden tests, and state lift-only`
- **Capability name carried from now on:** `dual-track referee airlock (in-process referee pending FD-FSIM/FD-ASUP-01; pinned worker-process fallback (a) ready under INT-FSIM-18)`

## Beads Re-Read

- `BD-009` (`frob-fsim` airlock): `stands on the airlock boundary` (`mode-inproc` and `mode-remote` features cleanly separated in `crates/frob-fsim/Cargo.toml`).
- `BD-038` (`worker/` pinned FrankenSim worker process): `ready for Track 2 execution` if `DEC-01` fires `KILL-FSIM` onto Fallback (a).
- `BD-044` (M0 exit review): `tracks this ADR` until `INT-FSIM-01` passes or `DEC-01` formally flips `outcome` to `fired` with a verified `INT-FSIM-18` worker receipt.
- `RCB-01` / `RCB-11`: `provide continuous non-mutating MaxSAT + canary proof` of upstream sibling drift without mutating any sibling checkout (`AGENTS.md` Rule 10).

## Downstream Changes

- **Gates becoming `killed` or `superseded`:** `none` while `outcome = "deferred"`; if `DEC-01` fires `KILL-FSIM`, `INT-FSIM-01` switches to `killed` and `INT-FSIM-18` carries M0/M1 referee verification under `[[fallback_exit]]` for `BET-04`.
- **Release cells withdrawn:** `none`.
- **Wording removed from README and reports:** None until `outcome` transitions from `deferred` to `fired`; README already accurately states `0/577` gates recorded pass and `Surface-Fast` vs `Airlock-Full` closure split.
- **Rolling re-read line (if `mode = "rolling"` and exit > `decided`):** Re-read at M1 exit (`RCB-07`) and whenever `canary_drift.py` observes upstream breakage > 20% over any 4-week window.
