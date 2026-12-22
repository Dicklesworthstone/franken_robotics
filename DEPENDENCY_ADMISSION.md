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
| `ADMIT-CAP-STD` | `FD-FMCP` | pass | added_packages_not_locked_by_fastmcp_rust=0 packages (target == 0 packages); cap_std_versions=1 packages (target == 1 packages); cap_primitives_versions=1 packages (target == 1 packages); rustix_versions=1 packages (target == 1 packages); probes_passed=9 probes (target == 9 probes) | `c385f4818122` (`59de6f3517b9`) | `2026-12-22T09:02:58Z` |
| `ADMIT-FS-RUNTIME` | `FD-FSIM` | pass | scene_contact_tests_passed=19 tests (target == 19 tests); controls_missing_their_answer=5 tests (target == 5 tests); registry_packages_added=0 packages (target == 0 packages); fs_runtime_versions=1 packages (target == 1 packages); unsafe_in_fs_runtime_src=0 occurrences (target == 0 occurrences) | `9861aaaf8921` (`3594396dccf3`) | `2026-12-22T15:17:56Z` |

## Admission Records

### ADMIT-CAP-STD — `c385f4818122` (pass, gate scope)

- **Foundation:** `FD-FMCP`
- **Record file:** `receipts/admissions/ADMIT-CAP-STD/c385f48181222b102fa81dd3861d9f7c336fe8c759a25ce7984212db48bb6c20.json`
- **Status:** `pass`
- **Date:** `2026-12-22T09:02:58Z`
- **Attribution:** session=`VioletFox`, implemented_by=`AmberForest`
- **Repository commit / workspace:** `93230037fa159068c790e93ce3aacdc659d91da3` (`core`)
- **Stack receipt:** `sr:59de6f3517b9116dcebf91119bf11406efa014f85a8161146e66ab480934b2de`
- **Sibling pin:** `83e918637222a98bffc568ef29e1b6ec9a69722a`
- **Toolchain:** `nightly-2026-08-31`
- **Harness receipt:** `null`
- **Covers:** crates=[ambient-authority, cap-primitives, cap-std, fs-set-times, io-extras, io-lifetimes, ipnet, maybe-owned, rustix-linux-procfs, windows-sys, windows-targets, windows_aarch64_gnullvm, windows_aarch64_msvc, windows_i686_gnu, windows_i686_gnullvm, windows_i686_msvc, windows_x86_64_gnu, windows_x86_64_gnullvm, windows_x86_64_msvc, winx], groups=[], tool=none
- **Command (exit 0):** `cargo test --locked -p frob-verbs --test admit_cap_std -j 4 -- --nocapture`
- **Output blob:** `receipts/outputs/30e72ab5b6c6cf6353f94b33e8cc182d37779b0f93fb14202993ff9db1de667f.txt`
- **Measured:** added_packages_not_locked_by_fastmcp_rust=0 packages (target == 0 packages); cap_std_versions=1 packages (target == 1 packages); cap_primitives_versions=1 packages (target == 1 packages); rustix_versions=1 packages (target == 1 packages); probes_passed=9 probes (target == 9 probes)
- **Controls:** `NC-ADMIT-CAP-STD-check-then-open` (caught=true)
- **Re-read facts:**
  - `followed_requirement` (`../fastmcp_rust/Cargo.toml`): `=4.0.3`
  - `lockfile_packages` (`Cargo.lock`): `409 before the dependency line, 430 after; no package was removed or moved. Added: ambient-authority 0.0.2, cap-primitives 4.0.3, cap-std 4.0.3, fs-set-times 0.20.3, io-extras 0.19.0, io-lifetimes 2.0.4, io-lifetimes 3.0.1, ipnet 2.12.2, maybe-owned 0.3.4, rustix-linux-procfs 0.1.1, windows-sys 0.59.0, windows-targets 0.52.6, windows_aarch64_gnullvm 0.52.6, windows_aarch64_msvc 0.52.6, windows_i686_gnu 0.52.6, windows_i686_gnullvm 0.52.6, windows_i686_msvc 0.52.6, windows_x86_64_gnu 0.52.6, windows_x86_64_gnullvm 0.52.6, windows_x86_64_msvc 0.52.6, winx 0.36.4. The Bead expected no new package; fastmcp_rust is not in the core graph, so that was wrong.`
  - `licences` (`Cargo.lock`): `"Apache-2.0 WITH LLVM-exception": winx 0.36.4; "Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT": ambient-authority 0.0.2, cap-primitives 4.0.3, cap-std 4.0.3, fs-set-times 0.20.3, io-extras 0.19.0, io-lifetimes 2.0.4, io-lifetimes 3.0.1, rustix-linux-procfs 0.1.1; "MIT OR Apache-2.0": ipnet 2.12.2, maybe-owned 0.3.4, windows-sys 0.59.0, windows-targets 0.52.6, windows_aarch64_gnullvm 0.52.6, windows_aarch64_msvc 0.52.6, windows_i686_gnu 0.52.6, windows_i686_gnullvm 0.52.6, windows_i686_msvc 0.52.6, windows_x86_64_gnu 0.52.6, windows_x86_64_gnullvm 0.52.6, windows_x86_64_msvc 0.52.6`
  - `unsafe_code` (`Cargo.lock`): `occurrences of the word unsafe in src/**/*.rs outside line comments: cap-primitives 4.0.3 10, cap-std 4.0.3 24, fs-set-times 0.20.3 1, io-extras 0.19.0 93, io-lifetimes 2.0.4 43, io-lifetimes 3.0.1 43, rustix-linux-procfs 0.1.1 1, windows-sys 0.59.0 3603, winx 0.36.4 13; none in the other added packages`
  - `cold_check_of_added_packages` (`Cargo.lock`): `cargo check --locked -p cap-std -j 4 into an empty target directory: 7.7 s on the m5-ultra host at load 130, including rustix, libc, bitflags and errno, which the core graph already had`
  - `linux_probes` (`crates/frob-verbs/tests/admit_cap_std.rs`): `Linux 6.12.54-linuxkit aarch64, Ubuntu 24.04.5 LTS container in the Docker virtual machine of the macOS host, static aarch64-unknown-linux-musl build of the test file with git blob 29ef172cb1492be02bb508dc16bd247b7789187f: 10 passed in 3 of 3 runs on ext4 and 3 of 3 on tmpfs; cap-std leaked 0 in every run, the check-then-open control at least 24 in every run. 300 further runs, half on each file system: all passed, cap-std leaked 0 of 298126 creates and put 237 in R itself, all on ext4 (see the ADR). No x86_64 Linux machine has run the probes.`

```text

running 10 tests
test create_through_link_refused ... ok
test fstat_from_handle ... ok
test absolute_refused ... ok
test parent_refused ... ok
test rename_same_handle ... ok
test link_out_refused ... ok
test final_link_not_followed ... ok
test link_in_followed ... ok
admit_cap_std swap_1000 os=macos opener=cap-std helpers=1 calls=1000 created=531 refused=469 inside=531 at_root=0 leaked=0 swaps=3816
admit_cap_std swap_1000 os=macos opener=check-then-open helpers=1 calls=1000 created=484 refused=516 inside=460 at_root=0 leaked=24 swaps=3888
admit_cap_std swap_1000 os=macos opener=check-then-open helpers=2 calls=1000 created=462 refused=538 inside=451 at_root=0 leaked=11 swaps=4554
admit_cap_std swap_1000 os=macos opener=cap-std helpers=2 calls=1000 created=492 refused=508 inside=492 at_root=0 leaked=0 swaps=5220
test wrong_opener_is_caught ... ok
test swap_1000 ... ok

test result: ok. 10 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 6.56s

warning: /Volumes/SANDISK_SSD/tmp/claude-501/s/076484748416/scratchpad/room/frankensim/crates/fs-couple/Cargo.toml: file `/Volumes/SANDISK_SSD/tmp/claude-501/s/076484748416/scratchpad/room/frankensim/crates/fs-couple/examples/finite_gas_string.rs` found to be present in multiple build targets:
  * `bin` target `finite_gas_string`
  * `example` target `finite_gas_string`
warning: /Volumes/SANDISK_SSD/tmp/claude-501/s/076484748416/scratchpad/room/frankensim/crates/fs-couple/Cargo.toml: file `/Volumes/SANDISK_SSD/tmp/claude-501/s/076484748416/scratchpad/room/frankensim/crates/fs-couple/examples/material_strings.rs` found to be present in multiple build targets:
  * `bin` target `material_strings`
  * `example` target `material_strings`
warning: `fs-couple` (manifest) generated 2 warnings
warning: `feature(generic_const_exprs)` is not supported with the next-generation trait solver
  --> /Volumes/SANDISK_SSD/tmp/claude-501/s/076484748416/scratchpad/room/frankensim/crates/fs-qty/src/lib.rs:20:12
   |
20 | #![feature(generic_const_exprs)]
   |            ^^^^^^^^^^^^^^^^^^^
   |
   = note: `-Znext-solver=globally` is currently enabled by default for testing
   = note: reverted the setting to `-Znext-solver=coherence` for this crate
   = note: the currently stable trait solver will be used for this crate
   = note: see issues #160895 <https://github.com/rust-lang/rust/issues/160895> for more information

warning: `fs-qty` (lib) generated 1 warning
   Compiling frob-algebra v0.0.1 (/Volumes/SANDISK_SSD/tmp/claude-501/s/076484748416/scratchpad/room/rec_vf/crates/frob-algebra)
   Compiling frob-verbs v0.0.1 (/Volumes/SANDISK_SSD/tmp/claude-501/s/076484748416/scratchpad/room/rec_vf/crates/frob-verbs)
   Compiling frob-weights v0.0.1 (/Volumes/SANDISK_SSD/tmp/claude-501/s/076484748416/scratchpad/room/rec_vf/crates/frob-weights)
   Compiling frob-worldmodel v0.0.1 (/Volumes/SANDISK_SSD/tmp/claude-501/s/076484748416/scratchpad/room/rec_vf/crates/frob-worldmodel)
   Compiling frob-model v0.0.1 (/Volumes/SANDISK_SSD/tmp/claude-501/s/076484748416/scratchpad/room/rec_vf/crates/frob-model)
   Compiling frob-analyze v0.0.1 (/Volumes/SANDISK_SSD/tmp/claude-501/s/076484748416/scratchpad/room/rec_vf/crates/frob-analyze)
    Finished `test` profile [unoptimized + debuginfo] target(s) in 19.42s
     Running tests/admit_cap_std.rs (/private/tmp/frob-amberforest/t2/debug/build/frob-verbs/849e4dfb548d3fb4/out/admit_cap_std-849e4dfb548d3fb4)
```

### ADMIT-FS-RUNTIME — `9861aaaf8921` (pass, gate scope)

- **Foundation:** `FD-FSIM`
- **Record file:** `receipts/admissions/ADMIT-FS-RUNTIME/9861aaaf892179ebba698bd265507317710aa2d6b1d9ac2c3bbe3e3edc1f520d.json`
- **Status:** `pass`
- **Date:** `2026-12-22T15:17:56Z`
- **Attribution:** session=`VioletFox`, implemented_by=`AmberForest`
- **Repository commit / workspace:** `d6db381b2031426f63cf56d69b76075a99a8e470` (`core`)
- **Stack receipt:** `sr:3594396dccf3eaa2a15d447355892890af4ae2d1926a6fe8617da0a6f263f108`
- **Sibling pin:** `a6633996dbf760bef8ff164f0538180fd8b51eb8`
- **Toolchain:** `nightly-2026-08-31`
- **Harness receipt:** `null`
- **Covers:** crates=[fs-runtime], groups=[], tool=none
- **Command (exit 0):** `cargo test --locked -p frob-fsim --features referee --test scene_contact -j 4 -- --nocapture`
- **Output blob:** `receipts/outputs/6d243e2479bfab0db9207b6dc8f37700498be652d531dccbcbba62eefa055e11.txt`
- **Measured:** scene_contact_tests_passed=19 tests (target == 19 tests); controls_missing_their_answer=5 tests (target == 5 tests); registry_packages_added=0 packages (target == 0 packages); fs_runtime_versions=1 packages (target == 1 packages); unsafe_in_fs_runtime_src=0 occurrences (target == 0 occurrences)
- **Controls:** `NC-ADMIT-FS-RUNTIME-no-gravity` (caught=true), `NC-ADMIT-FS-RUNTIME-no-friction` (caught=true), `NC-ADMIT-FS-RUNTIME-pyramidal-cone` (caught=true), `NC-ADMIT-FS-RUNTIME-loose-joints` (caught=true), `NC-ADMIT-FS-RUNTIME-changed-target` (caught=true)
- **Re-read facts:**
  - `followed_requirement` (`crates/frob-fsim/Cargo.toml`): `fs-runtime = { path = "../../../frankensim/crates/fs-runtime", default-features = false, features = ["robotics-import"], optional = true }, enabled only by the referee feature; no other manifest of the workspace names it`
  - `lockfile_packages` (`Cargo.lock`): `405 packages before 5031efa9 (RC2-01), 409 after; none removed or moved. Added, all FrankenSim path crates at the pin: fs-gas 0.0.1, fs-porous 0.0.1, fs-runtime 0.0.1, fs-viz 0.0.1; no registry package`
  - `admitted_items_exercised` (`crates/frob-fsim/src/referee/scene.rs`): `fs_runtime::robotics_import::{LoadedRoboticsScene, RoboticsImportOptions, RoboticsSceneCheckpoint} and fs_runtime::robotics_world::{ContactOutcome, ContactRegime, WorldCommand, WorldGeom, WorldShape, WorldStepReport}; no other source file of the workspace uses fs_runtime`
  - `fs_runtime_closure` (`../frankensim/crates`): `76 crates, 2840518 lines for the referee set with fs-runtime (SF-FSIM-027, reread at a6633996 in this room: unchanged)`
  - `engine_body_limit` (`../frankensim/crates/fs-contact/src/broad_phase.rs`): `MAX_SWEEP_ITEMS = 1 << 16 (SF-FSIM-028, reread at a6633996 in this room: unchanged); RefereeScene refuses a larger scene by name (FROB-REF-802)`
  - `unsafe_code` (`../frankensim/crates/fs-runtime/src/lib.rs`): `#![deny(unsafe_code)]; the word unsafe appears nowhere else in fs-runtime/src (85135 lines of .rs)`
  - `licence` (`../frankensim/Cargo.toml`): `license-file = "LICENSE": MIT License (with OpenAI/Anthropic Rider), inherited by fs-runtime (license-file.workspace = true)`
  - `contact_profile_per_law` (`crates/frob-fsim/tests/scene_contact.rs`): `the slope hold at friction 0.5 on 20 degrees, the closed-form slide at friction 0.2 and their no-friction control run under round-newton-impratio100; every other law of the command runs under the default round-newton (elliptic cone; the pyramidal control replaces only the cone)`
  - `default_profile_creeps` (`registries/contact_profiles.toml`): `the default profile round-newton lists slope.hold and slope.creep among its failing_laws, and round-newton-impratio100 does not: the slope hold is supported under round-newton-impratio100 only. Under the default, the box on 20 degrees at friction 0.5 creeps -1.11, -1.80 and -3.16 mm at 0.5, 1 and 2 s (measured by MistyBirch, Agent Mail 55354; not re-measured for this record). The default profile is the subject of RC2-12 and RC2-48`

```text
ases: Vec<EquilibriumPhaseState>,
   |     ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^

warning: missing documentation for a struct field
  --> /Volumes/SANDISK_SSD/tmp/claude-501/vf/room/frankensim/crates/fs-mbd-material/src/thermal/heating/mechanism/motion/torsion.rs:54:5
   |
54 |     pub section: ConcentricTorsionalSection,
   |     ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^

warning: missing documentation for a struct field
  --> /Volumes/SANDISK_SSD/tmp/claude-501/vf/room/frankensim/crates/fs-mbd-material/src/thermal/heating/mechanism/motion/torsion.rs:55:5
   |
55 |     pub twist_rad: f64,
   |     ^^^^^^^^^^^^^^^^^^

warning: missing documentation for a struct field
  --> /Volumes/SANDISK_SSD/tmp/claude-501/vf/room/frankensim/crates/fs-mbd-material/src/thermal/heating/mechanism/motion/torsion.rs:56:5
   |
56 |     pub stiffness_nm_rad: f64,
   |     ^^^^^^^^^^^^^^^^^^^^^^^^^

warning: missing documentation for a struct field
  --> /Volumes/SANDISK_SSD/tmp/claude-501/vf/room/frankensim/crates/fs-mbd-material/src/thermal/heating/mechanism/motion/torsion.rs:57:5
   |
57 |     pub viscous_resistance_nm_s: f64,
   |     ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^

warning: missing documentation for a struct field
  --> /Volumes/SANDISK_SSD/tmp/claude-501/vf/room/frankensim/crates/fs-mbd-material/src/thermal/heating/mechanism/motion/torsion.rs:58:5
   |
58 |     pub generalized_torque_nm: f64,
   |     ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^

warning: missing documentation for a struct field
  --> /Volumes/SANDISK_SSD/tmp/claude-501/vf/room/frankensim/crates/fs-mbd-material/src/thermal/heating/mechanism/motion/torsion.rs:59:5
   |
59 |     pub elastic_energy_j: f64,
   |     ^^^^^^^^^^^^^^^^^^^^^^^^^

warning: missing documentation for a struct field
  --> /Volumes/SANDISK_SSD/tmp/claude-501/vf/room/frankensim/crates/fs-mbd-material/src/thermal/heating/mechanism/motion/torsion.rs:60:5
   |
60 |     pub dissipated_power_w: f64,
   |     ^^^^^^^^^^^^^^^^^^^^^^^^^^^

warning: missing documentation for a struct field
  --> /Volumes/SANDISK_SSD/tmp/claude-501/vf/room/frankensim/crates/fs-mbd-material/src/thermal/heating/mechanism/motion/torsion/relaxation.rs:13:5
   |
13 |     pub properties: Vec<LayerRelaxationProperties>,
   |     ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^

warning: missing documentation for a struct field
  --> /Volumes/SANDISK_SSD/tmp/claude-501/vf/room/frankensim/crates/fs-mbd-material/src/thermal/heating/mechanism/motion/torsion/relaxation.rs:14:5
   |
14 |     pub initial_spring_twists_rad: Vec<f64>,
   |     ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^

warning: missing documentation for a struct field
  --> /Volumes/SANDISK_SSD/tmp/claude-501/vf/room/frankensim/crates/fs-mbd-material/src/thermal/heating/mechanism/motion/torsion/relaxation.rs:23:5
   |
23 |     pub branches: Vec<LayerRelaxationBranch>,
   |     ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^

warning: missing documentation for a struct field
  --> /Volumes/SANDISK_SSD/tmp/claude-501/vf/room/frankensim/crates/fs-mbd-material/src/thermal/heating/mechanism/motion/torsion/relaxation.rs:24:5
   |
24 |     pub spring_twists_rad: Vec<f64>,
   |     ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^

warning: `fs-mbd` (lib) generated 2358 warnings (run `cargo fix --lib -p fs-mbd` to apply 1 suggestion)
warning: `fs-mbd-material` (lib) generated 357 warnings
   Compiling fs-fsim v0.0.1 (/Volumes/SANDISK_SSD/tmp/claude-501/vf/room/frankensim/crates/fs-fsim)
   Compiling fs-ir v0.0.1 (/Volumes/SANDISK_SSD/tmp/claude-501/vf/room/frankensim/crates/fs-ir)
   Compiling fs-runtime v0.0.1 (/Volumes/SANDISK_SSD/tmp/claude-501/vf/room/frankensim/crates/fs-runtime)
   Compiling fs-session v0.0.1 (/Volumes/SANDISK_SSD/tmp/claude-501/vf/room/frankensim/crates/fs-session)
   Compiling frob-fsim v0.0.1 (/Volumes/SANDISK_SSD/tmp/claude-501/vf/room/franken_robotics/crates/frob-fsim)
    Finished `test` profile [unoptimized + debuginfo] target(s) in 6m 05s
     Running tests/scene_contact.rs (/Volumes/SANDISK_SSD/tmp/claude-501/vf/target8/debug/build/frob-fsim/fe7582a299f0ac95/out/scene_contact-fe7582a299f0ac95)
```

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
