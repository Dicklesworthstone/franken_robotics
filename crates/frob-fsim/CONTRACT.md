# Contract: `frob-fsim`

## Purpose

`frob-fsim` is the Layer 0 (rank 2, Solid tier, 20 kLOC cap) airlock crate
confining FrankenSim's volatile path dependencies behind FrankenRobotics-owned
traits, a static feature-group registry, and structured `FROB-REF-790` refusals
(`ADR-SUITE-01`, `INV-SUITE-01`, `BD-006`, `N33a-11`, gate `INT-FSIM-01`).

- **Pinned FrankenSim revision (`franken-stack.lock`):** `a6633996dbf760bef8ff164f0538180fd8b51eb8`
- **Admitted `INT-FSIM-01` core smoke crates (`BD-006`, `default-features = false`):**
  `fs-contact`, `fs-ga`, `fs-mbd`, `fs-query`, `fs-time` (none requires extra Cargo features).
- **Ten airlock feature groups** (plus the M1 `optimize-race` sub-feature per
  `N33a-11` Review Note 1, and test-only `fs-ir` inside `harness` per Review Note 2):

| Feature | Default | Traits exposed | FrankenSim crates behind it | Allowed consumers | Gate |
|---|---|---|---|---|---|
| `referee` | on | `RefereeDynamics`, `RefereeContact`, `Integrator`, `PortSystem` | `fs-mbd`, `fs-mbd-material`, `fs-contact`, `fs-tribo`, `fs-time`, `fs-motion`, `fs-ports`, `fs-runtime`, `fs-system` | `frob-model`, `frob-dyn`, `frob-contact`, `frob-analyze`, `frob-verbs`, `frob-conformance` | `INT-FSIM-01` |
| `geometry` | on | `GeometryKernel`, `SceneQuery`, `MeshExchange` | `fs-query`, `fs-geom`, `fs-rep-sdf`, `fs-rep-mesh`, `fs-rep-frep`, `fs-scene`, `fs-topo`, `fs-io` | `frob-contact`, `frob-scene`, `frob-foundry`, `frob-conformance` | `INT-FSIM-01` |
| `ledger` | on | `Ledger`, `Session`, `Recompute` | `fs-ledger`, `fs-session`, `fs-package`, `fs-recompute` | `frob-chronicle`, `frob-verbs` | `INT-FSQL-01` |
| `optimize` | off | `Optimizer`, `Archive`, `Racing` | `fs-dfo`, `fs-bo`, `fs-ascent`, `fs-archive`, `fs-opt`, `fs-sos`, `fs-race`, `fs-eproc`, `fs-tropical`, `fs-symmetry` | `frob-opt`, `frob-arena`, `frob-dyn`, `frob-mission`, `frob-analyze`, `frob-nemesis` | `INT-FSIM-14` |
| `optimize-race` | off (sub-feature of `optimize`) | `Racing` | `fs-race`, `fs-eproc` | `frob-opt`, `frob-arena`, `frob-dyn`, `frob-mission`, `frob-analyze`, `frob-nemesis` | `INT-FSIM-14` |
| `stats` | off | `Uncertainty`, `ValueOfInformation`, `Surrogate`, `Assimilation` | `fs-uq`, `fs-voi`, `fs-surrogate`, `fs-assimilate`, `fs-robust`, `fs-regime` | `frob-nemesis`, `frob-arena`, `frob-ground`, `frob-opt`, `frob-mission`, `frob-dyn` | `INT-FSIM-14` |
| `spectral` | off | `Spectral` | `fs-spectral` | `frob-gait`, `frob-lifecycle` | `INT-FSIM-13` |
| `actuation` | off | `Magnetics`, `ThermalNetwork`, `CurrentLoop`, `PortHamiltonian` | `fs-em`, `fs-thermal`, `fs-control`, `fs-phs`, `fs-matdb` | `frob-actuate` | `INT-FSIM-09` |
| `structure` | off | `StructuralOpt`, `ToleranceAllocation`, `AsBuilt`, `FabricationRules` | `fs-solid`, `fs-topopt`, `fs-topols`, `fs-toleralloc`, `fs-asbuilt`, `fs-geocon`, `fs-fab`, `fs-adjoint` | `frob-foundry`, `frob-ground` | `INT-FSIM-15` |
| `multiphysics` | off (gated M6 bridge) | `FluidIsland`, `CoupledIsland` | `fs-lbm`, `fs-couple` | `frob-scene` (evaluation tier only) | `INT-FSIM-17` |
| `harness` | off (dev-only) | none (test/oracle support) | `fs-roofline`, `fs-detaudit`, `fs-propcheck`, `fs-render`, `fs-la` (oracle only), `fs-ir` (test only) | dev-dependencies of `frob-fsim` and `frob-conformance` | `INT-FSIM-01` |

Non-group features declared in `Cargo.toml` and excluded from `Group`, `BUILT_WITH`, and `contract.toml`:
`mode-inproc`, `mode-remote` (enables no group), `conformance = ["mode-inproc"]` (off by default,
enabling `frob_fsim::conformance` for `frob-conformance` only), and `planted = ["conformance"]` (deliberate
defects for negative controls, refused in release builds).

## Inputs

- The engine-independent rigid body and component data live in `frob_core::model` (RC2-10) and are re-exported here as `model`. `RefereeScene::from_model` loads them. Their MJCF export carries explicit link inertias, a named payload mount, and collision geometry with no priority override. With `referee`, `scene::document::Source` resolves relative XML includes through a caller-supplied reader. It loads external meshes by supplied bytes, reports fixed surroundings, and excludes them when a world is supplied.

- Slice of required runtime groups `&[Group]` passed to `require(...)`.
- Compile-time Cargo feature flags (`default`, per-group features, `optimize-race`, `mode-inproc`, `mode-remote`, `conformance`, `planted`).
- Compile-time build-identity environment (`FRANKENSIM_DEPGRAPH_RECEIPT` or `FRANKENSIM_DEPGRAPH_SALT`).
- Trivial analytic inputs supplied internally by the `INT-FSIM-01` smoke entry points.
- `referee::scene`: the text of an MJCF or URDF file, the friction cone, one control value per control input and an exact rational step.
- `referee::batch` accepts distinct design and world addresses and a loader. Each of 1 to 8 CPU workers loads, steps and drops one scene at a time. D2 applies to the stepped states. A failed world retains its address, status, first bad tick and last good state digest.

## Outputs

- `Source::inspect` reports moving geometry, import losses and a guessed table of driven contacts within 5 mm of the lowest moving shape in the inspected pose. A passive roller under an actuated joint is marked `not covered`. A chain of contacting foot links contributes one foot.

- `BUILT_WITH: &[Group]`: compile-time compiled-in runtime group slice (identical in debug and release for the same feature set).
- `GROUP_REGISTRY: &[GroupDescriptor]`: static metadata mirroring `crates/frob-fsim/contract.toml`.
- `Result<(), Refusal>` from `require(...)` and `Result<(), GroupAbsent>` from disabled group stub constructors.
- `BuildIdentity` and `CrateSmokeResult` from the `BD-006` admission entry points.
- `referee::scene::RefereeScene` (`RC2-01`, `ADR-WS-12`): contacts with forces, link poses, energy terms of each step, a state digest, checkpoints, and a list of everything the import changed or left out.

## Invariants

- **Airlock confinement (`INV-SUITE-01`, rule `L-2`):** No volatile FrankenSim crate or type is publicly re-exported or named in any public signature of `frob-fsim`.
- **Single data authority:** `crates/frob-fsim/contract.toml` `[features.*]` and `GROUP_REGISTRY` match `Cargo.toml` `[features]` (excluding `default`, `mode-inproc`, `mode-remote`, `conformance`, and `planted`).
- **In-process implication:** Every group feature (and `optimize-race`) implies `mode-inproc`; `mode-remote` enables no group; `conformance` implies only `mode-inproc` and is enabled by no manifest outside `frob-conformance`.
- **Zero-cost refusal before work:** `require` checks `BUILT_WITH` in declared order and returns `FROB-REF-790` on the first absent group without charging any budget.
- **Disabled stubs are pure:** Every disabled group's stub constructors return `Err(GroupAbsent { group })` and reference zero `fs-*` crates.
- **Fail-closed build identity (`BD-006`, `N33a-08`):** `frob-fsim` has no `build.rs` and never synthesizes a fallback `FRANKENSIM_DEPGRAPH_SALT` or `FRANKENSIM_DEPGRAPH_RECEIPT`.
- **No contact is lost silently (`RC2-01`):** when the engine skips a pair of shapes it cannot collide, `RefereeScene::step` refuses, and keeps refusing until `restore`. Contact points the engine merges are counted.
- **The friction cone is stated, never defaulted (`RC2-01`):** overriding the cone of a file is reported as an import note.
- **No `unsafe`, no library stdout/stderr (`L-7`):** `#![forbid(unsafe_code)]` is enforced at crate root and library code prints nothing.

## Refusals

- `FROB-REF-790` (`foundation-group-absent`, exit class 5, `retry: after-change`): raised by `require` (and via `GroupAbsent::into_refusal`) when a requested airlock group is not compiled into this binary. Carries `pointer = "foundation/<group>/compiled"`, `observed` = `BUILT_WITH`, `required` = missing group name. Ranked repairs live in `registries/refusals.toml` (`N33-REF`) and are attached by the verb envelope builder (`N33c-32`).
- `FROB-REF-791`, `FROB-REF-792` and `FROB-REF-802`: sent by the referee worker, see below (`N33c-12`). `FROB-REF-791` also comes from the supervisor (`N33c-13`).

## Determinism class

- Metadata, group registry, `BUILT_WITH`, `require`, stub constructors, and `INT-FSIM-01` smokes: `D0` (bit-identical across runs and identical between debug and release for the same feature set).
- Per-group adapter determinism claims (populated by downstream adapter beads):
  - `referee`, `geometry`, `actuation`, `structure`, `multiphysics`, `spectral`: same-platform determinism (`D1`/`D2` per upstream FrankenSim platform `sqrt`/trig contracts).
  - `ledger`: `D0` for content-addressed artifact/session digests and recompute graph invalidation.
  - `optimize`, `optimize-race`, `stats`: deterministic given explicit addressed random streams (`N35-22`).

## Evidence class of outputs

- `Tested` for the `INT-FSIM-01` out-of-tree closure type-check and link claim (`BD-006`) and for the `N33a-11` group-registry / stub / `FROB-REF-790` invariants.
- Downstream adapter outputs carry the evidence class conferred by FrankenSim's own contracts and their respective admission records (never inherited; an adapter body lands only with its covering gate record).

## Validity domain

- Applies strictly to the pinned FrankenSim checkout at `../frankensim` under the workspace toolchain declared in `rust-toolchain.toml` and the three repeated root settings in `Cargo.toml` and `.cargo/config.toml`.
- Re-read FrankenSim group closure sizes (2026-11-24): default (`referee` + `geometry` + `ledger`) = 67 FrankenSim crates (2.12M lib lines); `mode-inproc` alone = 0 volatile `fs-*` crates; `spectral` = 14 crates (no `fs-lbm`); `optimize-race` = 8 crates; `optimize` = 42 crates; `stats` = 42 crates; `actuation` = 43 crates; `structure` = 61 crates; `multiphysics` = 68 crates (4.19M lib lines).
- Deliberately excluded FrankenSim crates: `fs-conform`, `fs-truss`, `fs-g1-train` (not admitted), `fs-checker`, `fs-tilelang`, `fs-soa` (pattern only).

## Oracles

- Testing conventions and evidence discipline: `docs/testing/CONVENTIONS.md`.
- `crates/frob-fsim/tests/groups.rs`: verifies `BUILT_WITH` across default, no-group (`mode-inproc`), and optional-group builds, `FROB-REF-790` fields and exit class 5 against `registries/refusals.toml`, disabled stub `GroupAbsent` returns, manifest-vs-`contract.toml` parity, `conformance` isolation (including planted `frob-verbs` fixture), public-API volatile-type scan, and `multiphysics` non-default check.
- `crates/frob-fsim/tests/public_api.rs` (`N33c-29`): reads rustdoc's JSON of the default build and names every public item that mentions a volatile FrankenSim crate. The scanner is tested on two small crates; `scripts/e2e/suite_deps_rules.sh` runs it on this crate, unedited and with a planted re-export.
- `crates/frob-fsim/tests/fixtures/frob_dyn_enables_structure/Cargo.toml`: planted negative-control fixture shipped here for `N33c-29`'s `airlock_fixture_frob_dyn_structure_refused` check-deps test (Review Note 3).
- `crates/frob-fsim/tests/scene_contact.rs`: `RefereeScene` against closed forms (weight on a plane, holding and sliding on a slope, sliding distance in three directions), a standing quadruped from MJCF and URDF, a standing G1, restart from a checkpoint to the same bits, and refusals. Each physical check has a control with its cause removed.
- `crates/frob-fsim/tests/admission_int_fsim_01.rs`: five-crate analytic smokes, build-identity check, `asupersync` count, and closure-count guard.
- `crates/frob-fsim/src/job/tests.rs` (`N33c-10`): every frame kind there and back, damaged frames, the partition, and fixture frames against hashes computed outside this crate. `scripts/e2e/fsim_job_protocol.sh` runs them in both build modes and in release.
- `crates/frob-fsim/src/rollout/tests.rs` and `crates/frob-fsim/tests/worker.rs` (`N33c-12`): rollouts against the step of `RefereeDynamics`, free fall and a landing ball, and the real worker process against the rollout in this process, killed, cancelled, resumed and abandoned. `scripts/e2e/fsim_worker.sh` adds the builds and a worker of another stack.
- `crates/frob-fsim/src/remote/supervisor/tests.rs` (`N33c-13`): each refusal, deaths, stalls and stops with real processes. `scripts/e2e/fsim_worker_supervision.sh` adds the tests that need the real worker.
- `crates/frob-fsim/tests/ledger_forced_kill.rs`, `crates/frob-fsim/src/ledger/tests.rs`, `tests/admission/recompute_int_fsql_01_chain.py`, and `tests/admission/int_fsql_01_input.json`: `BD-009` / `INT-FSQL-01` unit suite, 100-seed forced-kill harness (including 10 recovery kills), two negative controls (`--plant split-writer`, `--plant row-swap`), and independent BLAKE3 reference verifier.

## Known gaps

- Remaining adapter bodies for other groups land only with their owning admission beads (`N33a-14..19`, `N33a-30..31`, `N33b-11..16`); `referee` (`BD-007`) and `ledger` v0 (`BD-009`) landed.
- The worker reports every refusal of the engine as `FROB-REF-792`; `N33a-13` adds the codes for capacity and indeterminate contact, and the conversion in process; `mode-remote` client and mutually-exclusive mode compile guards land in `N33c-11`.
- Verb-level `needs_groups` checking, `admitted` status, and ranked-repair envelope attachment land in `N33c-32`; `check-deps` airlock consumer allow-lists land in `N34-03` / `N33b-09` / `N33c-29`.

## Ledger adapter (`ledger` group, `BD-009`, `INT-FSQL-01`)

- **Durability configuration at the pin (`fs-ledger` over FrankenSQLite `0.6.0`, `FD-FSQL` pin `e4d0f499f56de08c4c65c1a53b13ffe33ea69612`):**
  `PRAGMA journal_mode=WAL`, `PRAGMA synchronous=FULL`, `PRAGMA foreign_keys=ON`,
  and engine `PRAGMA busy_timeout=5000` (read directly from `fs-ledger` at the pinned
  revision and surfaced via `Ledger::durability_config()`). Core `Cargo.lock` resolves
  a single `asupersync 0.7.0` package with `ledger` enabled.
- **Durability scope (process death vs. power loss):** The `INT-FSQL-01` forced-kill
  harness (`SIGKILL` across 100 deterministic seeds, including 10 kills during recovery)
  proves process-crash atomicity and durability against OS process termination. Power-loss
  durability depends on platform full-sync semantics (e.g., macOS `F_FULLFSYNC` vs. plain
  `fsync`) and storage hardware; M0 records the sync level in force and makes no
  power-loss claim.
- **Recovery behaviour (`RecoveryReport`):** Opening a ledger inspects the SQLite main
  header and active WAL sidecar read-only before opening the engine, classifying on-disk
  state as `Clean`, `RolledBackIncompleteTxn`, or `ReplayedLog`. Open after an unclean
  stop either rolls back an incomplete transaction or replays complete committed WAL
  frames; it never exposes part of a transaction. Opening a ledger whose stored
  `SchemaVersion` is newer than the binary's is refused read-only (`LedgerRefusalKind::NewerSchema`)
  without writing to durable files. Every upstream engine error is translated into a
  typed `LedgerRefusal` carrying `upstream_reason`; corruption (`LedgerRefusalKind::Integrity`)
  and schema-mismatch refusals are never retryable.
- **Single-writer rule:** One writer at a time is deliberate at M0 (FrankenSQLite's
  concurrent-writer mode is not relied on). `Ledger::begin(&mut self)` enforces single
  active transaction per handle at compile time, while cross-handle and cross-process
  writers synchronize on an advisory writer lock (`<db>.frob-writer.lock`, released by
  the kernel automatically on `SIGKILL`) bounded by `OpenOptions::busy_timeout`; a
  contending writer receives retryable `LedgerRefusalKind::Busy` rather than hanging
  or deadlocking.
- **M0 tables and integrity check:** Closed M0 table set `meta`, `run`, `episode`
  (`TableId`), storing caller-owned canonical byte rows via content-addressed BLAKE3
  artifacts and monotone 64-bit `CommitSeq` (rendered as a decimal string in JSON views).
  `Ledger::integrity_check()` validates the SQLite 100-byte header, active WAL cumulative
  frame checksums (including pre-open corruption on committed transactions), underlying
  referential lint, BLAKE3 payload hashes, and M0 control records.
- **Declared JSON-lines fallback (`JsonlFallbackLedger`):** Pre-named fallback implementing
  the same `Ledger` / `LedgerTxn` trait (`one canonical record per line` with a per-line
  BLAKE3 checksum, discarding a truncated final line on open; queries scan). Declared at
  M0 and built only if `INT-FSQL-01` fails.
- **Test-helper binary:** `ledger_kill_probe` is registered strictly as a dev `[[test]]`
  target (`tests/ledger_kill_probe/main.rs`, `harness = false`, `required-features = ["ledger"]`)
  and ships in no product binary.

## `RefereeDynamics` (`BD-007`, feature `referee`)

In-process adapter `frob_fsim::referee::InProcRefereeDynamics` over FrankenSim's `fs_mbd::articulated` (compiled strictly under `#[cfg(feature = "referee")]`; zero volatile FrankenSim types in any public signature).

- **Inputs:**
  - `catalog_model(CatalogRobot)`: v0 supports `CatalogRobot::G1` (Unitree G1 mode-11 29-DoF reduced catalog humanoid, 30 retained links, `nq = 36`, `nv = 35`, `actuators = 29`, total mass `31.96314202` kg).
  - `forward_dynamics(model, state, tau)` and `step_free(model, state, tau, h)`: `RefereeState { q: Vec<f64>, v: Vec<f64> }` (base world position `[x, y, z]` in `m`, base unit quaternion `[w, x, y, z]`, tree-order joint positions in `rad`/`m`; body-frame base angular velocity in `rad/s`, body-frame base linear velocity in `m/s`, tree-order joint velocities in `rad/s`/`m/s`), actuator torques `tau: &[f64]` in `N·m`/`N` (`len == actuators`), and strictly positive exact rational timestep `h: Rational` (converted to `f64` as `(h.num() as f64) / (h.den() as f64)`; standard M0 rollout step `1/480` s = `1.0 / 480.0`), under standard world gravity `[0, 0, -9.80665]` `m/s^2` and zero external body wrenches.
- **Outputs:**
  - `catalog_model`: opaque airlock-owned `RefereeModel` handle.
  - `reference_state`: stationary identity-base neutral-joint `RefereeState`.
  - `forward_dynamics`: generalized accelerations `Vec<f64>` (`len == nv`: body-frame base angular/linear acceleration followed by joint accelerations).
  - `step_free`: contact-free next `RefereeState` advanced by one Lie-midpoint step of duration `h`.
  - `describe`: `ModelFacts` reporting `links`, `nq`, `nv`, `actuators`, `mass_kg`, and self-describing `CoordLayout` read dynamically from FrankenSim at the pin.
  - Canonical digest (`frob_fsim::referee::digest`, depending only on `std` + bedrock `fs-blake3`): 32-byte BLAKE3 rendered as 64 lower-case hex digits over `b"frob.referee-state/1\0"`, `(links, nq, nv)` as `u32` LE, `q` then `v` as IEEE-754 `f64::to_bits().to_le_bytes()` (`-0.0` distinct from `+0.0`), and payload tag `0x00` (plain state / rollout) or `0x01` + `qdd` (forward dynamics).
- **Refusals:**
  - Typed `RefereeRefusal` with machine-readable `RefereeRefusalKind`:
    - `NonFinite { field, index }`: refuses any `NaN`, `+inf`, or `-inf` in `q`, `v`, or `tau` **before** calling FrankenSim.
    - `LengthMismatch { field, expected, actual }`: refuses wrong `q` (`!= nq`), `v` (`!= nv`), or `tau` (`!= actuators`) lengths **before** calling FrankenSim, naming both expected and supplied lengths in `reason`.
    - `InvalidStep`: refuses zero or non-finite rational step durations **before** calling FrankenSim.
    - `Upstream`: converts every upstream FrankenSim error into a typed refusal preserving the upstream reason text; never retries with weakened inputs.
  - When compiled without feature `referee`, `new_referee_dynamics()` returns `Err(GroupAbsent { group: Group::Referee })` (`FROB-REF-790`).
- **Determinism class:**
  - Same-platform, same-binary bit equality only (`D1`/`D2` per upstream FrankenSim platform square-root/trig contracts; cross-platform and debug-vs-release equality are not claimed for the referee). The canonical digest encoding itself is `D0`.
- **Evidence class of outputs:**
  - `Tested` (v0 outputs verified against the pinned in-tree FrankenSim oracle capture for `INT-FSIM-01`).
- **Validity domain:**
  - Contact-free articulated tree kinematics and free-floating dynamics over FrankenSim's supported joint classes: **fixed, revolute, prismatic, and helical** joints, evaluated strictly at the pinned FrankenSim revision (`franken-stack.lock`, `FD-FSIM.git_rev`). The G1 catalog model is a 30-link reduced profile (`31.96314202` kg; four welded links totaling `1.377` kg omitted relative to the 38-link `33.34014202` kg import-parity reference) and is never used as an import-parity reference.
- **Oracle:**
  - In-tree FrankenSim oracle probe (`crates/frob-fsim/intree-probe/`, driven by `tools/oracle/fsim_g1_digest.sh`), executed inside a read-only `git archive` export of FrankenSim at the pinned commit under FrankenSim's own toolchain and `.cargo/config.toml`, hashing with the byte-identical `crates/frob-fsim/src/referee/digest.rs` source.
  - Checked-in authenticated fixture `tests/fixtures/oracle/fsim/g1_fd_digest.toml` plus append-only capture log `tests/fixtures/oracle/fsim/g1_fd_digest.capture.log` (bound via `capture_log_blake3`, `digest_source_blake3`, `rustc -vV`, `fd_digest`, and `rollout_2s_digest`), verified by `crates/frob-fsim/tests/referee.rs` (including ULP, torque, and four planted capture-record negative controls).
- **Known gaps:**
  - **No contact** (`RefereeContact` lands in `N33a-14`).
  - **No adjoints / automatic differentiation** (plain `f64` only, not generic over a differentiation scalar; no articulated adjoints).
  - **`f64` only** and single-world unbatched execution; the underlying Lie-midpoint integrator is neither energy-exact nor variational/symplectic.
  - Full `FROB-REF-792` upstream refusal mapping lands in `N33a-13`; compiled design lowering lands in `BD-061`; worker-process remote serving lands in `BD-038`/`N33c-11`.

## Job protocol (`N33c-10`, `ADR-SUITE-02`)

`frob_fsim::job` is what the core and a referee worker process say to each other in mode `remote`. It is the
same in both build modes and names no FrankenSim type. The unit is a whole rollout; there is no call per tick.

One frame is the payload length (`u32` LE), a kind byte and the payload. The payload is the header length
(`u32` LE), a canonical JSON header and the binary blocks in header order, at most 1 GiB together. A header
refers to a block by its length and BLAKE3, holds no fractions, and writes whole numbers above 2^53 - 1 as
decimal strings.

| Kind | Frame | Direction | Header members (`*` refers to a block) |
|---|---|---|---|
| 1 | `hello` | worker to client, first and once | `features` (`capacities`, `groups`), `pid`, `protocol`, `receipt_class`, `stack_receipt` |
| 2 | `job` | client to worker | `cadence`, `control*`, `horizon`, `initial_states*`, `job_hash`, `model*`, `outputs`, `scene*`, `seeds`, `stack_receipt` |
| 3 | `chunk` | worker to client | `columns*`, `digest`, `events*`, `final`, `first_step`, `index`, `job_hash`, `last_step` |
| 4 | `refuse` | worker to client | `code`, `job_hash`, `upstream_reason` |
| 5 | `resume` | client to worker, with a resubmitted job | `job_hash`, `next_index` |
| 6 | `cancel` | client to worker | `job_hash` |

- **Hash rule.** `job_hash` is the BLAKE3 of the job's header without `job_hash`, followed by its blocks. The same
  job always has the same hash, so submitting it twice is harmless.
- **Partition rule.** With `C = chunk_steps` (250 unless the job says otherwise), chunk `k` holds the steps from
  `k * C` up to, and not including, `min((k + 1) * C, horizon)`. The last one is `final`. A job of zero steps has
  one empty chunk, with `last_step` written as `"none"`. `Chunk::check_place` refuses any other range, so a
  sender cannot make chunks overlap.
- **Digest rule.** A chunk's `digest` is the BLAKE3 of the job hash, `index`, `first_step` and the step count (each
  `u64` LE), the columns and the events. Two runs of a job have equal digests exactly when their outputs are the
  same bits.
- **One spelling.** `decode` writes the header of what it read again and refuses the frame unless the bytes are the
  same. Damage to a job or a chunk is therefore always found. The other four kinds carry no hash of their
  content, and the local pipe or socket is trusted for them.
- **Who may work.** `Hello::check` refuses a worker with another protocol string or another stack receipt. The
  supervisor (`N33c-13`) reports that as `FROB-REF-791`.

Determinism `D0`. The hashes of the fixture frames in the tests were computed outside this crate and are pinned.

## Worker process (`N33c-12`, `ADR-SUITE-02`)

`frob-fsim-worker` runs jobs of the protocol above for one client, over standard input and output or, with
`--socket PATH`, over a local socket that it creates. `scripts/build/worker.sh` builds it in the `worker/`
workspace, which has a lockfile of its own and no source, so that the worker can stay on an older FrankenSim pin
than the core. The core workspace builds the same binary for its tests.

**Content of a job** (`job::content`). Numbers in blocks are `f64` LE.

| Block | Content |
|---|---|
| `model` | `{"catalog":"g1"}`, or a robot file: `{"mjcf":TEXT}` or `{"floating_base":BOOL,"urdf":TEXT}` |
| `scene` | `{}` for a catalog robot, which moves freely and touches nothing. For a file `{"effort_servos":BOOL,"ground":null or {"friction":F,"z_m":Z},"profile":NAME}` |
| `initial_states` | for each world its positions, then its velocities |
| `control` | a schedule: for each step one number per control input, the same for all worlds. A zero-step job has one row. Programs are refused |

- **One rollout.** `rollout::Rollout` computes the chunks for an in-process caller and for the worker. Its module
  documentation defines samples, columns and events.
- **`hello`.** The worker names the stack receipt it was built under, its groups, and two limits read from
  FrankenSim's constants. Without `FROB_STACK_RECEIPT` the `worker/` build fails. `receipt_class` is `gate` only
  if that receipt was verified just before the build and is the one the libraries were built under.
- **Refusals.** `FROB-REF-791` for a job of another stack, before its model is read. `FROB-REF-802` if the job
  itself is at fault, `FROB-REF-792` with FrankenSim's own text if the engine refuses, and `FROB-REF-790` if the
  worker was built without the referee.
- **`resume`** comes just before the job it belongs to. The worker keeps no state between processes: it computes
  the job from step 0 again and leaves out the chunks the client has.
- **`cancel`** takes effect at the next step. The worker then sends nothing more for that job.
- **End.** The process exits as soon as its input is closed, even in the middle of a step or while its output is
  blocked. A frame it cannot read, or does not take, ends it with a reason on standard error and exit code 1.

Determinism: the same chunks for the same job on the same platform. Debug and release builds agree
(`scripts/e2e/fsim_worker.sh`).

## Supervisor (`N33c-13`, `ADR-SUITE-02`)

`remote::Supervisor` owns one worker process for one job at a time. It starts the worker, checks its `hello`,
replaces it when it dies and stops it when dropped. Frames pass through unchanged.

- **Which program.** `remote::worker_path`: the option `--referee-worker`, else `FROB_FSIM_WORKER`, else
  `frob-fsim-worker` beside the running program. Never a path from a job or a design.
- **`FROB-REF-791`**, with `pointer` under `referee/worker/`: `absent`, `no-handshake`, `protocol`, `receipt` or
  `development-build` before any frame is sent, and `lost` once three workers have died with one job. `lost` names
  the last chunk received. The worker is gone when the refusal is returned.
- **Death.** The worker's output ends, or is not what a worker sends, or stays silent for the watchdog's time (60 s
  unless configured) while a job runs. Then `receive` returns `NewWorker`, and the client sends `resume` and the
  job again.
- **Stop.** Closing the input ends a worker at once. One that has not exited after 2 s is killed. If the core is
  killed, the operating system closes the input.
- **Events.** Each start, accepted or refused `hello`, death and stop goes to a function that the owner supplies,
  with process number and receipt.

## Bedrock-direct dependencies (`N33a-12`)

The single authoritative bedrock-direct list lives in `crates/frob-fsim/contract.toml` under
`[bedrock_direct]` and is read dynamically by `xtask check-deps` (rule `L-2`, `INV-SUITE-01`,
gate `INT-FSIM-01`). Every core crate that uses one of these ten mathematical-vocabulary
crates copies its exact manifest line below (path to the pinned sibling `../frankensim`,
`default-features = false`, and only features explicitly allowed in `[bedrock_direct.rules]`):

```toml
# Copy-paste manifest lines for crates under `crates/<name>/Cargo.toml`:
fs-ga       = { path = "../../../frankensim/crates/fs-ga",       default-features = false }
fs-math     = { path = "../../../frankensim/crates/fs-math",     default-features = false }
fs-qty      = { path = "../../../frankensim/crates/fs-qty",      default-features = false } # frob-core and frob-fsim ONLY
fs-rand     = { path = "../../../frankensim/crates/fs-rand",     default-features = false }
fs-blake3   = { path = "../../../frankensim/crates/fs-blake3",   default-features = false }
fs-ivl      = { path = "../../../frankensim/crates/fs-ivl",      default-features = false }
fs-simd     = { path = "../../../frankensim/crates/fs-simd",     default-features = false }
fs-exec     = { path = "../../../frankensim/crates/fs-exec",     default-features = false }
fs-evidence = { path = "../../../frankensim/crates/fs-evidence", default-features = false }
fs-ad       = { path = "../../../frankensim/crates/fs-ad",       default-features = false } # NEVER enable `torch-bridge` in core
```

| Crate | Allowed non-default features (`features_allowed`) | Import rule (`import_rule`) | Special constraints |
|---|---|---|---|
| `fs-ga` | `[]` | `any` | Path dep at `FD-FSIM` pin; `default-features = false` |
| `fs-math` | `[]` | `any` | Path dep at `FD-FSIM` pin; `default-features = false` |
| `fs-qty` | `[]` | `frob-core,frob-fsim` | All other crates import quantities strictly through `frob_core::qty` (`L-2.fs-qty-direct`) |
| `fs-rand` | `[]` | `any` | Path dep at `FD-FSIM` pin; `default-features = false` |
| `fs-blake3` | `[]` | `any` | Path dep at `FD-FSIM` pin; `default-features = false` |
| `fs-ivl` | `[]` | `any` | Quantity-typed items consumed via `frob_core::qty` aliases |
| `fs-simd` | `[]` | `any` | Non-default features require listing in `features_allowed`; any `frontier-*` feature (such as `frontier-sme2`) is also barred from default builds by rule `L-12` (`tier.default-on`) and must stay behind an opt-in `frontier-*` feature flag |
| `fs-exec` | `[]` | `any` | Brings `asupersync` by path; core graph must resolve exactly one `asupersync` package (`INV-SUITE-02`) |
| `fs-evidence` | `[]` | `any` | Quantity-typed items consumed via `frob_core::qty` aliases |
| `fs-ad` | `[]` | `any` | `torch-bridge` (pulls FrankenTorch `ft-*` crates) is refused in every manifest that `check-deps` reads (`fsim.bedrock-feature`) |

- **Adding an 11th crate:** requires a dedicated ADR cited in `[bedrock_direct].adr` (or
  `[bedrock_direct.rules.<crate>].adr`) stating crate size, `fs-qty` coupling, and what leaves
  FrankenSim; without an ADR, both `check-contracts` and `check-deps` reject the addition.
- **Admission & closure audit:** exercised by `crates/frob-fsim/tests/bedrock_admission.rs`
  (10 known answers, 10 negative controls, `fs_qty_length_plus_time_fails` compile-fail check,
  and transitive closure audit recorded in `tests/admission/int_fsim_01_bedrock_input.json`).
