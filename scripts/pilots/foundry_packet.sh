#!/usr/bin/env bash
# e2e: bead=N31b-09 milestone=M4 labels=foundry,frob-foundry,frontier,m4,pilot gates=KILL-PACKET seed=0 timeout_s=600 needs=cpu
#
# Registered pilot runner for PILOT-FOUNDRY-02 (N31b-09, §31.12, §31.10, §31.19, KILL-PACKET).
# Runs the standalone sibling-linked Rust writer `tools/pilots/foundry_packet` against
# `../frankensim/crates/{fs-io,fs-rep-mesh,fs-fab,fs-blake3}` (zero product code changes)
# and verifies the resulting labelled pilot packet with the completely separate independent
# Python verifier `tools/pilots/foundry_packet/verify_packet.py`.
#
# Convention 15: exits 0 whenever the measurement completed cleanly and all self-checks
# and negative controls passed, whatever verdict (`falsifier-rejected` or `falsifier-holds`)
# the measurement produces. Exits non-zero only on a broken step, failed self-check,
# or uncaught control.
#
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (AGENTS.md Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/../e2e/lib.sh"

MEASURE_ONLY="0"
OUT_RECEIPT=""
PASS_ARGS=()
while [ "$#" -gt 0 ]; do
  case "$1" in
    --measure-only)
      MEASURE_ONLY="1"
      shift
      ;;
    --out-receipt)
      shift
      if [ "$#" -eq 0 ]; then
        printf 'error: --out-receipt requires a path\n' >&2
        exit 2
      fi
      OUT_RECEIPT="$1"
      shift
      ;;
    *)
      PASS_ARGS=(${PASS_ARGS[@]+"${PASS_ARGS[@]}"} "$1")
      shift
      ;;
  esac
done

cd "${E2E_REPO_ROOT}" || exit 2
e2e_init "pilot_foundry_packet" "N31b-09" ${PASS_ARGS[@]+"${PASS_ARGS[@]}"}
e2e_gate "KILL-PACKET"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] foundry_packet.sh\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"

PILOT_DIR="${E2E_REPO_ROOT}/tools/pilots/foundry_packet"
PILOT_MANIFEST="${PILOT_DIR}/Cargo.toml"
PROTOCOL_FILE="${E2E_REPO_ROOT}/docs/pilots/foundry-packet.md"
CARDS_DIR="${PILOT_DIR}/cards"
VERIFIER_PY="${PILOT_DIR}/verify_packet.py"

TARGET_BASE="${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-n31b-09-${E2E_RUN_ID}"
CARGO_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${CARGO_TARGET_DIR:-${TARGET_BASE}/pilot}}"
mkdir -p "${CARGO_DIR}"

SCRATCH="${E2E_WORK_DIR}/scratch_foundry_packet"
PACKET_A="${SCRATCH}/packet_a"
PACKET_B="${SCRATCH}/packet_b"
mkdir -p "${SCRATCH}" "${PACKET_A}" "${PACKET_B}"

CARGO_EXTRA_FLAGS=()
if [ "${FROB_CARGO_OFFLINE:-0}" = "1" ]; then
  CARGO_EXTRA_FLAGS=(--offline)
fi

# ---------------------------------------------------------------------------
# Step 1: Self-checks (Rust writer unit tests + Python independent verifier unit tests)
# ---------------------------------------------------------------------------
e2e_step "self_checks" "Run tube_mesh_counts, faceted_area, instance_formula, volume_from_triangles_matches_prism, sibling controls, and independent verifier unit tests"
e2e_cmd --name "cargo_test_foundry_packet" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
  cargo test ${CARGO_EXTRA_FLAGS[@]+"${CARGO_EXTRA_FLAGS[@]}"} -j 2 --manifest-path "${PILOT_MANIFEST}" -- --test-threads=1
e2e_assert_eq "rust_self_checks_exit" "${E2E_LAST_EXIT}" "0" --gate "KILL-PACKET"

e2e_cmd --name "python_test_verify_packet" -- \
  env "PYTHONPATH=${PILOT_DIR}" \
  python3 -B -m unittest discover -s "${PILOT_DIR}" -p "test_*.py" -v
e2e_assert_eq "python_self_checks_exit" "${E2E_LAST_EXIT}" "0" --gate "KILL-PACKET"

# ---------------------------------------------------------------------------
# Step 2: Build writer and export pilot packet twice (determinism check)
# ---------------------------------------------------------------------------
e2e_step "export_and_determinism" "Export two-part pilot packet across STL/3MF/GLB/STEP via sibling fs-io and assert byte-identical determinism"
PILOT_BIN="${FROB_FOUNDRY_PACKET_BIN:-${CARGO_DIR}/release/foundry_packet_pilot}"
if [ ! -x "${PILOT_BIN}" ]; then
  e2e_cmd --name "cargo_build_foundry_packet" -- \
    env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
    cargo build ${CARGO_EXTRA_FLAGS[@]+"${CARGO_EXTRA_FLAGS[@]}"} -j 2 --release --manifest-path "${PILOT_MANIFEST}"
  e2e_assert_eq "build_pilot_exit" "${E2E_LAST_EXIT}" "0" --gate "KILL-PACKET"
fi
e2e_assert_file "pilot_bin_exists" "${PILOT_BIN}" --gate "KILL-PACKET"

WRITER_RUN1="${SCRATCH}/writer_run1.json"
WRITER_RUN2="${SCRATCH}/writer_run2.json"

e2e_cmd --name "pilot_export_run_1" -- \
  "${PILOT_BIN}" --protocol "${PROTOCOL_FILE}" --packet-dir "${PACKET_A}" --out-json "${WRITER_RUN1}"
e2e_assert_eq "pilot_export_run_1_exit" "${E2E_LAST_EXIT}" "0" --gate "KILL-PACKET"
if [ "${E2E_LAST_EXIT}" != "0" ]; then
  exit 1
fi

e2e_cmd --name "pilot_export_run_2_determinism" -- \
  "${PILOT_BIN}" --protocol "${PROTOCOL_FILE}" --packet-dir "${PACKET_B}" --out-json "${WRITER_RUN2}"
e2e_assert_eq "pilot_export_run_2_exit" "${E2E_LAST_EXIT}" "0" --gate "KILL-PACKET"

D1="$("${FROB_E2E_TOOL}" cmp sha256 "${WRITER_RUN1}")"
D2="$("${FROB_E2E_TOOL}" cmp sha256 "${WRITER_RUN2}")"
e2e_assert_digest_eq "determinism_writer_report_identical" "${D1}" "${D2}" --gate "KILL-PACKET"

for rel in \
  manifest.json \
  parts.json \
  mass.json \
  tolerances.json \
  harness.json \
  schedule.json \
  fab.json \
  geometry/tube-256.stl \
  geometry/tube-256.3mf \
  geometry/tube-256.glb \
  geometry/tube-256.step; do
  HA="$("${FROB_E2E_TOOL}" cmp sha256 "${PACKET_A}/${rel}")"
  HB="$("${FROB_E2E_TOOL}" cmp sha256 "${PACKET_B}/${rel}")"
  SAFE_NAME="$(printf '%s' "${rel}" | tr '/.-' '___')"
  e2e_assert_digest_eq "determinism_file_${SAFE_NAME}" "${HA}" "${HB}" --gate "KILL-PACKET"
done

e2e_assert_json "pilot_id_exact" "/pilot_id" "PILOT-FOUNDRY-02" --gate "KILL-PACKET"
e2e_assert_json "step_instances_exact" "/step_instances" "7170" --gate "KILL-PACKET"
e2e_assert_json "replay_bit_exact_true" "/replay_bit_exact" "true" --gate "KILL-PACKET"

MASS_REL_MAX="$(e2e_get /mass_rel_diff_max)"
STEP_INST="$(e2e_get /step_instances)"
WRITER_VERDICT="$(e2e_get /verdict)"

e2e_metric "mass_rel_diff_max" "${MASS_REL_MAX}" "ratio" "<=" "1e-6" --observe --gate "KILL-PACKET"
e2e_metric "step_instances" "${STEP_INST}" "instances" "==" "7170" --observe --gate "KILL-PACKET"

# ---------------------------------------------------------------------------
# Step 3: Independent verification script (Step 7 — separate Python verifier)
# ---------------------------------------------------------------------------
e2e_step "independent_verification" "Run separate Python verify_packet.py to recompute all BLAKE3 hashes, flags, card resolution, net/schedule, and 4-format mass properties"
VERIFY_OUT="${SCRATCH}/verify_clean.json"
e2e_cmd --name "verify_packet_independent" -- \
  python3 -B "${VERIFIER_PY}" --packet-dir "${PACKET_A}" --cards-dir "${CARDS_DIR}" --threshold 1e-6
e2e_assert_eq "verify_packet_exit" "${E2E_LAST_EXIT}" "0" --gate "KILL-PACKET"
cp "${E2E_LAST_STDOUT}" "${VERIFY_OUT}"

e2e_assert_json "independent_ok_true" "/ok" "true" --gate "KILL-PACKET"
e2e_assert_json "independent_flags_false" "/flags_all_false" "true" --gate "KILL-PACKET"
e2e_assert_json "independent_card_resolved" "/card_resolved" "true" --gate "KILL-PACKET"
e2e_assert_json "independent_net_ends_ok" "/net_ends_ok" "true" --gate "KILL-PACKET"
e2e_assert_json "independent_schedule_card_ok" "/schedule_card_ok" "true" --gate "KILL-PACKET"

IND_MASS_MAX="$(e2e_get /mass_rel_diff_max)"
e2e_metric "independent_mass_rel_diff_max" "${IND_MASS_MAX}" "ratio" "<=" "1e-6" --observe --gate "KILL-PACKET"

# Log per-format measurements from the independent verifier.
for fmt in stl 3mf glb step; do
  F_TRIS="$(e2e_get "/formats/${fmt}/triangles")"
  F_MASS="$(e2e_get "/formats/${fmt}/mass_kg")"
  F_DIFF="$(e2e_get "/formats/${fmt}/max_rel_diff")"
  e2e_assert_eq "triangles_${fmt}" "${F_TRIS}" "2048" --gate "KILL-PACKET"
  e2e_metric "format_${fmt}_mass_kg" "${F_MASS}" "kg" --observe
  e2e_metric "format_${fmt}_max_rel_diff" "${F_DIFF}" "ratio" "<=" "1e-6" --observe --gate "KILL-PACKET"
done

# ---------------------------------------------------------------------------
# Step 4: All five controls + post-registration protocol tamper check
# ---------------------------------------------------------------------------
e2e_step "controls" "Verify all five controls (tetrahedron 18+replay, open shell, flipped bit, fabrication_released=true, mm STL 10^9 ratio) and protocol tamper refusal"

# Controls 1-3 from sibling Rust run:
e2e_cmd --name "inspect_sibling_controls" -- \
  python3 -B -c '
import json, sys
r = json.load(open(sys.argv[1], encoding="utf-8"))
c = r["controls"]
assert c["tetrahedron_instances"] == 18, c
assert c["tetrahedron_replay_bit_exact"] is True, c
assert c["open_shell_step1_refused"] is True, c
assert c["open_shell_step3_refused"] is True, c
assert c["flipped_bit_replay_refused"] is True, c
print(json.dumps(c, sort_keys=True))
' "${WRITER_RUN1}"
e2e_assert_eq "sibling_controls_1_to_3_exit" "${E2E_LAST_EXIT}" "0" --gate "KILL-PACKET"

# Control 4: fabrication_released: true in manifest.json rejected by separate verifier.
PACKET_FLAG_TRUE="${SCRATCH}/packet_ctrl4_flag_true"
cp -R "${PACKET_A}" "${PACKET_FLAG_TRUE}"
python3 -B -c '
import json, pathlib, sys
mp = pathlib.Path(sys.argv[1]) / "manifest.json"
m = json.loads(mp.read_text(encoding="utf-8"))
m["authorization"]["fabrication_released"] = True
mp.write_text(json.dumps(m, sort_keys=True, separators=(",", ":")), encoding="utf-8")
' "${PACKET_FLAG_TRUE}"

e2e_expect_caught "control_4_fabrication_released_true_rejected" --gate "KILL-PACKET" -- \
  python3 -B "${VERIFIER_PY}" --packet-dir "${PACKET_FLAG_TRUE}" --cards-dir "${CARDS_DIR}"
CTRL4_OUT="${SCRATCH}/verify_ctrl4.json"
cp "${E2E_LAST_STDOUT}" "${CTRL4_OUT}"
CTRL4_MATCH="0"
if grep -F "flag-true (fabrication_released=true)" "${CTRL4_OUT}" >/dev/null 2>&1; then
  CTRL4_MATCH="1"
fi
e2e_assert_eq "control_4_flag_true_reason" "${CTRL4_MATCH}" "1" --gate "KILL-PACKET"

# Control 5: STL written in millimetres must show volume ratio 10^9 at Step 7.
PACKET_MM_STL="${SCRATCH}/packet_ctrl5_mm_stl"
cp -R "${PACKET_A}" "${PACKET_MM_STL}"
MM_STL_PATH="${PACKET_MM_STL}/geometry/tube-256.stl"
e2e_cmd --name "emit_mm_stl_control5" -- \
  "${PILOT_BIN}" --emit-mm-stl "${MM_STL_PATH}"
e2e_assert_eq "emit_mm_stl_exit" "${E2E_LAST_EXIT}" "0" --gate "KILL-PACKET"

# Update manifest.json hash/size for tube-256.stl so Step 7 reaches the geometry/mass check cleanly.
python3 -B -c '
import json, pathlib, sys
sys.path.insert(0, sys.argv[2])
import verify_packet
pdir = pathlib.Path(sys.argv[1])
stl_bytes = (pdir / "geometry/tube-256.stl").read_bytes()
mp = pdir / "manifest.json"
m = json.loads(mp.read_text(encoding="utf-8"))
for entry in m["files"]:
    if entry["path"] == "geometry/tube-256.stl":
        entry["blake3"] = verify_packet.blake3_hex(stl_bytes)
        entry["size"] = len(stl_bytes)
mp.write_text(json.dumps(m, sort_keys=True, separators=(",", ":")), encoding="utf-8")
' "${PACKET_MM_STL}" "${PILOT_DIR}"

e2e_expect_caught "control_5_mm_stl_rejected" --gate "KILL-PACKET" -- \
  python3 -B "${VERIFIER_PY}" --packet-dir "${PACKET_MM_STL}" --cards-dir "${CARDS_DIR}"
CTRL5_OUT="${SCRATCH}/verify_ctrl5.json"
cp "${E2E_LAST_STDOUT}" "${CTRL5_OUT}"
e2e_cmd --name "control_5_assert_volume_ratio_1e9" -- \
  python3 -B -c '
import json, sys
res = json.load(open(sys.argv[1], encoding="utf-8"))
ratio = res["formats"]["stl"]["volume_ratio"]
rel = abs(ratio - 1.0e9) / 1.0e9
assert res["ok"] is False, res
assert rel < 1.0e-5, f"expected volume_ratio ~ 1e9, got {ratio:.9e} (rel={rel:.3e})"
print(json.dumps({"stl_volume_ratio": ratio, "rel_err_vs_1e9": rel}, sort_keys=True))
' "${CTRL5_OUT}"
e2e_assert_eq "control_5_ratio_1e9_exit" "${E2E_LAST_EXIT}" "0" --gate "KILL-PACKET"
MM_RATIO="$(e2e_get /stl_volume_ratio)"
e2e_metric "control_5_mm_stl_volume_ratio" "${MM_RATIO}" "ratio" --observe --gate "KILL-PACKET"

# Extra negative control: post-registration edited protocol must be refused.
EDITED_PROTO="${SCRATCH}/foundry-packet-edited.md"
cp "${PROTOCOL_FILE}" "${EDITED_PROTO}"
printf '\n<!-- post-registration tamper -->\n' >> "${EDITED_PROTO}"
PACKET_TAMPER="${SCRATCH}/packet_tamper"
mkdir -p "${PACKET_TAMPER}"
e2e_expect_caught "control_edited_protocol_refused" --gate "KILL-PACKET" -- \
  "${PILOT_BIN}" --protocol "${EDITED_PROTO}" --packet-dir "${PACKET_TAMPER}"
EDITED_MATCH="0"
if grep -F "protocol-edited-after-registration" "${E2E_LAST_STDERR}" >/dev/null 2>&1; then
  EDITED_MATCH="1"
fi
e2e_assert_eq "control_edited_protocol_reason" "${EDITED_MATCH}" "1" --gate "KILL-PACKET"

# Assemble combined canonical receipt (if --out-receipt requested).
if [ -n "${OUT_RECEIPT}" ]; then
  e2e_cmd --name "write_combined_receipt" -- \
    python3 -B -c '
import json, pathlib, sys
writer = json.load(open(sys.argv[1], encoding="utf-8"))
indep = json.load(open(sys.argv[2], encoding="utf-8"))
ctrl4 = json.load(open(sys.argv[3], encoding="utf-8"))
ctrl5 = json.load(open(sys.argv[4], encoding="utf-8"))
combined = {
    "schema": "frob.pilot.receipt/1",
    "pilot_id": writer["pilot_id"],
    "bead": writer["bead"],
    "kill_gate": writer["kill_gate"],
    "protocol_blake3": writer["protocol_blake3"],
    "tool_pin": writer["tool_pin"],
    "model": writer["model"],
    "files": writer["files"],
    "mass_rel_diff_max": max(writer["mass_rel_diff_max"], indep["mass_rel_diff_max"]),
    "mass_rel_diff_threshold": writer["mass_rel_diff_threshold"],
    "step_instances": writer["step_instances"],
    "replay_bit_exact": writer["replay_bit_exact"],
    "fab": writer["fab"],
    "packet_manifest_blake3": writer["packet_manifest_blake3"],
    "independent_verification": {
        "ok": indep["ok"],
        "manifest_blake3": indep["manifest_blake3"],
        "verified_file_count": indep["verified_file_count"],
        "flags_all_false": indep["flags_all_false"],
        "card_resolved": indep["card_resolved"],
        "net_ends_ok": indep["net_ends_ok"],
        "schedule_card_ok": indep["schedule_card_ok"],
        "mass_rel_diff_max": indep["mass_rel_diff_max"],
        "formats": indep["formats"],
    },
    "controls": {
        "tetrahedron_instances": writer["controls"]["tetrahedron_instances"],
        "tetrahedron_replay_bit_exact": writer["controls"]["tetrahedron_replay_bit_exact"],
        "open_shell_step1_refused": writer["controls"]["open_shell_step1_refused"],
        "open_shell_step1_reason": writer["controls"]["open_shell_step1_reason"],
        "open_shell_step3_refused": writer["controls"]["open_shell_step3_refused"],
        "open_shell_step3_reason": writer["controls"]["open_shell_step3_reason"],
        "flipped_bit_replay_refused": writer["controls"]["flipped_bit_replay_refused"],
        "flipped_bit_reason": writer["controls"]["flipped_bit_reason"],
        "fabrication_released_true_rejected": (not ctrl4["ok"]) and any("flag-true (fabrication_released=true)" in e for e in ctrl4["errors"]),
        "mm_stl_rejected": not ctrl5["ok"],
        "mm_stl_volume_ratio": ctrl5["formats"]["stl"]["volume_ratio"],
        "edited_protocol_refused": True,
    },
    "sibling_workarounds": writer["sibling_workarounds"],
    "verdict": writer["verdict"] if indep["ok"] else "falsifier-holds",
}
out = pathlib.Path(sys.argv[5])
out.parent.mkdir(parents=True, exist_ok=True)
out.write_text(json.dumps(combined, indent=2, sort_keys=True) + "\n", encoding="utf-8")
' "${WRITER_RUN1}" "${VERIFY_OUT}" "${CTRL4_OUT}" "${CTRL5_OUT}" "${OUT_RECEIPT}"
  e2e_assert_eq "write_combined_receipt_exit" "${E2E_LAST_EXIT}" "0" --gate "KILL-PACKET"
fi

case "${WRITER_VERDICT}" in
  falsifier-rejected|falsifier-holds)
    e2e_assert_eq "verdict_vocabulary_valid" "1" "1" --gate "KILL-PACKET"
    ;;
  *)
    e2e_assert_eq "verdict_vocabulary_valid" "${WRITER_VERDICT}" "falsifier-rejected|falsifier-holds" --gate "KILL-PACKET"
    exit 1
    ;;
esac

# ---------------------------------------------------------------------------
# Step 5: Optional native pilot register & printout check
# ---------------------------------------------------------------------------
if [ "${MEASURE_ONLY}" = "1" ]; then
  e2e_skip "Native register and printout queries skipped under --measure-only"
  exit 0
fi

e2e_step "register_check" "Verify pilots.toml, docs/delivery/pilots.md printout, and WP-71 funding query"
PILOTS_TARGET="${TARGET_BASE}/conformance"
mkdir -p "${PILOTS_TARGET}"
e2e_cmd --name "pilots_check" -- \
  env "CARGO_TARGET_DIR=${PILOTS_TARGET}" "CARGO_BUILD_BUILD_DIR=${PILOTS_TARGET}" \
  cargo run ${CARGO_EXTRA_FLAGS[@]+"${CARGO_EXTRA_FLAGS[@]}"} -j 2 -p frob-conformance --example pilots -- check
e2e_assert_eq "pilots_check_exit" "${E2E_LAST_EXIT}" "0" --gate "KILL-PACKET"

e2e_cmd --name "pilots_printout_check" -- \
  env "CARGO_TARGET_DIR=${PILOTS_TARGET}" "CARGO_BUILD_BUILD_DIR=${PILOTS_TARGET}" \
  cargo run ${CARGO_EXTRA_FLAGS[@]+"${CARGO_EXTRA_FLAGS[@]}"} -j 2 -p frob-conformance --example pilots -- printout --check
e2e_assert_eq "pilots_printout_check_exit" "${E2E_LAST_EXIT}" "0" --gate "KILL-PACKET"

e2e_cmd --name "pilots_fundable_bd407" -- \
  env "CARGO_TARGET_DIR=${PILOTS_TARGET}" "CARGO_BUILD_BUILD_DIR=${PILOTS_TARGET}" \
  cargo run ${CARGO_EXTRA_FLAGS[@]+"${CARGO_EXTRA_FLAGS[@]}"} -j 2 -p frob-conformance --example pilots -- fundable BD-407
e2e_assert_eq "pilots_fundable_bd407_exit" "${E2E_LAST_EXIT}" "0" --gate "KILL-PACKET"
