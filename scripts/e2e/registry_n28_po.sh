#!/usr/bin/env bash
# e2e: bead=N28cp2-01 milestone=M1 labels=atelier,e2e,frob-conformance,m1,registry,solid,test seed=0 timeout_s=600 needs=cpu plants=row-deleted,duplicate-id,discharged-no-claim,bound-123
#
# End-to-end verification of the shared proof-obligation registry and Atelier
# PO-ATEL-01..10 rows (bead N28cp2-01):
#   1. Run `cargo test -p frob-conformance --test obligations_registry`.
#   2. Run `cargo run -p frob-conformance --example registry_report -- obligations
#      --chapter 28 --verify-bounds --json` (and assert D0 determinism across two
#      runs; when an e2e_plant defect is active, run against a `# synthetic`
#      mutated copy in scratch and assert the real loader/validator rejects it).
#   3. Run each of the four planted-defect unit tests by name (`ten_atelier_rows`,
#      `ids_unique`, `discharged_needs_claim`, `bounds_recompute`) plus
#      `e2e_expect_caught` checks against `# synthetic` scratch copies for all
#      four defects without ever editing the committed file.
#
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (COMMON.md 9b).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

e2e_init "registry_n28_po" "N28cp2-01" "$@"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] registry_n28_po.sh\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"

MANIFEST="${E2E_REPO_ROOT}/Cargo.toml"
COMMITTED_REG="${E2E_REPO_ROOT}/crates/frob-conformance/registry/obligations.toml"
TARGET_BASE="${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-n28-po-${E2E_RUN_ID}"
mkdir -p "${TARGET_BASE}"

_write_synthetic_plant() {
  local kind="$1"
  local dst="$2"
  python3 - "${COMMITTED_REG}" "${kind}" "${dst}" <<'PY'
import sys
from pathlib import Path

src_path, kind, dst_path = Path(sys.argv[1]), sys.argv[2], Path(sys.argv[3])
raw = src_path.read_text(encoding="utf-8")

if kind == "row-deleted":
    m1 = '[[obligation]]\nid = "PO-ATEL-05"'
    m2 = '[[obligation]]\nid = "PO-ATEL-06"'
    i1, i2 = raw.find(m1), raw.find(m2)
    if i1 < 0 or i2 < 0 or i2 <= i1:
        raise SystemExit("PO-ATEL-05/06 markers missing")
    mutated = raw[:i1] + raw[i2:]
elif kind == "duplicate-id":
    mutated = raw + (
        '\n[[obligation]]\n'
        'id = "PO-ATEL-03"\n'
        'statement = "Duplicate synthetic row"\n'
        'mechanism = ["N28b-14"]\n'
        'derivation = "none"\n'
        'discharge = "duplicate"\n'
        'due = "M4"\n'
        'status = "open"\n'
        'record = "none"\n'
        'claim_ids = []\n'
        'gate = "GATE-ATEL-13"\n'
        'recorded_by = ""\n'
    )
elif kind == "discharged-no-claim":
    if 'status = "open"' not in raw:
        raise SystemExit("open status missing")
    mutated = raw.replace('status = "open"', 'status = "discharged"', 1)
elif kind == "bound-123":
    old = "at most 132 of 10^4"
    if old not in raw:
        raise SystemExit("PO-ATEL-01 bound 132 missing")
    mutated = raw.replace(old, "at most 123 of 10^4", 1)
else:
    raise SystemExit(f"unknown plant kind: {kind}")

Path(dst_path).write_text("# synthetic\n" + mutated, encoding="utf-8")
PY
}

# ---------------------------------------------------------------------------
# Step 1: Run `cargo test -p frob-conformance --test obligations_registry`
# ---------------------------------------------------------------------------
e2e_step "unit_tests" "Run frob-conformance obligations_registry full unit suite"

e2e_cmd --name "cargo_test_obligations_registry" -- \
  env "CARGO_TARGET_DIR=${TARGET_BASE}/conformance" "CARGO_BUILD_BUILD_DIR=${TARGET_BASE}/conformance" \
  cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --test obligations_registry
e2e_assert_eq "obligations_registry_unit_exit" "${E2E_LAST_EXIT}" "0"

# ---------------------------------------------------------------------------
# Step 2: Run `registry_report obligations --chapter 28 --json` (and active plant)
# ---------------------------------------------------------------------------
e2e_step "registry_report_obligations" "Verify registry_report obligations --chapter 28 --json output and D0 determinism"

ACTIVE_PLANT=""
ACTIVE_REG="${COMMITTED_REG}"
if e2e_plant "row-deleted"; then
  ACTIVE_PLANT="row-deleted"
elif e2e_plant "duplicate-id"; then
  ACTIVE_PLANT="duplicate-id"
elif e2e_plant "discharged-no-claim"; then
  ACTIVE_PLANT="discharged-no-claim"
elif e2e_plant "bound-123"; then
  ACTIVE_PLANT="bound-123"
fi

if [ -n "${ACTIVE_PLANT}" ]; then
  ACTIVE_REG="${E2E_WORK_DIR}/active_plant_${ACTIVE_PLANT}.toml"
  _write_synthetic_plant "${ACTIVE_PLANT}" "${ACTIVE_REG}"
fi

e2e_cmd --name "registry_report_obligations_run1" --expect-exit "0,3" -- \
  env "CARGO_TARGET_DIR=${TARGET_BASE}/conformance" "CARGO_BUILD_BUILD_DIR=${TARGET_BASE}/conformance" \
  cargo run --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --example registry_report -- \
    obligations --chapter 28 --registry "${ACTIVE_REG}" --repo-root "${E2E_REPO_ROOT}" --verify-bounds --json

if [ -n "${ACTIVE_PLANT}" ]; then
  e2e_assert_eq "registry_report_exit:${ACTIVE_PLANT}" "${E2E_LAST_EXIT}" "0"
else
  e2e_assert_eq "registry_report_exit" "${E2E_LAST_EXIT}" "0"
  RUN1_DIGEST="$("${FROB_E2E_TOOL}" cmp sha256 "${E2E_LAST_STDOUT}")"

  e2e_assert_json "report_ok" "/ok" "true"
  e2e_assert_json "report_schema" "/schema" "frob.gauntlet.obligations/1"
  e2e_assert_json "report_chapter" "/chapter" "28"
  e2e_assert_json "report_total" "/counts/total" "10"
  e2e_assert_json "report_open" "/counts/by_status/open" "10"
  e2e_assert_json "report_derivation_on_file" "/counts/by_status/derivation_on_file" "0"
  e2e_assert_json "report_discharged" "/counts/by_status/discharged" "0"
  e2e_assert_json "report_failed" "/counts/by_status/failed" "0"
  e2e_assert_json "report_due_in_parts" "/counts/due_in_parts" "2"
  e2e_assert_json "report_derivation_paths" "/counts/derivation_paths" "6"
  e2e_assert_json "report_due_m1" "/counts/by_due/M1" "2"
  e2e_assert_json "report_due_m2" "/counts/by_due/M2" "1"
  e2e_assert_json "report_due_m3" "/counts/by_due/M3" "3"
  e2e_assert_json "report_due_m4" "/counts/by_due/M4" "6"

  e2e_metric "obligations_total" "10" "count" "==" "10"
  e2e_metric "obligations_open" "10" "count" --observe
  e2e_metric "obligations_due_in_parts" "2" "count" --observe
  e2e_metric "obligations_derivation_paths" "6" "count" --observe
  e2e_metric "obligations_due_m1" "2" "count" --observe
  e2e_metric "obligations_due_m2" "1" "count" --observe
  e2e_metric "obligations_due_m3" "3" "count" --observe
  e2e_metric "obligations_due_m4" "6" "count" --observe

  e2e_cmd --name "registry_report_obligations_run2" -- \
    env "CARGO_TARGET_DIR=${TARGET_BASE}/conformance" "CARGO_BUILD_BUILD_DIR=${TARGET_BASE}/conformance" \
    cargo run --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --example registry_report -- \
      obligations --chapter 28 --registry "${ACTIVE_REG}" --repo-root "${E2E_REPO_ROOT}" --verify-bounds --json
  e2e_assert_eq "registry_report_run2_exit" "${E2E_LAST_EXIT}" "0"
  RUN2_DIGEST="$("${FROB_E2E_TOOL}" cmp sha256 "${E2E_LAST_STDOUT}")"
  e2e_assert_digest_eq "registry_report_d0_identical" "${RUN1_DIGEST}" "${RUN2_DIGEST}"
fi

# ---------------------------------------------------------------------------
# Step 3: Four planted defects verified by named unit tests + negative controls
# ---------------------------------------------------------------------------
e2e_step "planted_defects" "Run the four named planted-defect tests and assert synthetic defect rejections"

for named_test in ten_atelier_rows ids_unique discharged_needs_claim bounds_recompute; do
  e2e_cmd --name "planted_test_${named_test}" -- \
    env "CARGO_TARGET_DIR=${TARGET_BASE}/conformance" "CARGO_BUILD_BUILD_DIR=${TARGET_BASE}/conformance" \
    cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --test obligations_registry -- \
      "${named_test}" --exact
  e2e_assert_eq "planted_test_${named_test}_exit" "${E2E_LAST_EXIT}" "0"
done

CAUGHT_COUNT=0
for plant_kind in row-deleted duplicate-id discharged-no-claim bound-123; do
  PLANT_TOML="${E2E_WORK_DIR}/ctrl_${plant_kind}.toml"
  _write_synthetic_plant "${plant_kind}" "${PLANT_TOML}"
  e2e_expect_caught "control_${plant_kind}" -- \
    env "CARGO_TARGET_DIR=${TARGET_BASE}/conformance" "CARGO_BUILD_BUILD_DIR=${TARGET_BASE}/conformance" \
    cargo run --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --example registry_report -- \
      obligations --chapter 28 --registry "${PLANT_TOML}" --repo-root "${E2E_REPO_ROOT}" --verify-bounds --json
  if [ "${E2E_LAST_EXIT}" = "3" ]; then
    CAUGHT_COUNT=$((CAUGHT_COUNT + 1))
  fi
done

e2e_metric "planted_defects_caught" "${CAUGHT_COUNT}" "count"
e2e_assert_eq "all_four_planted_defects_caught" "${CAUGHT_COUNT}" "4"
