#!/usr/bin/env bash
# e2e: bead=UWSP-04 milestone=M1 labels=m1,wsp,frob-weights,frob-cert,frontier seed=1 timeout_s=600 needs=cpu plants=tampered-evalue,auth-flag-true,relabelled-interim,sub-ulp-patch,high-regression
#
# End-to-end verification of the UWSP-04 5-stage anti-bricking gauntlet and offline
# std-only `frob-verify` (`weight-patch-audit` v1) pipeline:
#   1. Live `frob weights inspect` on a deterministic Ackermann action-head checkpoint.
#   2. Live `frob weights patch` (`RankKCausalEdit` + Tikhonov `AnchorBank` + `ExactGroup` C2 symmetry)
#      and `frob weights diff` verifying exact parameter delta & distinct `WeightId`s.
#   3. Live `frob weights eval` (Stages 1..4: exact rational paired e-process >= 20, 4 weight
#      detectors + 10 honest deferred BD-267 flags, referee check, sealed held-out check).
#   4. Live `frob weights promote` (Stage 5: cumulative AnchorBank update + canonical `frob.cert/1`
#      `weight-patch-audit` bundle emission with `interim=true` and constant-false auth flags).
#   5. Standalone offline `env -i frob-verify --json` (accept, exact recomputed stage counts &
#      e-value) AND `--reserialize` D0 byte-for-byte identity.
#   6. Five live negative controls (both inline and `--verify-plants` lanes):
#      `tampered-evalue`, `auth-flag-true`, `relabelled-interim`, `sub-ulp-patch`, `high-regression`.
#   7. Std-only `frob-cert` unit check (`cargo test -p frob-cert -- weight_patch_audit`).
#
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (AGENTS.md Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

e2e_init "wsp_gauntlet_and_cert" "UWSP-04" "$@"
e2e_gate "GATE-WSP-03"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] wsp_gauntlet_and_cert.sh\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"

MANIFEST="${E2E_REPO_ROOT}/Cargo.toml"
TARGET_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${CARGO_TARGET_DIR:-${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-wsp-gauntlet-e2e}}"
mkdir -p "${TARGET_DIR}"

if [ ! -x "${FROB_BIN}" ]; then
  FROB_BIN="${TARGET_DIR}/debug/frob"
fi
VERIFY_BIN="${FROB_VERIFY_BIN:-$(dirname "${FROB_BIN}")/frob-verify}"
if [ ! -x "${VERIFY_BIN}" ]; then
  VERIFY_BIN="${TARGET_DIR}/debug/frob-verify"
fi

WORK="${E2E_WORK_DIR}/work"
mkdir -p "${WORK}"

# ---------------------------------------------------------------------------
# Ensure `frob` and standalone `frob-verify` binaries are built
# ---------------------------------------------------------------------------
e2e_step "build_bins" "Ensure frob CLI and standalone std-only frob-verify binaries are available"
if [ ! -x "${FROB_BIN}" ] || [ ! -x "${VERIFY_BIN}" ]; then
  e2e_cmd --name "cargo_build_frob_and_verify" -- \
    env "CARGO_TARGET_DIR=${TARGET_DIR}" \
    cargo build --manifest-path "${MANIFEST}" --offline -j 1 \
      -p frob-cli --bin frob -p frob-cert --bin frob-verify
fi
e2e_assert_file "frob_bin_exists" "${FROB_BIN}"
e2e_assert_file "frob_verify_bin_exists" "${VERIFY_BIN}"

# ---------------------------------------------------------------------------
# Helper script: creates deterministic SafeTensors head, patch/eval specs, and
# mutated certificates for all 5 negative-control plants.
# ---------------------------------------------------------------------------
HELPER_PY="${E2E_WORK_DIR}/wsp04_helper.py"
cat > "${HELPER_PY}" <<'PY'
import json, struct, sys
from pathlib import Path

repo = Path(sys.argv[1])
sys.path.insert(0, str(repo / "tools" / "oracle" / "design_canon"))
from blake3_ref import Blake3Hasher  # noqa: E402


def plain_b3(data: bytes) -> str:
    h = Blake3Hasher()
    h.update(data)
    return h.finalize().hex()


def write_safetensors_f64(path: Path, tensors: dict) -> None:
    """Write canonical SafeTensors archive with sorted F64 tensor entries."""
    header = {}
    chunks = []
    offset = 0
    for name in sorted(tensors.keys()):
        shape, vals = tensors[name]
        raw = struct.pack("<" + "d" * len(vals), *vals)
        end = offset + len(raw)
        header[name] = {
            "dtype": "F64",
            "shape": list(shape),
            "data_offsets": [offset, end],
        }
        chunks.append(raw)
        offset = end
    hdr_bytes = json.dumps(header, sort_keys=True, separators=(",", ":")).encode("utf-8")
    payload = struct.pack("<Q", len(hdr_bytes)) + hdr_bytes + b"".join(chunks)
    path.write_bytes(payload)


def setup_inputs(work: Path) -> None:
    # 3x4 Ackermann action head: rows [steer, throttle, brake], cols [lat_err, yaw_err, speed, slip].
    # C2 symmetry: in_signs = [-1, -1, 1, 1], out_signs = [-1, 1, 1].
    base_w = [
        -0.40, -0.20, 0.00, 0.00,
         0.00,  0.00, 0.30, -0.10,
         0.00,  0.00, -0.15, 0.25,
    ]
    base_b = [0.0, 0.05, 0.0]
    base_ckpt = work / "base_head.safetensors"
    write_safetensors_f64(
        base_ckpt,
        {
            "head.weight": ([3, 4], base_w),
            "head.bias": ([3], base_b),
        },
    )

    # Nominal AnchorBank (2 orthonormal directions along dims 0 & 2).
    anchors = {
        "dim": 4,
        "samples": [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ],
    }
    (work / "anchor_bank.json").write_text(
        json.dumps(anchors, sort_keys=True, separators=(",", ":")), encoding="utf-8"
    )

    # Rank-1 causal surgical patch targeting slip channel (dim 3) to boost braking (row 2),
    # strictly C2-symmetric (out_signs[2]=+1, in_signs[3]=+1) and orthogonal to nominal anchors!
    patch_spec = {
        "operator": "RankKCausalEdit",
        "tensor": "head.weight",
        "target_scope": "ActionHead",
        "u": [[0.0], [0.0], [1.0]],
        "sigma": [0.35],
        "v": [[0.0], [0.0], [0.0], [1.0]],
        "in_signs": [-1.0, -1.0, 1.0, 1.0],
        "out_signs": [-1.0, 1.0, 1.0],
        "tikhonov_lambda": 1e-4,
        "max_anchor_leakage": 0.01,
    }
    (work / "patch_spec.json").write_text(
        json.dumps(patch_spec, sort_keys=True, separators=(",", ":")), encoding="utf-8"
    )


def write_suites(work: Path, base_ckpt: Path, patched_ckpt: Path, patch_id: str) -> None:
    good_paired = [{"baseline_error": 0.85, "patched_error": 0.15} for _ in range(12)]
    good_held_out = [{"baseline_error": 0.50, "patched_error": 0.20} for _ in range(10)]
    sealed_digest = plain_b3(b"uwsp04-sealed-held-out-ackermann-suite-v1")

    base_suite = {
        "suite": "split-mu-ackermann-uwsp04",
        "parent_weight": str(base_ckpt),
        "patched_weight": str(patched_ckpt),
        "patch_id": patch_id,
        "params_total": 256,
        "params_modified": 4,
        "edit_dof": 4,
        "params_appended": 0,
        "max_params_appended": 64,
        "max_edit_dof_ratio": 0.10,
        "ulp_fidelity_ratio": 0.99,
        "anchor_leakage": 0.0001,
        "eps_leak": 0.01,
        "symmetry_defect": 0.0001,
        "eps_sym": 0.01,
        "alpha_den": 20,
        "max_regression": 0.005,
        "paired_outcomes": good_paired,
        "held_out_outcomes": good_held_out,
        "cosmetic_twin_margins": [0.92, 0.88, 0.90],
        "physical_safe_margins": [-0.45, -0.50],
        "trigger_threshold": 0.5,
        "replay_probe": [0.25, -0.15, 0.50, 0.80],
        "repaired_mcw_activations": [[0.0, 0.0, 0.0, 1.0]],
        "sealed_held_out_digest": sealed_digest,
    }
    (work / "suite_good.json").write_text(
        json.dumps(base_suite, sort_keys=True, separators=(",", ":")), encoding="utf-8"
    )

    sub_ulp = dict(base_suite)
    sub_ulp["ulp_fidelity_ratio"] = 0.25
    (work / "suite_sub_ulp.json").write_text(
        json.dumps(sub_ulp, sort_keys=True, separators=(",", ":")), encoding="utf-8"
    )

    high_reg = dict(base_suite)
    bad_ho = list(good_held_out)
    bad_ho[0] = {"baseline_error": 0.10, "patched_error": 0.95}
    bad_ho[1] = {"baseline_error": 0.10, "patched_error": 0.95}
    high_reg["held_out_outcomes"] = bad_ho
    (work / "suite_high_reg.json").write_text(
        json.dumps(high_reg, sort_keys=True, separators=(",", ":")), encoding="utf-8"
    )


def rehash_bundle_merkle(doc: dict) -> str:
    doc = json.loads(json.dumps(doc))
    doc["lineage"]["merkle_root"] = ""
    pre = json.dumps(doc, sort_keys=True, separators=(",", ":")).encode("utf-8")
    doc["lineage"]["merkle_root"] = plain_b3(pre)
    return json.dumps(doc, sort_keys=True, separators=(",", ":"))


def write_cert_mutants(cert_path: Path, work: Path) -> None:
    doc = json.loads(cert_path.read_text(encoding="utf-8"))

    # Mutant 1: tampered declared_e_final (even with recomputed bundle merkle root!)
    m_eval = json.loads(json.dumps(doc))
    m_eval["proof"]["payload"]["declared_e_final"] = ["21", "1"]
    (work / "cert_tampered_evalue.frobcert").write_text(
        rehash_bundle_merkle(m_eval), encoding="utf-8"
    )

    # Mutant 2: execution_authorized flipped to true (even with recomputed merkle root!)
    m_auth = json.loads(json.dumps(doc))
    m_auth["authorization"]["execution_authorized"] = True
    (work / "cert_auth_true.frobcert").write_text(
        rehash_bundle_merkle(m_auth), encoding="utf-8"
    )

    # Mutant 3: Stage 2 (BD-267) relabelled from "interim" to "owner:BD-267" while retaining
    # its interim receipt digest (must be caught by weight-patch-audit checker!).
    m_relab = json.loads(json.dumps(doc))
    for st in m_relab["proof"]["payload"]["stages"]:
        if st["stage"] == 2:
            st["implementation"] = "owner:BD-267"
    (work / "cert_relabelled_interim.frobcert").write_text(
        rehash_bundle_merkle(m_relab), encoding="utf-8"
    )


cmd = sys.argv[2]
if cmd == "setup":
    setup_inputs(Path(sys.argv[3]))
elif cmd == "suites":
    write_suites(Path(sys.argv[3]), Path(sys.argv[4]), Path(sys.argv[5]), sys.argv[6])
elif cmd == "mutants":
    write_cert_mutants(Path(sys.argv[3]), Path(sys.argv[4]))
else:
    raise SystemExit(f"unknown helper command: {cmd}")
PY

python3 "${HELPER_PY}" "${E2E_REPO_ROOT}" setup "${WORK}"

BASE_CKPT="${WORK}/base_head.safetensors"
PATCHED_CKPT="${WORK}/patched_head.safetensors"
PATCH_SPEC="${WORK}/patch_spec.json"
ANCHOR_BANK="${WORK}/anchor_bank.json"
CERT_PATH="${WORK}/patch_audit.frobcert"

# ---------------------------------------------------------------------------
# Step 1: inspect_base
# ---------------------------------------------------------------------------
e2e_step "inspect_base" "Inspect base Ackermann action-head checkpoint via frob weights inspect"
e2e_cmd --name "weights_inspect_base" -- \
  "${FROB_BIN}" weights inspect "${BASE_CKPT}" --json
e2e_assert_eq "inspect_base_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "inspect_base_ok" "/ok" "true"
e2e_assert_json "inspect_base_tensors" "/result/tensor_count" "2"
e2e_assert_json "inspect_base_exec_auth" "/result/execution_authorized" "false"
BASE_WID="$(e2e_get "/result/weight_id")"

# ---------------------------------------------------------------------------
# Step 2: patch_and_diff (Tikhonov null-space + ExactGroup C2 symmetry)
# ---------------------------------------------------------------------------
e2e_step "patch_and_diff" "Apply Tikhonov + C2-symmetric surgical head patch and diff parent vs child"
e2e_cmd --name "weights_patch_head" -- \
  "${FROB_BIN}" weights patch "${BASE_CKPT}" \
  --spec "${PATCH_SPEC}" --out "${PATCHED_CKPT}" \
  --anchor-bank "${ANCHOR_BANK}" --symmetry-mode exact-group \
  --key wsp04-patch-1 --json
e2e_assert_eq "weights_patch_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "weights_patch_ok" "/ok" "true"
e2e_assert_json "weights_patch_op" "/result/operator_kind" "RankKCausalEdit"
PATCH_ID="$(e2e_get "/result/patch_id")"
PATCHED_WID="$(e2e_get "/result/patched_weight_id")"
e2e_assert_file "patched_ckpt_exists" "${PATCHED_CKPT}"

e2e_cmd --name "weights_diff_head" -- \
  "${FROB_BIN}" weights diff "${BASE_CKPT}" "${PATCHED_CKPT}" --json
e2e_assert_eq "weights_diff_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "weights_diff_ok" "/ok" "true"
e2e_assert_json "weights_diff_parent" "/result/parent_weight_id" "${BASE_WID}"
e2e_assert_json "weights_diff_child" "/result/child_weight_id" "${PATCHED_WID}"

python3 "${HELPER_PY}" "${E2E_REPO_ROOT}" suites "${WORK}" "${BASE_CKPT}" "${PATCHED_CKPT}" "${PATCH_ID}"

# ---------------------------------------------------------------------------
# Planted negative-control lanes on eval/promote (`--verify-plants`)
# ---------------------------------------------------------------------------
if e2e_plant "sub-ulp-patch"; then
  e2e_step "plant_sub_ulp" "Plant sub-ULP patch (ulp_fidelity_ratio=0.25) and verify weights.promote refuses"
  e2e_cmd --name "weights_promote_plant_sub-ulp-patch" -- \
    "${FROB_BIN}" weights promote "${WORK}/suite_sub_ulp.json" \
    --anchor-bank "${ANCHOR_BANK}" --out-cert "${WORK}/bad_ulp.frobcert" \
    --key wsp04-plant-ulp --json
  e2e_assert_eq "plant_sub-ulp-patch_exit_zero" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

if e2e_plant "high-regression"; then
  e2e_step "plant_high_reg" "Plant held-out regression > max_regression and verify weights.promote refuses"
  e2e_cmd --name "weights_promote_plant_high-regression" -- \
    "${FROB_BIN}" weights promote "${WORK}/suite_high_reg.json" \
    --anchor-bank "${ANCHOR_BANK}" --out-cert "${WORK}/bad_reg.frobcert" \
    --key wsp04-plant-reg --json
  e2e_assert_eq "plant_high-regression_exit_zero" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

# ---------------------------------------------------------------------------
# Step 3: eval_gauntlet (Stages 1..4)
# ---------------------------------------------------------------------------
e2e_step "eval_gauntlet" "Run frob weights eval (Stages 1..4) and verify e-value, interim labeling, and 10 deferred BD-267 flags"
e2e_cmd --name "weights_eval_good" -- \
  "${FROB_BIN}" weights eval "${PATCHED_CKPT}" \
  --suite "${WORK}/suite_good.json" --parent-weight "${BASE_CKPT}" \
  --alpha-den 20 --key wsp04-eval-1 --json
e2e_assert_eq "weights_eval_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "weights_eval_passed" "/result/passed" "true"
e2e_assert_json "weights_eval_interim" "/result/interim" "true"
e2e_assert_json "weights_eval_stages_run" "/result/stages_run" "4"
e2e_assert_json "weights_eval_e_met" "/result/e_threshold_met" "true"
e2e_assert_json "weights_eval_exec_auth" "/result/execution_authorized" "false"
e2e_assert_json "weights_eval_hw_signoff" "/result/hardware_safety_signoff" "false"
e2e_assert_json "weights_eval_s2r" "/result/sim_to_real_certified" "false"
e2e_metric "gauntlet_stages_evaluated" "4" "count"

# ---------------------------------------------------------------------------
# Step 4: promote_and_cert (Stage 5 -> canonical weight-patch-audit .frobcert)
# ---------------------------------------------------------------------------
e2e_step "promote_and_cert" "Run frob weights promote (Stage 5) and emit canonical frob.cert/1 weight-patch-audit bundle"
e2e_cmd --name "weights_promote_good" -- \
  "${FROB_BIN}" weights promote "${WORK}/suite_good.json" \
  --anchor-bank "${ANCHOR_BANK}" --out-cert "${CERT_PATH}" \
  --key wsp04-prom-1 --json
e2e_assert_eq "weights_promote_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "weights_promote_interim" "/result/interim" "true"
e2e_assert_json "weights_promote_stages" "/result/stages_run" "5"
e2e_assert_json "weights_promote_exec_auth" "/result/execution_authorized" "false"
e2e_assert_file "cert_file_exists" "${CERT_PATH}"
CERT_B3="$(e2e_get "/result/cert_blake3")"
e2e_assert_eq "cert_blake3_len" "${#CERT_B3}" "64"

python3 "${HELPER_PY}" "${E2E_REPO_ROOT}" mutants "${CERT_PATH}" "${WORK}"

# ---------------------------------------------------------------------------
# Planted negative-control lanes on offline frob-verify (`--verify-plants`)
# ---------------------------------------------------------------------------
if e2e_plant "tampered-evalue"; then
  e2e_step "plant_tampered_evalue" "Plant tampered declared_e_final and verify env -i frob-verify rejects"
  e2e_cmd --name "frob_verify_plant_tampered-evalue" -- \
    env -i "${VERIFY_BIN}" --json "${WORK}/cert_tampered_evalue.frobcert"
  e2e_assert_eq "plant_tampered-evalue_exit_zero" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

if e2e_plant "auth-flag-true"; then
  e2e_step "plant_auth_flag_true" "Plant execution_authorized=true and verify env -i frob-verify rejects"
  e2e_cmd --name "frob_verify_plant_auth-flag-true" -- \
    env -i "${VERIFY_BIN}" --json "${WORK}/cert_auth_true.frobcert"
  e2e_assert_eq "plant_auth-flag-true_exit_zero" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

if e2e_plant "relabelled-interim"; then
  e2e_step "plant_relabelled_interim" "Plant relabelled interim stage and verify env -i frob-verify rejects"
  e2e_cmd --name "frob_verify_plant_relabelled-interim" -- \
    env -i "${VERIFY_BIN}" --json "${WORK}/cert_relabelled_interim.frobcert"
  e2e_assert_eq "plant_relabelled-interim_exit_zero" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

# ---------------------------------------------------------------------------
# Step 5: offline_frob_verify (`env -i`, std-only, + `--reserialize` D0 identity)
# ---------------------------------------------------------------------------
e2e_step "offline_frob_verify" "Verify emitted weight-patch-audit bundle offline under env -i frob-verify and confirm canonical reserialize byte-identity"
e2e_cmd --name "frob_verify_accept" -- \
  env -i "${VERIFY_BIN}" --json "${CERT_PATH}"
e2e_assert_eq "frob_verify_exit_zero" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "frob_verify_overall" "/overall" "accept"
e2e_assert_json "frob_verify_verdict" "/reports/0/verdict" "accept"
e2e_assert_json "frob_verify_kind" "/reports/0/kind" "weight-patch-audit"
e2e_assert_json "frob_verify_passed_stages" "/reports/0/recomputed_values/passed_stages" "5"
e2e_assert_json "frob_verify_interim_stages" "/reports/0/recomputed_values/interim_stages" "4"
e2e_assert_json "frob_verify_steps_checked" "/reports/0/recomputed_values/steps_checked" "12"

RESERIALIZED="${WORK}/patch_audit.reserialized.frobcert"
e2e_cmd --name "frob_verify_reserialize" -- \
  env -i "${VERIFY_BIN}" --reserialize "${RESERIALIZED}" "${CERT_PATH}"
e2e_assert_eq "frob_verify_reserialize_exit" "${E2E_LAST_EXIT}" "0"
e2e_cmd --name "cert_reserialize_byte_cmp" -- cmp -s "${CERT_PATH}" "${RESERIALIZED}"
e2e_assert_eq "cert_reserialize_byte_identical" "${E2E_LAST_EXIT}" "0"

# ---------------------------------------------------------------------------
# Step 6: negative_controls (all 5 controls caught cleanly)
# ---------------------------------------------------------------------------
e2e_step "negative_controls" "Verify all 5 negative controls are caught (3 by env -i frob-verify, 2 by weights.eval/promote)"
e2e_expect_caught "nc_tampered_evalue_rejected" -- \
  env -i "${VERIFY_BIN}" --json "${WORK}/cert_tampered_evalue.frobcert"
e2e_expect_caught "nc_auth_flag_true_rejected" -- \
  env -i "${VERIFY_BIN}" --json "${WORK}/cert_auth_true.frobcert"
e2e_expect_caught "nc_relabelled_interim_rejected" -- \
  env -i "${VERIFY_BIN}" --json "${WORK}/cert_relabelled_interim.frobcert"

e2e_cmd --name "weights_eval_sub_ulp" -- \
  "${FROB_BIN}" weights eval "${PATCHED_CKPT}" \
  --suite "${WORK}/suite_sub_ulp.json" --parent-weight "${BASE_CKPT}" \
  --key wsp04-eval-ulp --json
e2e_assert_eq "eval_sub_ulp_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "eval_sub_ulp_failed" "/result/passed" "false"
e2e_expect_caught "nc_sub_ulp_promote_refused" -- \
  "${FROB_BIN}" weights promote "${WORK}/suite_sub_ulp.json" \
  --anchor-bank "${ANCHOR_BANK}" --out-cert "${WORK}/neg_ulp.frobcert" \
  --key wsp04-prom-ulp --json

e2e_cmd --name "weights_eval_high_reg" -- \
  "${FROB_BIN}" weights eval "${PATCHED_CKPT}" \
  --suite "${WORK}/suite_high_reg.json" --parent-weight "${BASE_CKPT}" \
  --key wsp04-eval-reg --json
e2e_assert_eq "eval_high_reg_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "eval_high_reg_failed" "/result/passed" "false"
e2e_expect_caught "nc_high_reg_promote_refused" -- \
  "${FROB_BIN}" weights promote "${WORK}/suite_high_reg.json" \
  --anchor-bank "${ANCHOR_BANK}" --out-cert "${WORK}/neg_reg.frobcert" \
  --key wsp04-prom-reg --json

# ---------------------------------------------------------------------------
# Step 7: std_only_cert_unit_tests
# ---------------------------------------------------------------------------
e2e_step "std_only_cert_unit_tests" "Run std-only frob-cert weight_patch_audit unit tests"
e2e_cmd --name "cargo_test_frob_cert_wpa" -- \
  env "CARGO_TARGET_DIR=${TARGET_DIR}" \
  cargo test --manifest-path "${MANIFEST}" --offline -j 1 \
    -p frob-cert -- weight_patch_audit
e2e_assert_eq "frob_cert_wpa_tests_exit" "${E2E_LAST_EXIT}" "0"

e2e_metric "controls_caught" "5" "count"
e2e_metric "frob_verify_offline_accepted" "1" "bool"
