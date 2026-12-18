# Crate Contract: `frob-tui`

Layer 7, Rank 3 — Decision plane — Tier Frontier (§32, `BD-300`, `TETHER-OWNERSHIP.md`; scope cap 6,000 lines of Rust including tests).

## Purpose

`frob-tui` is the deterministic terminal dashboard rendering layer for FrankenRobotics (`§32`). It transforms typed telemetry rows, gate status snapshots, and `GalaxyBrain` explanation cards (levels 0..=3) into bounded-width, pure-string terminal frames with content-addressed BLAKE3 digests (`D0`), strips all untrusted ANSI/CSI/OSC terminal escape sequences (`GATE-SAFE-02` hygiene), and unconditionally renders the `NoAuthorization` banner (`execution_authorized=false`, `hardware_safety_signoff=false`, `reality: no-claim`).

## Inputs

- `DashboardModel` carrying title, envelope class tag, gate status rows (`GateRow`), `GalaxyBrain` card text + explain level (`0..=3`), and viewport width (`>= 40` columns).

## Outputs

- `RenderedFrame` containing the deterministic line-wrapped ASCII/UTF-8 frame buffer, its `Blake3` content digest, sanitized byte counters, and embedded `frob_core::auth::NoAuthorization::VALUE` (`INV-SAFE-05`).

## Invariants

- **Deterministic frame rendering (`D0`):** Identical `DashboardModel` + width inputs produce bit-identical frames and `Blake3` digests across runs and hosts.
- **Terminal escape sanitization (`GATE-SAFE-02`):** Raw ESC (`0x1b`), CSI (`\x1b[...`), OSC (`\x1b]...`), and C0 control bytes (except printable ASCII / UTF-8 text) in untrusted titles, gate notes, or card bodies are stripped before rendering so untrusted telemetry can never inject terminal commands.
- **Mandatory `NoAuthorization` banner (`INV-SAFE-05`):** Every rendered frame includes an explicit `NO-AUTH (execution_authorized=false, hardware_safety_signoff=false)` header line.
- **Zero `frankentui` executor hazard (`N33c-09`):** Carries zero `ftui-runtime/asupersync-executor` dependency and zero `frob-cert` dependency (`L-9.cert-dependent`).
- **Workspace hygiene (L-1, L-6, L-7, L-11):** Layer 7, rank 3, decision plane; `#![forbid(unsafe_code)]`; zero stdout/stderr printing (`frob-tui` renders into `String` buffers; only the console-owning binary prints).

## Refusals

No crate-local refusal codes (`refusals = []`); viewport widths below 40 columns return `RenderError::ViewportTooNarrow`.

## Determinism class

`D0` (Integer/string pure rendering with bit-exact BLAKE3 frame digests).

## Evidence class of outputs

`Tested` (verified offline against deterministic frame parity, ANSI escape injection negative controls, and viewport bounds; carries `reality: no-claim`).

## Validity domain

- Viewport width in `40..=240` columns and arbitrary UTF-8 strings (untrusted inputs sanitized deterministically).

## Oracles

- `crates/frob-tui/tests/conformance.rs`: verifies `D0` double-render BLAKE3 parity, CSI/OSC escape sequence stripping, mandatory `NoAuthorization` banner visibility, and narrow-viewport rejection.

## Known gaps

- Interactive terminal event loop integration with `frankentui` (`default-features = false`, `runtime` + `native-backend`, excluding `asupersync-executor` per `registries/siblings.toml`) awaits `BD-300` / `FD-FTUI-01`.
