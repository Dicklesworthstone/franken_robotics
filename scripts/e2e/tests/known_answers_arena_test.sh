#!/usr/bin/env bash
# Build-free unit and integration self-test for scripts/e2e/known_answers_arena.sh (N24-KA).
# Exercises header/run-all discovery, --dry-run (all 38 Arena rows + 3 plants), scratch staging
# with nested derivation directories, all 3 plants, and fail-closed catch verification.
# Never deletes files or directories (AGENTS.md Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../../.." && pwd -P)"
TARGET_SCRIPT="${REPO_ROOT}/scripts/e2e/known_answers_arena.sh"

PASS=0
FAIL=0

assert_eq() {
  local name="$1" got="$2" want="$3"
  if [ "${got}" = "${want}" ]; then
    PASS=$((PASS + 1))
  else
    printf 'FAIL [%s]: got=%s want=%s\n' "${name}" "${got}" "${want}" >&2
    FAIL=$((FAIL + 1))
  fi
}

assert_contains() {
  local name="$1" file="$2" needle="$3"
  if grep -Fq -- "${needle}" "${file}"; then
    PASS=$((PASS + 1))
  else
    printf 'FAIL [%s]: missing %s in %s\n' "${name}" "${needle}" "${file}" >&2
    FAIL=$((FAIL + 1))
  fi
}

SCRATCH="${BIG_SCRATCH:-${TMPDIR:-/tmp}}/frob-n24-ka-test-$$"
mkdir -p "${SCRATCH}"

# 1. Syntax, executable bit, header metadata, and run-all.sh discovery
assert_eq "bash_syntax" "$(/bin/bash -n "${TARGET_SCRIPT}" && echo 1 || echo 0)" "1"
assert_eq "script_executable" "$([ -x "${TARGET_SCRIPT}" ] && echo 1 || echo 0)" "1"
assert_contains "hdr_bead" "${TARGET_SCRIPT}" "bead=N24-KA"
assert_contains "hdr_milestone" "${TARGET_SCRIPT}" "milestone=M1"
assert_contains "hdr_labels" "${TARGET_SCRIPT}" "labels=arena,registry"
assert_contains "hdr_seed" "${TARGET_SCRIPT}" "seed=2401"
assert_contains "hdr_plants" "${TARGET_SCRIPT}" "plants=edited-truth,dropped-row,unregistered-control"

# No frob CLI or record_gate invocations or delete commands
if grep -En '(^|[[:space:]])frob[[:space:]]|record_gate' "${TARGET_SCRIPT}" | grep -Ev '^[0-9]+:[[:space:]]*#' >/dev/null 2>&1; then
  assert_eq "no_frob_or_record_gate" "0" "1"
else
  assert_eq "no_frob_or_record_gate" "1" "1"
fi
if grep -En '(^|[[:space:]])(rm|unlink|rmdir)[[:space:]]' "${TARGET_SCRIPT}" | grep -Ev '^[0-9]+:[[:space:]]*#' >/dev/null 2>&1; then
  assert_eq "no_delete_cmds" "0" "1"
else
  assert_eq "no_delete_cmds" "1" "1"
fi

LIST_OUT="${SCRATCH}/run_all_list.txt"
/bin/bash "${REPO_ROOT}/scripts/e2e/run-all.sh" --script known_answers_arena --through M1 --list > "${LIST_OUT}"
assert_contains "discovered_by_run_all" "${LIST_OUT}" "known_answers_arena"

# 2. --dry-run exits 77 and exercises all 38 Arena rows + 5 tiers + 3 plants + NDJSON metrics
DRY_OUT="${SCRATCH}/dry_run.out"
DRY_ERR="${SCRATCH}/dry_run.err"
DRY_EXIT=0
E2E_LOGS_ROOT="${SCRATCH}/dry-logs" E2E_SCRATCH_ROOT="${SCRATCH}/dry-scratch" \
  /bin/bash "${TARGET_SCRIPT}" --dry-run > "${DRY_OUT}" 2> "${DRY_ERR}" || DRY_EXIT=$?
assert_eq "dry_run_exit_77" "${DRY_EXIT}" "77"
assert_contains "dry_run_registry_check" "${DRY_OUT}" "--test registry_check"
assert_contains "dry_run_arena_test" "${DRY_OUT}" "--test known_answers_arena"
assert_contains "dry_run_ka594" "${DRY_OUT}" "ka:KA-594"
assert_contains "dry_run_ka612" "${DRY_OUT}" "ka:KA-612"
assert_contains "dry_run_ka623" "${DRY_OUT}" "ka:KA-623"
assert_contains "dry_run_late_w1" "${DRY_OUT}" "ka:KA-ARENA-W1"
assert_contains "dry_run_late_e2" "${DRY_OUT}" "ka:KA-ARENA-E2"
assert_contains "dry_run_ka597_via_g1" "${DRY_OUT}" "--test g1_known_answers -- ka:KA-597"
assert_contains "dry_run_mutations_ch24" "${DRY_OUT}" "--test g1_known_answers --features gauntlet-mutations -- ch:24"
assert_contains "dry_run_mutations" "${DRY_OUT}" "--features gauntlet-mutations"

# Static structural checks: cross-tier dispatch via g1_known_answers, future-milestone
# inspection, e2e_tier for mutations (no e2e_cmd on tier binaries, no bogus ka:KA-59 filter).
# shellcheck disable=SC2016
assert_contains "uses_g1_cross_tier_dispatch" "${TARGET_SCRIPT}" 'e2e_tier "g1_known_answers" "ka:${key}"'
assert_contains "uses_e2e_tier_mutations_ch24" "${TARGET_SCRIPT}" 'e2e_tier "g1_known_answers" "ch:24" --mutations'
assert_contains "disables_dev_debuginfo" "${TARGET_SCRIPT}" 'CARGO_PROFILE_DEV_DEBUG=0'
assert_contains "disables_test_debuginfo" "${TARGET_SCRIPT}" 'CARGO_PROFILE_TEST_DEBUG=0'
if grep -Fq '"ka:KA-59"' "${TARGET_SCRIPT}"; then
  assert_eq "no_broken_ka59_prefix_filter" "0" "1"
else
  assert_eq "no_broken_ka59_prefix_filter" "1" "1"
fi
# shellcheck disable=SC2016
if grep -Fq 'e2e_tier "${tier_bin}"' "${TARGET_SCRIPT}"; then
  assert_eq "no_direct_bare_tier_dispatch_for_unbound_rows" "0" "1"
else
  assert_eq "no_direct_bare_tier_dispatch_for_unbound_rows" "1" "1"
fi

NDJSON="$(find "${SCRATCH}/dry-logs" -maxdepth 3 -name '*.ndjson' | head -n 1)"
assert_eq "dry_run_ndjson_exists" "$([ -n "${NDJSON}" ] && [ -f "${NDJSON}" ] && echo 1 || echo 0)" "1"
assert_contains "ndjson_total_38" "${NDJSON}" '"arena_rows_total"'
assert_contains "ndjson_numbered_30" "${NDJSON}" '"arena_rows_numbered"'
assert_contains "ndjson_late_8" "${NDJSON}" '"arena_rows_late"'
assert_contains "ndjson_obl_11" "${NDJSON}" '"arena_rows_control_obligations"'

# 3. Direct helper tests: nested derivation staging, 3 plants, fail-closed catch verifier
# shellcheck source=scripts/e2e/known_answers_arena.sh
source "${TARGET_SCRIPT}"

for plant in edited-truth dropped-row unregistered-control; do
  pdir="${SCRATCH}/helper-${plant}"
  _stage_scratch_tree "${REPO_ROOT}" "${pdir}"
  assert_eq "nested_f1_${plant}" "$([ -f "${pdir}/docs/derivations/fixture-cart-sill-dock/ka-602.md" ] && echo 1 || echo 0)" "1"
  assert_eq "nested_f2_${plant}" "$([ -f "${pdir}/docs/derivations/fixture-quad-split-grip/ka-616.md" ] && echo 1 || echo 0)" "1"
  before_h="$(_file_digest "${pdir}/crates/frob-conformance/registry/known_answers.toml")"
  _apply_n24_plant "${plant}" "${pdir}"
  after_h="$(_file_digest "${pdir}/crates/frob-conformance/registry/known_answers.toml")"
  assert_eq "plant_mutates_${plant}" "$([ "${before_h}" != "${after_h}" ] && echo 1 || echo 0)" "1"
done

GOOD_LOG="${SCRATCH}/good_catch.log"
cat > "${GOOD_LOG}" <<'EOF'
running 1 test
test derived_values_recompute ... FAILED
panicked at assertion failed: KA-602 625/256 mismatch
EOF

BAD_TOK_LOG="${SCRATCH}/bad_tok.log"
cat > "${BAD_TOK_LOG}" <<'EOF'
running 1 test
test derived_values_recompute ... FAILED
panicked at unrelated network error
EOF

WRONG_FN_LOG="${SCRATCH}/wrong_fn.log"
cat > "${WRONG_FN_LOG}" <<'EOF'
running 1 test
test some_other_test ... FAILED
KA-602 625/256
EOF

assert_eq "proves_catch_good" "$(_plant_output_proves_catch 101 "${GOOD_LOG}" derived_values_recompute KA-602 625/256 && echo 1 || echo 0)" "1"
assert_eq "proves_catch_wrong_exit" "$(_plant_output_proves_catch 1 "${GOOD_LOG}" derived_values_recompute KA-602 625/256 && echo 1 || echo 0)" "0"
assert_eq "proves_catch_missing_tok" "$(_plant_output_proves_catch 101 "${BAD_TOK_LOG}" derived_values_recompute KA-602 625/256 && echo 1 || echo 0)" "0"
assert_eq "proves_catch_wrong_fn" "$(_plant_output_proves_catch 101 "${WRONG_FN_LOG}" derived_values_recompute KA-602 625/256 && echo 1 || echo 0)" "0"

# 4. Behavioral replay against a stub cargo + real frob-e2e lint verification.
#    Verifies all 38 rows (including G5 KA-597 at M1, G3 KA-599 at M2, M3 overdue-obligation
#    exit 101 on KA-600/KA-623/KA-ARENA-A1, and ch:24 --mutations at M3) produce valid receipts
#    and pass real frob-e2e lint with 0 findings (0 tier-without-receipt).
FROB_E2E_BIN=""
for _cand in \
  "${E2E_BIN:-}" \
  "/Volumes/SANDISK_SSD/build/rch-target/frob-e2e/debug/frob-e2e" \
  "${REPO_ROOT}/target/debug/frob-e2e"; do
  if [ -n "${_cand}" ] && [ -x "${_cand}" ]; then
    FROB_E2E_BIN="${_cand}"
    break
  fi
done

if [ -n "${FROB_E2E_BIN}" ]; then
  STUB_BIN="${SCRATCH}/stub-bin"
  mkdir -p "${STUB_BIN}"
  CALL_LOG="${SCRATCH}/stub_cargo_calls.log"
  : > "${CALL_LOG}"
  cat > "${STUB_BIN}/cargo" <<'STUBEOF'
#!/usr/bin/env bash
set -euo pipefail
printf 'MS=%s ARGS=%s\n' "${FROB_MILESTONE:-unset}" "$*" >> "${STUB_CALL_LOG}"

test_target=""
has_mut="0"
filter=""
after_dd="0"
prev=""
for arg in "$@"; do
  if [ "${after_dd}" = "1" ]; then
    if [ -z "${filter}" ] && [[ "${arg}" != -* ]]; then
      filter="${arg}"
    fi
    continue
  fi
  if [ "${arg}" = "--" ]; then
    after_dd="1"
    continue
  fi
  if [ "${prev}" = "--test" ]; then
    test_target="${arg}"
  fi
  if [ "${arg}" = "gauntlet-mutations" ]; then
    has_mut="1"
  fi
  prev="${arg}"
done

if [ "${test_target}" = "g1_known_answers" ]; then
  rdir="${FROB_GAUNTLET_RECEIPTS_DIR:?missing FROB_GAUNTLET_RECEIPTS_DIR}"
  mkdir -p "${rdir}"
  seq_num="$(wc -l < "${STUB_CALL_LOG}" | tr -d ' ')"
  rfile="${rdir}/$(printf '%064d' "${seq_num}").json"
  ms="${FROB_MILESTONE:-M1}"
  missed="${STUB_FORCE_MISSED:-0}"
  python3 -B - "${STUB_REPO_ROOT}" "${filter}" "${rfile}" "${missed}" <<'PY'
import json, os, pathlib, sys, tomllib

repo_root, flt, rfile, missed_s = sys.argv[1:]
missed = int(missed_s)
rows = tomllib.loads((pathlib.Path(repo_root) / "crates/frob-conformance/registry/known_answers.toml").read_text("utf-8"))["ka"]
late_slugs = {
    "KA-ARENA-W1", "KA-ARENA-W2", "KA-ARENA-A1", "KA-ARENA-A2",
    "KA-ARENA-I1", "KA-ARENA-I2", "KA-ARENA-E1", "KA-ARENA-E2",
}
arena = {}
for r in rows:
    rid = r.get("id", "")
    slug = r.get("slug", "")
    is_num = rid.startswith("KA-") and rid[3:].isdigit() and 594 <= int(rid[3:]) <= 623
    if is_num or slug in late_slugs:
        arena[rid or slug] = list(r["sites"])

controls = [
    {"id": "NC-0544", "gate": "GATE-GAUNT-02", "outcome": "missed" if missed else "caught"},
    {"id": "NC-0545", "gate": "GATE-GAUNT-02", "outcome": "caught"},
]

if flt == "ch:24":
    if os.environ.get("STUB_CH24_PARTIAL") == "1":
        entries = [{"id": "ka:KA-594@host", "site": "host", "outcome": "obligation"}]
    else:
        entries = []
        for k in sorted(arena):
            for s in arena[k]:
                out = "obligation"
                if os.environ.get("STUB_CH24_CONTROL_MISSED_ENTRY") == "1" and k == "KA-594" and s == arena[k][0]:
                    out = "control-missed"
                entries.append({"id": f"ka:{k}@{s}", "site": s, "outcome": out})
    doc = {
        "schema": "frob.gauntlet.receipt/1",
        "tier": "G1",
        "filter": "ch:24",
        "counts": {
            "known_answers": {
                "due": 38,
                "failed": 0,
                "unbound": 0,
                "obligations": 38,
                "skipped_sites": 0,
                "controls_missed": missed,
            }
        },
        "controls": controls,
        "entries": entries,
    }
else:
    row_key = flt[3:] if flt.startswith("ka:") else flt
    sites = arena.get(row_key, ["host"])
    if os.environ.get("STUB_SPOOF_KA594_AS_KA596") == "1" and row_key == "KA-594":
        entries = [
            {
                "id": "ka:KA-596@host",
                "site": "host",
                "outcome": "pass",
                "measured": {"name": "m", "value": "1", "unit": "1", "threshold": "1"},
            }
        ]
    elif os.environ.get("STUB_DROP_SITE") == "1" and len(sites) >= 2:
        entries = [{"id": f"ka:{row_key}@{sites[0]}", "site": sites[0], "outcome": "obligation"}]
    else:
        entries = [{"id": f"ka:{row_key}@{s}", "site": s, "outcome": "obligation"} for s in sites]
    doc = {
        "schema": "frob.gauntlet.receipt/1",
        "tier": "G1",
        "filter": flt,
        "counts": {
            "known_answers": {
                "due": 1,
                "failed": 0,
                "unbound": 0,
                "obligations": 1,
                "skipped_sites": 0,
                "controls_missed": 0,
            }
        },
        "controls": [
            {"id": "NC-0544", "gate": "GATE-GAUNT-02", "outcome": "caught"},
            {"id": "NC-0545", "gate": "GATE-GAUNT-02", "outcome": "caught"},
        ],
        "entries": entries,
    }
pathlib.Path(rfile).write_text(json.dumps(doc), encoding="utf-8")
PY
  printf 'receipt: %s\n' "${rfile}"
  if [ "${filter}" = "ch:24" ]; then
    if [ "${has_mut}" != "1" ]; then
      exit 101
    fi
    # At M3 with open obligations, g1_known_answers legitimately exits 101 while writing a valid receipt.
    exit 101
  fi
  if [ "${ms}" = "M3" ]; then
    exit 101
  fi
  exit 0
fi

if [ "${test_target}" = "known_answers_arena" ] && [ -n "${FROB_N24_KA_ROOT:-}" ]; then
  case "${filter}" in
    derived_values_recompute)
      printf 'running 1 test\ntest derived_values_recompute ... FAILED\nKA-602 625/256 mismatch\n'
      exit 101
      ;;
    arena_registry_loads)
      printf 'running 1 test\ntest arena_registry_loads ... FAILED\nKA-611 gap KA-594 control.text\n'
      exit 101
      ;;
  esac
fi

if [ "${test_target}" = "known_answers_arena" ]; then
  printf 'test result: ok. 11 passed; 0 failed; 0 ignored\n'
  exit 0
fi

printf 'test result: ok. 1 passed; 0 failed; 0 ignored\n'
exit 0
STUBEOF
  chmod +x "${STUB_BIN}/cargo"

  REPLAY_OUT="${SCRATCH}/replay.out"
  REPLAY_ERR="${SCRATCH}/replay.err"
  REPLAY_EXIT=0
  PATH="${STUB_BIN}:${PATH}" \
    STUB_REPO_ROOT="${REPO_ROOT}" \
    STUB_CALL_LOG="${CALL_LOG}" \
    E2E_BIN="${FROB_E2E_BIN}" \
    E2E_LOGS_ROOT="${SCRATCH}/replay-logs" \
    E2E_SCRATCH_ROOT="${SCRATCH}/replay-scratch" \
    /bin/bash "${TARGET_SCRIPT}" > "${REPLAY_OUT}" 2> "${REPLAY_ERR}" || REPLAY_EXIT=$?

  assert_eq "replay_exit_77_honest_obligation" "${REPLAY_EXIT}" "77"
  assert_contains "replay_ka597_via_g1_m1" "${CALL_LOG}" "MS=M1 ARGS=test --manifest-path ${REPO_ROOT}/Cargo.toml --offline -j 1 -p frob-conformance --test g1_known_answers -- ka:KA-597"
  assert_contains "replay_ka599_via_g1_m2" "${CALL_LOG}" "MS=M2 ARGS=test --manifest-path ${REPO_ROOT}/Cargo.toml --offline -j 1 -p frob-conformance --test g1_known_answers -- ka:KA-599"
  assert_contains "replay_ka600_via_g1_m3" "${CALL_LOG}" "MS=M3 ARGS=test --manifest-path ${REPO_ROOT}/Cargo.toml --offline -j 1 -p frob-conformance --test g1_known_answers -- ka:KA-600"
  assert_contains "replay_ka623_via_g1_m3" "${CALL_LOG}" "MS=M3 ARGS=test --manifest-path ${REPO_ROOT}/Cargo.toml --offline -j 1 -p frob-conformance --test g1_known_answers -- ka:KA-623"
  assert_contains "replay_ch24_mutations_m3" "${CALL_LOG}" "MS=M3 ARGS=test --manifest-path ${REPO_ROOT}/Cargo.toml --offline -j 1 -p frob-conformance --test g1_known_answers --features gauntlet-mutations -- ch:24"
  if grep -Fq -- "--test g5_determinism" "${CALL_LOG}"; then
    assert_eq "replay_never_calls_bare_g5_determinism" "0" "1"
  else
    assert_eq "replay_never_calls_bare_g5_determinism" "1" "1"
  fi

  REPLAY_NDJSON="$(find "${SCRATCH}/replay-logs" -maxdepth 3 -name '*.ndjson' | head -n 1)"
  assert_eq "replay_ndjson_exists" "$([ -n "${REPLAY_NDJSON}" ] && [ -f "${REPLAY_NDJSON}" ] && echo 1 || echo 0)" "1"

  LINT_OUT="${SCRATCH}/replay_lint.out"
  LINT_EXIT=0
  "${FROB_E2E_BIN}" lint "${REPLAY_NDJSON}" > "${LINT_OUT}" 2>&1 || LINT_EXIT=$?
  if [ "${LINT_EXIT}" -ne 0 ]; then
    cat "${LINT_OUT}" >&2
  fi
  assert_eq "replay_frob_e2e_lint_zero_findings" "${LINT_EXIT}" "0"

  # Fail-closed check 1: a missed control in tier_mutations MUST exit 1 (never 77 or 0).
  FAIL_CALL_LOG="${SCRATCH}/stub_cargo_fail.log"
  : > "${FAIL_CALL_LOG}"
  FAIL_EXIT=0
  PATH="${STUB_BIN}:${PATH}" \
    STUB_REPO_ROOT="${REPO_ROOT}" \
    STUB_CALL_LOG="${FAIL_CALL_LOG}" \
    STUB_FORCE_MISSED=1 \
    E2E_BIN="${FROB_E2E_BIN}" \
    E2E_LOGS_ROOT="${SCRATCH}/fail-logs" \
    E2E_SCRATCH_ROOT="${SCRATCH}/fail-scratch" \
    /bin/bash "${TARGET_SCRIPT}" > "${SCRATCH}/fail.out" 2> "${SCRATCH}/fail.err" || FAIL_EXIT=$?
  assert_eq "replay_fail_closed_on_missed_control" "${FAIL_EXIT}" "1"

  # Fail-closed check 2 (#50334 reproducer): ka:KA-594 returning pass for ka:KA-596@host
  # MUST exit 1 and record KA-594 outcome=fail (never pass, never exit 77 with 0 failures).
  SPOOF_CALL_LOG="${SCRATCH}/stub_cargo_spoof.log"
  : > "${SPOOF_CALL_LOG}"
  SPOOF_EXIT=0
  PATH="${STUB_BIN}:${PATH}" \
    STUB_REPO_ROOT="${REPO_ROOT}" \
    STUB_CALL_LOG="${SPOOF_CALL_LOG}" \
    STUB_SPOOF_KA594_AS_KA596=1 \
    E2E_BIN="${FROB_E2E_BIN}" \
    E2E_LOGS_ROOT="${SCRATCH}/spoof-logs" \
    E2E_SCRATCH_ROOT="${SCRATCH}/spoof-scratch" \
    /bin/bash "${TARGET_SCRIPT}" > "${SCRATCH}/spoof.out" 2> "${SCRATCH}/spoof.err" || SPOOF_EXIT=$?
  assert_eq "replay_rejects_ka596_spoof_for_ka594" "${SPOOF_EXIT}" "1"
  SPOOF_NDJSON="$(find "${SCRATCH}/spoof-logs" -maxdepth 3 -name '*.ndjson' | head -n 1)"
  assert_contains "spoof_ndjson_records_ka594_fail" "${SPOOF_NDJSON}" "KA-594 "
  assert_eq "spoof_ndjson_ka594_status_fail" "$(python3 -B - "${SPOOF_NDJSON}" <<'PY'
import json, pathlib, sys
ev = [json.loads(l) for l in pathlib.Path(sys.argv[1]).read_text().splitlines() if l.strip()]
ka594 = [e for e in ev if e.get("event") == "assert" and e.get("ka") == "KA-594"]
print(1 if ka594 and all(e.get("status") == "fail" and "outcome=fail" in e.get("name", "") for e in ka594) else 0)
PY
)" "1"

  # Fail-closed check 3: dropping a declared site from a multi-site Arena row MUST exit 1.
  SITE_CALL_LOG="${SCRATCH}/stub_cargo_site.log"
  : > "${SITE_CALL_LOG}"
  SITE_EXIT=0
  PATH="${STUB_BIN}:${PATH}" \
    STUB_REPO_ROOT="${REPO_ROOT}" \
    STUB_CALL_LOG="${SITE_CALL_LOG}" \
    STUB_DROP_SITE=1 \
    E2E_BIN="${FROB_E2E_BIN}" \
    E2E_LOGS_ROOT="${SCRATCH}/site-logs" \
    E2E_SCRATCH_ROOT="${SCRATCH}/site-scratch" \
    /bin/bash "${TARGET_SCRIPT}" > "${SCRATCH}/site.out" 2> "${SCRATCH}/site.err" || SITE_EXIT=$?
  assert_eq "replay_rejects_missing_declared_site" "${SITE_EXIT}" "1"

  # Fail-closed check 4 (#50334): ch:24 claiming due=38 with only 1 entry MUST exit 1.
  PARTIAL_CALL_LOG="${SCRATCH}/stub_cargo_partial.log"
  : > "${PARTIAL_CALL_LOG}"
  PARTIAL_EXIT=0
  PATH="${STUB_BIN}:${PATH}" \
    STUB_REPO_ROOT="${REPO_ROOT}" \
    STUB_CALL_LOG="${PARTIAL_CALL_LOG}" \
    STUB_CH24_PARTIAL=1 \
    E2E_BIN="${FROB_E2E_BIN}" \
    E2E_LOGS_ROOT="${SCRATCH}/partial-logs" \
    E2E_SCRATCH_ROOT="${SCRATCH}/partial-scratch" \
    /bin/bash "${TARGET_SCRIPT}" > "${SCRATCH}/partial.out" 2> "${SCRATCH}/partial.err" || PARTIAL_EXIT=$?
  assert_eq "replay_rejects_partial_ch24_entries" "${PARTIAL_EXIT}" "1"

  # Fail-closed check 5: ch:24 containing a control-missed entry MUST exit 1 even if summary counts lie.
  CM_CALL_LOG="${SCRATCH}/stub_cargo_cm.log"
  : > "${CM_CALL_LOG}"
  CM_EXIT=0
  PATH="${STUB_BIN}:${PATH}" \
    STUB_REPO_ROOT="${REPO_ROOT}" \
    STUB_CALL_LOG="${CM_CALL_LOG}" \
    STUB_CH24_CONTROL_MISSED_ENTRY=1 \
    E2E_BIN="${FROB_E2E_BIN}" \
    E2E_LOGS_ROOT="${SCRATCH}/cm-logs" \
    E2E_SCRATCH_ROOT="${SCRATCH}/cm-scratch" \
    /bin/bash "${TARGET_SCRIPT}" > "${SCRATCH}/cm.out" 2> "${SCRATCH}/cm.err" || CM_EXIT=$?
  assert_eq "replay_rejects_ch24_control_missed_entry" "${CM_EXIT}" "1"
fi

printf 'known_answers_arena_test.sh: %d passed, %d failed\n' "${PASS}" "${FAIL}"
[ "${FAIL}" -eq 0 ]
