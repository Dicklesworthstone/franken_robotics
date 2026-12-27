#!/usr/bin/env bash
# e2e: bead=N38a-40 milestone=M0 labels=gauntlet,registry gates=GATE-GAUNT-02 seed=0 timeout_s=600 needs=cpu plants=overlap-block,unallocated-row,stale-tag
#
# End-to-end verification of the post-plan-time KA/CX number allocation ledger (N38a-40, GATE-GAUNT-02):
#   1. Run the allocation validator on the real registries (`validate_workspace_root`) and record
#      the SHA-256 digest of `allocations.toml`, the issued block table as `metric` lines, and
#      unit-test assertions covering all six rules.
#   2. Copy the workspace registries to an isolated scratch tree, append two pending requests
#      (18 and 2 KA rows), run `--ignored issue` twice, verify that they get the numbers after
#      the last issued block and the requests already waiting, and assert the second run is byte-for-byte idempotent.
#   3. Apply each of the three plants in isolated scratch copies and require non-zero exit with
#      its typed `N38-REF` reason:
#      - `overlap-block`   -> overlapping `[[block]]` 845..=860 refused (`reason=reused`)
#      - `unallocated-row` -> the next free `KA` number with no block refused (`reason=unallocated-number`)
#      - `stale-tag`       -> `late-03` left in scratch `known_answers.toml` at owner's milestone
#                             refused (`reason=provisional-tag-past-due`)
#   4. Confirm the checkout's `crates/frob-conformance/registry/allocations.toml` digest is unchanged
#      and emit the structured NDJSON log at `target/e2e-logs/registry_allocations/<utc>.ndjson`.
#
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

_combined_output() {
  if [ -n "${E2E_LAST_STDOUT:-}" ] && [ -f "${E2E_LAST_STDOUT}" ]; then
    cat "${E2E_LAST_STDOUT}"
  fi
  if [ -n "${E2E_LAST_STDERR:-}" ] && [ -f "${E2E_LAST_STDERR}" ]; then
    cat "${E2E_LAST_STDERR}"
  fi
}

_file_digest() {
  python3 -B - "$1" <<'PY'
import hashlib, pathlib, sys
p = pathlib.Path(sys.argv[1])
print(hashlib.sha256(p.read_bytes()).hexdigest())
PY
}

_make_scratch_tree() {
  local label="$1"
  local dst="${E2E_WORK_DIR}/tree_${label}"
  mkdir -p "${dst}/crates/frob-conformance/registry" \
    "${dst}/docs/derivations" \
    "${dst}/docs/pilots" \
    "${dst}/receipts/pilots" \
    "${dst}/registries"
  local f
  for f in \
    crates/frob-conformance/registry/allocations.toml \
    crates/frob-conformance/registry/known_answers.toml \
    crates/frob-conformance/registry/counterexamples.toml \
    crates/frob-conformance/registry/controls.toml \
    crates/frob-conformance/registry/pilots.toml \
    registries/gates.toml; do
    if [ -f "${E2E_REPO_ROOT}/${f}" ]; then
      cp "${E2E_REPO_ROOT}/${f}" "${dst}/${f}"
    fi
  done
  if [ -d "${E2E_REPO_ROOT}/docs/derivations" ]; then
    cp -R "${E2E_REPO_ROOT}/docs/derivations/." "${dst}/docs/derivations/"
  fi
  if [ -d "${E2E_REPO_ROOT}/docs/pilots" ]; then
    cp -R "${E2E_REPO_ROOT}/docs/pilots/." "${dst}/docs/pilots/"
  fi
  if [ -d "${E2E_REPO_ROOT}/receipts/pilots" ]; then
    cp -R "${E2E_REPO_ROOT}/receipts/pilots/." "${dst}/receipts/pilots/"
  fi
  printf '%s\n' "${dst}"
}

_alloc_plant_active() {
  case "$1" in
    overlap-block) e2e_plant "overlap-block" ;;
    unallocated-row) e2e_plant "unallocated-row" ;;
    stale-tag) e2e_plant "stale-tag" ;;
    *) return 1 ;;
  esac
}

_append_two_requests() {
  local dst="$1"
  cat >> "${dst}/crates/frob-conformance/registry/allocations.toml" <<'TOML'

[[block]]
registry = "ka"
owner = "N25-KA"
section = "§25.29"
count = 18
status = "reserved"
milestone = "M2"
tags = ["late-01", "late-02", "late-03"]

[[block]]
registry = "ka"
owner = "N15-KA"
section = "§15.15"
count = 2
status = "reserved"
milestone = "M1"
tags = ["sinew-late-01", "sinew-late-02"]
TOML
}

_apply_plant() {
  local dst="$1"
  local plant="$2"
  case "${plant}" in
    overlap-block)
      cat >> "${dst}/crates/frob-conformance/registry/allocations.toml" <<'TOML'

[[block]]
registry = "ka"
first = 845
last = 860
owner = "N25-KA"
section = "§25.29"
count = 16
status = "reserved"
TOML
      ;;
    unallocated-row)
      cat >> "${dst}/crates/frob-conformance/registry/known_answers.toml" <<TOML

[[ka]]
id = "KA-${_ka_free}"
section = "§38.17"
owner = "GATE-GAUNT-02"
fixture = "planted-unallocated-row"
same_as = ""
case = "Planted row above the last issued block"
truth = { kind = "text", value = "exact" }
tolerance = { kind = "exact" }
tier = "G1"
sites = ["host"]
control = { text = "Planted unallocated control", nc = [] }
derivation = "docs/derivations/c06-c13.md"
label = "DESIGN"
due = "M0"
printed = ""
slug = "planted-unallocated-row"
TOML
      ;;
    stale-tag)
      cat >> "${dst}/crates/frob-conformance/registry/allocations.toml" <<TOML

[[block]]
registry = "ka"
first = ${_ka_free}
last = $((_ka_free + 17))
owner = "N25-KA"
section = "§25.29"
count = 18
status = "reserved"
milestone = "M2"
tags = ["late-03"]
TOML
      cat >> "${dst}/crates/frob-conformance/registry/known_answers.toml" <<'TOML'

[[ka]]
id = ""
section = "§25.29"
owner = "GATE-AUGUR-26"
fixture = "planted-stale-late-03"
same_as = ""
case = "Planted stale provisional tag at owner milestone"
truth = { kind = "text", value = "exact" }
tolerance = { kind = "exact" }
tier = "G1"
sites = ["host"]
control = { text = "Planted stale tag control", nc = [] }
derivation = "docs/derivations/c06-c13.md"
label = "DESIGN"
due = "M2"
printed = ""
slug = "late-03"
TOML
      ;;
    *)
      printf 'unknown plant: %s\n' "${plant}" >&2
      return 2
      ;;
  esac
}

if [ "${BASH_SOURCE[0]}" != "$0" ]; then
  return 0
fi

if [ "${1:-}" = "--dry-run" ]; then
  export E2E_DRY_RUN=1
  shift
fi

e2e_init "registry_allocations" "N38a-40" "$@"
e2e_gate "GATE-GAUNT-02"

ALLOC_FILE="${E2E_REPO_ROOT}/crates/frob-conformance/registry/allocations.toml"
CARGO_TEST=(cargo test --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" --offline -j 1 --config profile.dev.debug=0 --config profile.test.debug=0 -p frob-conformance)

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] %s --test registry_allocations -- --nocapture\n' "${CARGO_TEST[*]}"
  printf '[dry-run] %s --test registry_allocations -- validate_workspace_root --exact --nocapture\n' "${CARGO_TEST[*]}"
  printf '[dry-run] FROB_ALLOCATIONS_ROOT=<scratch_issue> %s --test registry_allocations -- --ignored issue --exact --nocapture (x2 idempotence)\n' "${CARGO_TEST[*]}"
  printf '[dry-run] plant overlap-block -> expect reason=reused\n'
  printf '[dry-run] plant unallocated-row -> expect reason=unallocated-number\n'
  printf '[dry-run] plant stale-tag -> expect reason=provisional-tag-past-due\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"

_alloc_digest_before="$(_file_digest "${ALLOC_FILE}")"

# The first free KA number, and the first one after the requests that wait in the ledger already.
_ka_numbers="$(python3 -B - "${ALLOC_FILE}" <<'PY'
import sys
import tomllib

with open(sys.argv[1], "rb") as f:
    blocks = [b for b in tomllib.load(f)["block"] if b["registry"] == "ka"]
free = max(b["last"] for b in blocks if "last" in b) + 1
print(free, free + sum(b["count"] for b in blocks if "first" not in b))
PY
)"
_ka_free="${_ka_numbers% *}"
_ka_next="${_ka_numbers#* }"

# ---------------------------------------------------------------------------
# Step 1: Validate real registries and run full N38a-40 unit test suite
# ---------------------------------------------------------------------------
e2e_step "validate_real_registries" "Run registry_allocations unit suite and live workspace validation"
_in_workspace e2e_cmd --name registry_allocations_suite -- \
  env FROB_TEST_SEED="${E2E_SEED}" \
  "${CARGO_TEST[@]}" --test registry_allocations -- --nocapture
e2e_assert_eq "registry_allocations_suite_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-02"

_in_workspace e2e_cmd --name validate_live_workspace -- \
  env FROB_TEST_SEED="${E2E_SEED}" \
  "${CARGO_TEST[@]}" --test registry_allocations -- validate_workspace_root --exact --nocapture
e2e_assert_eq "validate_live_workspace_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-02"

# Log live block table as metric lines (registry, first, last, count).
# awk reads to the end: leaving early would end the writer with a broken pipe, and with it this script.
_first_block() {
  _combined_output | awk -v reg="registry=$1" -v key="$2=" '
    /^ALLOC_BLOCK / && $2 == reg && !seen++ {
      for (i = 3; i <= NF; i++) if (index($i, key) == 1) print substr($i, length(key) + 1)
    }'
}
_ka_first="$(_first_block ka first)"
_ka_last="$(_first_block ka last)"
_ka_count="$(_first_block ka count)"
_cx_first="$(_first_block cx first)"
_cx_last="$(_first_block cx last)"
_cx_count="$(_first_block cx count)"

e2e_metric "ka_block_first" "${_ka_first:-0}" "id" "==" "836" --gate "GATE-GAUNT-02"
e2e_metric "ka_block_last" "${_ka_last:-0}" "id" "==" "849" --gate "GATE-GAUNT-02"
e2e_metric "ka_block_count" "${_ka_count:-0}" "rows" "==" "14" --gate "GATE-GAUNT-02"
e2e_metric "cx_block_first" "${_cx_first:-0}" "id" "==" "385" --gate "GATE-GAUNT-02"
e2e_metric "cx_block_last" "${_cx_last:-0}" "id" "==" "400" --gate "GATE-GAUNT-02"
e2e_metric "cx_block_count" "${_cx_count:-0}" "rows" "==" "16" --gate "GATE-GAUNT-02"

# ---------------------------------------------------------------------------
# Step 2: Issue two scratch requests (18 and 2 KA rows) and verify idempotence
# ---------------------------------------------------------------------------
e2e_step "issue_two_scratch_requests" "Issue 18-row and 2-row KA requests in scratch copy and confirm idempotence"
_issue_tree="$(_make_scratch_tree "issue")"
_append_two_requests "${_issue_tree}"

_in_workspace e2e_cmd --name issue_first_run -- \
  env FROB_ALLOCATIONS_ROOT="${_issue_tree}" \
  "${CARGO_TEST[@]}" --test registry_allocations -- --ignored issue --exact --nocapture
e2e_assert_eq "issue_first_run_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-02"

_issued_ok=0
if _combined_output | grep -F -- "owner=N25-KA first=${_ka_next} last=$((_ka_next + 17)) count=18" >/dev/null \
  && _combined_output | grep -F -- "owner=N15-KA first=$((_ka_next + 18)) last=$((_ka_next + 19)) count=2" >/dev/null; then
  _issued_ok=1
fi
e2e_assert_eq "issue_ordered_ranges" "${_issued_ok}" "1" --gate "GATE-GAUNT-02"

_scratch_digest_1="$(_file_digest "${_issue_tree}/crates/frob-conformance/registry/allocations.toml")"
_in_workspace e2e_cmd --name issue_second_run -- \
  env FROB_ALLOCATIONS_ROOT="${_issue_tree}" \
  "${CARGO_TEST[@]}" --test registry_allocations -- --ignored issue --exact --nocapture
e2e_assert_eq "issue_second_run_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-02"
_scratch_digest_2="$(_file_digest "${_issue_tree}/crates/frob-conformance/registry/allocations.toml")"
e2e_assert_eq "issue_idempotent_digest" "${_scratch_digest_1}" "${_scratch_digest_2}" --gate "GATE-GAUNT-02"

# ---------------------------------------------------------------------------
# Step 3: Three negative-control plants in isolated scratch copies
# ---------------------------------------------------------------------------
_run_alloc_plant() {
  local plant_name="$1"
  local expected_reason="$2"
  local milestone="$3"
  local scratch_tree
  scratch_tree="$(_make_scratch_tree "plant_${plant_name}")"
  _apply_plant "${scratch_tree}" "${plant_name}"

  e2e_step "plant_${plant_name}" "Verify planted defect rejected (${expected_reason}) in ${scratch_tree}"
  _in_workspace e2e_expect_caught "${plant_name}" --gate "GATE-GAUNT-02" -- \
    env FROB_ALLOCATIONS_ROOT="${scratch_tree}" \
    FROB_ALLOCATIONS_MILESTONE="${milestone}" \
    "${CARGO_TEST[@]}" --test registry_allocations -- validate_workspace_root --exact --nocapture

  if _alloc_plant_active "${plant_name}"; then
    e2e_assert_eq "${plant_name}:plant_active" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-02"
  else
    local nonzero=0
    if [ "${E2E_LAST_EXIT}" -ne 0 ]; then nonzero=1; fi
    e2e_assert_eq "plant_${plant_name}_nonzero" "${nonzero}" "1" --gate "GATE-GAUNT-02"

    local reason_seen=0
    if _combined_output | grep -F -- "${expected_reason}" >/dev/null; then
      reason_seen=1
    fi
    e2e_assert_eq "plant_${plant_name}_reason" "${reason_seen}" "1" --gate "GATE-GAUNT-02"
  fi
}

_run_alloc_plant "overlap-block" "reason=reused" "M0"
_run_alloc_plant "unallocated-row" "reason=unallocated-number" "M0"
_run_alloc_plant "stale-tag" "reason=provisional-tag-past-due" "M2"

# ---------------------------------------------------------------------------
# Step 4: Verify checkout allocations.toml unchanged & emit evidence metadata
# ---------------------------------------------------------------------------
e2e_step "evidence_block" "Verify checkout allocations.toml digest unchanged and emit D0 evidence"
_alloc_digest_after="$(_file_digest "${ALLOC_FILE}")"
e2e_assert_eq "allocations_toml_unchanged" "${_alloc_digest_before}" "${_alloc_digest_after}" --gate "GATE-GAUNT-02"

_ev_file="${E2E_ARTIFACTS_DIR}/evidence.json"
printf '{"claim":"known-answer","class":"Tested","determinism":"D0","seed":%s,"gate":"GATE-GAUNT-02","allocations_sha256":"%s"}\n' \
  "${E2E_SEED}" "${_alloc_digest_after}" > "${_ev_file}"
e2e_cmd --name emit_evidence_json -- cat "${_ev_file}"
e2e_assert_json "evidence_claim" "/claim" "known-answer" --gate "GATE-GAUNT-02"
e2e_assert_json "evidence_class" "/class" "Tested" --gate "GATE-GAUNT-02"
e2e_assert_json "evidence_determinism" "/determinism" "D0" --gate "GATE-GAUNT-02"
e2e_assert_json "evidence_seed" "/seed" "0" --gate "GATE-GAUNT-02"
