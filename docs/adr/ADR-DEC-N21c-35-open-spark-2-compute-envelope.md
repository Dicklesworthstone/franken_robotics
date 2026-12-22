# ADR-DEC-N21c-35: Compute Envelope Classes E0–E3 & Convention 14 Enforcement (`OPEN-SPARK-2`)

- **ID:** `ADR-DEC-N21c-35`
- **Status:** `accepted (2026-12-21)`
- **Governing bead:** `N21c-35` (`frob-n21c-35-03kr`)
- **Open question:** `OPEN-SPARK-2` (blocks `GATE-SPARK-03`, `GATE-SPARK-04`, `GATE-SPARK-20`, `GATE-SPARK-21`)
- **Downstream impact:** 2,555 open beads
- **First milestone:** `M0`
- **Plan references:** `AGENTS.md` Rules 4–5, `KNOWN_DRIFTS.md` Convention 14, `N36-20`, `N44-01`, `registries/compute_envelope.toml`

## Context & Verified Ground Truth

1. `AGENTS.md` Rules 4–5 enforce the fail-closed default class **E0** (`<= 16 GiB RAM`, `<= 8 cores`, `<= 1 hour wall`, `<= 1 device`) across all shared machines unless explicit written owner approval is recorded in `registries/compute_envelope.toml` (`schema = "frob.compute_envelope/1"`).
2. Performance parity gates (`GATE-SPARK-03/04/20/21` — 24-core batch-cpu throughput, 2x RTX 4090 scaling on `trj`, world bank >16 GiB) and multi-arm campaigns mathematically exceed E0.
3. Per `KNOWN_DRIFTS.md` Convention 14, refusal precedence is strictly `FROB-REF-704` (campaign missing approved envelope) -> `FROB-REF-761` (demand above class/scope limit or `--envelope-scope` contradicting launcher token) -> `FROB-REF-701` (session budget), with common run input `--envelope-scope <gate:...|campaign:...|pretrain:...>`.

## Recommended Decision

**Ratify the four-class envelope table in `registries/compute_envelope.toml` while keeping `in_force = "E0"` for all unapproved/adhoc scopes:**

| Class | Scope | Limits (ceiling) | Approval Mode |
|---|---|---|---|
| `E0` | Default / `adhoc` | `16 GiB`, `8 cores`, `3600 s`, `1 device` | Approved unconditionally (`state = "approved"`) |
| `E1` | Named gate measurement | `64 GiB`, `24 cores`, `7200 s/run`, `2 devices`, `12 device-hours/gate` | Per-row owner approval in `[[request]]` |
| `E2` | Named design campaign | `64 GiB`, `24 cores`, `7200 s/run`, `2 devices`, `48 device-hours` | Per-row owner approval in `[[request]]` |
| `E3` | Family policy pretraining | `128 GiB`, `24 cores`, `14400 s/run`, `2 devices`, `500 device-hours` | Per-run approval with written ceiling & kill rule |

- Per-package request rows (`R1..R11`, reserved `R12..R28`, new requests `R29+`) are governed exclusively by `N44-01` (`docs/adr/ADR-DEC-N44-01-envelope-requests.md`) in `registries/compute_envelope.toml`.
- Scope resolution order: `(1) launcher token (frob-launch)` -> `(2) cited --envelope-scope` -> `(3) verb-derived scope` -> `(4) adhoc (E0)`.

## Fail-Closed Interim Posture (Until Owner Ratification)

`in_force = "E0"`, `[class.E1..E3]` remain `state = "proposed"`, and all above-E0 `[[request]]` rows remain `status = "requested"`. `frob_envelope_run` and `N36-20` refuse any unapproved above-E0 run with `FROB-REF-704` / `FROB-REF-761`; M0/M1/M2 E0-sized fallbacks run cleanly.

## Alternatives Excluded

- **Raise default E0 above 16 GiB / 8 cores / 1 device:** Starves concurrent agents and sibling projects on shared hosts.
- **Blanket approval of all E1–E3 work:** Defeats per-scope device-hour ceilings and kill rules.

## Enforced by

- `scripts/lib/envelope.sh` + `scripts/lib/tests/envelope_test.sh` (fail-closed refusal for `proposed` classes and `requested` rows).
- `N36-20` (`frob-verbs` device-hour meter & C14 refusal ordering `704 -> 761 -> 701`).

## Revisit when

- Host hardware fleet changes or a cumulative E2/E3 campaign exceeds 80% of its ratified ceiling.

## Ratification (2026-12-21)

**The four classes, their ceilings and the scope rule are accepted. No compute above `E0` is approved.** The project owner delegated the open reality-check decisions to the session `AmberForest` on 2026-12-21.

`in_force = "E0"` stays, and every run above it still needs its own row approved by the owner in writing before it starts (`AGENTS.md`, rules 4 and 5). The delegated session did not use its mandate to approve any.
