# ADR-WM-01: Two-Track Airlock Architecture (Zero Python Linked in Core Rust)

- **Status:** Accepted
- **Date:** 2026-11-29
- **Owner:** `frob-worldmodel` (`UWM-01`, `WP-83`)
- **Cross-references:** `ADR-WS-09`, `NWM-REF` (`FROB-REF-513`, `FROB-REF-514`, `FROB-REF-515`), `AGENTS.md` Rule 4

## Context

External 1B-parameter video world models (starting with Nexar's Dec 2–3, 2026 Hugging Face open-weights release) ship with Python/PyTorch reference implementations and custom heads. Linking CPython or libtorch directly into FrankenRobotics core Rust crates violates §34.3 isolation, breaks offline reproducible Rust builds, and couples simulator determinism to Python runtime state. Waiting for a full native GPU port before auditing Nexar's model would miss the launch window by months.

## Decision

1. **Zero Python or C++ runtime linked into `crates/frob-worldmodel` or any core Cargo crate.**
2. **Track A (Airlocked Subprocess Worker, `frob.wm.ipc/1`):**
   - `frob_worldmodel::backend::WorldModelBackend` abstracts inference behind a pure Rust trait.
   - `SubprocessWorldModel` communicates with an isolated out-of-process worker script (`scripts/workers/nexar_wm_worker.py`) over length-prefixed canonical JSON (`frob.wm.ipc/1`) + `.npy` scratch arrays inside `${BIG_SCRATCH}`.
   - Enforces hard wall-time watchdog (`FROB-REF-513`), kills worker children cleanly on timeout/drop (Rule 4), verifies D2 repeat determinism (`FROB-REF-514`), and enforces frame-window completeness (`FROB-REF-515`).
3. **In-process `SyntheticMockWorldModel`:** Deterministic zero-Python, zero-network mock explicitly tagged `synthetic` for unit tests and offline CI.
4. **Track B (Native `FrankenTorch` Backend, `UWM-05`):** Swaps behind the exact same `WorldModelBackend` trait once upstream `FD-FT-02`/`FD-FT-03` device execution lands, verified against Track A as G2 parity oracle (`FROB-REF-517`).

## Consequences

- Launch-day readiness for Nexar's HF weights without polluting Cargo dependencies or sacrificing hermetic E0 safety.
