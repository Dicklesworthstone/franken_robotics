#!/usr/bin/env bash
# e2e: bead=N40-27 milestone=M0 labels=gauntlet,registry gates=GATE-GAUNT-10 seed=0 timeout_s=1800 needs=cpu
#
# Close-time verification of the fallback ledger's fourth group (bead N40-27, §40.4): the nineteen kill gates
# of Chronicle, Ground, Foundry and Tether, read from the committed registries/gates.toml.
#   1. N40-03's live mode, `kill_gate_records.sh --live --ids` on this group's seed list
#      (crates/frob-conformance/tests/fixtures/kill_ledger/record.ids): every listed row is in the register with
#      its seeded trigger and fallback.
#   2. The register::ledger::record:: unit target (ten tests, including RC-10, RC-11, RC-42 and RC-61).
#   3. validate_register (N40-01) on the committed register: the whole register loads clean.
#   4. Per identifier: the seed hash of the committed row (validate_register --print-seed-hashes), equal to
#      the seed list's; its mode and its decided exit.
#   5. Per exit M0 to M8: this group's rows in the kill due list (validate_register --kill-due), beside the
#      bead's step 2 (1, 1, 0, 5, 1, 10, 1, 0, 1); KILL-MCP due at M0 and M1 and at no later exit.
#   6. Negative controls on scratch copies of the register: KILL-MCP entered with `reread = []` is refused
#      `kill-mcp-no-reread` (RC-61); one changed character of KILL-TOLERANCE's seeded fallback fails the
#      live seed-list check naming the row (RC-11). RC-42 needs the upstream state and is the unit target's.
#
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (COMMON.md 9b).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

e2e_init "kill_ledger_record" "N40-27" "$@"
e2e_gate "GATE-GAUNT-10"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] kill_ledger_record.sh\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"

MANIFEST="${E2E_REPO_ROOT}/Cargo.toml"
GATES="${E2E_REPO_ROOT}/registries/gates.toml"
IDS="${E2E_REPO_ROOT}/crates/frob-conformance/tests/fixtures/kill_ledger/record.ids"
TARGET_BASE="${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-kill-ledger-record-${E2E_RUN_ID}"
CARGO_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${TARGET_BASE}/cargo}"
mkdir -p "${CARGO_DIR}"

# The validate_register example (N40-01) as an argv prefix: e2e_cmd runs argv, not shell functions.
VALIDATE_REGISTER=(env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}"
  cargo run --manifest-path "${MANIFEST}" --offline -j 1 -q -p frob-conformance --example validate_register --)

# ---------------------------------------------------------------------------
# Step 1: N40-03's live mode on this group's seed list
# ---------------------------------------------------------------------------
e2e_step "live_ids" "kill_gate_records.sh --live --ids on the nineteen seeded rows"
e2e_assert_file "seed_list_exists" "${IDS}" --gate "GATE-GAUNT-10"
e2e_cmd --name "kill_gate_records_live" -- \
  env "FROB_E2E_CARGO_TARGET_DIR=${CARGO_DIR}" \
  bash "${SCRIPT_DIR}/kill_gate_records.sh" --live --ids "${IDS}"
e2e_assert_eq "live_ids_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-10"

# ---------------------------------------------------------------------------
# Step 2: the group's unit tests
# ---------------------------------------------------------------------------
e2e_step "record_unit_suite" "Run the register::ledger::record:: unit target"
e2e_cmd --name "cargo_test_ledger_record" --expect-exit "0,101" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
  cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --lib -- register::ledger::record::
e2e_assert_eq "record_unit_suite_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-10"
_passed="$(sed -n 's/^test result: [a-zA-Z]*\. \([0-9][0-9]*\) passed.*/\1/p' "${E2E_LAST_STDOUT}" | head -n 1)"
e2e_assert_eq "record_unit_tests_passed" "${_passed:-0}" "10"

# ---------------------------------------------------------------------------
# Step 3: the committed register loads clean
# ---------------------------------------------------------------------------
e2e_step "validate_register" "validate_register on the committed registries/gates.toml"
e2e_cmd --name "validate_committed_register" --expect-exit "0,3" -- \
  "${VALIDATE_REGISTER[@]}" --file "${GATES}" --repo-root "${E2E_REPO_ROOT}" --json
e2e_assert_eq "validate_register_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-10"
e2e_assert_json "validate_register_ok" "/ok" "true" --gate "GATE-GAUNT-10"

# ---------------------------------------------------------------------------
# Step 4: per identifier, the seed hash of the committed row, its mode and its decided exit
# ---------------------------------------------------------------------------
e2e_step "seed_hashes" "Seed hash, mode and decided exit of each of the nineteen rows"
e2e_cmd --name "print_seed_hashes" -- "${VALIDATE_REGISTER[@]}" --file "${GATES}" --print-seed-hashes
_rows="$(python3 - "${IDS}" "${E2E_LAST_STDOUT}" "${GATES}" <<'PY'
import sys
import tomllib
from pathlib import Path

listed = [l.split() for l in Path(sys.argv[1]).read_text(encoding="utf-8").splitlines()
          if l.strip() and not l.startswith("#")]
printed = dict(l.split() for l in Path(sys.argv[2]).read_text(encoding="utf-8").splitlines() if l.strip())
rows = {g["id"]: g for g in tomllib.loads(Path(sys.argv[3]).read_text(encoding="utf-8"))["gate"]}
for gid, seeded in listed:
    g = rows.get(gid, {})
    print(gid, seeded, printed.get(gid, "missing"), g.get("mode", "missing"), g.get("decided", "missing"))
PY
)"
_n_rows=0
while read -r _id _seeded _committed _mode _decided; do
  [ -n "${_id}" ] || continue
  e2e_metric "seed_hash_${_id}" "${_committed}" "blake3"
  e2e_assert_digest_eq "seed_hash_equals_list_${_id}" "${_committed}" "${_seeded}" --gate "GATE-GAUNT-10"
  e2e_metric "mode_${_id}" "${_mode}" "mode"
  e2e_metric "decided_${_id}" "${_decided}" "milestone"
  _n_rows=$((_n_rows + 1))
done <<EOF
${_rows}
EOF
e2e_assert_eq "seeded_rows" "${_n_rows}" "19"

# ---------------------------------------------------------------------------
# Step 5: this group's rows in the kill due list of each exit
# ---------------------------------------------------------------------------
e2e_step "due_by_exit" "This group's rows due per exit, beside the bead's step 2"
_expected="1 1 0 5 1 10 1 0 1"
_mcp_exits=""
_m=0
for _want in ${_expected}; do
  e2e_cmd --name "kill_due_M${_m}" --expect-exit "0,3" -- \
    "${VALIDATE_REGISTER[@]}" --file "${GATES}" --repo-root "${E2E_REPO_ROOT}" --kill-due "M${_m}" --json
  _due="$(python3 - "${IDS}" "${E2E_LAST_STDOUT}" <<'PY'
import json
import sys
from pathlib import Path

ours = {l.split()[0] for l in Path(sys.argv[1]).read_text(encoding="utf-8").splitlines()
        if l.strip() and not l.startswith("#")}
due = [i["gate_id"] for i in json.loads(Path(sys.argv[2]).read_text(encoding="utf-8")).get("kill_due", [])]
mine = [g for g in due if g in ours]
print(len(mine), "yes" if "KILL-MCP" in mine else "no")
PY
)"
  _count="${_due%% *}"
  e2e_metric "due_rows_M${_m}" "${_count}" "rows" "==" "${_want}" --gate "GATE-GAUNT-10"
  if [ "${_due##* }" = "yes" ]; then
    _mcp_exits="${_mcp_exits:+${_mcp_exits},}M${_m}"
  fi
  _m=$((_m + 1))
done
e2e_assert_eq "kill_mcp_due_exits" "${_mcp_exits}" "M0,M1" --gate "GATE-GAUNT-10"

# ---------------------------------------------------------------------------
# Step 6: negative controls on scratch copies of the register
# ---------------------------------------------------------------------------
e2e_step "negative_controls" "KILL-MCP without its M1 re-read, and a changed seeded fallback, each caught naming the row"
SCRATCH="${E2E_WORK_DIR}/scratch_kill_ledger_record"
mkdir -p "${SCRATCH}"
NO_REREAD_TOML="${SCRATCH}/gates_kill_mcp_no_reread.toml"
EDITED_FALLBACK_TOML="${SCRATCH}/gates_edited_fallback.toml"
python3 - "${GATES}" "${NO_REREAD_TOML}" "${EDITED_FALLBACK_TOML}" <<'PY'
import sys
from pathlib import Path

text = Path(sys.argv[1]).read_text(encoding="utf-8")
start = text.index('[[gate]]\nid = "KILL-MCP"\n')
end = text.find("\n[[gate]]\n", start + 1)
end = len(text) if end < 0 else end
row = text[start:end]
if row.count('reread = ["M1"]') != 1:
    raise SystemExit("KILL-MCP row has no reread to plant")
Path(sys.argv[2]).write_text(text[:start] + row.replace('reread = ["M1"]', "reread = []") + text[end:],
                             encoding="utf-8")
seeded = "Worst-case boxes per interface"
if text.count(seeded) != 1:
    raise SystemExit("KILL-TOLERANCE's seeded fallback not found once")
Path(sys.argv[3]).write_text(text.replace(seeded, seeded + "s"), encoding="utf-8")
PY

e2e_expect_caught "plant_kill_mcp_no_reread" --gate "GATE-GAUNT-10" --cx "RC-61" -- \
  "${VALIDATE_REGISTER[@]}" --file "${NO_REREAD_TOML}" --repo-root "${E2E_REPO_ROOT}" --json
_caught="0"
if grep -qsF "kill-mcp-no-reread" "${E2E_LAST_STDOUT}" "${E2E_LAST_STDERR}" \
  && grep -qsF "KILL-MCP" "${E2E_LAST_STDOUT}" "${E2E_LAST_STDERR}"; then
  _caught="1"
fi
e2e_assert_eq "no_reread_refused_naming_kill_mcp" "${_caught}" "1" --gate "GATE-GAUNT-10"

e2e_expect_caught "plant_edited_seeded_fallback" --gate "GATE-GAUNT-10" --cx "RC-11" -- \
  "${VALIDATE_REGISTER[@]}" --file "${EDITED_FALLBACK_TOML}" --repo-root "${E2E_REPO_ROOT}" --live-ids "${IDS}" --json
_caught="0"
if grep -qsF "KILL-TOLERANCE" "${E2E_LAST_STDOUT}" "${E2E_LAST_STDERR}"; then
  _caught="1"
fi
e2e_assert_eq "edited_fallback_caught_naming_row" "${_caught}" "1" --gate "GATE-GAUNT-10"

# ---------------------------------------------------------------------------
# Evidence block (claim: known-answer, class: Tested, tier: G0:host, determinism: D0, seed: 0)
# ---------------------------------------------------------------------------
e2e_metric "evidence_claim_known_answer" "1" "count" --observe
e2e_metric "evidence_class_tested" "1" "count" --observe
e2e_metric "evidence_tier_g0_host_d0_seed0" "0" "seed" --observe
