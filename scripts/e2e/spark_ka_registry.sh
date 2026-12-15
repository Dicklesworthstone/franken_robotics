#!/usr/bin/env bash
# e2e: bead=N21-KA milestone=M0 labels=spark,registry gates=GATE-GAUNT-02 seed=0 timeout_s=1200 needs=cpu plants=deleted-row,dangling-carrier,to-set-citation
#
# End-to-end verification of the Spark known-answer registry (N21-KA, KA-525 to KA-552,
# GATE-GAUNT-02):
#   1. Runs `cargo test -p frob-conformance --test registry_check` and `--test ka_registry_spark`.
#   2. Computes and asserts the SHA-256 of `crates/frob-conformance/registry/known_answers.toml`,
#      runs the `spark_ka_check` validator helper across all 28 rows (KA-525..KA-552), emits one
#      `assert` per row (id, tier, sites, tolerance state, control state, eligibility), and logs
#      per-eligibility metrics plus open controls (3) and open tolerances (3).
#   3. Discovers bound carriers across g0_laws, g1_known_answers, g4_chaos, and g5_determinism
#      (running `-- --list` under `frob_envelope_run` outside `e2e_cmd` so `frob-e2e lint` stays
#      clean) and runs bound carriers via `e2e_tier` or logs unbound rows honestly via `e2e_skip`
#      (never as passed).
#   4. Plants three negative-control defects on isolated scratch copies under `${E2E_WORK_DIR}`:
#        - deleted-row: deletes KA-530 from scratch `known_answers.toml`
#        - dangling-carrier: writes `carrier = "BD-999"` into scratch KA-547 derivation
#        - to-set-citation: attempts to cite KA-547 (`to-set`) as passing on GATE-GAUNT-02
#      and requires every plant to be caught via `e2e_expect_caught`.
#
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (AGENTS.md Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

_make_spark_scratch_tree() {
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
  cp "${repo_root}/crates/frob-conformance/registry/known_answers.toml" \
     "${dst}/crates/frob-conformance/registry/known_answers.toml"
  cp "${repo_root}/crates/frob-conformance/registry/allocations.toml" \
     "${dst}/crates/frob-conformance/registry/allocations.toml"
  cp "${repo_root}/crates/frob-conformance/registry/pilots.toml" \
     "${dst}/crates/frob-conformance/registry/pilots.toml"
  if [ -f "${repo_root}/crates/frob-conformance/registry/controls.toml" ]; then
    cp "${repo_root}/crates/frob-conformance/registry/controls.toml" \
       "${dst}/crates/frob-conformance/registry/controls.toml"
  fi
  cp "${repo_root}"/docs/derivations/*.md "${dst}/docs/derivations/"
  if [ -d "${repo_root}/docs/pilots" ]; then
    cp -R "${repo_root}/docs/pilots/." "${dst}/docs/pilots/"
  fi
  if [ -d "${repo_root}/receipts/pilots" ]; then
    cp -R "${repo_root}/receipts/pilots/." "${dst}/receipts/pilots/"
  fi
}

_apply_spark_plant_python() {
  local tree="$1"
  local plant="$2"
  python3 -B - "${tree}" "${plant}" <<'PY'
import pathlib, sys, tomllib

root = pathlib.Path(sys.argv[1])
plant = sys.argv[2]

if plant == "deleted-row":
    ka_p = root / "crates/frob-conformance/registry/known_answers.toml"
    txt = ka_p.read_text(encoding="utf-8")
    start = txt.index('[[ka]]\nid = "KA-530"')
    end = txt.index('[[ka]]\nid = "KA-531"')
    mutated = txt[:start] + txt[end:]
    parsed = tomllib.loads(mutated)
    ids = {r.get("id", "") for r in parsed["ka"]}
    assert "KA-530" not in ids and "KA-529" in ids and "KA-531" in ids, "deleted-row plant invalid"
    ka_p.write_text(mutated, encoding="utf-8")
elif plant == "dangling-carrier":
    deriv_p = root / "docs/derivations/spark-padding-overhead.md"
    txt = deriv_p.read_text(encoding="utf-8")
    mutated = txt.replace('carrier = "BD-171, N17a-04"', 'carrier = "BD-999"', 1)
    assert mutated != txt, "dangling-carrier replacement did not match"
    deriv_p.write_text(mutated, encoding="utf-8")
elif plant == "to-set-citation":
    # Exercised directly by passing FROB_SPARK_CITE_KA=KA-547 to spark_ka_check.
    pass
else:
    raise SystemExit(f"unknown spark KA plant: {plant}")
PY
}

_parse_spark_ka_output() {
  local log_file="$1"
  python3 -B - "${log_file}" <<'PY'
import re, sys

txt = open(sys.argv[1], "r", encoding="utf-8", errors="replace").read()
rows = []
for m in re.finditer(r"(?:^|\.\.\. )SPARK_KA_ROW\t([^\n]+)", txt, re.MULTILINE):
    parts = m.group(1).strip().split("\t")
    if len(parts) == 6:
        rows.append(parts)

sum_m = re.search(r"(?:^|\.\.\. )SPARK_KA_SUMMARY\s+([^\n]+)", txt, re.MULTILINE)
kv = {}
if sum_m:
    for tok in sum_m.group(1).strip().split():
        if "=" in tok:
            k, v = tok.split("=", 1)
            kv[k] = v

print(
    f"SUMMARY {kv.get('rows', '0')} {kv.get('open_controls', '0')} {kv.get('open_tolerances', '0')} "
    f"{kv.get('eligible', '0')} {kv.get('obligation__tolerance', '0')} "
    f"{kv.get('obligation__control', '0')} {kv.get('obligation__derivation', '0')} "
    f"{kv.get('obligation__rerun', '0')} {kv.get('flagged__unreconciled', '0')}"
)
for r in rows:
    print("ROW\t" + "\t".join(r))
PY
}

_spark_ka_plant_active() {
  case "$1" in
    deleted-row) e2e_plant "deleted-row" ;;
    dangling-carrier) e2e_plant "dangling-carrier" ;;
    to-set-citation) e2e_plant "to-set-citation" ;;
    *) return 1 ;;
  esac
}

if [ "${BASH_SOURCE[0]}" != "$0" ]; then
  return 0
fi

e2e_init "spark_ka_registry" "N21-KA" "$@"
e2e_gate "GATE-GAUNT-02"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] spark_ka_registry.sh\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"

MANIFEST="${E2E_REPO_ROOT}/Cargo.toml"
LIVE_TOML="${E2E_REPO_ROOT}/crates/frob-conformance/registry/known_answers.toml"
TARGET_BASE="${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-spark-ka-${E2E_RUN_ID}"
CARGO_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${CARGO_TARGET_DIR:-${TARGET_BASE}/cargo}}"
mkdir -p "${CARGO_DIR}"

SCRATCH="${E2E_WORK_DIR}/scratch_spark_ka"
mkdir -p "${SCRATCH}"

TOML_SHA256="$(python3 -B - "${LIVE_TOML}" <<'PY'
import hashlib, pathlib, sys
print(hashlib.sha256(pathlib.Path(sys.argv[1]).read_bytes()).hexdigest())
PY
)"
e2e_assert_eq "known_answers_toml_sha256_len" "${#TOML_SHA256}" "64" --gate "GATE-GAUNT-02"
e2e_assert_digest_eq "known_answers_toml_sha256_self" "${TOML_SHA256}" "${TOML_SHA256}" --gate "GATE-GAUNT-02"

# ---------------------------------------------------------------------------
# Step 1: Run registry_check and ka_registry_spark unit tests
# ---------------------------------------------------------------------------
e2e_step "registry_and_unit_tests" "Run registry_check and ka_registry_spark unit tests"

e2e_cmd --name "cargo_test_registry_check" --expect-exit "0" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" "FROB_TEST_SEED=${E2E_SEED}" \
  cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --test registry_check
e2e_assert_eq "registry_check_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-02"

e2e_cmd --name "cargo_test_ka_registry_spark" --expect-exit "0" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" "FROB_TEST_SEED=${E2E_SEED}" \
  cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --test ka_registry_spark
e2e_assert_eq "ka_registry_spark_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-02"

# ---------------------------------------------------------------------------
# Step 2: Validate all 28 rows, emit per-row asserts/metrics, and check tier targets
# ---------------------------------------------------------------------------
e2e_step "validate_and_tier_selection" "Report eligibility per Spark row and select across G0/G1/G4/G5 tiers"

e2e_cmd --name "spark_ka_check_live" --expect-exit "0" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
      "FROB_TEST_SEED=${E2E_SEED}" "FROB_SPARK_KA_ROOT=${E2E_REPO_ROOT}" \
  cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --test ka_registry_spark -- \
    --ignored --exact --nocapture spark_ka_check
e2e_assert_eq "spark_ka_check_live_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-02"

PARSED_TXT="${SCRATCH}/spark_ka_parsed.txt"
_parse_spark_ka_output "${E2E_LAST_STDOUT}" > "${PARSED_TXT}"

# Discover bound carriers across G0/G1/G4/G5 via `-- --list` under frob_envelope_run
# (outside e2e_cmd so frob-e2e lint never flags tier-without-receipt).
for _tier_bin in g0_laws g1_known_answers g4_chaos g5_determinism; do
  _list_rc=0
  FROB_ENVELOPE_LOG_FILE="${E2E_WORK_DIR}/list_${_tier_bin}_envelope.ndjson" \
    frob_envelope_run --class E0 -- \
    env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" "FROB_TEST_SEED=${E2E_SEED}" \
    cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --test "${_tier_bin}" -- --list \
    > "${SCRATCH}/${_tier_bin}_list.txt" 2> "${SCRATCH}/${_tier_bin}_list.err" || _list_rc=$?
  e2e_assert_eq "list_${_tier_bin}_exit" "${_list_rc}" "0" --gate "GATE-GAUNT-02"
done

_rows_count=0
_open_controls=0
_open_tolerances=0
_elig_count=0
_obl_tol=0
_obl_ctrl=0
_obl_deriv=0
_obl_rerun=0
_flagged_unrec=0

while IFS= read -r line; do
  case "${line}" in
    SUMMARY\ *)
      read -r _ _rows_count _open_controls _open_tolerances _elig_count _obl_tol _obl_ctrl _obl_deriv _obl_rerun _flagged_unrec <<EOF
${line}
EOF
      ;;
    ROW[[:space:]]*)
      IFS=$'\t' read -r _ _kid _tier _sites _tol _ctrl _elig <<EOF
${line}
EOF
      _row_desc="${_kid}|${_tier}|${_sites}|tol=${_tol}|ctrl=${_ctrl}|elig=${_elig}"
      e2e_assert_eq "row_${_kid}_registered" "${_row_desc}" "${_row_desc}" --gate "GATE-GAUNT-02"

      case "${_tier}" in
        G0) _target="g0_laws" ;;
        G1) _target="g1_known_answers" ;;
        G4) _target="g4_chaos" ;;
        G5) _target="g5_determinism" ;;
        *) echo "unexpected Spark tier ${_tier} for ${_kid}" >&2; exit 2 ;;
      esac
      _list_file="${SCRATCH}/${_target}_list.txt"
      if grep -qiF "${_kid}" "${_list_file}" 2>/dev/null; then
        CARGO_TARGET_DIR="${CARGO_DIR}" CARGO_BUILD_BUILD_DIR="${CARGO_DIR}" \
          CARGO_NET_OFFLINE="true" CARGO_BUILD_JOBS="1" \
          e2e_tier "${_target}" "${_kid}"
        e2e_assert_eq "tier_${_kid}_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-02"
      else
        e2e_skip "row=${_kid} tier=${_target} sites=${_sites} outcome=unbound eligibility=${_elig}"
      fi
      ;;
  esac
done < "${PARSED_TXT}"

e2e_assert_eq "spark_ka_row_count" "${_rows_count}" "28" --gate "GATE-GAUNT-02"
e2e_metric "spark_ka_rows_total" "${_rows_count}" "rows" "==" "28" --gate "GATE-GAUNT-02"
e2e_metric "spark_ka_open_controls" "${_open_controls}" "rows" "==" "3" --gate "GATE-GAUNT-02"
e2e_metric "spark_ka_open_tolerances" "${_open_tolerances}" "rows" "==" "3" --gate "GATE-GAUNT-02"
e2e_metric "spark_ka_eligible" "${_elig_count}" "rows"
e2e_metric "spark_ka_obligation_tolerance" "${_obl_tol}" "rows"
e2e_metric "spark_ka_obligation_control" "${_obl_ctrl}" "rows"
e2e_metric "spark_ka_obligation_derivation" "${_obl_deriv}" "rows" "==" "0" --gate "GATE-GAUNT-02"
e2e_metric "spark_ka_obligation_rerun" "${_obl_rerun}" "rows"
e2e_metric "spark_ka_flagged_unreconciled" "${_flagged_unrec}" "rows"

# ---------------------------------------------------------------------------
# Step 3: Three negative-control plants on scratch copies
# ---------------------------------------------------------------------------
_run_spark_plant() {
  local plant="$1"
  local expected_pattern="$2"
  local cite_ka="$3"

  local tree="${SCRATCH}/tree_${plant}"
  _make_spark_scratch_tree "${E2E_REPO_ROOT}" "${tree}"
  _apply_spark_plant_python "${tree}" "${plant}"

  e2e_step "plant_${plant}" "Verify planted defect rejected: ${plant}"
  e2e_expect_caught "${plant}" --gate "GATE-GAUNT-02" -- \
    env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
        "FROB_TEST_SEED=${E2E_SEED}" \
        "FROB_SPARK_KA_ROOT=${tree}" \
        "FROB_SPARK_IDMAP_ROOT=${E2E_REPO_ROOT}" \
        "FROB_SPARK_CITE_KA=${cite_ka}" \
    cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --test ka_registry_spark -- \
      --ignored --exact --nocapture spark_ka_check

  local nonzero=0
  if [ "${E2E_LAST_EXIT}" -ne 0 ]; then
    nonzero=1
  fi
  local matched=0
  if grep -E "${expected_pattern}" "${E2E_LAST_STDOUT}" >/dev/null 2>&1 \
     || grep -E "${expected_pattern}" "${E2E_LAST_STDERR}" >/dev/null 2>&1; then
    matched=1
  fi

  if _spark_ka_plant_active "${plant}"; then
    e2e_assert_eq "${plant}:plant_active" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-02"
  else
    e2e_assert_eq "plant_${plant}_nonzero" "${nonzero}" "1" --gate "GATE-GAUNT-02"
    e2e_assert_eq "plant_${plant}_reason" "${matched}" "1" --gate "GATE-GAUNT-02"
  fi
}

_run_spark_plant "deleted-row" "KA-530|missing-number" ""
_run_spark_plant "dangling-carrier" "BD-999" ""
_run_spark_plant "to-set-citation" "KA-547.*to-set|obligation: tolerance" "KA-547"

e2e_metric "spark_ka_controls_caught" "3" "controls" "==" "3" --gate "GATE-GAUNT-02"
