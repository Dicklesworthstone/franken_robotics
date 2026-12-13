#!/bin/bash
# e2e: bead=frob-g1-worker-reference-m9tcz milestone=M0 labels=fsim,oracle seed=38 timeout_s=3600 needs=cpu
# Diagnostic only. The complete worker chunk digest belongs to BD-038.
set -euo pipefail
# shellcheck source=scripts/e2e/lib.sh
source "$(cd "$(dirname "$0")" && pwd -P)/lib.sh"
cd "$E2E_REPO_ROOT" || exit 1
e2e_init fsim_g1_reference frob-g1-worker-reference-m9tcz "$@"
if [ "${E2E_DRY_RUN:-0}" = 1 ]; then exit 77; fi

oracle="$E2E_REPO_ROOT/tools/oracle/fsim_g1_reference.py"
pin="$(python3 -B -c 'import sys, tomllib
with open(sys.argv[1], "rb") as f:
    print(next(s["git_rev"] for s in tomllib.load(f)["foundation"] if s["id"]=="FD-FSIM"))' \
    "$E2E_REPO_ROOT/franken-stack.lock")"
e2e_step protocol "Check streaming comparisons, bad inputs and protected files"
e2e_cmd --name unit -- env "PYTHONPATH=$E2E_REPO_ROOT" python3 -B -m unittest -v tools.oracle.test_fsim_g1_reference
e2e_assert_eq unit_exit "$E2E_LAST_EXIT" 0
if [ "$E2E_LAST_EXIT" != 0 ]; then exit 1; fi
e2e_cmd --name wrong_pin --expect-exit 3 -- python3 -B "$oracle" capture --pin invalid
e2e_assert_eq pin_exit "$E2E_LAST_EXIT" 3
e2e_assert_json pin_refused /status invalid
e2e_assert_json pin_reason /reason "pin mismatch between request, stack or G1 fixture"
e2e_cmd --name wrong_seed --expect-exit 3 -- python3 -B "$oracle" capture --pin "$pin" --seed 39
e2e_assert_eq seed_exit "$E2E_LAST_EXIT" 3
e2e_assert_json seed_refused /status invalid
e2e_assert_json seed_reason /reason "BD-038 requires seed 38"

args=(--pin "$pin" --seed "$E2E_SEED")
traces=()
if [ "${1:-}" = --self-test ]; then
    e2e_step synthetic "Offline protocol self-test only, no dynamics"
    traces=("$E2E_WORK_DIR/a.bin" "$E2E_WORK_DIR/b.bin")
    controls="$E2E_WORK_DIR/controls.f64le"
    e2e_cmd --name example -- env "PYTHONPATH=$E2E_REPO_ROOT" python3 -B -c 'import sys
from tools.oracle.test_fsim_g1_reference import ref, synthetic_projection
_, controls, header, frames = synthetic_projection()
with open(sys.argv[1], "xb") as f:
    f.write(controls)
for path in sys.argv[2:]:
    with open(path, "xb") as f:
        f.write(ref.canonical(header))
        f.write(frames)' "$controls" "${traces[@]}"
    e2e_assert_eq example_exit "$E2E_LAST_EXIT" 0
else
    e2e_step upstream "Two fresh pinned exports, original 960-step oracle and independent 2000-step captures"
    for run in first second; do
        e2e_cmd --name "$run" --expect-exit 0,4 -- /bin/bash "$E2E_REPO_ROOT/scripts/lib/envelope.sh" \
            run --wall-s 1750 --cores 4 -- python3 -B "$oracle" capture "${args[@]}"
        if [ "$E2E_LAST_EXIT" = 4 ]; then
            e2e_skip "Blocked upstream capture. See $run stderr and RCH job log."
            exit 77
        fi
        e2e_assert_eq "capture_$run" "$E2E_LAST_EXIT" 0
        if [ "$E2E_LAST_EXIT" != 0 ]; then exit 1; fi
        e2e_assert_json "original_$run" /legacy_steps 960
        e2e_assert_json "status_$run" /status captured
        e2e_assert_json "worker_$run" /worker_exit 0
        traces+=("$(e2e_get /trace)")
        if [ "$run" = first ]; then
            first="$E2E_LAST_STDOUT"
        else
            for key in probe_lock_sha256 platform stack_sha256 root_lock_sha256 receipt_blake3 \
                probe_sha256 model_source_sha256 projection/control_sha256; do
                e2e_assert_eq "${key##*/}" "$(e2e_get --file "$first" "/$key")" "$(e2e_get "/$key")"
            done
        fi
    done
    controls="$(e2e_get /controls)"
fi
if [ "${traces[0]}" = "${traces[1]}" ]; then
    printf 'Expected two independent captures, both returned %s\n' "${traces[0]}" >&2
    exit 1
fi

e2e_step compare "Match q and v, reject changed controls and locate a low bit flipped at tick 250"
e2e_cmd --name equal -- python3 -B "$oracle" compare "${args[@]}" "${traces[@]}"
e2e_assert_eq equality_exit "$E2E_LAST_EXIT" 0
e2e_assert_json comparison /status equal
e2e_assert_json samples /ticks 2000
changed="$E2E_WORK_DIR/changed.bin"
wrong_input="$E2E_WORK_DIR/wrong_input.bin"
e2e_cmd --name flip -- python3 -B -c 'import hashlib,json,shutil,sys
with open(sys.argv[1], "rb") as src, open(sys.argv[2], "xb") as dst:
    header = src.readline()
    dst.write(header)
    dst.write(src.read(24 + 250 * 71 * 8 + 24))
    bits = int.from_bytes(src.read(8), "little")
    dst.write((bits ^ 1).to_bytes(8, "little"))
    shutil.copyfileobj(src, dst)
with open(sys.argv[3], "rb") as src, open(sys.argv[4], "x") as dst:
    controls = bytearray(src.read())
    controls[0] ^= 1
    wrong = json.loads(header)
    wrong["control_sha256"] = hashlib.sha256(controls).hexdigest()
    # No state follows. A reader that touches samples first must fail this test.
    print(json.dumps(wrong, sort_keys=True, separators=(",", ":")), file=dst)
print(json.dumps({"before": f"{bits:016x}", "after": f"{bits ^ 1:016x}"}))' \
    "${traces[1]}" "$changed" "$controls" "$wrong_input"
e2e_assert_eq flip_exit "$E2E_LAST_EXIT" 0
before="$(e2e_get /before)"
after="$(e2e_get /after)"
e2e_cmd --name wrong_input --expect-exit 3 -- python3 -B "$oracle" compare "${args[@]}" "${traces[0]}" "$wrong_input"
e2e_assert_eq input_exit "$E2E_LAST_EXIT" 3
e2e_assert_json input_reason /reason "right: input mismatch at control_sha256"
e2e_cmd --name changed --expect-exit 2 -- python3 -B "$oracle" compare "${args[@]}" "${traces[0]}" "$changed"
e2e_assert_eq different_exit "$E2E_LAST_EXIT" 2
e2e_assert_json changed_window /window 1
e2e_assert_json changed_tick /tick 250
e2e_assert_json changed_field /field q.base_x
e2e_assert_json original_bits /left_bits "$before"
e2e_assert_json changed_bits /right_bits "$after"
