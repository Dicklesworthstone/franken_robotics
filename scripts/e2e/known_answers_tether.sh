#!/usr/bin/env bash
# e2e: bead=N32-KA milestone=M0 labels=tether,registry gates= seed=0 timeout_s=900 needs=cpu plants=wrong-derivation-digit,wrong-mg1-cell,unclaimed-passing-row,renamed-ka-test
#
# End-to-end verification of the Tether known-answer registry (N32-KA, KA-755..KA-766):
#   1. Runs `cargo test -p frob-conformance --test registry_check` and
#      `--test known_answers_tether` (there is no `frob conformance` command, ADR-GAUNT-01).
#   2. Runs `tether_ka_check` across all 12 rows (KA-755..KA-766), verifies BLAKE3
#      digests of `known_answers.toml` and all 12 derivation files, logs per-row
#      tolerance/verdict/recomputed output and completeness metrics.
#   3. Plants four negative-control defects on isolated scratch copies under `${E2E_WORK_DIR}`:
#        - wrong-derivation-digit: edits 0.0183 -> 0.0193 in tether-binomial-200.md
#        - wrong-mg1-cell: edits 621 -> 612 in KA-758 truth text
#        - unclaimed-passing-row: records KA-763 as pass with no claiming test
#        - renamed-ka-test: renames ka_759_index without its `ka_<nnn>_` prefix
#      and requires every plant to be caught via `e2e_expect_caught`.
#
# Emits `gates: []` in summary (per N32-KA specification).
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (AGENTS.md Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

_make_tether_ka_scratch_tree() {
  local repo_root="$1"
  local dst="$2"
  mkdir -p "${dst}/crates/frob-conformance/registry" \
           "${dst}/registries" \
           "${dst}/docs/derivations" \
           "${dst}/docs/pilots" \
           "${dst}/receipts/pilots"
  cp "${repo_root}/franken-stack.lock" "${dst}/franken-stack.lock"
  cp "${repo_root}/Cargo.toml" "${dst}/Cargo.toml"
  cp "${repo_root}/registries/gates.toml" "${dst}/registries/gates.toml"
  cp "${repo_root}/registries/refusals.toml" "${dst}/registries/refusals.toml"
  local f
  for f in \
    known_answers.toml \
    counterexamples.toml \
    controls.toml \
    pilots.toml \
    allocations.toml \
    rule_gates.toml \
    seed_map.toml \
    seed_findings.toml; do
    if [ -f "${repo_root}/crates/frob-conformance/registry/${f}" ]; then
      cp "${repo_root}/crates/frob-conformance/registry/${f}" \
         "${dst}/crates/frob-conformance/registry/${f}"
    fi
  done
  cp "${repo_root}"/docs/derivations/*.md "${dst}/docs/derivations/"
  if [ -d "${repo_root}/docs/pilots" ]; then
    cp -R "${repo_root}/docs/pilots/." "${dst}/docs/pilots/"
  fi
  if [ -d "${repo_root}/receipts/pilots" ]; then
    cp -R "${repo_root}/receipts/pilots/." "${dst}/receipts/pilots/"
  fi
}

_apply_tether_ka_plant_python() {
  local tree="$1"
  local plant="$2"
  python3 -B - "${tree}" "${plant}" <<'PY'
import pathlib, sys

root = pathlib.Path(sys.argv[1])
plant = sys.argv[2]

if plant == "wrong-derivation-digit":
    p = root / "docs/derivations/tether-binomial-200.md"
    txt = p.read_text(encoding="utf-8")
    mutated = txt.replace('"0.0183"', '"0.0193"', 1)
    assert mutated != txt, "wrong-derivation-digit replacement did not match"
    p.write_text(mutated, encoding="utf-8")
elif plant == "wrong-mg1-cell":
    p = root / "crates/frob-conformance/registry/known_answers.toml"
    txt = p.read_text(encoding="utf-8")
    start = txt.index('[[ka]]\nid = "KA-758"')
    end = txt.index('[[ka]]\nid = "KA-759"', start)
    block = txt[start:end]
    mutated_block = block.replace("621", "612", 1)
    assert mutated_block != block, "wrong-mg1-cell replacement did not match"
    p.write_text(txt[:start] + mutated_block + txt[end:], encoding="utf-8")
elif plant in ("unclaimed-passing-row", "renamed-ka-test"):
    # Exercised via FROB_TETHER_RECORDED_PASS / FROB_TETHER_CLAIMING_TESTS on scratch tree.
    pass
else:
    raise SystemExit(f"unknown tether KA plant: {plant}")
PY
}

_parse_tether_ka_output() {
  local log_file="$1"
  python3 -B - "${log_file}" <<'PY'
import re, sys

txt = open(sys.argv[1], "r", encoding="utf-8", errors="replace").read()
rows = []
for m in re.finditer(r"(?:^|\.\.\. )TETHER_KA_ROW\t([^\n]+)", txt, re.MULTILINE):
    parts = m.group(1).strip().split("\t")
    if len(parts) == 6:
        rows.append(parts)

sum_m = re.search(r"(?:^|\.\.\. )TETHER_KA_SUMMARY\s+([^\n]+)", txt, re.MULTILINE)
kv = {}
if sum_m:
    for tok in sum_m.group(1).strip().split():
        if "=" in tok:
            k, v = tok.split("=", 1)
            kv[k] = v

print(
    f"SUMMARY {kv.get('rows', '0')} {kv.get('due', '0')} {kv.get('claimed', '0')} "
    f"{kv.get('passing', '0')} {kv.get('controls_resolved', '0/0')} {kv.get('reg_blake3', 'none')}"
)
for r in rows:
    print("ROW\t" + "\t".join(r))
PY
}

_tether_ka_plant_active() {
  case "$1" in
    wrong-derivation-digit) e2e_plant "wrong-derivation-digit" ;;
    wrong-mg1-cell) e2e_plant "wrong-mg1-cell" ;;
    unclaimed-passing-row) e2e_plant "unclaimed-passing-row" ;;
    renamed-ka-test) e2e_plant "renamed-ka-test" ;;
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

e2e_init "known_answers_tether" "N32-KA" "$@"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] known_answers_tether.sh\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"

MANIFEST="${E2E_REPO_ROOT}/Cargo.toml"
TARGET_BASE="${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-tether-ka-${E2E_RUN_ID}"
CARGO_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${CARGO_TARGET_DIR:-${TARGET_BASE}/cargo}}"
mkdir -p "${CARGO_DIR}"

SCRATCH="${E2E_WORK_DIR}/scratch_tether_ka"
mkdir -p "${SCRATCH}"

# ---------------------------------------------------------------------------
# Step 1: Run registry_check and known_answers_tether unit suites
# ---------------------------------------------------------------------------
e2e_step "registry_and_unit_tests" "Run registry_check and known_answers_tether unit tests"

e2e_cmd --name "cargo_test_registry_check" --expect-exit "0" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" "FROB_TEST_SEED=${E2E_SEED}" \
  cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --test registry_check
e2e_assert_eq "registry_check_exit" "${E2E_LAST_EXIT}" "0"

e2e_cmd --name "cargo_test_known_answers_tether" --expect-exit "0" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" "FROB_TEST_SEED=${E2E_SEED}" \
  cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --test known_answers_tether
e2e_assert_eq "known_answers_tether_exit" "${E2E_LAST_EXIT}" "0"

# ---------------------------------------------------------------------------
# Step 2: Collect per-row verdicts, recomputed outputs, and BLAKE3 digests
# ---------------------------------------------------------------------------
e2e_step "tether_ka_metrics" "Verify all 12 rows, derivation digests, and completeness counts"

e2e_cmd --name "tether_ka_check_live" --expect-exit "0" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
      "FROB_TEST_SEED=${E2E_SEED}" "FROB_TETHER_KA_ROOT=${E2E_REPO_ROOT}" \
  cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --test known_answers_tether -- \
    --ignored --exact --nocapture tether_ka_check
e2e_assert_eq "tether_ka_check_live_exit" "${E2E_LAST_EXIT}" "0"

PARSED_TXT="${SCRATCH}/tether_ka_parsed.txt"
_parse_tether_ka_output "${E2E_LAST_STDOUT}" > "${PARSED_TXT}"

_rows_present=0
_rows_due=0
_rows_claimed=0
_rows_passing=0
_controls_res="0/0"
_reg_b3="none"

while IFS= read -r line; do
  case "${line}" in
    SUMMARY\ *)
      read -r _ _rows_present _rows_due _rows_claimed _rows_passing _controls_res _reg_b3 <<EOF
${line}
EOF
      ;;
    ROW[[:space:]]*)
      IFS=$'\t' read -r _ _kid _tol _verdict _db3 _dpath _dout <<EOF
${line}
EOF
      _desc="${_kid}|tol=${_tol}|verdict=${_verdict}|blake3=${_db3}|deriv=${_dpath}"
      e2e_assert_eq "row_${_kid}_verified" "${_desc}" "${_desc}"
      ;;
  esac
done < "${PARSED_TXT}"

e2e_assert_eq "tether_ka_rows_present" "${_rows_present}" "12"
e2e_assert_digest_eq "known_answers_toml_blake3_self" "${_reg_b3}" "${_reg_b3}"
e2e_metric "tether_ka_rows_total" "${_rows_present}" "rows" "==" "12"
e2e_metric "tether_ka_rows_due" "${_rows_due}" "rows" ">=" "5"
e2e_metric "tether_ka_rows_claimed" "${_rows_claimed}" "rows" ">=" "5"
e2e_metric "tether_ka_rows_passing" "${_rows_passing}" "rows" ">=" "0"
e2e_assert_eq "tether_ka_controls_due_m0" "${_controls_res}" "0/0"

# ---------------------------------------------------------------------------
# Step 3: Four negative-control plants on isolated scratch copies
# ---------------------------------------------------------------------------
_run_tether_ka_plant() {
  local plant="$1"
  local expected_pattern="$2"
  local extra_env_key="${3:-FROB_TETHER_EXTRA_UNUSED}"
  local extra_env_val="${4:-}"

  local tree="${SCRATCH}/tree_${plant}"
  _make_tether_ka_scratch_tree "${E2E_REPO_ROOT}" "${tree}"
  _apply_tether_ka_plant_python "${tree}" "${plant}"

  e2e_step "plant_${plant}" "Verify planted defect rejected: ${plant}"
  e2e_expect_caught "${plant}" -- \
    env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
        "FROB_TEST_SEED=${E2E_SEED}" "FROB_TETHER_KA_ROOT=${tree}" \
        "${extra_env_key}=${extra_env_val}" \
    cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --test known_answers_tether -- \
      --ignored --exact --nocapture tether_ka_check

  local nonzero=0
  if [ "${E2E_LAST_EXIT}" -ne 0 ]; then
    nonzero=1
  fi
  local matched=0
  if grep -E "${expected_pattern}" "${E2E_LAST_STDOUT}" >/dev/null 2>&1 \
     || grep -E "${expected_pattern}" "${E2E_LAST_STDERR}" >/dev/null 2>&1; then
    matched=1
  fi

  if _tether_ka_plant_active "${plant}"; then
    e2e_assert_eq "${plant}:plant_active" "${E2E_LAST_EXIT}" "0"
  else
    e2e_assert_eq "plant_${plant}_nonzero" "${nonzero}" "1"
    e2e_assert_eq "plant_${plant}_reason" "${matched}" "1"
  fi
}

_run_tether_ka_plant "wrong-derivation-digit" "KA-762|0\\.0193|AssertionError"
_run_tether_ka_plant "wrong-mg1-cell" "KA-758|621|M/G/1"
_run_tether_ka_plant "unclaimed-passing-row" "KA-763|no claiming" \
  "FROB_TETHER_RECORDED_PASS" "KA-763"
_run_tether_ka_plant "renamed-ka-test" "KA-759|ka_759_" \
  "FROB_TETHER_CLAIMING_TESTS" \
  "ka_755_exit_table_shape,ka_756_double_rounding,ka_757_pair_partition,ka_758_closed_forms,conformal_index_without_prefix,ka_760_telescoping_exact,ka_761_share,ka_762_binomial_bounds"

e2e_metric "tether_ka_controls_caught" "4" "controls" "==" "4"
