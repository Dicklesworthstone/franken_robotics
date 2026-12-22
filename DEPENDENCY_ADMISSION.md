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
| `INT-FSIM-01` | `FD-FSIM` | pass | cold_check_s=449.811 s (target <= 3600 s); warm_check_s=5.636 s (target <= 3600 s); warm_touch_s=7.402 s (target <= 3600 s); peak_rss_bytes=10660577280 bytes (target <= 17179869184 bytes); max_single_process_rss_bytes=10610065408 bytes (target <= 17179869184 bytes); jobs=1 cores (target <= 8 cores); fsim_crates_compiled=47 crates (target >= 1 crates); fsim_lib_lines_compiled=2029538 lines (target >= 1 lines); fsim_crates_compiled_default=74 crates (target >= 1 crates); fsim_lib_lines_compiled_default=2734187 lines (target >= 1 lines); lockfile_packages_total=405 packages (target >= 1 packages); lockfile_packages_registry=218 packages (target >= 0 packages); asupersync_packages=1 packages (target == 1 packages); necessity_patch_removed_exit=0 exit_code (target == 0 exit_code); necessity_patch_removed_asupersync=2 packages (target == 2 packages); necessity_profiles_removed_exit=0 exit_code (target == 0 exit_code); necessity_salt_cleared_exit=101 exit_code (target >= 1 exit_code); g1_fd_digest=1 bool (target == 1 bool); g1_rollout_2s_digest=1 bool (target == 1 bool) | `7e24946a50df` (`3594396dccf3`) | `2026-12-22T18:00:38Z` |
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
| `INT-FSQL-01` | `FD-FSQL` | pass | forced_kill_trials_passed=100 trials (target == 100 trials); kill_during_recovery_trials_passed=10 trials (target == 10 trials) | `e58ab471a977` (`bd868d9723ae`) | `2026-12-22T20:47:06Z` |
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

### INT-ASUP-01 — `327ed5d0e539` (pass, first-use scope)

- **Foundation:** `FD-FKER`
- **Record file:** `receipts/admissions/INT-ASUP-01/327ed5d0e53925c0002a298a29ed0d96e773ac1bb482ce9ed28822583be68304.json`
- **Status:** `pass`
- **Date:** `2026-12-22T19:32:07Z`
- **Attribution:** session=`AmberForest`, implemented_by=`AzureCarp`
- **Repository commit / workspace:** `1c9e5ff0864fed18b589d47b9b4a5f26f9fe735b` (`core`)
- **Stack receipt:** `sr:3594396dccf3eaa2a15d447355892890af4ae2d1926a6fe8617da0a6f263f108`
- **Sibling pin:** `4a12520dedb342dc2810cbe8af877efaa77e858e`
- **Toolchain:** `nightly-2026-08-31`
- **Harness receipt:** `null`
- **Covers:** crates=[franken-kernel], groups=[], tool=none
- **Command (exit 0):** `cargo test -p frob-conformance --test ids_oracle`
- **Output blob:** `receipts/outputs/d6dc0880159ece4350e19c8bc0fd64eba6dfab8432af23f27200908bd1947f48.txt`
- **Measured:** roundtrips_ok_trace_id=10000 roundtrips (target == 10000 roundtrips); roundtrips_ok_decision_id=10000 roundtrips (target == 10000 roundtrips); roundtrips_ok_decision_policy_id=10000 roundtrips (target == 10000 roundtrips); parser_disagreements=0 count (target == 0 count)
- **Controls:** `NC-N33c-27-changed-prefix-rejected` (caught=true), `NC-N33c-27-uppercase-formatter-caught` (caught=true), `NC-N33c-27-normal-dep-frob-core-refused` (caught=true), `NC-N33c-27-candidate-fixture-hygiene-refused` (caught=true)
- **Re-read facts:**
  - `franken_kernel_version_and_revision` (`../asupersync/franken_kernel/Cargo.toml`): `franken-kernel 0.7.0 (edition 2024, 1,801 lines, depends on serde 1.0); franken-stack.lock pin 4a12520dedb342dc2810cbe8af877efaa77e858e (git tree 1f6d6421ccb5f4df40343f268be3e01ffcab29a9)`
  - `trace_id_layout_and_text_form` (`../asupersync/franken_kernel/src/lib.rs`): `TraceId(u128) lines 70-175: high 48 bits saturated ts_ms, low 80 bits random; Display {:032x} (32 lower-case hex); Ord on u128 matches lexical text order; serde transparent hex string via mod hex_u128 (lines 644-665); FromStr uses u128::from_str_radix(s, 16)`
  - `decision_id_layout_and_text_form` (`../asupersync/franken_kernel/src/lib.rs`): `DecisionId(u128) lines 184-278: identical 48/80 bit layout to TraceId and N34-11; Display {:032x}; serde transparent hex string via mod hex_u128; FromStr uses u128::from_str_radix(s, 16)`
  - `policy_id_display_and_serde_form` (`../asupersync/franken_kernel/src/lib.rs`): `PolicyId { name (#[serde(rename="n")]), version (#[serde(rename="v")]) } lines 295-329: Display {name}@v{version}; no FromStr; serde is object {"n":...,"v":...} while frob-core DecisionPolicyId serializes as single text string`
  - `parser_strictness_proposal_fd_fker_01` (`../asupersync/franken_kernel/src/lib.rs`): `franken_kernel::{TraceId, DecisionId}::from_str accepts short (<32) and upper-case hex via u128::from_str_radix, whereas frob-core enforces strictly 32 lower-case hex; upstream proposal attached to FD-FKER-01 for ClaimId (clm:<64 hex>), EvidenceId (ev:<64 hex>), PolicyId::from_str, and strict 32-lower-hex TraceId/DecisionId parsing`

```text
forest/room/frankensim/crates/fs-la/src/subspace.rs:30:9
   |
30 |         column: usize,
   |         ^^^^^^^^^^^^^

warning: missing documentation for a struct field
  --> /private/tmp/frob-amberforest/room/frankensim/crates/fs-la/src/subspace.rs:31:9
   |
31 |         residual: f64,
   |         ^^^^^^^^^^^^^

warning: missing documentation for a struct field
  --> /private/tmp/frob-amberforest/room/frankensim/crates/fs-la/src/subspace.rs:32:9
   |
32 |         maximum: f64,
   |         ^^^^^^^^^^^^

warning: missing documentation for a variant
  --> /private/tmp/frob-amberforest/room/frankensim/crates/fs-la/src/subspace.rs:34:5
   |
34 |     Orthogonality {
   |     ^^^^^^^^^^^^^

warning: missing documentation for a struct field
  --> /private/tmp/frob-amberforest/room/frankensim/crates/fs-la/src/subspace.rs:35:9
   |
35 |         error: f64,
   |         ^^^^^^^^^^

warning: missing documentation for a struct field
  --> /private/tmp/frob-amberforest/room/frankensim/crates/fs-la/src/subspace.rs:36:9
   |
36 |         maximum: f64,
   |         ^^^^^^^^^^^^

warning: missing documentation for a variant
  --> /private/tmp/frob-amberforest/room/frankensim/crates/fs-la/src/subspace.rs:38:5
   |
38 |     Cancelled,
   |     ^^^^^^^^^

warning: missing documentation for a method
   --> /private/tmp/frob-amberforest/room/frankensim/crates/fs-la/src/subspace.rs:262:5
    |
262 |     pub const fn physical_dimension(&self) -> usize {
    |     ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^

warning: missing documentation for a method
   --> /private/tmp/frob-amberforest/room/frankensim/crates/fs-la/src/subspace.rs:265:5
    |
265 |     pub const fn dimension(&self) -> usize {
    |     ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^

warning: missing documentation for a method
   --> /private/tmp/frob-amberforest/room/frankensim/crates/fs-la/src/subspace.rs:268:5
    |
268 |     pub fn basis(&self) -> &[f64] {
    |     ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^

warning: missing documentation for a method
   --> /private/tmp/frob-amberforest/room/frankensim/crates/fs-la/src/subspace.rs:271:5
    |
271 |     pub const fn maximum_constraint_residual(&self) -> f64 {
    |     ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^

warning: missing documentation for a method
   --> /private/tmp/frob-amberforest/room/frankensim/crates/fs-la/src/subspace.rs:274:5
    |
274 |     pub const fn maximum_orthogonality_error(&self) -> f64 {
    |     ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^

warning: missing documentation for a struct field
  --> /private/tmp/frob-amberforest/room/frankensim/crates/fs-la/src/tridiagonal.rs:32:16
   |
32 |     Singular { index: usize },
   |                ^^^^^^^^^^^^

warning: missing documentation for a method
   --> /private/tmp/frob-amberforest/room/frankensim/crates/fs-la/src/tridiagonal.rs:102:5
    |
102 |     pub fn dimension(&self) -> usize {
    |     ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^

   Compiling fs-ad v0.0.1 (/private/tmp/frob-amberforest/room/frankensim/crates/fs-ad)
warning: `fs-la` (lib) generated 144 warnings
   Compiling frob-lie v0.0.1 (/private/tmp/frob-amberforest/room/t_025744/crates/frob-lie)
   Compiling frob-contact v0.0.1 (/private/tmp/frob-amberforest/room/t_025744/crates/frob-contact)
   Compiling frob-dyn v0.0.1 (/private/tmp/frob-amberforest/room/t_025744/crates/frob-dyn)
   Compiling frob-sense v0.0.1 (/private/tmp/frob-amberforest/room/t_025744/crates/frob-sense)
   Compiling frob-analyze v0.0.1 (/private/tmp/frob-amberforest/room/t_025744/crates/frob-analyze)
   Compiling frob-control v0.0.1 (/private/tmp/frob-amberforest/room/t_025744/crates/frob-control)
   Compiling frob-shield v0.0.1 (/private/tmp/frob-amberforest/room/t_025744/crates/frob-shield)
   Compiling frob-conformance v0.0.1 (/private/tmp/frob-amberforest/room/t_025744/crates/frob-conformance)
    Finished `test` profile [unoptimized] target(s) in 34.45s
     Running tests/ids_oracle.rs (/Volumes/SANDISK_SSD/build/vf-rch/amberforest-t4/debug/build/frob-conformance/09460e00aa246bdf/out/ids_oracle-09460e00aa246bdf)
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

### INT-FSIM-01 — `7e24946a50df` (pass, gate scope)

- **Foundation:** `FD-FSIM`
- **Record file:** `receipts/admissions/INT-FSIM-01/7e24946a50dfc9b170234d35073c25db4390d48c84b52c3960b15b47020d1c6a.json`
- **Status:** `pass`
- **Date:** `2026-12-22T18:00:38Z`
- **Attribution:** session=`AmberForest`, implemented_by=`BronzePelican, CopperDove, VioletFox, WhiteShore`
- **Repository commit / workspace:** `ea15ee6def3172e1fb602c48e20e2472d83e937a` (`core`)
- **Stack receipt:** `sr:3594396dccf3eaa2a15d447355892890af4ae2d1926a6fe8617da0a6f263f108`
- **Sibling pin:** `a6633996dbf760bef8ff164f0538180fd8b51eb8`
- **Toolchain:** `nightly-2026-08-31`
- **Harness receipt:** `null`
- **Covers:** crates=[fs-contact, fs-ga, fs-mbd, fs-query, fs-time], groups=[], tool=none
- **Command (exit 0):** `cargo test --locked -p frob-fsim --features referee --test referee -j 1`
- **Output blob:** `receipts/outputs/454f678c2f995d7a9592fbade8815f27bd8c05ba5ba19bc635f98cf2d8e80be8.txt`
- **Measured:** cold_check_s=449.811 s (target <= 3600 s); warm_check_s=5.636 s (target <= 3600 s); warm_touch_s=7.402 s (target <= 3600 s); peak_rss_bytes=10660577280 bytes (target <= 17179869184 bytes); max_single_process_rss_bytes=10610065408 bytes (target <= 17179869184 bytes); jobs=1 cores (target <= 8 cores); fsim_crates_compiled=47 crates (target >= 1 crates); fsim_lib_lines_compiled=2029538 lines (target >= 1 lines); fsim_crates_compiled_default=74 crates (target >= 1 crates); fsim_lib_lines_compiled_default=2734187 lines (target >= 1 lines); lockfile_packages_total=405 packages (target >= 1 packages); lockfile_packages_registry=218 packages (target >= 0 packages); asupersync_packages=1 packages (target == 1 packages); necessity_patch_removed_exit=0 exit_code (target == 0 exit_code); necessity_patch_removed_asupersync=2 packages (target == 2 packages); necessity_profiles_removed_exit=0 exit_code (target == 0 exit_code); necessity_salt_cleared_exit=101 exit_code (target >= 1 exit_code); g1_fd_digest=1 bool (target == 1 bool); g1_rollout_2s_digest=1 bool (target == 1 bool)
- **Controls:** `NC-INT-FSIM-01-unset-build-identity` (caught=true), `NC-INT-FSIM-01-ulp-perturbation` (caught=true), `NC-INT-FSIM-01-torque-perturbation` (caught=true), `NC-INT-FSIM-01-copied-fixture` (caught=true)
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
  - `bd006_predecessor_record` (`receipts/admissions/INT-FSIM-01/62f6b8c686d23917b4d6289e8b3358c897f97ca8df9492927f572ecf0a49a505.json`): `62f6b8c686d23917b4d6289e8b3358c897f97ca8df9492927f572ecf0a49a505 (BD-006 cold-check half recorded 2026-12-20T20:32:25Z at pin a6633996dbf760bef8ff164f0538180fd8b51eb8)`
  - `candidate_toolchain` (`rust-toolchain.toml`): `nightly-2026-08-31`
  - `oracle_toolchain` (`tests/fixtures/oracle/fsim/g1_fd_digest.capture.log`): `nightly-2026-07-06; rustc 1.99.0-nightly (3659db0d3 2026-07-05); cargo 1.99.0-nightly (2f0e7011e 2026-07-05); host x86_64-unknown-linux-gnu`
  - `candidate_g1_fd_digest` (`crates/frob-fsim/tests/referee.rs`): `44ffc5a7eac0a66cd51d8b6ab3d6181cc772425d82e2068f2ec7e7848a91da6a (matches oracle_g1_fd_digest bit-for-bit at pin a6633996dbf760bef8ff164f0538180fd8b51eb8)`
  - `oracle_g1_fd_digest` (`tests/fixtures/oracle/fsim/g1_fd_digest.toml`): `44ffc5a7eac0a66cd51d8b6ab3d6181cc772425d82e2068f2ec7e7848a91da6a (pin=a6633996dbf760bef8ff164f0538180fd8b51eb8; Unitree G1 30-link reference state, zero torques, gravity [0, 0, -9.80665] m/s^2)`
  - `candidate_g1_rollout_2s_digest` (`crates/frob-fsim/tests/referee.rs`): `9d813886041d95bfd232c67a4af1768add923b713e64c33368491b63edaf6ead (matches oracle_g1_rollout_2s_digest bit-for-bit at pin a6633996dbf760bef8ff164f0538180fd8b51eb8)`
  - `oracle_g1_rollout_2s_digest` (`tests/fixtures/oracle/fsim/g1_fd_digest.toml`): `9d813886041d95bfd232c67a4af1768add923b713e64c33368491b63edaf6ead (960 steps of h=1/480 s = 1.0/480.0, zero torques, contact-free Lie midpoint step)`
  - `oracle_capture_log_blake3` (`tests/fixtures/oracle/fsim/g1_fd_digest.capture.log`): `189f72fb75c99f7cac9e6998628e54a8ba333c9713a2d3340691dfe2ee8e5f68`
  - `oracle_digest_source_blake3` (`crates/frob-fsim/src/referee/digest.rs`): `4c8607f5daf1adc70fbc9725299e700a2796cf7e377e790836ab63261f91255d (byte-for-byte identical in frob-fsim and apps/frob-digest-probe)`
  - `oracle_capture_script_sha256` (`tools/oracle/fsim_g1_digest.sh`): `70670fa6d4c3325c24e2847d44c0ac741479b9289e94b85a79cc79adf83d4e3b`
  - `oracle_g1_model_facts` (`tests/fixtures/oracle/fsim/g1_fd_digest.toml`): `links=30, nq=36, nv=35, actuators=29, mass_kg=31.96314202, orientation_parameterization=unit-quaternion-wxyz (all 29 actuated joints revolute)`
  - `synthetic_digest_known_answer` (`crates/frob-fsim/tests/referee.rs`): `50-byte string (links=1, nq=1, nv=1, q=[1.0], v=[-0.0], tag=0x00) -> 8b709fdf8d41050ac2efa7d32f266637318db7a15e9d95be128822de6ebe0893; v=[+0.0] -> 9acf26e2bdc3aab4b074b73845a65de73a5640eef11b7e18a800af6d71786851 (independent Python + b3sum)`
  - `admission_schema_measure_num_note` (`schemas/admission.schema.json`): `frob.admission/1 types measured[].value and threshold as numeric MeasureNum (number|null), not 64-hex string; therefore g1_fd_digest and g1_rollout_2s_digest record numeric bool equality (1 == 1, matching KILL-FSIM N33a-10 has_both_halves) while exact 64-hex candidate and oracle digests, both toolchains, and capture_log_blake3 are recorded in facts_reread.`

```text
  |     ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^

warning: missing documentation for a struct field
  --> /private/tmp/frob-amberforest/room/frankensim/crates/fs-control/src/speed.rs:97:5
   |
97 |     pub achievable_torque_nm: f64,
   |     ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^

warning: missing documentation for a struct field
  --> /private/tmp/frob-amberforest/room/frankensim/crates/fs-control/src/speed.rs:98:5
   |
98 |     pub achievable_shaft_power_w: f64,
   |     ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^

warning: missing documentation for an associated function
   --> /private/tmp/frob-amberforest/room/frankensim/crates/fs-control/src/speed.rs:140:5
    |
140 |     pub fn new(parameters: SpeedControllerParameters) -> Result<Self, ControlError> {
    |     ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^

warning: missing documentation for a method
   --> /private/tmp/frob-amberforest/room/frankensim/crates/fs-control/src/speed.rs:186:5
    |
186 |     pub fn parameters(&self) -> SpeedControllerParameters {
    |     ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^

warning: missing documentation for a struct field
  --> /private/tmp/frob-amberforest/room/frankensim/crates/fs-control/src/thermal.rs:33:5
   |
33 |     pub full_output_temperature_k: f64,
   |     ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^

warning: missing documentation for a struct field
  --> /private/tmp/frob-amberforest/room/frankensim/crates/fs-control/src/thermal.rs:34:5
   |
34 |     pub trip_temperature_k: f64,
   |     ^^^^^^^^^^^^^^^^^^^^^^^^^^^

warning: missing documentation for a struct field
  --> /private/tmp/frob-amberforest/room/frankensim/crates/fs-control/src/thermal.rs:35:5
   |
35 |     pub reset_temperature_k: f64,
   |     ^^^^^^^^^^^^^^^^^^^^^^^^^^^^

warning: missing documentation for a struct field
  --> /private/tmp/frob-amberforest/room/frankensim/crates/fs-control/src/thermal.rs:42:5
   |
42 |     pub tripped: bool,
   |     ^^^^^^^^^^^^^^^^^

warning: missing documentation for a struct field
  --> /private/tmp/frob-amberforest/room/frankensim/crates/fs-control/src/thermal.rs:49:5
   |
49 |     pub next_state: ThermalDeratingState,
   |     ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^

warning: missing documentation for a struct field
  --> /private/tmp/frob-amberforest/room/frankensim/crates/fs-control/src/thermal.rs:58:5
   |
58 |     pub trip_started: bool,
   |     ^^^^^^^^^^^^^^^^^^^^^^

warning: missing documentation for a struct field
  --> /private/tmp/frob-amberforest/room/frankensim/crates/fs-control/src/thermal.rs:59:5
   |
59 |     pub reset_accepted: bool,
   |     ^^^^^^^^^^^^^^^^^^^^^^^^

warning: missing documentation for a struct field
  --> /private/tmp/frob-amberforest/room/frankensim/crates/fs-control/src/thermal.rs:60:5
   |
60 |     pub reset_blocked: bool,
   |     ^^^^^^^^^^^^^^^^^^^^^^^

warning: missing documentation for an associated function
  --> /private/tmp/frob-amberforest/room/frankensim/crates/fs-control/src/thermal.rs:79:5
   |
79 |     pub fn new(bands: &'a [ThermalDeratingBand]) -> Result<Self, ControlError> {
   |     ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^

warning: missing documentation for a method
   --> /private/tmp/frob-amberforest/room/frankensim/crates/fs-control/src/thermal.rs:100:5
    |
100 |     pub fn bands(&self) -> &'a [ThermalDeratingBand] {
    |     ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^

warning: `fs-control` (lib) generated 27 warnings
   Compiling fs-runtime v0.0.1 (/private/tmp/frob-amberforest/room/frankensim/crates/fs-runtime)
   Compiling fs-session v0.0.1 (/private/tmp/frob-amberforest/room/frankensim/crates/fs-session)
   Compiling fs-recompute v0.0.1 (/private/tmp/frob-amberforest/room/frankensim/crates/fs-recompute)
   Compiling frob-fsim v0.0.1 (/private/tmp/frob-amberforest/room/rec_vf/crates/frob-fsim)
    Finished `test` profile [unoptimized + debuginfo] target(s) in 6m 02s
     Running tests/referee.rs (/private/tmp/frob-amberforest/t2/debug/build/frob-fsim/2dea2c731f446caa/out/referee-2dea2c731f446caa)
```

### INT-FSIM-01 — `14bec933b9b3` (pass, first-use scope)

- **Foundation:** `FD-FSIM`
- **Record file:** `receipts/admissions/INT-FSIM-01/14bec933b9b3af1ee6de94ded8a0fef256a70fddc237ee806c6bcf0739d8b426.json`
- **Status:** `pass`
- **Date:** `2026-12-22T18:15:16Z`
- **Attribution:** session=`AmberForest`, implemented_by=`WhiteShore`
- **Repository commit / workspace:** `ed2e18c94d0fc945411c59f2b7195ea16f827dc8` (`core`)
- **Stack receipt:** `sr:3594396dccf3eaa2a15d447355892890af4ae2d1926a6fe8617da0a6f263f108`
- **Sibling pin:** `a6633996dbf760bef8ff164f0538180fd8b51eb8`
- **Toolchain:** `nightly-2026-08-31`
- **Harness receipt:** `null`
- **Covers:** crates=[fs-ga, fs-math, fs-qty, fs-rand, fs-blake3, fs-ivl, fs-simd, fs-exec, fs-evidence, fs-ad], groups=[], tool=none
- **Command (exit 0):** `cargo test --locked -p frob-fsim --test bedrock_admission`
- **Output blob:** `receipts/outputs/00f2a4f39d86fe4a142d81d3b90a87f387c47dd4b378e2b16821122797e53550.txt`
- **Measured:** bedrock_known_answers_passed=10 crates (target == 10 crates); bedrock_controls_caught=10 controls (target == 10 controls); bedrock_closure_crates=17 crates (target >= 10 crates); bedrock_closure_lib_lines=194648 lines (target >= 1 lines)
- **Controls:** `NC-INT-FSIM-01-bedrock-fs-blake3-bit-flip` (caught=true), `NC-INT-FSIM-01-bedrock-fs-rand-key-change` (caught=true), `NC-INT-FSIM-01-bedrock-fs-math-100ulp-perturbation` (caught=true), `NC-INT-FSIM-01-bedrock-fs-qty-length-plus-time-compile-fail` (caught=true), `NC-INT-FSIM-01-bedrock-fs-ivl-inward-rounding-mutant` (caught=true), `NC-INT-FSIM-01-bedrock-fs-simd-ordering-permutation-mutant` (caught=true), `NC-INT-FSIM-01-bedrock-fs-exec-context-ignoring-timeout` (caught=true), `NC-INT-FSIM-01-bedrock-fs-evidence-optimistic-composition-mutant` (caught=true), `NC-INT-FSIM-01-bedrock-fs-ad-missing-factor-derivative` (caught=true), `NC-INT-FSIM-01-bedrock-fs-ga-reversed-motor-order` (caught=true)
- **Re-read facts:**
  - `bedrock_closure_fsim_crate_count` (`crates/frob-fsim/contract.toml`): `17 FrankenSim crates in transitive closure of the 10 bedrock-direct crates (fs-ad, fs-alloc, fs-blake3, fs-detaudit, fs-evidence, fs-exec, fs-ga, fs-ivl, fs-la, fs-math, fs-obs, fs-qty, fs-rand, fs-simd, fs-soa, fs-soa-derive, fs-substrate); baseline 16 (+6.25% > 5% threshold recorded as finding); 0 production airlock group crates (fs-la and fs-detaudit belong only to dev-only harness)`
  - `bedrock_closure_lib_lines` (`../frankensim/crates`): `194648 library .rs lines across the 17 closure crates at exact FD-FSIM pin a6633996dbf760bef8ff164f0538180fd8b51eb8 (+20.90% vs 161000 baseline); 196892 lines on fast-forward host checkout 0ebecd4c (+22.29% vs baseline, same 17 crates); both exceed the 5% drift threshold and are recorded as findings`
  - `bedrock_closure_asupersync_and_frankentorch` (`Cargo.lock`): `1 asupersync package (0.7.0, path ../asupersync) and 0 FrankenTorch (ft-*) crates in the 10-crate bedrock-direct closure`
  - `bedrock_public_apis_exercised_at_pin` (`crates/frob-fsim/tests/bedrock_admission.rs`): `fs_blake3::hash_bytes; fs_rand::{StreamKey, Stream::{at, next_u64}}; fs_math::det::{sin, SIN_ULP_BUDGET}; fs_qty::{Length, Time, Area, Dims, QtyAny} + frob_core::qty::{Length, Time, Area, Checked}; fs_ivl::interval::Interval::{new, contains, encloses}; fs_simd::{ops, scalar::sum}; fs_exec::{TilePool::for_host, CancelGate, TileKernel, TilePlan, Cx::checkpoint, RunError::Cancelled}; fs_evidence::{Evidence::{exact, combine, certified}, NumericalCertificate::estimate, NumericalKind, Op, ProvenanceHash}; fs_ad::Dual64::{variable}; fs_ga::pga::{Motor::{identity, rotor, translator, compose, transform_point, unit_defect}, Point}`

```text
52 |     pub cells: Vec<CellId>,
   |     ^^^^^^^^^^^^^^^^^^^^^^

warning: missing documentation for a struct field
  --> /private/tmp/frob-amberforest/room/frankensim/crates/fs-mbd-material/src/thermal/heating/mechanism/motion/torsion.rs:53:5
   |
53 |     pub phases: Vec<EquilibriumPhaseState>,
   |     ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^

warning: missing documentation for a struct field
  --> /private/tmp/frob-amberforest/room/frankensim/crates/fs-mbd-material/src/thermal/heating/mechanism/motion/torsion.rs:54:5
   |
54 |     pub section: ConcentricTorsionalSection,
   |     ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^

warning: missing documentation for a struct field
  --> /private/tmp/frob-amberforest/room/frankensim/crates/fs-mbd-material/src/thermal/heating/mechanism/motion/torsion.rs:55:5
   |
55 |     pub twist_rad: f64,
   |     ^^^^^^^^^^^^^^^^^^

warning: missing documentation for a struct field
  --> /private/tmp/frob-amberforest/room/frankensim/crates/fs-mbd-material/src/thermal/heating/mechanism/motion/torsion.rs:56:5
   |
56 |     pub stiffness_nm_rad: f64,
   |     ^^^^^^^^^^^^^^^^^^^^^^^^^

warning: missing documentation for a struct field
  --> /private/tmp/frob-amberforest/room/frankensim/crates/fs-mbd-material/src/thermal/heating/mechanism/motion/torsion.rs:57:5
   |
57 |     pub viscous_resistance_nm_s: f64,
   |     ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^

warning: missing documentation for a struct field
  --> /private/tmp/frob-amberforest/room/frankensim/crates/fs-mbd-material/src/thermal/heating/mechanism/motion/torsion.rs:58:5
   |
58 |     pub generalized_torque_nm: f64,
   |     ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^

warning: missing documentation for a struct field
  --> /private/tmp/frob-amberforest/room/frankensim/crates/fs-mbd-material/src/thermal/heating/mechanism/motion/torsion.rs:59:5
   |
59 |     pub elastic_energy_j: f64,
   |     ^^^^^^^^^^^^^^^^^^^^^^^^^

warning: missing documentation for a struct field
  --> /private/tmp/frob-amberforest/room/frankensim/crates/fs-mbd-material/src/thermal/heating/mechanism/motion/torsion.rs:60:5
   |
60 |     pub dissipated_power_w: f64,
   |     ^^^^^^^^^^^^^^^^^^^^^^^^^^^

warning: missing documentation for a struct field
  --> /private/tmp/frob-amberforest/room/frankensim/crates/fs-mbd-material/src/thermal/heating/mechanism/motion/torsion/relaxation.rs:13:5
   |
13 |     pub properties: Vec<LayerRelaxationProperties>,
   |     ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^

warning: missing documentation for a struct field
  --> /private/tmp/frob-amberforest/room/frankensim/crates/fs-mbd-material/src/thermal/heating/mechanism/motion/torsion/relaxation.rs:14:5
   |
14 |     pub initial_spring_twists_rad: Vec<f64>,
   |     ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^

warning: missing documentation for a struct field
  --> /private/tmp/frob-amberforest/room/frankensim/crates/fs-mbd-material/src/thermal/heating/mechanism/motion/torsion/relaxation.rs:23:5
   |
23 |     pub branches: Vec<LayerRelaxationBranch>,
   |     ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^

warning: missing documentation for a struct field
  --> /private/tmp/frob-amberforest/room/frankensim/crates/fs-mbd-material/src/thermal/heating/mechanism/motion/torsion/relaxation.rs:24:5
   |
24 |     pub spring_twists_rad: Vec<f64>,
   |     ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^

warning: `fs-mbd-material` (lib) generated 357 warnings
   Compiling fs-fsim v0.0.1 (/private/tmp/frob-amberforest/room/frankensim/crates/fs-fsim)
   Compiling fs-ir v0.0.1 (/private/tmp/frob-amberforest/room/frankensim/crates/fs-ir)
   Compiling fs-runtime v0.0.1 (/private/tmp/frob-amberforest/room/frankensim/crates/fs-runtime)
   Compiling fs-session v0.0.1 (/private/tmp/frob-amberforest/room/frankensim/crates/fs-session)
   Compiling frob-fsim v0.0.1 (/private/tmp/frob-amberforest/room/rec_vf/crates/frob-fsim)
    Finished `test` profile [unoptimized + debuginfo] target(s) in 6m 42s
     Running tests/bedrock_admission.rs (/private/tmp/frob-amberforest/t2/debug/build/frob-fsim/416dccd6bf9d612a/out/bedrock_admission-416dccd6bf9d612a)
```

### INT-FSQL-01 — `e58ab471a977` (pass, gate scope)

- **Foundation:** `FD-FSQL`
- **Record file:** `receipts/admissions/INT-FSQL-01/e58ab471a97769fd20e2f168265a5bbb7ee5a6abf21f695beba5e6f0d8c947b6.json`
- **Status:** `pass`
- **Date:** `2026-12-22T20:47:06Z`
- **Attribution:** session=`VioletFox`, implemented_by=`BrownHeron, WhiteShore`
- **Repository commit / workspace:** `7d11bf59d98eb85d21c3f46e8f5cad4f0cf22445` (`core`)
- **Stack receipt:** `sr:bd868d9723ae5bcba5f25872355981d2cd207eb7746c1997a507229b065be947`
- **Sibling pin:** `e4d0f499f56de08c4c65c1a53b13ffe33ea69612`
- **Toolchain:** `nightly-2026-08-31`
- **Harness receipt:** `null`
- **Covers:** crates=[fs-ledger, fsqlite, fsqlite-ast, fsqlite-btree, fsqlite-core, fsqlite-error, fsqlite-ext-fts5, fsqlite-ext-icu, fsqlite-ext-json, fsqlite-ext-misc, fsqlite-ext-rtree, fsqlite-func, fsqlite-mvcc, fsqlite-observability, fsqlite-pager, fsqlite-parser, fsqlite-planner, fsqlite-types, fsqlite-vdbe, fsqlite-vfs, fsqlite-wal], groups=[], tool=none
- **Command (exit 0):** `cargo test -p frob-fsim --test ledger_forced_kill -- --ignored forced_kill_100`
- **Output blob:** `receipts/outputs/3f62d6d886f7fd6609d36b94bf1cc7df3c6dd780d5021a616bd43ab7e85977b7.txt`
- **Measured:** forced_kill_trials_passed=100 trials (target == 100 trials); kill_during_recovery_trials_passed=10 trials (target == 10 trials)
- **Controls:** `NC-INT-FSQL-01-split-writer` (caught=true), `NC-INT-FSQL-01-row-swap-skip-chain` (caught=true)
- **Re-read facts:**
  - `journal_mode_at_pin` (`../frankensim/crates/fs-ledger/src/lib.rs`): `PRAGMA journal_mode=WAL (applied in fs_ledger::Ledger::open at line 3725, FD-FSIM pin a6633996dbf760bef8ff164f0538180fd8b51eb8)`
  - `synchronous_level_at_pin` (`../frankensim/crates/fs-ledger/src/lib.rs`): `PRAGMA synchronous=FULL (fsync-before-publish durability applied in fs_ledger::Ledger::open at line 3726; SIGKILL tests process death only, no power-loss claim at M0)`
  - `busy_timeout_and_foreign_keys_at_pin` (`../frankensim/crates/fs-ledger/src/lib.rs`): `PRAGMA busy_timeout=5000 and PRAGMA foreign_keys=ON (lines 3727-3728); frob_fsim::ledger enforces single-writer exclusion via OS file lock + process mutex honoring OpenOptions::busy_timeout`
  - `fs_ledger_schema_version` (`../frankensim/crates/fs-ledger/src/schema.rs`): `SCHEMA_VERSION = 21 (refuses newer PRAGMA user_version before writing; frob_fsim::ledger additionally stores and enforces M0 SchemaVersion before any write)`
  - `frankensqlite_revision_and_version` (`../frankensqlite/crates/fsqlite/Cargo.toml`): `fsqlite 0.6.0 (20 fsqlite* packages in Cargo.lock); franken-stack.lock FD-FSQL pin e4d0f499f56de08c4c65c1a53b13ffe33ea69612; workspace toolchain nightly-2026-08-31; 20 dev opt-level=1 overrides in root Cargo.toml`
  - `asupersync_observation_fd_asup_01` (`Cargo.lock`): `1 asupersync package resolved in core Cargo.lock with feature ledger enabled: 0.7.0 (path ../asupersync, FD-ASUP pin 4a12520dedb342dc2810cbe8af877efaa77e858e); satisfies single-asupersync observation for BD-009 / gate INT-ASUP-01`
  - `uninterrupted_reference_digest_seed_0` (`tests/admission/recompute_int_fsql_01_chain.py`): `seed=0, N=200, k=8 golden BLAKE3 chain digest 622fea544d7e709ed724e853d5a25c356584618a00b9e0d02bcd3395d5994b53 (independently verified against b3sum)`

```text
t field
  --> /Volumes/SANDISK_SSD/tmp/claude-501/vf/room/frankensim/crates/fs-control/src/speed.rs:96:5
   |
96 |     pub next_state: SpeedControllerState,
   |     ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^

warning: missing documentation for a struct field
  --> /Volumes/SANDISK_SSD/tmp/claude-501/vf/room/frankensim/crates/fs-control/src/speed.rs:97:5
   |
97 |     pub achievable_torque_nm: f64,
   |     ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^

warning: missing documentation for a struct field
  --> /Volumes/SANDISK_SSD/tmp/claude-501/vf/room/frankensim/crates/fs-control/src/speed.rs:98:5
   |
98 |     pub achievable_shaft_power_w: f64,
   |     ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^

warning: missing documentation for an associated function
   --> /Volumes/SANDISK_SSD/tmp/claude-501/vf/room/frankensim/crates/fs-control/src/speed.rs:140:5
    |
140 |     pub fn new(parameters: SpeedControllerParameters) -> Result<Self, ControlError> {
    |     ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^

warning: missing documentation for a method
   --> /Volumes/SANDISK_SSD/tmp/claude-501/vf/room/frankensim/crates/fs-control/src/speed.rs:186:5
    |
186 |     pub fn parameters(&self) -> SpeedControllerParameters {
    |     ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^

warning: missing documentation for a struct field
  --> /Volumes/SANDISK_SSD/tmp/claude-501/vf/room/frankensim/crates/fs-control/src/thermal.rs:33:5
   |
33 |     pub full_output_temperature_k: f64,
   |     ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^

warning: missing documentation for a struct field
  --> /Volumes/SANDISK_SSD/tmp/claude-501/vf/room/frankensim/crates/fs-control/src/thermal.rs:34:5
   |
34 |     pub trip_temperature_k: f64,
   |     ^^^^^^^^^^^^^^^^^^^^^^^^^^^

warning: missing documentation for a struct field
  --> /Volumes/SANDISK_SSD/tmp/claude-501/vf/room/frankensim/crates/fs-control/src/thermal.rs:35:5
   |
35 |     pub reset_temperature_k: f64,
   |     ^^^^^^^^^^^^^^^^^^^^^^^^^^^^

warning: missing documentation for a struct field
  --> /Volumes/SANDISK_SSD/tmp/claude-501/vf/room/frankensim/crates/fs-control/src/thermal.rs:42:5
   |
42 |     pub tripped: bool,
   |     ^^^^^^^^^^^^^^^^^

warning: missing documentation for a struct field
  --> /Volumes/SANDISK_SSD/tmp/claude-501/vf/room/frankensim/crates/fs-control/src/thermal.rs:49:5
   |
49 |     pub next_state: ThermalDeratingState,
   |     ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^

warning: missing documentation for a struct field
  --> /Volumes/SANDISK_SSD/tmp/claude-501/vf/room/frankensim/crates/fs-control/src/thermal.rs:58:5
   |
58 |     pub trip_started: bool,
   |     ^^^^^^^^^^^^^^^^^^^^^^

warning: missing documentation for a struct field
  --> /Volumes/SANDISK_SSD/tmp/claude-501/vf/room/frankensim/crates/fs-control/src/thermal.rs:59:5
   |
59 |     pub reset_accepted: bool,
   |     ^^^^^^^^^^^^^^^^^^^^^^^^

warning: missing documentation for a struct field
  --> /Volumes/SANDISK_SSD/tmp/claude-501/vf/room/frankensim/crates/fs-control/src/thermal.rs:60:5
   |
60 |     pub reset_blocked: bool,
   |     ^^^^^^^^^^^^^^^^^^^^^^^

warning: missing documentation for an associated function
  --> /Volumes/SANDISK_SSD/tmp/claude-501/vf/room/frankensim/crates/fs-control/src/thermal.rs:79:5
   |
79 |     pub fn new(bands: &'a [ThermalDeratingBand]) -> Result<Self, ControlError> {
   |     ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^

warning: missing documentation for a method
   --> /Volumes/SANDISK_SSD/tmp/claude-501/vf/room/frankensim/crates/fs-control/src/thermal.rs:100:5
    |
100 |     pub fn bands(&self) -> &'a [ThermalDeratingBand] {
    |     ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^

warning: `fs-voi` (lib) generated 8 warnings
warning: `fs-govern` (lib) generated 71 warnings
warning: `fs-control` (lib) generated 27 warnings
    Finished `test` profile [unoptimized] target(s) in 2.44s
     Running tests/ledger_forced_kill.rs (/Volumes/VioletFoxBuild/target9/debug/build/frob-fsim/c78dcd158d9bbdbe/out/ledger_forced_kill-c78dcd158d9bbdbe)
```
