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

_in_workspace() {
  local work_dir="$PWD" status=0
  cd "${E2E_REPO_ROOT}" || return
  "$@" || status=$?
  cd "${work_dir}" || return
  return "${status}"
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
  if [ -f "${E2E_REPO_ROOT}/registries/compendium/theorems.toml" ]; then
    mkdir -p "${dst}/registries/compendium"
    cp "${E2E_REPO_ROOT}/registries/compendium/theorems.toml" "${dst}/registries/compendium/"
  fi
  cp -R "${E2E_REPO_ROOT}/fixtures/gauntlet/." "${dst}/fixtures/gauntlet/"
  printf '%s' "${dst}"
}

_apply_plant_python() {
  local tree="$1"
  local mode="$2"
  python3 - "${tree}" "${mode}" <<'PY'
import pathlib, re, sys, tomllib

root = pathlib.Path(sys.argv[1])
mode = sys.argv[2]
reg_path = root / "crates/frob-conformance/registry/constructions.toml"
ctrl_path = root / "crates/frob-conformance/registry/controls.toml"
txt = reg_path.read_text(encoding="utf-8")

def row(text, table, key):
    header = rf"^\[\[{table}\]\]"
    matches = [m for m in re.finditer(rf"(?ms){header}.*?(?={header}|\Z)", text)
               if tomllib.loads(m[0])[table][0]["id"] == key]
    if len(matches) != 1:
        raise SystemExit(f"expected one {table} {key}, found {len(matches)}")
    return matches[0]

plants = {
    "empty-verb": ("NC-0449", "C-01"),
    "uncaught-control": ("NC-0450", "C-01"),
    "verified-class": ("NC-0451", "C-01"),
    "unlabeled-threshold": ("NC-0452", "C-02"),
    "foundation-missing-pin": ("NC-0453", "C-03"),
}
if mode not in plants:
    raise SystemExit(f"unknown plant mode {mode}")
nc, cid = plants[mode]
ct = ctrl_path.read_text(encoding="utf-8")
control = tomllib.loads(row(ct, "control", nc)[0])["control"][0]
fixture = (root / control["fixture"]).resolve()
fixture.relative_to((root / "fixtures/gauntlet").resolve())
target = row(txt, "construction", cid)
if mode in ("empty-verb", "uncaught-control"):
    # Use the same planted row as the G0 runner. Only its cited control's
    # scratch history changes, even if the real registry already has a catch.
    source = fixture.read_text(encoding="utf-8")
    planted, = tomllib.loads(source)["construction"]
    block = row(source, "construction", cid)[0].rstrip() + "\n\n"
    cited = row(ct, "control", planted["failing_test"]["control"])
    history = re.sub(r"(?m)^last_seen\s*=.*\n?", "", cited[0]).rstrip()
    if mode == "empty-verb":
        history += '\nlast_seen = { caught = true, session = "sess-e2e", date = "2026-12-13" }'
    ct = ct[:cited.start()] + history + "\n\n" + ct[cited.end():]
    tomllib.loads(ct)
    ctrl_path.write_text(ct, encoding="utf-8")
else:
    contract = f"docs/math/{cid}.md"
    (root / contract).write_bytes(fixture.read_bytes())
    block = target[0]
    for key, value in (("contract", f'"{contract}"'), ("statements", '["C-01.S1"]')):
        block, n = re.subn(rf"(?m)^{key} = .*$", f"{key} = {value}", block)
        if n != 1:
            raise SystemExit(f"failed replacing {key} in {cid}")

txt = txt[:target.start()] + block + txt[target.end():]
tomllib.loads(txt)
reg_path.write_text(txt, encoding="utf-8")
PY
}

_extract_summary_fields() {
  python3 -B - "$1" "$2" "$3" "${E2E_REPO_ROOT}" <<'PY'
import json, re, sys
from pathlib import Path
stdout, receipts, root, repo = map(Path, sys.argv[1:])
sys.path.insert(0, str(repo / "tools/oracle/design_canon"))
from blake3_ref import hash_hex

txt = stdout.read_text(encoding="utf-8")
summaries = re.findall(
    r"d2_summary: milestone=(M\d+) rows=(\d+) active=(\d+) pending=(\d+) inactive=(\d+) failing=(\d+) register_blake3=([0-9a-f]{64})$",
    txt, flags=re.M,
)
paths = re.findall(r"^receipt: (.+)$", txt, flags=re.M)
if len(summaries) != 1 or len(paths) != 1:
    raise SystemExit(f"expected one D-2 summary and receipt, got {len(summaries)} and {len(paths)}")
summary = summaries[0]
path = Path(paths[0]).resolve()
if path.parent != receipts.resolve():
    raise SystemExit(f"D-2 receipt outside this run: {path}")
raw = path.read_bytes()
if path.name != hash_hex(raw) + ".json":
    raise SystemExit(f"D-2 receipt filename does not match its contents: {path}")
doc = json.loads(raw)
entry, = doc["entries"]
measured = entry["measured"]
if (doc["tier"], doc["filter"], entry["id"], measured["name"]) != (
        "G0", "d2", "doctrine:d2", "constructions_register_blake3"):
    raise SystemExit(f"wrong D-2 measurement: {path}")
if entry["outcome"] != ("pass" if summary[5] == "0" else "fail"):
    raise SystemExit("D-2 receipt outcome disagrees with the failure count")
register = root / "crates/frob-conformance/registry/constructions.toml"
if summary[6] != hash_hex(register.read_bytes()):
    raise SystemExit(f"D-2 summary does not describe {register}")
print(*summary, measured["value"])
PY
}

_has_finding() {
  grep -E "^  FAIL \\[$2\\] $3 \\($4\\): " "$1" >/dev/null
}

# The build-free regression test sources the same plant and receipt helpers.
if [ "${BASH_SOURCE[0]}" != "$0" ]; then
  return 0
fi

e2e_init "doctrine_d2_register" "N10a-01" "$@"
e2e_gate "GATE-GAUNT-01"
if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] doctrine_d2_register.sh\n'
  exit 77
fi
frob_disk_preflight "${E2E_WORK_DIR}" "1"
# Keep the uncaptured summary and receipt lines clear of other tests' output.
CARGO_TEST=(cargo test --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" -p frob-conformance --test g0_doctrine)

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
    "${CARGO_TEST[@]}" -- d2 --nocapture --test-threads=1
else
  _in_workspace e2e_cmd --name clean_d2_run1 -- \
    env FROB_LINT_ROOT="${RUN_ROOT}" FROB_GAUNTLET_RECEIPTS_DIR="${RECEIPTS_1}" \
    "${CARGO_TEST[@]}" -- d2 --nocapture --test-threads=1
fi
e2e_assert_eq "clean_d2_run1_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-01"

read -r _ms1 _rows1 _act1 _pend1 _inact1 _fail1 _hash1 _rhash1 < <(
  _extract_summary_fields "${E2E_LAST_STDOUT}" "${RECEIPTS_1}" "${RUN_ROOT}")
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
  env FROB_LINT_ROOT="${E2E_REPO_ROOT}" FROB_GAUNTLET_RECEIPTS_DIR="${RECEIPTS_2}" \
  "${CARGO_TEST[@]}" -- d2 --nocapture --test-threads=1
e2e_assert_eq "clean_d2_run2_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-01"

read -r _ms2 _rows2 _act2 _pend2 _inact2 _fail2 _hash2 _rhash2 < <(
  _extract_summary_fields "${E2E_LAST_STDOUT}" "${RECEIPTS_2}" "${E2E_REPO_ROOT}")
e2e_assert_eq "clean_run2_failing_zero" "${_fail2}" "0" --gate "GATE-GAUNT-01"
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
  if _has_finding "${E2E_LAST_STDOUT}" "${expected_token}" "$4" "$5"; then
    matched=1
  fi
  e2e_assert_eq "plant_${plant_name}_message" "${matched}" "1" --gate "GATE-GAUNT-01"

  read -r _pms _prows _pact _ppend _pinact _pfail _phash _prhash < <(
    _extract_summary_fields "${E2E_LAST_STDOUT}" "${rdir}" "${scratch_tree}")
  e2e_assert_eq "plant_${plant_name}_rows" "${_prows}" "40" --gate "GATE-GAUNT-01"
  e2e_assert_num "plant_${plant_name}_failing" "${_pfail}" ">" 0 --gate "GATE-GAUNT-01"
  e2e_assert_eq "plant_${plant_name}_receipt_hash_matches" "${_phash}" "${_prhash}" --gate "GATE-GAUNT-01"
  printf '%s %s\n' "${plant_name}" "${_phash}" >> "${HASH_LOG}"
}

# ---------------------------------------------------------------------------
# Step 2: Five planted defects (NC-0449..NC-0453)
# ---------------------------------------------------------------------------
T_A="$(_make_scratch_tree "empty_verb")"
_apply_plant_python "${T_A}" "empty-verb"
_run_plant "empty_verb" "missing-verb" "${T_A}" C-01 verb

T_B="$(_make_scratch_tree "uncaught_control")"
_apply_plant_python "${T_B}" "uncaught-control"
_run_plant "uncaught_control" "uncaught-control" "${T_B}" C-01 'failing_test\.control'

T_C="$(_make_scratch_tree "verified_class")"
_apply_plant_python "${T_C}" "verified-class"
_run_plant "verified_class" "forbidden-verified-word" "${T_C}" C-01 'statements\[C-01\.S1\]'

T_D="$(_make_scratch_tree "unlabeled_threshold")"
_apply_plant_python "${T_D}" "unlabeled-threshold"
_run_plant "unlabeled_threshold" "unlabeled-threshold" "${T_D}" C-02 'threshold:L[0-9]+'

T_E="$(_make_scratch_tree "foundation_missing_pin")"
_apply_plant_python "${T_E}" "foundation-missing-pin"
_run_plant "foundation_missing_pin" "foundation-missing-pin" "${T_E}" C-03 'foundations:L[0-9]+'

# ---------------------------------------------------------------------------
# Step 3: Assert every planted copy printed a distinct content hash
# ---------------------------------------------------------------------------
e2e_step "distinct_content_hashes" "Verify all 6 register content hashes (clean + 5 plants) are mutually distinct"
_unique_hashes="$(python3 - "${HASH_LOG}" <<'PY'
import sys
rows = [ln.split() for ln in open(sys.argv[1], "r", encoding="utf-8") if ln.strip()]
hashes = [h for _, h in rows]
print(len(set(hashes)))
PY
)"
e2e_assert_eq "distinct_register_hashes_count" "${_unique_hashes}" "6" --gate "GATE-GAUNT-01"
