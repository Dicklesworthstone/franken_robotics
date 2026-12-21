#!/usr/bin/env bash
# e2e: bead=N10a-19 milestone=M1 labels=frob-design,frontier,m1,pilot,skeleton,test gates=GATE-GAUNT-08,GATE-SKEL-06 seed=0 timeout_s=300 needs=cpu plants=omit-bus-influence,hash-only-reuse,no-memo-aa,additive-peak-bus
#
# End-to-end verification of Frontier pilot PILOT-C-12 (bead N10a-19, §10 C-12,
# KA-079, KA-080, CX-036, CX-037, KILL-SKEL-SUBST):
#   1. Verifies frozen protocol digest (docs/pilots/c12-edit-sequence.md) and pinned
#      tool digest (pilots/c12-edit-sequence/pilot_c12.py) match pilots.toml.
#   2. Runs the 64-edit modular quadruped prototype sequence, logging per-edit class,
#      recomputed count vs full count (29), incremental/full product digests, stale count
#      (threshold 0), all four invalidation controls, protocol hash, and receipt digest.
#   3. Verifies all four potency/A-A controls (omit-bus-influence, hash-only-reuse,
#      no-memo-aa, additive-peak-bus) fail as specified, and runs the 7-test Python unit
#      suite (test_pilot_c12.py).
#   4. Follows Convention 15: exits 0 when measurement ran and all sanity/control checks
#      passed; exits non-zero if a step fails, a sanity check fails, or a planted defect
#      is active under --plant.
#
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (AGENTS.md Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

while [ "$#" -gt 0 ]; do
  case "$1" in
    --dry-run) export E2E_DRY_RUN=1; shift ;;
    --plant|--verify-plant)
      [ "$#" -ge 2 ] || { echo "missing argument for $1" >&2; exit 2; }
      export E2E_PLANT_FAILURE="$2"; shift 2 ;;
    --plant=*|--verify-plant=*)
      export E2E_PLANT_FAILURE="${1#*=}"; shift ;;
    *) shift ;;
  esac
done

e2e_init "pilot_c12" "N10a-19"
e2e_gate "GATE-GAUNT-08" "GATE-SKEL-06"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] pilot_c12.sh\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"

PROGRAM="${E2E_REPO_ROOT}/pilots/c12-edit-sequence/pilot_c12.py"
UNIT_TESTS="${E2E_REPO_ROOT}/pilots/c12-edit-sequence/test_pilot_c12.py"
PROTOCOL="${E2E_REPO_ROOT}/docs/pilots/c12-edit-sequence.md"
PILOTS_TOML="${FROB_PILOT_C12_PILOTS_TOML:-${E2E_REPO_ROOT}/crates/frob-conformance/registry/pilots.toml}"
RECEIPTS_DIR="${FROB_PILOT_C12_RECEIPTS_DIR:-${E2E_REPO_ROOT}/receipts/pilots}"

ACTIVE_PLANT=""
PLANT_TAG=""
if e2e_plant "omit-bus-influence"; then
  ACTIVE_PLANT="omit-bus-influence"
  PLANT_TAG="omit-bus-influence:"
elif e2e_plant "hash-only-reuse"; then
  ACTIVE_PLANT="hash-only-reuse"
  PLANT_TAG="hash-only-reuse:"
elif e2e_plant "no-memo-aa"; then
  ACTIVE_PLANT="no-memo-aa"
  PLANT_TAG="no-memo-aa:"
elif e2e_plant "additive-peak-bus"; then
  ACTIVE_PLANT="additive-peak-bus"
  PLANT_TAG="additive-peak-bus:"
fi

# ---------------------------------------------------------------------------
# Step 1: Verify frozen protocol, pinned tool, and pilots.toml registration
# ---------------------------------------------------------------------------
e2e_step "registration_check" "Verify frozen protocol digest, pinned tool digest, and pilots.toml row"
e2e_cmd --name "pilot_c12_check" --expect-exit "0" -- \
  python3 -I -B "${PROGRAM}" --repo-root "${E2E_REPO_ROOT}" --check
PROTO_HASH="blake3:$(b3sum --no-names "${PROTOCOL}")"
TOOL_HASH="blake3:$(b3sum --no-names "${PROGRAM}")"
e2e_assert_json "protocol_blake3" "/protocol" "${PROTO_HASH}" --gate "GATE-GAUNT-08"
e2e_assert_json "tool_blake3" "/tool" "${TOOL_HASH}" --gate "GATE-GAUNT-08"

SYNC_CHECK_PY="${E2E_WORK_DIR}/check_pilots_toml.py"
cat > "${SYNC_CHECK_PY}" <<'PY'
import json, sys, tomllib
from fractions import Fraction
from pathlib import Path

pilots_path = Path(sys.argv[1])
proto_h = sys.argv[2]
tool_h = sys.argv[3]
expected_receipt = sys.argv[4] if len(sys.argv) > 4 else ""
receipts_dir = Path(sys.argv[5]) if len(sys.argv) > 5 and sys.argv[5] else (pilots_path.parents[3] / "receipts" / "pilots")
run_json_path = Path(sys.argv[6]) if len(sys.argv) > 6 and sys.argv[6] else None

doc = tomllib.loads(pilots_path.read_text(encoding="utf-8"))
rows = [p for p in doc.get("pilot", []) if p.get("id") == "PILOT-C-12"]
if len(rows) != 1:
    print(f"expected 1 PILOT-C-12 row, found {len(rows)}", file=sys.stderr)
    sys.exit(1)
row = rows[0]
if row["protocol"]["blake3"] != proto_h:
    print(f"protocol hash mismatch: {row['protocol']['blake3']} != {proto_h}", file=sys.stderr)
    sys.exit(1)
if row["tool"]["pin"] != tool_h:
    print(f"tool pin mismatch: {row['tool']['pin']} != {tool_h}", file=sys.stderr)
    sys.exit(1)
if expected_receipt:
    results = row.get("result", [])
    if not results:
        print("PILOT-C-12 has no [[pilot.result]] row to match receipt", file=sys.stderr)
        sys.exit(1)
    recorded = results[-1].get("receipt", "")
    if recorded != expected_receipt:
        print(f"receipt mismatch: recorded={recorded} != run={expected_receipt}", file=sys.stderr)
        sys.exit(1)
    receipt_hex = recorded.removeprefix("blake3:")
    receipt_file = receipts_dir / f"{receipt_hex}.json"
    if not receipt_file.is_file():
        print(f"committed receipt file missing: {receipt_file}", file=sys.stderr)
        sys.exit(1)
    if run_json_path is None or not run_json_path.is_file():
        print(f"run receipt json missing: {run_json_path}", file=sys.stderr)
        sys.exit(1)
    stored_bytes = receipt_file.read_bytes()
    run_bytes = run_json_path.read_bytes()
    if stored_bytes != run_bytes:
        print(
            f"receipt body mismatch: {receipt_file} ({len(stored_bytes)} B) != live run ({len(run_bytes)} B)",
            file=sys.stderr,
        )
        sys.exit(1)
    report = json.loads(run_bytes)
    classes = {"leaf_local", "mirror_swap", "shared_resource", "torso", "cross_branch_closure", "no_read"}
    if set(report["per_class"]) != classes or {e["class"] for e in report["edits"]} != classes:
        sys.exit("expected all six C-12 edit classes")
    for cls, summary in report["per_class"].items():
        counts = [e["recomputed"] for e in report["edits"] if e["class"] == cls]
        mean = str(Fraction(sum(counts), len(counts)))
        for field, actual in (("mean_recomputed", mean), ("max_recomputed", max(counts))):
            name = f"{cls}_{field}"
            recorded_values = [v["observed"] for v in results[-1]["values"] if v["name"] == name]
            if summary[field] != actual or recorded_values != [str(actual)]:
                sys.exit(f"class metric mismatch: {name} edits={actual} receipt={summary[field]} register={recorded_values}")
    print(
        f"pilots.toml PILOT-C-12 verified: status={row['status']} protocol={proto_h} "
        f"tool={tool_h} receipt={recorded} receipt_bytes={len(stored_bytes)}"
    )
else:
    print(f"pilots.toml PILOT-C-12 verified: status={row['status']} protocol={proto_h} tool={tool_h}")
PY

e2e_cmd --name "pilots_toml_sync_check" --expect-exit "0" -- \
  python3 -I -B "${SYNC_CHECK_PY}" "${PILOTS_TOML}" "${PROTO_HASH}" "${TOOL_HASH}" "" "${RECEIPTS_DIR}" ""
e2e_assert_eq "pilots_toml_verified" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-08"
SYNC_OUT_OK="0"
if [ -s "${E2E_LAST_STDOUT}" ] && grep -F "pilots.toml PILOT-C-12 verified:" "${E2E_LAST_STDOUT}" >/dev/null 2>&1; then
  SYNC_OUT_OK="1"
fi
e2e_assert_eq "pilots_toml_verified_output" "${SYNC_OUT_OK}" "1" --gate "GATE-GAUNT-08"

# ---------------------------------------------------------------------------
# Step 2: Run 64-edit sequence and compare every incremental vs full product
# ---------------------------------------------------------------------------
e2e_step "run_64_edits" "Execute 64-edit quadruped sequence and compare incremental vs full products byte for byte"
if [ -n "${ACTIVE_PLANT}" ]; then
  e2e_cmd --name "pilot_c12_run_${ACTIVE_PLANT}" --expect-exit "0" -- \
    python3 -I -B "${PROGRAM}" --repo-root "${E2E_REPO_ROOT}" --plant "${ACTIVE_PLANT}"
else
  e2e_cmd --name "pilot_c12_run" --expect-exit "0" -- \
    python3 -I -B "${PROGRAM}" --repo-root "${E2E_REPO_ROOT}"
fi
RUN_JSON="${E2E_LAST_STDOUT}"
RECEIPT_HASH="blake3:$(b3sum --no-names "${RUN_JSON}")"

# Log every edit line (index, class, recomputed/full, digests, stale products).
jq -r '.edits[] | "edit index=\(.index) class=\(.class) op=\(.op) recomputed=\(.recomputed)/\(.full_count) reused=\(.reused) stale=\(.stale_products|length) inc=\(.inc_digest[0:12]) full=\(.full_digest[0:12])"' "${RUN_JSON}"

STALE_COUNT="$(jq -r '.stale_count' "${RUN_JSON}")"
EDITS_DONE="$(jq -r '.edits_completed' "${RUN_JSON}")"
VERDICT="$(jq -r '.verdict' "${RUN_JSON}")"
LEAF_OK="$(jq -r '.leaf_local_strictly_fewer' "${RUN_JSON}")"
NOREAD_OK="$(jq -r '.no_read_zero' "${RUN_JSON}")"
REFUSAL_ERR="$(jq -r '.refusal_error // ""' "${RUN_JSON}")"

if [ "${STALE_COUNT}" != "0" ] || [ -n "${REFUSAL_ERR}" ]; then
  FIRST_STALE="$(jq -c '.first_stale' "${RUN_JSON}")"
  printf 'failure_detail plant=%s stale_count=%s first_stale=%s refusal=%s\n' \
    "${ACTIVE_PLANT:-none}" "${STALE_COUNT}" "${FIRST_STALE}" "${REFUSAL_ERR}" >&2
fi

e2e_metric "${PLANT_TAG}edits_completed" "${EDITS_DONE}" "edits" "==" "64" --gate "GATE-SKEL-06"
e2e_metric "${PLANT_TAG}stale_count" "${STALE_COUNT}" "products" "==" "0" --gate "GATE-SKEL-06"
e2e_assert_eq "${PLANT_TAG}leaf_local_strictly_fewer" "${LEAF_OK}" "true" --gate "GATE-SKEL-06"
e2e_assert_eq "${PLANT_TAG}no_read_zero" "${NOREAD_OK}" "true" --gate "GATE-SKEL-06"
e2e_assert_eq "${PLANT_TAG}verdict_rejected_falsifier" "${VERDICT}" "falsifier-rejected" --gate "GATE-GAUNT-08"

# Log per-class means and control outcomes.
for cls in leaf_local mirror_swap shared_resource torso cross_branch_closure no_read; do
  mdec="$(jq -r --arg c "${cls}" '.per_class[$c].mean_recomputed_dec' "${RUN_JSON}")"
  maxv="$(jq -r --arg c "${cls}" '.per_class[$c].max_recomputed' "${RUN_JSON}")"
  e2e_metric "class_${cls}_mean_recomputed" "${mdec}" "subterms" --observe
  e2e_metric "class_${cls}_max_recomputed" "${maxv}" "subterms" --observe
done

C1_OK="$(jq -r '.invalidation_controls.control_1_mirror_swap_reuses_siblings.passed' "${RUN_JSON}")"
C2_OK="$(jq -r '.invalidation_controls.control_2_bus_edit_invalidates_elec_thermal.passed' "${RUN_JSON}")"
C3_OK="$(jq -r '.invalidation_controls.control_3_reversed_port_refused.passed' "${RUN_JSON}")"
C4_OK="$(jq -r '.invalidation_controls.control_4_two_finger_not_pruned.passed' "${RUN_JSON}")"
e2e_assert_eq "control_1_mirror_swap" "${C1_OK}" "true" --gate "GATE-SKEL-06"
e2e_assert_eq "control_2_bus_invalidates" "${C2_OK}" "true" --gate "GATE-SKEL-06"
e2e_assert_eq "control_3_reversed_port" "${C3_OK}" "true" --gate "GATE-SKEL-06"
e2e_assert_eq "control_4_two_finger_bus" "${C4_OK}" "true" --gate "GATE-SKEL-06"

# ---------------------------------------------------------------------------
# Step 3: Verify potency controls & unit tests (normal mode only)
# ---------------------------------------------------------------------------
if [ -z "${ACTIVE_PLANT}" ]; then
  e2e_step "potency_and_unit_tests" "Verify all four potency/A-A controls fail as specified and run unit tests"

  POTENCY_WRAP="${E2E_WORK_DIR}/check_potency_plant.sh"
  cat > "${POTENCY_WRAP}" <<'SH'
#!/usr/bin/env bash
set -euo pipefail
program="$1"
repo_root="$2"
pname="$3"
out_file="$4"
python3 -I -B "${program}" --repo-root "${repo_root}" --plant "${pname}" > "${out_file}"
verdict="$(jq -r '.verdict' "${out_file}")"
if [ "${verdict}" = "falsifier-holds" ]; then
  printf 'caught plant=%s verdict=%s stale=%s refusal=%s\n' \
    "${pname}" "${verdict}" "$(jq -r '.stale_count' "${out_file}")" "$(jq -r '.refusal_error // "none"' "${out_file}")" >&2
  exit 1
fi
printf 'escaped plant=%s verdict=%s\n' "${pname}" "${verdict}"
exit 0
SH
  chmod +x "${POTENCY_WRAP}"

  for pspec in \
    "omit-bus-influence:GATE-SKEL-06" \
    "hash-only-reuse:GATE-GAUNT-08" \
    "no-memo-aa:GATE-GAUNT-08" \
    "additive-peak-bus:GATE-SKEL-06"; do
    pname="${pspec%%:*}"
    pgate="${pspec#*:}"
    pout="${E2E_WORK_DIR}/potency_${pname}.json"
    e2e_expect_caught "potency_${pname}" --gate "${pgate}" -- \
      /bin/bash "${POTENCY_WRAP}" "${PROGRAM}" "${E2E_REPO_ROOT}" "${pname}" "${pout}"
    p_verdict="$(jq -r '.verdict' "${pout}")"
    e2e_assert_eq "potency_${pname}_verdict_holds" "${p_verdict}" "falsifier-holds" --gate "${pgate}"
    # A failure for a different reason does not demonstrate the planted fault.
    witness="$(jq -r --arg plant "${pname}" '
      .plant == $plant and (
        if $plant == "omit-bus-influence" then
          .stale_count > 0 and .first_stale == {edit_index:25, product:"bud.thermal"}
        elif $plant == "hash-only-reuse" then
          .first_stale.code == "FROB-REF-835" and .first_stale.edit_index == 1
        elif $plant == "no-memo-aa" then
          .stale_count == 0 and (.edits | length) == 64 and
          all(.edits[]; .full_count == 29 and .recomputed == .full_count and .reused == 0)
        elif $plant == "additive-peak-bus" then
          .stale_count > 0 and .first_stale == {edit_index:0, product:"bud.electrical"} and
          .potency_controls.cx_036_additive_peak_prunes_falsely.mutant_feasible == false
        else false end
      )' "${pout}")"
    e2e_assert_eq "potency_${pname}_witness" "${witness}" "true" --gate "${pgate}"
  done

  e2e_cmd --name "unit_tests_pilot_c12" --expect-exit "0" -- \
    python3 -I -B "${UNIT_TESTS}" -v
  e2e_assert_eq "unit_tests_exit_0" "${E2E_LAST_EXIT}" "0" --gate "GATE-SKEL-06"

  # Verify committed receipt in pilots.toml and on disk matches exact run output bytes & digest.
  e2e_cmd --name "receipt_sync_check" --expect-exit "0" -- \
    python3 -I -B "${SYNC_CHECK_PY}" "${PILOTS_TOML}" "${PROTO_HASH}" "${TOOL_HASH}" "${RECEIPT_HASH}" "${RECEIPTS_DIR}" "${RUN_JSON}"
  e2e_assert_eq "receipt_sync_exit_0" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-08"
  RCPT_OUT_OK="0"
  if [ -s "${E2E_LAST_STDOUT}" ] && grep -F "receipt=${RECEIPT_HASH} receipt_bytes=" "${E2E_LAST_STDOUT}" >/dev/null 2>&1; then
    RCPT_OUT_OK="1"
  fi
  e2e_assert_eq "receipt_matches_committed" "${RCPT_OUT_OK}" "1" --gate "GATE-GAUNT-08"
fi

OVERALL_R="$(jq -r '.overall_implied_r_dec' "${RUN_JSON}")"
CLASS_MEANS="$(jq -c '.per_class | map_values(.mean_recomputed)' "${RUN_JSON}")"
printf 'summary pilot=PILOT-C-12 verdict=%s stale=%s overall_r=%s receipt=%s protocol=%s means=%s\n' \
  "${VERDICT}" "${STALE_COUNT}" "${OVERALL_R}" "${RECEIPT_HASH}" "${PROTO_HASH}" "${CLASS_MEANS}"
