#!/usr/bin/env bash
# e2e: bead=N41-REF milestone=M0 labels=delivery,gauntlet,registry gates=GATE-GAUNT-01,GATE-WS-08 seed=0 timeout_s=1200 needs=cpu plants=missing-release-visibility
#
# End-to-end verification of the Delivery refusal vocabulary (bead N41-REF):
#   1. Run `FROB_TEST_SEED=0 cargo test -p frob-conformance --test reasons_delivery`
#      on the clean tree and assert exit 0 (or on a scratch registry root missing
#      `release-visibility` when `e2e_plant "missing-release-visibility"` is active).
#   2. Copy registries into scratch workspace missing `release-visibility` in `reasons.toml`,
#      run `reasons_delivery` through `e2e_expect_caught`, assert exit 101 with `reason=`
#      naming `release-visibility` on the first failure line, and emit an expected `refusal`
#      event (`--reason "removed"`).
#   3. For every Delivery reason in `reasons.toml`, inspect the newest log of its mapped
#      E2E script under the logs root and classify it as `checked` or
#      `pending: <bead> (<milestone>)` (never `pass`); scan `refusal` events across all
#      newest logs for unregistered identifiers (threshold: 0); report provisional names
#      by live ledger status.
#
# Idempotent; offline; bash 3.2 compatible; never deletes any file or directory (COMMON.md 9b).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

e2e_init "delivery_reasons" "N41-REF" "$@"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] delivery_reasons.sh\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"

MANIFEST="${E2E_REPO_ROOT}/Cargo.toml"
TARGET_BASE="${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-n41-ref-${E2E_RUN_ID}"
CARGO_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${TARGET_BASE}/conformance}"
mkdir -p "${CARGO_DIR}"

e2e_gate "GATE-GAUNT-01"
e2e_gate "GATE-WS-08"

_make_scratch_reasons_root() {
  local label="$1"
  local missing_id="$2"
  local dst="${E2E_WORK_DIR}/ws_${label}"
  mkdir -p \
    "${dst}/crates/frob-conformance/registry" \
    "${dst}/crates/frob-conformance/tests" \
    "${dst}/crates/frob-conformance/src" \
    "${dst}/registries" \
    "${dst}/scripts/e2e"
  cp "${E2E_REPO_ROOT}/Cargo.toml" "${dst}/Cargo.toml"
  if [ -f "${E2E_REPO_ROOT}/franken-stack.lock" ]; then
    cp "${E2E_REPO_ROOT}/franken-stack.lock" "${dst}/franken-stack.lock"
  fi
  cp -R "${E2E_REPO_ROOT}/registries/." "${dst}/registries/"
  cp -R "${E2E_REPO_ROOT}/crates/frob-conformance/registry/." "${dst}/crates/frob-conformance/registry/"
  cp -R "${E2E_REPO_ROOT}/crates/frob-conformance/src/." "${dst}/crates/frob-conformance/src/"
  cp -R "${E2E_REPO_ROOT}/crates/frob-conformance/tests/." "${dst}/crates/frob-conformance/tests/"
  cp -R "${E2E_REPO_ROOT}/scripts/e2e/." "${dst}/scripts/e2e/"

  python3 - "${dst}/crates/frob-conformance/registry/reasons.toml" "${missing_id}" <<'PY'
import sys
path, target_id = sys.argv[1], sys.argv[2]
txt = open(path, "r", encoding="utf-8").read()
needle = f'id = "{target_id}"'
parts = txt.split("[[reason]]")
kept = [parts[0]]
removed = 0
for blk in parts[1:]:
    if needle in blk:
        removed += 1
    else:
        kept.append(blk)
if removed != 1:
    sys.stderr.write(f"expected 1 block for {target_id}, found {removed}\n")
    sys.exit(2)
open(path, "w", encoding="utf-8").write("[[reason]]".join(kept))
PY
  printf '%s' "${dst}"
}

_combined_output() {
  if [ -n "${E2E_LAST_STDOUT:-}" ] && [ -f "${E2E_LAST_STDOUT}" ]; then
    cat "${E2E_LAST_STDOUT}"
  fi
  if [ -n "${E2E_LAST_STDERR:-}" ] && [ -f "${E2E_LAST_STDERR}" ]; then
    cat "${E2E_LAST_STDERR}"
  fi
}

if e2e_plant "missing-release-visibility"; then
  e2e_step "clean_delivery_reasons_suite" "Verify active plant missing-release-visibility fails reasons_delivery"
  WS_PLANT="$(_make_scratch_reasons_root "env_plant_missing_vis" "release-visibility")"
  e2e_cmd --name clean_delivery_reasons_test --expect-exit "0,101" -- \
    env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
    FROB_TEST_SEED=0 "FROB_REGISTRY_ROOT=${WS_PLANT}" \
    cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --test reasons_delivery -- \
      every_reason_registered --exact --nocapture
  e2e_assert_eq "clean_delivery_reasons_exit:missing-release-visibility" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-01"
else
  # ---------------------------------------------------------------------------
  # Step 1: Run `FROB_TEST_SEED=0 cargo test -p frob-conformance --test reasons_delivery`
  # ---------------------------------------------------------------------------
  e2e_step "clean_delivery_reasons_suite" "Run frob-conformance --test reasons_delivery on the clean tree"

  e2e_cmd --name clean_delivery_reasons_test -- \
    env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
    FROB_TEST_SEED=0 \
    cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --test reasons_delivery -- --nocapture
  e2e_assert_eq "clean_delivery_reasons_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-01"
  e2e_assert_eq "clean_delivery_reasons_exit_ws08" "${E2E_LAST_EXIT}" "0" --gate "GATE-WS-08"

  # ---------------------------------------------------------------------------
  # Step 2: Plant missing `release-visibility` in scratch `reasons.toml`
  # ---------------------------------------------------------------------------
  e2e_step "plant_missing_release_visibility" "Planted scratch reasons.toml missing release-visibility must exit 101 naming it on line 1"

  WS_MISSING_VIS="$(_make_scratch_reasons_root "missing_release_visibility" "release-visibility")"

  e2e_expect_caught "missing-release-visibility" --gate "GATE-GAUNT-01" -- \
    env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
    FROB_TEST_SEED=0 "FROB_REGISTRY_ROOT=${WS_MISSING_VIS}" \
    cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --test reasons_delivery -- \
      every_reason_registered --exact --nocapture

  e2e_assert_eq "missing_vis_exit_101" "${E2E_LAST_EXIT}" "101" --gate "GATE-GAUNT-01"

  _first_fail_ok="0"
  if _combined_output | python3 -c '
import sys
txt = sys.stdin.read()
for line in txt.splitlines():
    if "reason=" in line:
        sys.exit(0 if "release-visibility" in line else 1)
sys.exit(1)
'; then
    _first_fail_ok="1"
  fi
  e2e_assert_eq "missing_vis_first_failure_line" "${_first_fail_ok}" "1" --gate "GATE-GAUNT-01"

  # Second negative-control gate tag for GATE-WS-08: missing `release-evidence-kind`.
  WS_MISSING_KIND="$(_make_scratch_reasons_root "missing_release_evidence_kind" "release-evidence-kind")"

  e2e_expect_caught "missing-release-evidence-kind" --gate "GATE-WS-08" -- \
    env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
    FROB_TEST_SEED=0 "FROB_REGISTRY_ROOT=${WS_MISSING_KIND}" \
    cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --test reasons_delivery -- \
      every_reason_registered --exact --nocapture

  e2e_assert_eq "missing_kind_exit_101" "${E2E_LAST_EXIT}" "101" --gate "GATE-WS-08"

  _first_fail_kind_ok="0"
  if _combined_output | python3 -c '
import sys
txt = sys.stdin.read()
for line in txt.splitlines():
    if "reason=" in line:
        sys.exit(0 if "release-evidence-kind" in line else 1)
sys.exit(1)
'; then
    _first_fail_kind_ok="1"
  fi
  e2e_assert_eq "missing_kind_first_failure_line" "${_first_fail_kind_ok}" "1" --gate "GATE-WS-08"

  # Emit the expected harness `refusal` event carrying `reason=removed` into this script's log
  # so both `frob-e2e lint` and Step 3 exercise the Delivery refusal-event schema.
  "${FROB_E2E_TOOL}" emit \
    --log "${E2E_LOG_FILE}" \
    --transcript "${E2E_TRANSCRIPT_FILE}" \
    --event refusal \
    --run-id "${E2E_RUN_ID}" \
    --script "${E2E_SCRIPT}" \
    --bead "${E2E_BEAD}" \
    --step "${E2E_CURRENT_STEP}" \
    --seed "${E2E_SEED}" \
    --reason "removed" \
    --pointer "release-visibility" \
    --exit 101 \
    --expected true \
    --message "delivery-reasons: planted scratch reasons.toml missing release-visibility" \
    --repairs "Restore the removed identifier" >/dev/null

  # ---------------------------------------------------------------------------
  # Step 3: Reachability audit (checked vs pending), log refusal scan, and
  #         provisional-name status summary
  # ---------------------------------------------------------------------------
  e2e_step "audit_delivery_reasons_and_logs" "Classify Delivery reasons (checked/pending), scan E2E refusal logs for unknowns, and audit provisional names"

  AUDIT_REPORT="${E2E_WORK_DIR}/delivery_audit.txt"
  LOGS_ROOT="${E2E_REPO_ROOT}/target/e2e-logs"
  if [ -n "${E2E_LOG_FILE:-}" ]; then
    _log_parent="$(dirname "$(dirname "${E2E_LOG_FILE}")")"
    if [ -d "${_log_parent}" ]; then
      LOGS_ROOT="${_log_parent}"
    fi
  fi

  _audit_rc=0
  python3 - \
    "${E2E_REPO_ROOT}/crates/frob-conformance/registry/reasons.toml" \
    "${E2E_REPO_ROOT}/crates/frob-conformance/src/reasons.rs" \
    "${E2E_REPO_ROOT}/registries/refusals.toml" \
    "${E2E_REPO_ROOT}/registries/refusal_allocations.toml" \
    "${LOGS_ROOT}" \
    > "${AUDIT_REPORT}" <<'PY' || _audit_rc=$?
import json, os, re, sys

reasons_path, reasons_rs_path, refusals_path, alloc_path, logs_root = sys.argv[1:6]

reasons_txt = open(reasons_path, "r", encoding="utf-8").read()
registered_reasons = set(re.findall(r'(?m)^id\s*=\s*"([^"]+)"', reasons_txt))

refusals_txt = open(refusals_path, "r", encoding="utf-8").read()
registered_codes = set(re.findall(r'(?m)^code\s*=\s*"(FROB-REF-[1-9]\d{2,3})"', refusals_txt))

reasons_rs_txt = open(reasons_rs_path, "r", encoding="utf-8").read()
# Extract DeliveryReachability entries (owner_bead, milestone, e2e_script) from DELIVERY_REACHABILITY.
reach_block_m = re.search(
    r'pub const DELIVERY_REACHABILITY:\s*&\[DeliveryReachability\]\s*=\s*&\[(.*?)\];',
    reasons_rs_txt,
    re.S,
)
delivery_rows = []
if reach_block_m:
    for m in re.finditer(
        r'DeliveryReachability\s*\{\s*reason:\s*HarnessReason::([A-Za-z0-9_]+),\s*owner_bead:\s*"([^"]+)",\s*milestone:\s*"([^"]+)",\s*planted_case:\s*"([^"]+)",\s*e2e_script:\s*"([^"]+)",\s*\}',
        reach_block_m.group(1),
        re.S,
    ):
        delivery_rows.append(m.groups())

# Parse newest logs under logs_root and collect refusal events + observed reasons.
observed_reasons_by_script = {}
total_events = 0
unknowns = []

if os.path.isdir(logs_root):
    for name in sorted(os.listdir(logs_root)):
        sdir = os.path.join(logs_root, name)
        if not os.path.isdir(sdir):
            continue
        ndjsons = sorted(f for f in os.listdir(sdir) if f.endswith(".ndjson"))
        if not ndjsons:
            continue
        newest = os.path.join(sdir, ndjsons[-1])
        seen_r = set()
        with open(newest, "r", encoding="utf-8", errors="replace") as fh:
            for ln, raw in enumerate(fh, 1):
                s = raw.strip()
                if not s:
                    continue
                try:
                    obj = json.loads(s)
                except Exception:
                    continue
                if obj.get("event") != "refusal":
                    continue
                total_events += 1
                reason = obj.get("reason")
                code = obj.get("code")
                if not reason and not code:
                    unknowns.append(f"{name}:{ln}: refusal missing both reason and code")
                    continue
                if reason:
                    seen_r.add(reason)
                    if reason not in registered_reasons:
                        unknowns.append(f"{name}:{ln}: unknown reason={reason}")
                if code and code not in registered_codes:
                    unknowns.append(f"{name}:{ln}: unknown code={code}")
        observed_reasons_by_script[name] = seen_r

# Classify each Delivery reason as `checked` or `pending: <bead> (<milestone>)`, never `pass`.
checked_count = 0
pending_count = 0
for variant, bead, ms, planted_case, script_name in delivery_rows:
    # Convert PascalCase variant to kebab-case id.
    kebab = re.sub(r'(?<!^)(?=[A-Z0-9])', '-', variant).lower()
    if kebab in observed_reasons_by_script.get(script_name, set()):
        checked_count += 1
        print(f"STATUS:{kebab}=checked")
    else:
        pending_count += 1
        print(f"STATUS:{kebab}=pending: {bead} ({ms})")

# Provisional names by live ledger status.
alloc_txt = open(alloc_path, "r", encoding="utf-8").read() if os.path.isfile(alloc_path) else ""
ledger_status = {}
for blk in alloc_txt.split("[[request]]")[1:]:
    m_req = re.search(r'(?m)^request\s*=\s*"([^"]+)"', blk)
    m_st = re.search(r'(?m)^status\s*=\s*"([^"]+)"', blk)
    if m_req and m_st:
        ledger_status[m_req.group(1)] = m_st.group(1)

baseline = {
    "randomize-no-interval": "requested",
    "prediction-changed-after-freeze": "merged",
    "prediction-after-outcome": "held",
}
prov_counts = {"requested": 0, "held": 0, "assigned": 0, "merged": 0}
for pname, base_st in baseline.items():
    eff = ledger_status.get(pname, base_st)
    prov_counts[eff] = prov_counts.get(eff, 0) + 1
    print(f"PROVISIONAL:{pname}={eff}")

print(f"DELIVERY_REASONS_REGISTERED={len(delivery_rows)}")
print(f"TOTAL_REASONS_REGISTERED={len(registered_reasons)}")
print(f"DELIVERY_REASONS_CHECKED={checked_count}")
print(f"DELIVERY_REASONS_PENDING={pending_count}")
print(f"REFUSAL_EVENTS_SCANNED={total_events}")
print(f"UNKNOWNS_FOUND={len(unknowns)}")
print(f"PROV_PENDING={prov_counts['requested'] + prov_counts['held']}")
print(f"PROV_RESOLVED={prov_counts['assigned'] + prov_counts['merged']}")
for u in unknowns:
    print(f"UNKNOWN:{u}")
PY

  e2e_assert_eq "audit_script_exit" "${_audit_rc}" "0" --gate "GATE-GAUNT-01"

  DELIVERY_REASONS_REGISTERED="$(awk -F= '/^DELIVERY_REASONS_REGISTERED=/{print $2}' "${AUDIT_REPORT}")"
  TOTAL_REASONS_REGISTERED="$(awk -F= '/^TOTAL_REASONS_REGISTERED=/{print $2}' "${AUDIT_REPORT}")"
  DELIVERY_REASONS_CHECKED="$(awk -F= '/^DELIVERY_REASONS_CHECKED=/{print $2}' "${AUDIT_REPORT}")"
  DELIVERY_REASONS_PENDING="$(awk -F= '/^DELIVERY_REASONS_PENDING=/{print $2}' "${AUDIT_REPORT}")"
  REFUSAL_EVENTS_SCANNED="$(awk -F= '/^REFUSAL_EVENTS_SCANNED=/{print $2}' "${AUDIT_REPORT}")"
  UNKNOWNS_FOUND="$(awk -F= '/^UNKNOWNS_FOUND=/{print $2}' "${AUDIT_REPORT}")"
  PROV_PENDING="$(awk -F= '/^PROV_PENDING=/{print $2}' "${AUDIT_REPORT}")"
  PROV_RESOLVED="$(awk -F= '/^PROV_RESOLVED=/{print $2}' "${AUDIT_REPORT}")"

  e2e_assert_eq "delivery_reasons_count_71" "${DELIVERY_REASONS_REGISTERED}" "71" --gate "GATE-GAUNT-01"
  e2e_metric "delivery_reasons_registered" "${DELIVERY_REASONS_REGISTERED}" "reasons" --observe
  e2e_metric "total_reasons_registered" "${TOTAL_REASONS_REGISTERED}" "reasons" --observe
  e2e_metric "delivery_reasons_reached" "${DELIVERY_REASONS_CHECKED}" "reasons" --observe
  e2e_metric "delivery_reasons_pending" "${DELIVERY_REASONS_PENDING}" "reasons" --observe
  e2e_metric "refusal_events_scanned" "${REFUSAL_EVENTS_SCANNED}" "events" --observe
  e2e_metric "provisional_names_pending" "${PROV_PENDING}" "names" --observe
  e2e_metric "provisional_names_resolved" "${PROV_RESOLVED}" "names" --observe
  e2e_metric "unknown_reasons_or_codes" "${UNKNOWNS_FOUND}" "unknowns" "==" "0" --gate "GATE-GAUNT-01"
  e2e_assert_eq "zero_unknown_reasons_or_codes_ws08" "${UNKNOWNS_FOUND}" "0" --gate "GATE-WS-08"
fi
