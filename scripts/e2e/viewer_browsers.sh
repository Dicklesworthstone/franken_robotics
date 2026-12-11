#!/usr/bin/env bash
# e2e: bead=N32b-44 milestone=M2 labels=tether,viewer,gauntlet seed=44 needs=cpu plants=fetching-page,tampered-binary,isolation-skipped
#
# End-to-end verification of pinned headless browser builds and offline launcher (N32b-44):
#   1. Stages/verifies pinned Chromium + Firefox + Node via tools/browsers/fetch.sh --offline.
#   2. Runs unit lane viewer/build/test.mjs across both browser families and loopback isolation.
#   3. Exercises selftest.html, fetches.html negative control, tampered-binary rejection,
#      isolation-skipped honest unavailability reporting, and isolatedLoopback server check.
#   4. Logs structured STD-E2E NDJSON without claiming any gate.
#
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (AGENTS.md Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

e2e_init "viewer_browsers" "N32b-44" "$@"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] viewer_browsers.sh\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"

FETCH_SH="${E2E_REPO_ROOT}/tools/browsers/fetch.sh"
TEST_MJS="${E2E_REPO_ROOT}/viewer/build/test.mjs"
PROBE_MJS="${E2E_REPO_ROOT}/viewer/build/e2e_probe.mjs"
SCRATCH="${E2E_WORK_DIR}/scratch_viewer_browsers"
mkdir -p "${SCRATCH}"

# ---------------------------------------------------------------------------
# Step 1: Fetch / offline-verify pinned browsers against tools/browsers.lock
# ---------------------------------------------------------------------------
e2e_step "fetch_verify" "Verify pinned browsers and Node SHA-256 against tools/browsers.lock"
if ! e2e_cmd --name "browsers_fetch_stage" -- "${FETCH_SH}"; then
  exit 1
fi
e2e_cmd --name "browsers_fetch_offline" -- "${FETCH_SH}" --offline
e2e_assert_eq "browsers_fetch_offline_exit" "${E2E_LAST_EXIT}" "0"

UNAME_S="$(uname -s)"
UNAME_M="$(uname -m)"
if [ "${UNAME_S}" = "Darwin" ] && [ "${UNAME_M}" = "arm64" ]; then
  PINNED_NODE="${E2E_REPO_ROOT}/target/browsers/node-v26.15.0-macos-arm64/node-v26.15.0-darwin-arm64/bin/node"
elif [ "${UNAME_S}" = "Linux" ] && [ "${UNAME_M}" = "x86_64" ]; then
  PINNED_NODE="${E2E_REPO_ROOT}/target/browsers/node-v26.15.0-linux-x86_64/node-v26.15.0-linux-x64/bin/node"
else
  PINNED_NODE="$(command -v node)"
fi

# ---------------------------------------------------------------------------
# Step 2: Unit lane across Chromium, Firefox, negative controls, and loopback
# ---------------------------------------------------------------------------
ACTIVE_MODE="plain"
if e2e_plant "fetching-page"; then
  ACTIVE_MODE="fetching-page"
elif e2e_plant "tampered-binary"; then
  ACTIVE_MODE="tampered-binary"
elif e2e_plant "isolation-skipped"; then
  ACTIVE_MODE="isolation-skipped"
fi

if [ "${ACTIVE_MODE}" = "plain" ]; then
  e2e_step "unit_lane" "Run viewer/build/test.mjs unit suite"
  e2e_cmd --name "viewer_unit_tests" -- "${PINNED_NODE}" "${TEST_MJS}"
  e2e_assert_eq "viewer_unit_tests_exit" "${E2E_LAST_EXIT}" "0"
fi

# ---------------------------------------------------------------------------
# Step 3: Self-test, planted controls, and loopback isolation probe
# ---------------------------------------------------------------------------
e2e_step "browser_probe" "Run headless browser E2E probe (mode=${ACTIVE_MODE})"
PROBE_NDJSON="${SCRATCH}/browser_events_${ACTIVE_MODE}.ndjson"
PROBE_JSON="${SCRATCH}/summary_${ACTIVE_MODE}.json"

if [ "${ACTIVE_MODE}" = "plain" ]; then
  e2e_cmd --name "browser_e2e_plain" -- \
    "${PINNED_NODE}" "${PROBE_MJS}" --mode plain --ndjson "${PROBE_NDJSON}" --out "${PROBE_JSON}"
  e2e_assert_eq "browser_e2e_plain_exit" "${E2E_LAST_EXIT}" "0"
  SELFTEST_REQS="$("${PINNED_NODE}" -e 'const fs=require("fs");const j=JSON.parse(fs.readFileSync(process.argv[1],"utf8"));process.stdout.write(String(j.selftest_requests_attempted));' "${PROBE_JSON}")"
  SELFTEST_ERRS="$("${PINNED_NODE}" -e 'const fs=require("fs");const j=JSON.parse(fs.readFileSync(process.argv[1],"utf8"));process.stdout.write(String(j.selftest_console_errors));' "${PROBE_JSON}")"
  PLANTED_REQS="$("${PINNED_NODE}" -e 'const fs=require("fs");const j=JSON.parse(fs.readFileSync(process.argv[1],"utf8"));process.stdout.write(String(j.planted_fetch_requests_logged));' "${PROBE_JSON}")"
  PLANTED_THROWS="$("${PINNED_NODE}" -e 'const fs=require("fs");const j=JSON.parse(fs.readFileSync(process.argv[1],"utf8"));process.stdout.write(String(j.planted_throw_errors_logged));' "${PROBE_JSON}")"
  LOCK_DIGEST_OK="$("${PINNED_NODE}" -e 'const fs=require("fs");const j=JSON.parse(fs.readFileSync(process.argv[1],"utf8"));process.stdout.write(/^(blake3|sha256):[0-9a-f]{64}$/.test(j.lock_digest||"") ? "ok" : "bad");' "${PROBE_JSON}")"
  BROWSERS_READY="$("${PINNED_NODE}" -e 'const fs=require("fs");const j=JSON.parse(fs.readFileSync(process.argv[1],"utf8"));process.stdout.write(j.browsers.map(b=>b.browser+":"+b.ready+":"+b.corner_rgba.join(",")).join("|"));' "${PROBE_JSON}")"
  e2e_assert_eq "browsers_lock_digest_valid" "${LOCK_DIGEST_OK}" "ok"
  e2e_assert_eq "browsers_ready_and_corner_pixels" "${BROWSERS_READY}" "chromium:true:16,32,48,255|firefox:true:16,32,48,255"
  e2e_metric "selftest_requests_attempted" "${SELFTEST_REQS}" "count" "==" "0"
  e2e_metric "selftest_console_errors" "${SELFTEST_ERRS}" "count" "==" "0"
  e2e_metric "planted_fetch_requests_logged" "${PLANTED_REQS}" "count" ">=" "2"
  e2e_metric "planted_throw_errors_logged" "${PLANTED_THROWS}" "count" ">=" "1"

  e2e_step "negative_controls" "Verify fetching-page, tampered-binary, and isolation-skipped controls"
  e2e_expect_caught "fetching-page" -- \
    "${PINNED_NODE}" "${PROBE_MJS}" --mode fetching-page --ndjson "${SCRATCH}/ctrl_fetch.ndjson"
  e2e_expect_caught "tampered-binary" -- \
    "${PINNED_NODE}" "${PROBE_MJS}" --mode tampered-binary --ndjson "${SCRATCH}/ctrl_tamper.ndjson"
  e2e_expect_caught "isolation-skipped" -- \
    "${PINNED_NODE}" "${PROBE_MJS}" --mode isolation-skipped --ndjson "${SCRATCH}/ctrl_iso.ndjson"
else
  e2e_cmd --name "browser_e2e_plant_${ACTIVE_MODE}" --expect-exit "0,1,2" -- \
    "${PINNED_NODE}" "${PROBE_MJS}" --mode "${ACTIVE_MODE}" --ndjson "${PROBE_NDJSON}"
  e2e_assert_eq "${ACTIVE_MODE}:probe_clean_exit" "${E2E_LAST_EXIT}" "0"
fi
