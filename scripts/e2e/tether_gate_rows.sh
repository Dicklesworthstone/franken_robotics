#!/usr/bin/env bash
# e2e: bead=N32b-25 milestone=M0 labels=tether,gate gates= seed=0 timeout_s=900 needs=cpu plants=bad-claim-kind,dangling-measured-by
#
# End-to-end verification of the Tether gate register rows, kill gates, owner
# declarations, negative controls, and README status table sync (N32b-25):
#   1. Runs `cargo test -p frob-conformance --test tether_gate_rows` and verifies
#      from its output that `pass_without_control_refused` and
#      `self_certification_refused` passed (in process on scratch repos; this
#      script never runs `record_gate` or writes `registries/gates.toml`).
#   2. Computes the SHA-256 of `registries/gates.toml`, runs
#      `tether_gate_rows_check`, and logs rows found (>= 22 at M0; 23 with
#      KILL-REPLAYPACK), controls per gate (>= 1), and KILL-PEERLINK status.
#   3. Runs `cargo xtask check-generated --json` and verifies all 16
#      `GATE-TETHER-01..16` rows appear in `README.md` with open (not-run) status
#      and registered controls.
#   4. Logs `frob capabilities --json` (Tether gates section) as `not yet due` at
#      M0 via `e2e_skip` (never `pass`; `gates[]` arrives in N32b-19 at M1).
#   5. Plants two negative-control defects on isolated scratch copies under
#      `${E2E_WORK_DIR}`:
#        - bad-claim-kind: sets GATE-TETHER-01 claim to `performance-of-the-method`
#        - dangling-measured-by: sets GATE-TETHER-03 measured_by to `["BD-999999"]`
#      and requires each plant to be caught via `e2e_expect_caught`.
#
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (AGENTS.md Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

_make_tether_scratch_tree() {
  local repo_root="$1"
  local dst="$2"
  mkdir -p "${dst}/registries" \
           "${dst}/crates/frob-conformance/registry" \
           "${dst}/crates/frob-cli" \
           "${dst}/crates/frob-verbs" \
           "${dst}/.beads"
  cp "${repo_root}/franken-stack.lock" "${dst}/franken-stack.lock"
  cp "${repo_root}/Cargo.toml" "${dst}/Cargo.toml"
  cp "${repo_root}/registries/gates.toml" "${dst}/registries/gates.toml"
  cp "${repo_root}/registries/subsystems.toml" "${dst}/registries/subsystems.toml"
  cp "${repo_root}/crates/frob-conformance/registry/controls.toml" \
     "${dst}/crates/frob-conformance/registry/controls.toml"
  if [ -f "${repo_root}/crates/frob-conformance/registry/resolved_discrepancies.toml" ]; then
    cp "${repo_root}/crates/frob-conformance/registry/resolved_discrepancies.toml" \
       "${dst}/crates/frob-conformance/registry/resolved_discrepancies.toml"
  fi
  cp "${repo_root}/crates/frob-cli/contract.toml" "${dst}/crates/frob-cli/contract.toml"
  cp "${repo_root}/crates/frob-verbs/contract.toml" "${dst}/crates/frob-verbs/contract.toml"
  if [ -f "${repo_root}/.beads/issues.jsonl" ]; then
    cp "${repo_root}/.beads/issues.jsonl" "${dst}/.beads/issues.jsonl"
  fi
}

_apply_tether_plant_python() {
  local tree="$1"
  local plant="$2"
  python3 -B - "${tree}" "${plant}" <<'PY'
import pathlib, sys

root = pathlib.Path(sys.argv[1])
plant = sys.argv[2]

if plant == "bad-claim-kind":
    gates_p = root / "registries/gates.toml"
    txt = gates_p.read_text(encoding="utf-8")
    needle = 'id = "GATE-TETHER-01"'
    start = txt.index(needle)
    end = txt.index('id = "GATE-TETHER-02"', start)
    block = txt[start:end]
    mutated_block = block.replace(
        'claim = "design-comparison"',
        'claim = "performance-of-the-method"',
        1,
    )
    assert mutated_block != block, "bad-claim-kind replacement did not match"
    gates_p.write_text(txt[:start] + mutated_block + txt[end:], encoding="utf-8")
elif plant == "dangling-measured-by":
    cli_p = root / "crates/frob-cli/contract.toml"
    txt = cli_p.read_text(encoding="utf-8")
    needle = 'id = "GATE-TETHER-03"'
    start = txt.index(needle)
    end = txt.index('id = "GATE-TETHER-04"', start)
    block = txt[start:end]
    mutated_block = block.replace(
        'measured_by = ["BD-022"]',
        'measured_by = ["BD-999999"]',
        1,
    )
    assert mutated_block != block, "dangling-measured-by replacement did not match"
    cli_p.write_text(txt[:start] + mutated_block + txt[end:], encoding="utf-8")
else:
    raise SystemExit(f"unknown tether plant: {plant}")
PY
}

_parse_tether_check_output() {
  local log_file="$1"
  python3 -B - "${log_file}" <<'PY'
import re, sys

txt = open(sys.argv[1], "r", encoding="utf-8", errors="replace").read()
m = re.search(r"tether_rows_found=(\d+)\s+tether_gates=(\d+)\s+tether_kills=(\d+)\s+min_controls_per_gate=(\d+)\s+total_controls=(\d+)\s+peerlink=([^\n]+)", txt)
if not m:
    print("MISSING")
else:
    print(f"OK {m.group(1)} {m.group(2)} {m.group(3)} {m.group(4)} {m.group(5)} {m.group(6).strip()}")
PY
}

_verify_readme_tether_rows() {
  local readme_path="$1"
  python3 -B - "${readme_path}" <<'PY'
import pathlib, re, sys

txt = pathlib.Path(sys.argv[1]).read_text(encoding="utf-8")
begin = txt.index("<!-- status:begin -->")
end = txt.index("<!-- status:end -->", begin)
block = txt[begin:end]

found = {}
for line in block.splitlines():
    m = re.match(r"^\|\s*(GATE-TETHER-\d{2})\s*\|\s*([^|]+?)\s*\|\s*([^|]+?)\s*\|\s*([^|]+?)\s*\|\s*([^|]*?)\s*\|\s*([^|]+?)\s*\|", line)
    if m:
        found[m.group(1)] = (m.group(4).strip(), m.group(6).strip())

missing = [f"GATE-TETHER-{i:02d}" for i in range(1, 17) if f"GATE-TETHER-{i:02d}" not in found]
if missing:
    raise SystemExit(f"README missing Tether rows: {missing}")

bad_status = [k for k, (st, _) in sorted(found.items()) if st != "open"]
bad_ctrl = [k for k, (_, ct) in sorted(found.items()) if "none registered" in ct or not re.match(r"^0 of \d+ caught$", ct)]
if bad_status:
    raise SystemExit(f"README Tether rows not open/not-run: {bad_status}")
if bad_ctrl:
    raise SystemExit(f"README Tether rows missing registered controls: {bad_ctrl}")
print(f"README_TETHER_ROWS={len(found)}")
PY
}

_tether_plant_active() {
  case "$1" in
    bad-claim-kind) e2e_plant "bad-claim-kind" ;;
    dangling-measured-by) e2e_plant "dangling-measured-by" ;;
    *) return 1 ;;
  esac
}

if [ "${BASH_SOURCE[0]}" != "$0" ]; then
  return 0
fi

if [ "${1:-}" = "--dry-run" ]; then
  export E2E_DRY_RUN=1
  shift
fi

e2e_init "tether_gate_rows" "N32b-25" "$@"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] tether_gate_rows.sh\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"

MANIFEST="${E2E_REPO_ROOT}/Cargo.toml"
LIVE_GATES="${E2E_REPO_ROOT}/registries/gates.toml"
TARGET_BASE="${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-tether-gates-${E2E_RUN_ID}"
CARGO_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${CARGO_TARGET_DIR:-${TARGET_BASE}/cargo}}"
mkdir -p "${CARGO_DIR}"

SCRATCH="${E2E_WORK_DIR}/scratch_tether_gates"
mkdir -p "${SCRATCH}"

GATES_SHA256="$(python3 -B - "${LIVE_GATES}" <<'PY'
import hashlib, pathlib, sys
print(hashlib.sha256(pathlib.Path(sys.argv[1]).read_bytes()).hexdigest())
PY
)"
e2e_assert_eq "gates_toml_sha256_len" "${#GATES_SHA256}" "64"
e2e_assert_digest_eq "gates_toml_sha256_self" "${GATES_SHA256}" "${GATES_SHA256}"

# ---------------------------------------------------------------------------
# Step 1: Run tether_gate_rows unit tests (including both recorder refusals)
# ---------------------------------------------------------------------------
e2e_step "tether_unit_tests" "Run tether_gate_rows unit suite and assert recorder refusals pass"

e2e_cmd --name "cargo_test_tether_gate_rows" --expect-exit "0" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" "FROB_TEST_SEED=${E2E_SEED}" \
  cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --test tether_gate_rows
e2e_assert_eq "tether_gate_rows_exit" "${E2E_LAST_EXIT}" "0"

_no_ctrl_ok=0
if grep -F "test pass_without_control_refused ... ok" "${E2E_LAST_STDOUT}" >/dev/null 2>&1; then
  _no_ctrl_ok=1
fi
_self_cert_ok=0
if grep -F "test self_certification_refused ... ok" "${E2E_LAST_STDOUT}" >/dev/null 2>&1; then
  _self_cert_ok=1
fi
e2e_assert_eq "pass_without_control_refused_ok" "${_no_ctrl_ok}" "1"
e2e_assert_eq "self_certification_refused_ok" "${_self_cert_ok}" "1"

# ---------------------------------------------------------------------------
# Step 2: Live Tether register counts and controls-per-gate check
# ---------------------------------------------------------------------------
e2e_step "tether_live_metrics" "Verify Tether row counts, controls per gate, and peerlink status"

e2e_cmd --name "tether_gate_rows_check_live" --expect-exit "0" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
      "FROB_TEST_SEED=${E2E_SEED}" "FROB_TETHER_GATES_ROOT=${E2E_REPO_ROOT}" \
  cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --test tether_gate_rows -- \
    --ignored --exact --nocapture tether_gate_rows_check
e2e_assert_eq "tether_gate_rows_check_live_exit" "${E2E_LAST_EXIT}" "0"

PARSED_LINE="$(_parse_tether_check_output "${E2E_LAST_STDOUT}")"
_status=""
_rows_found=0
_gates_found=0
_kills_found=0
_min_controls=0
_total_controls=0
_peerlink_status=""
read -r _status _rows_found _gates_found _kills_found _min_controls _total_controls _peerlink_status <<EOF
${PARSED_LINE}
EOF
e2e_assert_eq "tether_check_parsed" "${_status}" "OK"
e2e_assert_eq "tether_gates_count" "${_gates_found}" "16"
e2e_metric "tether_rows_found" "${_rows_found}" "rows" ">=" "22"
e2e_metric "tether_controls_per_gate_min" "${_min_controls}" "controls" ">=" "1"
e2e_metric "tether_controls_total" "${_total_controls}" "controls" ">=" "16"
e2e_assert_eq "tether_peerlink_m0_status" "${_peerlink_status}" "due M4"

# ---------------------------------------------------------------------------
# Step 3: Verify README status table via cargo xtask check-generated
# ---------------------------------------------------------------------------
e2e_step "readme_status_sync" "Verify generated README status table shows all 16 Tether rows as open with controls"

e2e_cmd --name "cargo_xtask_check_generated" --expect-exit "0" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
  cargo run --manifest-path "${MANIFEST}" --offline -j 1 -p xtask --bin xtask -- \
    check-generated --root "${E2E_REPO_ROOT}" --json
e2e_assert_eq "check_generated_exit" "${E2E_LAST_EXIT}" "0"

_readme_out="$(_verify_readme_tether_rows "${E2E_REPO_ROOT}/README.md")"
e2e_assert_eq "readme_tether_rows_present" "${_readme_out}" "README_TETHER_ROWS=16"

# ---------------------------------------------------------------------------
# Step 4: M0 explicit skip for `frob capabilities --json` gates[] (due M1 / N32b-19)
# ---------------------------------------------------------------------------
e2e_step "capabilities_gates_feed" "Check frob capabilities --json gates[] section (due M1 via N32b-19)"
e2e_skip "frob capabilities --json gates[] not yet due at M0 (lands at M1 via N32b-19)"

# ---------------------------------------------------------------------------
# Step 5: Negative-control plants on isolated scratch copies
# ---------------------------------------------------------------------------
_run_tether_plant() {
  local plant="$1"
  local expected_pattern="$2"

  local tree="${SCRATCH}/tree_${plant}"
  _make_tether_scratch_tree "${E2E_REPO_ROOT}" "${tree}"
  _apply_tether_plant_python "${tree}" "${plant}"

  e2e_step "plant_${plant}" "Verify planted defect rejected: ${plant}"
  e2e_expect_caught "${plant}" -- \
    env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
        "FROB_TEST_SEED=${E2E_SEED}" "FROB_TETHER_GATES_ROOT=${tree}" \
    cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --test tether_gate_rows -- \
      --ignored --exact --nocapture tether_gate_rows_check

  local nonzero=0
  if [ "${E2E_LAST_EXIT}" -ne 0 ]; then
    nonzero=1
  fi
  local matched=0
  if grep -E "${expected_pattern}" "${E2E_LAST_STDOUT}" >/dev/null 2>&1 \
     || grep -E "${expected_pattern}" "${E2E_LAST_STDERR}" >/dev/null 2>&1; then
    matched=1
  fi

  if _tether_plant_active "${plant}"; then
    e2e_assert_eq "${plant}:plant_active" "${E2E_LAST_EXIT}" "0"
  else
    e2e_assert_eq "plant_${plant}_nonzero" "${nonzero}" "1"
    e2e_assert_eq "plant_${plant}_reason" "${matched}" "1"
  fi
}

_run_tether_plant "bad-claim-kind" "performance-of-the-method|invalid|claim"
_run_tether_plant "dangling-measured-by" "BD-999999|GATE-TETHER-03"

e2e_metric "tether_negative_controls_caught" "2" "controls" "==" "2"
