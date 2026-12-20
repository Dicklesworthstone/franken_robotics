# Oracle Capture Scripts (`tools/oracle/`)

Every fixture in `tests/fixtures/oracle/` and `crates/frob-conformance/fixtures/`
is produced exclusively by a capture script under `tools/oracle/<oracle>/<fixture>.sh`
(or the oracle's own language, run out of process) — never regenerated from any
FrankenRobotics build product (`INV-GAUNT-01`, `N38a-04`, `GATE-GAUNT-05`).

## Script contract

Every capture script under `tools/oracle/`:
1. Accepts `--pin <pin>` and `--out <fixture.toml>`.
2. Prints the installed oracle tool's version string.
3. Refuses to run (non-zero exit) when the installed version or pin differs from `--pin`.
4. Declares no workspace build product (`target/`, `crates/`, `frob`, `frobd`, `frob-mcp`, `frob-verify`) in its inputs (`# inputs:`).
5. Writes a `kind = "oracle"` fixture with `oracle`, `pin`, `captured`, `script` (path + SHA-256), `inputs` (paths + SHA-256), `units`, `tolerance_note`, and whole-file `bytes_sha256`.

## Registered scripts

| Script | Oracle | Fixture | Reproduction command (from an empty machine) |
|---|---|---|---|
| `tools/oracle/key_order_pair.py` | `b3sum` | `tests/fixtures/oracle/key_order_pair.toml` | `python3 tools/oracle/key_order_pair.py --pin 1.8.7 --out "$BIG_SCRATCH/key_order_pair.toml"` (Python 3.11+, fresh output path) |
| `tools/oracle/analytic/pendulum_period.sh` | `analytic-derivations` | `crates/frob-conformance/fixtures/pendulum_period.toml` | `tools/oracle/analytic/pendulum_period.sh --pin "docs/derivations/" --out crates/frob-conformance/fixtures/pendulum_period.toml` |
| `tools/oracle/fsim_g1_digest.sh` | `frankensim-intree-g1` | `tests/fixtures/oracle/fsim/g1_fd_digest.toml` | `tools/oracle/fsim_g1_digest.sh --pin "a6633996dbf760bef8ff164f0538180fd8b51eb8" --out tests/fixtures/oracle/fsim/g1_fd_digest.toml` |
| `tools/oracle/marrow_fsga_capture/src/main.rs` | `frankensim-referee` | `tests/fixtures/oracle/marrow/po_marrow_01.frobfix` | `cargo run --manifest-path tools/oracle/marrow_fsga_capture/Cargo.toml -- --oracle-pin "a6633996dbf760bef8ff164f0538180fd8b51eb8" --frankensim-commit "a6633996dbf760bef8ff164f0538180fd8b51eb8" --date 2026-12-19 --out tests/fixtures/oracle/marrow/po_marrow_01.frobfix` |

## Comparing G1 state traces

The in-tree probe's `--project-g1` mode runs the catalog model directly in a
pinned FrankenSim export. Use Python 3.11 or newer and `b3sum`. This diagnostic
keeps the registered BD-007 producer and its recorded hash intact. It accepts
no fixture output path. Each RCH job uses fresh scratch and a fresh target.

Run `scripts/e2e/fsim_g1_reference.sh --self-test` for the protocol and refusal
tests. For central verification, run the same script without `--self-test`.
Each of two independent captures also runs
the original 960 steps at 1/480 s and checks both frozen digests.

BD-038 uses the 464,000 bytes returned by `fsim_g1_reference.schedule()`.
Starting at the owner-approved seed 38, advance SplitMix64 once per joint in
`payload.layout.joint_names` order, then advance to the next tick. Each torque
is (high 16 bits − 32768) × 2⁻²⁸ N·m, stored as little-endian binary64 in
`controls.f64le`. The 2,000 rows of 29 torques have SHA-256
`4103524a2de87c701ce34ea3339ce6303c59e0dae8fb20c76d49499529bcb5c7`.
Capture and comparison reject other seeds. The initial pose is identity
with zero joint coordinates and velocities. Gravity is −9.80665 m/s² on z.

The original 2⁻²⁰ scale exceeded the right wrist yaw limit at tick 301
on FrankenSim `08e9195c` (−1.6161849144547444 rad, lower limit −1.614429558).
The owner approved dividing every torque by 256. The regression test
reconstructs the original bytes and checks that comparison rejects their
hash before reading state samples.

To compare a second trace against a capture, use the FD-FSIM revision from
`franken-stack.lock` and the same seed as the capture.

```sh
python3 -B tools/oracle/fsim_g1_reference.py compare --pin "$pin" \
    --seed 38 "$first" "$second"
```

Each `states.bin` starts with one compact, sorted JSON line ending in LF.
Use the `projection` object from the capture result as the header. It binds
the two source revisions, model, layout, columns, timestep, sample convention,
seed and control hash. Eight windows follow. Each begins with three
little-endian u64 values (index, first tick, count) equal to (i, 250i, 250).
For each of the 36 q columns and then each of the 35 v columns in header order,
write 250 consecutive little-endian binary64 values in the fixture's SI units.
Tick 0 follows the first millisecond of integration. Tick 1999 is included.

Exit 0 means equal, 2 reports the earliest different tick, column and both
bit patterns, 3 rejects invalid inputs and 4 indicates blocked execution.
Events, energy ledger and worker digest are unavailable. Equality establishes
only the common state projection. BD-038 still owns the full job, event-sensitive
digest, worker restarts, wrong-pin check and overhead measurement.

## MuJoCo reference robot captures

The records in `models.toml` name each model commit and the SHA-256 of its licence. On Linux x86-64 with Python 3.12 and the registered MuJoCo 3.2.7 native library, run these commands from the repository root. The model checkout can be at a different revision as long as it contains the recorded commit. The scripts read the model and its meshes from that Git object.

| `--robot` | Reference body | Compiled robot bodies | Velocity coordinates |
|---|---|---:|---:|
| `go2` | Unitree Go2 quadruped | 13 | 18 |
| `g1` | Unitree G1 Menagerie 29-actuator humanoid | 30 | 35 |
| `h1` | Unitree H1 humanoid | 20 | 25 |
| `stretch3` | Hello Robot Stretch 3 differential-drive mobile manipulator | 37 | 26 |
| `tiago` | PAL TIAGo single arm, two driven wheels and casters | 23 | 28 |
| `tiago-dual` | PAL TIAGo++ dual arm, four-wheel omnidirectional base | 26 | 31 |

Stretch 3 uses its original upstream release, which supports the pinned engine. Newer versions of its mesh description require MuJoCo 3.3.0. For the PAL robots, the entries are the motor variants including their shared robot files. These captures cover link geometry and contact-free mechanics. Wheel traction and roller contact require separate experiments.

The G1 capture records 30 robot bodies totaling 33.341142 kg. Upstream Menagerie derived this MJCF from Unitree's `g1_29dof_rev_1_0.xml`. The vendor `g1_29dof_mode_11.urdf` at `unitree_ros` revision `7d6075f7` has 38 links totaling 33.34014202 kg. The built-in Rust referee uses a reduced catalog model. New FK and FD headers carry the compiled body hierarchy, individual masses, dimensions and actuator count so each comparison can identify its model.

```bash
git clone --filter=blob:none --no-checkout https://github.com/google-deepmind/mujoco_menagerie.git ../menagerie
out=$(mktemp -d)
oracle=tools/oracle/mujoco-c-f64
model=(--checkout ../menagerie --robot go2 --pin 3.2.7)
python "$oracle/sample_configs.py" "${model[@]}" --seed 19 --count 10000 \
    --velocity-limit 1 --force-limit 2 --out "$out/configs.19.bin"
python "$oracle/capture_fk.py" "${model[@]}" --configs "$out/configs.19.bin" --out "$out/fk.fixture"
python "$oracle/capture_fd.py" "${model[@]}" --configs "$out/configs.19.bin" --out "$out/fd.fixture"
python scripts/admission/check_robot_dynamics.py --checkout ../menagerie --robot go2 \
    --configs "$out/configs.19.bin" --fk "$out/fk.fixture" --fd "$out/fd.fixture"
```

Each file begins with one UTF-8 JSON line followed by a dense little-endian binary64 payload. Configuration rows contain `qpos`, `qvel`, then generalized applied force in native coordinate order. Velocity and force limits accept either one absolute bound or one per velocity coordinate. Free-base translations and unbounded slides stay at their model reference values. Free orientations are sampled uniformly on SO(3), limited scalar joints within their declared intervals, and unbounded hinges over one turn. The seed fixes the stream and the binary file fixes the inputs for both captures.

FK rows contain one position and one wxyz orientation per robot body in body-ID order. FD rows contain accelerations per velocity coordinate, including gravity and model passive forces, with contacts, constraints and actuators disabled. The fixture headers give the column layout, units, model commit, input and code hashes, engine digest and admission status. Scratch captures are available while the oracle is undergoing admission. Publishing fixtures under `tests/fixtures/oracle/` requires the admitted registry row.

## Contact trajectories

### Static loads at a robot pose

The pose exporter evaluates how much vertical payload or horizontal holding force a specified site can carry in a fixed stance. This example uses the Go2 `home` keyframe, its four foot material points, and its native motor limits. Check out the model revision in `models.toml`. The example supplies illustrative per-foot ratings of 80 N and a friction coefficient of 0.5. Install NumPy and SciPy alongside the pinned MuJoCo engine.

```sh
out=$(mktemp -d)
python tools/oracle/rerun/export_mujoco_poses.py ../menagerie/unitree_go2/go2.xml \
    tools/oracle/rerun/examples/go2_home.json "$out/go2" \
    --support-plane-z -0.0183725 --payload-at-site imu --hold-at-site imu --hold-direction 1 0
```

The pose JSON includes the individual foot reactions, motor commands and generalized force residuals. The payload and horizontal load are separate experiments starting from the same unloaded pose. Positive horizontal force points in the supplied world XY direction. These capacities apply to the specified contact points, friction, ratings and static posture.

### Dynamic contact traces

Capture the two N18a-20 reference experiments using the same pinned engine. Each fixture contains 1,001 samples at 1 ms intervals, from release through rest. At every sample the ground reaction, depth, contact count, body position and linear velocity refer to the same instant. Forces are in world coordinates and act on the moving body.

```sh
out=$(mktemp -d)
python tools/oracle/mujoco-c-f64/capture_contact.py --case box-slide --pin 3.2.7 --out "$out/box.fixture"
python tools/oracle/mujoco-c-f64/capture_contact.py --case sphere-rest --pin 3.2.7 --out "$out/sphere.fixture"
```

The 1 kg box slides diagonally from 2 m/s on a surface with friction coefficient 0.8. The pinned solver intermittently separates the box from the plane after release. Its 40–160 ms deceleration is 8.040 m/s², outside the 1% target around μg = 7.848 m/s². The recorded contact impulse explains the velocity change. Full travel is 0.25410 m, within 0.3% of the constant-load prediction. The header reports both measurements so comparisons can distinguish them. In the second scene, the 2 kg sphere falls 50 mm before contact. Its settled penetration is 0.3924 mm at 19.62 N. Both are solver references for comparison with another implementation.
