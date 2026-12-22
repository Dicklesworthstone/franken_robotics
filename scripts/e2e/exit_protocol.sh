#!/usr/bin/env bash
# e2e: bead=N40-05 milestone=M0 labels=delivery,exit-review,gate,gauntlet,solid gates=GATE-GAUNT-01,GATE-GAUNT-10,GATE-GROUND-01 seed=1 timeout_s=600 needs=cpu plants=self-cert,nonzero-check-as-pass,missing-required-check,register-agreement-rc31,demo-mcp-unreachable
#
# End-to-end verification for the shared milestone exit protocol (`N40-05` & `N40-09`):
#   1. Validates committed `scripts/exit/checks.toml` (`frob.exitchecks/1`) and all wrapper paths.
#   2. Runs `scripts/exit/review.sh --fast-check` on an isolated synthetic scratch repository:
#      - Initial failing state -> `not exited` (exit 3).
#      - Clean M0 state (all 4 required checks passing, non-blocking warning preserved) -> `exited` (exit 0).
#      - Clean M1 state (including `register-agreement` attached at step 5 since M1, N40-09) -> `exited` (exit 0).
#      - Negative controls: RC-03 (`self-cert`), RC-62 (`nonzero-check-as-pass`), missing required
#        check (`missing-required-check`), and RC-31 (`register-agreement-rc31` blocking at M1 step 5).
#   3. Runs Rust `cargo test -p frob-conformance exit::review::` unless `--fast-offline` is set.
#
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (AGENTS.md Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

FAST_OFFLINE=0
PASSTHRU=()
for arg in "$@"; do
  if [ "${arg}" = "--fast-offline" ]; then
    FAST_OFFLINE=1
  else
    PASSTHRU+=("${arg}")
  fi
done

e2e_init "exit_protocol" "N40-05" "${PASSTHRU[@]+"${PASSTHRU[@]}"}"
e2e_gate "GATE-GAUNT-01"
e2e_gate "GATE-GAUNT-10"
e2e_gate "GATE-GROUND-01"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] exit_protocol.sh (checks.toml, review.sh clean M0/M1 + 4 negative controls + exit::review tests)\n'
  exit 77
fi

REVIEW_SH="${E2E_REPO_ROOT}/scripts/exit/review.sh"
CHECKS_TOML="${E2E_REPO_ROOT}/scripts/exit/checks.toml"

e2e_step "stage0_repo_files" "Verify scripts/exit/review.sh, checks.toml, and attached wrappers exist"
e2e_assert_file "review_sh_exists" "${REVIEW_SH}"
e2e_assert_file "checks_toml_exists" "${CHECKS_TOML}"
for w in demo-step3.sh firewall.sh register-agreement.sh close-audit.sh risk-review.sh risks-complete.sh owner-calendar.sh open-complete.sh moonshot-cap.sh; do
  e2e_assert_file "wrapper_${w}" "${E2E_REPO_ROOT}/scripts/exit/${w}"
done

# Ensure demo-step3 runs the real compiled `exit_review check-demo-step3` binary whenever
# not in build-free `--fast-offline` mode (so AC3 and the `demo-mcp-unreachable` plant
# execute the real Rust `eval_demo_step3_check` -> `check_demo_cli_and_mcp_reachability`).
if [ "${FAST_OFFLINE}" = "0" ]; then
  TARGET_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${CARGO_TARGET_DIR:-${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-exit-proto}}"
  mkdir -p "${TARGET_DIR}"
  if [ -z "${FROB_EXIT_REVIEW_BIN:-}" ] || [ ! -x "${FROB_EXIT_REVIEW_BIN}" ]; then
    CARGO_TARGET_DIR="${TARGET_DIR}" \
      cargo build --offline --config profile.dev.debug=0 --config profile.test.debug=0 -j 1 \
        --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" -p frob-conformance --example exit_review >/dev/null
    export FROB_EXIT_REVIEW_BIN="${TARGET_DIR}/debug/examples/exit_review"
  fi
  unset FROB_DEMO_STEP3_FAST_CHECK
else
  export FROB_DEMO_STEP3_FAST_CHECK=1
fi
unset FROB_DEMO_STEP3_RUNS

# Helper to populate an isolated synthetic scratch repository under E2E_WORK_DIR.
build_scratch_repo() {
  local sroot="$1"
  local mode="$2"
  mkdir -p "${sroot}/scripts/exit" "${sroot}/registries" "${sroot}/target/exit/M0" "${sroot}/target/exit/M1"

  cp "${E2E_REPO_ROOT}/registries/verbs.toml" "${sroot}/registries/verbs.toml"
  cp "${E2E_REPO_ROOT}/scripts/exit/demo-step3.sh" "${sroot}/scripts/exit/demo-step3.sh"
  chmod +x "${sroot}/scripts/exit/demo-step3.sh"

  if [ "${mode}" = "demo-mcp-unreachable" ]; then
    cat > "${sroot}/target/exit/M0/demo_runs.json" <<'JSON'
[{"demo_id":"ns-01","command":"frob sim run g1 --tier referee --key demo --json","cli_passed":true,"mcp_reachable":false,"mcp_error":"tool sim_run missing from tools/list"}]
JSON
    cp "${sroot}/target/exit/M0/demo_runs.json" "${sroot}/target/exit/M1/demo_runs.json"
  elif [ "${mode}" != "demo-missing-runs" ]; then
    cat > "${sroot}/target/exit/M0/demo_runs.json" <<'JSON'
[{"demo_id":"ns-01","command":"frob sim run g1 --tier referee --key demo --json","cli_passed":true,"mcp_reachable":true}]
JSON
    cp "${sroot}/target/exit/M0/demo_runs.json" "${sroot}/target/exit/M1/demo_runs.json"
  fi

  cat > "${sroot}/scripts/exit/pass_check.sh" <<'SH'
#!/usr/bin/env bash
set -euo pipefail
ms="$1"
printf '{"check":"pass","milestone":"%s","section":"All checks green.","blocks":[],"warnings":[{"id":"W-ADV","text":"advisory note"}]}\n' "${ms}"
SH
  chmod +x "${sroot}/scripts/exit/pass_check.sh"

  cat > "${sroot}/scripts/exit/block_check.sh" <<'SH'
#!/usr/bin/env bash
set -euo pipefail
ms="$1"
printf '{"check":"register-agreement","milestone":"%s","section":"RC-31 row without owner","blocks":[{"id":"GATE-SYNTH-01","reason":"row-without-owner (RC-31)"}],"warnings":[]}\n' "${ms}"
SH
  chmod +x "${sroot}/scripts/exit/block_check.sh"

  cat > "${sroot}/scripts/exit/rc62_silent_fail.sh" <<'SH'
#!/usr/bin/env bash
exit 1
SH
  chmod +x "${sroot}/scripts/exit/rc62_silent_fail.sh"

  local reg_cmd="scripts/exit/pass_check.sh"
  local fw_cmd="scripts/exit/pass_check.sh"
  if [ "${mode}" = "rc31" ]; then
    reg_cmd="scripts/exit/block_check.sh"
  elif [ "${mode}" = "rc62" ]; then
    fw_cmd="scripts/exit/rc62_silent_fail.sh"
  fi

  cat > "${sroot}/scripts/exit/checks.toml" <<TOML
schema = "frob.exitchecks/1"

[[check]]
id = "demo-step3"
owner = "N40-05"
step = 3
command = "scripts/exit/demo-step3.sh"
since = "M0"
after = ""

[[check]]
id = "firewall"
owner = "N40-07"
step = 5
command = "${fw_cmd}"
since = "M0"
after = ""

[[check]]
id = "register-agreement"
owner = "N40-09"
step = 5
command = "${reg_cmd}"
since = "M1"
after = ""

[[check]]
id = "risk-review"
owner = "N41-01"
step = 9
command = "scripts/exit/pass_check.sh"
since = "M0"
after = ""

[[check]]
id = "moonshot-cap"
owner = "N10a-02"
step = 11
command = "scripts/exit/pass_check.sh"
since = "M0"
after = ""
TOML

  if [ "${mode}" != "missing-required" ]; then
    cat >> "${sroot}/scripts/exit/checks.toml" <<'TOML'

[[check]]
id = "owner-calendar"
owner = "N40-35"
step = 10
command = "scripts/exit/pass_check.sh"
since = "M0"
after = ""
TOML
  fi
}

# ---------------------------------------------------------------------------
# Planted negative-control lanes (`--verify-plants`)
# ---------------------------------------------------------------------------
if e2e_plant "self-cert"; then
  e2e_step "plant_self_cert" "Plant reviewer session matching implementers (RC-03, must fail)"
  SROOT="${E2E_WORK_DIR}/plant_self_cert"
  build_scratch_repo "${SROOT}" "clean"
  e2e_cmd --name "review_plant_self-cert" -- \
    bash "${REVIEW_SH}" M0 --root "${SROOT}" --reviewer session:alice \
      --implementers session:alice,session:bob --out-dir "${SROOT}/out" --json --fast-check
  e2e_assert_eq "review_exited_self-cert" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

if e2e_plant "nonzero-check-as-pass"; then
  e2e_step "plant_rc62" "Plant attached check exiting 1 with empty stdout (RC-62, must fail)"
  SROOT="${E2E_WORK_DIR}/plant_rc62"
  build_scratch_repo "${SROOT}" "rc62"
  e2e_cmd --name "review_plant_nonzero-check-as-pass" -- \
    bash "${REVIEW_SH}" M0 --root "${SROOT}" --reviewer session:fresh \
      --out-dir "${SROOT}/out" --json --fast-check
  e2e_assert_eq "review_exited_nonzero-check-as-pass" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

if e2e_plant "missing-required-check"; then
  e2e_step "plant_missing_required" "Plant checks.toml missing required owner-calendar check (must fail)"
  SROOT="${E2E_WORK_DIR}/plant_missing_req"
  build_scratch_repo "${SROOT}" "missing-required"
  e2e_cmd --name "review_plant_missing-required-check" -- \
    bash "${REVIEW_SH}" M0 --root "${SROOT}" --reviewer session:fresh \
      --out-dir "${SROOT}/out" --json --fast-check
  e2e_assert_eq "review_exited_missing-required-check" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

if e2e_plant "register-agreement-rc31"; then
  e2e_step "plant_rc31" "Plant RC-31 row-without-owner block from register-agreement at M1 step 5 (must fail)"
  SROOT="${E2E_WORK_DIR}/plant_rc31"
  build_scratch_repo "${SROOT}" "rc31"
  e2e_cmd --name "review_plant_register-agreement-rc31" -- \
    bash "${REVIEW_SH}" M1 --root "${SROOT}" --reviewer session:fresh \
      --out-dir "${SROOT}/out" --json --fast-check
  e2e_assert_eq "review_exited_register-agreement-rc31" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

if e2e_plant "demo-mcp-unreachable"; then
  e2e_step "plant_demo_mcp_unreachable" "Plant AC3 demo passing CLI while MCP tool is unreachable (must fail)"
  SROOT="${E2E_WORK_DIR}/plant_demo_mcp"
  build_scratch_repo "${SROOT}" "demo-mcp-unreachable"
  e2e_cmd --name "review_plant_demo-mcp-unreachable" -- \
    bash "${REVIEW_SH}" M0 --root "${SROOT}" --reviewer session:fresh \
      --out-dir "${SROOT}/out" --json --fast-check
  e2e_assert_eq "review_exited_demo-mcp-unreachable" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

# ---------------------------------------------------------------------------
# Stage 1: Synthetic clean M0 & M1 runs + live negative controls via review.sh
# ---------------------------------------------------------------------------
e2e_step "stage1_clean_m0_and_m1" "Run review.sh on clean synthetic M0 and M1 (with register-agreement step 5)"
SROOT_CLEAN="${E2E_WORK_DIR}/scratch_clean"
build_scratch_repo "${SROOT_CLEAN}" "clean"

e2e_cmd --name "review_m0_clean" -- \
  bash "${REVIEW_SH}" M0 --root "${SROOT_CLEAN}" --reviewer session:fresh \
    --implementers session:impl --out-dir "${SROOT_CLEAN}/out_m0" --json --fast-check
e2e_assert_eq "review_m0_clean_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "review_m0_schema" "/schema" "frob.exitrecord/1"
e2e_assert_json "review_m0_verdict" "/verdict" "exited"
e2e_assert_json "review_m0_reality" "/reality" "reality: no-claim"
e2e_assert_file "review_m0_exit_md" "${SROOT_CLEAN}/out_m0/EXIT.md"

e2e_cmd --name "review_m1_clean" -- \
  bash "${REVIEW_SH}" M1 --root "${SROOT_CLEAN}" --reviewer session:fresh \
    --implementers session:impl --out-dir "${SROOT_CLEAN}/out_m1" --json --fast-check
e2e_assert_eq "review_m1_clean_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "review_m1_verdict" "/verdict" "exited"
e2e_assert_json "review_m1_checks_include_reg_agreement" "/checks_run/2" "register-agreement"

e2e_step "stage2_negative_controls" "Verify RC-03, RC-62, missing-required, RC-31, and AC3 demo-mcp-unreachable are caught by review.sh"
SROOT_RC62="${E2E_WORK_DIR}/scratch_rc62"
build_scratch_repo "${SROOT_RC62}" "rc62"
e2e_expect_caught "rc62_nonzero_check" --gate GATE-GAUNT-10 -- \
  bash "${REVIEW_SH}" M0 --root "${SROOT_RC62}" --reviewer session:fresh \
    --out-dir "${SROOT_RC62}/out" --json --fast-check

SROOT_MISSING="${E2E_WORK_DIR}/scratch_missing"
build_scratch_repo "${SROOT_MISSING}" "missing-required"
e2e_expect_caught "missing_required_owner_calendar" --gate GATE-GAUNT-10 -- \
  bash "${REVIEW_SH}" M0 --root "${SROOT_MISSING}" --reviewer session:fresh \
    --out-dir "${SROOT_MISSING}/out" --json --fast-check

SROOT_RC31="${E2E_WORK_DIR}/scratch_rc31"
build_scratch_repo "${SROOT_RC31}" "rc31"
e2e_expect_caught "n40_09_rc31_blocking_at_m1_step5" --gate GATE-GAUNT-10 -- \
  bash "${REVIEW_SH}" M1 --root "${SROOT_RC31}" --reviewer session:fresh \
    --out-dir "${SROOT_RC31}/out" --json --fast-check

e2e_expect_caught "rc03_self_certified_reviewer" --gate GATE-GAUNT-01 -- \
  bash "${REVIEW_SH}" M0 --root "${SROOT_CLEAN}" --reviewer session:impl \
    --implementers session:impl --out-dir "${SROOT_CLEAN}/out_sc" --json --fast-check

SROOT_DEMO_MCP="${E2E_WORK_DIR}/scratch_demo_mcp"
build_scratch_repo "${SROOT_DEMO_MCP}" "demo-mcp-unreachable"
e2e_expect_caught "ac3_demo_mcp_unreachable" --gate GATE-GAUNT-10 -- \
  bash "${REVIEW_SH}" M0 --root "${SROOT_DEMO_MCP}" --reviewer session:fresh \
    --out-dir "${SROOT_DEMO_MCP}/out" --json --fast-check

SROOT_DEMO_MISSING="${E2E_WORK_DIR}/scratch_demo_missing"
build_scratch_repo "${SROOT_DEMO_MISSING}" "demo-missing-runs"
e2e_expect_caught "ac3_demo_missing_runs_is_not_run" --gate GATE-GAUNT-10 -- \
  bash "${REVIEW_SH}" M0 --root "${SROOT_DEMO_MISSING}" --reviewer session:fresh \
    --out-dir "${SROOT_DEMO_MISSING}/out" --json --fast-check

# RC-18 / GATE-GROUND-01: missing reality: line refused (through the real exit_review binary in live mode).
if [ "${FAST_OFFLINE}" = "0" ] && [ -n "${FROB_EXIT_REVIEW_BIN:-}" ] && [ -x "${FROB_EXIT_REVIEW_BIN}" ]; then
  e2e_expect_caught "rc18_missing_reality_line" --gate GATE-GROUND-01 -- \
    "${FROB_EXIT_REVIEW_BIN}" run M0 --root "${SROOT_CLEAN}" --reviewer session:fresh \
      --out-dir "${SROOT_CLEAN}/out_rc18" --reality "" --json
else
  e2e_expect_caught "rc18_missing_reality_line" --gate GATE-GROUND-01 -- \
    bash "${REVIEW_SH}" M0 --root "${SROOT_CLEAN}" --reviewer session:fresh \
      --out-dir "${SROOT_CLEAN}/out_rc18" --reality "" --json --fast-check
fi

# ---------------------------------------------------------------------------
# Stage 3: Rust unit test suite (`exit::review::`)
# ---------------------------------------------------------------------------
if [ "${FAST_OFFLINE}" = "0" ]; then
  e2e_step "stage3_rust_unit_tests" "Run cargo test -p frob-conformance exit::review::"
  MANIFEST="${E2E_REPO_ROOT}/Cargo.toml"
  TARGET_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${CARGO_TARGET_DIR:-${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-exit-proto}}"
  mkdir -p "${TARGET_DIR}"
  e2e_cmd --name "cargo_test_exit_review" -- \
    env "CARGO_TARGET_DIR=${TARGET_DIR}" \
    cargo test --offline --config profile.dev.debug=0 --config profile.test.debug=0 -j 1 \
      --manifest-path "${MANIFEST}" -p frob-conformance --lib exit::review::
  e2e_assert_eq "exit_review_unit_tests_exit" "${E2E_LAST_EXIT}" "0"
fi
