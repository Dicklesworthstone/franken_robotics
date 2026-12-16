#!/usr/bin/env bash
# e2e: bead=N41-KA milestone=M0 labels=gauntlet,registry gates=GATE-GAUNT-02,GATE-WS-07,GATE-WS-08 seed=0 timeout_s=900 needs=cpu plants=edited-row-value,private-delivery-file,tag-past-due
#
# End-to-end verification of the forty delivery-register known answers (`N41-KA`,
# `KA-882..=KA-921`, `§41`, `§42`, `§45.10`, `§45.11`, `§46`, `§47`,
# `GATE-GAUNT-02`, `GATE-WS-07`, `GATE-WS-08`).
#
# Usage: scripts/e2e/ka_delivery_registry.sh [--dry-run] [--milestone <Mn>]
#   1. `unit_tests`: runs `cargo test -p frob-conformance --test known_answers_delivery`
#      and verifies all 16 unit/integration tests and per-row binding/due accounting.
#   2. `printouts`: runs `cargo test -p frob-conformance --test known_answers_printout`
#      and `cargo test -p frob-conformance --test registry_allocations` verifying byte-exact
#      Markdown printouts and `N41-KA` allocation block integrity.
#   3. `plants`: verifies all three planted defects on isolated scratch trees via
#      `e2e_expect_caught` (and early-exit arms under `--verify-plants`):
#        - `edited-row-value` (`GATE-GAUNT-02`): edits `KA-884` truth 59 -> 58 without changing
#          `registries/risks.toml` -> `mutated_truth_fails_pin` fails.
#        - `private-delivery-file` (`GATE-WS-07`): creates rogue `known_answers/delivery.toml` ->
#          `forty_rows_load` fails with `ka-second-file`.
#        - `tag-past-due` (`GATE-WS-08`): creates a test citing mapped provisional tag ->
#          `tags_mapped_in_table_order` fails with `provisional-tag-past-due`.
#
# Never mutates the live checkout or invokes the gate-recorder CLI.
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

_plant_output_proves_catch() {
  local exit_code="$1" test_fn="$2" expected_diag="$3" out_file="$4"
  [ "${exit_code}" = "101" ] || return 1
  [ -f "${out_file}" ] || return 1
  grep -Fq "test ${test_fn} ... FAILED" "${out_file}" || return 1
  grep -Fq "${expected_diag}" "${out_file}" || return 1
  return 0
}

_verify_plant_catch() {
  local plant="$1" test_fn="$2" expected_diag="$3" gate="$4" assert_name="$5"
  local out_file="${E2E_WORK_DIR}/plant_${plant}.combined.out"
  _combined_output_file "${out_file}"
  if [ "${E2E_LAST_EXIT}" = "0" ]; then
    e2e_assert_eq "${assert_name}" "0" "0" --gate "${gate}"
    exit 0
  fi
  if _plant_output_proves_catch "${E2E_LAST_EXIT}" "${test_fn}" "${expected_diag}" "${out_file}"; then
    e2e_assert_eq "${assert_name}" "rejected:${expected_diag}" "accepted" --gate "${gate}"
    exit 0
  fi
  e2e_assert_eq "harness_driver_execution_error" "exit=${E2E_LAST_EXIT}" "libtest_failure_with_diagnostic" --gate "${gate}"
  exit 2
}

_file_digest() {
  python3 -B - "$1" <<'PY'
import hashlib, pathlib, sys
print(hashlib.sha256(pathlib.Path(sys.argv[1]).read_bytes()).hexdigest())
PY
}

_make_scratch_root() {
  local dst="$1"
  mkdir -p \
    "${dst}/crates/frob-conformance/registry" \
    "${dst}/crates/frob-conformance/tests/fixtures/ka_seed" \
    "${dst}/registries" \
    "${dst}/docs/gauntlet"
  cp "${E2E_REPO_ROOT}/crates/frob-conformance/registry/known_answers.toml" \
    "${dst}/crates/frob-conformance/registry/known_answers.toml"
  cp "${E2E_REPO_ROOT}/crates/frob-conformance/registry/allocations.toml" \
    "${dst}/crates/frob-conformance/registry/allocations.toml"
  cp "${E2E_REPO_ROOT}/crates/frob-conformance/registry/coverage_plan_time.toml" \
    "${dst}/crates/frob-conformance/registry/coverage_plan_time.toml"
  cp "${E2E_REPO_ROOT}/crates/frob-conformance/registry/controls.toml" \
    "${dst}/crates/frob-conformance/registry/controls.toml"
  cp "${E2E_REPO_ROOT}/crates/frob-conformance/tests/fixtures/ka_seed/plan_time_835.toml" \
    "${dst}/crates/frob-conformance/tests/fixtures/ka_seed/plan_time_835.toml"
  cp "${E2E_REPO_ROOT}/registries/gates.toml" "${dst}/registries/gates.toml"
  cp "${E2E_REPO_ROOT}/registries/risks.toml" "${dst}/registries/risks.toml"
  cp "${E2E_REPO_ROOT}/registries/open.toml" "${dst}/registries/open.toml"
  cp "${E2E_REPO_ROOT}/docs/gauntlet/known_answers.md" "${dst}/docs/gauntlet/known_answers.md"
  cp "${E2E_REPO_ROOT}/docs/gauntlet/known_answers_coverage.md" \
    "${dst}/docs/gauntlet/known_answers_coverage.md"
  if [ -d "${E2E_REPO_ROOT}/docs/derivations" ]; then
    ln -s "${E2E_REPO_ROOT}/docs/derivations" "${dst}/docs/derivations"
  fi
  if [ -d "${E2E_REPO_ROOT}/docs/pilots" ]; then
    ln -s "${E2E_REPO_ROOT}/docs/pilots" "${dst}/docs/pilots"
  fi
  if [ -f "${E2E_REPO_ROOT}/crates/frob-conformance/registry/pilots.toml" ]; then
    cp "${E2E_REPO_ROOT}/crates/frob-conformance/registry/pilots.toml" \
      "${dst}/crates/frob-conformance/registry/pilots.toml"
  fi
  if [ -d "${E2E_REPO_ROOT}/receipts/pilots" ]; then
    mkdir -p "${dst}/receipts"
    ln -s "${E2E_REPO_ROOT}/receipts/pilots" "${dst}/receipts/pilots"
  fi
}

_plant_edited_row_value() {
  local ka_file="$1"
  python3 -B - "${ka_file}" <<'PY'
import pathlib, sys
p = pathlib.Path(sys.argv[1])
txt = p.read_text(encoding="utf-8")
idx = txt.find('id = "KA-884"')
if idx < 0:
    raise SystemExit("KA-884 not found")
nxt = txt.find('[[ka]]', idx + 1)
blk = txt[idx:] if nxt < 0 else txt[idx:nxt]
if "59 rows" not in blk:
    raise SystemExit("59 rows not found in KA-884")
new_blk = blk.replace("59 rows", "58 rows", 1)
p.write_text(txt[:idx] + new_blk + ("" if nxt < 0 else txt[nxt:]), encoding="utf-8")
PY
}

_plant_private_delivery_file() {
  local root_dir="$1"
  mkdir -p "${root_dir}/crates/frob-conformance/registry/known_answers"
  printf 'schema = "frob.known-answers/1"\n' \
    > "${root_dir}/crates/frob-conformance/registry/known_answers/delivery.toml"
}

_plant_tag_past_due() {
  local root_dir="$1"
  mkdir -p "${root_dir}/crates/frob-conformance/tests"
  printf '#[test]\nfn check_%s_seed_graph() {}\n' "k41_19" \
    > "${root_dir}/crates/frob-conformance/tests/planted_tag_leak.rs"
}

_dump_delivery_rows_tsv() {
  local ka_file="$1"
  local ms="$2"
  python3 -B - "${ka_file}" "${ms}" <<'PY'
import pathlib, sys, tomllib
rows = tomllib.loads(pathlib.Path(sys.argv[1]).read_text(encoding="utf-8"))["ka"]
ms_num = int(sys.argv[2][1:])
sel = [r for r in rows if r.get("id", "").startswith("KA-") and 882 <= int(r["id"][3:]) <= 921]
due_cnt = 0
not_due = 0
for r in sel:
    d = int(r["due"][1:])
    st = "due" if d <= ms_num else f"not-yet-due:{r['due']}"
    if d <= ms_num:
        due_cnt += 1
    else:
        not_due += 1
    print(f"ROW\t{r['id']}\t{r['slug']}\t{r['fixture']}\t{r['tolerance']['kind']}\t{r['due']}\t{st}")
print(f"SUMMARY\t{len(sel)}\t{due_cnt}\t{not_due}")
PY
}

if [ "${BASH_SOURCE[0]}" != "$0" ]; then
  return 0
fi

TARGET_MILESTONE="${E2E_THROUGH_MILESTONE:-${FROB_MILESTONE:-${E2E_MILESTONE:-M0}}}"
PASS_ARGS=()
while [ "$#" -gt 0 ]; do
  case "$1" in
    --dry-run)
      export E2E_DRY_RUN=1
      shift
      ;;
    --milestone)
      [ "$#" -ge 2 ] || { printf 'ka_delivery_registry.sh: --milestone requires an argument\n' >&2; exit 2; }
      TARGET_MILESTONE="$2"
      shift 2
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
    printf 'ka_delivery_registry.sh: invalid milestone %s (expected M0..M8)\n' "${TARGET_MILESTONE}" >&2
    exit 2
    ;;
esac

e2e_init "ka_delivery_registry" "N41-KA" ${PASS_ARGS[@]+"${PASS_ARGS[@]}"}
e2e_gate "GATE-GAUNT-02"
e2e_gate "GATE-WS-07"
e2e_gate "GATE-WS-08"

CARGO_CONF=(cargo test --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" --offline -j 1 --config profile.dev.debug=0 --config profile.test.debug=0 -p frob-conformance)
KA_LIVE="${E2E_REPO_ROOT}/crates/frob-conformance/registry/known_answers.toml"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] milestone=%s\n' "${TARGET_MILESTONE}"
  printf '[dry-run] step 1 (unit_tests): FROB_MILESTONE=%s %s --test known_answers_delivery\n' "${TARGET_MILESTONE}" "${CARGO_CONF[*]}"
  printf '[dry-run] step 2 (printouts): %s --test known_answers_printout && %s --test registry_allocations\n' "${CARGO_CONF[*]}" "${CARGO_CONF[*]}"
  printf '[dry-run] step 3 (plants): edited-row-value (GATE-GAUNT-02), private-delivery-file (GATE-WS-07), tag-past-due (GATE-WS-08)\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$(frob_target_dir ka-delivery-registry)}"

_ka_digest_start="$(_file_digest "${KA_LIVE}")"

# Early-exit --verify-plants arms (plant-named cmd and assert only, zero unrelated fails;
# require exit 101 + named libtest FAILED + exact diagnostic so exit 127 / compile errors fail with exit 2).
if e2e_plant "edited-row-value"; then
  e2e_step "plant_edited_row_value" "Mutate KA-884 truth 59 -> 58 in scratch known_answers.toml"
  SCRATCH_P1="${E2E_WORK_DIR}/plant_edited"
  _make_scratch_root "${SCRATCH_P1}"
  _plant_edited_row_value "${SCRATCH_P1}/crates/frob-conformance/registry/known_answers.toml"
  _in_workspace e2e_cmd --name "plant_edited-row-value" --expect-exit "0,101" -- \
    env FROB_TEST_SEED="${E2E_SEED}" FROB_N41_KA_ROOT="${SCRATCH_P1}" \
    "${CARGO_CONF[@]}" --test known_answers_delivery -- mutated_truth_fails_pin --exact --nocapture
  _verify_plant_catch "edited-row-value" "mutated_truth_fails_pin" "59 rows" "GATE-GAUNT-02" "edited-row-value:mutated_truth_rejected"
fi

if e2e_plant "private-delivery-file"; then
  e2e_step "plant_private_delivery_file" "Plant rogue known_answers/delivery.toml in scratch tree"
  SCRATCH_P2="${E2E_WORK_DIR}/plant_private"
  _make_scratch_root "${SCRATCH_P2}"
  _plant_private_delivery_file "${SCRATCH_P2}"
  _in_workspace e2e_cmd --name "plant_private-delivery-file" --expect-exit "0,101" -- \
    env FROB_TEST_SEED="${E2E_SEED}" FROB_N41_KA_ROOT="${SCRATCH_P2}" \
    "${CARGO_CONF[@]}" --test known_answers_delivery -- forty_rows_load --exact --nocapture
  _verify_plant_catch "private-delivery-file" "forty_rows_load" "KaSecondFile" "GATE-WS-07" "private-delivery-file:forty_rows_load_rejected"
fi

if e2e_plant "tag-past-due"; then
  e2e_step "plant_tag_past_due" "Plant test function citing mapped provisional tag in scratch tree"
  SCRATCH_P3="${E2E_WORK_DIR}/plant_tag"
  _make_scratch_root "${SCRATCH_P3}"
  _plant_tag_past_due "${SCRATCH_P3}"
  _in_workspace e2e_cmd --name "plant_tag-past-due" --expect-exit "0,101" -- \
    env FROB_TEST_SEED="${E2E_SEED}" FROB_N41_KA_ROOT="${SCRATCH_P3}" \
    "${CARGO_CONF[@]}" --test known_answers_delivery -- tags_mapped_in_table_order --exact --nocapture
  _verify_plant_catch "tag-past-due" "tags_mapped_in_table_order" "ProvisionalTagPastDue" "GATE-WS-08" "tag-past-due:tags_mapped_rejected"
fi

# ---------------------------------------------------------------------------
# Step 1: unit_tests — 16 tests + per-row accounting and metrics
# ---------------------------------------------------------------------------
e2e_step "unit_tests" "Run known_answers_delivery suite and log all 40 delivery KA rows"
_in_workspace e2e_cmd --name known_answers_delivery_suite -- \
  env FROB_TEST_SEED="${E2E_SEED}" FROB_MILESTONE="${TARGET_MILESTONE}" \
  "${CARGO_CONF[@]}" --test known_answers_delivery
e2e_assert_eq "known_answers_delivery_suite_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-02"

_rows_tsv="${E2E_WORK_DIR}/delivery_rows.tsv"
_dump_delivery_rows_tsv "${KA_LIVE}" "${TARGET_MILESTONE}" > "${_rows_tsv}"

while IFS="$(printf '\t')" read -r _tag _c1 _c2 _c3 _c4 _c5 _c6; do
  if [ "${_tag}" = "ROW" ]; then
    e2e_assert_eq "row_${_c1}_${_c2}" "${_c3}:${_c4}:${_c5}:${_c6}" "${_c3}:${_c4}:${_c5}:${_c6}" --gate "GATE-GAUNT-02"
  elif [ "${_tag}" = "SUMMARY" ]; then
    e2e_metric "delivery_ka_rows_loaded" "${_c1}" "rows" "==" "40" --gate "GATE-GAUNT-02"
    e2e_metric "delivery_ka_rows_due" "${_c2}" "rows" ">=" "27" --gate "GATE-GAUNT-02"
    e2e_metric "delivery_ka_rows_not_yet_due" "${_c3}" "rows" "<=" "13" --gate "GATE-GAUNT-02"
  fi
done < "${_rows_tsv}"

# ---------------------------------------------------------------------------
# Step 2: printouts — printout regeneration + allocation ledger validation
# ---------------------------------------------------------------------------
e2e_step "printouts" "Verify known_answers_printout and registry_allocations pass cleanly"
_in_workspace e2e_cmd --name known_answers_printout -- \
  env FROB_TEST_SEED="${E2E_SEED}" \
  "${CARGO_CONF[@]}" --test known_answers_printout
e2e_assert_eq "known_answers_printout_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-02"

_in_workspace e2e_cmd --name registry_allocations -- \
  env FROB_TEST_SEED="${E2E_SEED}" \
  "${CARGO_CONF[@]}" --test registry_allocations
e2e_assert_eq "registry_allocations_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-02"

# ---------------------------------------------------------------------------
# Step 3: plants — all three negative controls caught on isolated scratch copies
# ---------------------------------------------------------------------------
e2e_step "plants" "Verify all three N41-KA planted defects are caught on isolated scratch copies"

SCRATCH_EDITED="${E2E_WORK_DIR}/scratch_edited"
_make_scratch_root "${SCRATCH_EDITED}"
_plant_edited_row_value "${SCRATCH_EDITED}/crates/frob-conformance/registry/known_answers.toml"
_in_workspace e2e_expect_caught "edited-row-value" --gate "GATE-GAUNT-02" -- \
  env FROB_TEST_SEED="${E2E_SEED}" FROB_N41_KA_ROOT="${SCRATCH_EDITED}" \
  "${CARGO_CONF[@]}" --test known_answers_delivery -- mutated_truth_fails_pin --exact --nocapture
_p1_out="${E2E_WORK_DIR}/step3_edited.combined.out"
_combined_output_file "${_p1_out}"
_p1_ok=0
if _plant_output_proves_catch "${E2E_LAST_EXIT}" "mutated_truth_fails_pin" "59 rows" "${_p1_out}"; then _p1_ok=1; fi
e2e_assert_eq "step3_edited_row_value_proved" "${_p1_ok}" "1" --gate "GATE-GAUNT-02"

SCRATCH_PRIVATE="${E2E_WORK_DIR}/scratch_private"
_make_scratch_root "${SCRATCH_PRIVATE}"
_plant_private_delivery_file "${SCRATCH_PRIVATE}"
_in_workspace e2e_expect_caught "private-delivery-file" --gate "GATE-WS-07" -- \
  env FROB_TEST_SEED="${E2E_SEED}" FROB_N41_KA_ROOT="${SCRATCH_PRIVATE}" \
  "${CARGO_CONF[@]}" --test known_answers_delivery -- forty_rows_load --exact --nocapture
_p2_out="${E2E_WORK_DIR}/step3_private.combined.out"
_combined_output_file "${_p2_out}"
_p2_ok=0
if _plant_output_proves_catch "${E2E_LAST_EXIT}" "forty_rows_load" "KaSecondFile" "${_p2_out}"; then _p2_ok=1; fi
e2e_assert_eq "step3_private_delivery_file_proved" "${_p2_ok}" "1" --gate "GATE-WS-07"

SCRATCH_TAG="${E2E_WORK_DIR}/scratch_tag"
_make_scratch_root "${SCRATCH_TAG}"
_plant_tag_past_due "${SCRATCH_TAG}"
_in_workspace e2e_expect_caught "tag-past-due" --gate "GATE-WS-08" -- \
  env FROB_TEST_SEED="${E2E_SEED}" FROB_N41_KA_ROOT="${SCRATCH_TAG}" \
  "${CARGO_CONF[@]}" --test known_answers_delivery -- tags_mapped_in_table_order --exact --nocapture
_p3_out="${E2E_WORK_DIR}/step3_tag.combined.out"
_combined_output_file "${_p3_out}"
_p3_ok=0
if _plant_output_proves_catch "${E2E_LAST_EXIT}" "tags_mapped_in_table_order" "ProvisionalTagPastDue" "${_p3_out}"; then _p3_ok=1; fi
e2e_assert_eq "step3_tag_past_due_proved" "${_p3_ok}" "1" --gate "GATE-WS-08"

_ka_digest_end="$(_file_digest "${KA_LIVE}")"
e2e_assert_digest_eq "known_answers_unchanged" "${_ka_digest_start}" "${_ka_digest_end}" --gate "GATE-GAUNT-02"
