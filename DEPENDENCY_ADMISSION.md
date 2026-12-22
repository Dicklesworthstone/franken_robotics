# Dependency Admission Ledger (`DEPENDENCY_ADMISSION.md`)

A foundation (a sibling library or external crate consumed by FrankenRobotics) is not used above the airlock crate until its admission gate has a record in this file.

## Admission Rules

1. **Validity rule.** An admission record is valid only if it cites a commit of this repository whose tracked `Cargo.lock` contains the foundation, together with the exact command, its output (and content-addressed output hash), and the stack resolution receipt hash.
2. **One record per admission gate run, passing or failing.** Every gate attempt is recorded honestly; a failing or blocked observation is a record, and no gate `PASS` is recorded while any sibling checkout or the repository working tree is dirty (such observations are recorded as `development build`).
3. **Fields shown by each record.** Gate identifier, foundation identifier, the commit of this repository whose tracked `Cargo.lock` contains the foundation (or core skeleton for bootstrap), the command, its exit code and output excerpt/hash, the resolution receipt hash, measured values against `TARGET` thresholds, and date.
4. **Never inherited.** An admission is never inherited: a crate or feature group first used at a later milestone gets its own record then, at the pin of that day.

## Admission Status Table

| Gate | Foundation | Status | Measured vs Threshold | Receipt | Date |
|---|---|---|---|---|---|
| `INT-TOOLCHAIN-01` | `WORKSPACE` | not run | — | — | — |
| `INT-FSIM-01` | `FD-FSIM` | pass | cold_check_s=449.811 s (target <= 3600 s); warm_check_s=5.636 s (target <= 3600 s); warm_touch_s=7.402 s (target <= 3600 s); peak_rss_bytes=10660577280 bytes (target <= 17179869184 bytes); max_single_process_rss_bytes=10610065408 bytes (target <= 17179869184 bytes); jobs=1 cores (target <= 8 cores); fsim_crates_compiled=47 crates (target >= 1 crates); fsim_lib_lines_compiled=2029538 lines (target >= 1 lines); fsim_crates_compiled_default=74 crates (target >= 1 crates); fsim_lib_lines_compiled_default=2734187 lines (target >= 1 lines); lockfile_packages_total=405 packages (target >= 1 packages); lockfile_packages_registry=218 packages (target >= 0 packages); asupersync_packages=1 packages (target == 1 packages); necessity_patch_removed_exit=0 exit_code (target == 0 exit_code); necessity_patch_removed_asupersync=2 packages (target == 2 packages); necessity_profiles_removed_exit=0 exit_code (target == 0 exit_code); necessity_salt_cleared_exit=101 exit_code (target >= 1 exit_code) | `62f6b8c686d2` (`46c27dd7bea4`) | `2026-12-20T20:32:25Z` |
| `INT-FSIM-02` | `FD-FSIM` | not run | — | — | — |
| `INT-FSIM-03` | `FD-FSIM` | not run | — | — | — |
| `INT-FSIM-04` | `FD-FSIM` | not run | — | — | — |
| `INT-FSIM-05` | `FD-FSIM` | not run | — | — | — |
| `INT-FSIM-06` | `FD-FSIM` | not run | — | — | — |
| `INT-FSIM-07` | `FD-FSIM` | not run | — | — | — |
| `INT-FSIM-08` | `FD-FSIM` | not run | — | — | — |
| `INT-FSIM-09` | `FD-FSIM` | not run | — | — | — |
| `INT-FSIM-10` | `FD-FSIM` | not run | — | — | — |
| `INT-FSIM-11` | `FD-FSIM` | not run | — | — | — |
| `INT-FSIM-13` | `FD-FSIM` | not run | — | — | — |
| `INT-FSIM-14` | `FD-FSIM` | not run | — | — | — |
| `INT-FSIM-15` | `FD-FSIM` | not run | — | — | — |
| `INT-FSIM-16` | `FD-FSIM` | not run | — | — | — |
| `INT-FSIM-17` | `FD-FSIM` | not run | — | — | — |
| `INT-FSIM-18` | `FD-FSIM` | not run | — | — | — |
| `INT-ASUP-01` | `FD-ASUP` | not run | — | — | — |
| `INT-ASUP-02` | `FD-ASUP` | not run | — | — | — |
| `INT-FSQL-01` | `FD-FSQL` | not run | — | — | — |
| `INT-FSQL-02` | `FD-FSQL` | not run | — | — | — |
| `INT-FT-01` | `FD-FT` | not run | — | — | — |
| `INT-FT-02` | `FD-FT` | not run | — | — | — |
| `INT-CUDA-01` | `FD-CUDA` | not run | — | — | — |
| `INT-FSYM-01` | `FD-FSYM` | not run | — | — | — |
| `INT-FSYM-02` | `FD-FSYM` | not run | — | — | — |
| `INT-FLN-01` | `FD-FLN` | not run | — | — | — |
| `INT-FLN-02` | `FD-FLN` | not run | — | — | — |
| `INT-FMCP-01` | `FD-FMCP` | not run | — | — | — |
| `INT-FNP-01` | `FD-FNP` | not run | — | — | — |
| `INT-FNP-02` | `FD-FNP` | not run | — | — | — |
| `INT-FTUI-01` | `FD-FTUI` | not run | — | — | — |
| `INT-F3D-01` | `FD-F3D` | not run | — | — | — |
| `INT-FDGR-01` | `FD-FDGR` | not run | — | — | — |
| `INT-FJAX-01` | `FD-FJAX` | not run | — | — | — |
| `INT-FTX-01` | `FD-FTX` | not run | — | — | — |
| `ADMIT-CAP-STD` | `FD-FMCP` | not run | — | — | — |

## Admission Records

### INT-FSIM-01 — `62f6b8c686d2` (pass, gate scope)

- **Foundation:** `FD-FSIM`
- **Record file:** `receipts/admissions/INT-FSIM-01/62f6b8c686d23917b4d6289e8b3358c897f97ca8df9492927f572ecf0a49a505.json`
- **Status:** `pass`
- **Date:** `2026-12-20T20:32:25Z`
- **Attribution:** session=`ChartreuseSalmon`, implemented_by=`BronzePelican, VioletFox`
- **Repository commit / workspace:** `1dfb7f731b743bd10dc2edfcaa88ef654a4f0853` (`core`)
- **Stack receipt:** `sr:46c27dd7bea46333126df45df3e98c6428a6b3de30bcd6df04efc3e2cb8968ff`
- **Sibling pin:** `a6633996dbf760bef8ff164f0538180fd8b51eb8`
- **Toolchain:** `nightly-2026-08-31`
- **Harness receipt:** `null`
- **Covers:** crates=[fs-contact, fs-ga, fs-mbd, fs-query, fs-time], groups=[], tool=none
- **Command (exit 0):** `cargo check --locked --all-targets -p frob-fsim -j 1`
- **Output blob:** `receipts/outputs/be04d791758f8a0a096d00e603cf7a9800c1e76a15a6ca85cce0c3c048fa6968.txt`
- **Measured:** cold_check_s=449.811 s (target <= 3600 s); warm_check_s=5.636 s (target <= 3600 s); warm_touch_s=7.402 s (target <= 3600 s); peak_rss_bytes=10660577280 bytes (target <= 17179869184 bytes); max_single_process_rss_bytes=10610065408 bytes (target <= 17179869184 bytes); jobs=1 cores (target <= 8 cores); fsim_crates_compiled=47 crates (target >= 1 crates); fsim_lib_lines_compiled=2029538 lines (target >= 1 lines); fsim_crates_compiled_default=74 crates (target >= 1 crates); fsim_lib_lines_compiled_default=2734187 lines (target >= 1 lines); lockfile_packages_total=405 packages (target >= 1 packages); lockfile_packages_registry=218 packages (target >= 0 packages); asupersync_packages=1 packages (target == 1 packages); necessity_patch_removed_exit=0 exit_code (target == 0 exit_code); necessity_patch_removed_asupersync=2 packages (target == 2 packages); necessity_profiles_removed_exit=0 exit_code (target == 0 exit_code); necessity_salt_cleared_exit=101 exit_code (target >= 1 exit_code)
- **Controls:** `NC-INT-FSIM-01-unset-build-identity` (caught=true)
- **Re-read facts:**
  - `toolchain_matrix_core_row_candidate_a` (`rust-toolchain.toml`): `nightly-2026-08-31: builds (exit 0 on the m5-ultra host, rustc 1.100.0-nightly (908501772 2026-08-30), 36 CPUs, 274877906944 bytes memory, -j 1; also exit 0 on rch worker vmi1153651 on 2026-12-19); the five admitted crates bring 47 FrankenSim crates and the default build 74; candidate (b) nightly-2026-07-06 not needed`
  - `admitted_items_exercised` (`crates/frob-fsim/src/lib.rs`): `fs_contact::ballistic::first_ballistic_contact, fs_ga::Vec3::cross+Quat::rotate, fs_mbd::Vec3::dot+cross, fs_query::closest_triangle_point, fs_time::verlet_step (all default-features = false)`
  - `frankensim_lockfile_packages` (`../frankensim/Cargo.lock`): `466 total, 256 registry, 2 asupersync (0.4.11 registry + 0.5.0 path) at the pin; 2026-11-25 was 488 total, 269 registry; plan-time 2026-11-21 was 479 total, 262 registry`
  - `frankensim_fs_mbd_closure` (`../frankensim/crates/fs-mbd/Cargo.toml`): `47 FrankenSim crates, 2029538 lib .rs lines for the five admitted crates (2026-11-25 was 45 and 1734377; plan-time was 42 other, ~1.57M); fs-mbd total .rs=432659, fs-contact total .rs=216376; fs-mbd had 89 commits on 18 days in the 30 days before the pin`
  - `frankensim_contact_capacity` (`../frankensim/crates/fs-contact/src/sustained/solve.rs`): `MAX_CONTACTS = 256 (was 21 at the first pin)`
  - `frankensim_constellation_lock` (`../frankensim/constellation.lock`): `asupersync 0.5.0 @ 7a0f2f55047c9405118d1717c74e51c27ec95196 (stale vs Cargo.lock)`
  - `frankensim_toolchain_pin` (`../frankensim/rust-toolchain.toml`): `nightly-2026-07-06 (rustc 1.99.0-nightly)`
  - `necessity_patch_hypothesis` (`Cargo.toml`): `root [patch.crates-io] asupersync removed: cargo check exits 0 and the graph holds 2 asupersync packages instead of 1; patches in ../frankensim/Cargo.toml do not reach a path consumer`
  - `necessity_profiles_hypothesis` (`Cargo.toml`): `fsqlite* profile overrides removed: cargo check exits 0 in 338.839 s on ts1`
  - `necessity_build_identity_fail_closed` (`../frankensim/crates/fs-la/build.rs`): `CAUGHT (exit 101 on ts1): with FRANKENSIM_DEPGRAPH_SALT removed from .cargo/config.toml, fs-la/build.rs panics: `GEMM build identity requires dependency-graph evidence (bead fz2.6): export FRANKENSIM_DEPGRAPH_RECEIPT via `cargo run -p xtask -- depgraph-receipt --`; [env] in ../frankensim/.cargo/config.toml does not reach a path consumer`
  - `frob_fsim_default_closure` (`crates/frob-fsim/Cargo.toml`): `74 FrankenSim crates, 2734187 lib .rs lines under the default groups referee, geometry and ledger (plan-time M1 set was 65 crates, ~2.06M)`
  - `peak_process_of_the_cold_check` (`scripts/admission/int_fsim_01.py`): `asupersync: 10445635584 bytes resident, so the check runs one compile job to stay inside 16 GiB`
  - `cold_check_attempts` (`scripts/admission/int_fsim_01.py`): `three on 2026-12-19: ts1, 4 jobs, exit 101 after 107 s because the export lacked planning/fable/blend/APPENDIX_O_REFUSALS.md, with 18.6 GB resident while the root patch was removed, so later runs use one job; trj, 1 job, stopped unfinished after 52 min; vmi1153651, 1 job, exit 0 in 1182.651 s, recorded here`

```text
nuel/.cache/bd006-lab-cs/frankensim/crates/fs-mbd-material/src/thermal/heating/mechanism/motion/torsion.rs:52:5
   |
52 |     pub cells: Vec<CellId>,
   |     ^^^^^^^^^^^^^^^^^^^^^^

warning: missing documentation for a struct field
  --> /Users/jemanuel/.cache/bd006-lab-cs/frankensim/crates/fs-mbd-material/src/thermal/heating/mechanism/motion/torsion.rs:53:5
   |
53 |     pub phases: Vec<EquilibriumPhaseState>,
   |     ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^

warning: missing documentation for a struct field
  --> /Users/jemanuel/.cache/bd006-lab-cs/frankensim/crates/fs-mbd-material/src/thermal/heating/mechanism/motion/torsion.rs:54:5
   |
54 |     pub section: ConcentricTorsionalSection,
   |     ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^

warning: missing documentation for a struct field
  --> /Users/jemanuel/.cache/bd006-lab-cs/frankensim/crates/fs-mbd-material/src/thermal/heating/mechanism/motion/torsion.rs:55:5
   |
55 |     pub twist_rad: f64,
   |     ^^^^^^^^^^^^^^^^^^

warning: missing documentation for a struct field
  --> /Users/jemanuel/.cache/bd006-lab-cs/frankensim/crates/fs-mbd-material/src/thermal/heating/mechanism/motion/torsion.rs:56:5
   |
56 |     pub stiffness_nm_rad: f64,
   |     ^^^^^^^^^^^^^^^^^^^^^^^^^

warning: missing documentation for a struct field
  --> /Users/jemanuel/.cache/bd006-lab-cs/frankensim/crates/fs-mbd-material/src/thermal/heating/mechanism/motion/torsion.rs:57:5
   |
57 |     pub viscous_resistance_nm_s: f64,
   |     ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^

warning: missing documentation for a struct field
  --> /Users/jemanuel/.cache/bd006-lab-cs/frankensim/crates/fs-mbd-material/src/thermal/heating/mechanism/motion/torsion.rs:58:5
   |
58 |     pub generalized_torque_nm: f64,
   |     ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^

warning: missing documentation for a struct field
  --> /Users/jemanuel/.cache/bd006-lab-cs/frankensim/crates/fs-mbd-material/src/thermal/heating/mechanism/motion/torsion.rs:59:5
   |
59 |     pub elastic_energy_j: f64,
   |     ^^^^^^^^^^^^^^^^^^^^^^^^^

warning: missing documentation for a struct field
  --> /Users/jemanuel/.cache/bd006-lab-cs/frankensim/crates/fs-mbd-material/src/thermal/heating/mechanism/motion/torsion.rs:60:5
   |
60 |     pub dissipated_power_w: f64,
   |     ^^^^^^^^^^^^^^^^^^^^^^^^^^^

warning: missing documentation for a struct field
  --> /Users/jemanuel/.cache/bd006-lab-cs/frankensim/crates/fs-mbd-material/src/thermal/heating/mechanism/motion/torsion/relaxation.rs:13:5
   |
13 |     pub properties: Vec<LayerRelaxationProperties>,
   |     ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^

warning: missing documentation for a struct field
  --> /Users/jemanuel/.cache/bd006-lab-cs/frankensim/crates/fs-mbd-material/src/thermal/heating/mechanism/motion/torsion/relaxation.rs:14:5
   |
14 |     pub initial_spring_twists_rad: Vec<f64>,
   |     ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^

warning: missing documentation for a struct field
  --> /Users/jemanuel/.cache/bd006-lab-cs/frankensim/crates/fs-mbd-material/src/thermal/heating/mechanism/motion/torsion/relaxation.rs:23:5
   |
23 |     pub branches: Vec<LayerRelaxationBranch>,
   |     ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^

warning: missing documentation for a struct field
  --> /Users/jemanuel/.cache/bd006-lab-cs/frankensim/crates/fs-mbd-material/src/thermal/heating/mechanism/motion/torsion/relaxation.rs:24:5
   |
24 |     pub spring_twists_rad: Vec<f64>,
   |     ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^

warning: `fs-mbd-material` (lib) generated 357 warnings
    Checking fs-session v0.0.1 (/Users/jemanuel/.cache/bd006-lab-cs/frankensim/crates/fs-session)
    Checking fs-recompute v0.0.1 (/Users/jemanuel/.cache/bd006-lab-cs/frankensim/crates/fs-recompute)
    Checking fs-scene v0.0.1 (/Users/jemanuel/.cache/bd006-lab-cs/frankensim/crates/fs-scene)
    Checking fs-topo v0.0.1 (/Users/jemanuel/.cache/bd006-lab-cs/frankensim/crates/fs-topo)
    Checking frob-fsim v0.0.1 (/Users/jemanuel/.cache/bd006-lab-cs/franken_robotics/crates/frob-fsim)
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 8m 35s
```
