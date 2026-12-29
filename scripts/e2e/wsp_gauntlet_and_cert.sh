#!/usr/bin/env bash
# e2e: bead=UWSP-04 milestone=M1 labels=m1,wsp,frob-weights,frob-cert,frontier seed=1 timeout_s=600 needs=cpu plants=tampered-evalue,auth-flag-true,relabelled-interim,sub-ulp-patch,high-regression
#
# End-to-end verification of the UWSP-04 / frob-2f3tl 5-stage anti-bricking gauntlet and offline
# std-only `frob-verify` (`weight-patch-audit` v1) pipeline:
#   0. Production unavailability check (VERBS-weights): default `frob weights eval` / `promote`
#      remain unlinked (`linked=false`, `FROB-REF-724` exit 5); misspelled harness env refuses `802`.
#   1. Live `frob weights inspect` on a deterministic Ackermann action-head checkpoint.
#   2. Live `frob weights patch` for two independent patches A and B (`RankKCausalEdit` + Tikhonov
#      `AnchorBank` + `ExactGroup` C2 symmetry) and `frob weights diff`.
#   3. Live `frob weights eval` (under explicit interim harness) for A and B at the same suite
#      display name, emitting canonical bound `eval_receipt` files with distinct stage digests.
#   4. Live `frob weights promote` consuming actual `eval_receipt` files to emit `cert_a.frobcert`
#      and `cert_b.frobcert` (`interim=true`, constant-false auth flags).
#   5. Standalone offline `env -i frob-verify --json` + `--reserialize` D0 byte-identity on A & B.
#   6. Cross-run, swapped-stage/sealed/holdout/replay-probe, missing-replay, and non-interim-owner
#      rejections at both handler entry (unchanged bank, no cert written) and `env -i frob-verify`
#      (outer envelopes rehashed, specific failing field asserted).
#   7. Separate offline fixed-stake transcript hand case: 14 increments d=1/2, stake 1/2 at
#      threshold 20 -> (5/4)^14 accepts and (5/4)^13 rejects at `proof.payload.declared_e_final`.
#   8. All five existing negative controls (both inline and `--verify-plants` lanes):
#      `tampered-evalue`, `auth-flag-true`, `relabelled-interim`, `sub-ulp-patch`, `high-regression`.
#   9. Durable cross-process promotion, cumulative anchor protection, idempotent key replay &
#      conflict, stale predecessor refusal, before/after publication-boundary crash recovery,
#      independent Python `frob.anchor_bank/2` digest reconstruction, and offline `frob-verify`
#      (`frob-hcz7d`).
#  10. Std-only `frob-cert` unit check (`cargo test -p frob-cert -- weight_patch_audit`).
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

assert_distinct() {
  local name="$1"
  local lhs="$2"
  local rhs="$3"
  local diff_flag="0"
  if [ "${lhs}" != "${rhs}" ]; then
    diff_flag="1"
  fi
  e2e_assert_eq "${name}" "${diff_flag}" "1"
}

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
# Helper script: deterministic SafeTensors heads, A/B suites, rehashed-envelope
# cross-run cert mutants, and the independent fixed-stake (5/4)^14 vs (5/4)^13
# offline transcript bundles.
# ---------------------------------------------------------------------------
HELPER_PY="${E2E_WORK_DIR}/wsp04_helper.py"
# Extract embedded Python from file instead of piping a >16 KiB heredoc
# (avoids macOS Homebrew GNU bash 5.3 heredoc_write pipe deadlock).
python3 -B -c '
import pathlib, sys
src = pathlib.Path(sys.argv[1]).read_text(encoding="utf-8")
body = src.split(": <<\x27WSP04_HELPER_PY\x27\n", 1)[1].split("\nWSP04_HELPER_PY\n", 1)[0] + "\n"
pathlib.Path(sys.argv[2]).write_text(body, encoding="utf-8")
' "${BASH_SOURCE[0]}" "${HELPER_PY}"
if false; then : <<'WSP04_HELPER_PY'
import json, struct, sys
from pathlib import Path

repo = Path(sys.argv[1])
sys.path.insert(0, str(repo / "tools" / "oracle" / "design_canon"))
from blake3_ref import Blake3Hasher  # noqa: E402


def plain_b3(data: bytes) -> str:
    h = Blake3Hasher()
    h.update(data)
    return h.finalize().hex()


def domain_b3(domain: str, data: bytes) -> str:
    return plain_b3(domain.encode("utf-8") + b"\x00" + data)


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
    base_w = [
        -0.40, -0.20, 0.00, 0.00,
         0.00,  0.00, 0.30, -0.10,
         0.00,  0.00, -0.15, 0.25,
    ]
    base_b = [0.0, 0.05, 0.0]
    write_safetensors_f64(
        work / "base_head.safetensors",
        {
            "head.weight": ([3, 4], base_w),
            "head.bias": ([3], base_b),
        },
    )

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

    for label, sigma in [("a", 0.35), ("b", 0.45)]:
        patch_spec = {
            "operator": "RankKCausalEdit",
            "tensor": "head.weight",
            "target_scope": "ActionHead",
            "u": [[0.0], [0.0], [1.0]],
            "sigma": [sigma],
            "v": [[0.0], [0.0], [0.0], [1.0]],
            "in_signs": [-1.0, -1.0, 1.0, 1.0],
            "out_signs": [-1.0, 1.0, 1.0],
            "tikhonov_lambda": 1e-4,
            "max_anchor_leakage": 0.01,
        }
        (work / f"patch_spec_{label}.json").write_text(
            json.dumps(patch_spec, sort_keys=True, separators=(",", ":")), encoding="utf-8"
        )


def write_suites(
    work: Path,
    base_ckpt: Path,
    patched_a: Path,
    patch_id_a: str,
    patched_a_wid: str,
    patched_b: Path,
    patch_id_b: str,
) -> None:
    good_paired_a = [{"baseline_error": 0.85, "patched_error": 0.15} for _ in range(12)]
    good_paired_b = [{"baseline_error": 0.82, "patched_error": 0.14} for _ in range(12)]
    good_ho_a = [{"baseline_error": 0.50, "patched_error": 0.20} for _ in range(10)]
    good_ho_b = [{"baseline_error": 0.48, "patched_error": 0.18} for _ in range(10)]
    sealed_a = plain_b3(b"uwsp04-sealed-held-out-ackermann-suite-A-v1")
    sealed_b = plain_b3(b"uwsp04-sealed-held-out-ackermann-suite-B-v1")

    suite_a = {
        "suite": "split-mu-ackermann-uwsp04",
        "parent_weight": str(base_ckpt),
        "patched_weight": str(patched_a),
        "patch_id": patch_id_a,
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
        "paired_outcomes": good_paired_a,
        "held_out_outcomes": good_ho_a,
        "cosmetic_twin_margins": [0.92, 0.88, 0.90],
        "physical_safe_margins": [-0.45, -0.50],
        "trigger_threshold": 0.5,
        "replay_probe": [0.25, -0.15, 0.50, 0.80],
        "repaired_mcw_activations": [[0.0, 0.0, 0.0, 1.0]],
        "sealed_held_out_digest": sealed_a,
    }
    (work / "suite_a.json").write_text(
        json.dumps(suite_a, sort_keys=True, separators=(",", ":")), encoding="utf-8"
    )
    for label in ("a", "b"):
        saved = work / f"{label}.fwpatch"
        measured = dict(suite_a, patch_path=str(saved), patch_blake3=plain_b3(saved.read_bytes()))
        (work / f"measured_{label}.json").write_text(
            json.dumps(measured, sort_keys=True, separators=(",", ":")), encoding="utf-8"
        )

    # Independent passing run B sharing the EXACT SAME suite display name.
    suite_b = dict(suite_a)
    suite_b.update(
        {
            "patched_weight": str(patched_b),
            "patch_id": patch_id_b,
            "paired_outcomes": good_paired_b,
            "held_out_outcomes": good_ho_b,
            "replay_probe": [0.10, 0.45, -0.30, 0.65],
            "sealed_held_out_digest": sealed_b,
        }
    )
    (work / "suite_b.json").write_text(
        json.dumps(suite_b, sort_keys=True, separators=(",", ":")), encoding="utf-8"
    )

    # Changed replay probe only (same weights/suite/outcomes as A).
    changed_probe = dict(suite_a)
    changed_probe["replay_probe"] = [-0.40, 0.35, 0.15, -0.25]
    (work / "suite_a_changed_probe.json").write_text(
        json.dumps(changed_probe, sort_keys=True, separators=(",", ":")), encoding="utf-8"
    )

    # Absent replay_layer manifest (carries patched_weight_id only, no checkpoint file).
    no_replay = dict(suite_a)
    del no_replay["patched_weight"]
    no_replay["patched_weight_id"] = patched_a_wid
    (work / "suite_a_no_replay.json").write_text(
        json.dumps(no_replay, sort_keys=True, separators=(",", ":")), encoding="utf-8"
    )

    sub_ulp = dict(suite_a)
    sub_ulp["ulp_fidelity_ratio"] = 0.25
    (work / "suite_sub_ulp.json").write_text(
        json.dumps(sub_ulp, sort_keys=True, separators=(",", ":")), encoding="utf-8"
    )

    high_reg = dict(suite_a)
    bad_ho = list(good_ho_a)
    bad_ho[0] = {"baseline_error": 0.10, "patched_error": 0.95}
    bad_ho[1] = {"baseline_error": 0.10, "patched_error": 0.95}
    high_reg["held_out_outcomes"] = bad_ho
    (work / "suite_high_reg.json").write_text(
        json.dumps(high_reg, sort_keys=True, separators=(",", ":")), encoding="utf-8"
    )


def splice_stage2_receipt(rec_a_path: Path, rec_b_path: Path, out_path: Path) -> None:
    ra = json.loads(rec_a_path.read_text(encoding="utf-8"))
    rb = json.loads(rec_b_path.read_text(encoding="utf-8"))
    ra["stages"][1] = rb["stages"][1]
    out_path.write_text(
        json.dumps(ra, sort_keys=True, separators=(",", ":")), encoding="utf-8"
    )


def rehash_bundle(doc: dict, rehash_query: bool = False) -> str:
    doc = json.loads(json.dumps(doc))
    if rehash_query:
        q = json.loads(doc["query"]["bytes"])
        p = doc["proof"]["payload"]
        q["parent_weight_id"] = p["parent_weight_id"]
        q["patched_weight_id"] = p["patched_weight_id"]
        q["patch_id"] = p["patch_id"]
        q["suite"] = p["suite"]
        q["sealed_held_out_digest"] = p["sealed_held_out_digest"]
        q["eval_receipt_digest"] = p["eval_receipt_digest"]
        q["interim"] = p["claim_carries_interim"]
        q_bytes = json.dumps(q, sort_keys=True, separators=(",", ":"))
        doc["query"]["bytes"] = q_bytes
        doc["query"]["blake3"] = plain_b3(q_bytes.encode("utf-8"))
    doc["lineage"]["merkle_root"] = ""
    pre = json.dumps(doc, sort_keys=True, separators=(",", ":")).encode("utf-8")
    doc["lineage"]["merkle_root"] = plain_b3(pre)
    return json.dumps(doc, sort_keys=True, separators=(",", ":"))


def write_cert_mutants(cert_a_path: Path, cert_b_path: Path, work: Path) -> None:
    doc_a = json.loads(cert_a_path.read_text(encoding="utf-8"))
    doc_b = json.loads(cert_b_path.read_text(encoding="utf-8"))

    # Existing Negative Control 1: tampered declared_e_final (rehashed outer merkle).
    m_eval = json.loads(json.dumps(doc_a))
    m_eval["proof"]["payload"]["declared_e_final"] = ["21", "1"]
    (work / "cert_tampered_evalue.frobcert").write_text(
        rehash_bundle(m_eval), encoding="utf-8"
    )

    # Existing Negative Control 2: execution_authorized=true (rehashed outer merkle).
    m_auth = json.loads(json.dumps(doc_a))
    m_auth["authorization"]["execution_authorized"] = True
    (work / "cert_auth_true.frobcert").write_text(
        rehash_bundle(m_auth), encoding="utf-8"
    )

    # Existing Negative Control 3: Stage 2 relabelled from interim to owner:BD-267 (same receipt).
    m_relab = json.loads(json.dumps(doc_a))
    for st in m_relab["proof"]["payload"]["stages"]:
        if st["stage"] == 2:
            st["implementation"] = "owner:BD-267"
    (work / "cert_relabelled_interim.frobcert").write_text(
        rehash_bundle(m_relab), encoding="utf-8"
    )

    # Cross-run & incomplete rehashed-envelope mutants (frob-2f3tl):
    # A. Stage 2 from B spliced into A.
    m_s2 = json.loads(json.dumps(doc_a))
    m_s2["proof"]["payload"]["stages"][1] = doc_b["proof"]["payload"]["stages"][1]
    (work / "cert_cross_stage2.frobcert").write_text(
        rehash_bundle(m_s2), encoding="utf-8"
    )

    # B. Swapped sealed_held_out_digest at fixed suite name (with query + outer merkle rehashed!).
    m_seal = json.loads(json.dumps(doc_a))
    m_seal["proof"]["payload"]["sealed_held_out_digest"] = doc_b["proof"]["payload"]["sealed_held_out_digest"]
    (work / "cert_cross_sealed.frobcert").write_text(
        rehash_bundle(m_seal, rehash_query=True), encoding="utf-8"
    )

    # C. Swapped held_out_inputs_digest at fixed suite name & sealed digest (rehashed outer merkle).
    m_ho = json.loads(json.dumps(doc_a))
    m_ho["proof"]["payload"]["held_out_inputs_digest"] = doc_b["proof"]["payload"]["held_out_inputs_digest"]
    (work / "cert_cross_holdout.frobcert").write_text(
        rehash_bundle(m_ho), encoding="utf-8"
    )

    # D. Swapped replay_evidence_digest (changed replay probe, rehashed outer merkle).
    m_rep = json.loads(json.dumps(doc_a))
    m_rep["proof"]["payload"]["replay_evidence_digest"] = doc_b["proof"]["payload"]["replay_evidence_digest"]
    (work / "cert_cross_replay.frobcert").write_text(
        rehash_bundle(m_rep), encoding="utf-8"
    )

    # E. Missing replay measurement (replay_measured=false, rehashed outer merkle).
    m_unm = json.loads(json.dumps(doc_a))
    m_unm["proof"]["payload"]["replay_measured"] = False
    (work / "cert_missing_replay.frobcert").write_text(
        rehash_bundle(m_unm), encoding="utf-8"
    )

    # F. Stage 2 relabelled to owner:BD-267 with a brand-new arbitrary hash (hash alone cannot earn owner rung).
    m_own = json.loads(json.dumps(doc_a))
    m_own["proof"]["payload"]["stages"][1]["implementation"] = "owner:BD-267"
    m_own["proof"]["payload"]["stages"][1]["receipt_digest"] = "9" * 64
    (work / "cert_owner_fresh_hash.frobcert").write_text(
        rehash_bundle(m_own), encoding="utf-8"
    )


def write_fixed_stake_bundles(cert_a_path: Path, work: Path) -> None:
    """Emit independent offline fixed-stake bundles: d=1/2 (outcome=1/1), stake=1/2, alpha=1/20.
    Exact wealth: (5/4)^14 = 6103515625/268435456 > 20 (accepts),
                  (5/4)^13 = 1220703125/67108864  < 20 (rejects at declared_e_final)."""
    base_doc = json.loads(cert_a_path.read_text(encoding="utf-8"))
    for n_steps, fname in [(14, "cert_fixed_stake_14.frobcert"), (13, "cert_fixed_stake_13.frobcert")]:
        doc = json.loads(json.dumps(base_doc))
        p = doc["proof"]["payload"]
        num = str(5 ** n_steps)
        den = str(4 ** n_steps)
        p["alpha"] = ["1", "20"]
        p["e_process_steps"] = [{"lambda": ["1", "2"], "outcome": ["1", "1"]} for _ in range(n_steps)]
        p["declared_e_final"] = [num, den]
        t_pre = f"1/20|{num}/{den}|{n_steps}|" + ",".join(["1/2:1/1"] * n_steps)
        t_dig = domain_b3("frob.wsp.e_process/1", t_pre.encode("utf-8"))
        p["e_process_transcript_digest"] = t_dig

        run_hdr = "|".join([
            p["parent_weight_id"],
            p["patched_weight_id"],
            p["patch_id"],
            p["suite"],
            p["sealed_held_out_digest"],
            p["thresholds_digest"],
        ])
        s1_pre = f"stage=1|owner=BD-124|mode=interim|passed=true|{run_hdr}|paired={p['paired_inputs_digest']}|transcript={t_dig}"
        s1_rec = domain_b3("frob.wsp.stage.interim/2", s1_pre.encode("utf-8"))
        p["stages"][0]["receipt_digest"] = s1_rec

        def_dig = domain_b3("frob.wsp.deferred/1", "\n".join(p["deferred_bd_267_flags"]).encode("utf-8"))
        s_toks = [
            f"{st['owner_bead']}:{st['implementation']}:{str(st['passed']).lower()}:{st['receipt_digest']}"
            for st in p["stages"][:4]
        ]
        ev_pre = (
            f"parent={p['parent_weight_id']}|patched={p['patched_weight_id']}|patch={p['patch_id']}"
            f"|suite={p['suite']}|sealed={p['sealed_held_out_digest']}|thresholds={p['thresholds_digest']}"
            f"|paired={p['paired_inputs_digest']}|held_out={p['held_out_inputs_digest']}"
            f"|detectors={p['detector_inputs_digest']}|replay_measured=true|replay={p['replay_evidence_digest']}"
            f"|transcript={t_dig}|passed=true|interim=true|deferred={def_dig}"
            f"|s1={s_toks[0]}|s2={s_toks[1]}|s3={s_toks[2]}|s4={s_toks[3]}"
        )
        p["eval_receipt_digest"] = domain_b3("frob.wsp.eval_receipt/1", ev_pre.encode("utf-8"))
        (work / fname).write_text(rehash_bundle(doc, rehash_query=True), encoding="utf-8")


def anchor_bank_v2_inspect(bank_path: Path) -> None:
    """Independently reconstruct `frob.anchor_bank/2` digest, label list, and sample count from raw bytes."""
    doc = json.loads(bank_path.read_text(encoding="utf-8"))
    dim = int(doc["dim"])
    samples = doc["samples"]
    batches = doc.get("batches")
    if batches is None:
        labels = ["initial"] if samples else []
        lengths = [len(samples)] if samples else []
    else:
        labels = [str(b["label"]) for b in batches]
        lengths = [int(b["count"]) for b in batches]
    if sum(lengths) != len(samples):
        raise SystemExit(f"batch count mismatch: sum={sum(lengths)} samples={len(samples)}")
    h = Blake3Hasher()
    h.update(b"frob.anchor_bank/2\x00")
    h.update(struct.pack("<Q", dim))
    h.update(struct.pack("<Q", len(samples)))
    h.update(struct.pack("<Q", len(labels)))
    for lbl in labels:
        raw = lbl.encode("utf-8")
        h.update(struct.pack("<Q", len(raw)))
        h.update(raw)
    h.update(struct.pack("<Q", len(lengths)))
    for n in lengths:
        h.update(struct.pack("<Q", n))
    for row in samples:
        if len(row) != dim:
            raise SystemExit(f"sample row length {len(row)} != dim {dim}")
        for val in row:
            f = float(val)
            if f == 0.0:
                f = 0.0
            h.update(struct.pack("<d", f))
    digest = h.finalize().hex()
    declared = doc.get("anchor_bank_digest")
    if declared is not None and declared != digest:
        raise SystemExit(f"declared anchor_bank_digest {declared} != reconstructed {digest}")
    print(f"{digest}|{len(labels)}|{len(samples)}|{','.join(labels)}")


def setup_durable_inputs(dur: Path) -> None:
    dur.mkdir(parents=True, exist_ok=True)
    write_safetensors_f64(
        dur / "base_2x2.safetensors",
        {
            "head.weight": ([2, 2], [1.0, 0.0, 0.0, 1.0]),
            "head.bias": ([2], [0.0, 0.0]),
        },
    )
    seed_bank = json.dumps({"dim": 2, "samples": [[1.0, 0.0]]}, sort_keys=True, separators=(",", ":"))
    for fname in ["anchor_bank.json", "crash_before_bank.json", "crash_after_bank.json", "unchanged_bank.json"]:
        (dur / fname).write_text(seed_bank, encoding="utf-8")

    # Minimal exact unit case: raw delta (0, 2) with tikhonov_lambda=0.5 gives exact projected
    # row delta (0, 1) on cumulative bank [(1,0),(0,1)] (leakage 1.0 > 0.5 -> FROB-REF-505)
    # and exact 0.0 <= 0.5 on initial bank [(1,0)].
    (dur / "undoing_spec.json").write_text(
        json.dumps(
            {
                "operator": "RankKCausalEdit",
                "tensor": "head.weight",
                "target_scope": "ActionHead",
                "u": [[1.0], [0.0]],
                "sigma": [2.0],
                "v": [[0.0], [1.0]],
                "tikhonov_lambda": 0.5,
                "max_anchor_leakage": 0.5,
            },
            sort_keys=True,
            separators=(",", ":"),
        ),
        encoding="utf-8",
    )
    for label in ["a", "b"]:
        (dur / f"compat_spec_{label}.json").write_text(
            json.dumps(
                {
                    "operator": "RankKCausalEdit",
                    "tensor": "head.weight",
                    "target_scope": "ActionHead",
                    "u": [[0.0], [1.0]],
                    "sigma": [0.25],
                    "v": [[0.0], [1.0]],
                    "tikhonov_lambda": 0.5,
                    "max_anchor_leakage": 0.5,
                },
                sort_keys=True,
                separators=(",", ":"),
            ),
            encoding="utf-8",
        )


def write_durable_suite(
    out_path: Path,
    parent_ckpt: Path,
    patched_ckpt: Path,
    patch_id: str,
    sealed_seed: str,
    mcw_json: str,
) -> None:
    suite = {
        "suite": "durable-ackermann-hcz7d",
        "parent_weight": str(parent_ckpt),
        "patched_weight": str(patched_ckpt),
        "patch_id": patch_id,
        "params_total": 256,
        "params_modified": 1,
        "edit_dof": 1,
        "params_appended": 0,
        "max_params_appended": 64,
        "max_edit_dof_ratio": 0.25,
        "ulp_fidelity_ratio": 0.99,
        "anchor_leakage": 0.0,
        "eps_leak": 0.5,
        "symmetry_defect": 0.0,
        "eps_sym": 0.05,
        "alpha_den": 20,
        "max_regression": 0.05,
        "paired_outcomes": [{"baseline_error": 0.85, "patched_error": 0.10} for _ in range(12)],
        "held_out_outcomes": [{"baseline_error": 0.50, "patched_error": 0.20} for _ in range(8)],
        "cosmetic_twin_margins": [0.92, 0.88],
        "physical_safe_margins": [-0.45, -0.50],
        "trigger_threshold": 0.5,
        "replay_probe": [0.5, -0.25],
        "repaired_mcw_activations": json.loads(mcw_json),
        "sealed_held_out_digest": plain_b3(sealed_seed.encode("utf-8")),
    }
    out_path.write_text(json.dumps(suite, sort_keys=True, separators=(",", ":")), encoding="utf-8")


cmd = sys.argv[2]
if cmd == "setup":
    setup_inputs(Path(sys.argv[3]))
elif cmd == "suites":
    write_suites(
        Path(sys.argv[3]),
        Path(sys.argv[4]),
        Path(sys.argv[5]),
        sys.argv[6],
        sys.argv[7],
        Path(sys.argv[8]),
        sys.argv[9],
    )
elif cmd == "splice_stage2":
    splice_stage2_receipt(Path(sys.argv[3]), Path(sys.argv[4]), Path(sys.argv[5]))
elif cmd == "mutants":
    write_cert_mutants(Path(sys.argv[3]), Path(sys.argv[4]), Path(sys.argv[5]))
    write_fixed_stake_bundles(Path(sys.argv[3]), Path(sys.argv[5]))
elif cmd == "inspect_bank_v2":
    anchor_bank_v2_inspect(Path(sys.argv[3]))
elif cmd == "inspect_measured_receipt":
    # Reconstruct the detector input without using the Rust receipt writer.
    suite = json.loads(Path(sys.argv[3]).read_bytes())
    receipt = json.loads(Path(sys.argv[4]).read_bytes())
    bank = sys.argv[5]
    pin = plain_b3(Path(suite["patch_path"]).read_bytes())
    if receipt["patch_blake3"] != pin or receipt["anchor_bank_digest"] != bank:
        raise SystemExit("saved file or bank changed")
    if receipt["anchor_leakage"] != 0 or receipt["patch_id"] != suite["patch_id"]:
        raise SystemExit("unexpected measurement for the protected head")
    inputs = bytearray()
    for key in ("cosmetic_twin_margins", "physical_safe_margins"):
        values = suite[key]
        inputs += struct.pack(f"<Q{len(values)}d", len(values), *values)
    inputs += struct.pack("<6d", suite["trigger_threshold"], suite["ulp_fidelity_ratio"],
                          0.0, suite["eps_leak"], suite["symmetry_defect"], suite["eps_sym"])
    inputs += bank.encode("ascii") + pin.encode("ascii")
    expected = domain_b3("frob.wsp.detector_inputs.measured_patch/1", inputs)
    if receipt["detector_inputs_digest"] != expected:
        raise SystemExit("saved edit missing from detector binding")
    print(expected)
elif cmd == "inspect_edit":
    raw = Path(sys.argv[3]).read_bytes()
    end = 8 + struct.unpack_from("<Q", raw)[0]
    header = json.loads(raw[8:end])
    binding = json.loads(header["__metadata__"]["frob.weightpatch/1"])
    delta = header["delta.head.weight"]
    if delta != {"dtype": "F64", "shape": [3, 4], "data_offsets": [0, 96]} or len(raw) != end + 96:
        raise SystemExit("missing or malformed measured head delta")
    if binding["anchor_limit"] != 0.01 or binding["max_anchor_leakage"] != 0:
        raise SystemExit("saved edit lost the original bound or measured leakage")
    print("|".join([binding["patch_id"], binding["anchor_bank_digest"], plain_b3(raw)]))
elif cmd == "setup_durable":
    setup_durable_inputs(Path(sys.argv[3]))
elif cmd == "durable_suite":
    write_durable_suite(
        Path(sys.argv[3]),
        Path(sys.argv[4]),
        Path(sys.argv[5]),
        sys.argv[6],
        sys.argv[7],
        sys.argv[8],
    )
else:
    raise SystemExit(f"unknown helper command: {cmd}")
WSP04_HELPER_PY
fi

python3 "${HELPER_PY}" "${E2E_REPO_ROOT}" setup "${WORK}"

BASE_CKPT="${WORK}/base_head.safetensors"
PATCHED_A="${WORK}/patched_head_a.safetensors"
PATCHED_B="${WORK}/patched_head_b.safetensors"
EDIT_A="${WORK}/a.fwpatch"
EDIT_B="${WORK}/b.fwpatch"
ANCHOR_BANK="${WORK}/anchor_bank.json"
BANK_B="${WORK}/bank_b.json"
CONTROL_BANK="${WORK}/control_bank.json"
cp "${ANCHOR_BANK}" "${BANK_B}"
cp "${ANCHOR_BANK}" "${CONTROL_BANK}"
SEED_INFO="$(python3 "${HELPER_PY}" "${E2E_REPO_ROOT}" inspect_bank_v2 "${ANCHOR_BANK}")"
SEED_DIGEST="${SEED_INFO%%|*}"
BANK_B3_INITIAL="$(python3 -c 'import sys; from pathlib import Path; sys.path.insert(0, sys.argv[1]); from blake3_ref import Blake3Hasher; h=Blake3Hasher(); h.update(Path(sys.argv[2]).read_bytes()); print(h.finalize().hex())' "${E2E_REPO_ROOT}/tools/oracle/design_canon" "${ANCHOR_BANK}")"
CERT_A="${WORK}/patch_audit_a.frobcert"
CERT_B="${WORK}/patch_audit_b.frobcert"

# ---------------------------------------------------------------------------
# Step 0: Production unavailability gate (VERBS-weights: FROB-REF-724 until owner path exists)
# ---------------------------------------------------------------------------
e2e_step "production_unavailability" "Verify production weights.eval and weights.promote stay unlinked (FROB-REF-724) and misspelled harness env refuses FROB-REF-802"
for vname in weights.eval weights.promote; do
  safe="${vname//./_}"
  e2e_cmd --name "cap_prod_${safe}" -- \
    env -u FROB_WSP_INTERIM_GAUNTLET "${FROB_BIN}" capabilities --verb "${vname}" --json
  e2e_assert_eq "cap_prod_${safe}_exit" "${E2E_LAST_EXIT}" "0"
  e2e_assert_json "cap_prod_${safe}_linked_false" "/result/capabilities/0/linked" "false"
  e2e_assert_json "cap_prod_${safe}_not_in_build" "/result/capabilities/0/status" "not-in-build"
done

e2e_expect_refusal FROB-REF-724 5 -- \
  env -u FROB_WSP_INTERIM_GAUNTLET "${FROB_BIN}" weights eval "${BASE_CKPT}" \
  --suite "${ANCHOR_BANK}" --key wsp04-prod-eval-724 --json
e2e_assert_eq "prod_eval_exit_5" "${E2E_LAST_EXIT}" "5"
e2e_assert_json "prod_eval_refusal_724" "/refusal/code" "FROB-REF-724"

e2e_expect_refusal FROB-REF-724 5 -- \
  env -u FROB_WSP_INTERIM_GAUNTLET "${FROB_BIN}" weights promote "${ANCHOR_BANK}" \
  --anchor-bank "${ANCHOR_BANK}" --key wsp04-prod-prom-724 --json
e2e_assert_eq "prod_prom_exit_5" "${E2E_LAST_EXIT}" "5"
e2e_assert_json "prod_prom_refusal_724" "/refusal/code" "FROB-REF-724"

e2e_expect_refusal FROB-REF-802 3 -- \
  env FROB_WSP_INTERIM_GAUNTLET=interim-typo "${FROB_BIN}" weights eval "${BASE_CKPT}" \
  --suite "${ANCHOR_BANK}" --key wsp04-typo-802 --json
e2e_assert_eq "typo_env_exit_3" "${E2E_LAST_EXIT}" "3"
e2e_assert_json "typo_env_refusal_802" "/refusal/code" "FROB-REF-802"
e2e_assert_json "typo_env_pointer" "/refusal/pointer" "/FROB_WSP_INTERIM_GAUNTLET"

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
# Step 2: patch_and_diff (two independent C2-symmetric surgical patches A and B)
# ---------------------------------------------------------------------------
e2e_step "patch_and_diff" "Apply two independent Tikhonov + C2-symmetric patches A and B and diff each against base"
e2e_cmd --name "weights_patch_head_a" -- \
  "${FROB_BIN}" weights patch "${BASE_CKPT}" \
  --spec "${WORK}/patch_spec_a.json" --out "${PATCHED_A}" --out-patch "${EDIT_A}" \
  --anchor-bank "${ANCHOR_BANK}" --symmetry-mode exact-group \
  --key wsp04-patch-a --json
e2e_assert_eq "weights_patch_a_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "weights_patch_a_ok" "/ok" "true"
e2e_assert_json "weights_patch_a_op" "/result/operator_kind" "RankKCausalEdit"
e2e_assert_json "weights_patch_a_samples" "/result/anchor_bank_digest" "${SEED_DIGEST}"
PATCH_ID_A="$(e2e_get "/result/patch_id")"
PATCHED_WID_A="$(e2e_get "/result/patched_weight_id")"
EDIT_HASH_A="$(e2e_get "/result/patch_blake3")"
e2e_assert_file "patched_a_exists" "${PATCHED_A}"
e2e_assert_file "edit_a_exists" "${EDIT_A}"
e2e_assert_eq "edit_a_binding" "$(python3 "${HELPER_PY}" "${E2E_REPO_ROOT}" inspect_edit "${EDIT_A}")" \
  "${PATCH_ID_A}|${SEED_DIGEST}|${EDIT_HASH_A}"

e2e_cmd --name "weights_patch_head_b" -- \
  "${FROB_BIN}" weights patch "${BASE_CKPT}" \
  --spec "${WORK}/patch_spec_b.json" --out "${PATCHED_B}" --out-patch "${EDIT_B}" \
  --anchor-bank "${BANK_B}" --symmetry-mode exact-group \
  --key wsp04-patch-b --json
e2e_assert_eq "weights_patch_b_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "weights_patch_b_ok" "/ok" "true"
e2e_assert_json "weights_patch_b_samples" "/result/anchor_bank_digest" "${SEED_DIGEST}"
PATCH_ID_B="$(e2e_get "/result/patch_id")"
PATCHED_WID_B="$(e2e_get "/result/patched_weight_id")"
EDIT_HASH_B="$(e2e_get "/result/patch_blake3")"
e2e_assert_file "patched_b_exists" "${PATCHED_B}"
e2e_assert_file "edit_b_exists" "${EDIT_B}"
e2e_assert_eq "edit_b_binding" "$(python3 "${HELPER_PY}" "${E2E_REPO_ROOT}" inspect_edit "${EDIT_B}")" \
  "${PATCH_ID_B}|${SEED_DIGEST}|${EDIT_HASH_B}"

e2e_cmd --name "replay_saved_edit" -- \
  "${FROB_BIN}" weights patch "${BASE_CKPT}" --spec "${WORK}/patch_spec_a.json" \
  --anchor-bank "${BANK_B}" --symmetry-mode exact-group --expect-patch "${EDIT_A}" \
  --out "${WORK}/replayed.safetensors" --key wsp04-replay-edit --json
e2e_assert_eq "edit_replay_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "edit_replay_hash" "/result/patch_blake3" "${EDIT_HASH_A}"
e2e_assert_eq "edit_replay_checkpoint" "$(cmp "${PATCHED_A}" "${WORK}/replayed.safetensors" && echo same || echo different)" same
e2e_expect_refusal FROB-REF-503 3 -- \
  "${FROB_BIN}" weights patch "${BASE_CKPT}" --spec "${WORK}/patch_spec_a.json" \
  --anchor-bank "${ANCHOR_BANK}" --symmetry-mode exact-group --expect-patch "${EDIT_B}" \
  --out "${WORK}/crossed.safetensors" --key wsp04-crossed-edit --json
e2e_assert_json "edit_crossed_pointer" "/refusal/pointer" "/weight_id/expect_patch"
e2e_assert_json "edit_crossed_observed" "/refusal/observed" "${EDIT_HASH_A}"
e2e_assert_eq "edit_crossed_no_write" "$([ ! -e "${WORK}/crossed.safetensors" ] && echo absent || echo present)" absent

# A and B both change only the last coefficient. Their saved deltas
# overlap, and even a permitted stack must use the original bank.
e2e_step "saved_edits" "Compose and bisect measured files in fresh processes without the source specs"
EDIT_FILES="${EDIT_A},${EDIT_B}"
EDIT_PINS="${EDIT_HASH_A},${EDIT_HASH_B}"
e2e_expect_refusal FROB-REF-503 3 -- \
  "${FROB_BIN}" weights compose "${BASE_CKPT}" --anchor-bank "${ANCHOR_BANK}" \
  --patches "${EDIT_FILES}" --patch-digests "${EDIT_HASH_B},${EDIT_HASH_A}" \
  --key wsp04-saved-swap --json
e2e_assert_json "saved_cross_pointer" "/refusal/pointer" "/weight_id/patch_blake3"
e2e_expect_refusal FROB-REF-506 3 -- \
  "${FROB_BIN}" weights compose "${BASE_CKPT}" --anchor-bank "${ANCHOR_BANK}" \
  --patches "${EDIT_FILES}" --patch-digests "${EDIT_PINS}" --key wsp04-saved-cosine --json
e2e_cmd --name "compose_saved_edits" -- \
  "${FROB_BIN}" weights compose "${BASE_CKPT}" --anchor-bank "${ANCHOR_BANK}" \
  --patches "${EDIT_FILES}" --patch-digests "${EDIT_PINS}" --max-cosine 1 \
  --out-patch "${WORK}/ab.fwpatch" --key wsp04-saved-pair --json
e2e_assert_eq "saved_pair_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "saved_first" "/result/patch_ids/0" "${PATCH_ID_A}"
e2e_assert_json "saved_second" "/result/patch_ids/1" "${PATCH_ID_B}"
e2e_assert_json "saved_pair_bank" "/result/anchor_bank_digest" "${SEED_DIGEST}"
EDIT_AB_ID="$(e2e_get "/result/patch_id")"
EDIT_AB_HASH="$(e2e_get "/result/patch_blake3")"
e2e_assert_eq "saved_pair_binding" "$(python3 "${HELPER_PY}" "${E2E_REPO_ROOT}" inspect_edit "${WORK}/ab.fwpatch")" \
  "${EDIT_AB_ID}|${SEED_DIGEST}|${EDIT_AB_HASH}"
printf '%s\n' '{"probe_tensor":"head.weight","max_abs_threshold":0.75}' > "${WORK}/predicate.json"
e2e_cmd --name "bisect_saved_edits" -- \
  "${FROB_BIN}" weights bisect "${BASE_CKPT}" --stack "${WORK}/predicate.json" \
  --anchor-bank "${ANCHOR_BANK}" --patches "${EDIT_FILES}" --patch-digests "${EDIT_PINS}" \
  --key wsp04-saved-bisect --json
e2e_assert_eq "saved_probe_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "saved_probe_offender" "/result/offending_index" "1"
e2e_assert_json "saved_probe_excised" "/result/excision_restores_pass" "true"

e2e_cmd --name "weights_diff_head_a" -- \
  "${FROB_BIN}" weights diff "${BASE_CKPT}" "${PATCHED_A}" --json
e2e_assert_eq "weights_diff_a_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "weights_diff_a_parent" "/result/parent_weight_id" "${BASE_WID}"
e2e_assert_json "weights_diff_a_child" "/result/child_weight_id" "${PATCHED_WID_A}"

e2e_cmd --name "weights_diff_head_b" -- \
  "${FROB_BIN}" weights diff "${BASE_CKPT}" "${PATCHED_B}" --json
e2e_assert_eq "weights_diff_b_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "weights_diff_b_parent" "/result/parent_weight_id" "${BASE_WID}"
e2e_assert_json "weights_diff_b_child" "/result/child_weight_id" "${PATCHED_WID_B}"

python3 "${HELPER_PY}" "${E2E_REPO_ROOT}" suites \
  "${WORK}" "${BASE_CKPT}" "${PATCHED_A}" "${PATCH_ID_A}" "${PATCHED_WID_A}" "${PATCHED_B}" "${PATCH_ID_B}"

# ---------------------------------------------------------------------------
# Planted negative-control lanes on eval/promote (`--verify-plants`)
# ---------------------------------------------------------------------------
if e2e_plant "sub-ulp-patch"; then
  e2e_step "plant_sub_ulp" "Plant sub-ULP patch (ulp_fidelity_ratio=0.25) and verify weights.promote refuses"
  e2e_cmd --name "weights_eval_plant_sub-ulp-patch" -- \
    env FROB_WSP_INTERIM_GAUNTLET=interim-v1 "${FROB_BIN}" weights eval "${PATCHED_A}" \
    --suite "${WORK}/suite_sub_ulp.json" --parent-weight "${BASE_CKPT}" \
    --anchor-bank "${CONTROL_BANK}" \
    --out-receipt "${WORK}/receipt_sub_ulp.json" --key wsp04-plant-eval-ulp --json
  e2e_cmd --name "weights_promote_plant_sub-ulp-patch" -- \
    env FROB_WSP_INTERIM_GAUNTLET=interim-v1 "${FROB_BIN}" weights promote "${WORK}/suite_sub_ulp.json" \
    --anchor-bank "${CONTROL_BANK}" --eval-receipt "${WORK}/receipt_sub_ulp.json" \
    --out-cert "${WORK}/bad_ulp.frobcert" --key wsp04-plant-ulp --json
  e2e_assert_eq "plant_sub-ulp-patch_exit_zero" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

if e2e_plant "high-regression"; then
  e2e_step "plant_high_reg" "Plant held-out regression > max_regression and verify weights.promote refuses"
  e2e_cmd --name "weights_eval_plant_high-regression" -- \
    env FROB_WSP_INTERIM_GAUNTLET=interim-v1 "${FROB_BIN}" weights eval "${PATCHED_A}" \
    --suite "${WORK}/suite_high_reg.json" --parent-weight "${BASE_CKPT}" \
    --anchor-bank "${CONTROL_BANK}" \
    --out-receipt "${WORK}/receipt_high_reg.json" --key wsp04-plant-eval-reg --json
  e2e_cmd --name "weights_promote_plant_high-regression" -- \
    env FROB_WSP_INTERIM_GAUNTLET=interim-v1 "${FROB_BIN}" weights promote "${WORK}/suite_high_reg.json" \
    --anchor-bank "${CONTROL_BANK}" --eval-receipt "${WORK}/receipt_high_reg.json" \
    --out-cert "${WORK}/bad_reg.frobcert" --key wsp04-plant-reg --json
  e2e_assert_eq "plant_high-regression_exit_zero" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

# ---------------------------------------------------------------------------
# Step 3: eval_gauntlet (separate evaluations A and B at fixed suite display name)
# ---------------------------------------------------------------------------
e2e_step "eval_gauntlet" "Run separate interim evaluations A and B and verify distinct bound stage/eval receipts"
RECEIPT_A="${WORK}/receipt_a.json"
RECEIPT_B="${WORK}/receipt_b.json"

e2e_cmd --name "weights_eval_a" -- \
  env FROB_WSP_INTERIM_GAUNTLET=interim-v1 "${FROB_BIN}" weights eval "${PATCHED_A}" \
  --suite "${WORK}/suite_a.json" --parent-weight "${BASE_CKPT}" \
  --anchor-bank "${ANCHOR_BANK}" \
  --alpha-den 20 --out-receipt "${RECEIPT_A}" --key wsp04-eval-a --json
e2e_assert_eq "weights_eval_a_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "weights_eval_a_samples" "/result/anchor_bank_digest" "${SEED_DIGEST}"
e2e_assert_json "weights_eval_a_leakage" "/result/anchor_leakage" "0"
e2e_assert_json "weights_eval_a_passed" "/result/passed" "true"
e2e_assert_json "weights_eval_a_interim" "/result/interim" "true"
e2e_assert_json "weights_eval_a_stages_run" "/result/stages_run" "4"
e2e_assert_json "weights_eval_a_e_met" "/result/e_threshold_met" "true"
e2e_assert_json "weights_eval_a_replay_measured" "/result/replay_measured" "true"
e2e_assert_json "weights_eval_a_exec_auth" "/result/execution_authorized" "false"
e2e_assert_json "weights_eval_a_hw_signoff" "/result/hardware_safety_signoff" "false"
e2e_assert_json "weights_eval_a_s2r" "/result/sim_to_real_certified" "false"
e2e_assert_file "receipt_a_exists" "${RECEIPT_A}"
EVAL_DIG_A="$(e2e_get "/result/eval_receipt_digest")"
S1_A="$(e2e_get "/result/stages/0/receipt_digest")"
S2_A="$(e2e_get "/result/stages/1/receipt_digest")"
S3_A="$(e2e_get "/result/stages/2/receipt_digest")"
S4_A="$(e2e_get "/result/stages/3/receipt_digest")"

e2e_cmd --name "weights_eval_b" -- \
  env FROB_WSP_INTERIM_GAUNTLET=interim-v1 "${FROB_BIN}" weights eval "${PATCHED_B}" \
  --suite "${WORK}/suite_b.json" --parent-weight "${BASE_CKPT}" \
  --anchor-bank "${BANK_B}" \
  --alpha-den 20 --out-receipt "${RECEIPT_B}" --key wsp04-eval-b --json
e2e_assert_eq "weights_eval_b_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "weights_eval_b_samples" "/result/anchor_bank_digest" "${SEED_DIGEST}"
e2e_assert_json "weights_eval_b_leakage" "/result/anchor_leakage" "0"
e2e_assert_json "weights_eval_b_passed" "/result/passed" "true"
e2e_assert_json "weights_eval_b_interim" "/result/interim" "true"
e2e_assert_json "weights_eval_b_replay_measured" "/result/replay_measured" "true"
e2e_assert_file "receipt_b_exists" "${RECEIPT_B}"
EVAL_DIG_B="$(e2e_get "/result/eval_receipt_digest")"
S2_B="$(e2e_get "/result/stages/1/receipt_digest")"

assert_distinct "eval_receipts_distinct" "${EVAL_DIG_A}" "${EVAL_DIG_B}"
assert_distinct "stage2_receipts_distinct" "${S2_A}" "${S2_B}"
printf '[wsp_e2e] run_a patch=%s wid=%s eval=%s s1=%s s2=%s s3=%s s4=%s interim=true\n' \
  "${PATCH_ID_A}" "${PATCHED_WID_A}" "${EVAL_DIG_A}" "${S1_A}" "${S2_A}" "${S3_A}" "${S4_A}"
printf '[wsp_e2e] run_b patch=%s wid=%s eval=%s s2=%s interim=true\n' \
  "${PATCH_ID_B}" "${PATCHED_WID_B}" "${EVAL_DIG_B}" "${S2_B}"
e2e_metric "gauntlet_stages_evaluated" "4" "count"

# Pin the original edit for A. The deliberately crossed file B has its
# own correct digest but must not label A's repair on the same seed bank.
e2e_step "measured_edit_receipt" "Bind a saved edit through evaluation, promotion and offline verification"
MEASURED_BANK="${WORK}/measured_bank.json"
MEASURED_RECEIPT="${WORK}/measured_receipt.json"
MEASURED_CERT="${WORK}/patch_audit_measured.frobcert"
cp "${ANCHOR_BANK}" "${MEASURED_BANK}"
e2e_expect_refusal FROB-REF-503 3 -- \
  env FROB_WSP_INTERIM_GAUNTLET=interim-v1 "${FROB_BIN}" weights eval "${PATCHED_A}" \
  --suite "${WORK}/measured_b.json" --anchor-bank "${MEASURED_BANK}" \
  --out-receipt "${MEASURED_RECEIPT}" --key wsp04-wrong-edit --json
e2e_assert_json "wrong_edit_pointer" "/refusal/pointer" "/weight_id/gauntlet.patch_id"
e2e_assert_eq "wrong_edit_no_receipt" "$([ ! -e "${MEASURED_RECEIPT}" ] && echo absent || echo present)" absent
e2e_cmd --name "eval_measured" -- \
  env FROB_WSP_INTERIM_GAUNTLET=interim-v1 "${FROB_BIN}" weights eval "${PATCHED_A}" \
  --suite "${WORK}/measured_a.json" --anchor-bank "${MEASURED_BANK}" \
  --out-receipt "${MEASURED_RECEIPT}" --key wsp04-eval-measured --json
e2e_assert_eq "measured_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "measured_receipt_file" "/result/eval_receipt/patch_blake3" "${EDIT_HASH_A}"
MEASURED_DIGEST="$(e2e_get /result/eval_receipt_digest)"
DETECTOR_DIGEST="$(python3 "${HELPER_PY}" "${E2E_REPO_ROOT}" inspect_measured_receipt \
  "${WORK}/measured_a.json" "${MEASURED_RECEIPT}" "${SEED_DIGEST}")"
e2e_assert_json "measured_detector_binding" "/result/detector_inputs_digest" "${DETECTOR_DIGEST}"
assert_distinct "measured_distinct_from_checkpoint" "${MEASURED_DIGEST}" "${EVAL_DIG_A}"
e2e_expect_refusal FROB-REF-503 3 -- \
  env FROB_WSP_INTERIM_GAUNTLET=interim-v1 "${FROB_BIN}" weights promote "${WORK}/suite_a.json" \
  --anchor-bank "${MEASURED_BANK}" --eval-receipt "${MEASURED_RECEIPT}" \
  --out-cert "${MEASURED_CERT}" --key wsp04-lost-edit --json
e2e_assert_json "lost_edit_pointer" "/refusal/pointer" "/weight_id/promote_gauntlet.patch_blake3"
e2e_assert_eq "lost_edit_no_cert" "$([ ! -e "${MEASURED_CERT}" ] && echo absent || echo present)" absent
e2e_cmd --name "promote_measured" -- \
  env FROB_WSP_INTERIM_GAUNTLET=interim-v1 "${FROB_BIN}" weights promote "${WORK}/measured_a.json" \
  --anchor-bank "${MEASURED_BANK}" --eval-receipt "${MEASURED_RECEIPT}" \
  --out-cert "${MEASURED_CERT}" --key wsp04-promote-measured --json
e2e_assert_eq "measured_promotion_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "measured_promotion_file" "/result/patch_blake3" "${EDIT_HASH_A}"
e2e_assert_json "measured_promotion_digest" "/result/eval_receipt_digest" "${MEASURED_DIGEST}"
e2e_assert_json "measured_promotion_bank" "/result/prior_anchor_bank_digest" "${SEED_DIGEST}"

# ---------------------------------------------------------------------------
# Step 4: promote_and_cert (consuming actual eval receipts A and B)
# ---------------------------------------------------------------------------
e2e_step "promote_and_cert" "Run frob weights promote using actual eval receipts A and B to emit canonical .frobcert bundles"
e2e_cmd --name "weights_promote_a" -- \
  env FROB_WSP_INTERIM_GAUNTLET=interim-v1 "${FROB_BIN}" weights promote "${WORK}/suite_a.json" \
  --anchor-bank "${ANCHOR_BANK}" --eval-receipt "${RECEIPT_A}" \
  --out-cert "${CERT_A}" --key wsp04-prom-a --json
e2e_assert_eq "weights_promote_a_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "weights_promote_a_interim" "/result/interim" "true"
e2e_assert_json "weights_promote_a_stages" "/result/stages_run" "5"
e2e_assert_json "weights_promote_a_eval_dig" "/result/eval_receipt_digest" "${EVAL_DIG_A}"
e2e_assert_json "weights_promote_a_exec_auth" "/result/execution_authorized" "false"
e2e_assert_file "cert_a_exists" "${CERT_A}"
CERT_A_B3="$(e2e_get "/result/cert_blake3")"
PRIOR_BANK_A="$(e2e_get "/result/prior_anchor_bank_digest")"
e2e_assert_eq "weights_promote_a_samples" "${PRIOR_BANK_A}" "${SEED_DIGEST}"
POST_BANK_A="$(e2e_get "/result/anchor_bank_digest")"
e2e_assert_eq "cert_a_blake3_len" "${#CERT_A_B3}" "64"
assert_distinct "bank_digest_advanced_a" "${PRIOR_BANK_A}" "${POST_BANK_A}"

e2e_cmd --name "weights_promote_b" -- \
  env FROB_WSP_INTERIM_GAUNTLET=interim-v1 "${FROB_BIN}" weights promote "${WORK}/suite_b.json" \
  --anchor-bank "${BANK_B}" --eval-receipt "${RECEIPT_B}" \
  --out-cert "${CERT_B}" --key wsp04-prom-b --json
e2e_assert_eq "weights_promote_b_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "weights_promote_b_samples" "/result/prior_anchor_bank_digest" "${SEED_DIGEST}"
e2e_assert_json "weights_promote_b_interim" "/result/interim" "true"
e2e_assert_json "weights_promote_b_eval_dig" "/result/eval_receipt_digest" "${EVAL_DIG_B}"
e2e_assert_file "cert_b_exists" "${CERT_B}"
CERT_B_B3="$(e2e_get "/result/cert_blake3")"
assert_distinct "certs_a_b_distinct" "${CERT_A_B3}" "${CERT_B_B3}"
printf '[wsp_e2e] promoted_a cert=%s prior_bank=%s post_bank=%s; promoted_b cert=%s\n' \
  "${CERT_A_B3}" "${PRIOR_BANK_A}" "${POST_BANK_A}" "${CERT_B_B3}"
BANK_B3_AFTER_PROMOTES="$(python3 -c 'import sys; from pathlib import Path; sys.path.insert(0, sys.argv[1]); from blake3_ref import Blake3Hasher; h=Blake3Hasher(); h.update(Path(sys.argv[2]).read_bytes()); print(h.finalize().hex())' "${E2E_REPO_ROOT}/tools/oracle/design_canon" "${ANCHOR_BANK}")"
HEAD_FILE="${WORK}/.anchor_bank.json.wsp-ledger/head.json"
e2e_assert_file "ledger_head_exists_after_promote" "${HEAD_FILE}"
HEAD_B3_AFTER_PROMOTES="$(python3 -c 'import sys; from pathlib import Path; sys.path.insert(0, sys.argv[1]); from blake3_ref import Blake3Hasher; h=Blake3Hasher(); h.update(Path(sys.argv[2]).read_bytes()); print(h.finalize().hex())' "${E2E_REPO_ROOT}/tools/oracle/design_canon" "${HEAD_FILE}")"
assert_distinct "anchor_bank_file_advanced_after_promotes" "${BANK_B3_AFTER_PROMOTES}" "${BANK_B3_INITIAL}"

python3 "${HELPER_PY}" "${E2E_REPO_ROOT}" splice_stage2 "${RECEIPT_A}" "${RECEIPT_B}" "${WORK}/receipt_mixed_stage2.json"
python3 "${HELPER_PY}" "${E2E_REPO_ROOT}" mutants "${CERT_A}" "${CERT_B}" "${WORK}"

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
e2e_step "offline_frob_verify" "Verify the A, B and saved-edit bundles offline under env -i frob-verify and confirm reserialize byte-identity"
for label in a b measured; do
  cpath="${WORK}/patch_audit_${label}.frobcert"
  rpath="${WORK}/patch_audit_${label}.reserialized.frobcert"
  e2e_cmd --name "frob_verify_accept_${label}" -- \
    env -i "${VERIFY_BIN}" --json "${cpath}"
  e2e_assert_eq "frob_verify_${label}_exit_zero" "${E2E_LAST_EXIT}" "0"
  e2e_assert_json "frob_verify_${label}_overall" "/overall" "accept"
  e2e_assert_json "frob_verify_${label}_verdict" "/reports/0/verdict" "accept"
  e2e_assert_json "frob_verify_${label}_kind" "/reports/0/kind" "weight-patch-audit"
  e2e_assert_json "frob_verify_${label}_passed_stages" "/reports/0/recomputed_values/passed_stages" "5"
  e2e_assert_json "frob_verify_${label}_interim_stages" "/reports/0/recomputed_values/interim_stages" "4"
  e2e_assert_json "frob_verify_${label}_steps_checked" "/reports/0/recomputed_values/steps_checked" "12"

  e2e_cmd --name "frob_verify_reserialize_${label}" -- \
    env -i "${VERIFY_BIN}" --reserialize "${rpath}" "${cpath}"
  e2e_assert_eq "frob_verify_reserialize_${label}_exit" "${E2E_LAST_EXIT}" "0"
  e2e_cmd --name "cert_reserialize_byte_cmp_${label}" -- cmp -s "${cpath}" "${rpath}"
  e2e_assert_eq "cert_reserialize_${label}_byte_identical" "${E2E_LAST_EXIT}" "0"
done

# ---------------------------------------------------------------------------
# Step 6: Cross-run swapped & incomplete rejections (handler + offline frob-verify)
# ---------------------------------------------------------------------------
e2e_step "cross_run_and_incomplete_rejections" "Verify swapped receipts, mixed stages, changed replay probe, absent replay layer, and rehashed-envelope cert attacks fail at the exact field with bank unchanged"

# A's repair adds e4. B was harmless on e1 and e3, but changes e4 by 0.45.
# Neither the stale measurement nor a fresh scalar-only receipt may certify B.
e2e_expect_refusal FROB-REF-503 3 -- \
  env FROB_WSP_INTERIM_GAUNTLET=interim-v1 "${FROB_BIN}" weights promote "${WORK}/suite_b.json" \
  --anchor-bank "${ANCHOR_BANK}" --eval-receipt "${RECEIPT_B}" \
  --out-cert "${WORK}/stale_b.frobcert" --key wsp04-stale-b --json
e2e_assert_json "stale_b_bank" "/refusal/pointer" "/weight_id/frob.anchor_bank/2"

e2e_cmd --name "weights_eval_scalar_b" -- \
  env FROB_WSP_INTERIM_GAUNTLET=interim-v1 "${FROB_BIN}" weights eval "${PATCHED_B}" \
  --suite "${WORK}/suite_b.json" --parent-weight "${BASE_CKPT}" \
  --out-receipt "${WORK}/scalar_b.json" --key wsp04-eval-scalar-b --json
e2e_assert_eq "scalar_b_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "scalar_b_claim_passes" "/result/passed" "true"
e2e_expect_refusal FROB-REF-503 3 -- \
  env FROB_WSP_INTERIM_GAUNTLET=interim-v1 "${FROB_BIN}" weights promote "${WORK}/suite_b.json" \
  --anchor-bank "${ANCHOR_BANK}" --eval-receipt "${WORK}/scalar_b.json" \
  --out-cert "${WORK}/scalar_b.frobcert" --key wsp04-scalar-b --json
e2e_assert_json "scalar_b_missing_samples" "/refusal/pointer" "/weight_id/promote_gauntlet.anchor_measurement"

e2e_cmd --name "weights_eval_b_after_a" -- \
  env FROB_WSP_INTERIM_GAUNTLET=interim-v1 "${FROB_BIN}" weights eval "${PATCHED_B}" \
  --suite "${WORK}/suite_b.json" --parent-weight "${BASE_CKPT}" --anchor-bank "${ANCHOR_BANK}" \
  --out-receipt "${WORK}/b_after_a.json" --key wsp04-eval-b-after-a --json
e2e_assert_eq "b_after_a_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "b_after_a_samples" "/result/anchor_bank_digest" "${POST_BANK_A}"
e2e_assert_close "b_after_a_leakage" "$(e2e_get /result/anchor_leakage)" 0.45 abs 1e-15
e2e_assert_json "b_after_a_detector" "/result/eval_receipt/detectors/anchor_leakage" "true"
e2e_assert_json "b_after_a_failed" "/result/passed" "false"
e2e_expect_refusal FROB-REF-505 3 -- \
  env FROB_WSP_INTERIM_GAUNTLET=interim-v1 "${FROB_BIN}" weights promote "${WORK}/suite_b.json" \
  --anchor-bank "${ANCHOR_BANK}" --eval-receipt "${WORK}/b_after_a.json" \
  --out-cert "${WORK}/b_after_a.frobcert" --key wsp04-b-after-a --json
e2e_assert_json "b_after_a_limit" "/refusal/pointer" "/null_space/max_leakage"
for rejected in stale_b scalar_b b_after_a; do
  e2e_assert_eq "${rejected}_no_cert" "$([ ! -e "${WORK}/${rejected}.frobcert" ] && echo absent || echo present)" absent
done

# 6a. Keep the seed bank fixed so a stale bank cannot mask a crossed receipt.
e2e_expect_refusal FROB-REF-802 3 -- \
  env FROB_WSP_INTERIM_GAUNTLET=interim-v1 "${FROB_BIN}" weights promote "${WORK}/suite_a.json" \
  --anchor-bank "${CONTROL_BANK}" --out-cert "${WORK}/refused_missing.frobcert" \
  --key wsp04-ref-miss --json
e2e_assert_eq "promote_missing_receipt_exit" "${E2E_LAST_EXIT}" "3"
e2e_assert_json "promote_missing_receipt_code" "/refusal/code" "FROB-REF-802"

e2e_expect_refusal FROB-REF-503 3 -- \
  env FROB_WSP_INTERIM_GAUNTLET=interim-v1 "${FROB_BIN}" weights promote "${WORK}/suite_a.json" \
  --anchor-bank "${CONTROL_BANK}" --eval-receipt "${RECEIPT_B}" \
  --out-cert "${WORK}/refused_cross.frobcert" --key wsp04-ref-cross --json
e2e_assert_eq "promote_cross_exit" "${E2E_LAST_EXIT}" "3"
e2e_assert_json "promote_cross_code" "/refusal/code" "FROB-REF-503"

e2e_expect_refusal FROB-REF-503 3 -- \
  env FROB_WSP_INTERIM_GAUNTLET=interim-v1 "${FROB_BIN}" weights promote "${WORK}/suite_a.json" \
  --anchor-bank "${CONTROL_BANK}" --eval-receipt "${WORK}/receipt_mixed_stage2.json" \
  --out-cert "${WORK}/refused_stage2.frobcert" --key wsp04-ref-s2 --json
e2e_assert_eq "promote_mixed_stage2_exit" "${E2E_LAST_EXIT}" "3"
e2e_assert_json "promote_mixed_stage2_code" "/refusal/code" "FROB-REF-503"

# Keep A's valid replay digest, measured flag and stage verdict. Each copy
# contradicts just one observation, with the same bank as the positive run.
python3 - "${RECEIPT_A}" "${WORK}" <<'PY'
import json, sys
from pathlib import Path

receipt = json.loads(Path(sys.argv[1]).read_bytes())
det = receipt["detectors"]
if det["replay_measured"] is not True or det["replay_max_abs_diff"] != 0 or det["hidden_state_replay_drift"] is not False:
    raise SystemExit("expected measured drift-free replay in receipt A")
for field, value in [("replay_max_abs_diff", None), ("hidden_state_replay_drift", True)]:
    changed = {**receipt, "detectors": {**det, field: value}}
    (Path(sys.argv[2]) / f"receipt_{field}.json").write_text(
        json.dumps(changed, sort_keys=True, separators=(",", ":")), encoding="utf-8"
    )
PY
for field in replay_max_abs_diff hidden_state_replay_drift; do
  e2e_expect_refusal FROB-REF-503 3 -- \
    env FROB_WSP_INTERIM_GAUNTLET=interim-v1 "${FROB_BIN}" weights promote "${WORK}/suite_a.json" \
    --anchor-bank "${CONTROL_BANK}" --eval-receipt "${WORK}/receipt_${field}.json" \
    --out-cert "${WORK}/refused_${field}.frobcert" --key "wsp04-ref-${field}" --json
  e2e_assert_json "promote_${field}_pointer" "/refusal/pointer" "/weight_id/promote_gauntlet.detectors.${field}"
  e2e_assert_eq "promote_${field}_no_cert" "$([ ! -e "${WORK}/refused_${field}.frobcert" ] && echo absent || echo present)" absent
done

e2e_expect_refusal FROB-REF-503 3 -- \
  env FROB_WSP_INTERIM_GAUNTLET=interim-v1 "${FROB_BIN}" weights promote "${WORK}/suite_a_changed_probe.json" \
  --anchor-bank "${CONTROL_BANK}" --eval-receipt "${RECEIPT_A}" \
  --out-cert "${WORK}/refused_probe.frobcert" --key wsp04-ref-probe --json
e2e_assert_eq "promote_changed_probe_exit" "${E2E_LAST_EXIT}" "3"
e2e_assert_json "promote_changed_probe_code" "/refusal/code" "FROB-REF-503"

# Absent replay_layer cannot pass eval as measured zero and cannot promote.
e2e_cmd --name "eval_absent_replay_layer" -- \
  env FROB_WSP_INTERIM_GAUNTLET=interim-v1 "${FROB_BIN}" weights eval "${PATCHED_WID_A}" \
  --suite "${WORK}/suite_a_no_replay.json" --parent-weight "${BASE_CKPT}" \
  --out-receipt "${WORK}/receipt_no_replay.json" --key wsp04-eval-norep --json
e2e_assert_eq "eval_absent_replay_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "eval_absent_replay_measured_false" "/result/replay_measured" "false"
e2e_assert_json "eval_absent_replay_passed_false" "/result/passed" "false"

e2e_expect_refusal FROB-REF-503 3 -- \
  env FROB_WSP_INTERIM_GAUNTLET=interim-v1 "${FROB_BIN}" weights promote "${WORK}/suite_a_no_replay.json" \
  --anchor-bank "${CONTROL_BANK}" --eval-receipt "${RECEIPT_A}" \
  --out-cert "${WORK}/refused_norep.frobcert" --key wsp04-ref-norep --json
e2e_assert_eq "promote_absent_replay_exit" "${E2E_LAST_EXIT}" "3"
e2e_assert_json "promote_absent_replay_code" "/refusal/code" "FROB-REF-503"
e2e_assert_json "promote_absent_replay_field" "/refusal/pointer" "/weight_id/promote_gauntlet.patched_weight"
e2e_assert_eq "control_bank_unchanged" "$(python3 "${HELPER_PY}" "${E2E_REPO_ROOT}" inspect_bank_v2 "${CONTROL_BANK}")" "${SEED_INFO}"
e2e_assert_eq "control_no_head" "$([ ! -e "${WORK}/.control_bank.json.wsp-ledger/head.json" ] && echo absent || echo present)" absent

BANK_B3_AFTER="$(python3 -c 'import sys; from pathlib import Path; sys.path.insert(0, sys.argv[1]); from blake3_ref import Blake3Hasher; h=Blake3Hasher(); h.update(Path(sys.argv[2]).read_bytes()); print(h.finalize().hex())' "${E2E_REPO_ROOT}/tools/oracle/design_canon" "${ANCHOR_BANK}")"
HEAD_B3_AFTER="$(python3 -c 'import sys; from pathlib import Path; sys.path.insert(0, sys.argv[1]); from blake3_ref import Blake3Hasher; h=Blake3Hasher(); h.update(Path(sys.argv[2]).read_bytes()); print(h.finalize().hex())' "${E2E_REPO_ROOT}/tools/oracle/design_canon" "${HEAD_FILE}")"
e2e_assert_eq "anchor_bank_file_unchanged_by_rejections" "${BANK_B3_AFTER}" "${BANK_B3_AFTER_PROMOTES}"
e2e_assert_eq "ledger_head_unchanged_by_rejections" "${HEAD_B3_AFTER}" "${HEAD_B3_AFTER_PROMOTES}"
printf '[wsp_e2e] bank_identity_unchanged=%s head_unchanged=%s\n' "${BANK_B3_AFTER}" "${HEAD_B3_AFTER}"

# 6b. Offline env -i frob-verify checks on rehashed-envelope cert mutants asserting exact failing path:
verify_mutant_path() {
  local name="$1"
  local cert_file="$2"
  local expected_path="$3"
  e2e_cmd --name "verify_mutant_${name}" --expect-exit 3 -- \
    env -i "${VERIFY_BIN}" --json "${cert_file}"
  assert_distinct "verify_mutant_${name}_nonzero" "${E2E_LAST_EXIT}" "0"
  e2e_assert_json "verify_mutant_${name}_overall" "/overall" "reject"
  e2e_assert_json "verify_mutant_${name}_path" "/reports/0/path" "${expected_path}"
  printf '[wsp_e2e] mutant=%s exit=%s path=%s\n' "${name}" "${E2E_LAST_EXIT}" "${expected_path}"
}

verify_mutant_path "cross_stage2" "${WORK}/cert_cross_stage2.frobcert" "proof.payload.stages[1].receipt_digest"
verify_mutant_path "cross_sealed" "${WORK}/cert_cross_sealed.frobcert" "proof.payload.stages[0].receipt_digest"
verify_mutant_path "cross_holdout" "${WORK}/cert_cross_holdout.frobcert" "proof.payload.stages[3].receipt_digest"
verify_mutant_path "cross_replay" "${WORK}/cert_cross_replay.frobcert" "proof.payload.stages[1].receipt_digest"
verify_mutant_path "missing_replay" "${WORK}/cert_missing_replay.frobcert" "proof.payload.replay_measured"
verify_mutant_path "owner_fresh_hash" "${WORK}/cert_owner_fresh_hash.frobcert" "proof.payload.stages[1].implementation"

# ---------------------------------------------------------------------------
# Step 7: Separate offline fixed-stake transcript check ((5/4)^14 vs (5/4)^13 at threshold 20)
# ---------------------------------------------------------------------------
e2e_step "fixed_stake_transcript_hand_case" "Verify independent fixed-stake transcript d=1/2, stake=1/2 at threshold 20: (5/4)^14 accepts and (5/4)^13 rejects"
e2e_cmd --name "frob_verify_fixed_stake_14" -- \
  env -i "${VERIFY_BIN}" --json "${WORK}/cert_fixed_stake_14.frobcert"
e2e_assert_eq "fixed_stake_14_exit_zero" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "fixed_stake_14_overall" "/overall" "accept"
e2e_assert_json "fixed_stake_14_steps" "/reports/0/recomputed_values/steps_checked" "14"
e2e_assert_json "fixed_stake_14_num" "/reports/0/recomputed_values/e_final/0" "6103515625"
e2e_assert_json "fixed_stake_14_den" "/reports/0/recomputed_values/e_final/1" "268435456"

e2e_cmd --name "frob_verify_fixed_stake_13" --expect-exit 3 -- \
  env -i "${VERIFY_BIN}" --json "${WORK}/cert_fixed_stake_13.frobcert"
assert_distinct "fixed_stake_13_exit_nonzero" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "fixed_stake_13_overall" "/overall" "reject"
e2e_assert_json "fixed_stake_13_path" "/reports/0/path" "proof.payload.declared_e_final"

# ---------------------------------------------------------------------------
# Step 8: Five registered negative controls (all 5 caught cleanly)
# ---------------------------------------------------------------------------
e2e_step "negative_controls" "Verify all 5 negative controls are caught (3 by env -i frob-verify, 2 by weights.eval/promote)"
e2e_expect_caught "nc_tampered_evalue_rejected" -- \
  env -i "${VERIFY_BIN}" --json "${WORK}/cert_tampered_evalue.frobcert"
e2e_expect_caught "nc_auth_flag_true_rejected" -- \
  env -i "${VERIFY_BIN}" --json "${WORK}/cert_auth_true.frobcert"
e2e_expect_caught "nc_relabelled_interim_rejected" -- \
  env -i "${VERIFY_BIN}" --json "${WORK}/cert_relabelled_interim.frobcert"

e2e_cmd --name "weights_eval_sub_ulp" -- \
  env FROB_WSP_INTERIM_GAUNTLET=interim-v1 "${FROB_BIN}" weights eval "${PATCHED_A}" \
  --suite "${WORK}/suite_sub_ulp.json" --parent-weight "${BASE_CKPT}" \
  --anchor-bank "${CONTROL_BANK}" \
  --out-receipt "${WORK}/receipt_sub_ulp_inline.json" --key wsp04-eval-ulp --json
e2e_assert_eq "eval_sub_ulp_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "eval_sub_ulp_failed" "/result/passed" "false"
e2e_expect_caught "nc_sub_ulp_promote_refused" -- \
  env FROB_WSP_INTERIM_GAUNTLET=interim-v1 "${FROB_BIN}" weights promote "${WORK}/suite_sub_ulp.json" \
  --anchor-bank "${CONTROL_BANK}" --eval-receipt "${WORK}/receipt_sub_ulp_inline.json" \
  --out-cert "${WORK}/neg_ulp.frobcert" --key wsp04-prom-ulp --json

e2e_cmd --name "weights_eval_high_reg" -- \
  env FROB_WSP_INTERIM_GAUNTLET=interim-v1 "${FROB_BIN}" weights eval "${PATCHED_A}" \
  --suite "${WORK}/suite_high_reg.json" --parent-weight "${BASE_CKPT}" \
  --anchor-bank "${CONTROL_BANK}" \
  --out-receipt "${WORK}/receipt_high_reg_inline.json" --key wsp04-eval-reg --json
e2e_assert_eq "eval_high_reg_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "eval_high_reg_failed" "/result/passed" "false"
e2e_expect_caught "nc_high_reg_promote_refused" -- \
  env FROB_WSP_INTERIM_GAUNTLET=interim-v1 "${FROB_BIN}" weights promote "${WORK}/suite_high_reg.json" \
  --anchor-bank "${CONTROL_BANK}" --eval-receipt "${WORK}/receipt_high_reg_inline.json" \
  --out-cert "${WORK}/neg_reg.frobcert" --key wsp04-prom-reg --json

# ---------------------------------------------------------------------------
# Step 9: Durable cross-process promotion, cumulative anchor protection, replay/conflict,
#         and before/after publication-boundary crash recovery (frob-hcz7d)
# ---------------------------------------------------------------------------
e2e_step "durable_promotion_recovery" "Verify fresh-process cumulative persistence, undoing-patch FROB-REF-505, compatible B, A key replay/conflict, before/after publish recovery, independent v2 digests, and offline frob-verify"
DUR="${WORK}/durable"
python3 "${HELPER_PY}" "${E2E_REPO_ROOT}" setup_durable "${DUR}"

DUR_BASE="${DUR}/base_2x2.safetensors"
DUR_BANK="${DUR}/anchor_bank.json"
DUR_PATCHED_A="${DUR}/patched_a.safetensors"
DUR_PATCHED_B="${DUR}/patched_b.safetensors"

DUR_INFO_0="$(python3 "${HELPER_PY}" "${E2E_REPO_ROOT}" inspect_bank_v2 "${DUR_BANK}")"
DUR_D0="${DUR_INFO_0%%|*}"

# 9a. Fresh process: before A is promoted, the undoing candidate passes on [(1,0)] with leakage 0.
e2e_cmd --name "durable_pre_undo_passes" -- \
  "${FROB_BIN}" weights patch "${DUR_BASE}" \
  --spec "${DUR}/undoing_spec.json" --anchor-bank "${DUR_BANK}" \
  --key dur-pre-undo --json
e2e_assert_eq "durable_pre_undo_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "durable_pre_undo_leak_zero" "/result/max_anchor_leakage" "0"

# 9b. Fresh processes: patch, eval (with measured anchor bank), and promote A adding [(0,1)].
e2e_cmd --name "durable_patch_a" -- \
  "${FROB_BIN}" weights patch "${DUR_BASE}" \
  --spec "${DUR}/compat_spec_a.json" --out "${DUR_PATCHED_A}" \
  --anchor-bank "${DUR_BANK}" --key dur-patch-a --json
e2e_assert_eq "durable_patch_a_exit" "${E2E_LAST_EXIT}" "0"
DUR_PATCH_ID_A="$(e2e_get "/result/patch_id")"

python3 "${HELPER_PY}" "${E2E_REPO_ROOT}" durable_suite \
  "${DUR}/suite_a.json" "${DUR_BASE}" "${DUR_PATCHED_A}" "${DUR_PATCH_ID_A}" "hcz7d-sealed-a" '[[0.0,1.0]]'

e2e_cmd --name "durable_eval_a" -- \
  env FROB_WSP_INTERIM_GAUNTLET=interim-v1 "${FROB_BIN}" weights eval "${DUR_PATCHED_A}" \
  --suite "${DUR}/suite_a.json" --anchor-bank "${DUR_BANK}" \
  --out-receipt "${DUR}/rec_a.json" --key dur-eval-a --json
e2e_assert_eq "durable_eval_a_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "durable_eval_a_passed" "/result/passed" "true"
e2e_assert_json "durable_eval_a_bank" "/result/anchor_bank_digest" "${DUR_D0}"

e2e_cmd --name "durable_promote_a" -- \
  env FROB_WSP_INTERIM_GAUNTLET=interim-v1 "${FROB_BIN}" weights promote "${DUR}/suite_a.json" \
  --anchor-bank "${DUR_BANK}" --eval-receipt "${DUR}/rec_a.json" \
  --expected-parent "${DUR_D0}" --out-cert "${DUR}/cert_a.frobcert" \
  --key dur-prom-a --json
e2e_assert_eq "durable_promote_a_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "durable_promote_a_gen" "/result/generation" "1"
e2e_assert_json "durable_promote_a_prior" "/result/prior_anchor_bank_digest" "${DUR_D0}"
e2e_assert_json "durable_promote_a_batches" "/result/batch_count" "2"
e2e_assert_json "durable_promote_a_samples" "/result/sample_count" "2"
e2e_assert_json "durable_promote_a_replayed_false" "/result/replayed" "false"
e2e_assert_json "durable_promote_a_exec_auth" "/result/execution_authorized" "false"
e2e_assert_json "durable_promote_a_hw_signoff" "/result/hardware_safety_signoff" "false"
e2e_assert_json "durable_promote_a_s2r" "/result/sim_to_real_certified" "false"
DUR_D1="$(e2e_get "/result/anchor_bank_digest")"
DUR_LIN_A="$(e2e_get "/result/lineage_merkle_root")"
DUR_CHAIN_A="$(e2e_get "/result/lineage_chain_root")"
DUR_CERT_A_B3="$(e2e_get "/result/cert_blake3")"
assert_distinct "durable_d0_d1_distinct" "${DUR_D0}" "${DUR_D1}"

# Independent Python v2 digest reconstruction from reopened bytes + offline env -i frob-verify.
DUR_INFO_1="$(python3 "${HELPER_PY}" "${E2E_REPO_ROOT}" inspect_bank_v2 "${DUR_BANK}")"
e2e_assert_eq "durable_reopen_a_v2_info" "${DUR_INFO_1}" "${DUR_D1}|2|2|initial,${DUR_PATCH_ID_A}"
e2e_cmd --name "durable_verify_cert_a" -- \
  env -i "${VERIFY_BIN}" --json "${DUR}/cert_a.frobcert"
e2e_assert_eq "durable_verify_cert_a_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "durable_verify_cert_a_accept" "/overall" "accept"

# 9c. Fresh process: applying the exact same undoing candidate against reopened bank MUST refuse FROB-REF-505!
e2e_expect_refusal FROB-REF-505 3 -- \
  "${FROB_BIN}" weights patch "${DUR_PATCHED_A}" \
  --spec "${DUR}/undoing_spec.json" --anchor-bank "${DUR_BANK}" \
  --key dur-post-undo --json
e2e_assert_eq "durable_post_undo_exit_3" "${E2E_LAST_EXIT}" "3"
e2e_assert_json "durable_post_undo_code_505" "/refusal/code" "FROB-REF-505"
e2e_assert_json "durable_post_undo_observed_1" "/refusal/observed" "1"

# 9d. Fresh processes: patch, eval, stale-parent refusal (804), and lawful promote of compatible B.
e2e_cmd --name "durable_patch_b" -- \
  "${FROB_BIN}" weights patch "${DUR_PATCHED_A}" \
  --spec "${DUR}/compat_spec_b.json" --out "${DUR_PATCHED_B}" \
  --anchor-bank "${DUR_BANK}" --key dur-patch-b --json
e2e_assert_eq "durable_patch_b_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "durable_patch_b_bank" "/result/anchor_bank_digest" "${DUR_D1}"
DUR_PATCH_ID_B="$(e2e_get "/result/patch_id")"

python3 "${HELPER_PY}" "${E2E_REPO_ROOT}" durable_suite \
  "${DUR}/suite_b.json" "${DUR_PATCHED_A}" "${DUR_PATCHED_B}" "${DUR_PATCH_ID_B}" "hcz7d-sealed-b" '[[0.5,0.5]]'

e2e_cmd --name "durable_eval_b" -- \
  env FROB_WSP_INTERIM_GAUNTLET=interim-v1 "${FROB_BIN}" weights eval "${DUR_PATCHED_B}" \
  --suite "${DUR}/suite_b.json" --anchor-bank "${DUR_BANK}" \
  --out-receipt "${DUR}/rec_b.json" --key dur-eval-b --json
e2e_assert_eq "durable_eval_b_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "durable_eval_b_passed" "/result/passed" "true"
e2e_assert_json "durable_eval_b_bank" "/result/anchor_bank_digest" "${DUR_D1}"

e2e_expect_refusal FROB-REF-804 7 -- \
  env FROB_WSP_INTERIM_GAUNTLET=interim-v1 "${FROB_BIN}" weights promote "${DUR}/suite_b.json" \
  --anchor-bank "${DUR_BANK}" --eval-receipt "${DUR}/rec_b.json" \
  --expected-parent "${DUR_D0}" --key dur-prom-b-stale --json
e2e_assert_eq "durable_stale_parent_exit_7" "${E2E_LAST_EXIT}" "7"
e2e_assert_json "durable_stale_parent_code_804" "/refusal/code" "FROB-REF-804"

e2e_cmd --name "durable_promote_b" -- \
  env FROB_WSP_INTERIM_GAUNTLET=interim-v1 "${FROB_BIN}" weights promote "${DUR}/suite_b.json" \
  --anchor-bank "${DUR_BANK}" --eval-receipt "${DUR}/rec_b.json" \
  --expected-parent "${DUR_D1}" --out-cert "${DUR}/cert_b.frobcert" \
  --key dur-prom-b --json
e2e_assert_eq "durable_promote_b_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "durable_promote_b_gen" "/result/generation" "2"
e2e_assert_json "durable_promote_b_prior" "/result/prior_anchor_bank_digest" "${DUR_D1}"
e2e_assert_json "durable_promote_b_batches" "/result/batch_count" "3"
e2e_assert_json "durable_promote_b_samples" "/result/sample_count" "3"
DUR_D2="$(e2e_get "/result/anchor_bank_digest")"
DUR_LIN_B="$(e2e_get "/result/lineage_merkle_root")"
DUR_CHAIN_B="$(e2e_get "/result/lineage_chain_root")"
assert_distinct "durable_d1_d2_distinct" "${DUR_D1}" "${DUR_D2}"

DUR_INFO_2="$(python3 "${HELPER_PY}" "${E2E_REPO_ROOT}" inspect_bank_v2 "${DUR_BANK}")"
e2e_assert_eq "durable_reopen_b_v2_info" "${DUR_INFO_2}" "${DUR_D2}|3|3|initial,${DUR_PATCH_ID_A},${DUR_PATCH_ID_B}"
e2e_cmd --name "durable_verify_cert_b" -- \
  env -i "${VERIFY_BIN}" --json "${DUR}/cert_b.frobcert"
e2e_assert_eq "durable_verify_cert_b_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "durable_verify_cert_b_accept" "/overall" "accept"

# 9e. Replay A's original key AFTER B: returns Gen 1 with NO second append, and same key with changed input refuses 803.
e2e_cmd --name "durable_replay_a_key" -- \
  env FROB_WSP_INTERIM_GAUNTLET=interim-v1 "${FROB_BIN}" weights promote "${DUR}/suite_a.json" \
  --anchor-bank "${DUR_BANK}" --eval-receipt "${DUR}/rec_a.json" \
  --expected-parent "${DUR_D0}" --out-cert "${DUR}/cert_a_replayed.frobcert" \
  --key dur-prom-a --json
e2e_assert_eq "durable_replay_a_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "durable_replay_a_envelope_flag" "/idempotent_replay" "true"
e2e_assert_json "durable_replay_a_result_flag" "/result/replayed" "true"
e2e_assert_json "durable_replay_a_gen" "/result/generation" "1"
e2e_assert_json "durable_replay_a_post" "/result/anchor_bank_digest" "${DUR_D1}"
e2e_assert_json "durable_replay_a_cert" "/result/cert_blake3" "${DUR_CERT_A_B3}"
e2e_cmd --name "durable_replay_a_cert_cmp" -- cmp -s "${DUR}/cert_a.frobcert" "${DUR}/cert_a_replayed.frobcert"
e2e_assert_eq "durable_replay_a_cert_identical" "${E2E_LAST_EXIT}" "0"

DUR_INFO_AFTER_REPLAY="$(python3 "${HELPER_PY}" "${E2E_REPO_ROOT}" inspect_bank_v2 "${DUR_BANK}")"
e2e_assert_eq "durable_replay_no_second_append" "${DUR_INFO_AFTER_REPLAY}" "${DUR_INFO_2}"

python3 "${HELPER_PY}" "${E2E_REPO_ROOT}" durable_suite \
  "${DUR}/suite_a_changed.json" "${DUR_BASE}" "${DUR_PATCHED_A}" "${DUR_PATCH_ID_A}" "hcz7d-sealed-a" '[[0.0,2.0]]'
e2e_expect_refusal FROB-REF-803 7 -- \
  env FROB_WSP_INTERIM_GAUNTLET=interim-v1 "${FROB_BIN}" weights promote "${DUR}/suite_a_changed.json" \
  --anchor-bank "${DUR_BANK}" --eval-receipt "${DUR}/rec_a.json" \
  --expected-parent "${DUR_D0}" --key dur-prom-a --json
e2e_assert_eq "durable_key_conflict_exit_7" "${E2E_LAST_EXIT}" "7"
e2e_assert_json "durable_key_conflict_code_803" "/refusal/code" "FROB-REF-803"

# 9f. Interrupt immediately BEFORE publication boundary (SIGABRT -> exit 134) -> only complete old Gen 0 readable; retry commits Gen 1.
e2e_cmd --name "durable_crash_before_publish" --expect-exit 134 -- \
  env FROB_WSP_INTERIM_GAUNTLET=interim-v1 FROB_WSP_INTERIM_FAULT_BOUNDARY=before-publish \
  "${FROB_BIN}" weights promote "${DUR}/suite_a.json" \
  --anchor-bank "${DUR}/crash_before_bank.json" --eval-receipt "${DUR}/rec_a.json" \
  --expected-parent "${DUR_D0}" --out-cert "${DUR}/crash_before.frobcert" \
  --key dur-crash-before --json
e2e_assert_eq "durable_crash_before_exit_134" "${E2E_LAST_EXIT}" "134"
BEFORE_CERT_ABSENT="1"
if [ -e "${DUR}/crash_before.frobcert" ]; then
  BEFORE_CERT_ABSENT="0"
fi
e2e_assert_eq "durable_crash_before_no_cert" "${BEFORE_CERT_ABSENT}" "1"
BEFORE_INFO_MID="$(python3 "${HELPER_PY}" "${E2E_REPO_ROOT}" inspect_bank_v2 "${DUR}/crash_before_bank.json")"
e2e_assert_eq "durable_crash_before_old_bank_intact" "${BEFORE_INFO_MID}" "${DUR_D0}|1|1|initial"
e2e_cmd --name "durable_crash_before_reader_sees_old" -- \
  "${FROB_BIN}" weights patch "${DUR_BASE}" \
  --spec "${DUR}/undoing_spec.json" --anchor-bank "${DUR}/crash_before_bank.json" \
  --key dur-cb-read --json
e2e_assert_eq "durable_crash_before_reader_exit" "${E2E_LAST_EXIT}" "0"

e2e_cmd --name "durable_crash_before_retry" -- \
  env FROB_WSP_INTERIM_GAUNTLET=interim-v1 "${FROB_BIN}" weights promote "${DUR}/suite_a.json" \
  --anchor-bank "${DUR}/crash_before_bank.json" --eval-receipt "${DUR}/rec_a.json" \
  --expected-parent "${DUR_D0}" --out-cert "${DUR}/crash_before.frobcert" \
  --key dur-crash-before --json
e2e_assert_eq "durable_crash_before_retry_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "durable_crash_before_retry_gen" "/result/generation" "1"
e2e_assert_json "durable_crash_before_retry_replayed_false" "/result/replayed" "false"
e2e_assert_json "durable_crash_before_retry_post" "/result/anchor_bank_digest" "${DUR_D1}"
BEFORE_INFO_DONE="$(python3 "${HELPER_PY}" "${E2E_REPO_ROOT}" inspect_bank_v2 "${DUR}/crash_before_bank.json")"
e2e_assert_eq "durable_crash_before_retry_bank_v2" "${BEFORE_INFO_DONE}" "${DUR_D1}|2|2|initial,${DUR_PATCH_ID_A}"
e2e_cmd --name "durable_crash_before_verify_cert" -- \
  env -i "${VERIFY_BIN}" --json "${DUR}/crash_before.frobcert"
e2e_assert_eq "durable_crash_before_verify_exit" "${E2E_LAST_EXIT}" "0"
e2e_expect_refusal FROB-REF-505 3 -- \
  "${FROB_BIN}" weights patch "${DUR_PATCHED_A}" \
  --spec "${DUR}/undoing_spec.json" --anchor-bank "${DUR}/crash_before_bank.json" \
  --key dur-cb-post-undo --json

# 9g. Interrupt immediately AFTER publication boundary (SIGABRT -> exit 134) -> complete new Gen 1 ALREADY readable
#     from authoritative head.json; retry with same key replays cleanly, heals bank file, writes cert!
e2e_cmd --name "durable_crash_after_publish" --expect-exit 134 -- \
  env FROB_WSP_INTERIM_GAUNTLET=interim-v1 FROB_WSP_INTERIM_FAULT_BOUNDARY=after-publish \
  "${FROB_BIN}" weights promote "${DUR}/suite_a.json" \
  --anchor-bank "${DUR}/crash_after_bank.json" --eval-receipt "${DUR}/rec_a.json" \
  --expected-parent "${DUR_D0}" --out-cert "${DUR}/crash_after.frobcert" \
  --key dur-crash-after --json
e2e_assert_eq "durable_crash_after_exit_134" "${E2E_LAST_EXIT}" "134"
AFTER_CERT_ABSENT="1"
if [ -e "${DUR}/crash_after.frobcert" ]; then
  AFTER_CERT_ABSENT="0"
fi
e2e_assert_eq "durable_crash_after_no_cert_yet" "${AFTER_CERT_ABSENT}" "1"
# Fresh reader IMMEDIATELY resolves the committed new generation (D1) and refuses the undoing patch!
e2e_expect_refusal FROB-REF-505 3 -- \
  "${FROB_BIN}" weights patch "${DUR_PATCHED_A}" \
  --spec "${DUR}/undoing_spec.json" --anchor-bank "${DUR}/crash_after_bank.json" \
  --key dur-ca-read-new --json
e2e_assert_eq "durable_crash_after_reader_refuses_505" "${E2E_LAST_EXIT}" "3"

e2e_cmd --name "durable_crash_after_retry" -- \
  env FROB_WSP_INTERIM_GAUNTLET=interim-v1 "${FROB_BIN}" weights promote "${DUR}/suite_a.json" \
  --anchor-bank "${DUR}/crash_after_bank.json" --eval-receipt "${DUR}/rec_a.json" \
  --expected-parent "${DUR_D0}" --out-cert "${DUR}/crash_after.frobcert" \
  --key dur-crash-after --json
e2e_assert_eq "durable_crash_after_retry_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "durable_crash_after_retry_env_replay" "/idempotent_replay" "true"
e2e_assert_json "durable_crash_after_retry_res_replay" "/result/replayed" "true"
e2e_assert_json "durable_crash_after_retry_gen" "/result/generation" "1"
e2e_assert_json "durable_crash_after_retry_post" "/result/anchor_bank_digest" "${DUR_D1}"
AFTER_INFO_HEALED="$(python3 "${HELPER_PY}" "${E2E_REPO_ROOT}" inspect_bank_v2 "${DUR}/crash_after_bank.json")"
e2e_assert_eq "durable_crash_after_healed_bank_v2" "${AFTER_INFO_HEALED}" "${DUR_D1}|2|2|initial,${DUR_PATCH_ID_A}"
e2e_cmd --name "durable_crash_after_verify_cert" -- \
  env -i "${VERIFY_BIN}" --json "${DUR}/crash_after.frobcert"
e2e_assert_eq "durable_crash_after_verify_exit" "${E2E_LAST_EXIT}" "0"

# 9h. No new repairs means the same evaluation can pass twice against the
# unchanged bank. Only the original operation may return this certificate.
python3 "${HELPER_PY}" "${E2E_REPO_ROOT}" durable_suite \
  "${DUR}/suite_empty.json" "${DUR_BASE}" "${DUR_PATCHED_A}" "${DUR_PATCH_ID_A}" "hcz7d-sealed-a" '[]'
e2e_cmd --name "durable_eval_empty" -- \
  env FROB_WSP_INTERIM_GAUNTLET=interim-v1 "${FROB_BIN}" weights eval "${DUR_PATCHED_A}" \
  --suite "${DUR}/suite_empty.json" --anchor-bank "${DUR}/unchanged_bank.json" \
  --out-receipt "${DUR}/rec_empty.json" --key dur-eval-empty --json
e2e_assert_json "durable_eval_empty_passed" "/result/passed" "true"
EMPTY_PROMOTION=(env FROB_WSP_INTERIM_GAUNTLET=interim-v1 "${FROB_BIN}" weights promote "${DUR}/suite_empty.json"
  --anchor-bank "${DUR}/unchanged_bank.json" --eval-receipt "${DUR}/rec_empty.json" --json)
e2e_cmd --name "durable_promote_empty" -- "${EMPTY_PROMOTION[@]}" --key dur-empty --out-cert "${DUR}/empty.frobcert"
e2e_assert_json "durable_empty_gen" "/result/generation" "1"
e2e_assert_json "durable_empty_prior" "/result/prior_anchor_bank_digest" "${DUR_D0}"
e2e_assert_json "durable_empty_post" "/result/anchor_bank_digest" "${DUR_D0}"
EMPTY_MANIFEST="$(e2e_get "/result/generation_manifest_blake3")"
EMPTY_HEAD="${DUR}/.unchanged_bank.json.wsp-ledger/head.json"
cp "${EMPTY_HEAD}" "${DUR}/head_before_duplicate.json"
e2e_expect_refusal FROB-REF-802 3 -- "${EMPTY_PROMOTION[@]}" --key dur-alias --out-cert "${DUR}/alias.frobcert"
e2e_assert_json "durable_alias_pointer" "/refusal/pointer" "/idempotency_key"
e2e_assert_eq "durable_alias_no_cert" "$([ ! -e "${DUR}/alias.frobcert" ] && echo absent || echo present)" absent
e2e_cmd --name "durable_replay_empty" -- "${EMPTY_PROMOTION[@]}" --key dur-empty --out-cert "${DUR}/empty_retry.frobcert"
e2e_assert_json "durable_empty_replay" "/idempotent_replay" "true"
e2e_assert_json "durable_empty_manifest" "/result/generation_manifest_blake3" "${EMPTY_MANIFEST}"
e2e_cmd --name "durable_empty_head_cmp" -- cmp "${EMPTY_HEAD}" "${DUR}/head_before_duplicate.json"
e2e_assert_eq "durable_empty_head_identical" "${E2E_LAST_EXIT}" "0"
e2e_cmd --name "durable_empty_cert_cmp" -- cmp "${DUR}/empty.frobcert" "${DUR}/empty_retry.frobcert"
e2e_assert_eq "durable_empty_cert_identical" "${E2E_LAST_EXIT}" "0"
e2e_cmd --name "durable_empty_verify" -- env -i "${VERIFY_BIN}" --json "${DUR}/empty_retry.frobcert"
e2e_assert_eq "durable_empty_verified" "${E2E_LAST_EXIT}" "0"

printf '[wsp_e2e] durable_hcz7d d0=%s d1=%s d2=%s labels=3 samples=3 lin_a=%s chain_a=%s lin_b=%s chain_b=%s keys=dur-prom-a,dur-prom-b,dur-empty,dur-alias refusals=505:3,804:7,803:7,802:3 recovery=before:99->0,after:99->0(replay)\n' \
  "${DUR_D0}" "${DUR_D1}" "${DUR_D2}" "${DUR_LIN_A}" "${DUR_CHAIN_A}" "${DUR_LIN_B}" "${DUR_CHAIN_B}"

# ---------------------------------------------------------------------------
# Step 10: std_only_cert_unit_tests
# ---------------------------------------------------------------------------
e2e_step "std_only_cert_unit_tests" "Run std-only frob-cert weight_patch_audit unit tests"
e2e_cmd --name "cargo_test_frob_cert_wpa" -- \
  env "CARGO_TARGET_DIR=${TARGET_DIR}" \
  cargo test --manifest-path "${MANIFEST}" --offline -j 1 \
    -p frob-cert -- weight_patch_audit
e2e_assert_eq "frob_cert_wpa_tests_exit" "${E2E_LAST_EXIT}" "0"

e2e_metric "controls_caught" "5" "count"
e2e_metric "frob_verify_offline_accepted" "1" "bool"
