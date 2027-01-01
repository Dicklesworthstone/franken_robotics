#!/usr/bin/env bash
# Regression test suite for scripts/e2e/lib.sh and scripts/e2e/run-all.sh.
# Exercises envelope enforcement, dry-run/126/127 exit mapping, signal handling,
# relative path resolution, glob-safe scopes/fixtures, rational/!= metrics,
# "--json" equality assertions, e2e_check exit-2 handling, session token hygiene,
# and JSON index escaping without building Rust crates or deleting files (Rule 6).

set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd -P)"
cd "${REPO_ROOT}" || exit 2

FROB_E2E_TOOL="${FROB_E2E_TOOL:-${REPO_ROOT}/target/debug/frob-e2e}"
if [ ! -x "${FROB_E2E_TOOL}" ]; then
  printf 'SKIP: frob-e2e binary not present at %s\n' "${FROB_E2E_TOOL}" >&2
  exit 77
fi
export FROB_E2E_TOOL

SCRATCH="$(mktemp -d "${TMPDIR:-/tmp}/frob-e2e-harness-test.XXXXXXXX")"
PASS=0
FAIL=0

pass_case() {
  PASS=$((PASS + 1))
  printf 'PASS  %s\n' "$1"
}

fail_case() {
  FAIL=$((FAIL + 1))
  printf 'FAIL  %s: %s\n' "$1" "$2" >&2
}

check_eq() {
  local name="$1" got="$2" want="$3"
  if [ "$got" = "$want" ]; then
    pass_case "$name"
  else
    fail_case "$name" "got '${got}', want '${want}'"
  fi
}

# 1. Syntax check
bash -n "${REPO_ROOT}/scripts/e2e/lib.sh" && bash -n "${REPO_ROOT}/scripts/e2e/run-all.sh" \
  && pass_case "bash_syntax" || fail_case "bash_syntax" "syntax error"

# 2. _e2e_is_heavy_cmd classification (env -S, global options before subcommand, light vs heavy)
heavy_checks() {
  # shellcheck source=scripts/e2e/lib.sh
  source "${REPO_ROOT}/scripts/e2e/lib.sh"
  _e2e_is_heavy_cmd cargo check || return 1
  _e2e_is_heavy_cmd /usr/bin/cargo --version || return 1
  _e2e_is_heavy_cmd env -S "frob train" || return 1
  _e2e_is_heavy_cmd frob --profile status train || return 1
  _e2e_is_heavy_cmd frob --json sim run g1 || return 1
  if _e2e_is_heavy_cmd frob --json session open; then return 1; fi
  if _e2e_is_heavy_cmd frob --version; then return 1; fi
  if _e2e_is_heavy_cmd frob doctor; then return 1; fi
  return 0
}
if heavy_checks; then
  pass_case "heavy_cmd_classification"
else
  fail_case "heavy_cmd_classification" "misclassified heavy/light command"
fi

# 3. Rule 1 absolute /cargo refused in e2e_cmd, e2e_expect_refusal, and e2e_expect_caught
mkdir -p "${SCRATCH}/s_abscargo"
cat > "${SCRATCH}/s_abscargo/abscargo.sh" <<SH
#!/usr/bin/env bash
# e2e: bead=STD-E2E milestone=M0 labels=selftest seed=0 timeout_s=30 needs=cpu
set -euo pipefail
source "${REPO_ROOT}/scripts/e2e/lib.sh"
e2e_init abscargo STD-E2E
e2e_step s1 "refuse absolute cargo"
case "\${MODE:-cmd}" in
  cmd) e2e_cmd -- /usr/bin/cargo --version ;;
  refusal) e2e_expect_refusal FROB-REF-790 5 -- /usr/bin/cargo --version ;;
  caught) e2e_expect_caught p1 -- /usr/bin/cargo --version ;;
esac
SH
chmod +x "${SCRATCH}/s_abscargo/abscargo.sh"
for mode in cmd refusal caught; do
  rc=0
  MODE="$mode" E2E_LOGS_ROOT="${SCRATCH}/logs_abs" E2E_SCRATCH_ROOT="${SCRATCH}/work_abs" \
    bash "${SCRATCH}/s_abscargo/abscargo.sh" >/dev/null 2>"${SCRATCH}/abs_${mode}.err" || rc=$?
  check_eq "abs_cargo_refused_${mode}" "$rc" "2"
done

# 4. E2E_DRY_RUN=1 preserves harness errors (exit 2) and crashes (exit 1) instead of masking as 77
cat > "${SCRATCH}/dry_err.sh" <<SH
#!/usr/bin/env bash
set -euo pipefail
source "${REPO_ROOT}/scripts/e2e/lib.sh"
e2e_init dry_err STD-E2E
case "\${DRY_MODE:-clean}" in
  clean) e2e_step s1 "ok"; e2e_cmd -- true ;;
  harness) e2e_tier bad_target x ;;
  unbound) printf '%s\n' "\$THIS_VAR_IS_UNSET_FOR_TEST" ;;
esac
SH
chmod +x "${SCRATCH}/dry_err.sh"
rc_dry_ok=0
DRY_MODE=clean E2E_DRY_RUN=1 E2E_LOGS_ROOT="${SCRATCH}/logs_dry" E2E_SCRATCH_ROOT="${SCRATCH}/work_dry" \
  bash "${SCRATCH}/dry_err.sh" >/dev/null 2>&1 || rc_dry_ok=$?
check_eq "dry_run_clean_exits_77" "$rc_dry_ok" "77"

rc_dry_h=0
DRY_MODE=harness E2E_DRY_RUN=1 E2E_LOGS_ROOT="${SCRATCH}/logs_dry" E2E_SCRATCH_ROOT="${SCRATCH}/work_dry" \
  bash "${SCRATCH}/dry_err.sh" >/dev/null 2>&1 || rc_dry_h=$?
check_eq "dry_run_harness_err_exits_2" "$rc_dry_h" "2"

rc_dry_u=0
DRY_MODE=unbound E2E_DRY_RUN=1 E2E_LOGS_ROOT="${SCRATCH}/logs_dry" E2E_SCRATCH_ROOT="${SCRATCH}/work_dry" \
  bash "${SCRATCH}/dry_err.sh" >/dev/null 2>&1 || rc_dry_u=$?
check_eq "dry_run_unbound_not_77" "$rc_dry_u" "1"

# 5. Exit 127 in script body maps to harness error 2 (never false-PASS plant exit 1)
cat > "${SCRATCH}/crash_127.sh" <<SH
#!/usr/bin/env bash
set -euo pipefail
source "${REPO_ROOT}/scripts/e2e/lib.sh"
e2e_init crash_127 STD-E2E
e2e_step s1 "missing cmd"
__definitely_nonexistent_command_frob_test__
SH
chmod +x "${SCRATCH}/crash_127.sh"
rc_127=0
E2E_LOGS_ROOT="${SCRATCH}/logs_127" E2E_SCRATCH_ROOT="${SCRATCH}/work_127" \
  bash "${SCRATCH}/crash_127.sh" >/dev/null 2>&1 || rc_127=$?
check_eq "exit_127_maps_to_harness_2" "$rc_127" "2"

# 6. Signal-killed child in run-all.sh reports 128+signum (137 for SIGKILL, not 247)
rc_kill=0
bash "${REPO_ROOT}/scripts/e2e/run-all.sh" \
  --scripts-dir "${REPO_ROOT}/scripts/e2e/selftest" \
  --logs-dir "${SCRATCH}/logs_kill" \
  --script st_killed >"${SCRATCH}/kill.out" 2>"${SCRATCH}/kill.err" || rc_kill=$?
if grep -q 'exit=137' "${SCRATCH}/kill.out" && ! grep -q 'exit=247' "${SCRATCH}/kill.out"; then
  pass_case "signal_exit_137_not_247"
else
  fail_case "signal_exit_137_not_247" "output was: $(cat "${SCRATCH}/kill.out")"
fi

# 7. --approved-envelope rejects bogus IDs on >3600s scripts and propagates valid approvals
mkdir -p "${SCRATCH}/s_env"
cat > "${SCRATCH}/s_env/long_script.sh" <<SH
#!/usr/bin/env bash
# e2e: bead=STD-E2E milestone=M0 labels=selftest seed=0 timeout_s=7200 needs=cpu
set -euo pipefail
source "${REPO_ROOT}/scripts/e2e/lib.sh"
e2e_init long_script STD-E2E
e2e_step s1 "check approval env"
e2e_assert_eq "approval_propagated" "\${E2E_ENVELOPE_APPROVAL:-}" "\${EXPECTED_APPROVAL:-}"
SH
chmod +x "${SCRATCH}/s_env/long_script.sh"
rc_bogus=0
bash "${REPO_ROOT}/scripts/e2e/run-all.sh" \
  --scripts-dir "${SCRATCH}/s_env" \
  --logs-dir "${SCRATCH}/logs_env" \
  --script long_script \
  --approved-envelope bogus-nonexistent-row >/dev/null 2>"${SCRATCH}/bogus.err" || rc_bogus=$?
check_eq "bogus_approved_envelope_rejected" "$rc_bogus" "2"

# Positive control with synthetic approved E1 registry row
cat > "${SCRATCH}/test_envelope.toml" <<'TOML'
schema = "frob.envelope/1"
in_force = "E0"

[class.E0]
state = "approved"
limits = { mem_gib = 16, cores = 8, wall_s_per_run = 3600, devices = 1 }

[class.E1]
state = "approved"
limits = { mem_gib = 32, cores = 8, wall_s_per_run = 10800, devices = 1 }

[[request]]
id = "REQ-TEST-E1"
class = "E1"
status = "approved"
approved_by = "owner"
date = "2026-01-01"
expires = "2099-12-31"
limits = { mem_gib = 32, cores = 8, wall_s_per_run = 10800, devices = 1 }
TOML
rc_valid=0
FROB_ENVELOPE_REGISTRY="${SCRATCH}/test_envelope.toml" \
  EXPECTED_APPROVAL="REQ-TEST-E1" \
  E2E_SCRATCH_ROOT="${SCRATCH}/work_env" \
  bash "${REPO_ROOT}/scripts/e2e/run-all.sh" \
    --scripts-dir "${SCRATCH}/s_env" \
    --logs-dir "${SCRATCH}/logs_env_ok" \
    --script long_script \
    --approved-envelope REQ-TEST-E1 >/dev/null 2>"${SCRATCH}/valid_env.err" || rc_valid=$?
check_eq "valid_approved_envelope_propagates" "$rc_valid" "0"

# 8. Relative FROB_E2E_TOOL, CARGO_TARGET_DIR, E2E_FIXTURES work after e2e_init's cd
mkdir -p "${SCRATCH}/rel_fixtures/pack/sub1" "${SCRATCH}/rel_fixtures/pack/sub2"
printf 'one\n' > "${SCRATCH}/rel_fixtures/pack/sub1/a.txt"
printf 'two\n' > "${SCRATCH}/rel_fixtures/pack/sub2/b.txt"

cat > "${SCRATCH}/rel_test.sh" <<SH
#!/usr/bin/env bash
set -euo pipefail
source "${REPO_ROOT}/scripts/e2e/lib.sh"
e2e_init rel_test STD-E2E
e2e_step s1 "assertions, metrics, globbing, fixtures"

# "--json" equality must pass (not fail via frob-e2e cmp flag stripping)
e2e_assert_eq "dash_json_eq" "--json" "--json"
e2e_cmd --name emit_json -- printf '{"flag":"--json"}\n'
e2e_assert_json "dash_json_ptr" "/flag" "--json"

# Rational threshold without --observe and != operator
e2e_metric "rat_ok" "1/2" "ratio" "<=" "2/3"
e2e_metric "ne_ok" "1" "count" "!=" "0"

# Globbing in e2e_session grant must preserve literal "*"
touch "\${E2E_WORK_DIR}/a.txt" "\${E2E_WORK_DIR}/b.txt"
e2e_session grant admin --scopes "*,sim.*"
grep -Fq 'scopes = ["*", "sim.*"]' "\${FROB_STATE}/safety.toml"
e2e_assert_eq "grant_scopes_literal" "\$?" "0"

# Subdirectory e2e_fixture --copy must not collide across sub1/sub2
d1="\$(e2e_fixture "pack" "sub1" --copy)"
d2="\$(e2e_fixture "pack" "sub2" --copy)"
e2e_assert_eq "fixture_sub1_file" "\$(cat "\${d1}/a.txt")" "one"
e2e_assert_eq "fixture_sub2_file" "\$(cat "\${d2}/b.txt")" "two"
if [ "\$d1" = "\$d2" ]; then
  e2e_assert_eq "fixture_subdirs_distinct" "same" "distinct"
else
  e2e_assert_eq "fixture_subdirs_distinct" "distinct" "distinct"
fi
SH
chmod +x "${SCRATCH}/rel_test.sh"
rc_rel=0
(
  cd "${REPO_ROOT}"
  rel_fx="$(python3 -B -c 'import os,sys; print(os.path.relpath(sys.argv[1], sys.argv[2]))' "${SCRATCH}/rel_fixtures" "${REPO_ROOT}")"
  FROB_E2E_TOOL="./target/debug/frob-e2e" \
    CARGO_TARGET_DIR="target" \
    E2E_FIXTURES="${rel_fx}" \
    E2E_LOGS_ROOT="${SCRATCH}/logs_rel" \
    E2E_SCRATCH_ROOT="${SCRATCH}/work_rel" \
    bash "${SCRATCH}/rel_test.sh"
) >/dev/null 2>"${SCRATCH}/rel.err" || rc_rel=$?
check_eq "relative_paths_assertions_metrics_globs_fixtures" "$rc_rel" "0"

# 9. Invalid operators / unknown e2e_check / globbed e2e_fixture name / uppercase e2e_key exit 2
cat > "${SCRATCH}/bad_usage.sh" <<SH
#!/usr/bin/env bash
set -euo pipefail
source "${REPO_ROOT}/scripts/e2e/lib.sh"
e2e_init bad_usage STD-E2E
e2e_step s1 "bad case"
case "\${CASE}" in
  bad_num_op) e2e_assert_num "x" "1" "lt" "2" ;;
  bad_close_mode) e2e_assert_close "x" "1" "1" "absolute" "0.1" ;;
  bad_check) e2e_check "definitely-unknown-check-xyz" -- /dev/null ;;
  glob_fixture) touch "\${E2E_WORK_DIR}/abc"; e2e_fixture "*" ;;
  upper_key) e2e_key "BadKey" ;;
esac
SH
chmod +x "${SCRATCH}/bad_usage.sh"
for c in bad_num_op bad_close_mode bad_check glob_fixture upper_key; do
  rc_c=0
  CASE="$c" E2E_LOGS_ROOT="${SCRATCH}/logs_bad_${c}" E2E_SCRATCH_ROOT="${SCRATCH}/work_bad_${c}" \
    bash "${SCRATCH}/bad_usage.sh" >/dev/null 2>&1 || rc_c=$?
  check_eq "harness_error_${c}" "$rc_c" "2"
done

# 10. Read-only log dir / _runs dir exits 2 promptly instead of spinning forever
RO_LOGS="${SCRATCH}/ro_logs"
mkdir -p "${RO_LOGS}/_runs" "${RO_LOGS}/ro_test"
chmod 0555 "${RO_LOGS}/_runs" "${RO_LOGS}/ro_test"
rc_ro_run=0
bash "${REPO_ROOT}/scripts/e2e/run-all.sh" \
  --scripts-dir "${REPO_ROOT}/scripts/e2e/selftest" \
  --logs-dir "${RO_LOGS}" \
  --script st_pass >/dev/null 2>&1 || rc_ro_run=$?
check_eq "readonly_runs_dir_exits_2" "$rc_ro_run" "2"

cat > "${SCRATCH}/ro_test.sh" <<SH
#!/usr/bin/env bash
set -euo pipefail
source "${REPO_ROOT}/scripts/e2e/lib.sh"
e2e_init ro_test STD-E2E
SH
chmod +x "${SCRATCH}/ro_test.sh"
rc_ro_lib=0
E2E_LOGS_ROOT="${RO_LOGS}" E2E_SCRATCH_ROOT="${SCRATCH}/work_ro" \
  bash "${SCRATCH}/ro_test.sh" >/dev/null 2>&1 || rc_ro_lib=$?
check_eq "readonly_log_dir_exits_2" "$rc_ro_lib" "2"
chmod 0755 "${RO_LOGS}/_runs" "${RO_LOGS}/ro_test"

# 11. Grandchild ignoring SIGTERM is killed on timeout (no orphan survives)
mkdir -p "${SCRATCH}/s_orphan"
ORPHAN_PID_FILE="${SCRATCH}/orphan.pid"
cat > "${SCRATCH}/s_orphan/orphan_child.sh" <<SH
#!/usr/bin/env bash
# e2e: bead=STD-E2E milestone=M0 labels=selftest seed=0 timeout_s=3 needs=cpu
set -euo pipefail
# Spawn the SIGTERM-ignoring grandchild before e2e_init so slow git status
# on a large repo cannot race the timeout before orphan.pid is written.
(trap '' TERM; sleep 60) &
printf '%s\n' "\$!" > "${ORPHAN_PID_FILE}"
source "${REPO_ROOT}/scripts/e2e/lib.sh"
e2e_init orphan_child STD-E2E
e2e_step s1 "wait for timeout to kill process group"
wait
SH
chmod +x "${SCRATCH}/s_orphan/orphan_child.sh"
rc_orph=0
E2E_SCRATCH_ROOT="${SCRATCH}/work_orph" bash "${REPO_ROOT}/scripts/e2e/run-all.sh" \
  --scripts-dir "${SCRATCH}/s_orphan" \
  --logs-dir "${SCRATCH}/logs_orph" \
  --script orphan_child >"${SCRATCH}/orph.out" 2>"${SCRATCH}/orph.err" || rc_orph=$?
if [ -f "${ORPHAN_PID_FILE}" ]; then
  opid="$(cat "${ORPHAN_PID_FILE}")"
  sleep 0.2
  if kill -0 "$opid" 2>/dev/null; then
    kill -9 "$opid" 2>/dev/null || true
    fail_case "timeout_kills_term_ignoring_grandchild" "grandchild PID ${opid} survived timeout"
  elif ! grep -q 'exit=124' "${SCRATCH}/orph.out"; then
    fail_case "timeout_kills_term_ignoring_grandchild" "expected exit=124 in output: $(cat "${SCRATCH}/orph.out")"
  else
    pass_case "timeout_kills_term_ignoring_grandchild"
  fi
else
  fail_case "timeout_kills_term_ignoring_grandchild" "orphan PID file not written"
fi

# 12. e2e_session open/derive token hygiene (missing /result/token must clear token, never leak parent)
FAKE_FROB="${SCRATCH}/fake_frob"
cat > "${FAKE_FROB}" <<'SH'
#!/usr/bin/env bash
if [ "${1:-}" = "capabilities" ]; then
  printf 'session.open\n'
  exit 0
fi
case "${FAKE_FROB_MODE:-ok}" in
  open_ok)
    printf '{"schema":"frob.envelope/1","ok":true,"exit":0,"result":{"token":"parent-tok-123"}}\n'
    exit 0
    ;;
  open_fail)
    printf '{"schema":"frob.envelope/1","ok":false,"exit":3,"refusal":{"code":"FROB-REF-100"}}\n'
    exit 3
    ;;
  derive_no_tok)
    printf '{"schema":"frob.envelope/1","ok":true,"exit":0,"result":{}}\n'
    exit 0
    ;;
esac
SH
chmod +x "${FAKE_FROB}"
cat > "${SCRATCH}/sess_test.sh" <<SH
#!/usr/bin/env bash
set -euo pipefail
source "${REPO_ROOT}/scripts/e2e/lib.sh"
e2e_init sess_test STD-E2E
e2e_step s1 "session token hygiene"
FAKE_FROB_MODE=open_ok e2e_session open parent --principal p1
e2e_assert_eq "parent_token_set" "\${FROB_SESSION_TOKEN:-}" "parent-tok-123"
FAKE_FROB_MODE=derive_no_tok e2e_session derive child --scopes read
e2e_assert_eq "derive_missing_token_cleared" "\${FROB_SESSION_TOKEN:-}" ""
e2e_session use parent
e2e_assert_eq "parent_restored" "\${FROB_SESSION_TOKEN:-}" "parent-tok-123"
FAKE_FROB_MODE=open_fail e2e_session open broken --principal p1 || true
e2e_assert_eq "open_fail_cleared_stale_token" "\${FROB_SESSION_TOKEN:-}" ""
SH
chmod +x "${SCRATCH}/sess_test.sh"
rc_sess=0
FROB_BIN="${FAKE_FROB}" E2E_LOGS_ROOT="${SCRATCH}/logs_sess" E2E_SCRATCH_ROOT="${SCRATCH}/work_sess" \
  bash "${SCRATCH}/sess_test.sh" >/dev/null 2>"${SCRATCH}/sess.err" || rc_sess=$?
# Note: derive_no_tok logs an e2e_skip ("missing /result/token"), so script exits 0 with passing assertions
# and we check that every assertion in the log passed (none failed).
sess_log="${SCRATCH}/logs_sess/sess_test/$(cat "${SCRATCH}/logs_sess/sess_test/LATEST").ndjson"
if python3 -B - "${sess_log}" <<'PY'
import json, sys
rows = [json.loads(ln) for ln in open(sys.argv[1], encoding="utf-8") if ln.strip()]
fails = [r for r in rows if r.get("event") == "assert" and r.get("status") == "fail"]
passes = [r["name"] for r in rows if r.get("event") == "assert" and r.get("status") == "pass"]
skips = [r for r in rows if r.get("event") == "assert" and r.get("status") == "skip"]
assert [r["name"] for r in fails] == ["refusal:session_open:broken"], f"unexpected fails: {fails}"
for req in ("parent_token_set", "derive_missing_token_cleared", "parent_restored", "open_fail_cleared_stale_token"):
    assert req in passes, f"missing pass {req}: {passes}"
assert any("missing /result/token" in str(r.get("reason", "")) for r in skips), skips
PY
then
  pass_case "session_open_and_derive_token_hygiene"
else
  fail_case "session_open_and_derive_token_hygiene" "session token assertions failed (rc=${rc_sess})"
fi

# 13. JSON escaping in run-all.sh index line (quotes in --logs-dir)
QUOTE_LOGS="${SCRATCH}/logs_with_\"quote"
mkdir -p "${QUOTE_LOGS}"
rc_q=0
E2E_SCRATCH_ROOT="${SCRATCH}/work_q" bash "${REPO_ROOT}/scripts/e2e/run-all.sh" \
  --scripts-dir "${REPO_ROOT}/scripts/e2e/selftest" \
  --logs-dir "${QUOTE_LOGS}" \
  --script st_pass >/dev/null 2>&1 || rc_q=$?
check_eq "quote_logs_dir_passes" "$rc_q" "0"
if python3 -B - "${QUOTE_LOGS}/_runs" <<'PY'
import json, pathlib, sys
files = list(pathlib.Path(sys.argv[1]).glob("*.run.ndjson"))
assert files, "no run index written"
lines = [ln for ln in files[0].read_text(encoding="utf-8").splitlines() if ln.strip()]
assert lines, "empty run index"
for ln in lines:
    doc = json.loads(ln)
    assert doc["script"] == "st_pass" and '"' in doc["log"], doc
PY
then
  pass_case "run_index_json_escaping"
else
  fail_case "run_index_json_escaping" "run index JSON malformed"
fi

# 14. Existing forwarded_dry_run_test.sh and st_pass/st_plant selftests still pass
if bash "${REPO_ROOT}/scripts/e2e/tests/forwarded_dry_run_test.sh" >/dev/null 2>&1; then
  pass_case "forwarded_dry_run_test_green"
else
  fail_case "forwarded_dry_run_test_green" "forwarded_dry_run_test.sh failed"
fi

rc_plant=0
E2E_SCRATCH_ROOT="${SCRATCH}/work_pl" bash "${REPO_ROOT}/scripts/e2e/run-all.sh" \
  --scripts-dir "${REPO_ROOT}/scripts/e2e/selftest" \
  --logs-dir "${SCRATCH}/logs_pl" \
  --script st_plant --verify-plants >/dev/null 2>&1 || rc_plant=$?
check_eq "selftest_st_plant_verify_plants" "$rc_plant" "0"

# 15. scripts/exit/appendix-l-story.sh isolates E2E_LOGS_ROOT and maps empty log to exit 3 (not-run)
AL_ROOT="${SCRATCH}/al_root"
AL_OUTER="${SCRATCH}/al_outer_logs"
mkdir -p "${AL_ROOT}/scripts/exit" "${AL_ROOT}/scripts/e2e" "${AL_OUTER}"
cp "${REPO_ROOT}/scripts/exit/appendix-l-story.sh" "${AL_ROOT}/scripts/exit/appendix-l-story.sh"
cat > "${AL_ROOT}/scripts/e2e/appendix_l_story.sh" <<'SH'
#!/usr/bin/env bash
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd -P)"
LOGS="${E2E_LOGS_ROOT:-${ROOT}/target/e2e-logs}/appendix_l_story"
mkdir -p "${LOGS}"
RUN_ID="run_${FAKE_STORY_MODE:-ok}"
if [ "${FAKE_STORY_MODE:-ok}" = "empty" ]; then
  : > "${LOGS}/${RUN_ID}.ndjson"
  printf '%s\n' "${RUN_ID}" > "${LOGS}/LATEST"
  exit 0
fi
cat > "${LOGS}/${RUN_ID}.ndjson" <<'ND'
{"event":"start","step":"run","title":"story"}
{"event":"start","step":"fact_1","title":"fact one"}
{"event":"assert","step":"fact_1","name":"v_is_the_centre_of_the_cell","status":"fail","observed":"6","expected":"7"}
{"event":"summary","exit":1}
ND
printf '%s\n' "${RUN_ID}" > "${LOGS}/LATEST"
exit 1
SH
chmod +x "${AL_ROOT}/scripts/e2e/appendix_l_story.sh"
rc_al=0
E2E_LOGS_ROOT="${AL_OUTER}" bash "${AL_ROOT}/scripts/exit/appendix-l-story.sh" M1 --root "${AL_ROOT}" --json \
  >"${SCRATCH}/al.out" 2>"${SCRATCH}/al.err" || rc_al=$?
check_eq "appendix_l_story_isolated_exit" "$rc_al" "0"
if [ ! -e "${AL_OUTER}/appendix_l_story" ] && python3 -B - "${SCRATCH}/al.out" <<'PY'
import json, sys
doc = json.load(open(sys.argv[1], encoding="utf-8"))
assert [b["id"] for b in doc["blocks"]] == ["fact-1"], doc
PY
then
  pass_case "appendix_l_story_isolates_e2e_logs_root"
else
  fail_case "appendix_l_story_isolates_e2e_logs_root" "outer E2E_LOGS_ROOT leaked or JSON mismatch: $(cat "${SCRATCH}/al.out" "${SCRATCH}/al.err")"
fi
rc_al_empty=0
FAKE_STORY_MODE=empty E2E_LOGS_ROOT="${AL_OUTER}" bash "${AL_ROOT}/scripts/exit/appendix-l-story.sh" M1 --root "${AL_ROOT}" --json \
  >"${SCRATCH}/al_empty.out" 2>"${SCRATCH}/al_empty.err" || rc_al_empty=$?
check_eq "appendix_l_story_empty_log_exits_3" "$rc_al_empty" "3"

# 16. scripts/session/first/step-2.sh verify-plants + compose() missing-field / zero-second parity
STUB_VAL="${SCRATCH}/stub_validate_session_record"
cat > "${STUB_VAL}" <<'PY'
#!/usr/bin/env python3
import json, sys
path = sys.argv[sys.argv.index("--file") + 1]
repo_root = sys.argv[sys.argv.index("--repo-root") + 1] if "--repo-root" in sys.argv else None
doc = json.load(open(path, encoding="utf-8"))
o = doc["observation"]
def fail(key, msg):
    print(json.dumps({"reason": "session-record-invalid", "field": key, "message": msg}))
    sys.exit(1)
if o.get("digests_equal") and (o.get("digest_here") is None or o.get("digest_here") != o.get("digest_frankensim")):
    fail("digest_here", "digests_equal requires matching digests")
if repo_root and o.get("admission_record"):
    fail("admission_record", "uncited admission record in repo")
if doc.get("verdict") == "pass":
    for k in ("peak_process_gib", "packages", "rollout_digest", "rollout_digest_frankensim", "admission_record"):
        if o.get(k) is None:
            fail(k, "the verdict is pass, and this does not hold")
    for k, lim in (("cold_check_seconds", 3600), ("warm_check_seconds", 3600), ("peak_memory_gib", 16)):
        if o.get(k) is None or o[k] > lim:
            fail(k, "the verdict is pass, and this does not hold")
print(json.dumps({"ok": True}))
PY
chmod +x "${STUB_VAL}"
rc_s2=0
FROB_VALIDATE_SESSION_BIN="${STUB_VAL}" E2E_SCRATCH_ROOT="${SCRATCH}/work_s2" \
  bash "${REPO_ROOT}/scripts/e2e/run-all.sh" \
  --scripts-dir "${REPO_ROOT}/scripts/session/first" \
  --logs-dir "${SCRATCH}/logs_s2" \
  --script step-2 --verify-plants >"${SCRATCH}/s2.out" 2>"${SCRATCH}/s2.err" || rc_s2=$?
check_eq "step2_verify_plants_passes" "$rc_s2" "0"

# Verify step-2.sh compose() handles missing rollout_here (must be fail) and cold_check_seconds=0.0 (must be pass)
S2_COMP="${SCRATCH}/s2_compose"
mkdir -p "${S2_COMP}/missing" "${S2_COMP}/zero"
if python3 -B - "${REPO_ROOT}/scripts/session/first/step-2.sh" "${S2_COMP}" "${STUB_VAL}" "${REPO_ROOT}" <<'PY'
import json, os, re, subprocess, sys, tomllib
src = open(sys.argv[1], encoding="utf-8").read()
m = re.search(r"compose\(\)\s*\{\n\s*python3 -B - .*?<<'PY'\n(.*?)\nPY\n\}", src, re.S)
assert m, "compose() body not found"
script = m.group(1)
base, val_bin, repo = sys.argv[2:5]
oracle = tomllib.load(open(os.path.join(repo, "tests/fixtures/oracle/fsim/g1_fd_digest.toml"), "rb"))["payload"]
def write_run(d, cold_s, rollout_here):
    step_c = {"exit": 0, "wall_s": cold_s, "peak_tree_rss_bytes": 2**30, "max_process_rss_bytes": 2**29}
    step_w = {"exit": 0, "wall_s": 0.0, "peak_tree_rss_bytes": 2**30, "max_process_rss_bytes": 2**29}
    sib = [{"fd": "FD-SYNTHETIC", "rev": "0" * 40, "tree_hash": None}]
    cmd = [{"name": "synthetic", "cmdline": "syn", "exit": 0, "wall_ms": 1, "stdout_digest": "0" * 64, "stderr_digest": "0" * 64}]
    parts = {
        "checks": {"cold": step_c, "warm": step_w, "counts": {"lock_packages": 1}},
        "necessity": {"necessity_salt_unset": {"exit": 101}, "salt_panic": ["synthetic"]},
        "digests": {
            "frankensim": oracle["fd_digest"], "here": oracle["fd_digest"], "first_difference": None,
            "perturbed_differs": True, "rollout_frankensim": oracle["rollout_2s_digest"],
            "rollout_here": rollout_here, "rollout_repeat_equal": True, "rollout_steps": 960,
        },
        "checks.commands": cmd, "digests.before": sib, "digests.after": sib,
    }
    for k, v in parts.items():
        json.dump(v, open(os.path.join(d, k + ".json"), "w"))
    subprocess.run([sys.executable, "-B", "-c", script, repo, d, "0" * 64, "0" * 64], check=True)
    rec = json.load(open(os.path.join(d, "record.json"), encoding="utf-8"))
    vrc = subprocess.run([val_bin, "--file", os.path.join(d, "record.json"), "--json"], capture_output=True).returncode
    return rec["verdict"], vrc
v_miss, rc_miss = write_run(os.path.join(base, "missing"), 1.5, None)
assert v_miss == "fail" and rc_miss == 0, (v_miss, rc_miss)
v_zero, rc_zero = write_run(os.path.join(base, "zero"), 0.0, oracle["rollout_2s_digest"])
assert v_zero == "pass" and rc_zero == 0, (v_zero, rc_zero)
PY
then
  pass_case "step2_compose_missing_fields_and_zero_seconds"
else
  fail_case "step2_compose_missing_fields_and_zero_seconds" "compose() parity check failed"
fi

# 17. Verify the 4 Dec-30 exit/e2e scripts' plants pass run-all.sh --verify-plants cleanly (with stubbed binaries)
STUB_OQ="${SCRATCH}/stub_open_questions"
cat > "${STUB_OQ}" <<'PY'
#!/usr/bin/env python3
import json, os, sys
cmd = sys.argv[1]
root = sys.argv[sys.argv.index("--root") + 1]
text = open(os.path.join(root, "registries/open.toml"), encoding="utf-8").read()
if cmd == "check":
    if 'default = "Assume the catalogue price"' in text:
        sys.exit(1)
    ids = [l.strip() for l in text.splitlines() if l.strip().startswith('id = "OPEN-')]
    if len(ids) != len(set(ids)):
        sys.exit(1)
    print(json.dumps({"ok": True}))
elif cmd == "default":
    print(json.dumps({"ok": True}))
elif cmd == "calendar":
    ms = sys.argv[2]
    if ms == "M0":
        print(json.dumps({"blocks": [{"id": "OPEN-SPARK-1", "reason": "silent"}], "check": "owner-calendar", "milestone": ms, "section": "", "warnings": []}))
    else:
        print(json.dumps({"blocks": [{"id": "GATE-TENFOLD-06", "reason": "device claim under default"}], "check": "owner-calendar", "milestone": ms, "section": "", "warnings": []}))
PY
chmod +x "${STUB_OQ}"
STUB_PR="${SCRATCH}/stub_principles"
cat > "${STUB_PR}" <<'PY'
#!/usr/bin/env python3
import json, sys
print(json.dumps({"blocks": [{"id": "P-1", "reason": "planted defect"}], "check": "principles", "milestone": "M0", "section": "", "warnings": []}))
PY
chmod +x "${STUB_PR}"
STUB_PM="${SCRATCH}/stub_premortem"
cat > "${STUB_PM}" <<'PY'
#!/usr/bin/env python3
import json, sys
section = "| 1 | adverse |\n| 2 | waits |\n**Failure stories:**\n| 25 | fired |\n"
print(json.dumps({"blocks": [{"id": "reason-1", "reason": "premortem-warning-unanswered: reason 1"}], "check": "premortem", "milestone": "M0", "section": section, "warnings": []}))
PY
chmod +x "${STUB_PM}"
STUB_GL="${SCRATCH}/stub_golden"
cat > "${STUB_GL}" <<'PY'
#!/usr/bin/env python3
import json, os, sys
d = sys.argv[sys.argv.index("--dir") + 1]
plan = open(os.path.join(d, "L8/plan.specimen.json"), encoding="utf-8").read()
quad = open(os.path.join(d, "L1/quad-tray.resolved.fbot.json"), encoding="utf-8").read()
findings = [{"file": "L8/plan.specimen.json", "reason": "digest mismatch"}] if '"n": 65' in plan else []
facts = [{"fact": 1, "outcome": "fail" if '"1/6 m"' in quad else "pass", "checks": [], "since": "M1", "missing": [], "title": "f1"}]
facts += [{"fact": i, "outcome": "pass", "checks": [], "since": "M1", "missing": [], "title": f"f{i}"} for i in range(2, 9)]
print(json.dumps({"findings": findings, "facts": facts, "artifacts": [], "identities": []}))
PY
chmod +x "${STUB_GL}"

for spec in \
  "owner_input_calendar:decided-by-silence:FROB_OPEN_QUESTIONS_BIN=${STUB_OQ}" \
  "owner_input_calendar:device-claim-under-default:FROB_OPEN_QUESTIONS_BIN=${STUB_OQ}" \
  "owner_input_calendar:default-adds-claim:FROB_OPEN_QUESTIONS_BIN=${STUB_OQ}" \
  "owner_input_calendar:tombstone-reused:FROB_OPEN_QUESTIONS_BIN=${STUB_OQ}" \
  "principles:deleted-test:FROB_PRINCIPLES_BIN=${STUB_PR}" \
  "principles:empty-gate:FROB_PRINCIPLES_BIN=${STUB_PR}" \
  "principles:eleven-rows:FROB_PRINCIPLES_BIN=${STUB_PR}" \
  "principles:no-record:FROB_PRINCIPLES_BIN=${STUB_PR}" \
  "premortem_exit:answer-not-required:FROB_PREMORTEM_BIN=${STUB_PM},FROB_EXIT_REVIEW_BIN=${STUB_PM}" \
  "appendix_l_story:specimen-byte:FROB_GOLDEN_BIN=${STUB_GL},FROB_EXIT_REVIEW_BIN=${STUB_GL}" \
  "appendix_l_story:story-fact:FROB_GOLDEN_BIN=${STUB_GL},FROB_EXIT_REVIEW_BIN=${STUB_GL}"
do
  IFS=':' read -r sc pl envs <<<"${spec}"
  rc_p=0
  log_dir="${SCRATCH}/logs_p_${sc}_${pl}"
  env_args=()
  IFS=',' read -ra env_pairs <<<"${envs}"
  for kv in "${env_pairs[@]}"; do env_args+=("$kv"); done
  env "${env_args[@]}" E2E_PLANT_FAILURE="${pl}" E2E_LOGS_ROOT="${log_dir}" E2E_SCRATCH_ROOT="${SCRATCH}/work_p_${sc}_${pl}" \
    bash "${REPO_ROOT}/scripts/e2e/${sc}.sh" >/dev/null 2>"${SCRATCH}/p_${sc}_${pl}.err" || rc_p=$?
  log_file="${log_dir}/${sc}/$(cat "${log_dir}/${sc}/LATEST" 2>/dev/null || true).ndjson"
  if [ "${rc_p}" -eq 1 ] && [ -f "${log_file}" ] && "${FROB_E2E_TOOL}" lint "${log_file}" >/dev/null 2>&1 \
     && python3 -B - "${log_file}" "${pl}" <<'PY'
import json, sys
rows = [json.loads(ln) for ln in open(sys.argv[1], encoding="utf-8") if ln.strip()]
fails = [r["name"] for r in rows if r.get("event") == "assert" and r.get("status") == "fail"]
assert len(fails) >= 1 and all(sys.argv[2] in n for n in fails), f"fails={fails} plant={sys.argv[2]}"
PY
  then
    pass_case "plant_${sc}_${pl}"
  else
    fail_case "plant_${sc}_${pl}" "rc=${rc_p} log=${log_file} err=$(cat "${SCRATCH}/p_${sc}_${pl}.err")"
  fi
done

printf 'SUMMARY: pass=%d fail=%d\n' "${PASS}" "${FAIL}"
[ "${FAIL}" -eq 0 ]
