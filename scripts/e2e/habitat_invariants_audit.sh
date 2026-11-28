#!/usr/bin/env bash
# e2e: bead=N19c-27 milestone=M2 labels=e2e,frob-scene,habitat,m2,registry,solid,test seed=0 timeout_s=1200 needs=cpu plants=nonexistent-test
#
# End-to-end verification of the Habitat invariant and proof-obligation ledger
# (registries/invariants.toml section habitat, bead N19c-27):
#   1. Run `cargo test -p frob-conformance --test habitat_invariants` on the clean
#      register (or on a `# synthetic` planted copy pointing INV-HAB-01 at a
#      non-existent test when `e2e_plant "nonexistent-test"` is active).
#   2. Run `registry_report invariants --section habitat --json` and emit one
#      assert per row (17 rows) with identifier, verification kind, class,
#      pending/downgrade flags, and registry digest, plus summary metrics.
#   3. Through `e2e_expect_caught`, run `FROB_INVARIANTS_FILE=<scratch copy>
#      cargo test -p frob-conformance --test habitat_invariants -- habitat_invariants_bound`
#      on a `# synthetic` copy with INV-HAB-01 bound to `no_such_habitat_test`
#      and assert non-zero exit naming INV-HAB-01 and `no_such_habitat_test`.
#
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (COMMON.md 9b).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

e2e_init "habitat_invariants_audit" "N19c-27" "$@"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] habitat_invariants_audit.sh\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"

MANIFEST="${E2E_REPO_ROOT}/Cargo.toml"
COMMITTED_REG="${E2E_REPO_ROOT}/registries/invariants.toml"
TARGET_BASE="${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-n19c-27-${E2E_RUN_ID}"
mkdir -p "${TARGET_BASE}"

_combined_output() {
  if [ -n "${E2E_LAST_STDOUT:-}" ] && [ -f "${E2E_LAST_STDOUT}" ]; then
    cat "${E2E_LAST_STDOUT}"
  fi
  if [ -n "${E2E_LAST_STDERR:-}" ] && [ -f "${E2E_LAST_STDERR}" ]; then
    cat "${E2E_LAST_STDERR}"
  fi
}

_write_planted_nonexistent_test() {
  local dst="$1"
  python3 - "${COMMITTED_REG}" "${dst}" <<'PY'
import sys, tomllib
from pathlib import Path

raw = Path(sys.argv[1]).read_text(encoding="utf-8")
marker = "\n[[habitat]]\n"
parts = raw.split(marker)
if len(parts) < 2:
    raise SystemExit("no [[habitat]] blocks found in registries/invariants.toml")

found = False
for idx in range(1, len(parts)):
    block = parts[idx]
    if 'id = "INV-HAB-01"' in block:
        old_test = 'test = ["pack_has_no_mutators", "identity_changes_on_any_byte"]'
        old_status = 'status = "pending"'
        if old_test not in block or old_status not in block:
            raise SystemExit("expected test/status lines missing inside INV-HAB-01 block")
        block = block.replace(old_test, 'test = ["no_such_habitat_test"]', 1)
        block = block.replace(old_status, 'status = "bound"', 1)
        parts[idx] = block
        found = True
        break

if not found:
    raise SystemExit("INV-HAB-01 [[habitat]] block not found in registries/invariants.toml")

out_text = "# synthetic\n" + marker.join(parts)
out_path = Path(sys.argv[2])
out_path.write_text(out_text, encoding="utf-8")

# Post-write verification so a no-op plant fails loudly instead of silently.
parsed = tomllib.loads(out_path.read_text(encoding="utf-8"))
rows = [r for r in parsed.get("habitat", []) if r.get("id") == "INV-HAB-01"]
if len(rows) != 1 or rows[0].get("status") != "bound" or rows[0].get("test") != ["no_such_habitat_test"]:
    raise SystemExit(f"post-write plant check failed for INV-HAB-01: {rows!r}")
PY
}

# ---------------------------------------------------------------------------
# Step 1: Run `cargo test -p frob-conformance --test habitat_invariants`
# ---------------------------------------------------------------------------
e2e_step "habitat_invariants_unit_and_audit" "Run habitat_invariants unit tests and binding audit"

SUBJECT_REG="${COMMITTED_REG}"
if e2e_plant "nonexistent-test"; then
  SUBJECT_REG="${E2E_WORK_DIR}/plant_subject_nonexistent_test.toml"
  _write_planted_nonexistent_test "${SUBJECT_REG}"
fi

e2e_cmd --name "cargo_test_habitat_invariants" --expect-exit "0,101" -- \
  env "CARGO_TARGET_DIR=${TARGET_BASE}/conformance" "CARGO_BUILD_BUILD_DIR=${TARGET_BASE}/conformance" \
  "FROB_INVARIANTS_FILE=${SUBJECT_REG}" \
  cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --test habitat_invariants
e2e_assert_eq "habitat_invariants_exit:nonexistent-test" "${E2E_LAST_EXIT}" "0"

# ---------------------------------------------------------------------------
# Step 2: Emit per-row audit assertions and metrics from real register
# ---------------------------------------------------------------------------
e2e_step "per_row_audit_report" "Run registry_report invariants --section habitat --json and assert all 17 rows"

e2e_cmd --name "registry_report_invariants_habitat" -- \
  env "CARGO_TARGET_DIR=${TARGET_BASE}/conformance" "CARGO_BUILD_BUILD_DIR=${TARGET_BASE}/conformance" \
  cargo run --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --example registry_report -- \
    invariants --section habitat --registry "${COMMITTED_REG}" --repo-root "${E2E_REPO_ROOT}" --json
e2e_assert_eq "registry_report_invariants_exit" "${E2E_LAST_EXIT}" "0"

REPORT_JSON="${E2E_LAST_STDOUT}"
e2e_assert_json "report_ok" "/ok" "true"
e2e_assert_json "report_schema" "/schema" "frob.invariants/1"
e2e_assert_json "report_total" "/counts/total" "17"
e2e_assert_json "report_bound" "/counts/bound" "0"
e2e_assert_json "report_pending" "/counts/pending" "17"
e2e_assert_json "report_downgraded" "/counts/downgraded" "0"
e2e_assert_json "report_failed" "/counts/failed" "0"

REG_DIGEST="$(e2e_get --file "${REPORT_JSON}" /registry_digest)"
ROW_SUMMARY_TSV="${E2E_WORK_DIR}/habitat_rows.tsv"
python3 - "${REPORT_JSON}" "${ROW_SUMMARY_TSV}" <<'PY'
import json, sys
from pathlib import Path
doc = json.loads(Path(sys.argv[1]).read_text(encoding="utf-8"))
lines = []
for r in doc["rows"]:
    ver = ",".join(r["verification"])
    obs = f"class={r['class']};verification={ver};pending={str(r['pending']).lower()};downgrade={r['downgrade']};passed={str(r['passed']).lower()};digest={doc['registry_digest'][:16]}"
    exp = f"class={r['class']};verification={ver};pending={str(r['pending']).lower()};downgrade=none;passed=true;digest={doc['registry_digest'][:16]}"
    lines.append(f"{r['id']}\t{obs}\t{exp}")
Path(sys.argv[2]).write_text("\n".join(lines) + "\n", encoding="utf-8")
PY

while IFS=$'\t' read -r row_id row_obs row_exp; do
  [ -n "${row_id}" ] || continue
  e2e_assert_eq "row:${row_id}" "${row_obs}" "${row_exp}"
done < "${ROW_SUMMARY_TSV}"

e2e_metric "habitat_rows_total" "17" "count" "==" "17"
e2e_metric "habitat_rows_bound" "0" "count" --observe
e2e_metric "habitat_rows_pending" "17" "count" --observe
e2e_metric "habitat_rows_downgraded" "0" "count" --observe
e2e_metric "habitat_rows_failed" "0" "count" --observe
e2e_assert_eq "registry_digest_nonempty" "$([ -n "${REG_DIGEST}" ] && echo present || echo empty)" "present"

# ---------------------------------------------------------------------------
# Step 3: Planted negative control via FROB_INVARIANTS_FILE (nonexistent test)
# ---------------------------------------------------------------------------
e2e_step "planted_nonexistent_test" "Assert habitat_invariants_bound refuses a row bound to no_such_habitat_test"

PLANT_REG="${E2E_WORK_DIR}/ctrl_nonexistent_test.toml"
_write_planted_nonexistent_test "${PLANT_REG}"

e2e_expect_caught "plant_nonexistent_test_refusal" -- \
  env "CARGO_TARGET_DIR=${TARGET_BASE}/conformance" "CARGO_BUILD_BUILD_DIR=${TARGET_BASE}/conformance" \
  "FROB_INVARIANTS_FILE=${PLANT_REG}" \
  cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --test habitat_invariants -- \
    habitat_invariants_bound --exact --nocapture

_caught="0"
if [ "${E2E_LAST_EXIT}" = "101" ] \
  && _combined_output | grep -F "INV-HAB-01" >/dev/null \
  && _combined_output | grep -F "no_such_habitat_test" >/dev/null; then
  _caught="1"
fi
e2e_assert_eq "planted_nonexistent_test_caught" "${_caught}" "1"
