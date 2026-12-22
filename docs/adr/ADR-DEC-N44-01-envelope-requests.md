# ADR-DEC-N44-01: Consolidated Work-Package Compute Envelope Requests (`R1..R11`, Reserved `R12..R28`, `R29+`)

- **ID:** `ADR-DEC-N44-01`
- **Status:** `accepted (2026-12-21)`
- **Governing bead:** `N44-01` (`frob-n44-01-57mp`)
- **Downstream impact:** 2,461 open beads
- **First milestone:** `M0`
- **Plan references:** `OPEN-SPARK-2` (`N21c-35`), `RISK-10`, `AGENTS.md` Rules 4–5, `KNOWN_DRIFTS.md` C14, `registries/compute_envelope.toml`

## Context & Verified Ground Truth

1. All above-E0 compute needs across work packages must appear in one consolidated owner-visible ledger (`registries/compute_envelope.toml`, schema `frob.compute_envelope/1`), each with a hard ceiling and an explicit `not_approved_fallback` so refusal is always a valid recorded outcome rather than a hidden stall.
2. Round-4 review notes on `N44-01` identified six mandatory alignments incorporated into this packet:
   - `R1` (`gate:GATE-SPARK-03`, `gate:GATE-SPARK-21`, `gate:GATE-SPARK-22`) explicitly covers batch-cpu parity rows 13–14 (24 cores on M5 Ultra, `BD-217`).
   - `R2` (`gate:GATE-SPARK-20`, E1 12 device-hours) notes `BD-199`'s 9.8 device-hour baseline budget and protects post-pass levers (`rejected(budget)` if exhausted).
   - `R6` covers ONLY the rank-agreement pilot (`OPEN-PROG-4`, `N41-08`), dropping `GATE-TENFOLD-06`/partial gate (moved to dedicated row `R31`, `N39b-29`); `R9` (`campaign:tenfold-M7-tournament`) is governed by `N39b-29` (`OPEN-TENFOLD-4`).
   - `R22` explicitly names arm 3's limited adaptation for `gate:GATE-AUGUR-23`.
   - New requests take **`R29` onward** (`R12..R28` remain reserved per `N21c-35`): `R29` for `gate:GATE-HAB-02` (E1, `<= 2 h/batch`, `N19a-45`/`N19a-26`), `R30` for `N20b-25` & `N20b-37` (`gate:GATE-SENS-17`), and `R31` for `campaign:tenfold-M3-partial` (`N39b-29`).

## Recommended Decision

**Stage the consolidated `[[request]]` rows in `registries/compute_envelope.toml` with `status = "requested"` (fail-closed) and ratify M0/M1-critical rows (`R1`, `R2`, `R11`) individually as hardware lanes open:**

| Row ID | Class | Admits Scope(s) | Ceiling | Not-Approved Fallback |
|---|---|---|---|---|
| `R1` | `E1` | `gate:GATE-SPARK-03`, `gate:GATE-SPARK-21`, `gate:GATE-SPARK-22` (incl. batch-cpu rows 13–14) | 24 cores, 2 devices, 2 h/run, 12 dev-h | Record E0 single-device / 8-core subset (`not-run` for 2-card / 24-core rows) |
| `R2` | `E1` | `gate:GATE-SPARK-20` | 2 devices, 2 h/run, 12 dev-h | E0 single-card weak scaling; ledger unaffordable levers `rejected(budget)` |
| `R11` | `E1` | `gate:GATE-SPARK-07` (two-card hardware fingerprint at M0) | 2 devices, 1 h/run, 2 dev-h | Single-card E0 fingerprint (`device-0` only; 2-card row `not-run`) |
| `R29` | `E1` | `gate:GATE-HAB-02` (`N19a-45`, `N19a-26`) | 24 cores, 2 h/batch, 12 dev-h | Per-archetype E0 batch (`not-run` for combined 7,000-compile target) |
| `R30` | `E2` | `gate:GATE-SENS-17` (`N20b-25`, `N20b-37`) | 2 devices, 2 h/run, 48 dev-h | Single-device E0 reduced-horizon smoke (`gate: not-run`) |
| `R31` | `E2` | `campaign:tenfold-M3-partial` (`N39b-29`) | 2 devices, 2 h/run, 48 dev-h | Defer M3 partial tournament until E2 approved |

## Fail-Closed Interim Posture (Until Owner Ratification)

All rows remain `status = "requested"` with `approved_by = ""` and `date = ""`; `scripts/lib/envelope.sh` (`frob_envelope_run`) refuses any above-E0 run citing them until the owner explicitly flips `status = "approved"` with written `approved_by`, `date`, `decision`, and `expires`.

## Alternatives Excluded

- **Approving rows inside individual chapter beads:** Fragments total device-hour accounting (`RISK-10`).
- **Pre-stamping `status = "approved"` without owner sign-off:** Violates `AGENTS.md` Rules 4–5.

## Enforced by

- `scripts/lib/envelope.sh` + `scripts/lib/tests/envelope_test.sh` (`approval_row_requested_refuses`, `approval_class_still_proposed_refuses`).
- `tools/oracle/decision_packet.py` (`audit_compute_envelope_and_c14`).

## Revisit when

- Owner ratifies `R1`/`R2`/`R11` for M0/M1 hardware parity runs, or any reserved `R12..R28` row files its estimate.

## Ratification (2026-12-21)

**The consolidated ledger, its row numbering and the fallbacks are accepted. Every request row stays `requested`.** The project owner delegated the open reality-check decisions to the session `AmberForest` on 2026-12-21.

Approving a row spends the owner's machines, so it stays with the owner. M0 and M1 go ahead on the `E0` fallbacks in the table.
