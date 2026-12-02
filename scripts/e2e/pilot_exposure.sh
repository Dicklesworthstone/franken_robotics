#!/usr/bin/env bash
# e2e: bead=N20a-25 milestone=M2 labels=frob-sense,frontier,m2,pilot,sensorium gates=KILL-EXPOSURE seed=0 timeout_s=600 needs=cpu plants=midpoint-subinstants
#
# End-to-end verification of N20a-25 (PILOT-SENSE-01: exposure integration against midpoint
# sampling on the analytic moving-bar fixture):
#   1. Runs `FROB_TEST_SEED=0 cargo test -p frob-conformance --test pilot_exposure -- --nocapture`,
#      plus `pilots_printout` and `pilot_register` regression checks.
#   2. Reads `PILOT-SENSE-01` from `crates/frob-conformance/registry/pilots.toml` read-only via
#      `cargo run -p frob-conformance --example pilots -- fundable --bead N20a-26 --json` and
#      asserts protocol registration order (`protocol.ledger_seq < result.ledger_seq` and
#      `protocol.frozen <= result.date`) and BLAKE3 digest integrity.
#   3. Logs per speed and exposure the midpoint and four-sample depth errors (m), mask fractions,
#      sigma_z, static baseline/variation, candidate-only cost fractions against 0.25, and verdict
#      (`build` / `falsifier-rejected`), naming `KILL-EXPOSURE`.
#   4. Verifies the negative control (`midpoint-subinstants`: all four sub-instants collapsed to
#      exposure midpoint) produces `do not build` (`falsifier-holds`) and is caught both directly
#      and under `--plant midpoint-subinstants`.
#
# Convention 15: exits 0 when measurement ran and record is valid whichever verdict the record
# carries, and non-zero only on execution error, failed assertion, or uncaught negative control.
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (AGENTS.md rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

e2e_init "pilot_exposure" "N20a-25" "$@"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] pilot_exposure.sh\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"
e2e_gate "KILL-EXPOSURE"

MANIFEST="${E2E_REPO_ROOT}/Cargo.toml"
LIVE_PILOTS="${E2E_REPO_ROOT}/crates/frob-conformance/registry/pilots.toml"
PROTO_FILE="${E2E_REPO_ROOT}/docs/pilots/sense-exposure-integration.md"
TARGET_BASE="${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-pilot-exposure-${E2E_RUN_ID}"
CARGO_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${CARGO_TARGET_DIR:-${TARGET_BASE}/cargo}}"
mkdir -p "${CARGO_DIR}"

SCRATCH="${E2E_WORK_DIR}/scratch_pilot_exposure"
mkdir -p "${SCRATCH}"

# Helper Python script written without bash heredocs (Bash 3.2 & macOS bash 5.3.9 safe).
HELPER_PY="${SCRATCH}/pilot_exposure_helper.py"
printf '%s\n' \
  'import json, math, re, sys' \
  'from pathlib import Path' \
  'cmd = sys.argv[1]' \
  'if cmd == "audit_record":' \
  '    pilots_text = Path(sys.argv[2]).read_text(encoding="utf-8")' \
  '    fund_doc = json.loads(Path(sys.argv[3]).read_text(encoding="utf-8"))' \
  '    repo_root = Path(sys.argv[4])' \
  '    out_table = Path(sys.argv[5])' \
  '    if "id = \"PILOT-SENSE-01\"" not in pilots_text:' \
  '        raise SystemExit("PILOT-SENSE-01 missing from pilots.toml")' \
  '    seg = pilots_text.split("id = \"PILOT-SENSE-01\"", 1)[1]' \
  '    if "\n[[pilot]]\n" in seg:' \
  '        seg = seg.split("\n[[pilot]]\n", 1)[0]' \
  '    m_proto = re.search(r"protocol = \{[^}]*blake3 = \"([^\"]+)\"[^}]*frozen = \"([^\"]+)\"[^}]*ledger_seq = \"([^\"]+)\"", seg)' \
  '    if not m_proto:' \
  '        raise SystemExit("failed to parse protocol inline table")' \
  '    p_b3, p_frozen, p_seq = m_proto.group(1), m_proto.group(2), int(m_proto.group(3))' \
  '    m_rdate = re.search(r"(?m)^date = \"([^\"]+)\"", seg)' \
  '    m_rseq = re.search(r"(?m)^ledger_seq = \"([^\"]+)\"", seg)' \
  '    m_rb3 = re.search(r"(?m)^protocol_blake3 = \"([^\"]+)\"", seg)' \
  '    m_rec = re.search(r"(?m)^receipt = \"blake3:([0-9a-f]{64})\"", seg)' \
  '    if not (m_rdate and m_rseq and m_rb3 and m_rec):' \
  '        raise SystemExit("missing result date/ledger_seq/protocol_blake3/receipt")' \
  '    r_date, r_seq, r_b3, rec_hex = m_rdate.group(1), int(m_rseq.group(1)), m_rb3.group(1), m_rec.group(1)' \
  '    if not (p_seq < r_seq):' \
  '        raise SystemExit(f"protocol ledger_seq {p_seq} not before result ledger_seq {r_seq}")' \
  '    if p_frozen > r_date:' \
  '        raise SystemExit(f"protocol frozen date {p_frozen} after result date {r_date}")' \
  '    if p_b3 != r_b3:' \
  '        raise SystemExit(f"protocol_blake3 mismatch: {p_b3} vs {r_b3}")' \
  '    if fund_doc.get("bead") != "N20a-26":' \
  '        raise SystemExit(f"unexpected bead in fundable json: {fund_doc}")' \
  '    if fund_doc.get("fundable") is not True:' \
  '        raise SystemExit(f"expected N20a-26 fundable=true, got {fund_doc}")' \
  '    rec_path = repo_root / "receipts" / "pilots" / f"{rec_hex}.json"' \
  '    rec = json.loads(rec_path.read_text(encoding="utf-8"))' \
  '    if rec.get("pilot_id") != "PILOT-SENSE-01" or rec.get("kill_gate") != "KILL-EXPOSURE":' \
  '        raise SystemExit("receipt identity mismatch")' \
  '    if rec.get("protocol_blake3") != p_b3:' \
  '        raise SystemExit("receipt protocol_blake3 mismatch")' \
  '    rows = []' \
  '    ns = rec["noise_scales"]' \
  '    sm = rec["summary"]' \
  '    wc = rec["cost_estimates"][0]' \
  '    meta_fields = [' \
  '        "META", rec["verdict"], rec["register_status"], str(p_seq), str(r_seq),' \
  '        "{:.6f}".format(ns["sigma_z_m"]),' \
  '        "{:.6f}".format(ns["static_mask_baseline"]),' \
  '        "{:.6f}".format(ns["static_mask_variation"]),' \
  '        "{:.6f}".format(sm["max_depth_error_diff_m"]),' \
  '        "{:.6f}".format(sm["max_mask_fraction_diff"]),' \
  '        "{:.6f}".format(wc["candidate_fraction"]),' \
  '        "{:.6f}".format(wc["two_subinstant_extra_fraction"]),' \
  '        "{:.6f}".format(wc["four_subinstant_extra_fraction"]),' \
  '    ]' \
  '    rows.append("\t".join(meta_fields))' \
  '    for idx, c in enumerate(rec["sweep"]):' \
  '        cell_fields = [' \
  '            "CELL", str(idx),' \
  '            "{:.6f}".format(c["speed_m_s"]),' \
  '            "{:.3f}".format(c["exposure_ms"]),' \
  '            "{:.6f}".format(c["band_width_px"]),' \
  '            "{:.6f}".format(c["midpoint_depth_error_m"]),' \
  '            "{:.6f}".format(c["four_sample_depth_error_m"]),' \
  '            "{:.6f}".format(c["midpoint_mask_fraction"]),' \
  '            "{:.6f}".format(c["four_sample_mask_fraction"]),' \
  '        ]' \
  '        rows.append("\t".join(cell_fields))' \
  '    out_table.write_text("\n".join(rows) + "\n", encoding="utf-8")' \
  'elif cmd == "check_sampler":' \
  '    mode = sys.argv[2]' \
  '    f_px, w_px, z1, z2, bar_w, thresh = 600.0, 640, 1.0, 2.0, 0.25, 0.05' \
  '    bar_px = f_px * bar_w / z1' \
  '    sigma_z = 0.005' \
  '    p_s = 2.0 / w_px' \
  '    sigma_m = math.sqrt(p_s * (1.0 - p_s) / w_px)' \
  '    v, exp_s = 3.0, 0.016' \
  '    v_px = f_px * v / z1' \
  '    m_err, f_err, f_mix, f_val = 0.0, 0.0, 0, 0' \
  '    phase = 0.5 / 64.0' \
  '    ul0 = 320.0 + phase - 0.5 * bar_px - 0.5 * v_px * exp_s' \
  '    ur0 = 320.0 + phase + 0.5 * bar_px - 0.5 * v_px * exp_s' \
  '    for i in range(w_px):' \
  '        u = i + 0.5' \
  '        t_lo = max(0.0, min(exp_s, (u - ur0) / v_px))' \
  '        t_hi = max(0.0, min(exp_s, (u - ul0) / v_px))' \
  '        zt = (max(0.0, t_hi - t_lo) / exp_s) * z1 + (1.0 - max(0.0, t_hi - t_lo) / exp_s) * z2' \
  '        zm = z1 if (ul0 + 0.5 * v_px * exp_s <= u < ur0 + 0.5 * v_px * exp_s) else z2' \
  '        m_err += abs(zm - zt)' \
  '        if mode == "midpoint-subinstants":' \
  '            zs = [zm, zm, zm, zm]' \
  '        else:' \
  '            zs = [z1 if (ul0 + v_px * exp_s * (j + 0.5) / 4.0 <= u < ur0 + v_px * exp_s * (j + 0.5) / 4.0) else z2 for j in range(4)]' \
  '        if max(zs) - min(zs) > thresh:' \
  '            f_mix += 1' \
  '        else:' \
  '            f_val += 1' \
  '            f_err += abs(sum(zs) / 4.0 - zt)' \
  '    dd = abs((m_err / w_px) - (f_err / f_val if f_val else 0.0))' \
  '    md = f_mix / w_px' \
  '    verdict = "build" if (dd >= sigma_z or md >= sigma_m) else "do not build"' \
  '    print(f"mode={mode} verdict={verdict} depth_diff_m={dd:.6f} mask_diff={md:.6f}")' \
  '    if verdict != "build":' \
  '        print(f"KILL-EXPOSURE falsifier-holds under {mode}: indistinguishable from midpoint", file=sys.stderr)' \
  '        raise SystemExit(101)' \
  'else:' \
  '    raise SystemExit(f"unknown command: {cmd}")' \
  > "${HELPER_PY}"

# ---------------------------------------------------------------------------
# Step 1: Run pilot_exposure unit suite with FROB_TEST_SEED=0 --nocapture
# ---------------------------------------------------------------------------
e2e_step "pilot_unit_tests" "Run pilot_exposure unit tests with FROB_TEST_SEED=0 --nocapture"

e2e_cmd --name "cargo_test_pilot_exposure" --expect-exit "0" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" "FROB_TEST_SEED=0" \
  cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --test pilot_exposure -- --nocapture
e2e_assert_eq "pilot_exposure_tests_exit" "${E2E_LAST_EXIT}" "0" --gate "KILL-EXPOSURE"

e2e_cmd --name "cargo_test_pilots_printout" --expect-exit "0" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" "FROB_TEST_SEED=0" \
  cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --test pilots_printout
e2e_assert_eq "pilots_printout_exit" "${E2E_LAST_EXIT}" "0" --gate "KILL-EXPOSURE"

# ---------------------------------------------------------------------------
# Step 2: Query pilot register read-only via `pilots -- fundable --bead N20a-26 --json`
# ---------------------------------------------------------------------------
e2e_step "pilot_register_query" "Verify PILOT-SENSE-01 registration order, digest, and N20a-26 funding read-only"

e2e_cmd --name "pilots_fundable_n20a_26" --expect-exit "0" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
  cargo run --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --example pilots -- \
    fundable --bead N20a-26 --json
e2e_assert_eq "pilots_fundable_exit" "${E2E_LAST_EXIT}" "0" --gate "KILL-EXPOSURE"
e2e_assert_json "fundable_bead_key" "/bead" "N20a-26" --gate "KILL-EXPOSURE"
e2e_assert_json "fundable_bead_status" "/fundable" "true" --gate "KILL-EXPOSURE"

FUND_JSON="${SCRATCH}/fundable_n20a_26.json"
cp "${E2E_LAST_STDOUT}" "${FUND_JSON}"

AUDIT_TABLE="${SCRATCH}/audit_table.tsv"
e2e_cmd --name "audit_pilot_record_and_receipt" --expect-exit "0" -- \
  python3 "${HELPER_PY}" "audit_record" "${LIVE_PILOTS}" "${FUND_JSON}" "${E2E_REPO_ROOT}" "${AUDIT_TABLE}"
e2e_assert_eq "audit_record_exit" "${E2E_LAST_EXIT}" "0" --gate "KILL-EXPOSURE"
e2e_assert_eq "protocol_file_exists" "$(test -f "${PROTO_FILE}" && echo yes || echo no)" "yes" --gate "KILL-EXPOSURE"

# ---------------------------------------------------------------------------
# Step 3: Log per-cell sweep metrics, noise scales, cost fractions, and verdict
# ---------------------------------------------------------------------------
e2e_step "log_sweep_and_cost_metrics" "Log per-(speed, exposure) depth errors, mask fractions, noise scales, and cost fractions"

_cells_logged=0
while IFS=$'\t' read -r _tag _a _b _c _d _e _f _g _h _i _j _k _l; do
  if [ "${_tag}" = "META" ]; then
    e2e_assert_eq "pilot_verdict" "${_a}" "build" --gate "KILL-EXPOSURE"
    e2e_assert_eq "pilot_register_status" "${_b}" "falsifier-rejected" --gate "KILL-EXPOSURE"
    e2e_assert_eq "protocol_frozen_before_result" "$([ "${_c}" -lt "${_d}" ] && echo yes || echo no)" "yes" --gate "KILL-EXPOSURE"
    e2e_metric "sigma_z_assumed" "${_e}" "m"
    e2e_metric "static_mask_baseline_assumed" "${_f}" "fraction"
    e2e_metric "static_mask_variation_assumed" "${_g}" "fraction"
    e2e_metric "max_depth_error_diff" "${_h}" "m" ">=" "${_e}" --gate "KILL-EXPOSURE"
    e2e_metric "max_mask_fraction_diff" "${_i}" "fraction" ">=" "${_g}" --gate "KILL-EXPOSURE"
    e2e_metric "worked_b18_candidate_fraction" "${_j}" "fraction"
    e2e_metric "worked_b18_two_subinstant_extra_rays" "${_k}" "fraction" "<=" "0.25" --gate "KILL-EXPOSURE"
    e2e_metric "worked_b18_four_subinstant_extra_rays" "${_l}" "fraction" ">" "0.25" --gate "KILL-EXPOSURE"
  elif [ "${_tag}" = "CELL" ]; then
    e2e_metric "cell_${_a}_v${_b}_t${_c}ms_mid_err" "${_e}" "m"
    e2e_metric "cell_${_a}_v${_b}_t${_c}ms_four_err" "${_f}" "m"
    e2e_metric "cell_${_a}_v${_b}_t${_c}ms_mid_mask" "${_g}" "fraction"
    e2e_metric "cell_${_a}_v${_b}_t${_c}ms_four_mask" "${_h}" "fraction"
    _cells_logged=$((_cells_logged + 1))
  fi
done < "${AUDIT_TABLE}"
e2e_assert_eq "sweep_cells_logged" "${_cells_logged}" "36" --gate "KILL-EXPOSURE"

# ---------------------------------------------------------------------------
# Step 4: Negative control (`midpoint-subinstants`: planted defect returns `do not build`)
# ---------------------------------------------------------------------------
e2e_step "negative_control" "Verify planted midpoint-subinstants defect returns do-not-build and is caught"

SAMPLER_MODE="honest"
PLANT_TAG=""
if e2e_plant "midpoint-subinstants"; then
  SAMPLER_MODE="midpoint-subinstants"
  PLANT_TAG="midpoint-subinstants:"
fi

e2e_cmd --name "check_sampler_mode" --expect-exit "0,101" -- \
  python3 "${HELPER_PY}" "check_sampler" "${SAMPLER_MODE}"
e2e_assert_eq "${PLANT_TAG}sampler_detects_difference_exit" "${E2E_LAST_EXIT}" "0" --gate "KILL-EXPOSURE"

e2e_expect_caught "plant_midpoint_subinstants" --gate "KILL-EXPOSURE" -- \
  python3 "${HELPER_PY}" "check_sampler" "midpoint-subinstants"
e2e_assert_eq "midpoint_subinstants_caught_exit" "${E2E_LAST_EXIT}" "101" --gate "KILL-EXPOSURE"
e2e_metric "pilot_exposure_controls_caught" "1" "controls" "==" "1" --gate "KILL-EXPOSURE"
