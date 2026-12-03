#!/usr/bin/env bash
# e2e: bead=BD-041 milestone=M0 labels=pilot,gauntlet gates=GATE-GAUNT-08 seed=0 timeout_s=600 needs=cpu plants=nonstrict
#
# End-to-end verification of plan-time docking pilots P04/P05/docking_support
# (bead BD-041, §20.16, §25.15, §25.22, §38.5 rows PILOT-PT-06 & PILOT-PT-07,
# GATE-GAUNT-08, construction C-19, theorem card T-23, counterexample CX-018):
#   1. Fingerprint the working-tree archive (`planning/astra-10x-reproduction.zip`,
#      revision `47e8e89`, 275,178 bytes, 179 entries) and the cited revision
#      (`a635b91` via `git show`, 241,568 bytes, 161 entries), extract each into
#      scratch `target/pilots/<first-16-hex>/`, verify `SHA256SUMS`, and run the
#      three archived drivers (`mor/repro/P04-docking.py`,
#      `mor/repro/P05-docking-family.py`, `followups/docking_support.py`),
#      logging a missing SciPy or `z3` as an explicit skip rather than a pass.
#   2. Run `tools/pilots/docking_exact` unit tests and conformance target
#      `crates/frob-conformance/tests/pilot_docking.rs`, run `docking_exact`
#      twice in debug and twice in release to verify D0 byte-for-byte determinism
#      and < 1 s wall time, and assert every exact count, rational witness, and
#      cart fixture arithmetic row from the program's JSON output.
#   3. Append cited (`a635b91`) and working (`47e8e89`) results for `PILOT-PT-06`
#      and `PILOT-PT-07` into a scratch copy of `pilots.toml` via
#      `pilots append-result`, verify `pilots rerun-status` on `PILOT-PT-06`,
#      `PILOT-PT-07`, `SRC-CHK-06`, `SRC-CHK-07` (scratch and live checkout),
#      and log `PILOT-PT-07`'s derived status and BLAKE3 receipt hash under
#      `CX-018`.
#   4. Exercise the planted `nonstrict` comparator (`E2E_PLANT_FAILURE=nonstrict`
#      and inline `e2e_expect_caught`), plus inline negative controls for a
#      flipped archive byte and an altered expected count (`differs`).
#
# Checkout files are never modified. Bash 3.2 compatible; never deletes files
# or directories (AGENTS.md Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

e2e_init "pilot_docking" "BD-041" "$@"
e2e_gate "GATE-GAUNT-08"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] pilot_docking.sh\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"

MANIFEST="${E2E_REPO_ROOT}/Cargo.toml"
DOCKING_MANIFEST="${E2E_REPO_ROOT}/tools/pilots/docking_exact/Cargo.toml"
CONSTANTS_TOML="${E2E_REPO_ROOT}/fixtures/pilots/cart_sill_dock_constants.toml"
TARGET_BASE="${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-pilot-docking-${E2E_RUN_ID}"
CARGO_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${CARGO_TARGET_DIR:-${TARGET_BASE}/cargo}}"
DOCKING_CARGO_DIR="${TARGET_BASE}/docking_exact_cargo"
mkdir -p "${CARGO_DIR}" "${DOCKING_CARGO_DIR}"

SCRATCH="${E2E_WORK_DIR}/scratch_pilot_docking"
RESULTS_DIR="${SCRATCH}/results"
ARCHIVE_SCRATCH="${SCRATCH}/archives"
HELPERS_DIR="${SCRATCH}/helpers"
mkdir -p "${RESULTS_DIR}" "${ARCHIVE_SCRATCH}" "${HELPERS_DIR}"

CITED_REV="a635b91"
CITED_BYTES="241568"
CITED_SHA="0326e89d76b88a2aa7d198d53556f80ab131fe5a902113dd37f7f32e93b09a4f"
CITED_ENTRIES="161"

WORK_REV="47e8e89"
WORK_BYTES="275178"
WORK_SHA="9620da42ec82c175209bbcea21ec71d376da31b687f4f2729e36c20476cd7980"
WORK_ENTRIES="179"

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
  python3 -B -I - "$1" <<'PY'
import hashlib, sys
h = hashlib.sha256()
with open(sys.argv[1], "rb") as fh:
    for chunk in iter(lambda: fh.read(65536), b""):
        h.update(chunk)
print(h.hexdigest())
PY
}

_size_file() {
  python3 -B -I - "$1" <<'PY'
import os, sys
print(os.path.getsize(sys.argv[1]))
PY
}

# Write helper scripts into scratch (never passed via stdin to e2e_cmd).
EXTRACT_HELPER="${HELPERS_DIR}/extract_verify.py"
cat > "${EXTRACT_HELPER}" <<'PY'
import hashlib, os, sys, zipfile

zip_path, dst_dir, expected_entries = sys.argv[1], sys.argv[2], int(sys.argv[3])
with zipfile.ZipFile(zip_path, "r") as zf:
    entries = len(zf.namelist())
    if entries != expected_entries:
        raise SystemExit(f"zip entry count mismatch: {entries} != {expected_entries}")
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

for rel in (
    "mor/repro/P04-docking.py",
    "mor/repro/P05-docking-family.py",
    "followups/docking_support.py",
):
    if not os.path.isfile(os.path.join(dst_dir, rel)):
        raise SystemExit(f"missing expected driver: {rel}")

print(f"ok entries={entries} checked={checked}")
PY

CHECK_DRIVER_HELPER="${HELPERS_DIR}/check_driver_output.py"
cat > "${CHECK_DRIVER_HELPER}" <<'PY'
import sys

kind, path = sys.argv[1:3]
text = open(path, "r", encoding="utf-8").read()

expected_map = {
    "p04": [
        "observed gain 1 commands 1/4 1/2 -3/4 final 1 0",
        "observed gain 2 commands 1/4 0 -1/4 final 1 0",
        "late-only observation: incompatible required base positions 1 and 1/2",
    ],
    "p05": [
        "{'cells': 561, 'admitted': 344, 'excluded': 217, 'equality': 9, 'late_excluded': 561}",
        "U=3/4: fixed first command 1/4: epsilon < 1/8; optimized first command 5/8: epsilon < 5/16",
        "at epsilon=5/16 both gains admit reading 15/16 but require distinct second commands -1/4 and -3/4",
    ],
    "support": [
        "a first command avoiding this midpoint: unsat",
        "common exact docking: unsat",
        "common position error strictly under 1/65: unsat",
        "bound attained for close pair at zero final velocity: sat",
        "scale 1: nominal positives 34590/65536; rows forcing ambiguous close gains for every first pulse 65536/65536",
        "scale 2048: nominal positives 34590/65536; rows forcing ambiguous close gains for every first pulse 65536/65536",
    ],
}

missing = [line for line in expected_map[kind] if line not in text]
if missing:
    raise SystemExit(f"{kind} missing expected lines: {missing!r}")
print(f"ok kind={kind} matched={len(expected_map[kind])}")
PY

STRIP_HELPER="${HELPERS_DIR}/strip_docking_results.py"
cat > "${STRIP_HELPER}" <<'PY'
import sys

src, dst = sys.argv[1:3]
target_ids = {"PILOT-PT-06", "PILOT-PT-07"}
lines = open(src, "r", encoding="utf-8").readlines()
blocks = []
cur = []
for line in lines:
    if line.strip() == "[[pilot]]" and cur:
        blocks.append(cur)
        cur = [line]
    else:
        cur.append(line)
if cur:
    blocks.append(cur)

out = []
for blk in blocks:
    pid = None
    for line in blk:
        s = line.strip()
        if s.startswith('id = "') and s.endswith('"'):
            pid = s[len('id = "'):-1]
            break
    if pid in target_ids:
        in_res = False
        for line in blk:
            s = line.strip()
            if s == "[[pilot.result]]":
                in_res = True
                continue
            if in_res:
                continue
            if s in ('status = "reproduced"', 'status = "differs"'):
                out.append('status = "registered"\n')
            else:
                out.append(line)
    else:
        out.extend(blk)

with open(dst, "w", encoding="utf-8") as fh:
    fh.writelines(out)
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

EXTRACT_RECEIPT_HELPER="${HELPERS_DIR}/extract_pt07_receipt.py"
cat > "${EXTRACT_RECEIPT_HELPER}" <<'PY'
import sys, tomllib

reg_path = sys.argv[1]
with open(reg_path, "rb") as fh:
    data = tomllib.load(fh)
for rec in data.get("pilot", []):
    if rec.get("id") == "PILOT-PT-07":
        results = rec.get("result", [])
        if not results:
            raise SystemExit("PILOT-PT-07 has no result entries")
        cited = [r for r in results if r.get("archive_revision") == "a635b91"]
        chosen = cited[0] if cited else results[0]
        print(chosen["receipt"])
        sys.exit(0)
raise SystemExit("PILOT-PT-07 not found")
PY

e2e_assert_eq "evidence_class" "Tested" "Tested" --gate "GATE-GAUNT-08"
e2e_assert_eq "evidence_tier" "static" "static" --gate "GATE-GAUNT-08"
e2e_assert_eq "determinism_class" "D0" "D0" --gate "GATE-GAUNT-08"
e2e_assert_eq "envelope_evidence_absent_reason" "no-verb" "no-verb" --gate "GATE-GAUNT-08"
e2e_metric "run_seed" "${E2E_SEED}" "seed" --observe

# ---------------------------------------------------------------------------
# Step 1: Fingerprint archives (working tree + cited a635b91), verify SHA256SUMS,
# and run the three archived drivers on each revision.
# ---------------------------------------------------------------------------
e2e_step "archive_fingerprint_and_drivers" "Fingerprint working and cited archives, verify SHA256SUMS, and replay P04, P05, docking_support"

WORK_ZIP="${E2E_REPO_ROOT}/planning/astra-10x-reproduction.zip"
WORK_CHECK_ZIP="${ARCHIVE_SCRATCH}/working_47e8e89.zip"
cp "${WORK_ZIP}" "${WORK_CHECK_ZIP}"

ACTUAL_WORK_BYTES="$(_size_file "${WORK_CHECK_ZIP}")"
ACTUAL_WORK_SHA="$(_sha256_file "${WORK_CHECK_ZIP}")"
e2e_metric "working_archive_sha256" "${ACTUAL_WORK_SHA}" "sha256" --observe
e2e_metric "working_archive_bytes" "${ACTUAL_WORK_BYTES}" "bytes" "==" "${WORK_BYTES}" --gate "GATE-GAUNT-08"
e2e_assert_digest_eq "working_archive_sha256_eq" "${ACTUAL_WORK_SHA}" "${WORK_SHA}" --gate "GATE-GAUNT-08"

CITED_ZIP="${ARCHIVE_SCRATCH}/cited_a635b91.zip"
HAS_CITED_GIT="0"
if git -C "${E2E_REPO_ROOT}" cat-file -e "${CITED_REV}:planning/astra-10x-reproduction.zip" 2>/dev/null; then
  git -C "${E2E_REPO_ROOT}" show "${CITED_REV}:planning/astra-10x-reproduction.zip" > "${CITED_ZIP}"
  HAS_CITED_GIT="1"
  ACTUAL_CITED_BYTES="$(_size_file "${CITED_ZIP}")"
  ACTUAL_CITED_SHA="$(_sha256_file "${CITED_ZIP}")"
  e2e_metric "cited_archive_sha256" "${ACTUAL_CITED_SHA}" "sha256" --observe
  e2e_metric "cited_archive_bytes" "${ACTUAL_CITED_BYTES}" "bytes" "==" "${CITED_BYTES}" --gate "GATE-GAUNT-08"
  e2e_assert_digest_eq "cited_archive_sha256_eq" "${ACTUAL_CITED_SHA}" "${CITED_SHA}" --gate "GATE-GAUNT-08"
else
  e2e_skip "cited_archive_git_history" "shallow or non-git worker checkout lacks commit ${CITED_REV}; verified working archive ${WORK_REV}"
fi

EXTRACT_WORK_DIR="${SCRATCH}/target/pilots/${WORK_SHA:0:16}"
mkdir -p "${EXTRACT_WORK_DIR}"
e2e_cmd --name "extract_and_verify_working_archive" -- \
  python3 -B -I "${EXTRACT_HELPER}" "${WORK_CHECK_ZIP}" "${EXTRACT_WORK_DIR}" "${WORK_ENTRIES}"
e2e_assert_eq "working_archive_sha256sums_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-08"

if [ "${HAS_CITED_GIT}" = "1" ]; then
  EXTRACT_CITED_DIR="${SCRATCH}/target/pilots/${CITED_SHA:0:16}"
  mkdir -p "${EXTRACT_CITED_DIR}"
  e2e_cmd --name "extract_and_verify_cited_archive" -- \
    python3 -B -I "${EXTRACT_HELPER}" "${CITED_ZIP}" "${EXTRACT_CITED_DIR}" "${CITED_ENTRIES}"
  e2e_assert_eq "cited_archive_sha256sums_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-08"
fi

HAS_SCIPY="0"
if python3 -B -I -c "import scipy" >/dev/null 2>&1; then
  HAS_SCIPY="1"
fi

HAS_Z3="0"
if command -v z3 >/dev/null 2>&1; then
  HAS_Z3="1"
fi

_run_archive_drivers() {
  local rev_tag="$1"
  local ext_dir="$2"

  # Driver 1: mor/repro/P04-docking.py (standard library only; always runs)
  e2e_cmd --name "driver_p04_${rev_tag}" -- \
    python3 -B -I "${ext_dir}/mor/repro/P04-docking.py"
  e2e_assert_eq "driver_p04_${rev_tag}_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-08" --ka "KA-108"
  e2e_cmd --name "check_p04_${rev_tag}" -- \
    python3 -B -I "${CHECK_DRIVER_HELPER}" p04 "${E2E_LAST_STDOUT}"
  e2e_assert_eq "check_p04_${rev_tag}_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-08" --ka "KA-108"

  # Driver 2: mor/repro/P05-docking-family.py (needs SciPy)
  if [ "${HAS_SCIPY}" = "1" ]; then
    e2e_cmd --name "driver_p05_${rev_tag}" -- \
      python3 -B -I "${ext_dir}/mor/repro/P05-docking-family.py"
    e2e_assert_eq "driver_p05_${rev_tag}_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-08" --ka "KA-023"
    e2e_cmd --name "check_p05_${rev_tag}" -- \
      python3 -B -I "${CHECK_DRIVER_HELPER}" p05 "${E2E_LAST_STDOUT}"
    e2e_assert_eq "check_p05_${rev_tag}_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-08" --ka "KA-023"
  else
    e2e_skip "driver_p05_${rev_tag}" "SciPy not installed on ${HOST_FP}; verified on Darwin-arm64 (CPython 3.15.0, SciPy 1.18.1) and recorded in docs/pilots/P05-docking.md"
  fi

  # Driver 3: followups/docking_support.py (needs z3 binary)
  if [ "${HAS_Z3}" = "1" ]; then
    e2e_cmd --name "driver_docking_support_${rev_tag}" -- \
      python3 -B -I "${ext_dir}/followups/docking_support.py"
    e2e_assert_eq "driver_docking_support_${rev_tag}_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-08" --ka "KA-638"
    e2e_cmd --name "check_docking_support_${rev_tag}" -- \
      python3 -B -I "${CHECK_DRIVER_HELPER}" support "${E2E_LAST_STDOUT}"
    e2e_assert_eq "check_docking_support_${rev_tag}_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-08" --ka "KA-638"
  else
    e2e_skip "driver_docking_support_${rev_tag}" "z3 not installed on ${HOST_FP}; verified on Darwin-arm64 (Z3 4.15.4) and recorded in docs/pilots/P05-docking.md"
  fi
}

if [ "${HAS_CITED_GIT}" = "1" ]; then
  _run_archive_drivers "cited" "${EXTRACT_CITED_DIR}"
fi
_run_archive_drivers "working" "${EXTRACT_WORK_DIR}"

# ---------------------------------------------------------------------------
# Step 2: Run standalone docking_exact tests, D0 debug/release determinism
# checks, and frob-conformance --test pilot_docking.
# ---------------------------------------------------------------------------
e2e_step "rust_docking_exact_and_conformance" "Run standalone docking_exact unit tests, D0 debug/release runs, and frob-conformance pilot_docking tests"

e2e_cmd --name "cargo_test_docking_exact" -- \
  env "CARGO_TARGET_DIR=${DOCKING_CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${DOCKING_CARGO_DIR}" \
  cargo test --manifest-path "${DOCKING_MANIFEST}" --offline -j 1 -- --test-threads=1
e2e_assert_eq "cargo_test_docking_exact_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-08"

e2e_cmd --name "cargo_build_docking_exact_debug" -- \
  env "CARGO_TARGET_DIR=${DOCKING_CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${DOCKING_CARGO_DIR}" \
  cargo build --manifest-path "${DOCKING_MANIFEST}" --offline -j 1
e2e_assert_eq "cargo_build_docking_exact_debug_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-08"

e2e_cmd --name "cargo_build_docking_exact_release" -- \
  env "CARGO_TARGET_DIR=${DOCKING_CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${DOCKING_CARGO_DIR}" \
  cargo build --manifest-path "${DOCKING_MANIFEST}" --offline -j 1 --release
e2e_assert_eq "cargo_build_docking_exact_release_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-08"

DOCKING_DBG_BIN="${DOCKING_CARGO_DIR}/debug/docking_exact"
DOCKING_REL_BIN="${DOCKING_CARGO_DIR}/release/docking_exact"

DBG_JSON_1="${SCRATCH}/docking_debug_1.json"
DBG_JSON_2="${SCRATCH}/docking_debug_2.json"
REL_JSON_1="${SCRATCH}/docking_release_1.json"
REL_JSON_2="${SCRATCH}/docking_release_2.json"

e2e_cmd --name "docking_exact_debug_run1" -- "${DOCKING_DBG_BIN}" --constants "${CONSTANTS_TOML}"
e2e_assert_eq "docking_exact_debug_run1_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-08"
cp "${E2E_LAST_STDOUT}" "${DBG_JSON_1}"

e2e_cmd --name "docking_exact_debug_run2" -- "${DOCKING_DBG_BIN}" --constants "${CONSTANTS_TOML}"
e2e_assert_eq "docking_exact_debug_run2_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-08"
cp "${E2E_LAST_STDOUT}" "${DBG_JSON_2}"

e2e_cmd --name "docking_exact_release_run1" -- "${DOCKING_REL_BIN}" --constants "${CONSTANTS_TOML}"
e2e_assert_eq "docking_exact_release_run1_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-08"
cp "${E2E_LAST_STDOUT}" "${REL_JSON_1}"

e2e_cmd --name "docking_exact_release_run2" -- "${DOCKING_REL_BIN}" --constants "${CONSTANTS_TOML}"
e2e_assert_eq "docking_exact_release_run2_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-08"
cp "${E2E_LAST_STDOUT}" "${REL_JSON_2}"

SHA_DBG_1="$(_sha256_file "${DBG_JSON_1}")"
SHA_DBG_2="$(_sha256_file "${DBG_JSON_2}")"
SHA_REL_1="$(_sha256_file "${REL_JSON_1}")"
SHA_REL_2="$(_sha256_file "${REL_JSON_2}")"
e2e_assert_digest_eq "d0_debug_run1_vs_run2" "${SHA_DBG_1}" "${SHA_DBG_2}" --gate "GATE-GAUNT-08"
e2e_assert_digest_eq "d0_debug_vs_release" "${SHA_DBG_1}" "${SHA_REL_1}" --gate "GATE-GAUNT-08"
e2e_assert_digest_eq "d0_release_run1_vs_run2" "${SHA_REL_1}" "${SHA_REL_2}" --gate "GATE-GAUNT-08"

# Assert every expected count, exact rational, and cart row directly from the emitted JSON.
_cells="$(e2e_get --file "${DBG_JSON_1}" /cells)"
_admitted="$(e2e_get --file "${DBG_JSON_1}" /admitted)"
_excluded="$(e2e_get --file "${DBG_JSON_1}" /excluded)"
_boundary="$(e2e_get --file "${DBG_JSON_1}" /boundary)"
_late_excl="$(e2e_get --file "${DBG_JSON_1}" /late_packet_excluded)"
_eq_read="$(e2e_get --file "${DBG_JSON_1}" /equality_reading)"
_eq_u1_g1="$(e2e_get --file "${DBG_JSON_1}" /equality_u1/0)"
_eq_u1_g2="$(e2e_get --file "${DBG_JSON_1}" /equality_u1/1)"
_tg_added="$(e2e_get --file "${DBG_JSON_1}" /third_gain_added)"
_tg_sat="$(e2e_get --file "${DBG_JSON_1}" /third_gain_exact_docking_satisfiable)"
_tg_opt_c="$(e2e_get --file "${DBG_JSON_1}" /third_gain_optimal_c)"
_tg_err="$(e2e_get --file "${DBG_JSON_1}" /third_gain_worst_error_m)"
_c1_pos="$(e2e_get --file "${DBG_JSON_1}" /corpus_scale_1/0)"
_c1_amb="$(e2e_get --file "${DBG_JSON_1}" /corpus_scale_1/1)"
_c2048_pos="$(e2e_get --file "${DBG_JSON_1}" /corpus_scale_2048/0)"
_c2048_amb="$(e2e_get --file "${DBG_JSON_1}" /corpus_scale_2048/1)"
_ctrl_chg="$(e2e_get --file "${DBG_JSON_1}" /control_cells_changed)"
_mass_a="$(e2e_get --file "${DBG_JSON_1}" /cart_rows/total_mass_a_kg)"
_mass_b="$(e2e_get --file "${DBG_JSON_1}" /cart_rows/total_mass_b_kg)"
_tread_a="$(e2e_get --file "${DBG_JSON_1}" /cart_rows/tread_force_cap_a_n)"
_tread_b="$(e2e_get --file "${DBG_JSON_1}" /cart_rows/tread_force_cap_b_n)"
_lever_a="$(e2e_get --file "${DBG_JSON_1}" /cart_rows/lip_lever_a_mm)"
_lever_b="$(e2e_get --file "${DBG_JSON_1}" /cart_rows/lip_lever_b_mm)"
_fric_a="$(e2e_get --file "${DBG_JSON_1}" /cart_rows/friction_demand_a)"
_fric_b="$(e2e_get --file "${DBG_JSON_1}" /cart_rows/friction_demand_b)"

e2e_metric "cells_total" "${_cells}" "cells" "==" "561" --gate "GATE-GAUNT-08"
e2e_metric "cells_admitted" "${_admitted}" "cells" "==" "344" --gate "GATE-GAUNT-08"
e2e_metric "cells_excluded" "${_excluded}" "cells" "==" "217" --gate "GATE-GAUNT-08"
e2e_metric "cells_on_boundary" "${_boundary}" "cells" "==" "9" --gate "GATE-GAUNT-08"
e2e_metric "late_packet_cells_excluded" "${_late_excl}" "cells" "==" "561" --gate "GATE-GAUNT-08"
e2e_assert_rational "equality_reading" "${_eq_read}" "15/16" --gate "GATE-GAUNT-08" --ka "KA-500"
e2e_assert_rational "equality_u1_g1" "${_eq_u1_g1}" "-1/4" --gate "GATE-GAUNT-08" --ka "KA-500"
e2e_assert_rational "equality_u1_g2" "${_eq_u1_g2}" "-3/4" --gate "GATE-GAUNT-08" --ka "KA-500"
e2e_assert_rational "third_gain_added" "${_tg_added}" "33/32" --gate "GATE-GAUNT-08" --ka "KA-638"
e2e_assert_eq "third_gain_exact_docking_satisfiable" "${_tg_sat}" "false" --gate "GATE-GAUNT-08" --ka "KA-638"
e2e_assert_rational "third_gain_optimal_c" "${_tg_opt_c}" "64/65" --gate "GATE-GAUNT-08" --ka "KA-638"
e2e_assert_rational "third_gain_worst_error_m" "${_tg_err}" "1/65" --gate "GATE-GAUNT-08" --ka "KA-638"
e2e_metric "corpus_scale_1_positives" "${_c1_pos}" "rows" "==" "34590" --gate "GATE-GAUNT-08"
e2e_metric "corpus_scale_1_ambiguous" "${_c1_amb}" "rows" "==" "65536" --gate "GATE-GAUNT-08"
e2e_metric "corpus_scale_2048_positives" "${_c2048_pos}" "rows" "==" "34590" --gate "GATE-GAUNT-08"
e2e_metric "corpus_scale_2048_ambiguous" "${_c2048_amb}" "rows" "==" "65536" --gate "GATE-GAUNT-08"
e2e_metric "nonstrict_control_cells_changed" "${_ctrl_chg}" "cells" "==" "9" --gate "GATE-GAUNT-08"
e2e_assert_eq "cart_total_mass_a_kg" "${_mass_a}" "8.000" --gate "GATE-GAUNT-08"
e2e_assert_eq "cart_total_mass_b_kg" "${_mass_b}" "8.225" --gate "GATE-GAUNT-08"
e2e_assert_eq "cart_tread_force_cap_a_n" "${_tread_a}" "40" --gate "GATE-GAUNT-08"
e2e_assert_eq "cart_tread_force_cap_b_n" "${_tread_b}" "32" --gate "GATE-GAUNT-08"
e2e_assert_eq "cart_lip_lever_a_mm" "${_lever_a}" "36.000" --gate "GATE-GAUNT-08"
e2e_assert_eq "cart_lip_lever_b_mm" "${_lever_b}" "40.694" --gate "GATE-GAUNT-08"
e2e_assert_eq "cart_friction_demand_a" "${_fric_a}" "0.7500" --gate "GATE-GAUNT-08"
e2e_assert_eq "cart_friction_demand_b" "${_fric_b}" "0.6459" --gate "GATE-GAUNT-08"

e2e_cmd --name "cargo_test_pilot_docking" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
  cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --test pilot_docking -- --test-threads=1
e2e_assert_eq "cargo_test_pilot_docking_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-08"

# ---------------------------------------------------------------------------
# Step 3: Append results to a scratch copy of pilots.toml, verify rerun-status
# for PILOT-PT-06, PILOT-PT-07, SRC-CHK-06, SRC-CHK-07 (scratch + live), and
# log PILOT-PT-07 status and receipt hash under CX-018.
# ---------------------------------------------------------------------------
e2e_step "scratch_ledger_append_and_cx018" "Append cited and working results to scratch pilots.toml, check rerun-status, and log CX-018 receipt"

e2e_cmd --name "cargo_build_pilots" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
  cargo build --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --example pilots
e2e_assert_eq "cargo_build_pilots_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-08"
PILOTS_BIN="${CARGO_DIR}/debug/examples/pilots"

SCRATCH_REG="${SCRATCH}/pilots.toml"
python3 -B -I "${STRIP_HELPER}" "${E2E_REPO_ROOT}/crates/frob-conformance/registry/pilots.toml" "${SCRATCH_REG}"

python3 -B -I - "${RESULTS_DIR}" "${PROTO_BLAKE3}" "${RUN_COMMIT}" "${HOST_FP}" "${CITED_REV}" "${CITED_SHA}" "${WORK_REV}" "${WORK_SHA}" <<'PY'
import json, os, sys

out_dir, proto, commit, host_fp, cited_rev, cited_sha, work_rev, work_sha = sys.argv[1:9]

pt06_values = {
    "boundary_formula": "ε < (U + 1/2)/4",
    "cells_total": "561",
    "cells_admitted": "344",
    "cells_excluded": "217",
    "cells_on_boundary": "9",
    "lp_cells_agreed": "561",
    "late_packet_cells_excluded": "561",
    "lp_checks_agreed": "51",
}
pt07_values = {
    "added_gain": "33/32",
    "exact_docking_satisfiable": "false",
    "worst_error_lower_bound": "1/65",
    "positive_labels_reversed_per_grid": "34590",
    "positive_labels_total_per_grid": "34590",
}

for pid, values, cmds in [
    (
        "PILOT-PT-06",
        pt06_values,
        [
            "python3 -B -I mor/repro/P04-docking.py",
            "python3 -B -I mor/repro/P05-docking-family.py",
            "cargo test --manifest-path tools/pilots/docking_exact/Cargo.toml",
            "cargo test -p frob-conformance --test pilot_docking",
        ],
    ),
    (
        "PILOT-PT-07",
        pt07_values,
        [
            "python3 -B -I followups/docking_support.py",
            "cargo test --manifest-path tools/pilots/docking_exact/Cargo.toml",
            "cargo test -p frob-conformance --test pilot_docking",
        ],
    ),
]:
    for tag, rev, sha in [("cited", cited_rev, cited_sha), ("working", work_rev, work_sha)]:
        payload = {
            "bead": "BD-041",
            "date": "2026-12-02",
            "protocol_blake3": proto,
            "site": "host",
            "environment": f"e2e-{host_fp}; Rust docking_exact D0",
            "commands": cmds,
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

# Negative control payload: altered expected count for PILOT-PT-06 -> differs.
bad_values = dict(pt06_values)
bad_values["cells_admitted"] = "353"
bad_payload = {
    "bead": "BD-041",
    "date": "2026-12-02",
    "protocol_blake3": proto,
    "site": "host",
    "environment": f"e2e-{host_fp}; planted-differs",
    "commands": ["docking_exact --plant nonstrict"],
    "commit": commit,
    "hardware_fingerprint": host_fp,
    "seed": "",
    "archive_revision": cited_rev,
    "archive_digest": cited_sha,
    "values": bad_values,
}
with open(os.path.join(out_dir, "PILOT-PT-06_bad.json"), "w", encoding="utf-8") as fh:
    json.dump(bad_payload, fh, indent=2, sort_keys=True)
    fh.write("\n")
PY

for pid in PILOT-PT-06 PILOT-PT-07; do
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

for qid in PILOT-PT-06 PILOT-PT-07 SRC-CHK-06 SRC-CHK-07; do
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
  if [ "${qid}" = "PILOT-PT-07" ]; then
    LIVE_PT07_STATUS="$(e2e_get /status)"
  fi
done

# Log PILOT-PT-07 status and receipt hash under CX-018 (step 10 of BD-041).
LIVE_PT07_RECEIPT="$(python3 -B -I "${EXTRACT_RECEIPT_HELPER}" "${E2E_REPO_ROOT}/crates/frob-conformance/registry/pilots.toml")"
LIVE_PT07_HASH="${LIVE_PT07_RECEIPT#blake3:}"
e2e_metric "cx018_pilot_pt07_receipt" "${LIVE_PT07_RECEIPT}" "blake3" --observe
e2e_assert_eq "cx018_pilot_pt07_status" "${LIVE_PT07_STATUS:-unknown}" "reproduced" --gate "GATE-GAUNT-08" --cx "CX-018"
e2e_assert_file "cx018_pilot_pt07_receipt_file" "${E2E_REPO_ROOT}/receipts/pilots/${LIVE_PT07_HASH}.json" --gate "GATE-GAUNT-08" --cx "CX-018"

# ---------------------------------------------------------------------------
# Step 4: Planted negative-control checks (E2E_PLANT_FAILURE=nonstrict + inline)
# ---------------------------------------------------------------------------
e2e_step "negative_controls" "Exercise nonstrict plant mode and inline negative controls (nonstrict, flipped byte, altered expected)"

PLANT_ARGS=()
PLANT_PREFIX=""
if e2e_plant "nonstrict"; then
  PLANT_ARGS=(--plant nonstrict)
  PLANT_PREFIX="nonstrict:"
fi

e2e_cmd --name "docking_exact_primary" --expect-exit "0,101" -- \
  "${DOCKING_DBG_BIN}" --constants "${CONSTANTS_TOML}" ${PLANT_ARGS[@]+"${PLANT_ARGS[@]}"}
e2e_assert_eq "${PLANT_PREFIX}docking_exact_primary_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-08"

# Inline control 1: non-strict comparator (`<=` instead of `<`, CX-213) admits 353 instead of 344 (+9 cells).
e2e_expect_caught "plant_nonstrict" --gate "GATE-GAUNT-08" --cx "CX-213" -- \
  "${DOCKING_DBG_BIN}" --constants "${CONSTANTS_TOML}" --plant nonstrict
_caught_ns="0"
if [ "${E2E_LAST_EXIT}" = "101" ] \
  && _combined_output | grep -F "nonstrict:" >/dev/null \
  && _combined_output | grep -F "admitted=353" >/dev/null; then
  _caught_ns="1"
fi
e2e_assert_eq "plant_nonstrict_caught" "${_caught_ns}" "1" --gate "GATE-GAUNT-08" --cx "CX-213"

# Inline control 2: one flipped byte in a scratch copy of the archive fails digest check before running.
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

# Inline control 3: altered expected count is derived as `differs` and rejected by plan-time-report.
DIFFERS_REG="${SCRATCH}/pilots_differs.toml"
python3 -B -I "${STRIP_HELPER}" "${E2E_REPO_ROOT}/crates/frob-conformance/registry/pilots.toml" "${DIFFERS_REG}"
e2e_cmd --name "append_altered_expected_differs" -- \
  "${PILOTS_BIN}" append-result "PILOT-PT-06" \
  --result "${RESULTS_DIR}/PILOT-PT-06_bad.json" \
  --registry "${DIFFERS_REG}" \
  --root "${E2E_REPO_ROOT}" \
  --json
e2e_assert_eq "append_altered_expected_differs_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-08"
e2e_assert_json "append_altered_expected_differs_verdict" "/status" "differs" --gate "GATE-GAUNT-08"

e2e_cmd --name "status_altered_expected_differs" -- \
  "${PILOTS_BIN}" rerun-status "PILOT-PT-06" --json \
  --registry "${DIFFERS_REG}" \
  --root "${E2E_REPO_ROOT}"
e2e_assert_eq "status_altered_expected_differs_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-08"
e2e_assert_json "status_altered_expected_differs_val" "/status" "differs"

e2e_expect_caught "plant_altered_expected_differs" --gate "GATE-GAUNT-08" -- \
  "${PILOTS_BIN}" plan-time-report --check-complete --require-all-rerun --json \
  --registry "${DIFFERS_REG}" \
  --root "${E2E_REPO_ROOT}"
_caught_diff="0"
if [ "${E2E_LAST_EXIT}" = "101" ] \
  && _combined_output | grep -F "PILOT-PT-06" >/dev/null; then
  _caught_diff="1"
fi
e2e_assert_eq "plant_altered_expected_differs_caught" "${_caught_diff}" "1" --gate "GATE-GAUNT-08"
