#!/usr/bin/env bash
# e2e: bead=N31b-06 milestone=M4 labels=foundry,frob-foundry,frontier,m4,pilot gates=KILL-TOPOPT seed=0 timeout_s=3600 needs=cpu
#
# Registered pilot runner for PILOT-FOUNDRY-03 (N31b-06, §31.7, §31.8, §31.19, KILL-TOPOPT).
# Runs the standalone sibling-linked crate `tools/pilots/foundry_structure_stage1` against
# `../frankensim/crates/{fs-topopt[cutfem-marquee],fs-cutfem,fs-rep-mesh,fs-mesh,fs-solid,fs-modal,fs-material}`
# with zero product crate changes.
#
# Convention 15: exits 0 whenever the measurement completed cleanly and all self-checks
# and negative controls passed, whatever verdict (`falsifier-rejected`, `falsifier-holds`,
# or `inconclusive`) the measurement produces. Exits non-zero only on a broken step,
# failed self-check, or uncaught control.
#
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (AGENTS.md Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/../e2e/lib.sh"

MEASURE_ONLY="0"
PASS_ARGS=()
for arg in "$@"; do
  if [ "$arg" = "--measure-only" ]; then
    MEASURE_ONLY="1"
  else
    PASS_ARGS=(${PASS_ARGS[@]+"${PASS_ARGS[@]}"} "$arg")
  fi
done

cd "${E2E_REPO_ROOT}" || exit 2
e2e_init "pilot_foundry_structure_stage1" "N31b-06" ${PASS_ARGS[@]+"${PASS_ARGS[@]}"}
e2e_gate "KILL-TOPOPT"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] foundry_structure_stage1.sh\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"

PILOT_MANIFEST="${E2E_REPO_ROOT}/tools/pilots/foundry_structure_stage1/Cargo.toml"
PROTOCOL_FILE="${E2E_REPO_ROOT}/docs/pilots/foundry-structure-stage1.md"
TARGET_BASE="${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-n31b-06-${E2E_RUN_ID}"
CARGO_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${CARGO_TARGET_DIR:-${TARGET_BASE}/pilot}}"
mkdir -p "${CARGO_DIR}"

SCRATCH="${E2E_WORK_DIR}/scratch_foundry_structure_stage1"
mkdir -p "${SCRATCH}"

# ---------------------------------------------------------------------------
# Step 1: Self-checks (unit tests before solves)
# ---------------------------------------------------------------------------
e2e_step "self_checks" "Run tube_section_formulas, three_cases_are_distinct_instants, baseline_is_lightest_passing_stock, saving_definition, and stress/fatigue self-checks"
e2e_cmd --name "cargo_test_foundry_structure_stage1" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
  "RUSTUP_TOOLCHAIN=${RUSTUP_TOOLCHAIN:-nightly-2026-08-31}" \
  "RCH_SYNC_TIMEOUT_MS=${RCH_SYNC_TIMEOUT_MS:-450000}" \
  cargo test --locked --offline -j 2 --manifest-path "${PILOT_MANIFEST}" -- --test-threads=1
e2e_assert_eq "self_checks_exit" "${E2E_LAST_EXIT}" "0" --gate "KILL-TOPOPT"

# ---------------------------------------------------------------------------
# Step 2: Build and run registered measurement twice (seed-free determinism)
# ---------------------------------------------------------------------------
e2e_step "measurement" "Run PILOT-FOUNDRY-03 via sibling fs-topopt[cutfem-marquee], fs-rep-mesh, fs-mesh, fs-solid, fs-modal, fs-material"
PILOT_BIN="${FROB_FOUNDRY_STRUCTURE_BIN:-${CARGO_DIR}/release/foundry_structure_stage1_pilot}"
if [ ! -x "${PILOT_BIN}" ]; then
  e2e_cmd --name "cargo_build_foundry_structure_stage1" -- \
    env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
    "RUSTUP_TOOLCHAIN=${RUSTUP_TOOLCHAIN:-nightly-2026-08-31}" \
    "RCH_SYNC_TIMEOUT_MS=${RCH_SYNC_TIMEOUT_MS:-450000}" \
    cargo build --locked --offline -j 2 --release --manifest-path "${PILOT_MANIFEST}"
  e2e_assert_eq "build_pilot_exit" "${E2E_LAST_EXIT}" "0" --gate "KILL-TOPOPT"
fi
e2e_assert_file "pilot_bin_exists" "${PILOT_BIN}" --gate "KILL-TOPOPT"

RUN1_JSON="${SCRATCH}/receipt_run1.json"
RUN2_JSON="${SCRATCH}/receipt_run2.json"

e2e_cmd --name "pilot_run_1" -- \
  "${PILOT_BIN}" --protocol "${PROTOCOL_FILE}" --out-json "${RUN1_JSON}"
e2e_assert_eq "pilot_run_1_exit" "${E2E_LAST_EXIT}" "0" --gate "KILL-TOPOPT"
if [ "${E2E_LAST_EXIT}" != "0" ]; then
  exit 1
fi

e2e_cmd --name "pilot_run_2_determinism" -- \
  "${PILOT_BIN}" --protocol "${PROTOCOL_FILE}" --out-json "${RUN2_JSON}"
e2e_assert_eq "pilot_run_2_exit" "${E2E_LAST_EXIT}" "0" --gate "KILL-TOPOPT"

D1="$("${FROB_E2E_TOOL}" cmp sha256 "${RUN1_JSON}")"
D2="$("${FROB_E2E_TOOL}" cmp sha256 "${RUN2_JSON}")"
e2e_assert_digest_eq "determinism_identical_receipt" "${D1}" "${D2}" --gate "KILL-TOPOPT"

e2e_assert_json "pilot_id_exact" "/pilot_id" "PILOT-FOUNDRY-03" --gate "KILL-TOPOPT"
e2e_assert_json "protocol_blake3_exact" "/protocol_blake3" "blake3:8e3dbb290985cf4cbdcc4b0b56f9a2ae2e71cebf2325c66b5e56b0ba6ec86de2" --gate "KILL-TOPOPT"
e2e_assert_json "sibling_pin_exact" "/sibling_pin" "frankensim@c680e2250e1689ad392a75469b573a001c18a59b" --gate "KILL-TOPOPT"

M_TUBE="$(e2e_get --file "${RUN1_JSON}" /m_tube_kg)"
F_TUBE="$(e2e_get --file "${RUN1_JSON}" /f_tube_hz)"
U_TUBE="$(e2e_get --file "${RUN1_JSON}" /u_fatigue_tube)"
MESHED="$(e2e_get --file "${RUN1_JSON}" /meshed)"
VERDICT="$(e2e_get --file "${RUN1_JSON}" /verdict)"

e2e_metric "m_tube_kg" "${M_TUBE}" "kg" --observe
e2e_metric "f_tube_hz" "${F_TUBE}" "Hz" --observe
e2e_metric "u_fatigue_tube" "${U_TUBE}" "fraction" --observe

if [ "${MESHED}" = "true" ]; then
  M_OPT="$(e2e_get --file "${RUN1_JSON}" /m_opt_kg)"
  F_OPT="$(e2e_get --file "${RUN1_JSON}" /f_opt_hz)"
  U_OPT="$(e2e_get --file "${RUN1_JSON}" /u_fatigue_opt)"
  SAVING="$(e2e_get --file "${RUN1_JSON}" /saving)"
  e2e_metric "m_opt_kg" "${M_OPT}" "kg" --observe
  e2e_metric "f_opt_hz" "${F_OPT}" "Hz" ">=" "${F_TUBE}" --observe --gate "KILL-TOPOPT"
  e2e_metric "u_fatigue_opt" "${U_OPT}" "fraction" "<=" "${U_TUBE}" --observe --gate "KILL-TOPOPT"
  e2e_metric "saving_vs_5pct" "${SAVING}" "fraction" ">=" "0.05" --observe --gate "KILL-TOPOPT"
  e2e_metric "saving_vs_7pct" "${SAVING}" "fraction" ">=" "0.07" --observe --gate "KILL-TOPOPT"
fi

case "${VERDICT}" in
  falsifier-rejected|falsifier-holds|inconclusive)
    e2e_assert_eq "verdict_vocabulary_valid" "${VERDICT}" "${VERDICT}" --gate "KILL-TOPOPT"
    ;;
  *)
    e2e_assert_eq "verdict_vocabulary_valid" "${VERDICT}" "falsifier-rejected|falsifier-holds|inconclusive" --gate "KILL-TOPOPT"
    exit 1
    ;;
esac

# ---------------------------------------------------------------------------
# Step 3: Controls & known answers + edited-protocol refusal
# ---------------------------------------------------------------------------
e2e_step "controls" "Verify cantilever, planted overstress (1.25 +/- 5%), two-bar (45 deg), solid-rod potency (>30%), relaxed-constraint null, and edited-protocol refusal"
e2e_assert_json "known_answer_cantilever_ok" "/known_answers/cantilever/ok" "true" --gate "KILL-TOPOPT"
e2e_assert_json "known_answer_two_bar_ok" "/known_answers/two_bar/ok" "true" --gate "KILL-TOPOPT"
e2e_assert_json "control_independence_overstress_ok" "/controls/independence_planted_overstress/ok" "true" --gate "KILL-TOPOPT"
e2e_assert_json "control_potency_solid_rod_ok" "/controls/potency_solid_rod/ok" "true" --gate "KILL-TOPOPT"
e2e_assert_json "control_null_relaxed_ok" "/controls/null_relaxed_constraints/ok" "true" --gate "KILL-TOPOPT"

EDITED_PROTO="${SCRATCH}/foundry-structure-stage1-edited.md"
cp "${PROTOCOL_FILE}" "${EDITED_PROTO}"
printf '\n<!-- post-registration tamper -->\n' >> "${EDITED_PROTO}"
e2e_expect_caught "control_edited_protocol_refused" --gate "KILL-TOPOPT" -- \
  "${PILOT_BIN}" --protocol "${EDITED_PROTO}"
EDITED_MATCH="0"
if grep -F "protocol-edited-after-registration" "${E2E_LAST_STDERR}" >/dev/null 2>&1; then
  EDITED_MATCH="1"
fi
e2e_assert_eq "control_edited_protocol_reason" "${EDITED_MATCH}" "1" --gate "KILL-TOPOPT"

# ---------------------------------------------------------------------------
# Step 4: Native pilot register check (optional)
# ---------------------------------------------------------------------------
if [ "${MEASURE_ONLY}" = "1" ]; then
  e2e_skip "Native register and funding queries skipped under --measure-only"
  exit 0
fi

e2e_step "register_check" "Verify pilots.toml and docs/delivery/pilots.md printout"
PILOTS_TARGET="${TARGET_BASE}/conformance"
mkdir -p "${PILOTS_TARGET}"
e2e_cmd --name "pilots_check" -- \
  env "CARGO_TARGET_DIR=${PILOTS_TARGET}" "CARGO_BUILD_BUILD_DIR=${PILOTS_TARGET}" \
  cargo run --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" --offline -j 2 -p frob-conformance --example pilots -- \
  check --root "${E2E_REPO_ROOT}" --json
e2e_assert_eq "pilots_check_exit" "${E2E_LAST_EXIT}" "0" --gate "KILL-TOPOPT"

e2e_cmd --name "pilots_printout_check" -- \
  env "CARGO_TARGET_DIR=${PILOTS_TARGET}" "CARGO_BUILD_BUILD_DIR=${PILOTS_TARGET}" \
  cargo run --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" --offline -j 2 -p frob-conformance --example pilots -- \
  printout --root "${E2E_REPO_ROOT}" --check
e2e_assert_eq "pilots_printout_exit" "${E2E_LAST_EXIT}" "0" --gate "KILL-TOPOPT"
