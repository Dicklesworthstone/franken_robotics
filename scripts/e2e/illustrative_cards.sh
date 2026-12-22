#!/usr/bin/env bash
# e2e: bead=N38b-48 milestone=M1 labels=gauntlet,registry gates=GATE-GAUNT-02 seed=0 timeout_s=600 needs=cpu plants=swapped-cards,merged-fixture,same-fixture-mark
#
# End-to-end verification of the two formulas served by two illustrative cards each, kept as
# separate fixture identities (bead N38b-48, ADR-GAUNT-06, Appendix M.37, GATE-GAUNT-02):
#   1. `cards`: run `cargo test -p frob-conformance --test illustrative_cards` on a scratch copy
#      of the registry (mutated under `--plant`) and emit one structured metric per card value.
#   2. `formulas`: run `illustrative_cards -- formula_rows_listed --nocapture`, parse the one
#      JSON line per formula, assert each pair has two distinct `fixture` names and empty
#      `same_as`, verify derivation paths, and record `same_fixture_marks == 14`.
#   3. `plants`: run negative controls via `e2e_expect_caught` for swapped cards (each of the
#      four rows), merged backlash fixture (rejected by printout check), and a same-fixture mark
#      between KA-308 and KA-185 (rejected, count would read 15).
#
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (AGENTS.md rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

e2e_init "illustrative_cards" "N38b-48" "$@"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] illustrative_cards.sh\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"

MANIFEST="${E2E_REPO_ROOT}/Cargo.toml"
TARGET_BASE="${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-illustrative-cards-${E2E_RUN_ID}"
# Reuse a shared target directory when passed by a wrapper lane so plain and plant runs share one build.
CARGO_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${TARGET_BASE}/cargo}"
mkdir -p "${CARGO_DIR}"

SCRATCH="${E2E_WORK_DIR}/scratch_illustrative"
mkdir -p "${SCRATCH}"

PREPARE_PY="${SCRATCH}/prepare_scratch.py"
PARSE_CARDS_PY="${SCRATCH}/parse_cards.py"
VERIFY_FORMULAS_PY="${SCRATCH}/verify_formulas.py"

cat > "${PREPARE_PY}" <<'PY'
import os
import re
import shutil
import sys
from pathlib import Path

repo_root = Path(sys.argv[1])
scratch_root = Path(sys.argv[2])
mode = sys.argv[3]  # clean | swapped-cards | swap-ka302 | swap-ka403 | swap-ka308 | swap-ka185 | merged-fixture | same-fixture-mark

scratch_root.mkdir(parents=True, exist_ok=True)

# Copy mutable registry files and committed printouts into scratch.
for rel in (
    "crates/frob-conformance/registry/known_answers.toml",
    "crates/frob-conformance/registry/allocations.toml",
    "crates/frob-conformance/registry/pilots.toml",
    "docs/gauntlet/known_answers.md",
    "docs/gauntlet/known_answers_coverage.md",
):
    src = repo_root / rel
    if src.is_file():
        dst = scratch_root / rel
        dst.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(src, dst)

# Symlink read-only supporting trees (derivations, receipts, lockfile, seed fixture).
for rel in (
    "franken-stack.lock",
    "docs/derivations",
    "receipts",
    "crates/frob-conformance/tests/fixtures/ka_seed",
):
    src = repo_root / rel
    dst = scratch_root / rel
    if src.exists() and not dst.exists():
        dst.parent.mkdir(parents=True, exist_ok=True)
        os.symlink(src, dst)

ka_path = scratch_root / "crates/frob-conformance/registry/known_answers.toml"
text = ka_path.read_text(encoding="utf-8")


def split_blocks(doc: str):
    parts = re.split(r'(?m)(?=^\[\[ka\]\]\n)', doc)
    header = parts[0]
    blocks = parts[1:]
    return header, blocks


def block_id(blk: str) -> str:
    m = re.search(r'(?m)^id = "([^"]*)"$', blk)
    return m.group(1) if m else ""


def get_field_line(blk: str, field: str) -> str:
    m = re.search(rf'(?m)^{re.escape(field)} = .*$', blk)
    if not m:
        raise SystemExit(f"missing field {field} in block {block_id(blk)}")
    return m.group(0)


def replace_field_line(blk: str, field: str, new_line: str) -> str:
    out, n = re.subn(rf'(?m)^{re.escape(field)} = .*$', new_line, blk, count=1)
    if n != 1:
        raise SystemExit(f"failed replacing field {field} in block {block_id(blk)}")
    return out


header, blocks = split_blocks(text)
idx_by_id = {block_id(b): i for i, b in enumerate(blocks) if block_id(b)}

for req in ("KA-185", "KA-302", "KA-308", "KA-403"):
    if req not in idx_by_id:
        raise SystemExit(f"required row {req} missing from known_answers.toml")

c302 = get_field_line(blocks[idx_by_id["KA-302"]], "constants")
c403 = get_field_line(blocks[idx_by_id["KA-403"]], "constants")
c308 = get_field_line(blocks[idx_by_id["KA-308"]], "constants")
c185 = get_field_line(blocks[idx_by_id["KA-185"]], "constants")

if mode == "clean":
    pass
elif mode == "swapped-cards":
    blocks[idx_by_id["KA-302"]] = replace_field_line(blocks[idx_by_id["KA-302"]], "constants", c403)
    blocks[idx_by_id["KA-403"]] = replace_field_line(blocks[idx_by_id["KA-403"]], "constants", c302)
    blocks[idx_by_id["KA-308"]] = replace_field_line(blocks[idx_by_id["KA-308"]], "constants", c185)
    blocks[idx_by_id["KA-185"]] = replace_field_line(blocks[idx_by_id["KA-185"]], "constants", c308)
elif mode == "swap-ka302":
    blocks[idx_by_id["KA-302"]] = replace_field_line(blocks[idx_by_id["KA-302"]], "constants", c403)
elif mode == "swap-ka403":
    blocks[idx_by_id["KA-403"]] = replace_field_line(blocks[idx_by_id["KA-403"]], "constants", c302)
elif mode == "swap-ka308":
    blocks[idx_by_id["KA-308"]] = replace_field_line(blocks[idx_by_id["KA-308"]], "constants", c185)
elif mode == "swap-ka185":
    blocks[idx_by_id["KA-185"]] = replace_field_line(blocks[idx_by_id["KA-185"]], "constants", c308)
elif mode == "merged-fixture":
    # Merge KA-403 onto KA-302's fixture & constants block, changing KA-403's printed output speed.
    b403 = blocks[idx_by_id["KA-403"]]
    b403 = replace_field_line(b403, "fixture", 'fixture = "backlash-closure/actuator-card"')
    b403 = replace_field_line(b403, "constants", c302)
    b403 = b403.replace("0.083 rad/s (0.0833 rad/s)", "0.577 rad/s (0.5765 rad/s)", 1)
    blocks[idx_by_id["KA-403"]] = b403
elif mode == "same-fixture-mark":
    b308 = blocks[idx_by_id["KA-308"]]
    b308 = replace_field_line(b308, "same_as", 'same_as = "KA-185"')
    blocks[idx_by_id["KA-308"]] = b308
else:
    raise SystemExit(f"unknown scratch mode: {mode}")

ka_path.write_text(header + "".join(blocks), encoding="utf-8")
PY

cat > "${PARSE_CARDS_PY}" <<'PY'
import sys
from pathlib import Path

stdout_path = Path(sys.argv[1])
rows = {}
for line in stdout_path.read_text(encoding="utf-8").splitlines():
    if not line.startswith("CARD_VALUE\t"):
        continue
    parts = line.split("\t")
    if len(parts) != 8:
        continue
    _, ka_id, name, obs, unit, exp, rel_err, tol = parts
    rows[f"{ka_id}:{name}"] = (obs, unit, exp, rel_err, tol)

required = [
    "KA-302:common_speed",
    "KA-302:energy_lost",
    "KA-403:crossing_time",
    "KA-403:output_speed",
    "KA-308:i_crit",
    "KA-185:i_crit",
]
for k in required:
    if k not in rows:
        raise SystemExit(f"missing CARD_VALUE line for {k} in {stdout_path}")
    obs, unit, exp, rel_err, tol = rows[k]
    print(f"{k}\t{obs}\t{unit}\t{exp}\t{rel_err}\t{tol}")
PY

cat > "${VERIFY_FORMULAS_PY}" <<'PY'
import json
import sys
from pathlib import Path

stdout_path = Path(sys.argv[1])
formulas = {}
meta = None
for line in stdout_path.read_text(encoding="utf-8").splitlines():
    if line.startswith("FORMULA_JSON "):
        doc = json.loads(line[len("FORMULA_JSON "):])
        formulas[doc["formula"]] = doc
    elif line.startswith("ILLUSTRATIVE_META "):
        meta = json.loads(line[len("ILLUSTRATIVE_META "):])

if meta is None:
    raise SystemExit(f"missing ILLUSTRATIVE_META line in {stdout_path}")

expected = {
    "inelastic-closure": [
        ("KA-302", "backlash-closure/actuator-card", "docs/derivations/backlash-closure/actuator-card.md"),
        ("KA-403", "backlash-closure/contact-card", "docs/derivations/backlash-closure/contact-card.md"),
    ],
    "thermal-critical-current": [
        ("KA-185", "thermal-runaway/construction-card", "docs/derivations/thermal-runaway/construction-card.md"),
        ("KA-308", "thermal-runaway/chapter-card", "docs/derivations/thermal-runaway/chapter-card.md"),
    ],
}

if sorted(formulas.keys()) != sorted(expected.keys()):
    raise SystemExit(f"unexpected formula keys: {sorted(formulas.keys())}")

distinct_ok = 1
same_as_empty_ok = 1
for fname, exp_rows in expected.items():
    grp = formulas[fname]
    fxs = grp["fixtures"]
    if len(fxs) != 2:
        raise SystemExit(f"{fname}: expected 2 fixtures, got {len(fxs)}")
    names = [r["fixture"] for r in fxs]
    if len(set(names)) != 2:
        distinct_ok = 0
    for r, (eid, efix, ederiv) in zip(fxs, exp_rows):
        if r["id"] != eid or r["fixture"] != efix or r["derivation"] != ederiv:
            raise SystemExit(f"{fname}: row mismatch got {r}, expected {(eid, efix, ederiv)}")
        if r["same_as"] != "":
            same_as_empty_ok = 0

print(f"{len(formulas)} {distinct_ok} {same_as_empty_ok} {meta['same_fixture_marks']}")
PY

# Prepare clean and planted scratch workspaces.
CLEAN_WS="${SCRATCH}/ws_clean"
PLANT_SWAPPED_WS="${SCRATCH}/ws_swapped_cards"
PLANT_SWAP_302_WS="${SCRATCH}/ws_swap_ka302"
PLANT_SWAP_403_WS="${SCRATCH}/ws_swap_ka403"
PLANT_SWAP_308_WS="${SCRATCH}/ws_swap_ka308"
PLANT_SWAP_185_WS="${SCRATCH}/ws_swap_ka185"
PLANT_MERGED_WS="${SCRATCH}/ws_merged_fixture"
PLANT_SAME_AS_WS="${SCRATCH}/ws_same_fixture_mark"

python3 "${PREPARE_PY}" "${E2E_REPO_ROOT}" "${CLEAN_WS}" "clean"
python3 "${PREPARE_PY}" "${E2E_REPO_ROOT}" "${PLANT_SWAPPED_WS}" "swapped-cards"
python3 "${PREPARE_PY}" "${E2E_REPO_ROOT}" "${PLANT_SWAP_302_WS}" "swap-ka302"
python3 "${PREPARE_PY}" "${E2E_REPO_ROOT}" "${PLANT_SWAP_403_WS}" "swap-ka403"
python3 "${PREPARE_PY}" "${E2E_REPO_ROOT}" "${PLANT_SWAP_308_WS}" "swap-ka308"
python3 "${PREPARE_PY}" "${E2E_REPO_ROOT}" "${PLANT_SWAP_185_WS}" "swap-ka185"
python3 "${PREPARE_PY}" "${E2E_REPO_ROOT}" "${PLANT_MERGED_WS}" "merged-fixture"
python3 "${PREPARE_PY}" "${E2E_REPO_ROOT}" "${PLANT_SAME_AS_WS}" "same-fixture-mark"

# Executable runner array (real `cargo test` by default; optional fast self-test runner override).
if [ -n "${FROB_ILLUSTRATIVE_TEST_RUNNER:-}" ]; then
  TEST_CMD=("${FROB_ILLUSTRATIVE_TEST_RUNNER}")
else
  TEST_CMD=(
    env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}"
    cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --test illustrative_cards
  )
fi

# Select active subject root for Steps 1 and 2 based on `--plant`.
SUBJECT_WS="${CLEAN_WS}"
PLANT_TAG=""
if e2e_plant "swapped-cards"; then
  SUBJECT_WS="${PLANT_SWAPPED_WS}"
  PLANT_TAG="swapped-cards:"
elif e2e_plant "merged-fixture"; then
  SUBJECT_WS="${PLANT_MERGED_WS}"
  PLANT_TAG="merged-fixture:"
elif e2e_plant "same-fixture-mark"; then
  SUBJECT_WS="${PLANT_SAME_AS_WS}"
  PLANT_TAG="same-fixture-mark:"
fi

# ---------------------------------------------------------------------------
# Step 1: cards — run illustrative_cards test suite and emit per-card metrics
# ---------------------------------------------------------------------------
e2e_step "cards" "Run illustrative_cards suite and record each card value against truth and tolerance"

e2e_cmd --name "illustrative_cards_suite" --expect-exit "0,101" -- \
  env "FROB_ILLUSTRATIVE_ROOT=${SUBJECT_WS}" "FROB_KA_SCRATCH=${SCRATCH}/rust_tmp" \
  "${TEST_CMD[@]}" -- --nocapture
e2e_assert_eq "${PLANT_TAG}illustrative_cards_exit" "${E2E_LAST_EXIT}" "0"

if [ "${E2E_LAST_EXIT}" -eq 0 ]; then
  _card_lines="$(python3 "${PARSE_CARDS_PY}" "${E2E_LAST_STDOUT}")"
  while IFS=$'\t' read -r _cid _obs _unit _exp _rel_err _tol; do
    [ -n "${_cid}" ] || continue
    _safe_name="$(printf '%s' "${_cid}" | tr ':-' '__' | tr '[:upper:]' '[:lower:]')"
    e2e_metric "${_safe_name}_value" "${_obs}" "${_unit}"
    e2e_metric "${_safe_name}_truth" "${_exp}" "${_unit}"
    e2e_metric "${_safe_name}_rel_err" "${_rel_err}" "ratio" "<=" "${_tol}" --gate "GATE-GAUNT-02"
  done <<EOF
${_card_lines}
EOF
fi

# ---------------------------------------------------------------------------
# Step 2: formulas — verify per-formula JSON listing and same-fixture mark count
# ---------------------------------------------------------------------------
e2e_step "formulas" "Verify formula_rows_listed JSON output, distinct fixtures, empty same_as, and 14 marks"

e2e_cmd --name "formula_rows_listed" --expect-exit "0,101" -- \
  env "FROB_ILLUSTRATIVE_ROOT=${SUBJECT_WS}" "FROB_KA_SCRATCH=${SCRATCH}/rust_tmp" \
  "${TEST_CMD[@]}" -- formula_rows_listed --nocapture
e2e_assert_eq "${PLANT_TAG}formula_rows_listed_exit" "${E2E_LAST_EXIT}" "0"

if [ "${E2E_LAST_EXIT}" -eq 0 ]; then
  _fsum="$(python3 "${VERIFY_FORMULAS_PY}" "${E2E_LAST_STDOUT}")"
  read -r _fcount _distinct_ok _empty_same_as_ok _marks <<EOF
${_fsum}
EOF
  e2e_assert_eq "formula_groups_count" "${_fcount}" "2"
  e2e_assert_eq "formula_pairs_distinct_fixtures" "${_distinct_ok}" "1"
  e2e_assert_eq "formula_pairs_empty_same_as" "${_empty_same_as_ok}" "1"
  e2e_metric "same_fixture_marks" "${_marks}" "marks" "==" "14" --gate "GATE-GAUNT-02"
fi

# ---------------------------------------------------------------------------
# Step 3: plants — standalone negative controls (swapped cards, merged fixture, same-fixture mark)
# ---------------------------------------------------------------------------
e2e_step "plants" "Verify every planted failure is caught (4 swapped rows, merged backlash fixture, same-fixture mark)"

e2e_expect_caught "plant_swap_ka302" --gate "GATE-GAUNT-02" -- \
  env "FROB_ILLUSTRATIVE_ROOT=${PLANT_SWAP_302_WS}" "FROB_KA_SCRATCH=${SCRATCH}/rust_tmp" \
  "${TEST_CMD[@]}" -- backlash_card_actuator --nocapture

e2e_expect_caught "plant_swap_ka403" --gate "GATE-GAUNT-02" -- \
  env "FROB_ILLUSTRATIVE_ROOT=${PLANT_SWAP_403_WS}" "FROB_KA_SCRATCH=${SCRATCH}/rust_tmp" \
  "${TEST_CMD[@]}" -- backlash_card_contact --nocapture

e2e_expect_caught "plant_swap_ka308" --gate "GATE-GAUNT-02" -- \
  env "FROB_ILLUSTRATIVE_ROOT=${PLANT_SWAP_308_WS}" "FROB_KA_SCRATCH=${SCRATCH}/rust_tmp" \
  "${TEST_CMD[@]}" -- critical_current_cards --nocapture

e2e_expect_caught "plant_swap_ka185" --gate "GATE-GAUNT-02" -- \
  env "FROB_ILLUSTRATIVE_ROOT=${PLANT_SWAP_185_WS}" "FROB_KA_SCRATCH=${SCRATCH}/rust_tmp" \
  "${TEST_CMD[@]}" -- critical_current_cards --nocapture

e2e_expect_caught "plant_merged_fixture" --gate "GATE-GAUNT-02" -- \
  env "FROB_ILLUSTRATIVE_ROOT=${PLANT_MERGED_WS}" "FROB_KA_SCRATCH=${SCRATCH}/rust_tmp" \
  "${TEST_CMD[@]}" -- formula_rows_listed --nocapture

e2e_expect_caught "plant_same_fixture_mark" --gate "GATE-GAUNT-02" -- \
  env "FROB_ILLUSTRATIVE_ROOT=${PLANT_SAME_AS_WS}" "FROB_KA_SCRATCH=${SCRATCH}/rust_tmp" \
  "${TEST_CMD[@]}" -- same_fixture_marks_count_is_14 --nocapture
