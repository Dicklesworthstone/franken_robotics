#!/usr/bin/env bash
# e2e: bead=N38-KA milestone=M0 labels=gauntlet,registry gates=GATE-GAUNT-02 seed=0 timeout_s=600 needs=cpu plants=bad-plant-id,drop-printed-837,second-fixture-838
#
# End-to-end registry verification for the fourteen Gauntlet-adopted known-answer rows
# KA-836..KA-849 (N38-KA, §38.17, §38.18, GATE-FID-09, GATE-GAUNT-11, GATE-GAUNT-02):
#   1. Run host arithmetic, exact-rational, single-precision, metamorphic, and registry tests
#      (`FROB_TEST_SEED=0 cargo test -p frob-conformance --test adopted_rows_host`).
#   2. Verify byte-identical printout regeneration (`known_answers_printout`).
#   3. Run `adopted_rows_e2e_check` on the live registry and log per-row eligibility, owner,
#      due milestone, plant id, KA-837 printed value, and summary metrics.
#   4. Plant three defects on isolated scratch copies (`bad-plant-id`, `drop-printed-837`,
#      `second-fixture-838`) and verify each is caught under `GATE-GAUNT-02`.
#   5. Emit D0 evidence JSON under `target/e2e-logs/ka_adopted_registry/<utc>.ndjson`.
#
# Never invokes record_gate (STD-E2E self-recording rule).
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

_make_adopted_scratch_tree() {
  local repo="$1"
  local dst="$2"
  mkdir -p \
    "${dst}/crates/frob-conformance/registry" \
    "${dst}/docs/derivations" \
    "${dst}/docs/gauntlet" \
    "${dst}/registries"
  local f
  for f in \
    crates/frob-conformance/registry/known_answers.toml \
    crates/frob-conformance/registry/allocations.toml \
    crates/frob-conformance/registry/controls.toml \
    crates/frob-conformance/registry/pilots.toml \
    registries/gates.toml; do
    cp "${repo}/${f}" "${dst}/${f}"
  done
  cp -R "${repo}/docs/derivations/." "${dst}/docs/derivations/"
  if [ -d "${repo}/docs/pilots" ]; then
    mkdir -p "${dst}/docs/pilots"
    cp -R "${repo}/docs/pilots/." "${dst}/docs/pilots/"
  fi
  if [ -d "${repo}/receipts/pilots" ]; then
    mkdir -p "${dst}/receipts/pilots"
    cp -R "${repo}/receipts/pilots/." "${dst}/receipts/pilots/"
  fi
}

_apply_adopted_plant() {
  local tree="$1"
  local plant="$2"
  python3 -B - "${tree}/crates/frob-conformance/registry/known_answers.toml" "${plant}" <<'PY'
import pathlib, sys

p = pathlib.Path(sys.argv[1])
plant = sys.argv[2]
txt = p.read_text(encoding="utf-8")

if plant == "bad-plant-id":
    mut = txt.replace("N38b-40:cx-385", "N38b-40:cx-999", 1)
elif plant == "drop-printed-837":
    mut = txt.replace('printed = "9.17, 19.01 and 11.71 cm"', 'printed = ""', 1)
elif plant == "second-fixture-838":
    mut = txt.replace('fixture = "contact-strata"', 'fixture = "contact-strata-planted"', 1)
else:
    sys.exit(f"unknown plant: {plant}")

if mut == txt:
    sys.exit(f"plant {plant} did not mutate known_answers.toml")
p.write_text(mut, encoding="utf-8")
PY
}

_parse_adopted_summary() {
  python3 -B - "$1" <<'PY'
import pathlib, re, sys

txt = pathlib.Path(sys.argv[1]).read_text(encoding="utf-8", errors="replace")
m = re.search(
    r"ADOPTED_SUMMARY rows=(\d+) reproduced=(\d+) eligible=(\d+) obligation_control=(\d+) flagged_unreconciled=(\d+) controls_separated=(\d+)",
    txt,
)
if not m:
    print("FAIL 0 0 0 0 0 0")
else:
    print("OK", m.group(1), m.group(2), m.group(3), m.group(4), m.group(5), m.group(6))
PY
}

_extract_adopted_rows() {
  python3 -B - "$1" <<'PY'
import pathlib, re, sys

txt = pathlib.Path(sys.argv[1]).read_text(encoding="utf-8", errors="replace")
for line in txt.splitlines():
    m = re.search(
        r"ADOPTED_ROW id=(KA-\d+) owner=(\S+) due=(\S+) eligibility=(.+?) plant=(\S+) computed=(\S+) truth=(\S+) tol=(\S+) ctrl=(\S+) dist=(\S+) printed=(.*)$",
        line,
    )
    if m:
        print("\t".join(m.groups()))
PY
}

if [ "${BASH_SOURCE[0]}" != "$0" ]; then
  return 0
fi

if [ "${1:-}" = "--dry-run" ]; then
  export E2E_DRY_RUN=1
  shift
fi

e2e_init "ka_adopted_registry" "N38-KA" "$@"
e2e_gate "GATE-GAUNT-02"

CARGO_CONF=(cargo test --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" --offline -j 1 --config profile.dev.debug=0 --config profile.test.debug=0 -p frob-conformance)

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] FROB_TEST_SEED=0 %s --test adopted_rows_host\n' "${CARGO_CONF[*]}"
  printf '[dry-run] FROB_TEST_SEED=0 %s --test known_answers_printout\n' "${CARGO_CONF[*]}"
  printf '[dry-run] FROB_TEST_SEED=0 %s --test adopted_rows_host -- --ignored --exact --nocapture adopted_rows_e2e_check\n' "${CARGO_CONF[*]}"
  printf '[dry-run] plants: bad-plant-id, drop-printed-837, second-fixture-838 (--gate GATE-GAUNT-02)\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"

# ---------------------------------------------------------------------------
# Step 1: Run adopted_rows_host unit and host-arithmetic suite
# ---------------------------------------------------------------------------
e2e_step "adopted_rows_host" "Run KA-836..KA-849 host arithmetic, rational, f32, metamorphic, and registry tests"
_in_workspace e2e_cmd --name adopted_rows_host -- \
  env FROB_TEST_SEED="${E2E_SEED}" \
  "${CARGO_CONF[@]}" --test adopted_rows_host -- --nocapture
e2e_assert_eq "adopted_rows_host_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-02"

# ---------------------------------------------------------------------------
# Step 2: Verify printout regeneration byte-for-byte
# ---------------------------------------------------------------------------
e2e_step "known_answers_printout" "Verify docs/gauntlet/known_answers*.md regenerate byte-for-byte"
_in_workspace e2e_cmd --name known_answers_printout -- \
  env FROB_TEST_SEED="${E2E_SEED}" \
  "${CARGO_CONF[@]}" --test known_answers_printout -- --nocapture
e2e_assert_eq "known_answers_printout_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-02"

# ---------------------------------------------------------------------------
# Step 3: Live adopted row report and per-row assertions
# ---------------------------------------------------------------------------
e2e_step "adopted_live_rows" "Verify per-row eligibility, owners, plants, KA-837 printed figure, and summary counts"
_in_workspace e2e_cmd --name adopted_rows_e2e_check -- \
  env FROB_TEST_SEED="${E2E_SEED}" \
  "${CARGO_CONF[@]}" --test adopted_rows_host -- --ignored --exact --nocapture adopted_rows_e2e_check
e2e_assert_eq "adopted_rows_e2e_check_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-02"

_summary_line="$(_parse_adopted_summary "${E2E_LAST_STDOUT}")"
_st=""
_rows=0
_repro=0
_elig=0
_obl=0
_flg=0
_ctrl_sep=0
read -r _st _rows _repro _elig _obl _flg _ctrl_sep <<EOF
${_summary_line}
EOF
e2e_assert_eq "adopted_summary_parsed" "${_st}" "OK" --gate "GATE-GAUNT-02"
e2e_metric "adopted_rows_loaded" "${_rows}" "rows" "==" "14" --gate "GATE-GAUNT-02"
e2e_metric "adopted_rows_reproduced" "${_repro}" "rows" "==" "14" --gate "GATE-GAUNT-02"
e2e_metric "adopted_rows_eligible" "${_elig}" "rows" "==" "11" --gate "GATE-GAUNT-02"
e2e_metric "adopted_rows_obligation_control" "${_obl}" "rows" "==" "2" --gate "GATE-GAUNT-02"
e2e_metric "adopted_rows_flagged_unreconciled" "${_flg}" "rows" "==" "1" --gate "GATE-GAUNT-02"
e2e_metric "adopted_controls_separated" "${_ctrl_sep}" "controls" "==" "14" --gate "GATE-GAUNT-02"

_rows_tsv="${E2E_WORK_DIR}/adopted_rows.tsv"
_extract_adopted_rows "${E2E_LAST_STDOUT}" > "${_rows_tsv}"
_row_asserts=0
while IFS=$'\t' read -r _kid _owner _due _elig_lbl _plant _comp _truth _tol _ctrl _dist _printed; do
  [ -n "${_kid}" ] || continue
  _row_asserts=$((_row_asserts + 1))
  _expected_owner="GATE-GAUNT-11"
  case "${_kid}" in
    KA-836|KA-837|KA-838|KA-839|KA-840) _expected_owner="GATE-FID-09" ;;
  esac
  e2e_assert_eq "row_${_kid}_owner" "${_owner}" "${_expected_owner}" --gate "GATE-GAUNT-02" --ka "${_kid}"
  _fields_ok=0
  if [ -n "${_comp}" ] && [ -n "${_truth}" ] && [ -n "${_tol}" ] && [ -n "${_ctrl}" ] && [ -n "${_dist}" ] && [ -n "${_due}" ]; then
    _fields_ok=1
  fi
  e2e_assert_eq "row_${_kid}_fields_populated" "${_fields_ok}" "1" --gate "GATE-GAUNT-02" --ka "${_kid}"
  if [ "${_kid}" = "KA-837" ]; then
    e2e_assert_eq "row_${_kid}_eligibility_${_due}" "${_elig_lbl}" "flagged: unreconciled" --gate "GATE-GAUNT-02" --ka "${_kid}"
    e2e_assert_eq "row_${_kid}_printed" "${_printed}" "9.17, 19.01 and 11.71 cm" --gate "GATE-GAUNT-02" --ka "${_kid}"
  elif [ "${_kid}" = "KA-839" ] || [ "${_kid}" = "KA-841" ]; then
    e2e_assert_eq "row_${_kid}_eligibility_${_due}" "${_elig_lbl}" "obligation: control" --gate "GATE-GAUNT-02" --ka "${_kid}"
  else
    e2e_assert_eq "row_${_kid}_eligibility_${_due}" "${_elig_lbl}" "eligible" --gate "GATE-GAUNT-02" --ka "${_kid}"
  fi
done < "${_rows_tsv}"
e2e_assert_eq "adopted_row_assert_count" "${_row_asserts}" "14" --gate "GATE-GAUNT-02"

# ---------------------------------------------------------------------------
# Step 4: Planted scratch negative controls under GATE-GAUNT-02
# ---------------------------------------------------------------------------
_run_adopted_plant() {
  local plant="$1"
  local tree="${E2E_WORK_DIR}/scratch_${plant}"
  _make_adopted_scratch_tree "${E2E_REPO_ROOT}" "${tree}"
  _apply_adopted_plant "${tree}" "${plant}"

  e2e_step "plant_${plant}" "Verify planted defect rejected: ${plant}"
  _in_workspace e2e_expect_caught "${plant}" --gate "GATE-GAUNT-02" -- \
    env FROB_TEST_SEED="${E2E_SEED}" FROB_ADOPTED_KA_ROOT="${tree}" \
    "${CARGO_CONF[@]}" --test adopted_rows_host -- --ignored --exact --nocapture adopted_rows_e2e_check
}

_run_adopted_plant "bad-plant-id"
if e2e_plant "bad-plant-id"; then
  e2e_assert_eq "bad-plant-id:plant_active" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-02"
else
  _nz=0
  if [ "${E2E_LAST_EXIT}" -ne 0 ]; then _nz=1; fi
  e2e_assert_eq "plant_bad_plant_id_nonzero" "${_nz}" "1" --gate "GATE-GAUNT-02"
fi

_run_adopted_plant "drop-printed-837"
if e2e_plant "drop-printed-837"; then
  e2e_assert_eq "drop-printed-837:plant_active" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-02"
else
  _nz=0
  if [ "${E2E_LAST_EXIT}" -ne 0 ]; then _nz=1; fi
  e2e_assert_eq "plant_drop_printed_837_nonzero" "${_nz}" "1" --gate "GATE-GAUNT-02"
fi

_run_adopted_plant "second-fixture-838"
if e2e_plant "second-fixture-838"; then
  e2e_assert_eq "second-fixture-838:plant_active" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-02"
else
  _nz=0
  if [ "${E2E_LAST_EXIT}" -ne 0 ]; then _nz=1; fi
  e2e_assert_eq "plant_second_fixture_838_nonzero" "${_nz}" "1" --gate "GATE-GAUNT-02"
fi

# ---------------------------------------------------------------------------
# Step 5: Emit D0 evidence artifact
# ---------------------------------------------------------------------------
e2e_step "evidence_block" "Emit D0 evidence block for N38-KA adopted known-answer registry"
_ev_file="${E2E_ARTIFACTS_DIR}/evidence.json"
printf '{"claim":"known-answer","class":"Tested","determinism":"D0","seed":%s,"gate":"GATE-GAUNT-02","rows":14,"eligible":11,"obligation_control":2,"flagged_unreconciled":1}\n' \
  "${E2E_SEED}" > "${_ev_file}"
e2e_cmd --name emit_evidence_json -- cat "${_ev_file}"
e2e_assert_json "evidence_claim" "/claim" "known-answer" --gate "GATE-GAUNT-02"
e2e_assert_json "evidence_determinism" "/determinism" "D0" --gate "GATE-GAUNT-02"
e2e_assert_json "evidence_rows" "/rows" "14" --gate "GATE-GAUNT-02"
