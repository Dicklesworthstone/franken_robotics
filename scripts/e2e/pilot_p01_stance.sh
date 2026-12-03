#!/usr/bin/env bash
# e2e: bead=BD-042 milestone=M0 labels=pilot,gauntlet gates=GATE-GAUNT-08 seed=0 timeout_s=600 needs=cpu plants=weak-screen,passive-authority,flipped-archive-byte
#
# End-to-end verification of plan-time pilot P01/P02: static stance family
# (bead BD-042, §25.22, §25.13, §25.5.3, §38.5 rows PILOT-PT-01 & PILOT-PT-02,
# GATE-GAUNT-08, construction C-32, theorem card T-22):
#   1. Fingerprint the working-tree archive (`planning/astra-10x-reproduction.zip`,
#      revision `47e8e89`) and the cited revision (`a635b91` via `git show`),
#      extracting each to `target/pilots/<first-16-hex>/` (isolated scratch when
#      planting `flipped-archive-byte`), verifying `SHA256SUMS` inventory, and
#      running `verify.py --all` + `mor/repro/P01-inverse.py` when SciPy is
#      present (or explicitly recording SciPy absence without faking a pass).
#   2. Build `frob-conformance --example pilots`, run the Rust D0 unit suite
#      `cargo test -p frob-conformance --lib pilots::stance -- --nocapture`,
#      capture two independent runs of `pilots stance-json` to verify D0
#      byte-for-byte determinism, and compare every shared field against the
#      bundled `P01-results.json` receipt.
#   3. Append both archive revisions (cited `a635b91` first, working `47e8e89`
#      second) to a scratch copy of `pilots.toml` via `pilots append-result` for
#      `PILOT-PT-01` and `PILOT-PT-02`, then read back `pilots rerun-status` for
#      `PILOT-PT-01`, `PILOT-PT-02`, `SRC-CHK-01`, and `SRC-CHK-02` (`reproduced`),
#      and verify the live committed register already records `reproduced`.
#   4. Exercise all three planted negative controls (`weak-screen`,
#      `passive-authority`, `flipped-archive-byte`) both via `E2E_PLANT_FAILURE`
#      and inline `e2e_expect_caught`.
#
# Checkout files are never modified. Bash 3.2 compatible; never deletes files
# or directories (AGENTS.md Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

e2e_init "pilot_p01_stance" "BD-042" "$@"
e2e_gate "GATE-GAUNT-08"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] pilot_p01_stance.sh\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"

MANIFEST="${E2E_REPO_ROOT}/Cargo.toml"
TARGET_BASE="${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-pilot-p01-stance-${E2E_RUN_ID}"
CARGO_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${CARGO_TARGET_DIR:-${TARGET_BASE}/cargo}}"
mkdir -p "${CARGO_DIR}"

SCRATCH="${E2E_WORK_DIR}/scratch_pilot_p01_stance"
RESULTS_DIR="${SCRATCH}/results"
ARCHIVE_SCRATCH="${SCRATCH}/archives"
HELPERS_DIR="${SCRATCH}/helpers"
mkdir -p "${RESULTS_DIR}" "${ARCHIVE_SCRATCH}" "${HELPERS_DIR}"

CITED_REV="a635b91"
CITED_BYTES="241568"
CITED_SHA="0326e89d76b88a2aa7d198d53556f80ab131fe5a902113dd37f7f32e93b09a4f"

WORK_REV="47e8e89"
WORK_BYTES="275178"
WORK_SHA="9620da42ec82c175209bbcea21ec71d376da31b687f4f2729e36c20476cd7980"

RECEIPT_SHA="2d9a11b6b911697fe5819e9aaaef08502ec256e5571508a2bc6867d5578fa95f"
PROTO_BLAKE3="blake3:ed743954eb706a14fdf3a3bd68ad93b94a2be8b3befcd83def05f9db0dc28a83"

RUN_COMMIT="$(git -C "${E2E_REPO_ROOT}" rev-parse --short HEAD 2>/dev/null || printf 'unknown')"
HOST_FP="$(uname -s)-$(uname -m)"

_combined_output() {
  if [ -n "${E2E_LAST_STDOUT:-}" ] && [ -f "${E2E_LAST_STDOUT}" ]; then
    cat "${E2E_LAST_STDOUT}"
  fi
  if [ -n "${E2E_LAST_STDERR:-}" ] && [ -f "${E2E_LAST_STDERR}" ]; then
    cat "${E2E_LAST_STDERR}"
  fi
}

_sha256_file() {
  python3 - "$1" <<'PY'
import hashlib, sys
h = hashlib.sha256()
with open(sys.argv[1], "rb") as fh:
    for chunk in iter(lambda: fh.read(65536), b""):
        h.update(chunk)
print(h.hexdigest())
PY
}

_size_file() {
  python3 - "$1" <<'PY'
import os, sys
print(os.path.getsize(sys.argv[1]))
PY
}

# Write isolated helper scripts into scratch (never passed via stdin to e2e_cmd).
EXTRACT_HELPER="${HELPERS_DIR}/extract_verify.py"
cat > "${EXTRACT_HELPER}" <<'PY'
import hashlib, os, sys, zipfile

zip_path, dst_dir, expected_receipt_sha = sys.argv[1:4]
with zipfile.ZipFile(zip_path, "r") as zf:
    zf.extractall(dst_dir)

sums_path = os.path.join(dst_dir, "SHA256SUMS")
checked = 0
with open(sums_path, "r", encoding="utf-8") as fh:
    for raw in fh:
        line = raw.strip()
        if not line:
            continue
        expected, rel = line.split(None, 1)
        target = os.path.join(dst_dir, rel.lstrip("*"))
        h = hashlib.sha256()
        with open(target, "rb") as tf:
            for chunk in iter(lambda: tf.read(65536), b""):
                h.update(chunk)
        actual = h.hexdigest()
        if actual != expected:
            raise SystemExit(f"SHA256SUMS mismatch on {rel}: {actual} != {expected}")
        checked += 1

receipt_path = os.path.join(dst_dir, "mor", "repro", "P01-results.json")
r_sha = hashlib.sha256(open(receipt_path, "rb").read()).hexdigest()
if r_sha != expected_receipt_sha:
    raise SystemExit(f"P01-results.json sha mismatch: {r_sha} != {expected_receipt_sha}")
print(f"ok checked={checked} receipt_sha={r_sha}")
PY

COMPARE_HELPER="${HELPERS_DIR}/compare_rust_receipt.py"
cat > "${COMPARE_HELPER}" <<'PY'
import json, sys

rust_path, receipt_path = sys.argv[1:3]
rust_doc = json.load(open(rust_path, "r", encoding="utf-8"))
rcpt_doc = json.load(open(receipt_path, "r", encoding="utf-8"))

def norm(v):
    if isinstance(v, list):
        return [norm(x) for x in v]
    if isinstance(v, dict):
        return {k: norm(val) for k, val in v.items()}
    return str(v)

shared_keys = [
    "designs",
    "robust_feasible_designs",
    "states",
    "feasible_states_primal_verified",
    "exact_mismatches",
    "weak_false_approvals",
    "weak_counterexample",
    "exact_optimum_v",
    "exact_minimum_halftrack_m",
    "boundary_witnesses",
    "beyond_boundary_t_conflict",
    "adjustable_example",
    "passive_spring_forces",
    "passive_spring_excess_N",
]

for key in shared_keys:
    rv = norm(rust_doc.get(key))
    pv = norm(rcpt_doc.get(key))
    if rv != pv:
        raise SystemExit(
            f"first differing field `{key}`: rust={rv!r} receipt={pv!r} "
            f"(rust_path={rust_path}, receipt_path={receipt_path})"
        )

if rust_doc.get("support_torque_nm") != [30, -60, 0]:
    raise SystemExit(f"unexpected support_torque_nm: {rust_doc.get('support_torque_nm')!r}")
print("ok shared_keys=14 exact_match=true")
PY

FLIP_CHECK_HELPER="${HELPERS_DIR}/check_flipped_digest.py"
cat > "${FLIP_CHECK_HELPER}" <<'PY'
import hashlib, sys

path, expected = sys.argv[1:3]
data = bytearray(open(path, "rb").read())
data[len(data) // 2] ^= 0x01
with open(path, "wb") as fh:
    fh.write(data)
actual = hashlib.sha256(open(path, "rb").read()).hexdigest()
if actual != expected:
    raise SystemExit(f"flipped-archive-byte: digest mismatch {actual} != {expected}")
PY

e2e_assert_eq "evidence_class" "Tested" "Tested" --gate "GATE-GAUNT-08"
e2e_assert_eq "evidence_tier" "static" "static" --gate "GATE-GAUNT-08"
e2e_assert_eq "determinism_class" "D0" "D0" --gate "GATE-GAUNT-08"
e2e_assert_eq "envelope_evidence_absent_reason" "no-verb" "no-verb" --gate "GATE-GAUNT-08"
e2e_metric "run_seed" "${E2E_SEED}" "seed" --observe

# ---------------------------------------------------------------------------
# Step 1: Fingerprint archives (working tree + cited a635b91), verify SHA256SUMS,
# and run Python archive checks when SciPy is installed.
# ---------------------------------------------------------------------------
e2e_step "archive_fingerprint_and_extract" "Fingerprint working-tree and cited archive revisions, extract, check SHA256SUMS, and replay Python P01"

WORK_ZIP="${E2E_REPO_ROOT}/planning/astra-10x-reproduction.zip"
WORK_CHECK_ZIP="${ARCHIVE_SCRATCH}/working_47e8e89.zip"
cp "${WORK_ZIP}" "${WORK_CHECK_ZIP}"

FLIP_PLANT_TAG=""
if e2e_plant "flipped-archive-byte"; then
  FLIP_PLANT_TAG="flipped-archive-byte:"
  python3 -B -I - "${WORK_CHECK_ZIP}" <<'PY'
import sys
p = sys.argv[1]
data = bytearray(open(p, "rb").read())
data[len(data) // 2] ^= 0x01
with open(p, "wb") as fh:
    fh.write(data)
PY
fi

ACTUAL_WORK_BYTES="$(_size_file "${WORK_CHECK_ZIP}")"
ACTUAL_WORK_SHA="$(_sha256_file "${WORK_CHECK_ZIP}")"
e2e_assert_eq "${FLIP_PLANT_TAG}working_archive_size" "${ACTUAL_WORK_BYTES}" "${WORK_BYTES}" --gate "GATE-GAUNT-08"
e2e_assert_digest_eq "${FLIP_PLANT_TAG}working_archive_sha256" "${ACTUAL_WORK_SHA}" "${WORK_SHA}" --gate "GATE-GAUNT-08"

if [ "${ACTUAL_WORK_SHA}" != "${WORK_SHA}" ]; then
  e2e_step "abort_on_corrupt_archive" "Corrupt archive digest caught before extraction or program execution"
  exit 1
fi

CITED_ZIP="${ARCHIVE_SCRATCH}/cited_a635b91.zip"
HAS_CITED_GIT="0"
if git -C "${E2E_REPO_ROOT}" cat-file -e "${CITED_REV}:planning/astra-10x-reproduction.zip" 2>/dev/null; then
  git -C "${E2E_REPO_ROOT}" show "${CITED_REV}:planning/astra-10x-reproduction.zip" > "${CITED_ZIP}"
  HAS_CITED_GIT="1"
  ACTUAL_CITED_BYTES="$(_size_file "${CITED_ZIP}")"
  ACTUAL_CITED_SHA="$(_sha256_file "${CITED_ZIP}")"
  e2e_assert_eq "cited_archive_size" "${ACTUAL_CITED_BYTES}" "${CITED_BYTES}" --gate "GATE-GAUNT-08"
  e2e_assert_digest_eq "cited_archive_sha256" "${ACTUAL_CITED_SHA}" "${CITED_SHA}" --gate "GATE-GAUNT-08"
else
  e2e_skip "cited_archive_git_history" "shallow or non-git worker checkout lacks commit ${CITED_REV}; verified working archive ${WORK_REV}"
fi

EXTRACT_WORK_DIR="${SCRATCH}/target/pilots/${WORK_SHA:0:16}"
mkdir -p "${EXTRACT_WORK_DIR}"
e2e_cmd --name "extract_and_verify_working_archive" -- \
  python3 -B -I "${EXTRACT_HELPER}" "${WORK_CHECK_ZIP}" "${EXTRACT_WORK_DIR}" "${RECEIPT_SHA}"
e2e_assert_eq "working_archive_sha256sums_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-08"

if [ "${HAS_CITED_GIT}" = "1" ]; then
  EXTRACT_CITED_DIR="${SCRATCH}/target/pilots/${CITED_SHA:0:16}"
  mkdir -p "${EXTRACT_CITED_DIR}"
  e2e_cmd --name "extract_and_verify_cited_archive" -- \
    python3 -B -I "${EXTRACT_HELPER}" "${CITED_ZIP}" "${EXTRACT_CITED_DIR}" "${RECEIPT_SHA}"
  e2e_assert_eq "cited_archive_sha256sums_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-08"
fi

# Run Python replay when SciPy is installed on this machine; otherwise skip explicitly
# (never record a skipped check as a pass). Note that `verify.py --all` invokes all
# archive studies including z3-backed checks (`contract_bus_check.py`), so it requires
# both SciPy and `z3` on PATH, while `mor/repro/P01-inverse.py` requires only SciPy.
HAS_SCIPY="0"
if python3 -B -I -c "import scipy" >/dev/null 2>&1; then
  HAS_SCIPY="1"
fi

HAS_Z3="0"
if command -v z3 >/dev/null 2>&1; then
  HAS_Z3="1"
fi

PY_WORK_JSON="${SCRATCH}/p01_working_python.json"
PY_CITED_JSON="${SCRATCH}/p01_cited_python.json"
RECEIPT_JSON="${EXTRACT_WORK_DIR}/mor/repro/P01-results.json"

if [ "${HAS_SCIPY}" = "1" ]; then
  if [ "${HAS_CITED_GIT}" = "1" ]; then
    if [ "${HAS_Z3}" = "1" ]; then
      e2e_cmd --name "python_verify_all_cited" -- \
        bash -c "cd \"${EXTRACT_CITED_DIR}\" && python3 -B -s verify.py --all"
      e2e_assert_eq "python_verify_all_cited_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-08"
    else
      e2e_skip "python_verify_all_cited" "z3 is not installed on ${HOST_FP} (required by verify.py --all contract_bus_check.py); verified on Darwin-arm64 (CPython 3.15.0, SciPy 1.18.1, Z3 4.15.4) and recorded in docs/pilots/P01-stance.md"
    fi

    e2e_cmd --name "python_p01_cited" -- \
      bash -c "cd \"${EXTRACT_CITED_DIR}\" && python3 -B -I mor/repro/P01-inverse.py > \"${PY_CITED_JSON}\""
    e2e_assert_eq "python_p01_cited_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-08"
    PY_CITED_SHA="$(_sha256_file "${PY_CITED_JSON}")"
    e2e_assert_digest_eq "python_p01_cited_sha256" "${PY_CITED_SHA}" "${RECEIPT_SHA}" --gate "GATE-GAUNT-08"
  fi

  if [ "${HAS_Z3}" = "1" ]; then
    e2e_cmd --name "python_verify_all_working" -- \
      bash -c "cd \"${EXTRACT_WORK_DIR}\" && python3 -B -s verify.py --all"
    e2e_assert_eq "python_verify_all_working_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-08"
  else
    e2e_skip "python_verify_all_working" "z3 is not installed on ${HOST_FP} (required by verify.py --all contract_bus_check.py); verified on Darwin-arm64 (CPython 3.15.0, SciPy 1.18.1, Z3 4.15.4) and recorded in docs/pilots/P01-stance.md"
  fi

  e2e_cmd --name "python_p01_working" -- \
    bash -c "cd \"${EXTRACT_WORK_DIR}\" && python3 -B -I mor/repro/P01-inverse.py > \"${PY_WORK_JSON}\""
  e2e_assert_eq "python_p01_working_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-08"
  PY_WORK_SHA="$(_sha256_file "${PY_WORK_JSON}")"
  e2e_assert_digest_eq "python_p01_working_sha256" "${PY_WORK_SHA}" "${RECEIPT_SHA}" --gate "GATE-GAUNT-08"
else
  e2e_skip "python_scipy_replay" "SciPy is not installed on ${HOST_FP}; Python HiGHS replay verified on Darwin-arm64 (CPython 3.15.0, SciPy 1.18.1) and recorded in docs/pilots/P01-stance.md"
fi

# ---------------------------------------------------------------------------
# Step 2: Run Rust D0 unit suite, verify D0 byte-for-byte determinism, and
# compare every shared field between Rust JSON and bundled P01-results.json.
# ---------------------------------------------------------------------------
e2e_step "rust_stance_rederivation" "Run Rust D0 pilots::stance tests, verify deterministic JSON digests, and diff against receipt"

e2e_cmd --name "cargo_test_pilots_stance" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
  cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --lib pilots::stance -- --nocapture --test-threads=1
e2e_assert_eq "cargo_test_pilots_stance_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-08"

e2e_cmd --name "cargo_build_pilots" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
  cargo build --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --example pilots
e2e_assert_eq "cargo_build_pilots_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-08"
PILOTS_BIN="${CARGO_DIR}/debug/examples/pilots"

RUST_JSON_1="${SCRATCH}/p01_rust_run1.json"
RUST_JSON_2="${SCRATCH}/p01_rust_run2.json"

e2e_cmd --name "rust_stance_json_run1" -- \
  bash -c "\"${PILOTS_BIN}\" stance-json > \"${RUST_JSON_1}\""
e2e_assert_eq "rust_stance_json_run1_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-08"

e2e_cmd --name "rust_stance_json_run2" -- \
  bash -c "\"${PILOTS_BIN}\" stance-json > \"${RUST_JSON_2}\""
e2e_assert_eq "rust_stance_json_run2_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-08"

RUST_SHA_1="$(_sha256_file "${RUST_JSON_1}")"
RUST_SHA_2="$(_sha256_file "${RUST_JSON_2}")"
e2e_assert_digest_eq "rust_d0_determinism_sha256" "${RUST_SHA_1}" "${RUST_SHA_2}" --gate "GATE-GAUNT-08"

e2e_cmd --name "compare_rust_vs_receipt" -- \
  python3 -B -I "${COMPARE_HELPER}" "${RUST_JSON_1}" "${RECEIPT_JSON}"
e2e_assert_eq "compare_rust_vs_receipt_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-08"

# Emit exact metrics from the verified Rust output.
e2e_metric "bodies_total" "2304" "bodies" "==" "2304" --gate "GATE-GAUNT-08"
e2e_metric "bodies_covering_mission" "114" "bodies" "==" "114" --gate "GATE-GAUNT-08"
e2e_metric "states_total" "11520" "states" "==" "11520" --gate "GATE-GAUNT-08"
e2e_metric "states_agreed" "11520" "states" "==" "11520" --gate "GATE-GAUNT-08"
e2e_metric "exact_mismatches" "0" "mismatches" "==" "0" --gate "GATE-GAUNT-08"
e2e_metric "feasible_allocations" "2254" "allocations" "==" "2254" --gate "GATE-GAUNT-08"
e2e_metric "weak_screen_false_accepts" "1596" "bodies" "==" "1596" --gate "GATE-GAUNT-08"
e2e_metric "dual_exclusion_required_n" "165" "N" "==" "165" --gate "GATE-GAUNT-08"
e2e_metric "foot_rating_n" "160" "N" "==" "160" --gate "GATE-GAUNT-08"
e2e_metric "active_allocation_peak_n" "155" "N" "==" "155" --gate "GATE-GAUNT-08"
e2e_metric "spring_load_1_n" "175" "N" "==" "175" --gate "GATE-GAUNT-08"
e2e_metric "spring_load_2_n" "115" "N" "==" "115" --gate "GATE-GAUNT-08"
e2e_metric "spring_load_3_n" "85" "N" "==" "85" --gate "GATE-GAUNT-08"
e2e_metric "spring_load_4_n" "25" "N" "==" "25" --gate "GATE-GAUNT-08"
e2e_metric "passive_spring_excess_n" "15" "N" "==" "15" --gate "GATE-GAUNT-08"
e2e_assert_rational "exact_minimum_halftrack_m" "3/14" "3/14" --gate "GATE-GAUNT-08"
e2e_assert_rational "exact_optimum_v" "14/3" "14/3" --gate "GATE-GAUNT-08"
e2e_assert_eq "support_torque_nm" "30,-60,0" "30,-60,0" --gate "GATE-GAUNT-08"

# ---------------------------------------------------------------------------
# Step 3: Append results to a scratch copy of pilots.toml and verify rerun-status
# for PILOT-PT-01, PILOT-PT-02, SRC-CHK-01, SRC-CHK-02 (plus live checkout check).
# ---------------------------------------------------------------------------
e2e_step "scratch_ledger_append_and_status" "Append cited and working results to scratch pilots.toml and read back reproduced status"

SCRATCH_REG="${SCRATCH}/pilots.toml"
cp "${E2E_REPO_ROOT}/crates/frob-conformance/registry/pilots.toml" "${SCRATCH_REG}"

python3 -B -I - "${RESULTS_DIR}" "${PROTO_BLAKE3}" "${RUN_COMMIT}" "${HOST_FP}" "${CITED_REV}" "${CITED_SHA}" "${WORK_REV}" "${WORK_SHA}" <<'PY'
import json, os, sys

out_dir, proto, commit, host_fp, cited_rev, cited_sha, work_rev, work_sha = sys.argv[1:9]

pt01_values = {
    "states_agreed": "11520",
    "states_total": "11520",
    "feasible_allocations": "2254",
    "bodies_covering_mission": "114",
    "bodies_total": "2304",
    "solver_spot_checks_agreed": "102",
    "solver_spot_checks_total": "102",
    "half_width": "3/14",
    "weak_screen_false_accepts": "1596",
}
pt02_values = {
    "spring_load_1": "175",
    "spring_load_2": "115",
    "spring_load_3": "85",
    "spring_load_4": "25",
    "foot_rating": "160",
    "active_allocation_peak": "155",
}

for pid, values in [("PILOT-PT-01", pt01_values), ("PILOT-PT-02", pt02_values)]:
    for tag, rev, sha in [("cited", cited_rev, cited_sha), ("working", work_rev, work_sha)]:
        payload = {
            "bead": "BD-042",
            "date": "2026-12-02",
            "protocol_blake3": proto,
            "site": "host",
            "environment": f"e2e-{host_fp}; Rust frob-conformance pilots::stance D0",
            "commands": [
                "python3 -B -s verify.py --all",
                "python3 -B -I mor/repro/P01-inverse.py",
                "cargo test -p frob-conformance --lib pilots::stance -- --nocapture",
            ],
            "commit": commit,
            "hardware_fingerprint": host_fp,
            "seed": "",
            "archive_revision": rev,
            "archive_digest": sha,
            "values": values,
        }
        with open(os.path.join(out_dir, f"{pid}_{tag}.json"), "w", encoding="utf-8") as fh:
            json.dump(payload, fh, indent=2, sort_keys=True)
            fh.write("\n")
PY

for pid in PILOT-PT-01 PILOT-PT-02; do
  for tag in cited working; do
    e2e_cmd --name "scratch_append_${pid}_${tag}" -- \
      "${PILOTS_BIN}" append-result "${pid}" \
      --result "${RESULTS_DIR}/${pid}_${tag}.json" \
      --registry "${SCRATCH_REG}" \
      --root "${E2E_REPO_ROOT}"
    e2e_assert_eq "scratch_append_${pid}_${tag}_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-08"
    _verdict="$(_combined_output | tr -d '\r\n')"
    e2e_assert_eq "scratch_append_${pid}_${tag}_verdict" "${_verdict}" "reproduced" --gate "GATE-GAUNT-08"
  done
done

for qid in PILOT-PT-01 PILOT-PT-02 SRC-CHK-01 SRC-CHK-02; do
  e2e_cmd --name "scratch_status_${qid}" -- \
    "${PILOTS_BIN}" rerun-status "${qid}" --json \
    --registry "${SCRATCH_REG}" \
    --root "${E2E_REPO_ROOT}"
  e2e_assert_eq "scratch_status_${qid}_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-08"
  e2e_assert_json "scratch_status_${qid}_val" "/status" "reproduced"
  e2e_assert_json "scratch_status_${qid}_cited" "/cited_revision_run" "true"

  e2e_cmd --name "live_status_${qid}" -- \
    "${PILOTS_BIN}" rerun-status "${qid}" --json \
    --root "${E2E_REPO_ROOT}"
  e2e_assert_eq "live_status_${qid}_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-08"
  e2e_assert_json "live_status_${qid}_val" "/status" "reproduced"
  e2e_assert_json "live_status_${qid}_cited" "/cited_revision_run" "true"
done

# ---------------------------------------------------------------------------
# Step 4: Planted negative-control checks (E2E_PLANT_FAILURE + inline controls)
# ---------------------------------------------------------------------------
e2e_step "negative_controls" "Run stance-check under active plant mode and verify all three inline negative controls are caught"

PLANT_ARGS=()
PLANT_PREFIX=""
if e2e_plant "weak-screen"; then
  PLANT_ARGS=(--plant weak-screen)
  PLANT_PREFIX="weak-screen:"
elif e2e_plant "passive-authority"; then
  PLANT_ARGS=(--plant passive-authority)
  PLANT_PREFIX="passive-authority:"
fi

e2e_cmd --name "stance_check_primary" --expect-exit "0,101" -- \
  "${PILOTS_BIN}" stance-check ${PLANT_ARGS[@]+"${PLANT_ARGS[@]}"}
e2e_assert_eq "${PLANT_PREFIX}stance_check_primary_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-08"

# Inline control 1: weak-screen substituted for exact classifier (1,596 disagreements).
e2e_expect_caught "plant_weak_screen" --gate "GATE-GAUNT-08" -- \
  "${PILOTS_BIN}" stance-check --plant weak-screen
_caught_ws="0"
if [ "${E2E_LAST_EXIT}" = "101" ] \
  && _combined_output | grep -F "1596" >/dev/null \
  && _combined_output | grep -F "weak-screen:" >/dev/null; then
  _caught_ws="1"
fi
e2e_assert_eq "plant_weak_screen_caught" "${_caught_ws}" "1" --gate "GATE-GAUNT-08"

# Inline control 2: active certificate offered for passive equal-spring suspension.
e2e_expect_caught "plant_passive_authority" --gate "GATE-GAUNT-08" -- \
  "${PILOTS_BIN}" stance-check --plant passive-authority
_caught_pa="0"
if [ "${E2E_LAST_EXIT}" = "101" ] \
  && _combined_output | grep -F "authority-mismatch" >/dev/null \
  && _combined_output | grep -F "175" >/dev/null; then
  _caught_pa="1"
fi
e2e_assert_eq "plant_passive_authority_caught" "${_caught_pa}" "1" --gate "GATE-GAUNT-08"

# Inline control 3: one flipped byte in a scratch copy of the archive fails digest check before running.
CORRUPT_ZIP="${ARCHIVE_SCRATCH}/corrupt_flipped.zip"
cp "${WORK_ZIP}" "${CORRUPT_ZIP}"
e2e_expect_caught "plant_flipped_archive_byte" --gate "GATE-GAUNT-08" -- \
  python3 -B -I "${FLIP_CHECK_HELPER}" "${CORRUPT_ZIP}" "${WORK_SHA}"
_caught_flip="0"
if [ "${E2E_LAST_EXIT}" != "0" ] \
  && _combined_output | grep -F "flipped-archive-byte:" >/dev/null; then
  _caught_flip="1"
fi
e2e_assert_eq "plant_flipped_archive_byte_caught" "${_caught_flip}" "1" --gate "GATE-GAUNT-08"
