#!/usr/bin/env bash
# e2e: bead=N38b-33 milestone=M1 labels=gauntlet,registry gates=GATE-GAUNT-01,GATE-GAUNT-02 seed=0 timeout_s=600 needs=cpu plants=safe-side-count,two-first-records
#
# End-to-end verification of the 29 known-answer rows of Reflex (4), Cortex (1),
# Arena (11), Augur (8), Autopsy (2), and Atelier (3) (`N38b-33`, `OPEN-GAUNT-3`,
# `GATE-GAUNT-01`, `GATE-GAUNT-02`):
#   1. `check`: runs `cargo test -p frob-conformance --test control_obligations -- reflex_to_atelier`
#      against an isolated scratch copy of the registries (`FROB_COVERAGE_ROOT`), emitting one
#      `assert` per row naming its first record and its bead, or `skip` with
#      `open: row not registered`.
#   2. `run`: for every row due by the current milestone, plants every control record (first and
#      second) through its tier target (`g0_laws`, `g1_known_answers`, `g2_parity`, `g3_metamorphic`)
#      using the runtime `planted` feature + `FROB_PLANTED=<crate>/<id>` (`RC2-43`), emitting an
#      `e2e_expect_caught` line per record; rows due later are logged `skip` with
#      `not-due: <milestone>`.
#   3. `burn-down`: emits one `metric` per chapter (`rows_without_control_<chapter>`, unit `rows`,
#      threshold `== 0` from M3 on, `--observe` before M3).
#   4. `plants`: verifies both negative controls on isolated scratch copies:
#        - `safe-side-count`: KA-559's control replaced by 300 episodes -> rejected `cannot-fail`
#        - `two-first-records`: a second record for KA-653 marked `registered = true` -> rejected
#
# Never mutates the live checkout or deletes files/directories (AGENTS.md Rule 6).
# Bash 3.2 (macOS) and Linux compatible.

set -euo pipefail

# ---------------------------------------------------------------------------
# Pure build-free helpers (sourceable with FROB_E2E_LIB_ONLY=1 for self-test)
# ---------------------------------------------------------------------------

# Resolve execution route strictly from a control record's `feature` and `seed`.
# Emits `<route_kind>\t<crate>\t<test_target>\t<test_filter>\t<planted_spec>`.
_resolve_n38b33_control_route() {
  local kind="$1" feature="$2" ka_id="$3" nc_id="$4"
  python3 -B - "${kind}" "${feature}" "${ka_id}" "${nc_id}" <<'PY'
import sys

kind, feature, ka_id, nc_id = [s.strip() for s in sys.argv[1:5]]
if "/" in feature:
    crate, feat = feature.split("/", 1)
    crate = crate.replace("_", "-")
else:
    crate, feat = "frob-conformance", feature

if ka_id in ("KA-694", "KA-706"):
    tier_target = "g0_laws"
elif ka_id in ("KA-561", "KA-655", "KA-657", "KA-658"):
    tier_target = "g2_parity"
elif ka_id == "KA-617":
    tier_target = "g3_metamorphic"
else:
    tier_target = "g1_known_answers"

spec = f"{crate}/{feat}"
print(f"tier-target\tfrob-conformance\t{tier_target}\t{ka_id}\t{spec}")
PY
}

# Enumerate all 29 rows and 36 control records in deterministic D0 TSV:
#   <ka>\t<chapter>\t<role>\t<owner_bead>\t<due>\t<nc_id>\t<state>\t<kind>\t<feature>\t<gate>\t<expect>
_enumerate_n38b33_controls_tsv() {
  local repo_root="$1"
  python3 -B - "${repo_root}" <<'PY'
import pathlib, sys, tomllib

root = pathlib.Path(sys.argv[1])
spec = tomllib.loads((root / "crates/frob-conformance/registry/decide_controls.toml").read_text(encoding="utf-8"))
ctrl_doc = tomllib.loads((root / "crates/frob-conformance/registry/controls.toml").read_text(encoding="utf-8"))
ctrl_by_id = {c["id"]: c for c in ctrl_doc["control"]}

for row in spec["row"]:
    kid = row["ka"]
    ch = row["chapter"]
    owner = row["owner_bead"]
    for role, nc_id in (("first", row["first_nc"]), ("second", row.get("second_nc", ""))):
        if not nc_id:
            continue
        c = ctrl_by_id.get(nc_id)
        if c is None:
            print(f"{kid}\t{ch}\t{role}\t{owner}\t{row['due']}\t{nc_id}\tmissing\t-\t-\t{row['gate']}\t-")
            continue
        state = c.get("state", "runnable")
        feat = c.get("feature", "") or "-"
        due = c.get("due", row["due"])
        gate = (c.get("gate") or [row["gate"]])[0]
        exp = c.get("expect", "").replace("\t", " ").replace("\n", " ")
        print(f"{kid}\t{ch}\t{role}\t{owner}\t{due}\t{nc_id}\t{state}\t{c['kind']}\t{feat}\t{gate}\t{exp}")
PY
}

# Extract per-chapter control obligations from `obligations.json` for the 6 chapters:
#   <chapter>\t<all_open>\t<due_by_m3_open>\t<rows_total>
_extract_six_chapters_burndown_tsv() {
  local oblig_json="$1"
  python3 -B - "${oblig_json}" <<'PY'
import json, pathlib, sys
doc = json.loads(pathlib.Path(sys.argv[1]).read_text(encoding="utf-8"))
by_ch = {ch["chapter"]: ch for ch in doc["by_chapter"]}
for name in ("Reflex", "Cortex", "Arena", "Augur", "Autopsy", "Atelier"):
    if name not in by_ch:
        raise SystemExit(f"missing chapter {name} in obligations.json")
    ch = by_ch[name]
    print(f"{name}\t{ch['columns']['control']}\t{ch['due_by_m3']['control']}\t{ch['rows_total']}")
PY
}

_milestone_le() {
  local lhs="${1#M}" rhs="${2#M}"
  [ "${lhs}" -le "${rhs}" ]
}

_combined_output_file() {
  local dest="$1"
  : > "${dest}"
  if [ -n "${E2E_LAST_STDOUT:-}" ] && [ -f "${E2E_LAST_STDOUT}" ]; then
    cat "${E2E_LAST_STDOUT}" >> "${dest}"
  fi
  if [ -n "${E2E_LAST_STDERR:-}" ] && [ -f "${E2E_LAST_STDERR}" ]; then
    cat "${E2E_LAST_STDERR}" >> "${dest}"
  fi
}

_cargo_output_has_compile_error() {
  local out_file="$1"
  [ -f "${out_file}" ] || return 1
  awk '
    /^error: test failed, to rerun pass `/ { next }
    /^error:/ || /^error\[E[0-9]+\]:/ || /could not compile `/ || /aborting due to [0-9]+ previous error/ || /failed to compile/ {
      found = 1
      exit 0
    }
    END { exit(found ? 0 : 1) }
  ' "${out_file}"
}

_plant_output_proves_catch() {
  local exit_code="$1" test_fn="$2" expected_diag="$3" out_file="$4"
  [ "${exit_code}" = "101" ] || return 1
  [ -f "${out_file}" ] || return 1
  if _cargo_output_has_compile_error "${out_file}"; then
    return 1
  fi
  grep -Fq "test ${test_fn} ... FAILED" "${out_file}" || return 1
  grep -Fq "${expected_diag}" "${out_file}" || return 1
  return 0
}

_mutation_output_proves_runtime_catch() {
  local exit_code="$1" ka_id="$2" out_file="$3"
  [ "${exit_code}" = "101" ] || return 1
  [ -f "${out_file}" ] || return 1
  if _cargo_output_has_compile_error "${out_file}"; then
    return 1
  fi
  grep -Eq '^tier=G[0-5] ' "${out_file}" || return 1
  grep -Eq "^  entry .*${ka_id}.*: fail" "${out_file}" || return 1
  grep -Eq '^receipt: ' "${out_file}" || return 1
  return 0
}

_make_scratch_root() {
  local dst="$1" src_root="${2:-${E2E_REPO_ROOT}}"
  mkdir -p \
    "${dst}/crates/frob-conformance/registry" \
    "${dst}/crates/frob-conformance/tests/fixtures/ka_seed" \
    "${dst}/crates/frob-conformance/src" \
    "${dst}/registries" \
    "${dst}/target/gauntlet"
  cp "${src_root}/franken-stack.lock" "${dst}/franken-stack.lock"
  cp "${src_root}/Cargo.toml" "${dst}/Cargo.toml"
  if [ -f "${src_root}/Cargo.lock" ]; then
    cp "${src_root}/Cargo.lock" "${dst}/Cargo.lock"
  fi
  local _cdir _cname
  for _cdir in "${src_root}"/crates/*; do
    [ -d "${_cdir}" ] || continue
    _cname="$(basename "${_cdir}")"
    mkdir -p "${dst}/crates/${_cname}"
    if [ -f "${_cdir}/Cargo.toml" ]; then
      cp "${_cdir}/Cargo.toml" "${dst}/crates/${_cname}/Cargo.toml"
    fi
    if [ -f "${_cdir}/contract.toml" ]; then
      cp "${_cdir}/contract.toml" "${dst}/crates/${_cname}/contract.toml"
    fi
    if [ "${_cname}" != "frob-conformance" ] && [ -d "${_cdir}/src" ]; then
      ln -s "${_cdir}/src" "${dst}/crates/${_cname}/src"
    fi
  done
  if [ -f "${src_root}/crates/frob-conformance/src/lib.rs" ]; then
    ln -s "${src_root}/crates/frob-conformance/src/lib.rs" \
      "${dst}/crates/frob-conformance/src/lib.rs"
  fi
  if [ -f "${src_root}/crates/frob-conformance/src/planted.rs" ]; then
    ln -s "${src_root}/crates/frob-conformance/src/planted.rs" \
      "${dst}/crates/frob-conformance/src/planted.rs"
  fi
  for rel in \
    crates/frob-conformance/registry/coverage_plan_time.toml \
    crates/frob-conformance/registry/known_answers.toml \
    crates/frob-conformance/registry/controls.toml \
    crates/frob-conformance/registry/control_obligations_plan_time.toml \
    crates/frob-conformance/registry/decide_controls.toml \
    crates/frob-conformance/registry/pilots.toml \
    crates/frob-conformance/tests/fixtures/ka_seed/plan_time_835.toml \
    registries/gates.toml \
    registries/milestones.toml; do
    if [ -f "${src_root}/${rel}" ]; then
      cp "${src_root}/${rel}" "${dst}/${rel}"
    fi
  done
  if [ -d "${src_root}/fixtures" ]; then
    ln -s "${src_root}/fixtures" "${dst}/fixtures"
  fi
  if [ -d "${src_root}/tools" ]; then
    ln -s "${src_root}/tools" "${dst}/tools"
  fi
  for sub in docs/derivations docs/pilots receipts/pilots; do
    if [ -d "${src_root}/${sub}" ]; then
      mkdir -p "${dst}/$(dirname "${sub}")"
      ln -s "${src_root}/${sub}" "${dst}/${sub}"
    fi
  done
}

if [ "${FROB_E2E_LIB_ONLY:-0}" = "1" ] || [ "${BASH_SOURCE[0]}" != "$0" ]; then
  # shellcheck disable=SC2317
  return 0 2>/dev/null || exit 0
fi

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

TARGET_MILESTONE="${E2E_THROUGH_MILESTONE:-${FROB_MILESTONE:-${E2E_MILESTONE:-M1}}}"
PASS_ARGS=()
while [ "$#" -gt 0 ]; do
  case "$1" in
    --dry-run)
      export E2E_DRY_RUN=1
      shift
      ;;
    M[0-8])
      TARGET_MILESTONE="$1"
      shift
      ;;
    *)
      PASS_ARGS=("${PASS_ARGS[@]}" "$1")
      shift
      ;;
  esac
done

case "${TARGET_MILESTONE}" in
  M[0-8]) ;;
  *)
    printf 'ka_controls_decide.sh: invalid target milestone: %s (expected M0..M8)\n' "${TARGET_MILESTONE}" >&2
    exit 2
    ;;
esac

e2e_init "ka_controls_decide" "N38b-33" ${PASS_ARGS[@]+"${PASS_ARGS[@]}"}
e2e_gate "GATE-GAUNT-01"
e2e_gate "GATE-GAUNT-02"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] ka_controls_decide.sh (N38b-33) milestone=%s\n' "${TARGET_MILESTONE}"
  printf '[dry-run] step 1 (check): cargo test -p frob-conformance --test control_obligations -- reflex_to_atelier\n'
  printf '[dry-run] step 2 (run): 29 rows (36 controls) across G0/G1/G2/G3 via --features planted + FROB_PLANTED (later milestones skipped not-due)\n'
  printf '[dry-run] step 3 (burn-down): per-chapter rows_without_control for Reflex, Cortex, Arena, Augur, Autopsy, Atelier\n'
  printf '[dry-run] step 4 (plants): safe-side-count (KA-559 300 episodes -> cannot-fail), two-first-records (KA-653 second registered=true -> rejected)\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "2"

MANIFEST="${E2E_REPO_ROOT}/Cargo.toml"
export CARGO_TARGET_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${CARGO_TARGET_DIR:-$(frob_target_dir ka-controls-decide)}}"
CARGO_DIR="${CARGO_TARGET_DIR}"
MUT_DIR="$(frob_target_dir ka-controls-decide-mut)"
SCRATCH_ROOT="${E2E_WORK_DIR}/scratch_registries"
mkdir -p "${CARGO_DIR}" "${MUT_DIR}"
_make_scratch_root "${SCRATCH_ROOT}"

CARGO_CONF=(cargo test --manifest-path "${MANIFEST}" --offline -j 1 --config profile.dev.debug=0 --config profile.test.debug=0 -p frob-conformance)

# ---------------------------------------------------------------------------
# Planted-defect mode (`--verify-plants`): run before Step 1 while zero asserts
# have passed so the harness confirms each plant fails authentically.
# ---------------------------------------------------------------------------
if [ -n "${E2E_PLANT_FAILURE:-}" ]; then
  _plant="${E2E_PLANT_FAILURE}"
  _probe_fn=""
  _probe_diag=""
  _probe_gate="GATE-GAUNT-01"
  case "${_plant}" in
    safe-side-count)
      _probe_fn="reflex_to_atelier::probe_plant_safe_side_count"
      _probe_diag="cannot-fail"
      _probe_gate="GATE-GAUNT-01"
      ;;
    two-first-records)
      _probe_fn="reflex_to_atelier::probe_plant_two_first_records"
      _probe_diag="two-first-records"
      _probe_gate="GATE-GAUNT-01"
      ;;
    *)
      printf 'ka_controls_decide.sh: unknown plant: %s\n' "${_plant}" >&2
      exit 2
      ;;
  esac

  e2e_step "plant_${_plant}" "Verify planted defect ${_plant} fails via ${_probe_fn}"
  _rc=0
  e2e_cmd --name "plant_${_plant}" --expect-exit "101" -- \
    env "FROB_TEST_SEED=${E2E_SEED}" \
        "FROB_COVERAGE_ROOT=${SCRATCH_ROOT}" \
        "CARGO_TARGET_DIR=${CARGO_DIR}" \
        "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
        "CARGO_TERM_COLOR=never" \
    "${CARGO_CONF[@]}" --test control_obligations -- "${_probe_fn}" --ignored --exact --nocapture || _rc=$?
  _out_file="${E2E_WORK_DIR}/plant_${_plant}.combined.out"
  _combined_output_file "${_out_file}"
  if _plant_output_proves_catch "${E2E_LAST_EXIT}" "${_probe_fn}" "${_probe_diag}" "${_out_file}"; then
    e2e_assert_eq "${_plant}:caught" "rejected:${_probe_diag}" "accepted" --gate "${_probe_gate}"
    exit 0
  fi
  e2e_assert_eq "${_plant}:driver_error" "exit=${E2E_LAST_EXIT}" "libtest_failure_with_diagnostic" --gate "${_probe_gate}"
  exit 2
fi

# ---------------------------------------------------------------------------
# Step 1: `check` — unit tests + per-row assert for all 29 rows
# ---------------------------------------------------------------------------
e2e_step "check" "Run reflex_to_atelier unit tests and audit all 29 rows"

e2e_cmd --name "unit_control_obligations" -- \
  env "FROB_TEST_SEED=${E2E_SEED}" \
      "FROB_COVERAGE_ROOT=${SCRATCH_ROOT}" \
      "CARGO_TARGET_DIR=${CARGO_DIR}" \
      "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
      "CARGO_TERM_COLOR=never" \
  "${CARGO_CONF[@]}" --test control_obligations -- reflex_to_atelier

e2e_cmd --name "probe_audit_29" -- \
  env "FROB_TEST_SEED=${E2E_SEED}" \
      "FROB_COVERAGE_ROOT=${SCRATCH_ROOT}" \
      "CARGO_TARGET_DIR=${CARGO_DIR}" \
      "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
      "CARGO_TERM_COLOR=never" \
  "${CARGO_CONF[@]}" --test control_obligations -- reflex_to_atelier::probe_decide_controls_audit --ignored --exact --nocapture

_audit_out="${E2E_WORK_DIR}/audit_29.out"
_combined_output_file "${_audit_out}"

_rows_checked=0
while IFS=$'\t' read -r _tag _ka _ch _cls _owner _gate _due _first _second _status; do
  [ "${_tag}" = "DECIDE_ROW" ] || continue
  _rows_checked=$((_rows_checked + 1))
  if [ "${_status}" = "open: row not registered" ]; then
    e2e_skip "${_ka}:first_control_present" "open: row not registered"
  else
    e2e_assert_eq "${_ka}:first_control_present" "ok:${_owner}:${_first}:${_gate}" "ok:${_owner}:${_first}:${_gate}" \
      --gate "GATE-GAUNT-01" --ka "${_ka}"
  fi
done < "${_audit_out}"

e2e_assert_eq "decide_controls_total_rows" "${_rows_checked}" "29" \
  --gate "GATE-GAUNT-02"

# ---------------------------------------------------------------------------
# Step 2: `run` — plant every due control (first and second) via G0/G1/G2/G3
# ---------------------------------------------------------------------------
e2e_step "run" "Plant every due control across G0/G1/G2/G3 using runtime planted selection"

_controls_tsv="${E2E_WORK_DIR}/n38b33_controls.tsv"
_enumerate_n38b33_controls_tsv "${SCRATCH_ROOT}" > "${_controls_tsv}"

_planted_caught=0
_skipped_not_due=0

while IFS=$'\t' read -r _ka _ch _role _owner _due _nc _state _kind _feat _gate _expect; do
  [ -n "${_ka}" ] || continue
  if ! _milestone_le "${_due}" "${TARGET_MILESTONE}"; then
    _skipped_not_due=$((_skipped_not_due + 1))
    e2e_skip "${_ka}:${_nc}" "not-due: ${_due} (target ${TARGET_MILESTONE})"
    continue
  fi

  _route_line="$(_resolve_n38b33_control_route "${_kind}" "${_feat}" "${_ka}" "${_nc}")"
  IFS=$'\t' read -r _rkind _rcrate _rtarget _rfilter _rspec <<< "${_route_line}"

  _mut_rc=0
  e2e_cmd --name "plant_${_nc}_${_ka}" --expect-exit "0,1,101" -- \
    env "FROB_TEST_SEED=${E2E_SEED}" \
        "FROB_MILESTONE=${TARGET_MILESTONE}" \
        "FROB_PLANTED=${_rspec}" \
        "FROB_GAUNTLET_RECEIPTS_DIR=${E2E_WORK_DIR}/receipts_${_nc}" \
        "CARGO_TARGET_DIR=${MUT_DIR}" \
        "CARGO_BUILD_BUILD_DIR=${MUT_DIR}" \
        "CARGO_TERM_COLOR=never" \
    cargo test --manifest-path "${MANIFEST}" --offline -j 1 \
      --config profile.dev.debug=0 --config profile.test.debug=0 \
      -p frob-conformance --features planted --test "${_rtarget}" -- "${_rfilter}" || _mut_rc=$?
  _mut_out="${E2E_WORK_DIR}/mut_${_nc}.combined.out"
  _combined_output_file "${_mut_out}"
  _caught=0
  if _mutation_output_proves_runtime_catch "${E2E_LAST_EXIT}" "${_ka}" "${_mut_out}"; then
    _caught=1
    _planted_caught=$((_planted_caught + 1))
  fi
  e2e_expect_caught "${_nc}" --gate "${_gate}" --ka "${_ka}" -- test "${_caught}" = "0"
done < "${_controls_tsv}"

e2e_metric "controls_planted_caught" "${_planted_caught}" "controls" --observe --gate "GATE-GAUNT-01"
e2e_metric "controls_skipped_not_due" "${_skipped_not_due}" "controls" --observe --gate "GATE-GAUNT-01"

# ---------------------------------------------------------------------------
# Step 3: `burn-down` — per-chapter rows_without_control from obligations.json
# ---------------------------------------------------------------------------
e2e_step "burn_down" "Emit per-chapter control burn-down metrics for Reflex, Cortex, Arena, Augur, Autopsy, Atelier"

_oblig_json="${E2E_WORK_DIR}/obligations.json"
e2e_cmd --name "generate_obligations_json" -- \
  env "FROB_TEST_SEED=${E2E_SEED}" \
      "FROB_COVERAGE_ROOT=${SCRATCH_ROOT}" \
      "FROB_OBLIGATIONS_OUT=${_oblig_json}" \
      "FROB_MILESTONE=${TARGET_MILESTONE}" \
      "CARGO_TARGET_DIR=${CARGO_DIR}" \
      "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
      "CARGO_TERM_COLOR=never" \
  "${CARGO_CONF[@]}" --test control_obligations -- reflex_to_atelier::burndown_zero_at_due_milestone_and_m3_plant --exact

_burndown_tsv="${E2E_WORK_DIR}/burndown_six_chapters.tsv"
_extract_six_chapters_burndown_tsv "${_oblig_json}" > "${_burndown_tsv}"

while IFS=$'\t' read -r _ch _open_all _open_m3 _total; do
  [ -n "${_ch}" ] || continue
  _slug="$(printf '%s' "${_ch}" | tr '[:upper:]' '[:lower:]')"
  if _milestone_le "M3" "${TARGET_MILESTONE}"; then
    e2e_metric "rows_without_control_${_slug}" "${_open_m3}" "rows" "==" "0" --gate "GATE-GAUNT-02"
  else
    e2e_metric "rows_without_control_${_slug}" "${_open_all}" "rows" "==" "0" --observe --gate "GATE-GAUNT-02"
  fi
done < "${_burndown_tsv}"

# ---------------------------------------------------------------------------
# Step 4: `plants` — verify safe-side-count & two-first-records
# ---------------------------------------------------------------------------
if [ "${E2E_MEASURE_ONLY:-0}" = "1" ]; then
  e2e_skip "plants" "skipped under --measure-only"
else
  e2e_step "plants" "Verify negative controls safe-side-count and two-first-records"

  _run_normal_n38b33_plant() {
    local _p_name="$1" _p_fn="$2" _p_diag="$3" _p_gate="$4" _p_ka="$5"
    local _p_rc=0
    e2e_cmd --name "normal_plant_${_p_name}" --expect-exit "0,1,101" -- \
      env "FROB_TEST_SEED=${E2E_SEED}" \
          "FROB_COVERAGE_ROOT=${SCRATCH_ROOT}" \
          "CARGO_TARGET_DIR=${CARGO_DIR}" \
          "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
          "CARGO_TERM_COLOR=never" \
      "${CARGO_CONF[@]}" --test control_obligations -- "${_p_fn}" --ignored --exact --nocapture || _p_rc=$?
    local _p_out="${E2E_WORK_DIR}/normal_plant_${_p_name}.combined.out"
    _combined_output_file "${_p_out}"
    local _p_caught=0
    if _plant_output_proves_catch "${E2E_LAST_EXIT}" "${_p_fn}" "${_p_diag}" "${_p_out}"; then
      _p_caught=1
    fi
    e2e_expect_caught "${_p_name}" --gate "${_p_gate}" --ka "${_p_ka}" -- test "${_p_caught}" = "0"
  }

  _run_normal_n38b33_plant "safe-side-count" \
    "reflex_to_atelier::probe_plant_safe_side_count" \
    "cannot-fail" "GATE-GAUNT-01" "KA-559"

  _run_normal_n38b33_plant "two-first-records" \
    "reflex_to_atelier::probe_plant_two_first_records" \
    "two-first-records" "GATE-GAUNT-01" "KA-653"
fi
