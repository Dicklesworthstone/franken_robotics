#!/usr/bin/env bash
# e2e: bead=N19b-07 milestone=M6 labels=frob-scene,frontier,habitat,m6,pilot gates=KILL-ADVECT seed=0 timeout_s=600 needs=cpu plants=no-tracking-box,worked-positive-box,edited-protocol
#
# Registered pilot runner for PILOT-HAB-02 (N19b-07, WP-73, BD-413, §19.10.3, KILL-ADVECT).
# Runs the standalone exact-rational program `tools/pilots/film_tracking` over the frozen
# admitted parameter box and both planted negative/positive control boxes.
#
# Convention 15: exits 0 whenever the measurement completed cleanly, all self-checks and
# negative controls passed, and the register/funding queries verified, whatever verdict
# (`falsifier-rejected` or `falsifier-holds`) the admitted box produces.
#
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (AGENTS.md Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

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
e2e_init "pilot_film_tracking" "N19b-07" ${PASS_ARGS[@]+"${PASS_ARGS[@]}"}
e2e_gate "KILL-ADVECT"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] pilot_film_tracking.sh\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"

PILOT_MANIFEST="${E2E_REPO_ROOT}/tools/pilots/film_tracking/Cargo.toml"
PROTOCOL_FILE="${E2E_REPO_ROOT}/docs/pilots/hab-film-tracking.md"
TARGET_BASE="${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-n19b-07-${E2E_RUN_ID}"
CARGO_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${CARGO_TARGET_DIR:-${TARGET_BASE}/pilot}}"
mkdir -p "${CARGO_DIR}"

SCRATCH="${E2E_WORK_DIR}/scratch_film_tracking"
mkdir -p "${SCRATCH}"

# ---------------------------------------------------------------------------
# Step 1: Self-checks (exact rational unit tests)
# ---------------------------------------------------------------------------
e2e_step "self_checks" "Run worked_point, boundary_is_inclusive, no_tracking, monotone (1e4 triples), and closed_form unit tests"
e2e_cmd --name "cargo_test_film_tracking" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
  "RUSTUP_TOOLCHAIN=${RUSTUP_TOOLCHAIN:-nightly-2026-08-31}" \
  cargo test --locked --offline -j 2 --manifest-path "${PILOT_MANIFEST}" -- --test-threads=1
e2e_assert_eq "self_checks_exit" "${E2E_LAST_EXIT}" "0" --gate "KILL-ADVECT"

# ---------------------------------------------------------------------------
# Step 2: Run admitted box twice (byte-identical exact rational determinism)
# ---------------------------------------------------------------------------
e2e_step "admitted_box" "Assumed h_c in [5,100] um, f in [0.10,0.90], sigma in [1,20] um (pending OPEN-HAB-8), wheel radii {50,60,75,100,150} mm"
PILOT_BIN="${FROB_FILM_TRACKING_BIN:-${CARGO_DIR}/release/film_tracking_pilot}"
if [ ! -x "${PILOT_BIN}" ]; then
  e2e_cmd --name "cargo_build_film_tracking" -- \
    env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
    "RUSTUP_TOOLCHAIN=${RUSTUP_TOOLCHAIN:-nightly-2026-08-31}" \
    cargo build --locked --offline -j 2 --release --manifest-path "${PILOT_MANIFEST}"
  e2e_assert_eq "build_pilot_exit" "${E2E_LAST_EXIT}" "0" --gate "KILL-ADVECT"
fi
e2e_assert_file "pilot_bin_exists" "${PILOT_BIN}" --gate "KILL-ADVECT"

# Planted defects (`--verify-plants`): each arm hands one step-3 control the wrong input (the
# other planted box, or the untampered protocol), so that control's plant-named check must fail.
if e2e_plant "no-tracking-box"; then
  e2e_step "plant_no_tracking_box" "Hand the no-tracking control the positive box; its falsifier-holds check must fail"
  e2e_cmd --name "plant_no-tracking-box" -- "${PILOT_BIN}" --planted positive
  e2e_assert_json "no-tracking-box:verdict_falsifier_holds" "/verdict" "falsifier-holds" --gate "KILL-ADVECT"
  exit 0
fi
if e2e_plant "worked-positive-box"; then
  e2e_step "plant_worked_positive_box" "Hand the positive-box control the negative box; its falsifier-rejected check must fail"
  e2e_cmd --name "plant_worked-positive-box" -- "${PILOT_BIN}" --planted negative
  e2e_assert_json "worked-positive-box:verdict_falsifier_rejected" "/verdict" "falsifier-rejected" --gate "KILL-ADVECT"
  exit 0
fi
if e2e_plant "edited-protocol"; then
  e2e_step "plant_edited_protocol" "Hand the tamper control the registered protocol; its refusal check must fail"
  e2e_cmd --name "plant_edited-protocol" -- "${PILOT_BIN}" --protocol "${PROTOCOL_FILE}" --out-json "${SCRATCH}/plant_untampered.json"
  _plant_refused="0"
  if grep -F "protocol-edited-after-registration" "${E2E_LAST_STDERR}" >/dev/null 2>&1; then
    _plant_refused="1"
  fi
  e2e_assert_eq "edited-protocol:refusal_reason" "${_plant_refused}" "1" --gate "KILL-ADVECT"
  exit 0
fi

RUN1_JSON="${SCRATCH}/receipt_run1.json"
RUN2_JSON="${SCRATCH}/receipt_run2.json"

e2e_cmd --name "pilot_run_1" -- \
  "${PILOT_BIN}" --protocol "${PROTOCOL_FILE}" --out-json "${RUN1_JSON}"
e2e_assert_eq "pilot_run_1_exit" "${E2E_LAST_EXIT}" "0" --gate "KILL-ADVECT"
if [ "${E2E_LAST_EXIT}" != "0" ]; then
  exit 1
fi

e2e_cmd --name "pilot_run_2_determinism" -- \
  "${PILOT_BIN}" --protocol "${PROTOCOL_FILE}" --out-json "${RUN2_JSON}"
e2e_assert_eq "pilot_run_2_exit" "${E2E_LAST_EXIT}" "0" --gate "KILL-ADVECT"

D1="$("${FROB_E2E_TOOL}" cmp sha256 "${RUN1_JSON}")"
D2="$("${FROB_E2E_TOOL}" cmp sha256 "${RUN2_JSON}")"
e2e_assert_digest_eq "determinism_identical_receipt" "${D1}" "${D2}" --gate "KILL-ADVECT"

e2e_assert_json "pilot_id_exact" "/pilot_id" "PILOT-HAB-02" --gate "KILL-ADVECT"
e2e_assert_json "box_provenance_assumed" "/admitted_box/provenance" "assumed_pending_OPEN-HAB-8" --gate "KILL-ADVECT"
e2e_assert_json "grid_points_exact" "/admitted_box/grid_points" "6800" --gate "KILL-ADVECT"
e2e_assert_json "worked_point_ok" "/worked_point/ok" "true" --gate "KILL-ADVECT"
e2e_assert_json "worked_point_revolutions" "/worked_point/revolutions" "2" --gate "KILL-ADVECT"
e2e_assert_json "worked_point_length_m" "/worked_point/length_m" "1.256637" --gate "KILL-ADVECT"

REV_MIN="$(e2e_get --file "${RUN1_JSON}" /admitted_box/min_revolutions)"
REV_MED="$(e2e_get --file "${RUN1_JSON}" /admitted_box/median_revolutions)"
REV_MAX="$(e2e_get --file "${RUN1_JSON}" /admitted_box/max_revolutions)"
SHARE_GE1="$(e2e_get --file "${RUN1_JSON}" /admitted_box/share_at_least_one)"
VERDICT="$(e2e_get --file "${RUN1_JSON}" /verdict)"

case "${VERDICT}" in
  falsifier-holds) FUNDABLE="false" ;;
  falsifier-rejected) FUNDABLE="true" ;;
  *)
    printf 'Unexpected verdict %s\n' "${VERDICT}" >&2
    exit 1
    ;;
esac

e2e_metric "tracked_revolutions_min" "${REV_MIN}" "revolutions" --observe
e2e_metric "tracked_revolutions_median" "${REV_MED}" "revolutions" --observe
e2e_metric "tracked_revolutions_max" "${REV_MAX}" "revolutions" --observe
e2e_metric "share_at_least_one" "${SHARE_GE1}" "fraction" ">" "0" --observe --gate "KILL-ADVECT"

# ---------------------------------------------------------------------------
# Step 3: Planted boxes (negative & positive controls) + edited-protocol refusal
# ---------------------------------------------------------------------------
e2e_step "controls" "Verify planted negative box (falsifier-holds), planted positive box (falsifier-rejected), and tampered-protocol refusal"
e2e_cmd --name "planted_negative_box" -- "${PILOT_BIN}" --planted negative
e2e_assert_eq "planted_negative_exit" "${E2E_LAST_EXIT}" "0" --gate "KILL-ADVECT"
e2e_assert_json "planted_negative_caught" "/verdict" "falsifier-holds" --gate "KILL-ADVECT"

e2e_cmd --name "planted_positive_box" -- "${PILOT_BIN}" --planted positive
e2e_assert_eq "planted_positive_exit" "${E2E_LAST_EXIT}" "0" --gate "KILL-ADVECT"
e2e_assert_json "planted_positive_caught" "/verdict" "falsifier-rejected" --gate "KILL-ADVECT"

EDITED_PROTO="${SCRATCH}/hab-film-tracking-edited.md"
cp "${PROTOCOL_FILE}" "${EDITED_PROTO}"
printf '\n<!-- post-registration tamper -->\n' >> "${EDITED_PROTO}"
e2e_expect_caught "control_edited_protocol_refused" --gate "KILL-ADVECT" -- \
  "${PILOT_BIN}" --protocol "${EDITED_PROTO}"
EDITED_MATCH="0"
if grep -F "protocol-edited-after-registration" "${E2E_LAST_STDERR}" >/dev/null 2>&1; then
  EDITED_MATCH="1"
fi
e2e_assert_eq "control_edited_protocol_reason" "${EDITED_MATCH}" "1" --gate "KILL-ADVECT"

# ---------------------------------------------------------------------------
# Step 4: Verify commit order, both BLAKE3 digests, and recorded verdict
# ---------------------------------------------------------------------------
e2e_step "receipt_verify" "Verify registration precedes result commit, receipt BLAKE3 matches register, and recorded verdict equals recomputed ${VERDICT}"
e2e_cmd --name "verify_register_and_receipt" -- \
  "${PILOT_BIN}" --verify --root "${E2E_REPO_ROOT}" --protocol "${PROTOCOL_FILE}"
e2e_assert_eq "verify_exit" "${E2E_LAST_EXIT}" "0" --gate "KILL-ADVECT"
if [ "${E2E_LAST_EXIT}" != "0" ]; then
  exit 1
fi
e2e_assert_json "recorded_decision_matches" "/verdict" "${VERDICT}" --gate "KILL-ADVECT"

# ---------------------------------------------------------------------------
# Step 5: Native pilot register & fundable checks (skipped under --measure-only)
# ---------------------------------------------------------------------------
if [ "${MEASURE_ONLY}" = "1" ]; then
  e2e_skip "Native register and fundable checks require the central lane"
  exit 77
fi

e2e_step "register_and_funding" "Verify pilots.toml, delivery printout, and scoped fundable answers for N19b-08..N19b-10 (${VERDICT})"
PILOTS_TARGET="${FROB_E2E_CARGO_TARGET_DIR:-${CARGO_TARGET_DIR:-${TARGET_BASE}/conformance}}"
mkdir -p "${PILOTS_TARGET}"
PILOTS_CMD=(env "CARGO_TARGET_DIR=${PILOTS_TARGET}" "CARGO_BUILD_BUILD_DIR=${PILOTS_TARGET}"
  cargo run --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" --offline -j 2 -p frob-conformance --example pilots --)

e2e_cmd --name "pilots_check" -- "${PILOTS_CMD[@]}" check --root "${E2E_REPO_ROOT}" --json
e2e_assert_eq "pilots_check_exit" "${E2E_LAST_EXIT}" "0" --gate "KILL-ADVECT"

e2e_cmd --name "pilots_printout_check" -- "${PILOTS_CMD[@]}" printout --root "${E2E_REPO_ROOT}" --check
e2e_assert_eq "pilots_printout_exit" "${E2E_LAST_EXIT}" "0" --gate "KILL-ADVECT"

for key in N19b-08 N19b-09 N19b-10; do
  e2e_cmd --name "fundable_${key}" -- "${PILOTS_CMD[@]}" fundable --root "${E2E_REPO_ROOT}" --bead "${key}" --json
  e2e_assert_eq "fundable_${key}_exit" "${E2E_LAST_EXIT}" "0" --gate "KILL-ADVECT"
  e2e_assert_json "fundable_${key}_bead" "/bead" "${key}" --gate "KILL-ADVECT"
  e2e_assert_json "fundable_${key}_pilot" "/mechanisms/0/pilot_ids/0" "PILOT-HAB-02" --gate "KILL-ADVECT"
  e2e_assert_json "fundable_${key}_answer" "/fundable" "${FUNDABLE}" --gate "KILL-ADVECT"
  if [ "${FUNDABLE}" = "false" ]; then
    e2e_assert_json "fundable_${key}_reason" "/reason" "falsifier-holds" --gate "KILL-ADVECT"
  fi
done
