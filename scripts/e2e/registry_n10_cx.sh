#!/usr/bin/env bash
# e2e: bead=N10-CX milestone=M1 labels=gauntlet,registry,spine gates=GATE-GAUNT-01 seed=0 timeout_s=1800 needs=cpu plants=delete-entry,duplicate-entry,bad-kind,remove-cx072-gate,misspell-gate
#
# End-to-end verification of the Constructions counterexample registry (N10-CX, CX-019..=CX-097,
# 79 entries across 39 constructions; C-11 has 0; GATE-GAUNT-01):
#
#   1. g0_laws                  Run `g0_laws -- cx_` verifying `law:cx_constructions@host`.
#   2. unit_tests               Run all 12 named unit tests in `cx_constructions`.
#   3. seed_and_join            Seed an isolated scratch copy twice via `seed_controls --ignored seed`
#                               (verifying second pass is a strict no-op with identical controls.toml
#                               digest), then run `seed_join` on that scratch tree.
#   4. printout_and_obligations Verify `COUNTEREXAMPLES.md` and `cx_constructions.md` parity, log
#                               runnable/obligation/open-finding counts against 79.
#   5. planted_negatives        Plant all five negative controls one at a time on isolated scratch
#                               copies (`delete-entry`, `duplicate-entry`, `bad-kind`,
#                               `remove-cx072-gate`, `misspell-gate`) and prove each fails its exact
#                               named test with the expected first-differing diagnostic.
#   6. evidence_block           Verify committed registries untouched and emit D0/G0 evidence JSON.
#
# Calls no `frob` verb. Never mutates committed checkout files or calls `record_gate` (STD-E2E).
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (AGENTS.md Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

_in_workspace() {
  local work_dir="$PWD" status=0
  cd "${E2E_REPO_ROOT}" || return
  "$@" || status=$?
  cd "${work_dir}" || return
  return "${status}"
}

_file_digest() {
  python3 -B - "$1" <<'PY'
import hashlib, pathlib, sys
print(hashlib.sha256(pathlib.Path(sys.argv[1]).read_bytes()).hexdigest())
PY
}

_is_sha256_hex() {
  local val="$1"
  [ "${#val}" -eq 64 ] || return 1
  case "${val}" in
    *[!0-9a-f]*) return 1 ;;
  esac
  return 0
}

_hits() {
  awk -v marker="$1" 'index($0, marker) {n++} END {print n+0}' "$2"
}

_stage_scratch_tree() {
  local src="$1"
  local dst="$2"
  python3 -B - "${src}" "${dst}" <<'PY'
import os, pathlib, shutil, sys

src = pathlib.Path(sys.argv[1])
dst = pathlib.Path(sys.argv[2])
files = [
    "Cargo.toml",
    "franken-stack.lock",
    "registries/gates.toml",
    "registries/decisions.toml",
    "registries/refusals.toml",
    "registries/invariants.toml",
    "registries/risks.toml",
    "registries/certifiers.toml",
    "registries/safety.toml",
    "crates/frob-conformance/registry/allocations.toml",
    "crates/frob-conformance/registry/counterexamples.toml",
    "crates/frob-conformance/registry/controls.toml",
    "crates/frob-conformance/registry/known_answers.toml",
    "crates/frob-conformance/registry/relations.toml",
    "crates/frob-conformance/registry/rule_gates.toml",
    "crates/frob-conformance/registry/seed_map.toml",
    "crates/frob-conformance/registry/seed_findings.toml",
    "crates/frob-conformance/registry/constructions.toml",
    "crates/frob-conformance/registry/pilots.toml",
    "crates/frob-conformance/registry/bets.toml",
    "crates/frob-conformance/registry/obligations.toml",
    "crates/frob-conformance/registry/certifiers.toml",
    "crates/frob-conformance/registry/safety.toml",
    "planning/fable/beads/integration/load_state/main/idmap.json",
    "docs/gauntlet/cx_constructions.md",
    "docs/registers/COUNTEREXAMPLES.md",
]
for rel in files:
    sp = src / rel
    if sp.is_file():
        dp = dst / rel
        dp.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(sp, dp)
for rel_dir in ["docs/derivations", "docs/pilots", "fixtures", "receipts"]:
    sp = src / rel_dir
    dp = dst / rel_dir
    if sp.is_dir() and not dp.exists():
        dp.parent.mkdir(parents=True, exist_ok=True)
        os.symlink(sp, dp)
PY
}

_apply_n10_plant() {
  local plant="$1"
  local dst="$2"
  python3 -B - "${plant}" "${dst}" <<'PY'
import pathlib, re, sys

plant = sys.argv[1]
dst = pathlib.Path(sys.argv[2])
cx_path = dst / "crates/frob-conformance/registry/counterexamples.toml"
raw = cx_path.read_text(encoding="utf-8")

def find_block(text: str, cid: str) -> tuple[int, int]:
    needle = f'[[cx]]\nid = "{cid}"\n'
    start = text.find(needle)
    assert start != -1, f"could not locate {cid} in {cx_path}"
    nxt = text.find("\n[[cx]]\n", start + len(needle))
    end = nxt if nxt != -1 else len(text)
    return start, end

if plant == "delete-entry":
    s, e = find_block(raw, "CX-042")
    mutated = raw[:s].rstrip() + "\n" + raw[e:]
elif plant == "duplicate-entry":
    s, e = find_block(raw, "CX-042")
    mutated = raw + "\n\n" + raw[s:e].strip() + "\n"
elif plant == "bad-kind":
    s, e = find_block(raw, "CX-019")
    blk = raw[s:e]
    mut_blk = blk.replace('control_kind = "mutation"', 'control_kind = "mutaton"', 1)
    assert mut_blk != blk, "CX-019 did not carry mutation control_kind"
    mutated = raw[:s] + mut_blk + raw[e:]
elif plant == "remove-cx072-gate":
    s, e = find_block(raw, "CX-072")
    blk = raw[s:e]
    mut_blk = blk.replace(', "GATE-CORTEX-10"', "", 1)
    assert mut_blk != blk, "CX-072 did not list GATE-CORTEX-10"
    mutated = raw[:s] + mut_blk + raw[e:]
elif plant == "misspell-gate":
    s, e = find_block(raw, "CX-094")
    blk = raw[s:e]
    mut_blk = blk.replace('"GATE-AUGUR-16"', '"GATE-AUGUR-016"', 1)
    assert mut_blk != blk, "CX-094 did not list GATE-AUGUR-16"
    mutated = raw[:s] + mut_blk + raw[e:]
else:
    raise SystemExit(f"unknown plant: {plant}")

assert mutated != raw, f"plant {plant} produced no change"
cx_path.write_text(mutated, encoding="utf-8")
PY
}

# Behavioral verifier for libtest negative-control catches:
# Requires exact exit 101, libtest `test <fn> ... FAILED`, and both expected diagnostic tokens.
_plant_output_proves_catch() {
  local exit_code="$1"
  local combined_file="$2"
  local test_fn="$3"
  local tok1="$4"
  local tok2="${5:-}"
  [ "${exit_code}" = "101" ] || return 1
  grep -Fq "test ${test_fn} ... FAILED" "${combined_file}" || return 1
  grep -Fq "${tok1}" "${combined_file}" || return 1
  if [ -n "${tok2}" ]; then
    grep -Fq "${tok2}" "${combined_file}" || return 1
  fi
  return 0
}

_assert_plant_catch() {
  local assert_name="$1"
  local exit_code="$2"
  local stdout_file="$3"
  local stderr_file="$4"
  local test_fn="$5"
  local tok1="$6"
  local tok2="${7:-}"
  local combined="${E2E_WORK_DIR}/${assert_name}.combined.log"
  cat "${stdout_file}" "${stderr_file}" > "${combined}" 2>/dev/null || true
  # Emit a real STD-E2E `kind="negative-control"` assert on GATE-GAUNT-01 so
  # `frob-e2e lint` records `controls_caught > 0` and verifies exact libtest failure.
  e2e_assert_libtest_control "${assert_name}" "GATE-GAUNT-01" --exact "${test_fn}"
  if _plant_output_proves_catch "${exit_code}" "${combined}" "${test_fn}" "${tok1}" "${tok2}"; then
    e2e_assert_eq "${assert_name}_diagnostic" "1" "1" --gate "GATE-GAUNT-01"
    return 0
  else
    e2e_assert_eq "${assert_name}_diagnostic" "0" "1" --gate "GATE-GAUNT-01"
    return 1
  fi
}

if [[ "${BASH_SOURCE[0]}" != "$0" ]]; then
  return 0
fi

if [[ "${1:-}" == "--dry-run" ]]; then
  export E2E_DRY_RUN=1
  shift
fi

e2e_init "registry_n10_cx" "N10-CX" "$@"
cd "${E2E_REPO_ROOT}" || exit 2
e2e_gate "GATE-GAUNT-01"

DRY="${E2E_DRY_RUN:-0}"
export FROB_TEST_SEED="${E2E_SEED}"
export FROB_MILESTONE="M1"

if [ "${DRY}" != "1" ]; then
  CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$(frob_target_dir "frob-n10-cx-${E2E_RUN_ID}")}"
  export CARGO_TARGET_DIR
  mkdir -p "${CARGO_TARGET_DIR}"
  frob_disk_preflight "${CARGO_TARGET_DIR}" 5
  export RCH_REQUIRE_REMOTE=1
  export CARGO_BUILD_JOBS=1
  export FROB_GAUNTLET_RECEIPTS_DIR="${E2E_WORK_DIR}/receipts"
  export FROB_CX_SCRATCH="${E2E_WORK_DIR}/scratch"
  mkdir -p "${FROB_GAUNTLET_RECEIPTS_DIR}" "${FROB_CX_SCRATCH}"
fi

CARGO_TEST=(cargo test --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" --offline -j 1 --config profile.dev.debug=0 --config profile.test.debug=0 -p frob-conformance --test)

_run_verify_plant() {
  local plant="$1"
  local test_fn="$2"
  local tok1="$3"
  local tok2="${4:-}"
  local pdir="${E2E_WORK_DIR}/verify-plant-${plant}"
  e2e_step "plant_${plant}" "Verify planted defect ${plant} fails ${test_fn}"
  if [ "${DRY}" = "1" ]; then
    e2e_cmd --name "plant_${plant}" -- "${CARGO_TEST[@]}" cx_constructions -- --exact "${test_fn}" --nocapture
    exit 77
  fi
  _stage_scratch_tree "${E2E_REPO_ROOT}" "${pdir}"
  _apply_n10_plant "${plant}" "${pdir}"
  _in_workspace e2e_cmd --name "plant_${plant}" --expect-exit 0,101 -- \
    env "FROB_N10_CX_ROOT=${pdir}" "${CARGO_TEST[@]}" cx_constructions -- --exact "${test_fn}" --nocapture || true
  local combined="${E2E_WORK_DIR}/verify_${plant}.combined.log"
  cat "${E2E_LAST_STDOUT}" "${E2E_LAST_STDERR}" > "${combined}" 2>/dev/null || true
  if [ "${E2E_LAST_EXIT}" = "0" ]; then
    # Plant survived: emit passing assert and exit 0 so `run-all.sh --verify-plants` flags survival.
    e2e_assert_eq "plant_${plant}_exit" "0" "0" --gate "GATE-GAUNT-01"
    exit 0
  fi
  if _plant_output_proves_catch "${E2E_LAST_EXIT}" "${combined}" "${test_fn}" "${tok1}" "${tok2}"; then
    # Authentic catch: emit single plant-named failed assert so `_e2e_finish` exits 1 with lint=0.
    e2e_assert_eq "plant_${plant}_rejected" "rejected:${test_fn}:${tok1}" "accepted" --gate "GATE-GAUNT-01"
    exit 0
  fi
  # Compile errors, missing binary (127), or unrelated panics are harness errors (exit 2), never a catch.
  e2e_assert_eq "harness_driver_execution_error" "exit=${E2E_LAST_EXIT}" "libtest_failure_with_diagnostic" --gate "GATE-GAUNT-01"
  exit 2
}

if e2e_plant "delete-entry"; then
  _run_verify_plant "delete-entry" "cx_chapter10_count" "78" "79"
elif e2e_plant "duplicate-entry"; then
  _run_verify_plant "duplicate-entry" "cx_chapter10_count" "duplicate id" "CX-042"
elif e2e_plant "bad-kind"; then
  _run_verify_plant "bad-kind" "cx_kind_closed_list" "mutaton" ""
elif e2e_plant "remove-cx072-gate"; then
  _run_verify_plant "remove-cx072-gate" "cx_gates_match_table" "CX-072" "GATE-CORTEX-10"
elif e2e_plant "misspell-gate"; then
  _run_verify_plant "misspell-gate" "cx_gates_exist" "GATE-AUGUR-016" "CX-094"
fi

LIVE_CONTROLS="${E2E_REPO_ROOT}/crates/frob-conformance/registry/controls.toml"
LIVE_CX="${E2E_REPO_ROOT}/crates/frob-conformance/registry/counterexamples.toml"
LIVE_CONTROLS_BEFORE=""
LIVE_CX_BEFORE=""
if [ "${DRY}" != "1" ]; then
  LIVE_CONTROLS_BEFORE="$(_file_digest "${LIVE_CONTROLS}")"
  LIVE_CX_BEFORE="$(_file_digest "${LIVE_CX}")"
fi

# ---------------------------------------------------------------------------
# Step 1: g0_laws -- cx_ (verifies law:cx_constructions@host in Tier G0)
# ---------------------------------------------------------------------------
e2e_step "g0_laws" "Run G0 laws cx_ check including law:cx_constructions@host"
_in_workspace e2e_tier "g0_laws" "cx_"
if [ "${DRY}" != "1" ]; then
  e2e_assert_eq "g0_laws_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-01"
  e2e_assert_file "g0_laws_receipt" "${E2E_LAST_RECEIPT}" --gate "GATE-GAUNT-01"
  _constr_ok="$(python3 -B - "${E2E_LAST_RECEIPT}" <<'PY'
import json, pathlib, sys
doc = json.loads(pathlib.Path(sys.argv[1]).read_text(encoding="utf-8"))
entry = next((e for e in doc.get("entries", []) if e.get("id") == "law:cx_constructions@host"), None)
print("pass" if entry and entry.get("outcome") == "pass" else "missing_or_failed")
PY
)"
  e2e_assert_eq "g0_constructions_outcome" "${_constr_ok}" "pass" --gate "GATE-GAUNT-01"
fi

# ---------------------------------------------------------------------------
# Step 2: All 12 named N10-CX unit tests
# ---------------------------------------------------------------------------
e2e_step "unit_tests" "Run all 12 N10-CX unit tests in cx_constructions"
_in_workspace e2e_cmd --name "unit_tests" -- \
  "${CARGO_TEST[@]}" cx_constructions -- --test-threads=1 --nocapture --format=pretty
_entries_live=0
_seeded_live=0
_runnable_live=0
_obligations_live=0
_findings_live=0
if [ "${DRY}" != "1" ]; then
  e2e_assert_eq "unit_tests_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-01"
  e2e_assert_eq "unit_tests_12_passed" "$(_hits '12 passed; 0 failed' "${E2E_LAST_STDOUT}")" "1" --gate "GATE-GAUNT-01"
  read -r _entries_live _seeded_live _runnable_live _obligations_live _findings_live <<EOF
$(python3 -B - "${E2E_LAST_STDOUT}" <<'PY'
import pathlib, re, sys
txt = pathlib.Path(sys.argv[1]).read_text(encoding="utf-8")
m = re.search(r"N10_CX_SEED_SUMMARY entries=(\d+) seeded=(\d+) runnable=(\d+) obligations=(\d+) findings=(\d+)", txt)
if not m:
    print("0 0 0 0 0")
else:
    print(f"{m.group(1)} {m.group(2)} {m.group(3)} {m.group(4)} {m.group(5)}")
PY
)
EOF
fi

# ---------------------------------------------------------------------------
# Step 3: Seed isolated scratch tree twice (idempotency by digest) + join
# ---------------------------------------------------------------------------
SEED_TREE="${E2E_WORK_DIR}/seeded"
SEED_DIGEST_1=""
SEED_DIGEST_2=""
if [ "${DRY}" != "1" ]; then
  _stage_scratch_tree "${E2E_REPO_ROOT}" "${SEED_TREE}"
fi

e2e_step "seed_pass_1" "Seed isolated scratch registry (pass 1)"
_in_workspace e2e_cmd --name "seed_pass_1" -- \
  env "FROB_SEED_ROOT=${SEED_TREE}" "${CARGO_TEST[@]}" seed_controls -- --ignored --exact seed --nocapture
if [ "${DRY}" != "1" ]; then
  e2e_assert_eq "seed_pass_1_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-01"
  e2e_assert_eq "seed_pass_1_ran" "$(_hits 'seed_controls: plan_time=' "${E2E_LAST_STDOUT}")" "1" --gate "GATE-GAUNT-01"
  SEED_DIGEST_1="$(_file_digest "${SEED_TREE}/crates/frob-conformance/registry/controls.toml")"
fi

e2e_step "seed_pass_2" "Re-seed isolated scratch registry (pass 2 must be byte-identical no-op)"
_in_workspace e2e_cmd --name "seed_pass_2" -- \
  env "FROB_SEED_ROOT=${SEED_TREE}" "${CARGO_TEST[@]}" seed_controls -- --ignored --exact seed --nocapture
if [ "${DRY}" != "1" ]; then
  e2e_assert_eq "seed_pass_2_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-01"
  e2e_assert_eq "seed_pass_2_noop" "$(_hits 'noop=true' "${E2E_LAST_STDOUT}")" "1" --gate "GATE-GAUNT-01"
  SEED_DIGEST_2="$(_file_digest "${SEED_TREE}/crates/frob-conformance/registry/controls.toml")"
  _d1_ok=0
  _d2_ok=0
  if _is_sha256_hex "${SEED_DIGEST_1}"; then _d1_ok=1; fi
  if _is_sha256_hex "${SEED_DIGEST_2}"; then _d2_ok=1; fi
  e2e_assert_eq "seed_digest_1_valid_sha256" "${_d1_ok}" "1" --gate "GATE-GAUNT-01"
  e2e_assert_eq "seed_digest_2_valid_sha256" "${_d2_ok}" "1" --gate "GATE-GAUNT-01"
  e2e_assert_digest_eq "seed_idempotent_controls_digest" "${SEED_DIGEST_2}" "${SEED_DIGEST_1}" --gate "GATE-GAUNT-01"
fi

e2e_step "seed_join" "Run PO-GAUNT-03 completeness join on seeded scratch tree"
_in_workspace e2e_cmd --name "seed_join" -- \
  env "FROB_SEED_ROOT=${SEED_TREE}" "${CARGO_TEST[@]}" seed_join -- --nocapture
if [ "${DRY}" != "1" ]; then
  e2e_assert_eq "seed_join_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-01"
  e2e_assert_eq "seed_join_ran" "$(_hits 'seed_join: cx_rows=' "${E2E_LAST_STDOUT}")" "1" --gate "GATE-GAUNT-01"
fi

# ---------------------------------------------------------------------------
# Step 4: Printout round-trip + obligations/open-findings accounting against 79
# ---------------------------------------------------------------------------
e2e_step "printout_and_obligations" "Verify printouts and report counts against 79"
if [ "${DRY}" != "1" ]; then
  e2e_metric "n10_cx_entries" "${_entries_live}" "entries" "==" "79" --gate "GATE-GAUNT-01"
  e2e_metric "n10_cx_accounted" "$((_seeded_live + _findings_live))" "entries" "==" "79" --gate "GATE-GAUNT-01"
  e2e_metric "n10_cx_seeded_controls" "${_seeded_live}" "controls" --observe
  e2e_metric "n10_cx_runnable_controls" "${_runnable_live}" "controls" --observe
  e2e_metric "n10_cx_obligations" "${_obligations_live}" "controls" --observe
  e2e_metric "n10_cx_open_findings" "${_findings_live}" "findings" --observe
fi

# ---------------------------------------------------------------------------
# Step 5: Plant all five negative controls one at a time on isolated scratch copies
# ---------------------------------------------------------------------------
e2e_step "planted_negatives" "Plant and catch all five N10-CX negative controls on scratch copies"
_plants_caught=0
if [ "${DRY}" != "1" ]; then
  for _spec in \
    "delete-entry:cx_chapter10_count:78:79" \
    "duplicate-entry:cx_chapter10_count:duplicate id:CX-042" \
    "bad-kind:cx_kind_closed_list:mutaton:" \
    "remove-cx072-gate:cx_gates_match_table:CX-072:GATE-CORTEX-10" \
    "misspell-gate:cx_gates_exist:GATE-AUGUR-016:CX-094"
  do
    IFS=':' read -r _p _fn _t1 _t2 <<EOF
${_spec}
EOF
    _pdir="${E2E_WORK_DIR}/plants/${_p}"
    _stage_scratch_tree "${E2E_REPO_ROOT}" "${_pdir}"
    _apply_n10_plant "${_p}" "${_pdir}"
    _in_workspace e2e_cmd --name "step5_${_p}" --expect-exit 0,101 -- \
      env "FROB_N10_CX_ROOT=${_pdir}" "${CARGO_TEST[@]}" cx_constructions -- --exact "${_fn}" --nocapture || true
    if _assert_plant_catch "step5_${_p}_caught" "${E2E_LAST_EXIT}" "${E2E_LAST_STDOUT}" "${E2E_LAST_STDERR}" "${_fn}" "${_t1}" "${_t2}"; then
      _plants_caught=$((_plants_caught + 1))
    fi
  done
  # Also confirm delete-entry fails cx_ids_append_only directly.
  _in_workspace e2e_cmd --name "step5_delete_entry_append_only" --expect-exit 0,101 -- \
    env "FROB_N10_CX_ROOT=${E2E_WORK_DIR}/plants/delete-entry" "${CARGO_TEST[@]}" cx_constructions -- --exact cx_ids_append_only --nocapture || true
  _assert_plant_catch "step5_delete_entry_append_only_caught" "${E2E_LAST_EXIT}" "${E2E_LAST_STDOUT}" "${E2E_LAST_STDERR}" "cx_ids_append_only" "CX-042" "" || true
  e2e_metric "n10_cx_plants_caught" "${_plants_caught}" "plants" "==" "5" --gate "GATE-GAUNT-01"
fi

# ---------------------------------------------------------------------------
# Step 6: Verify committed registries untouched and emit D0/G0 evidence JSON
# ---------------------------------------------------------------------------
e2e_step "evidence_block" "Verify live checkout registries untouched and emit evidence block"
if [ "${DRY}" = "1" ]; then
  exit 77
fi

LIVE_CONTROLS_AFTER="$(_file_digest "${LIVE_CONTROLS}")"
LIVE_CX_AFTER="$(_file_digest "${LIVE_CX}")"
e2e_assert_digest_eq "live_controls_unchanged" "${LIVE_CONTROLS_AFTER}" "${LIVE_CONTROLS_BEFORE}" --gate "GATE-GAUNT-01"
e2e_assert_digest_eq "live_counterexamples_unchanged" "${LIVE_CX_AFTER}" "${LIVE_CX_BEFORE}" --gate "GATE-GAUNT-01"

_ev_file="${E2E_ARTIFACTS_DIR}/evidence.json"
printf '{"claim":"known-answer","class":"Tested","tier":"G0:host","determinism":"D0","seed":%s,"gate":"GATE-GAUNT-01","bead":"N10-CX","entries":%s,"seeded_controls":%s,"runnable_controls":%s,"obligations":%s,"open_findings":%s,"plants_caught":%s,"controls_digest_pass1":"%s","controls_digest_pass2":"%s"}\n' \
  "${E2E_SEED}" "${_entries_live}" "${_seeded_live}" "${_runnable_live}" "${_obligations_live}" "${_findings_live}" "${_plants_caught}" "${SEED_DIGEST_1}" "${SEED_DIGEST_2}" \
  > "${_ev_file}"

e2e_cmd --name "emit_evidence_json" -- cat "${_ev_file}"
e2e_assert_json "evidence_claim" "/claim" "known-answer" --gate "GATE-GAUNT-01"
e2e_assert_json "evidence_class" "/class" "Tested" --gate "GATE-GAUNT-01"
e2e_assert_json "evidence_tier" "/tier" "G0:host" --gate "GATE-GAUNT-01"
e2e_assert_json "evidence_determinism" "/determinism" "D0" --gate "GATE-GAUNT-01"
e2e_assert_json "evidence_seed" "/seed" "0" --gate "GATE-GAUNT-01"
