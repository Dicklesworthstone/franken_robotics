#!/usr/bin/env bash
# e2e: bead=N38b-03 milestone=M0 labels=gauntlet,delivery gates=GATE-GAUNT-01 seed=0 timeout_s=600 needs=cpu plants=shared-reason,self-close
#
# End-to-end verification script for N38b-03 (frob-conformance close audit).
# Runs the close audit on:
#   1. The repository's exported issue file (`.beads/issues.jsonl`), logging counts per
#      finding kind as `e2e_metric` lines (thresholds `== 0` for the failing kinds,
#      warning count for `burst`) and writing `target/gauntlet/close_audit.json`.
#   2. A clean synthetic conforming export (verifying exit 0 and `ok=true`).
#   3. Two planted synthetic exports (`shared-reason` and `self-close`), each executed via
#      `e2e_expect_caught` under `GATE-GAUNT-01` and asserting the exact flagged bead IDs.
#   4. Evidence block (`claim=known-answer`, `class=Tested`, `determinism=D0`, `seed=0`)
#      and structured NDJSON summary at `target/e2e-logs/close_audit/<utc>.ndjson`.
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

_make_fixture_tree() {
  local mode="$1"
  local dst="${E2E_WORK_DIR}/fixture_${mode}"
  mkdir -p "${dst}/docs/delivery/logs" "${dst}/receipts/gates" "${dst}/scripts/e2e" "${dst}/target/gauntlet"
  python3 -B - "${dst}" "${mode}" <<'PY'
import json, pathlib, sys

root = pathlib.Path(sys.argv[1])
mode = sys.argv[2]

# Create two synthetic E2E scripts owned by BD-SYN-01 and BD-SYN-02 so TestCatalog resolves them.
(root / "scripts/e2e/syn_alpha.sh").write_text(
    "#!/usr/bin/env bash\n# bead=BD-SYN-01 milestone=M0\n", encoding="utf-8"
)
(root / "scripts/e2e/syn_beta.sh").write_text(
    "#!/usr/bin/env bash\n# bead=BD-SYN-02 milestone=M0\n", encoding="utf-8"
)

def write_receipt(name, bead_ids, verdict, recorded_by):
    doc = {
        "schema": "frob.gauntlet.receipt/1",
        "receipt_hash": name,
        "beads": bead_ids,
        "commit": "aaaa1111",
        "verdict": verdict,
        "recorded_by": recorded_by,
        "controls": [{"id": "NC-SYN-01", "caught": True}],
    }
    (root / "receipts/gates" / f"{name}.json").write_text(json.dumps(doc) + "\n", encoding="utf-8")

write_receipt("1111aaaa", ["BD-SYN-01"], "pass", "session:reviewer-a")
write_receipt("2222bbbb", ["BD-SYN-02"], "pass", "session:reviewer-b")

if mode == "clean":
    beads = [
        {
            "id": "BD-SYN-01",
            "origin": "synthetic",
            "title": "[BD-SYN-01] synthetic clean alpha",
            "status": "closed",
            "close_reason": "pass: scripts/e2e/syn_alpha.sh; receipt 1111aaaa",
            "closed_at": "2026-03-02T10:00:00Z",
            "closed_by": "session:reviewer-a",
            "implemented_by": "session:author-a",
            "test_plan": "scripts/e2e/syn_alpha.sh",
            "labels": ["synthetic"],
        },
        {
            "id": "BD-SYN-02",
            "origin": "synthetic",
            "title": "[BD-SYN-02] synthetic clean beta",
            "status": "closed",
            "close_reason": "pass: scripts/e2e/syn_beta.sh; receipt 2222bbbb",
            "closed_at": "2026-03-02T10:05:00Z",
            "closed_by": "session:reviewer-b",
            "implemented_by": "session:author-b",
            "test_plan": "scripts/e2e/syn_beta.sh",
            "labels": ["synthetic"],
        },
    ]
elif mode == "shared-reason":
    # Two beads closed with templated reasons differing only in numbers and receipt hashes.
    (root / "scripts/e2e/ka_501.sh").write_text(
        "#!/usr/bin/env bash\n# bead=BD-SYN-SR-1 milestone=M0\n", encoding="utf-8"
    )
    (root / "scripts/e2e/ka_502.sh").write_text(
        "#!/usr/bin/env bash\n# bead=BD-SYN-SR-2 milestone=M0\n", encoding="utf-8"
    )
    write_receipt("3f9c0001", ["BD-SYN-SR-1"], "pass", "session:reviewer-a")
    write_receipt("77aa0002", ["BD-SYN-SR-2"], "pass", "session:reviewer-b")
    beads = [
        {
            "id": "BD-SYN-SR-1",
            "origin": "synthetic",
            "title": "[BD-SYN-SR-1] synthetic shared reason 1",
            "status": "closed",
            "close_reason": "pass: scripts/e2e/ka_501.sh; receipt 3f9c0001",
            "closed_at": "2026-03-02T10:00:00Z",
            "closed_by": "session:reviewer-a",
            "implemented_by": "session:author-a",
            "test_plan": "scripts/e2e/ka_501.sh",
            "labels": ["synthetic"],
        },
        {
            "id": "BD-SYN-SR-2",
            "origin": "synthetic",
            "title": "[BD-SYN-SR-2] synthetic shared reason 2",
            "status": "closed",
            "close_reason": "pass: scripts/e2e/ka_502.sh; receipt 77aa0002",
            "closed_at": "2026-03-02T10:02:00Z",
            "closed_by": "session:reviewer-b",
            "implemented_by": "session:author-b",
            "test_plan": "scripts/e2e/ka_502.sh",
            "labels": ["synthetic"],
        },
    ]
elif mode == "self-close":
    write_receipt("5555eeee", ["BD-SYN-SELF"], "pass", "session:solo-agent")
    (root / "scripts/e2e/syn_self.sh").write_text(
        "#!/usr/bin/env bash\n# bead=BD-SYN-SELF milestone=M0\n", encoding="utf-8"
    )
    beads = [
        {
            "id": "BD-SYN-SELF",
            "origin": "synthetic",
            "title": "[BD-SYN-SELF] synthetic self-closed bead",
            "status": "closed",
            "close_reason": "pass: scripts/e2e/syn_self.sh; receipt 5555eeee",
            "closed_at": "2026-03-02T10:00:00Z",
            "closed_by": "session:solo-agent",
            "implemented_by": "session:solo-agent",
            "test_plan": "scripts/e2e/syn_self.sh",
            "labels": ["synthetic"],
        },
    ]
else:
    raise SystemExit(f"unknown fixture mode: {mode}")

(root / "issues.jsonl").write_text(
    "\n".join(json.dumps(b, sort_keys=True) for b in beads) + "\n",
    encoding="utf-8",
)
PY
  printf '%s' "${dst}"
}

_extract_audit_line() {
  local stdout_file="$1"
  python3 -B - "${stdout_file}" <<'PY'
import pathlib, re, sys
text = pathlib.Path(sys.argv[1]).read_text(encoding="utf-8", errors="replace") if sys.argv[1] and pathlib.Path(sys.argv[1]).exists() else ""
m = re.search(
    r"close_audit:\s+ok=(\S+)\s+checked=(\d+)\s+failing=(\d+)\s+untyped=(\d+)\s+foreign_test=(\d+)\s+no_output=(\d+)\s+self_closed=(\d+)\s+shared_reason=(\d+)\s+shared_output=(\d+)\s+burst=(\d+)\s+report=(\S+)\s+shared_beads=(\S*)\s+self_closed_beads=(\S*)",
    text,
)
if not m:
    print("missing 0 0 0 0 0 0 0 0 0 missing none none")
else:
    vals = [g if g != "" else "none" for g in m.groups()]
    print(" ".join(vals))
PY
}

# Allow unit-testing helper functions when sourced without executing the run.
if [ "${BASH_SOURCE[0]}" != "$0" ]; then
  return 0
fi

e2e_init "close_audit" "N38b-03" "$@"
e2e_gate "GATE-GAUNT-01"
if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] close_audit.sh\n'
  exit 77
fi
frob_disk_preflight "${E2E_WORK_DIR}" "1"

CARGO_TEST=(cargo test --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" -p frob-conformance)

# ---------------------------------------------------------------------------
# Step 1: Run close audit on the repository's exported issue file (.beads/issues.jsonl)
# ---------------------------------------------------------------------------
REPO_REPORT="${E2E_REPO_ROOT}/target/gauntlet/close_audit.json"
e2e_step "repo_export_audit" "Run N38b-03 close audit on repository export (.beads/issues.jsonl)"
_in_workspace e2e_cmd --name repo_export_audit --expect-exit "0,101" -- \
  env FROB_TEST_SEED=0 \
      FROB_CLOSE_AUDIT_ROOT="${E2E_REPO_ROOT}" \
      FROB_CLOSE_AUDIT_EXPORT="${E2E_REPO_ROOT}/.beads/issues.jsonl" \
      FROB_CLOSE_AUDIT_OUT="${REPO_REPORT}" \
  "${CARGO_TEST[@]}" --test close_audit -- --ignored audit --exact --nocapture

e2e_assert_file "repo_close_audit_json_written" "${REPO_REPORT}" --gate "GATE-GAUNT-01"

read -r _ok _checked _failing _untyped _foreign _no_out _self _shared_r _shared_o _burst _rep _sh_beads _sc_beads < <(
  _extract_audit_line "${E2E_LAST_STDOUT}"
)
e2e_metric "repo_beads_checked" "${_checked}" "beads"
e2e_metric "repo_untyped" "${_untyped}" "findings" "==" "0" --observe --gate "GATE-GAUNT-01"
e2e_metric "repo_foreign_test" "${_foreign}" "findings" "==" "0" --observe --gate "GATE-GAUNT-01"
e2e_metric "repo_no_output" "${_no_out}" "findings" "==" "0" --observe --gate "GATE-GAUNT-01"
e2e_metric "repo_self_closed" "${_self}" "findings" "==" "0" --observe --gate "GATE-GAUNT-01"
e2e_metric "repo_shared_reason" "${_shared_r}" "findings" "==" "0" --observe --gate "GATE-GAUNT-01"
e2e_metric "repo_shared_output" "${_shared_o}" "findings" "==" "0" --observe --gate "GATE-GAUNT-01"
e2e_metric "repo_burst" "${_burst}" "warnings" --observe

# ---------------------------------------------------------------------------
# Step 2: Clean conforming synthetic export passes cleanly (all failing metrics == 0)
# ---------------------------------------------------------------------------
CLEAN_ROOT="$(_make_fixture_tree "clean")"
e2e_step "clean_export_audit" "Verify clean conforming export exits 0 with zero findings"
_in_workspace e2e_cmd --name clean_export_audit -- \
  env FROB_TEST_SEED=0 \
      FROB_CLOSE_AUDIT_ROOT="${CLEAN_ROOT}" \
      FROB_CLOSE_AUDIT_EXPORT="${CLEAN_ROOT}/issues.jsonl" \
      FROB_CLOSE_AUDIT_OUT="${CLEAN_ROOT}/target/gauntlet/close_audit.json" \
  "${CARGO_TEST[@]}" --test close_audit -- --ignored audit --exact --nocapture
e2e_assert_eq "clean_export_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-01"
read -r _cok _cchecked _cfailing _cun _cft _cno _csc _csr _cso _cbu _crep _cshb _cscb < <(
  _extract_audit_line "${E2E_LAST_STDOUT}"
)
: "${_cchecked}${_crep}${_cshb}${_cscb}"
e2e_assert_eq "clean_export_ok" "${_cok}" "true" --gate "GATE-GAUNT-01"
e2e_assert_eq "clean_export_zero_failing" "${_cfailing}" "0" --gate "GATE-GAUNT-01"
e2e_metric "untyped" "${_cun}" "findings" "==" "0" --gate "GATE-GAUNT-01"
e2e_metric "foreign_test" "${_cft}" "findings" "==" "0" --gate "GATE-GAUNT-01"
e2e_metric "no_output" "${_cno}" "findings" "==" "0" --gate "GATE-GAUNT-01"
e2e_metric "self_closed" "${_csc}" "findings" "==" "0" --gate "GATE-GAUNT-01"
e2e_metric "shared_reason" "${_csr}" "findings" "==" "0" --gate "GATE-GAUNT-01"
e2e_metric "shared_output" "${_cso}" "findings" "==" "0" --gate "GATE-GAUNT-01"
e2e_metric "burst" "${_cbu}" "warnings" --observe

# ---------------------------------------------------------------------------
# Step 3: Two planted negative controls (shared-reason, self-close) must fail
# ---------------------------------------------------------------------------
PLANT_SR_ROOT="$(_make_fixture_tree "shared-reason")"
e2e_step "plant_shared_reason" "Verify planted shared-reason export is caught and names BD-SYN-SR-1,BD-SYN-SR-2"
_in_workspace e2e_expect_caught "shared-reason" --gate "GATE-GAUNT-01" -- \
  env FROB_TEST_SEED=0 \
      FROB_CLOSE_AUDIT_ROOT="${PLANT_SR_ROOT}" \
      FROB_CLOSE_AUDIT_EXPORT="${PLANT_SR_ROOT}/issues.jsonl" \
      FROB_CLOSE_AUDIT_OUT="${PLANT_SR_ROOT}/target/gauntlet/close_audit.json" \
  "${CARGO_TEST[@]}" --test close_audit -- --ignored audit --exact --nocapture

read -r _srok _sr_chk _sr_fail _sr_un _sr_ft _sr_no _sr_sc _sr_cnt _sr_so _sr_bu _sr_rep _sr_beads _sr_scb < <(
  _extract_audit_line "${E2E_LAST_STDOUT}"
)
: "${_sr_chk}${_sr_fail}${_sr_un}${_sr_ft}${_sr_no}${_sr_sc}${_sr_so}${_sr_bu}${_sr_rep}${_sr_scb}"
if e2e_plant "shared-reason"; then
  e2e_assert_eq "shared-reason:plant_active" "${_srok}" "true" --gate "GATE-GAUNT-01"
else
  e2e_assert_eq "plant_shared_reason_not_ok" "${_srok}" "false" --gate "GATE-GAUNT-01"
  e2e_assert_eq "plant_shared_reason_count" "${_sr_cnt}" "2" --gate "GATE-GAUNT-01"
  e2e_assert_eq "plant_shared_reason_beads" "${_sr_beads}" "BD-SYN-SR-1,BD-SYN-SR-2" --gate "GATE-GAUNT-01"
fi

PLANT_SC_ROOT="$(_make_fixture_tree "self-close")"
e2e_step "plant_self_close" "Verify planted self-close export is caught and names BD-SYN-SELF"
_in_workspace e2e_expect_caught "self-close" --gate "GATE-GAUNT-01" -- \
  env FROB_TEST_SEED=0 \
      FROB_CLOSE_AUDIT_ROOT="${PLANT_SC_ROOT}" \
      FROB_CLOSE_AUDIT_EXPORT="${PLANT_SC_ROOT}/issues.jsonl" \
      FROB_CLOSE_AUDIT_OUT="${PLANT_SC_ROOT}/target/gauntlet/close_audit.json" \
  "${CARGO_TEST[@]}" --test close_audit -- --ignored audit --exact --nocapture

read -r _scok _sc_chk _sc_fail _sc_un _sc_ft _sc_no _sc_cnt _sc_sr _sc_so _sc_bu _sc_rep _sc_shb _sc_named < <(
  _extract_audit_line "${E2E_LAST_STDOUT}"
)
: "${_sc_chk}${_sc_fail}${_sc_un}${_sc_ft}${_sc_no}${_sc_sr}${_sc_so}${_sc_bu}${_sc_rep}${_sc_shb}"
if e2e_plant "self-close"; then
  e2e_assert_eq "self-close:plant_active" "${_scok}" "true" --gate "GATE-GAUNT-01"
else
  e2e_assert_eq "plant_self_close_not_ok" "${_scok}" "false" --gate "GATE-GAUNT-01"
  e2e_assert_eq "plant_self_close_count" "${_sc_cnt}" "1" --gate "GATE-GAUNT-01"
  e2e_assert_eq "plant_self_close_beads" "${_sc_named}" "BD-SYN-SELF" --gate "GATE-GAUNT-01"
fi

# ---------------------------------------------------------------------------
# Step 4: Evidence block (claim=known-answer, class=Tested, D0, seed=0)
# ---------------------------------------------------------------------------
e2e_step "evidence_block" "Record and assert N38b-03 evidence metadata"
_ev_file="${E2E_ARTIFACTS_DIR}/evidence.json"
printf '{"claim":"known-answer","class":"Tested","determinism":"D0","seed":%s,"gate":"GATE-GAUNT-01"}\n' \
  "${E2E_SEED}" > "${_ev_file}"
e2e_cmd --name emit_evidence_json -- cat "${_ev_file}"
e2e_assert_json "evidence_claim" "/claim" "known-answer" --gate "GATE-GAUNT-01"
e2e_assert_json "evidence_class" "/class" "Tested" --gate "GATE-GAUNT-01"
e2e_assert_json "evidence_determinism" "/determinism" "D0" --gate "GATE-GAUNT-01"
e2e_assert_json "evidence_seed" "/seed" "0" --gate "GATE-GAUNT-01"
