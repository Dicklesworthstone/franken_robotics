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
| `tools/oracle/analytic/pendulum_period.sh` | `analytic-derivations` | `crates/frob-conformance/fixtures/pendulum_period.toml` | `tools/oracle/analytic/pendulum_period.sh --pin "docs/derivations/" --out crates/frob-conformance/fixtures/pendulum_period.toml` |
| `tools/oracle/fsim_g1_digest.sh` | `frankensim-intree-g1` | `tests/fixtures/oracle/fsim/g1_fd_digest.toml` | `tools/oracle/fsim_g1_digest.sh --pin "08e9195c6faea3363377b7fdfb6d6b07f5b552f3" --out tests/fixtures/oracle/fsim/g1_fd_digest.toml` |
| `tools/oracle/marrow_fsga_capture/src/main.rs` | `frankensim-referee` | `tests/fixtures/oracle/marrow/po_marrow_01.frobfix` | `cargo run --manifest-path tools/oracle/marrow_fsga_capture/Cargo.toml -- --out tests/fixtures/oracle/marrow/po_marrow_01.frobfix` |

## MuJoCo reference robot captures

The Go2 model record in `models.toml` names the model commit and the SHA-256 of its licence. On Linux x86-64 with Python 3.12 and the registered MuJoCo 3.2.7 native library, run these commands from the repository root. The model checkout can be at a different revision as long as it contains the recorded commit. The scripts read the model and its meshes from that Git object.

```bash
git clone --filter=blob:none --no-checkout https://github.com/google-deepmind/mujoco_menagerie.git ../menagerie
out=$(mktemp -d)
oracle=tools/oracle/mujoco-c-f64
model=(--checkout ../menagerie --robot go2 --pin 3.2.7)
python "$oracle/sample_configs.py" "${model[@]}" --seed 19 --count 10000 \
    --velocity-limit 1 --force-limit 2 --out "$out/configs.19.bin"
python "$oracle/capture_fk.py" "${model[@]}" --configs "$out/configs.19.bin" --out "$out/fk.fixture"
python "$oracle/capture_fd.py" "${model[@]}" --configs "$out/configs.19.bin" --out "$out/fd.fixture"
```

Each file begins with one UTF-8 JSON line followed by a dense little-endian binary64 payload. Configuration rows contain `qpos`, `qvel`, then generalized applied force in native coordinate order. Velocity and force limits accept either one absolute bound or one per velocity coordinate. Free-base translations and unbounded slides stay at their model reference values. Free orientations are sampled uniformly on SO(3), limited scalar joints within their declared intervals, and unbounded hinges over one turn. The seed fixes the stream and the binary file fixes the inputs for both captures.

FK rows contain one position and one wxyz orientation per robot body in body-ID order. FD rows contain accelerations per velocity coordinate, including gravity and model passive forces, with contacts, constraints and actuators disabled. The fixture headers give the column layout, units, model commit, input and code hashes, engine digest and admission status. Scratch captures are available while the oracle is undergoing admission. Publishing fixtures under `tests/fixtures/oracle/` requires the admitted registry row.
