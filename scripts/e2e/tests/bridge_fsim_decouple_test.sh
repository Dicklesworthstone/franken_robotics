#!/usr/bin/env bash
# Build-free self-test for scripts/e2e/bridge_fsim_decouple.sh (UBR-03).
# Exercises dry-run preview, manifest decoupling, libtest exact-count verifier,
# FROB-REF-790 CLI envelope verifier, and Stage 7 AC4 stack-lockstep verifier
# (both live repository inputs and planted negative controls) without invoking
# cargo build or deleting any file (AGENTS.md Rule 6).

set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd -P)"
cd "${REPO_ROOT}" || exit 2

# shellcheck source=scripts/e2e/bridge_fsim_decouple.sh
source "${REPO_ROOT}/scripts/e2e/bridge_fsim_decouple.sh"

PASS_COUNT=0
FAIL_COUNT=0

pass_case() {
  PASS_COUNT=$((PASS_COUNT + 1))
  printf 'PASS  %s\n' "$1"
}

fail_case() {
  FAIL_COUNT=$((FAIL_COUNT + 1))
  printf 'FAIL  %s: %s\n' "$1" "$2" >&2
}

expect_ok() {
  local name="$1"
  shift
  if "$@" >/dev/null 2>&1; then
    pass_case "${name}"
  else
    fail_case "${name}" "command exited non-zero: $*"
  fi
}

expect_fail() {
  local name="$1"
  shift
  if "$@" >/dev/null 2>&1; then
    fail_case "${name}" "command unexpectedly exited 0: $*"
  else
    pass_case "${name}"
  fi
}

SCRATCH="$(mktemp -d "${TMPDIR:-/tmp}/frob-ubr03-selftest.XXXXXXXX")"

# 1. Dry-run preview works with both --dry-run and E2E_DRY_RUN=1 (exit 77, no build).
preview_ok() {
  local rc=0 out=""
  out="$(bash "${REPO_ROOT}/scripts/e2e/bridge_fsim_decouple.sh" "$@")" || rc=$?
  [ "${rc}" -eq 77 ] && [ "${out}" = "[dry-run] bridge_fsim_decouple.sh" ]
}
expect_ok "dry_run_flag_exits_77" preview_ok --dry-run
expect_ok "dry_run_env_exits_77" env E2E_DRY_RUN=1 bash -c '
  rc=0
  out="$(bash "$1/scripts/e2e/bridge_fsim_decouple.sh")" || rc=$?
  [ "$rc" -eq 77 ] && [ "$out" = "[dry-run] bridge_fsim_decouple.sh" ]
' _ "${REPO_ROOT}"

# 2. Stage 1 manifest decouple check: real repo passes; planted default=["referee"] fails.
PY_MANIFEST="${SCRATCH}/manifest_decouple_check.py"
ubr03_write_manifest_decouple_check "${PY_MANIFEST}"
expect_ok "stage1_real_manifests_pass" python3 -B "${PY_MANIFEST}" "${REPO_ROOT}"

PLANTED_REPO="${SCRATCH}/planted_manifest_repo"
mkdir -p "${PLANTED_REPO}/crates/frob-verbs" "${PLANTED_REPO}/crates/frob-cli"
cp "${REPO_ROOT}/crates/frob-cli/Cargo.toml" "${PLANTED_REPO}/crates/frob-cli/Cargo.toml"
python3 -B -c '
import sys
from pathlib import Path
src = Path(sys.argv[1]).read_text(encoding="utf-8")
mut = src.replace("default = [\"handlers\"]", "default = [\"referee\"]", 1)
assert mut != src
Path(sys.argv[2]).write_text(mut, encoding="utf-8")
' "${REPO_ROOT}/crates/frob-verbs/Cargo.toml" "${PLANTED_REPO}/crates/frob-verbs/Cargo.toml"
expect_fail "stage1_planted_default_referee_fails" python3 -B "${PY_MANIFEST}" "${PLANTED_REPO}"

PLANTED_METER_REPO="${SCRATCH}/planted_meter_repo"
mkdir -p "${PLANTED_METER_REPO}/crates/frob-verbs" "${PLANTED_METER_REPO}/crates/frob-cli"
cp "${REPO_ROOT}/crates/frob-cli/Cargo.toml" "${PLANTED_METER_REPO}/crates/frob-cli/Cargo.toml"
python3 -B -c '
import sys
from pathlib import Path
src = Path(sys.argv[1]).read_text(encoding="utf-8")
mut = src.replace("handlers = [", "handlers = [\"meter\", ", 1)
assert mut != src
Path(sys.argv[2]).write_text(mut, encoding="utf-8")
' "${REPO_ROOT}/crates/frob-verbs/Cargo.toml" "${PLANTED_METER_REPO}/crates/frob-verbs/Cargo.toml"
expect_fail "stage1_planted_handlers_meter_fails" python3 -B "${PY_MANIFEST}" "${PLANTED_METER_REPO}"

# 3. Stage 4 libtest exact-count verifier: real 1/1 passes; 0-run misspelled filter & ignored fail.
PY_LIBTEST="${SCRATCH}/verify_libtest_exact.py"
ubr03_write_verify_libtest_exact "${PY_LIBTEST}"
EXP_TEST="handlers::sim_run::without_referee_tests::sim_run_without_referee_feature_returns_790"
printf '%s: test\n' "${EXP_TEST}" > "${SCRATCH}/list_ok.txt"
printf 'running 1 test\ntest %s ... ok\n\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 99 filtered out\n' "${EXP_TEST}" > "${SCRATCH}/run_ok.txt"
: > "${SCRATCH}/list_empty.txt"
printf 'running 0 tests\n\ntest result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 100 filtered out\n' > "${SCRATCH}/run_zero.txt"
printf 'running 1 test\ntest %s ... ignored\n\ntest result: ok. 0 passed; 0 failed; 1 ignored; 0 measured; 99 filtered out\n' "${EXP_TEST}" > "${SCRATCH}/run_ignored.txt"

expect_ok "stage4_libtest_exact_ok" python3 -B "${PY_LIBTEST}" "ok" "frob-verbs --lib" "default" "${EXP_TEST}" "${SCRATCH}/list_ok.txt" "${SCRATCH}/run_ok.txt" "0"
expect_fail "stage4_libtest_zero_run_rejected" python3 -B "${PY_LIBTEST}" "zero" "frob-verbs --lib" "default" "${EXP_TEST}" "${SCRATCH}/list_empty.txt" "${SCRATCH}/run_zero.txt" "0"
expect_fail "stage4_libtest_ignored_rejected" python3 -B "${PY_LIBTEST}" "ign" "frob-verbs --lib" "default" "${EXP_TEST}" "${SCRATCH}/list_ok.txt" "${SCRATCH}/run_ignored.txt" "0"
expect_fail "stage4_libtest_nonzero_exit_rejected" python3 -B "${PY_LIBTEST}" "rc101" "frob-verbs --lib" "default" "${EXP_TEST}" "${SCRATCH}/list_ok.txt" "${SCRATCH}/run_ok.txt" "101"

# 4. Stage 4 FROB-REF-790 CLI envelope verifier: valid envelope passes; wrong code/exit/multi-doc fail.
PY_790="${SCRATCH}/verify_790_cli.py"
ubr03_write_verify_790_cli "${PY_790}"
: > "${SCRATCH}/empty.err"
cat > "${SCRATCH}/env_790_ok.json" <<'JSON'
{"schema":"frob.envelope/1","ok":false,"exit":5,"verb":"sim.run","refusal":{"code":"FROB-REF-790","pointer":"foundation/referee/compiled","observed":"none","required":"referee"}}
JSON
cat > "${SCRATCH}/env_724_wrong.json" <<'JSON'
{"schema":"frob.envelope/1","ok":false,"exit":5,"verb":"sim.run","refusal":{"code":"FROB-REF-724","pointer":"foundation/referee/compiled","observed":"none","required":"referee"}}
JSON
cat "${SCRATCH}/env_790_ok.json" "${SCRATCH}/env_790_ok.json" > "${SCRATCH}/env_790_double.json"

expect_ok "stage4_790_envelope_ok" python3 -B "${PY_790}" "frob" "${SCRATCH}/env_790_ok.json" "${SCRATCH}/empty.err" "5"
expect_fail "stage4_790_wrong_code_rejected" python3 -B "${PY_790}" "frob" "${SCRATCH}/env_724_wrong.json" "${SCRATCH}/empty.err" "5"
expect_fail "stage4_790_wrong_exit_rejected" python3 -B "${PY_790}" "frob" "${SCRATCH}/env_790_ok.json" "${SCRATCH}/empty.err" "0"
expect_fail "stage4_790_double_envelope_rejected" python3 -B "${PY_790}" "frob" "${SCRATCH}/env_790_double.json" "${SCRATCH}/empty.err" "5"

# 5. Stage 6 KILL-FSIM ledger entry present.
expect_ok "stage6_ledger_ubr03_present" bash -c '
  hits="$(grep -c "UBR-03: 2026-11-26..29 sibling churn" "$1/docs/delivery/kill-fsim/ledger.toml" || true)"
  [ "$hits" -eq 1 ]
' _ "${REPO_ROOT}"

# 6. Stage 7 AC4 stack lockstep verifier: live workspace metadata (--no-deps in the shared
# checkout where live siblings may sit ahead of lock pins; bridge_fsim_decouple.sh Stage 7
# runs full `cargo metadata --locked --offline` without `--no-deps`) + live receipts/HEAD.
PY_STACK="${SCRATCH}/verify_stack_lockstep.py"
ubr03_write_verify_stack_lockstep "${PY_STACK}"

META_LIVE="${SCRATCH}/metadata_live.json"
META_RC=0
cargo metadata --format-version 1 --locked --offline --no-deps --manifest-path "${REPO_ROOT}/Cargo.toml" > "${META_LIVE}" 2>"${SCRATCH}/metadata_live.err" || META_RC=$?
if [ "${META_RC}" -eq 0 ]; then
  pass_case "stage7_live_cargo_metadata_locked_offline_no_deps"
else
  fail_case "stage7_live_cargo_metadata_locked_offline_no_deps" "cargo metadata --no-deps exited ${META_RC}"
fi

cat > "${SCRATCH}/xt_clean.json" <<'JSON'
{"schema":"frob.xtask.report/1","check":"check-stack","findings":[]}
JSON
cat > "${SCRATCH}/xt_unadmitted_only.json" <<'JSON'
{"schema":"frob.xtask.report/1","check":"check-stack","findings":[{"rule":"stack.admission","subject":"FD-FT","path":"franken-stack.lock","message":"unadmitted-use: FD-FT has no passing admission record"}]}
JSON
cat > "${SCRATCH}/xt_admission_stale.json" <<'JSON'
{"schema":"frob.xtask.report/1","check":"check-stack","findings":[{"rule":"stack.admission","subject":"FD-FSIM","path":"franken-stack.lock","message":"admission-stale: INT-FSIM-01 record predates pin"}]}
JSON
cat > "${SCRATCH}/xt_lockfile_changed.json" <<'JSON'
{"schema":"frob.xtask.report/1","check":"check-stack","findings":[{"rule":"stack.lockfile","subject":"core","path":"Cargo.lock","message":"lockfile-changed: hash mismatch"}]}
JSON
cat > "${SCRATCH}/xt_lock_edited.json" <<'JSON'
{"schema":"frob.xtask.report/1","check":"check-stack","findings":[{"rule":"stack.pin","subject":"FD-FSIM","path":"franken-stack.lock","message":"lock-edited: FD-FSIM changed without a new receipt"}]}
JSON
cat > "${SCRATCH}/xt_off_pin.json" <<'JSON'
{"schema":"frob.xtask.report/1","check":"check-stack","findings":[{"rule":"stack.pin","subject":"FD-FMCP","path":"franken-stack.lock","message":"off-pin: FD-FMCP checkout advanced"}]}
JSON

expect_ok "stage7_live_receipt_clean_check_stack" python3 -B "${PY_STACK}" "${REPO_ROOT}" "${META_LIVE}" "${META_RC}" "${SCRATCH}/xt_clean.json" "0"
expect_ok "stage7_live_receipt_unadmitted_use_tolerated" python3 -B "${PY_STACK}" "${REPO_ROOT}" "${META_LIVE}" "${META_RC}" "${SCRATCH}/xt_unadmitted_only.json" "2"
expect_ok "stage7_live_receipt_off_pin_nonstrict_tolerated" python3 -B "${PY_STACK}" "${REPO_ROOT}" "${META_LIVE}" "${META_RC}" "${SCRATCH}/xt_off_pin.json" "2"
expect_fail "stage7_off_pin_rejected_with_strict_pins" python3 -B "${PY_STACK}" "${REPO_ROOT}" "${META_LIVE}" "${META_RC}" "${SCRATCH}/xt_off_pin.json" "2" --strict-pins
expect_fail "stage7_metadata_nonzero_rejected" python3 -B "${PY_STACK}" "${REPO_ROOT}" "${META_LIVE}" "101" "${SCRATCH}/xt_clean.json" "0"
expect_fail "stage7_admission_stale_rejected" python3 -B "${PY_STACK}" "${REPO_ROOT}" "${META_LIVE}" "${META_RC}" "${SCRATCH}/xt_admission_stale.json" "2"
expect_fail "stage7_lockfile_changed_rejected" python3 -B "${PY_STACK}" "${REPO_ROOT}" "${META_LIVE}" "${META_RC}" "${SCRATCH}/xt_lockfile_changed.json" "2"
expect_fail "stage7_lock_edited_rejected" python3 -B "${PY_STACK}" "${REPO_ROOT}" "${META_LIVE}" "${META_RC}" "${SCRATCH}/xt_lock_edited.json" "2"
expect_fail "stage7_exit2_empty_findings_rejected" python3 -B "${PY_STACK}" "${REPO_ROOT}" "${META_LIVE}" "${META_RC}" "${SCRATCH}/xt_clean.json" "2"
expect_fail "stage7_exit0_nonempty_findings_rejected" python3 -B "${PY_STACK}" "${REPO_ROOT}" "${META_LIVE}" "${META_RC}" "${SCRATCH}/xt_unadmitted_only.json" "0"
expect_fail "stage7_xtask_exit1_rejected" python3 -B "${PY_STACK}" "${REPO_ROOT}" "${META_LIVE}" "${META_RC}" "${SCRATCH}/xt_clean.json" "1"

# Planted stale receipt (core hash mismatch & package count mismatch) rejected.
python3 -B -c '
import json, sys
from pathlib import Path
repo, dst_hash, dst_pkg = Path(sys.argv[1]), Path(sys.argv[2]), Path(sys.argv[3])
head = (repo / "receipts/HEAD").read_text(encoding="utf-8").strip()
base = json.loads((repo / "receipts" / f"{head}.json").read_text(encoding="utf-8"))
rec_hash = json.loads(json.dumps(base))
for lf in rec_hash["lockfiles"]:
    if lf["workspace"] == "core":
        lf["hash"] = "0" * 64
dst_hash.write_text(json.dumps(rec_hash, sort_keys=True), encoding="utf-8")
rec_pkg = json.loads(json.dumps(base))
for lf in rec_pkg["lockfiles"]:
    if lf["workspace"] == "core":
        lf["packages"] = 233
dst_pkg.write_text(json.dumps(rec_pkg, sort_keys=True), encoding="utf-8")
' "${REPO_ROOT}" "${SCRATCH}/stale_hash_receipt.json" "${SCRATCH}/stale_pkg_receipt.json"

expect_fail "stage7_stale_receipt_hash_rejected" python3 -B "${PY_STACK}" "${REPO_ROOT}" "${META_LIVE}" "${META_RC}" "${SCRATCH}/xt_clean.json" "0" --receipt-override "${SCRATCH}/stale_hash_receipt.json"
expect_fail "stage7_stale_receipt_pkg_count_rejected" python3 -B "${PY_STACK}" "${REPO_ROOT}" "${META_LIVE}" "${META_RC}" "${SCRATCH}/xt_clean.json" "0" --receipt-override "${SCRATCH}/stale_pkg_receipt.json"

# Pure-Python BLAKE3 fallback matches b3sum on Cargo.lock byte-for-byte.
expect_ok "stage7_pure_py_blake3_matches_b3sum" python3 -B -c '
import importlib.util, shutil, subprocess, sys
from pathlib import Path
spec = importlib.util.spec_from_file_location("vsl", sys.argv[1])
mod = importlib.util.module_from_spec(spec)
spec.loader.exec_module(mod)
lock = Path(sys.argv[2])
py_digest = mod._blake3_pure_py(lock.read_bytes())
b3bin = shutil.which("b3sum")
assert b3bin, "b3sum not installed"
cli_digest = subprocess.check_output([b3bin, "--no-names", str(lock)]).decode("ascii").strip()
assert py_digest == cli_digest, (py_digest, cli_digest)
' "${PY_STACK}" "${REPO_ROOT}/Cargo.lock"

printf 'SUMMARY: pass=%d fail=%d\n' "${PASS_COUNT}" "${FAIL_COUNT}"
[ "${FAIL_COUNT}" -eq 0 ]
