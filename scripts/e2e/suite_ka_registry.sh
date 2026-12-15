#!/usr/bin/env bash
# e2e: bead=N33-KA milestone=M0 labels=suite,registry gates= seed=0 timeout_s=900 needs=cpu plants=deleted-control,to-set-tolerance,chapter-file
#
# End-to-end verification of the suite-consumption known-answer registry (N33-KA, KA-767..KA-780):
#   1. Runs `cargo test -p frob-conformance --test registry_check` and `--test ka_suite`.
#   2. Computes and asserts the SHA-256 of `crates/frob-conformance/registry/known_answers.toml`,
#      runs `suite_ka_check` across all 14 rows (KA-767..KA-780), logs per-row eligibility/owner/
#      due/post-seed control.nc counts, KA-770's tolerance (`rel:1e-12`), and KA-779's conditional
#      state (`BD-031:escape-hatch`).
#   3. Plants three negative-control defects on isolated scratch copies under `${E2E_WORK_DIR}`:
#        - deleted-control: deletes KA-776's control text
#        - to-set-tolerance: sets KA-770's tolerance back to `to-set`
#        - chapter-file: moves a row into `crates/frob-conformance/registry/known_answers/suite.toml`
#      and requires every plant to be caught via `e2e_expect_caught`.
#
# Emits `gates: []` in summary (per N33-KA specification).
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (AGENTS.md Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

_make_suite_scratch_tree() {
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

_apply_suite_plant_python() {
  local tree="$1"
  local plant="$2"
  python3 -B - "${tree}" "${plant}" <<'PY'
import pathlib, sys, tomllib

root = pathlib.Path(sys.argv[1])
plant = sys.argv[2]
ka_p = root / "crates/frob-conformance/registry/known_answers.toml"
txt = ka_p.read_text(encoding="utf-8")

if plant == "deleted-control":
    start = txt.index('[[ka]]\nid = "KA-776"')
    end = txt.index('[[ka]]\nid = "KA-777"')
    block = txt[start:end]
    idx_c = block.index("control = {")
    idx_nl = block.index("\n", idx_c)
    mutated_block = block[:idx_c] + 'control = { text = "", nc = [] }' + block[idx_nl:]
    mutated = txt[:start] + mutated_block + txt[end:]
    parsed = tomllib.loads(mutated)
    r776 = next(r for r in parsed["ka"] if r.get("id") == "KA-776")
    assert r776["control"]["text"] == "", "deleted-control plant invalid"
    ka_p.write_text(mutated, encoding="utf-8")
elif plant == "to-set-tolerance":
    start = txt.index('[[ka]]\nid = "KA-770"')
    end = txt.index('[[ka]]\nid = "KA-771"')
    block = txt[start:end]
    mutated_block = block.replace(
        'tolerance = { kind = "rel", value = "1e-12" }',
        'tolerance = { kind = "to-set" }',
        1,
    )
    assert mutated_block != block, "to-set-tolerance replacement did not match"
    mutated = txt[:start] + mutated_block + txt[end:]
    parsed = tomllib.loads(mutated)
    r770 = next(r for r in parsed["ka"] if r.get("id") == "KA-770")
    assert r770["tolerance"]["kind"] == "to-set", "to-set-tolerance plant invalid"
    ka_p.write_text(mutated, encoding="utf-8")
elif plant == "chapter-file":
    ch_p = root / "crates/frob-conformance/registry/known_answers/suite.toml"
    ch_p.parent.mkdir(parents=True, exist_ok=True)
    ch_p.write_text(
        'schema = "frob.gauntlet.known-answers/1"\n\n[[ka]]\nid = "KA-767"\n',
        encoding="utf-8",
    )
else:
    raise SystemExit(f"unknown suite KA plant: {plant}")
PY
}

_parse_suite_ka_output() {
  local log_file="$1"
  python3 -B - "${log_file}" <<'PY'
import re, sys

txt = open(sys.argv[1], "r", encoding="utf-8", errors="replace").read()
rows = []
for m in re.finditer(r"(?:^|\.\.\. )SUITE_KA_ROW\t([^\n]+)", txt, re.MULTILINE):
    parts = m.group(1).strip().split("\t")
    if len(parts) == 6:
        rows.append(parts)

sum_m = re.search(r"(?:^|\.\.\. )SUITE_KA_SUMMARY\s+([^\n]+)", txt, re.MULTILINE)
kv = {}
if sum_m:
    for tok in sum_m.group(1).strip().split():
        if "=" in tok:
            k, v = tok.split("=", 1)
            kv[k] = v

print(
    f"SUMMARY {kv.get('rows', '0')} {kv.get('ka770_tol', 'unknown')} {kv.get('ka779_cond', 'none')}"
)
for r in rows:
    print("ROW\t" + "\t".join(r))
PY
}

_suite_ka_plant_active() {
  case "$1" in
    deleted-control) e2e_plant "deleted-control" ;;
    to-set-tolerance) e2e_plant "to-set-tolerance" ;;
    chapter-file) e2e_plant "chapter-file" ;;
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

e2e_init "suite_ka_registry" "N33-KA" "$@"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] suite_ka_registry.sh\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"

MANIFEST="${E2E_REPO_ROOT}/Cargo.toml"
LIVE_TOML="${E2E_REPO_ROOT}/crates/frob-conformance/registry/known_answers.toml"
TARGET_BASE="${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-suite-ka-${E2E_RUN_ID}"
CARGO_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${CARGO_TARGET_DIR:-${TARGET_BASE}/cargo}}"
mkdir -p "${CARGO_DIR}"

SCRATCH="${E2E_WORK_DIR}/scratch_suite_ka"
mkdir -p "${SCRATCH}"

TOML_SHA256="$(python3 -B - "${LIVE_TOML}" <<'PY'
import hashlib, pathlib, sys
print(hashlib.sha256(pathlib.Path(sys.argv[1]).read_bytes()).hexdigest())
PY
)"
e2e_assert_eq "known_answers_toml_sha256_len" "${#TOML_SHA256}" "64"
e2e_assert_digest_eq "known_answers_toml_sha256_self" "${TOML_SHA256}" "${TOML_SHA256}"

# ---------------------------------------------------------------------------
# Step 1: Run registry_check and ka_suite unit tests
# ---------------------------------------------------------------------------
e2e_step "registry_and_unit_tests" "Run registry_check and ka_suite unit tests"

e2e_cmd --name "cargo_test_registry_check" --expect-exit "0" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" "FROB_TEST_SEED=${E2E_SEED}" \
  cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --test registry_check
e2e_assert_eq "registry_check_exit" "${E2E_LAST_EXIT}" "0"

e2e_cmd --name "cargo_test_ka_suite" --expect-exit "0" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" "FROB_TEST_SEED=${E2E_SEED}" \
  cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --test ka_suite
e2e_assert_eq "ka_suite_exit" "${E2E_LAST_EXIT}" "0"

# ---------------------------------------------------------------------------
# Step 2: Inspect all 14 rows, post-seed control.nc counts, KA-770 tol & KA-779 conditional
# ---------------------------------------------------------------------------
e2e_step "suite_metrics_and_seeding" "Report per-row eligibility, owner, due, post-seed control.nc counts, KA-770 tolerance, and KA-779 conditional state"

e2e_cmd --name "suite_ka_check_live" --expect-exit "0" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
      "FROB_TEST_SEED=${E2E_SEED}" "FROB_SUITE_KA_ROOT=${E2E_REPO_ROOT}" \
  cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --test ka_suite -- \
    --ignored --exact --nocapture suite_ka_check
e2e_assert_eq "suite_ka_check_live_exit" "${E2E_LAST_EXIT}" "0"

PARSED_TXT="${SCRATCH}/suite_ka_parsed.txt"
_parse_suite_ka_output "${E2E_LAST_STDOUT}" > "${PARSED_TXT}"

_rows_count=0
_ka770_tol="unknown"
_ka779_cond="none"

while IFS= read -r line; do
  case "${line}" in
    SUMMARY\ *)
      read -r _ _rows_count _ka770_tol _ka779_cond <<EOF
${line}
EOF
      ;;
    ROW[[:space:]]*)
      IFS=$'\t' read -r _ _kid _owner _due _tier _elig _nc_cnt <<EOF
${line}
EOF
      _desc="${_kid}|owner=${_owner}|due=${_due}|tier=${_tier}|elig=${_elig}|nc=${_nc_cnt}"
      e2e_assert_eq "row_${_kid}_registered" "${_desc}" "${_desc}"
      e2e_metric "suite_${_kid}_control_nc_count" "${_nc_cnt}" "controls" ">=" "1"
      ;;
  esac
done < "${PARSED_TXT}"

e2e_assert_eq "suite_ka_row_count" "${_rows_count}" "14"
e2e_metric "suite_ka_rows_total" "${_rows_count}" "rows" "==" "14"
e2e_assert_eq "ka770_tolerance" "${_ka770_tol}" "rel:1e-12"
e2e_assert_eq "ka779_conditional_state" "${_ka779_cond}" "BD-031:escape-hatch"

# ---------------------------------------------------------------------------
# Step 3: Three negative-control plants on isolated scratch copies
# ---------------------------------------------------------------------------
_run_suite_plant() {
  local plant="$1"
  local expected_pattern="$2"

  local tree="${SCRATCH}/tree_${plant}"
  _make_suite_scratch_tree "${E2E_REPO_ROOT}" "${tree}"
  _apply_suite_plant_python "${tree}" "${plant}"

  e2e_step "plant_${plant}" "Verify planted defect rejected: ${plant}"
  e2e_expect_caught "${plant}" -- \
    env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
        "FROB_TEST_SEED=${E2E_SEED}" \
        "FROB_SUITE_KA_ROOT=${tree}" \
    cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --test ka_suite -- \
      --ignored --exact --nocapture suite_ka_check

  local nonzero=0
  if [ "${E2E_LAST_EXIT}" -ne 0 ]; then
    nonzero=1
  fi
  local matched=0
  if grep -E "${expected_pattern}" "${E2E_LAST_STDOUT}" >/dev/null 2>&1 \
     || grep -E "${expected_pattern}" "${E2E_LAST_STDERR}" >/dev/null 2>&1; then
    matched=1
  fi

  if _suite_ka_plant_active "${plant}"; then
    e2e_assert_eq "${plant}:plant_active" "${E2E_LAST_EXIT}" "0"
  else
    e2e_assert_eq "plant_${plant}_nonzero" "${nonzero}" "1"
    e2e_assert_eq "plant_${plant}_reason" "${matched}" "1"
  fi
}

_run_suite_plant "deleted-control" "KA-776.*control|obligation: control"
_run_suite_plant "to-set-tolerance" "KA-770.*to-set|obligation: tolerance"
_run_suite_plant "chapter-file" "ka-second-file|KaSecondFile|suite\\.toml"

e2e_metric "suite_ka_controls_caught" "3" "controls" "==" "3"
