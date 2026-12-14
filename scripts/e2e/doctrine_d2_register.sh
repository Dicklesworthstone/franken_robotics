#!/usr/bin/env bash
# e2e: bead=N10a-01 milestone=M0 labels=frob-conformance,gate,gauntlet,m0,registry,solid,spine,test gates=GATE-GAUNT-01 seed=0 timeout_s=600 needs=cpu plants=empty-verb,uncaught-control,verified-class,unlabeled-threshold,foundation-missing-pin
#
# End-to-end verification of the D-2 construction register, contract template,
# reading rules, exit-review template, and G0 receipt writer (N10a-01, GATE-GAUNT-01):
#   1. Run `cargo test -p frob-conformance --test g0_doctrine -- d2 --nocapture` on
#      the clean repository tree twice; record counts (rows, active, pending, failing)
#      and verify identical content hash across both runs and inside the written receipt.
#   2. For each of the five planted defects (NC-0449..NC-0453), copy the register,
#      contracts, and registries into a scratch tree, apply the defect, re-run with
#      FROB_LINT_ROOT pointing at the scratch tree, assert non-zero exit with the
#      expected diagnostic, and assert every planted copy produces a distinct register hash.
#   3. Emit structured NDJSON metrics and summary line with GATE-GAUNT-01.
#
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (AGENTS.md Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

e2e_init "doctrine_d2_register" "N10a-01" "$@"
e2e_gate "GATE-GAUNT-01"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] doctrine_d2_register.sh\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"

CARGO_TEST=(cargo test --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" -p frob-conformance --test g0_doctrine)

_in_workspace() {
  local work_dir="$PWD" status=0
  cd "${E2E_REPO_ROOT}" || return
  "$@" || status=$?
  cd "${work_dir}" || return
  return "${status}"
}

_combined_output() {
  if [ -n "${E2E_LAST_STDOUT:-}" ] && [ -f "${E2E_LAST_STDOUT}" ]; then
    cat "${E2E_LAST_STDOUT}"
  fi
  if [ -n "${E2E_LAST_STDERR:-}" ] && [ -f "${E2E_LAST_STDERR}" ]; then
    cat "${E2E_LAST_STDERR}"
  fi
}

_make_scratch_tree() {
  local label="$1"
  local dst="${E2E_WORK_DIR}/tree_${label}"
  mkdir -p "${dst}/crates/frob-conformance/registry" "${dst}/crates/frob-conformance/tests" \
    "${dst}/crates/frob-core/src" "${dst}/docs/math" "${dst}/docs/delivery/exits" \
    "${dst}/registries" "${dst}/fixtures/gauntlet"
  cp "${E2E_REPO_ROOT}/franken-stack.lock" "${dst}/franken-stack.lock"
  if [ -f "${E2E_REPO_ROOT}/rust-toolchain.toml" ]; then
    cp "${E2E_REPO_ROOT}/rust-toolchain.toml" "${dst}/rust-toolchain.toml"
  fi
  cp "${E2E_REPO_ROOT}/crates/frob-conformance/registry/constructions.toml" \
    "${dst}/crates/frob-conformance/registry/constructions.toml"
  cp "${E2E_REPO_ROOT}/crates/frob-conformance/registry/controls.toml" \
    "${dst}/crates/frob-conformance/registry/controls.toml"
  cp "${E2E_REPO_ROOT}/crates/frob-conformance/registry/known_answers.toml" \
    "${dst}/crates/frob-conformance/registry/known_answers.toml"
  cp "${E2E_REPO_ROOT}/crates/frob-conformance/tests/g0_doctrine.rs" \
    "${dst}/crates/frob-conformance/tests/g0_doctrine.rs"
  cp -R "${E2E_REPO_ROOT}/crates/frob-core/src/." "${dst}/crates/frob-core/src/"
  cp -R "${E2E_REPO_ROOT}/docs/math/." "${dst}/docs/math/"
  cp "${E2E_REPO_ROOT}/docs/delivery/exits/TEMPLATE.md" "${dst}/docs/delivery/exits/TEMPLATE.md"
  cp "${E2E_REPO_ROOT}/registries/gates.toml" "${dst}/registries/gates.toml"
  cp "${E2E_REPO_ROOT}/registries/verbs.toml" "${dst}/registries/verbs.toml"
  cp "${E2E_REPO_ROOT}/registries/milestones.toml" "${dst}/registries/milestones.toml"
  cp -R "${E2E_REPO_ROOT}/fixtures/gauntlet/." "${dst}/fixtures/gauntlet/"
  printf '%s' "${dst}"
}

_apply_plant_python() {
  local tree="$1"
  local mode="$2"
  python3 - "${tree}" "${mode}" <<'PY'
import pathlib, re, sys

root = pathlib.Path(sys.argv[1])
mode = sys.argv[2]
reg_path = root / "crates/frob-conformance/registry/constructions.toml"
ctrl_path = root / "crates/frob-conformance/registry/controls.toml"
txt = reg_path.read_text(encoding="utf-8")

def patch_row(text, cid, replacements):
    pattern = re.compile(rf'(?ms)(^\[\[construction\]\]\nid = "{re.escape(cid)}".*?)(?=^\[\[construction\]\]|\Z)')
    m = pattern.search(text)
    if not m:
        raise SystemExit(f"construction {cid} not found")
    block = m.group(1)
    for k, v in replacements.items():
        block, n = re.subn(rf'(?m)^{re.escape(k)} = .*$', f'{k} = {v}', block, count=1)
        if n != 1:
            raise SystemExit(f"failed replacing {k} in {cid}")
    return text[:m.start()] + block + text[m.end():]

if mode == "empty-verb":
    ct = ctrl_path.read_text(encoding="utf-8")
    ct = ct.replace(
        'fixture = "fixtures/gauntlet/v0_empty_controls.toml"\n',
        'fixture = "fixtures/gauntlet/v0_empty_controls.toml"\nlast_seen = { caught = true, session = "sess-e2e", date = "2026-12-13" }\n',
        1,
    )
    ctrl_path.write_text(ct, encoding="utf-8")
    txt = patch_row(txt, "C-01", {
        "contract": '"docs/math/TEMPLATE.md"',
        "rust_type": '"frob_core::id::Blake3"',
        "verb": '""',
        "failing_test": '{ test = "frob-conformance::g0_doctrine::d2_register_identity", control = "NC-0001" }',
        "payoff": '{ gate = "GATE-GAUNT-01", measured = "ok", by = "M0" }',
        "statements": '["C-00.S1"]',
        "gates": '["GATE-GAUNT-01"]',
    })
elif mode == "uncaught-control":
    txt = patch_row(txt, "C-01", {
        "contract": '"docs/math/TEMPLATE.md"',
        "rust_type": '"frob_core::id::Blake3"',
        "verb": '"doctor"',
        "failing_test": '{ test = "frob-conformance::g0_doctrine::d2_register_identity", control = "NC-0001" }',
        "payoff": '{ gate = "GATE-GAUNT-01", measured = "ok", by = "M0" }',
        "statements": '["C-00.S1"]',
        "gates": '["GATE-GAUNT-01"]',
    })
elif mode == "verified-class":
    dst = root / "docs/math/C-01.md"
    dst.write_text((root / "fixtures/gauntlet/d2_verified_proof_class.md").read_text(encoding="utf-8"), encoding="utf-8")
    txt = patch_row(txt, "C-01", {
        "contract": '"docs/math/C-01.md"',
        "statements": '["C-01.S1"]',
    })
elif mode == "unlabeled-threshold":
    dst = root / "docs/math/C-02.md"
    dst.write_text((root / "fixtures/gauntlet/d2_unlabeled_threshold.md").read_text(encoding="utf-8"), encoding="utf-8")
    txt = patch_row(txt, "C-02", {
        "contract": '"docs/math/C-02.md"',
        "statements": '["C-01.S1"]',
    })
elif mode == "foundation-missing-pin":
    dst = root / "docs/math/C-03.md"
    dst.write_text((root / "fixtures/gauntlet/d2_foundation_missing_pin.md").read_text(encoding="utf-8"), encoding="utf-8")
    txt = patch_row(txt, "C-03", {
        "contract": '"docs/math/C-03.md"',
        "statements": '["C-01.S1"]',
    })
else:
    raise SystemExit(f"unknown plant mode {mode}")

reg_path.write_text(txt, encoding="utf-8")
PY
}

_extract_summary_fields() {
  python3 - "$1" <<'PY'
import json, re, sys
txt = open(sys.argv[1], "r", encoding="utf-8", errors="replace").read()
m = re.search(
    r"d2_summary:\s+milestone=(\S+)\s+rows=(\d+)\s+active=(\d+)\s+pending=(\d+)\s+inactive=(\d+)\s+failing=(\d+)\s+register_blake3=([0-9a-f]{64})",
    txt,
)
rm = re.search(r"^receipt:\s*(\S+)\s*$", txt, flags=re.M)
if not m:
    print("ERR 0 0 0 0 0 NONE NONE")
else:
    rpath = rm.group(1) if rm else "NONE"
    rhash = "NONE"
    if rpath != "NONE":
        try:
            doc = json.load(open(rpath, "r", encoding="utf-8"))
            rhash = doc["entries"][0]["measured"]["value"]
        except Exception:
            rhash = "READ_ERR"
    print(f"{m.group(1)} {m.group(2)} {m.group(3)} {m.group(4)} {m.group(5)} {m.group(6)} {m.group(7)} {rhash}")
PY
}

# ---------------------------------------------------------------------------
# Step 1: Clean-tree run #1 (or active E2E_PLANT_FAILURE override) and run #2
# ---------------------------------------------------------------------------
e2e_step "clean_d2_run1" "Run g0_doctrine -- d2 on clean tree (run 1)"
RUN_ROOT="${E2E_REPO_ROOT}"
ACTIVE_PLANT=""
for _p in empty-verb uncaught-control verified-class unlabeled-threshold foundation-missing-pin; do
  if e2e_plant "${_p}"; then
    ACTIVE_PLANT="${_p}"
    RUN_ROOT="$(_make_scratch_tree "active_${_p}")"
    _apply_plant_python "${RUN_ROOT}" "${_p}"
    break
  fi
done

RECEIPTS_1="${E2E_WORK_DIR}/receipts_run1"
mkdir -p "${RECEIPTS_1}"
if [ -n "${ACTIVE_PLANT}" ]; then
  _in_workspace e2e_cmd --name clean_d2_run1 --expect-exit "0,101" -- \
    env FROB_LINT_ROOT="${RUN_ROOT}" FROB_MILESTONE="M0" FROB_GAUNTLET_RECEIPTS_DIR="${RECEIPTS_1}" \
    "${CARGO_TEST[@]}" -- d2 --nocapture
else
  _in_workspace e2e_cmd --name clean_d2_run1 -- \
    env FROB_GAUNTLET_RECEIPTS_DIR="${RECEIPTS_1}" \
    "${CARGO_TEST[@]}" -- d2 --nocapture
fi
e2e_assert_eq "clean_d2_run1_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-01"

read -r _ms1 _rows1 _act1 _pend1 _inact1 _fail1 _hash1 _rhash1 < <(_extract_summary_fields "${E2E_LAST_STDOUT}")
e2e_metric "rows" "${_rows1}" "constructions"
e2e_metric "active" "${_act1}" "constructions"
e2e_metric "pending" "${_pend1}" "constructions"
e2e_metric "failing" "${_fail1}" "constructions"
e2e_assert_eq "clean_rows_count" "${_rows1}" "40" --gate "GATE-GAUNT-01"
e2e_assert_eq "clean_failing_zero" "${_fail1}" "0" --gate "GATE-GAUNT-01"
e2e_assert_eq "clean_receipt_hash_matches_stdout" "${_hash1}" "${_rhash1}" --gate "GATE-GAUNT-01"

e2e_step "clean_d2_run2" "Run g0_doctrine -- d2 on unchanged tree (run 2, D0 repeatability)"
RECEIPTS_2="${E2E_WORK_DIR}/receipts_run2"
mkdir -p "${RECEIPTS_2}"
_in_workspace e2e_cmd --name clean_d2_run2 -- \
  env FROB_GAUNTLET_RECEIPTS_DIR="${RECEIPTS_2}" \
  "${CARGO_TEST[@]}" -- d2 --nocapture
e2e_assert_eq "clean_d2_run2_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-01"

read -r _ms2 _rows2 _act2 _pend2 _inact2 _fail2 _hash2 _rhash2 < <(_extract_summary_fields "${E2E_LAST_STDOUT}")
e2e_assert_eq "d0_register_hash_repeatable" "${_hash2}" "${_hash1}" --gate "GATE-GAUNT-01"
e2e_assert_eq "clean_run2_receipt_hash_matches" "${_hash2}" "${_rhash2}" --gate "GATE-GAUNT-01"

HASH_LOG="${E2E_WORK_DIR}/observed_hashes.txt"
printf 'clean %s\n' "${_hash1}" > "${HASH_LOG}"

_run_plant() {
  local plant_name="$1"
  local expected_token="$2"
  local scratch_tree="$3"

  e2e_step "plant_${plant_name}" "Run g0_doctrine on scratch tree with planted defect: ${plant_name}"
  local rdir="${E2E_WORK_DIR}/receipts_${plant_name}"
  mkdir -p "${rdir}"
  _in_workspace e2e_cmd --name "plant_${plant_name}" --expect-exit "1,101" -- \
    env FROB_LINT_ROOT="${scratch_tree}" FROB_MILESTONE="M0" FROB_GAUNTLET_RECEIPTS_DIR="${rdir}" \
    "${CARGO_TEST[@]}" -- d2_committed_register_and_receipt --exact --nocapture

  local nonzero=0
  if [ "${E2E_LAST_EXIT}" -ne 0 ]; then
    nonzero=1
  fi
  e2e_assert_eq "plant_${plant_name}_nonzero" "${nonzero}" "1" --gate "GATE-GAUNT-01"

  local matched=0
  if _combined_output | grep -F -- "${expected_token}" >/dev/null; then
    matched=1
  fi
  e2e_assert_eq "plant_${plant_name}_message" "${matched}" "1" --gate "GATE-GAUNT-01"

  read -r _pms _prows _pact _ppend _pinact _pfail _phash _prhash < <(_extract_summary_fields "${E2E_LAST_STDOUT}")
  e2e_assert_eq "plant_${plant_name}_receipt_hash_matches" "${_phash}" "${_prhash}" --gate "GATE-GAUNT-01"
  printf '%s %s\n' "${plant_name}" "${_phash}" >> "${HASH_LOG}"
}

# ---------------------------------------------------------------------------
# Step 2: Five planted defects (NC-0449..NC-0453)
# ---------------------------------------------------------------------------
T_A="$(_make_scratch_tree "empty_verb")"
_apply_plant_python "${T_A}" "empty-verb"
_run_plant "empty_verb" "missing-verb" "${T_A}"

T_B="$(_make_scratch_tree "uncaught_control")"
_apply_plant_python "${T_B}" "uncaught-control"
_run_plant "uncaught_control" "uncaught-control" "${T_B}"

T_C="$(_make_scratch_tree "verified_class")"
_apply_plant_python "${T_C}" "verified-class"
_run_plant "verified_class" "forbidden-verified-word" "${T_C}"

T_D="$(_make_scratch_tree "unlabeled_threshold")"
_apply_plant_python "${T_D}" "unlabeled-threshold"
_run_plant "unlabeled_threshold" "unlabeled-threshold" "${T_D}"

T_E="$(_make_scratch_tree "foundation_missing_pin")"
_apply_plant_python "${T_E}" "foundation-missing-pin"
_run_plant "foundation_missing_pin" "foundation-missing-pin" "${T_E}"

# ---------------------------------------------------------------------------
# Step 3: Assert every planted copy printed a distinct content hash
# ---------------------------------------------------------------------------
e2e_step "distinct_content_hashes" "Verify all 6 register content hashes (clean + 5 plants) are mutually distinct"
_unique_hashes="$(python3 - "${HASH_LOG}" <<'PY'
import sys
rows = [ln.split() for ln in open(sys.argv[1], "r", encoding="utf-8") if ln.strip()]
hashes = [h for _, h in rows if h not in ("NONE", "READ_ERR")]
print(len(set(hashes)))
PY
)"
e2e_assert_eq "distinct_register_hashes_count" "${_unique_hashes}" "6" --gate "GATE-GAUNT-01"
