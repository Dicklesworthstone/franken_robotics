# ADR-GROUND-01: Ground Is File-In, File-Out; Never Commands or Reads a Device

- **ID:** `ADR-GROUND-01`
- **Status:** `accepted`
- **Governing bead:** `N30a-01`
- **First milestone:** `M1`
- **Plan references:** §30.3, §30.20, `INV-GROUND-07`, `NONGOAL-04`
- **Enforced-by:** `N30a-01, N30b-23`

## Decision

Ground is strictly file-in, file-out. `frob-ground` never opens a device, socket, bus, or child process, and never runs a live hardware-in-the-loop mode. File access goes exclusively through the chunk store and artifact reader.

## Reason

Scope and safety: a simulator's gates cannot depend on physical hardware the project does not own, and deployment-stack drivers violate NONGOAL-04.

## Alternative excluded

A live bench / hardware-in-the-loop mode inside `frob-ground`.

## Enforced by

- `N30a-01` (`xtask check-deps` rules `INV-GROUND-07.io-crate` against `registries/deny/ground-io.toml` and `INV-GROUND-07.io-source` forbidding `std::net`, `std::os::unix::net`, and `std::process::Command`; verified by `crates/xtask/tests/ground_firewall.rs` and `scripts/e2e/ground_firewall.sh`).
- `N30b-23` (full `INV-GROUND-01`..`-07` invariant battery adding `extern "C"` source check).
