#!/usr/bin/env bash
# e2e: bead=N21c-32 milestone=M0 labels=e2e,frob-conformance,gate,m0,registry,solid,spark seed=0 timeout_s=1800 needs=cpu plants=pass-without-record,measured-equals-threshold,pass-uncaught-control
#
# End-to-end verification of the Spark chapter gate register (bead N21c-32, §21.24, §21.26, §40):
#   1. Run `frob doctor --section stack_receipt --json` from the user's side and verify exit 0.
#   2. Run `spark_gate_status --check-contract-table --json` on registries/gates.toml (or the
#      active planted scratch copy), asserting ok=true, 16 gates, 8 kill gates, 15 mechanisms,
#      and logging one structured assert event per Spark gate with id, claim, state, measured,
#      threshold, commit, and fingerprint consistency against the register record.
#   3. Run `cargo test -p frob-conformance --test gates_spark`.
#   4. Plant three register negative controls in scratch copies:
#        (a) pass-without-record (GATE-SPARK-00 status=pass with empty measured/commit/fingerprint/seed)
#        (b) measured-equals-threshold (GATE-SPARK-07 measured repeating threshold target verbatim)
#        (c) pass-uncaught-control (GATE-SPARK-01 status=pass with uncaught obligation NC-0415)
#      and assert each is caught with exit 2 and its exact finding identifier.
#
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (AGENTS.md Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

e2e_init "spark_gate_status" "N21c-32" "$@"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] spark_gate_status.sh\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"

MANIFEST="${E2E_REPO_ROOT}/Cargo.toml"
GATES_SRC="${E2E_REPO_ROOT}/registries/gates.toml"
CONTROLS_SRC="${E2E_REPO_ROOT}/crates/frob-conformance/registry/controls.toml"
TARGET_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${CARGO_TARGET_DIR:-${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-spark-gates-e2e}}"
mkdir -p "${TARGET_DIR}"

FROB_CLI_BIN="${FROB_BIN:-${TARGET_DIR}/debug/frob}"
SPARK_STATUS_BIN="${FROB_SPARK_STATUS_BIN:-${TARGET_DIR}/debug/examples/spark_gate_status}"

SCRATCH="${E2E_WORK_DIR}/scratch_spark_gates"
mkdir -p "${SCRATCH}"

PLANT_NO_RECORD="${SCRATCH}/gates_pass_without_record.toml"
PLANT_REPEAT_TARGET="${SCRATCH}/gates_measured_equals_threshold.toml"
PLANT_UNCAUGHT="${SCRATCH}/gates_pass_uncaught_control.toml"
CONTROLS_CAUGHT="${SCRATCH}/controls_spark_caught.toml"

_combined_output() {
  if [ -n "${E2E_LAST_STDOUT:-}" ] && [ -f "${E2E_LAST_STDOUT}" ]; then
    cat "${E2E_LAST_STDOUT}"
  fi
  if [ -n "${E2E_LAST_STDERR:-}" ] && [ -f "${E2E_LAST_STDERR}" ]; then
    cat "${E2E_LAST_STDERR}"
  fi
}

# Build planted scratch fixtures without touching any repository file.
python3 - "${GATES_SRC}" "${CONTROLS_SRC}" "${PLANT_NO_RECORD}" "${PLANT_REPEAT_TARGET}" \
  "${PLANT_UNCAUGHT}" "${CONTROLS_CAUGHT}" <<'PY'
import sys
from pathlib import Path

gates_text = Path(sys.argv[1]).read_text(encoding="utf-8")
controls_text = Path(sys.argv[2]).read_text(encoding="utf-8")


def gate_block(text: str, gate_id: str) -> str:
    header = f'[[gate]]\nid = "{gate_id}"\n'
    start = text.index(header)
    nxt = text.find("\n[[gate]]\n", start + len(header))
    return text[start:] if nxt == -1 else text[start:nxt + 1]


# Controls copy with all Spark controls marked caught (used to isolate check (2) plants).
caught_lines = []
in_spark_ctrl = False
for line in controls_text.splitlines(keepends=True):
    if line.startswith("[[control]]"):
        in_spark_ctrl = False
    if 'gate = ["GATE-SPARK-' in line:
        in_spark_ctrl = True
    caught_lines.append(line)
    if in_spark_ctrl and line.startswith('state = "obligation"'):
        caught_lines.append(
            'last_seen = { caught = true, session = "session:e2e-plant", date = "2026-12-02" }\n'
        )
        in_spark_ctrl = False
Path(sys.argv[6]).write_text("".join(caught_lines), encoding="utf-8")

# Plant 1: GATE-SPARK-00 status=pass with no record fields.
b0 = gate_block(gates_text, "GATE-SPARK-00")
b0_bad = b0.replace('status = "not-run"', 'status = "pass"', 1)
assert b0 != b0_bad, "failed to plant pass-without-record"
Path(sys.argv[3]).write_text(gates_text.replace(b0, b0_bad, 1), encoding="utf-8")

# Plant 2: GATE-SPARK-07 status=pass whose measured value repeats threshold verbatim.
b7 = gate_block(gates_text, "GATE-SPARK-07")
thresh_line = [ln for ln in b7.splitlines() if ln.startswith("threshold = ")][0]
thresh_val = thresh_line[len("threshold = "):]
b7_bad = b7.replace('status = "not-run"', 'status = "pass"', 1).replace(
    'measured = ""',
    f'measured = {thresh_val}\ncommit = "0123456789abcdef0123456789abcdef01234567"\nfingerprint = "fp:2222222222222222222222222222222222222222222222222222222222222222"\nseed = "42"',
    1,
)
assert b7 != b7_bad, "failed to plant measured-equals-threshold"
Path(sys.argv[4]).write_text(gates_text.replace(b7, b7_bad, 1), encoding="utf-8")

# Plant 3: GATE-SPARK-01 status=pass with full record while NC-0415 remains uncaught.
b1 = gate_block(gates_text, "GATE-SPARK-01")
b1_bad = b1.replace('status = "not-run"', 'status = "pass"', 1).replace(
    'measured = ""',
    'measured = "exhaustive f32 sqrt/rcp 2^32 max_ulp=0"\ncommit = "abcdef0123456789abcdef0123456789abcdef01"\nfingerprint = "fp:3333333333333333333333333333333333333333333333333333333333333333"\nseed = "7"',
    1,
)
assert b1 != b1_bad, "failed to plant pass-uncaught-control"
Path(sys.argv[5]).write_text(gates_text.replace(b1, b1_bad, 1), encoding="utf-8")
PY

# ---------------------------------------------------------------------------
# Step 1: operator `frob doctor --json` check from the user's side
# ---------------------------------------------------------------------------
e2e_gate "GATE-GAUNT-10"
e2e_step "frob_doctor_user_surface" "Run frob doctor --section stack_receipt --json and verify operator surface is healthy"
if [ ! -x "${FROB_CLI_BIN}" ]; then
  e2e_cmd --name "build_frob_cli" -- \
    env "CARGO_TARGET_DIR=${TARGET_DIR}" \
    cargo build --manifest-path "${MANIFEST}" --offline -j 1 -p frob-cli --bin frob
fi
e2e_assert_file "frob_cli_bin_exists" "${FROB_CLI_BIN}" --gate "GATE-GAUNT-10"
e2e_cmd --name "frob_doctor_json" -- \
  "${FROB_CLI_BIN}" doctor --section stack_receipt --json
e2e_assert_eq "frob_doctor_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-10"
e2e_assert_json "frob_doctor_stack_status" "/result/stack_receipt/status" "ok" --gate "GATE-GAUNT-10"

# ---------------------------------------------------------------------------
# Step 2: run Spark gate registry check + per-gate status assertions
# ---------------------------------------------------------------------------
e2e_step "spark_gate_register_status" "Check all 16 Spark gates, 8 kill gates, and 15 mechanisms"
if [ ! -x "${SPARK_STATUS_BIN}" ]; then
  e2e_cmd --name "build_spark_gate_status" -- \
    env "CARGO_TARGET_DIR=${TARGET_DIR}" \
    cargo build --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --example spark_gate_status
fi
e2e_assert_file "spark_status_bin_exists" "${SPARK_STATUS_BIN}" --gate "GATE-GAUNT-10"

SUBJECT_GATES="${GATES_SRC}"
SUBJECT_CONTROLS="${CONTROLS_SRC}"
PLANT_TAG=""
if e2e_plant "pass-without-record"; then
  SUBJECT_GATES="${PLANT_NO_RECORD}"
  SUBJECT_CONTROLS="${CONTROLS_CAUGHT}"
  PLANT_TAG="pass-without-record:"
elif e2e_plant "measured-equals-threshold"; then
  SUBJECT_GATES="${PLANT_REPEAT_TARGET}"
  SUBJECT_CONTROLS="${CONTROLS_CAUGHT}"
  PLANT_TAG="measured-equals-threshold:"
elif e2e_plant "pass-uncaught-control"; then
  SUBJECT_GATES="${PLANT_UNCAUGHT}"
  SUBJECT_CONTROLS="${CONTROLS_SRC}"
  PLANT_TAG="pass-uncaught-control:"
fi

e2e_cmd --name "spark_gate_status_json" --expect-exit "0,2" -- \
  "${SPARK_STATUS_BIN}" \
    --root "${E2E_REPO_ROOT}" \
    --gates "${SUBJECT_GATES}" \
    --controls "${SUBJECT_CONTROLS}" \
    --check-contract-table \
    --json
e2e_assert_eq "${PLANT_TAG}spark_gate_status_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-10"
e2e_assert_json "${PLANT_TAG}spark_gate_status_ok" "/ok" "true" --gate "GATE-GAUNT-10"
e2e_assert_json "${PLANT_TAG}spark_gate_count" "/gate_count" "16" --gate "GATE-GAUNT-10"
e2e_assert_json "${PLANT_TAG}spark_kill_count" "/kill_count" "8" --gate "GATE-GAUNT-10"
e2e_assert_json "${PLANT_TAG}spark_mechanism_count" "/mechanism_count" "15" --gate "GATE-GAUNT-10"

STATUS_JSON_FILE="${E2E_LAST_STDOUT}"
_gate_rows="$(python3 - "${STATUS_JSON_FILE}" "${SUBJECT_GATES}" <<'PY'
import json, re, sys, tomllib
from pathlib import Path

report = json.loads(Path(sys.argv[1]).read_text(encoding="utf-8"))
reg = tomllib.loads(Path(sys.argv[2]).read_text(encoding="utf-8"))
by_id = {g["id"]: g for g in reg.get("gate", [])}


def flat(val: str) -> str:
    return re.sub(r"[\t\r\n]+", " ", str(val))


def row_descriptor(gid, claim, state, measured, threshold, commit, fingerprint) -> str:
    return (
        f"id={flat(gid)}|claim={flat(claim)}|state={flat(state)}"
        f"|measured={flat(measured)}|threshold={flat(threshold)}"
        f"|commit={flat(commit)}|fingerprint={flat(fingerprint)}"
    )


for g in report.get("gates", []):
    gid = g["id"]
    rec = by_id.get(gid, {})
    part = (rec.get("part") or [{}])[0]
    obs = row_descriptor(
        gid,
        g.get("claim", ""),
        g.get("state", ""),
        g.get("measured", ""),
        g.get("threshold", ""),
        g.get("commit", ""),
        g.get("fingerprint", ""),
    )
    exp = row_descriptor(
        gid,
        rec.get("claim", ""),
        part.get("status", "not-run"),
        part.get("measured", ""),
        rec.get("threshold", ""),
        part.get("commit", ""),
        part.get("fingerprint", ""),
    )
    print(f"{gid}\t{obs}\t{exp}")
PY
)"

_gates_checked=0
_gates_touched=""
while IFS="$(printf '\t')" read -r _gid _gobs _gexp; do
  [ -n "${_gid}" ] || continue
  e2e_assert_eq "gate_${_gid}_status_matches_record" "${_gobs}" "${_gexp}" --gate "GATE-GAUNT-10"
  if [ -z "${_gates_touched}" ]; then
    _gates_touched="${_gid}"
  else
    _gates_touched="${_gates_touched},${_gid}"
  fi
  _gates_checked=$((_gates_checked + 1))
done <<EOF
${_gate_rows}
EOF
e2e_assert_eq "all_16_spark_gates_asserted" "${_gates_checked}" "16" --gate "GATE-GAUNT-10"

# ---------------------------------------------------------------------------
# Step 3: run the gates_spark conformance unit suite
# ---------------------------------------------------------------------------
e2e_step "gates_spark_unit_suite" "Run frob-conformance --test gates_spark"
if [ -n "${FROB_GATES_SPARK_TEST_BIN:-}" ] && [ -x "${FROB_GATES_SPARK_TEST_BIN}" ]; then
  e2e_cmd --name "cargo_test_gates_spark" -- \
    "${FROB_GATES_SPARK_TEST_BIN}" --test-threads=1
else
  e2e_cmd --name "cargo_test_gates_spark" -- \
    env "CARGO_TARGET_DIR=${TARGET_DIR}" \
    cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --test gates_spark -- --test-threads=1
fi
e2e_assert_eq "gates_spark_unit_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-10"

# ---------------------------------------------------------------------------
# Step 4: negative controls (three planted register defects)
# ---------------------------------------------------------------------------
e2e_step "negative_controls" "Verify planted pass-without-record, measured-equals-threshold, and pass-uncaught-control are caught"

e2e_expect_caught "plant_pass_without_record" --gate "GATE-GAUNT-10" -- \
  "${SPARK_STATUS_BIN}" \
    --root "${E2E_REPO_ROOT}" --gates "${PLANT_NO_RECORD}" --controls "${CONTROLS_CAUGHT}"
_caught="0"
if [ "${E2E_LAST_EXIT}" = "2" ] && _combined_output | grep -F "pass-missing-record" >/dev/null; then
  _caught="1"
fi
e2e_assert_eq "pass_without_record_caught" "${_caught}" "1" --gate "GATE-GAUNT-10"

e2e_expect_caught "plant_measured_equals_threshold" --gate "GATE-GAUNT-10" -- \
  "${SPARK_STATUS_BIN}" \
    --root "${E2E_REPO_ROOT}" --gates "${PLANT_REPEAT_TARGET}" --controls "${CONTROLS_CAUGHT}"
_caught="0"
if [ "${E2E_LAST_EXIT}" = "2" ] && _combined_output | grep -F "measured-equals-threshold" >/dev/null; then
  _caught="1"
fi
e2e_assert_eq "measured_equals_threshold_caught" "${_caught}" "1" --gate "GATE-GAUNT-10"

e2e_expect_caught "plant_pass_uncaught_control" --gate "GATE-GAUNT-10" -- \
  "${SPARK_STATUS_BIN}" \
    --root "${E2E_REPO_ROOT}" --gates "${PLANT_UNCAUGHT}" --controls "${CONTROLS_SRC}"
_caught="0"
if [ "${E2E_LAST_EXIT}" = "2" ] && _combined_output | grep -F "uncaught-control" >/dev/null; then
  _caught="1"
fi
e2e_assert_eq "pass_uncaught_control_caught" "${_caught}" "1" --gate "GATE-GAUNT-10"

# Evidence summary metrics (claim: known-answer, class: Tested, tier: G0:host, determinism: D0)
e2e_metric "spark_gates_verified" "16" "count" --observe
e2e_metric "spark_kills_verified" "8" "count" --observe
e2e_metric "spark_mechanisms_verified" "15" "count" --observe
e2e_metric "spark_gates_touched" "${_gates_touched}" "gates" --observe
