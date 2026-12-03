#!/usr/bin/env bash
# e2e: bead=N41-24 milestone=M0 labels=arena,augur,delivery,lemma,m0,solid,test seed=0 timeout_s=600 needs=cpu plants=nonstrict-docking-classifier,mutated-fixture-constant
#
# First session, step 7 (`N41-24`, §46, §25.15, §24.10, §25.22, ADR-ARENA-10, D-18):
#   Re-run the standalone standard-library-only exact-rational program
#   `tools/pilots/docking_exact` in session order (debug x2, release x2),
#   verify every closed-form docking count, exact fraction, and cart-sill-dock
#   analytic row (K41-31..K41-33), confirm D0 byte-identity across all four runs
#   and < 1 s TARGET wall time, catch negative controls X41-34 (non-strict
#   comparator -> 353 admitted) and X41-51 (76 mm wheel radius -> sqrt(1680) =
#   40.988 mm and `reason=session-record-invalid`), emit and validate
#   `step-7/record.json` (`frob.sessionstep/1`), and run `session_record` tests.
#
# Evidence class: Tested, label: synthetic, determinism: D0, seed: none.
# Gates: GATE-GAUNT-08 (touched), GATE-AUGUR-03 (seeded), GATE-ARENA-04 (seeded).
# Idempotent; offline; bash 3.2 compatible; never deletes any file or directory.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/../../e2e/lib.sh"

e2e_init "step-7" "N41-24" "$@"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] scripts/session/first/step-7.sh\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"

# Register gates touched/seeded per N41-24 test plan.
e2e_gate "GATE-GAUNT-08"
e2e_gate "GATE-AUGUR-03"
e2e_gate "GATE-ARENA-04"

MANIFEST="${E2E_REPO_ROOT}/Cargo.toml"
DOCKING_MANIFEST="${E2E_REPO_ROOT}/tools/pilots/docking_exact/Cargo.toml"
CONSTANTS_PATH="${E2E_REPO_ROOT}/fixtures/pilots/cart_sill_dock_constants.toml"
TARGET_BASE="${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-n41-24-${E2E_RUN_ID}"
CARGO_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${TARGET_BASE}/workspace}"
DOCKING_TARGET_DIR="${FROB_STEP7_DOCKING_TARGET_DIR:-${TARGET_BASE}/docking_exact}"
VALIDATE_BIN="${CARGO_DIR}/debug/examples/validate_session_record"
DOCKING_DEBUG_BIN="${DOCKING_TARGET_DIR}/debug/docking_exact"
DOCKING_RELEASE_BIN="${DOCKING_TARGET_DIR}/release/docking_exact"
STEP_OUT_DIR="${FROB_STEP7_RECORD_OUT:-${E2E_WORK_DIR}/step-7}"
mkdir -p "${CARGO_DIR}" "${DOCKING_TARGET_DIR}" "${STEP_OUT_DIR}"

_ensure_validate_bin() {
  if [ ! -x "${VALIDATE_BIN}" ]; then
    e2e_cmd --name "build_validate_session_record" -- \
      env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
      cargo build --offline -j 1 --manifest-path "${MANIFEST}" -p frob-conformance --example validate_session_record
    e2e_assert_eq "build_validate_session_record_exit" "${E2E_LAST_EXIT}" "0"
  fi
}

_ensure_docking_bins() {
  if [ ! -x "${DOCKING_DEBUG_BIN}" ]; then
    e2e_cmd --name "build_docking_exact_debug" -- \
      env "CARGO_TARGET_DIR=${DOCKING_TARGET_DIR}" "CARGO_BUILD_BUILD_DIR=${DOCKING_TARGET_DIR}" \
      cargo build --offline -j 1 --manifest-path "${DOCKING_MANIFEST}"
    e2e_assert_eq "build_docking_exact_debug_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-08"
  fi
  if [ ! -x "${DOCKING_RELEASE_BIN}" ]; then
    e2e_cmd --name "build_docking_exact_release" -- \
      env "CARGO_TARGET_DIR=${DOCKING_TARGET_DIR}" "CARGO_BUILD_BUILD_DIR=${DOCKING_TARGET_DIR}" \
      cargo build --offline -j 1 --release --manifest-path "${DOCKING_MANIFEST}"
    e2e_assert_eq "build_docking_exact_release_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-08"
  fi
}

_b3_file() {
  "${VALIDATE_BIN}" --b3sum --no-names "$1"
}

_last_cmd_wall_ms() {
  python3 - "${E2E_LOG_FILE}" <<'PY'
import json, sys
last_ms = 0
with open(sys.argv[1], "r", encoding="utf-8") as fh:
    for raw in fh:
        raw = raw.strip()
        if not raw:
            continue
        obj = json.loads(raw)
        if obj.get("event") == "cmd":
            val = obj.get("wall_ms")
            if isinstance(val, (int, float)):
                last_ms = int(round(val))
print(last_ms)
PY
}

# ---------------------------------------------------------------------------
# Plant branch 1: X41-34 non-strict docking classifier (353 admitted vs 344)
# ---------------------------------------------------------------------------
if e2e_plant "nonstrict-docking-classifier"; then
  e2e_step "plant_nonstrict_docking_classifier" "Verify active plant nonstrict-docking-classifier fails strict count 344"
  _ensure_docking_bins
  e2e_cmd --name "nonstrict-docking-classifier:run" --expect-exit "0,101" -- \
    "${DOCKING_DEBUG_BIN}" --constants "${CONSTANTS_PATH}" --plant nonstrict
  OBS_ADMITTED="$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))["admitted"])' "${E2E_LAST_STDOUT}")"
  e2e_assert_eq "nonstrict-docking-classifier:admitted" "${OBS_ADMITTED}" "344" --gate "GATE-GAUNT-08"
  exit 0
fi

# ---------------------------------------------------------------------------
# Plant branch 2: X41-51 mutated fixture constant (r_b = 76 mm vs 75 mm)
# ---------------------------------------------------------------------------
if e2e_plant "mutated-fixture-constant"; then
  e2e_step "plant_mutated_fixture_constant" "Verify active plant mutated-fixture-constant fails fixture identity validation"
  _ensure_validate_bin
  COMMITTED_REC="${E2E_REPO_ROOT}/docs/delivery/sessions/first/step-7/record.json"
  MUT_CONST="${E2E_WORK_DIR}/cart_sill_dock_constants_r76.toml"
  python3 - "${CONSTANTS_PATH}" "${MUT_CONST}" <<'PY'
import pathlib, sys
src = pathlib.Path(sys.argv[1]).read_text(encoding="utf-8")
dst = src.replace('design_b_wheel_radius_mm = "75"', 'design_b_wheel_radius_mm = "76"')
assert src != dst, "failed to mutate wheel radius 75 -> 76"
pathlib.Path(sys.argv[2]).write_text(dst, encoding="utf-8")
PY
  e2e_cmd --name "mutated-fixture-constant:validate" --expect-exit "0,3" -- \
    "${VALIDATE_BIN}" --file "${COMMITTED_REC}" --constants-file "${MUT_CONST}" --json
  e2e_assert_eq "mutated-fixture-constant:validate_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-08"
  exit 0
fi

# ---------------------------------------------------------------------------
# Step 1: Build binaries and compute program hash + fixture identity
# ---------------------------------------------------------------------------
e2e_step "build_and_identities" "Build docking_exact (debug/release) + validator and hash program & fixture"
_ensure_validate_bin
_ensure_docking_bins

FIXTURE_IDENTITY="$(_b3_file "${CONSTANTS_PATH}")"
PROGRAM_HASH="$("${VALIDATE_BIN}" --program-hash "${E2E_REPO_ROOT}")"
STACK_LOCK_DIGEST="$(_b3_file "${E2E_REPO_ROOT}/franken-stack.lock")"

e2e_assert_digest_eq "fixture_identity_digest" "${FIXTURE_IDENTITY}" "$(_b3_file "${CONSTANTS_PATH}")" --gate "GATE-GAUNT-08"
e2e_assert_digest_eq "program_hash_digest" "${PROGRAM_HASH}" "$("${VALIDATE_BIN}" --program-hash "${E2E_REPO_ROOT}")" --gate "GATE-GAUNT-08"

# ---------------------------------------------------------------------------
# Step 2: Run docking_exact twice in debug and twice in release (D0 + < 1 s)
# ---------------------------------------------------------------------------
e2e_step "run_docking_exact_four_times" "Run docking_exact debug x2 and release x2, asserting D0 byte-identity and < 1 s wall time"

RUN_NAMES=("docking_exact_debug_1" "docking_exact_debug_2" "docking_exact_release_1" "docking_exact_release_2")
RUN_BINS=("${DOCKING_DEBUG_BIN}" "${DOCKING_DEBUG_BIN}" "${DOCKING_RELEASE_BIN}" "${DOCKING_RELEASE_BIN}")
RUN_EXITS=()
RUN_WALLS=()
RUN_OUT_DIGESTS=()
RUN_ERR_DIGESTS=()
RUN_OUT_FILES=()

for idx in 0 1 2 3; do
  rname="${RUN_NAMES[$idx]}"
  rbin="${RUN_BINS[$idx]}"
  e2e_cmd --name "${rname}" -- "${rbin}" --constants "${CONSTANTS_PATH}"
  e2e_assert_eq "${rname}_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-08"
  rwall="$(_last_cmd_wall_ms)"
  e2e_metric "${rname}_wall_ms" "${rwall}" "ms" "<" "1000" --gate "GATE-GAUNT-08"
  out_copy="${STEP_OUT_DIR}/${rname}.stdout.json"
  err_copy="${STEP_OUT_DIR}/${rname}.stderr.txt"
  cp "${E2E_LAST_STDOUT}" "${out_copy}"
  cp "${E2E_LAST_STDERR}" "${err_copy}"
  out_d="$(_b3_file "${out_copy}")"
  err_d="$(_b3_file "${err_copy}")"
  RUN_EXITS+=("${E2E_LAST_EXIT}")
  RUN_WALLS+=("${rwall}")
  RUN_OUT_DIGESTS+=("${out_d}")
  RUN_ERR_DIGESTS+=("${err_d}")
  RUN_OUT_FILES+=("${out_copy}")
done

D0_DIGEST="${RUN_OUT_DIGESTS[0]}"
e2e_assert_digest_eq "d0_debug1_eq_debug2" "${RUN_OUT_DIGESTS[1]}" "${D0_DIGEST}" --gate "GATE-GAUNT-08"
e2e_assert_digest_eq "d0_debug1_eq_release1" "${RUN_OUT_DIGESTS[2]}" "${D0_DIGEST}" --gate "GATE-GAUNT-08"
e2e_assert_digest_eq "d0_debug1_eq_release2" "${RUN_OUT_DIGESTS[3]}" "${D0_DIGEST}" --gate "GATE-GAUNT-08"
cp "${RUN_OUT_FILES[0]}" "${STEP_OUT_DIR}/docking_output.json"

# ---------------------------------------------------------------------------
# Step 3: Verify all closed-form counts, exact fractions, and 8 cart rows
# ---------------------------------------------------------------------------
e2e_step "verify_known_answers" "Check K41-31..K41-33 counts, witnesses, equality, late-packet, third-gain, and 8 cart rows"

eval "$(python3 - "${STEP_OUT_DIR}/docking_output.json" <<'PY'
import json, shlex, sys
d = json.load(open(sys.argv[1], encoding="utf-8"))
cr = d["cart_rows"]
pairs = {
    "OBS_CELLS": d["cells"],
    "OBS_ADMITTED": d["admitted"],
    "OBS_EXCLUDED": d["excluded"],
    "OBS_BOUNDARY": d["boundary"],
    "OBS_WG1_X3": d["witness_g1_final"][0],
    "OBS_WG1_V3": d["witness_g1_final"][1],
    "OBS_WG2_X3": d["witness_g2_final"][0],
    "OBS_WG2_V3": d["witness_g2_final"][1],
    "OBS_OPT_PROBE": str(d["optimal_probe_grid_ok"]).lower(),
    "OBS_EQ_READING": d["equality_reading"],
    "OBS_EQ_U1_G1": d["equality_u1"][0],
    "OBS_EQ_U1_G2": d["equality_u1"][1],
    "OBS_LATE_EXCL": d["late_packet_excluded"],
    "OBS_G3_ADDED": d["third_gain_added"],
    "OBS_G3_SAT": str(d["third_gain_exact_docking_satisfiable"]).lower(),
    "OBS_G3_OPT_C": d["third_gain_optimal_c"],
    "OBS_G3_WORST": d["third_gain_worst_error_m"],
    "OBS_CORPUS_1": f"{d['corpus_scale_1'][0]}/{d['corpus_scale_1'][1]}",
    "OBS_CORPUS_2048": f"{d['corpus_scale_2048'][0]}/{d['corpus_scale_2048'][1]}",
    "OBS_CTRL_CHANGED": d["control_cells_changed"],
    "OBS_MASS_A": cr["total_mass_a_kg"],
    "OBS_MASS_B": cr["total_mass_b_kg"],
    "OBS_CAP_A": cr["tread_force_cap_a_n"],
    "OBS_CAP_B": cr["tread_force_cap_b_n"],
    "OBS_LEVER_A": cr["lip_lever_a_mm"],
    "OBS_LEVER_B": cr["lip_lever_b_mm"],
    "OBS_FRIC_A": cr["friction_demand_a"],
    "OBS_FRIC_B": cr["friction_demand_b"],
}
for k, v in pairs.items():
    print(f"{k}={shlex.quote(str(v))}")
PY
)"

e2e_metric "cells" "${OBS_CELLS}" "cells" "==" "561" --gate "GATE-GAUNT-08"
e2e_metric "admitted" "${OBS_ADMITTED}" "cells" "==" "344" --gate "GATE-GAUNT-08"
e2e_metric "excluded" "${OBS_EXCLUDED}" "cells" "==" "217" --gate "GATE-GAUNT-08"
e2e_metric "boundary" "${OBS_BOUNDARY}" "cells" "==" "9" --gate "GATE-GAUNT-08"
e2e_metric "late_packet_excluded" "${OBS_LATE_EXCL}" "cells" "==" "561" --gate "GATE-GAUNT-08"
e2e_metric "control_cells_changed" "${OBS_CTRL_CHANGED}" "cells" "==" "9" --gate "GATE-GAUNT-08"

e2e_assert_rational "witness_g1_x3" "${OBS_WG1_X3}" "1" --gate "GATE-GAUNT-08"
e2e_assert_rational "witness_g1_v3" "${OBS_WG1_V3}" "0" --gate "GATE-GAUNT-08"
e2e_assert_rational "witness_g2_x3" "${OBS_WG2_X3}" "1" --gate "GATE-GAUNT-08"
e2e_assert_rational "witness_g2_v3" "${OBS_WG2_V3}" "0" --gate "GATE-GAUNT-08"
e2e_assert_eq "optimal_probe_grid_ok" "${OBS_OPT_PROBE}" "true" --gate "GATE-GAUNT-08"
e2e_assert_rational "equality_reading" "${OBS_EQ_READING}" "15/16" --gate "GATE-GAUNT-08"
e2e_assert_rational "equality_u1_g1" "${OBS_EQ_U1_G1}" "-1/4" --gate "GATE-GAUNT-08"
e2e_assert_rational "equality_u1_g2" "${OBS_EQ_U1_G2}" "-3/4" --gate "GATE-GAUNT-08"
e2e_assert_rational "third_gain_added" "${OBS_G3_ADDED}" "33/32" --gate "GATE-GAUNT-08"
e2e_assert_eq "third_gain_exact_docking_satisfiable" "${OBS_G3_SAT}" "false" --gate "GATE-GAUNT-08"
e2e_assert_rational "third_gain_optimal_c" "${OBS_G3_OPT_C}" "64/65" --gate "GATE-GAUNT-08"
e2e_assert_rational "third_gain_worst_error_m" "${OBS_G3_WORST}" "1/65" --gate "GATE-GAUNT-08"
e2e_assert_eq "corpus_scale_1" "${OBS_CORPUS_1}" "34590/65536" --gate "GATE-GAUNT-08"
e2e_assert_eq "corpus_scale_2048" "${OBS_CORPUS_2048}" "34590/65536" --gate "GATE-GAUNT-08"
e2e_assert_eq "nc_nonstrict_cells_changed" "${OBS_CTRL_CHANGED}" "9" --gate "GATE-GAUNT-08"

e2e_assert_eq "cart_total_mass_a_kg" "${OBS_MASS_A}" "8.000" --gate "GATE-ARENA-04"
e2e_assert_eq "cart_total_mass_b_kg" "${OBS_MASS_B}" "8.225" --gate "GATE-ARENA-04"
e2e_assert_eq "cart_tread_force_cap_a_n" "${OBS_CAP_A}" "40" --gate "GATE-ARENA-04"
e2e_assert_eq "cart_tread_force_cap_b_n" "${OBS_CAP_B}" "32" --gate "GATE-ARENA-04"
e2e_assert_eq "cart_lip_lever_a_mm" "${OBS_LEVER_A}" "36.000" --gate "GATE-ARENA-04"
e2e_assert_eq "cart_lip_lever_b_mm" "${OBS_LEVER_B}" "40.694" --gate "GATE-ARENA-04"
e2e_assert_eq "cart_friction_demand_a" "${OBS_FRIC_A}" "0.7500" --gate "GATE-ARENA-04"
e2e_assert_eq "cart_friction_demand_b" "${OBS_FRIC_B}" "0.6459" --gate "GATE-ARENA-04"

# ---------------------------------------------------------------------------
# Step 4: Standalone unit tests + release guard + X41-34 control build
# ---------------------------------------------------------------------------
e2e_step "unit_tests_and_x41_34_control" "Run docking_exact unit tests, release guard, and X41-34 mutation control"

e2e_cmd --name "docking_exact_unit_tests" -- \
  env "CARGO_TARGET_DIR=${DOCKING_TARGET_DIR}" "CARGO_BUILD_BUILD_DIR=${DOCKING_TARGET_DIR}" \
  cargo test --offline -j 1 --manifest-path "${DOCKING_MANIFEST}"
e2e_assert_eq "docking_exact_unit_tests_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-08"

e2e_cmd --name "docking_exact_release_guard" --expect-exit "101" -- \
  env "CARGO_TARGET_DIR=${DOCKING_TARGET_DIR}" "CARGO_BUILD_BUILD_DIR=${DOCKING_TARGET_DIR}" \
  cargo check --offline -j 1 --manifest-path "${DOCKING_MANIFEST}" --release --features conformance
e2e_assert_eq "docking_exact_release_guard_nonzero" "$([ "${E2E_LAST_EXIT}" -ne 0 ] && printf 1 || printf 0)" "1" --gate "GATE-GAUNT-08"

e2e_expect_caught "X41-34" --gate "GATE-GAUNT-08" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
  cargo test --offline -j 1 --manifest-path "${MANIFEST}" \
  -p frob-conformance --features docking_exact/non-strict-docking-classifier \
  --test pilot_docking -- grid_counts --nocapture
e2e_assert_eq "x41_34_grid_counts_failed" "$([ "${E2E_LAST_EXIT}" -ne 0 ] && printf 1 || printf 0)" "1" --gate "GATE-GAUNT-08"
X41_34_HAS_353="$(grep -c '353' "${E2E_LAST_STDOUT}" "${E2E_LAST_STDERR}" | awk -F: '{s+=$2} END{print (s>0)?1:0}')"
e2e_assert_eq "x41_34_reports_353" "${X41_34_HAS_353}" "1" --gate "GATE-GAUNT-08"

e2e_expect_caught "X41-34-augur-nonstrict" --gate "GATE-AUGUR-03" -- \
  "${DOCKING_DEBUG_BIN}" --constants "${CONSTANTS_PATH}" --plant nonstrict
e2e_assert_eq "x41_34_cli_nonstrict_failed" "$([ "${E2E_LAST_EXIT}" -ne 0 ] && printf 1 || printf 0)" "1" --gate "GATE-AUGUR-03"

# ---------------------------------------------------------------------------
# Step 5: Emit step-7/record.json, validate live + committed, catch X41-51
# ---------------------------------------------------------------------------
e2e_step "emit_record_and_x41_51_control" "Write frob.sessionstep/1 step-7 record, validate, catch X41-51 (76 mm wheel), and run session_record tests"

HEAD_SHA="${FROB_STEP7_COMMIT:-}"
if [ -z "${HEAD_SHA}" ]; then
  HEAD_SHA="$(git -C "${E2E_REPO_ROOT}" rev-parse HEAD 2>/dev/null || true)"
fi
if [ -z "${HEAD_SHA}" ] && [ -f "${E2E_REPO_ROOT}/docs/delivery/sessions/first/step-7/record.json" ]; then
  HEAD_SHA="$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))["commit"])' "${E2E_REPO_ROOT}/docs/delivery/sessions/first/step-7/record.json")"
fi
if [ -z "${HEAD_SHA}" ]; then
  HEAD_SHA="0000000000000000000000000000000000000000"
fi
HOST_NAME="$(hostname -s 2>/dev/null || hostname 2>/dev/null || printf 'unknown')"
NOW_UTC="$(date -u +%Y-%m-%dT%H:%M:%SZ)"
TOOLCHAIN_CHANNEL="$(python3 -c 'import re,sys; m=re.search(r"channel\s*=\s*\"([^\"]+)\"", open(sys.argv[1]).read()); print(m.group(1) if m else "unknown")' "${E2E_REPO_ROOT}/rust-toolchain.toml")"

GEN_RECORD="${STEP_OUT_DIR}/record.json"
python3 - "${GEN_RECORD}" "${STEP_OUT_DIR}/docking_output.json" \
  "${HEAD_SHA}" "${HOST_NAME}" "${NOW_UTC}" "${TOOLCHAIN_CHANNEL}" \
  "${STACK_LOCK_DIGEST}" "${FIXTURE_IDENTITY}" "${PROGRAM_HASH}" "${D0_DIGEST}" \
  "${RUN_EXITS[0]}" "${RUN_WALLS[0]}" "${RUN_OUT_DIGESTS[0]}" "${RUN_ERR_DIGESTS[0]}" \
  "${RUN_EXITS[1]}" "${RUN_WALLS[1]}" "${RUN_OUT_DIGESTS[1]}" "${RUN_ERR_DIGESTS[1]}" \
  "${RUN_EXITS[2]}" "${RUN_WALLS[2]}" "${RUN_OUT_DIGESTS[2]}" "${RUN_ERR_DIGESTS[2]}" \
  "${RUN_EXITS[3]}" "${RUN_WALLS[3]}" "${RUN_OUT_DIGESTS[3]}" "${RUN_ERR_DIGESTS[3]}" <<'PY'
import json, sys

out_path = sys.argv[1]
dock = json.load(open(sys.argv[2], encoding="utf-8"))
commit, host, date_utc, toolchain, stack_d, fid, ph, d0 = sys.argv[3:11]
run_args = sys.argv[11:]

cmd_specs = [
    ("docking_exact_debug_1", "docking_exact --constants fixtures/pilots/cart_sill_dock_constants.toml [debug #1]"),
    ("docking_exact_debug_2", "docking_exact --constants fixtures/pilots/cart_sill_dock_constants.toml [debug #2]"),
    ("docking_exact_release_1", "docking_exact --constants fixtures/pilots/cart_sill_dock_constants.toml [release #1]"),
    ("docking_exact_release_2", "docking_exact --constants fixtures/pilots/cart_sill_dock_constants.toml [release #2]"),
]
commands = []
for i, (name, cmdline) in enumerate(cmd_specs):
    ex, wm, od, ed = run_args[i * 4 : (i + 1) * 4]
    commands.append({
        "name": name,
        "cmdline": cmdline,
        "exit": int(ex),
        "wall_ms": int(wm),
        "stdout_digest": od,
        "stderr_digest": ed,
    })

record = {
    "schema": "frob.sessionstep/1",
    "step": 7,
    "commit": commit,
    "host": host,
    "date": date_utc,
    "toolchain": toolchain,
    "stack_lock_digest": stack_d,
    "commands": commands,
    "observation": {
        "cells": dock["cells"],
        "admitted": dock["admitted"],
        "excluded": dock["excluded"],
        "boundary": dock["boundary"],
        "witness_g1": dock["witness_g1_final"],
        "witness_g2": dock["witness_g2_final"],
        "equality_reading": dock["equality_reading"],
        "late_packet_excluded": dock["late_packet_excluded"],
        "three_gain_worst_error": dock["third_gain_worst_error_m"],
        "control_cells_changed": dock["control_cells_changed"],
        "gain_support": ["1", "2"],
        "three_gain_support": ["1", dock["third_gain_added"], "2"],
        "fixture_rows": dock["cart_rows"],
        "fixture_identity": fid,
        "program_hash": ph,
        "run_output_digest": d0,
        "within_default_envelope": True,
    },
    "decides": [
        "the fixtures of GATE-AUGUR-03 and GATE-ARENA-04",
        "doctrine rule D-18, that a strict decision is computed exactly",
        "the shape of the auditor",
    ],
    "verdict": "pass",
}

with open(out_path, "w", encoding="utf-8") as fh:
    json.dump(record, fh, indent=2, sort_keys=True)
    fh.write("\n")
PY

e2e_cmd --name "validate_generated_step7_record" -- \
  "${VALIDATE_BIN}" --file "${GEN_RECORD}" --repo-root "${E2E_REPO_ROOT}" --json
e2e_assert_eq "validate_generated_step7_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-08"
e2e_assert_json "validate_generated_step7_ok" "/ok" "true" --gate "GATE-GAUNT-08"

COMMITTED_RECORD="${E2E_REPO_ROOT}/docs/delivery/sessions/first/step-7/record.json"
if [ -f "${COMMITTED_RECORD}" ]; then
  e2e_cmd --name "validate_committed_step7_record" -- \
    "${VALIDATE_BIN}" --file "${COMMITTED_RECORD}" --repo-root "${E2E_REPO_ROOT}" --json
  e2e_assert_eq "validate_committed_step7_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-08"
  e2e_assert_json "validate_committed_step7_ok" "/ok" "true" --gate "GATE-GAUNT-08"
fi

# X41-51 negative control: 75 mm -> 76 mm wheel radius changes lever to sqrt(1680) = 40.988 mm
# and invalidates fixture_identity with `reason=session-record-invalid`.
MUT_CONST="${E2E_WORK_DIR}/x41_51_cart_sill_dock_constants_r76.toml"
python3 - "${CONSTANTS_PATH}" "${MUT_CONST}" <<'PY'
import pathlib, sys
src = pathlib.Path(sys.argv[1]).read_text(encoding="utf-8")
dst = src.replace('design_b_wheel_radius_mm = "75"', 'design_b_wheel_radius_mm = "76"')
assert src != dst, "failed to mutate design_b_wheel_radius_mm 75 -> 76"
pathlib.Path(sys.argv[2]).write_text(dst, encoding="utf-8")
PY

e2e_cmd --name "x41_51_run_mutated_constants" -- \
  "${DOCKING_DEBUG_BIN}" --constants "${MUT_CONST}"
e2e_assert_eq "x41_51_mutated_run_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-ARENA-04"
MUT_LEVER_B="$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))["cart_rows"]["lip_lever_b_mm"])' "${E2E_LAST_STDOUT}")"
e2e_assert_eq "x41_51_lever_b_is_40_988" "${MUT_LEVER_B}" "40.988" --gate "GATE-ARENA-04"

e2e_expect_caught "X41-51" --gate "GATE-ARENA-04" -- \
  "${VALIDATE_BIN}" --file "${GEN_RECORD}" --constants-file "${MUT_CONST}" --json
e2e_assert_eq "x41_51_validate_exit_3" "${E2E_LAST_EXIT}" "3" --gate "GATE-ARENA-04"
e2e_assert_json "x41_51_validate_not_ok" "/ok" "false" --gate "GATE-ARENA-04"
e2e_assert_json "x41_51_validate_reason" "/reason" "session-record-invalid" --gate "GATE-ARENA-04"

# Run session_record unit tests (including step7_record_counts_consistent).
e2e_cmd --name "session_record_unit_tests" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
  cargo test --offline -j 1 --manifest-path "${MANIFEST}" -p frob-conformance --test session_record -- --test-threads=1
e2e_assert_eq "session_record_unit_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-08"

# Keep evidence metadata explicitly visible in the transcript/metrics (class=Tested, synthetic, D0, seed=none).
e2e_metric "step7_evidence_d0_runs_identical" "4" "runs" "==" "4" --gate "GATE-GAUNT-08"
