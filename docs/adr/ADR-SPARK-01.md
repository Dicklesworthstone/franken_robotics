# ADR-SPARK-01: GPU Annex Workspaces, Twelve Evidence Fields, and Permanent CPU Reference

## Status

unratified

*(Pending owner decision `OPEN-SPARK-1` in `N21c-34`. Until ratified, the fail-closed default is in force: every device result carries `evidence.device.exploratory = true` with `exploratory_reason = "OPEN-SPARK-1"`, no Performance or Parity claim may rest on a device result, and M2 exits in its no-GPU variant. The single authoritative status record is the `ADR-SPARK-01` row in `registries/decisions.toml`.)*

## Decision

1. GPU backends live in **annex workspaces** under `spark/` (`spark/frob-spark-cuda`, `spark/frob-spark-metal`), each with its own lockfile and a registry of unsafe FFI capsules (`registries/capsules.toml`) carrying a `SAFETY.md` for every capsule. Annexes build on the single workspace toolchain.
2. The core workspace remains `unsafe_code = "deny"` with Franken-only runtime dependencies and never depends on any GPU crate (`INV-SPARK-01`).
3. Binaries that link both the core workspace and a GPU annex are built from an `apps/` workspace.
4. Every device run emits a receipt carrying FrankenSim's twelve evidence fields unchanged, with FrankenRobotics' device fields recorded beside them (`INV-SPARK-02`).
5. A permanent CPU reference backend (`batch-cpu`) is maintained alongside every device backend.
6. **Adopted optimization-funding falsifier (FACT from FrankenSim doctrine, implemented by `N21a-27`):** Spark refuses a device optimization pilot when the top three kernels jointly account for less than 50% of end-to-end wall time, or when no candidate suitable after transfer and synchronization costs holds at least 15% of end-to-end wall time.

## Reason

FrankenRobotics carries an explicit owner mandate for CUDA (two RTX 4090 cards) and low-level Metal (Apple Silicon M5 Ultra), while the simulation suite's core doctrine forbids in-process foreign kernels and `unsafe` code in the Franken-only core. Annex workspaces isolate foreign FFI behind audited capsules while keeping the core verifiable and preserving the permanent CPU reference and twelve-field evidence contract.

## Alternatives rejected

- Adding a GPU crate directly into the core workspace (violates `unsafe_code = "deny"` and Franken-only core policy).
- Shipping no GPU backends (fails the owner mandate for CUDA and Metal acceleration).
- Supporting `wgpu` only (forfeits CUDA launch graphs, stream-ordered pools, and low-level Metal control required for parity).
- Wrapping an incumbent physics engine (violates Franken-only ownership and determinism requirements).

## Enforcement

- `INV-SPARK-01` (`cargo xtask check-deps`, `check-layers`, `check-unsafe`)
- `INV-SPARK-02` (device boundary schema and twelve-field evidence check)
- `GATE-SPARK-00` (shared-dialect admission and backend parity baseline)
- Status `unratified` until `OPEN-SPARK-1` is decided in `N21c-34`

## Governed beads

- `N21a-01` (Spark annex policy, capsule registry, `apps/` workspace, no-GPU-in-core plant)
- `N21a-02` (device results at the agent boundary, twelve evidence fields, exploratory label)
- `BD-014` (`KernelBackend` trait and companion seam types)
- `N21c-34` (owner decision `OPEN-SPARK-1` ratification packet and switch)
- `N21a-27` (M2 step profile and 50%/15% optimization-funding screen)

## Revisit when

- The project owner decides `OPEN-SPARK-1` (`N21c-34`: `ratified`, `ratified-amended`, or `declined`).
- An out-of-process device worker replaces in-process `apps/` linking via a ratified amendment.
- Core workspace unsafe/FFI policy is revised by owner decision.
