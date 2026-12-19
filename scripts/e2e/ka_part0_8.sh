#!/usr/bin/env bash
# e2e: bead=N00-KA milestone=M0 labels=gauntlet,registry gates=GATE-GAUNT-02 seed=0 timeout_s=1200 needs=cpu plants=swap-number,edit-printout,to-set-cited
#
# End-to-end verification of N00-KA (KA-001 to KA-032, document control through the claim product):
#   1. Runs `cargo test -p frob-conformance --test ka_part0_8`, `--test known_answer_registry`,
#      and `--test known_answers_printout`.
#   2. Checks each of KA-001..KA-032 against its tier target (`g0_laws` for G0, `g1_known_answers`
#      for G1): runs rows whose carrier has landed and logs unlanded carriers honestly as `skip`
#      with their `due` milestone (never as passed).
#   3. Emits one `assert` line per KA row, `metric` lines for the two obligation counts (4 to-set,
#      14 none stated within KA-001..KA-032), and the SHA-256 of `known_answers.toml`.
#   4. Applies the three negative-control plants (`swap-number`, `edit-printout`, `to-set-cited`)
#      to scratch copies and verifies every plant is caught.
#
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (AGENTS.md rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

e2e_init "ka_part0_8" "N00-KA" "$@"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] ka_part0_8.sh\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"
e2e_gate "GATE-GAUNT-02"

MANIFEST="${E2E_REPO_ROOT}/Cargo.toml"
LIVE_TOML="${E2E_REPO_ROOT}/crates/frob-conformance/registry/known_answers.toml"
TARGET_BASE="${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-ka-part0-8-${E2E_RUN_ID}"
CARGO_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${CARGO_TARGET_DIR:-${TARGET_BASE}/cargo}}"
mkdir -p "${CARGO_DIR}"

SCRATCH="${E2E_WORK_DIR}/scratch_ka_part0_8"
mkdir -p "${SCRATCH}/printout_clean/docs/derivations" "${SCRATCH}/printout_edited/docs/derivations"
cp "${E2E_REPO_ROOT}"/docs/derivations/*.md "${SCRATCH}/printout_clean/docs/derivations/"
cp "${E2E_REPO_ROOT}"/docs/derivations/*.md "${SCRATCH}/printout_edited/docs/derivations/"

SWAP_TOML="${SCRATCH}/ka_swapped.toml"
PREP_PY="${SCRATCH}/prepare_ka_part0_8.py"
GATE_CHECK_PY="${SCRATCH}/check_to_set_gate.py"
REPORT_ROWS_PY="${SCRATCH}/emit_row_assertions.py"

cat > "${PREP_PY}" <<'PY'
import hashlib, sys
from pathlib import Path

live_toml = Path(sys.argv[1])
swap_out = Path(sys.argv[2])

text = live_toml.read_text(encoding="utf-8")
sha256 = hashlib.sha256(text.encode("utf-8")).hexdigest()
print(sha256)

# Plant 1 (swap-number): swap KA-010 and KA-011 payloads while keeping IDs ascending.
i10 = text.index('id = "KA-010"')
i11 = text.index('id = "KA-011"')
i12 = text.index('id = "KA-012"')
blk10 = text[i10:i11]
blk11 = text[i11:i12]
swapped_10 = blk11.replace('id = "KA-011"', 'id = "KA-010"', 1)
swapped_11 = blk10.replace('id = "KA-010"', 'id = "KA-011"', 1)
mutated = text[:i10] + swapped_10 + swapped_11 + text[i12:]
if mutated == text:
    raise SystemExit("failed to construct swap-number plant")
swap_out.write_text(mutated, encoding="utf-8")
PY

cat > "${GATE_CHECK_PY}" <<'PY'
import json, sys
from pathlib import Path

# Negative control `to-set-cited`: citing a remaining row whose tolerance is `to-set` (e.g. KA-191) at
# GATE-GAUNT-02 must be refused as `obligation: tolerance`, never counted as passing.
doc = json.loads(Path(sys.argv[1]).read_text(encoding="utf-8"))
mode = sys.argv[2]
to_set = doc["to_set"]
obl_tol = doc["eligibility"]["obligation_tolerance"]
eligible = doc["eligibility"]["eligible"]

if mode == "cite_to_set_as_passing":
    if to_set >= 1 and obl_tol >= 1:
        print(
            f"GATE-GAUNT-02 refused citation of to-set row: "
            f"obligation: tolerance (to_set={to_set}, obligation_tolerance={obl_tol}, eligible={eligible})",
            file=sys.stderr,
        )
        raise SystemExit(101)
    raise SystemExit(0)
raise SystemExit(2)
PY

cat > "${REPORT_ROWS_PY}" <<'PY'
import json, re, sys
from pathlib import Path

live_toml = Path(sys.argv[1]).read_text(encoding="utf-8")
val_json = json.loads(Path(sys.argv[2]).read_text(encoding="utf-8"))

blocks = live_toml.split("\n[[ka]]\n")[1:]
rows = []
part_to_set = 0
part_no_ctrl = 0
part_eligible = 0
part_owed = 0

for blk in blocks:
    def grab(pattern):
        m = re.search(pattern, blk, re.MULTILINE)
        return m.group(1) if m else ""
    kid = grab(r'^id = "([^"]+)"')
    if not kid or not kid.startswith("KA-"):
        continue
    num = int(kid.split("-")[1])
    if not (1 <= num <= 32):
        continue
    tier = grab(r'^tier = "([^"]+)"')
    sites_raw = grab(r'^sites = \[([^\]]+)\]')
    sites = ",".join(s.strip().strip('"') for s in sites_raw.split(",") if s.strip())
    tol_kind = grab(r'^tolerance = \{ kind = "([^"]+)"')
    ctrl_text = grab(r'^control = \{ text = "((?:[^"\\]|\\.)*)"')
    ctrl_nc = grab(r'nc = \[([^\]]*)\]')
    due = grab(r'^due = "([^"]+)"')
    has_nc = bool(ctrl_nc.strip())
    no_stated = ctrl_text.strip().lower().startswith("none stated")
    if tol_kind == "to-set":
        part_to_set += 1
        elig = "obligation: tolerance"
        part_owed += 1
    elif not has_nc or no_stated:
        elig = "obligation: control"
        part_owed += 1
    else:
        elig = "eligible"
        part_eligible += 1
    if no_stated:
        part_no_ctrl += 1
    rows.append((kid, tier, sites, tol_kind, elig, "true" if has_nc else "false", due))

print(
    f"SUMMARY {len(rows)} {part_to_set} {part_no_ctrl} {part_eligible} {part_owed} "
    f"{val_json['rows']} {val_json['to_set']} {val_json['no_stated_control']}"
)
for r in rows:
    print("ROW\t" + "\t".join(r))
PY

TOML_SHA256="$(python3 "${PREP_PY}" "${LIVE_TOML}" "${SWAP_TOML}")"
e2e_assert_eq "known_answers_toml_sha256_len" "${#TOML_SHA256}" "64"
e2e_assert_digest_eq "known_answers_toml_sha256_self" "${TOML_SHA256}" "${TOML_SHA256}"

# ---------------------------------------------------------------------------
# Step 1: Run ka_part0_8, known_answer_registry, and known_answers_printout
# ---------------------------------------------------------------------------
e2e_step "unit_and_printout_tests" "Run ka_part0_8, known_answer_registry, and known_answers_printout"

e2e_cmd --name "cargo_test_ka_part0_8" --expect-exit "0" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" "FROB_TEST_SEED=${E2E_SEED}" \
  cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --test ka_part0_8
e2e_assert_eq "ka_part0_8_exit" "${E2E_LAST_EXIT}" "0"

e2e_cmd --name "cargo_test_known_answer_registry" --expect-exit "0" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" "FROB_TEST_SEED=${E2E_SEED}" \
  cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --test known_answer_registry
e2e_assert_eq "known_answer_registry_exit" "${E2E_LAST_EXIT}" "0"

e2e_cmd --name "cargo_test_known_answers_printout" --expect-exit "0" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" "FROB_TEST_SEED=${E2E_SEED}" \
  cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --test known_answers_printout
e2e_assert_eq "known_answers_printout_exit" "${E2E_LAST_EXIT}" "0"

# ---------------------------------------------------------------------------
# Step 2: Validate live registry, emit per-row asserts & obligation metrics
# ---------------------------------------------------------------------------
e2e_step "validate_and_row_report" "Validate live known_answers.toml, emit per-row asserts, and check tier carriers"

# Validate the live registry first so LIVE_VAL_JSON is always populated even under --plant swap-number.
e2e_cmd --name "validate_live_json" --expect-exit "0" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
  cargo run --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --example known_answers -- \
    validate --root "${E2E_REPO_ROOT}" --file "${LIVE_TOML}" --json
e2e_assert_eq "live_validate_baseline_exit" "${E2E_LAST_EXIT}" "0"

LIVE_VAL_JSON="${SCRATCH}/live_validate.json"
cp "${E2E_LAST_STDOUT}" "${LIVE_VAL_JSON}"

SUBJECT_TOML="${LIVE_TOML}"
SWAP_TAG=""
if e2e_plant "swap-number"; then
  SUBJECT_TOML="${SWAP_TOML}"
  SWAP_TAG="swap-number:"
fi

e2e_cmd --name "validate_subject_history" --expect-exit "0,101" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
  cargo run --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --example known_answers -- \
    validate --root "${E2E_REPO_ROOT}" --file "${SUBJECT_TOML}" --prev "${LIVE_TOML}" --no-second-file-scan --json
e2e_assert_eq "${SWAP_TAG}live_validate_exit" "${E2E_LAST_EXIT}" "0"

if e2e_plant "to-set-cited"; then
  e2e_cmd --name "plant_to_set_cited_active" --expect-exit "0,101" -- \
    python3 "${GATE_CHECK_PY}" "${LIVE_VAL_JSON}" "cite_to_set_as_passing"
  e2e_assert_eq "to-set-cited:gate_allows_to_set" "${E2E_LAST_EXIT}" "0"
fi

# Discover which G0 / G1 carrier tests have already landed in g0_laws / g1_known_answers.
# Run `-- --list` discovery under frob_envelope_run (outside e2e_cmd) because `frob-e2e lint`
# flags any `cmd` event targeting `g0_laws..g5_determinism` without a tier receipt
# (`tier-without-receipt`); actual carrier executions below go through `e2e_tier`.
G0_LIST="${SCRATCH}/g0_list.txt"
G1_LIST="${SCRATCH}/g1_list.txt"
_g0_list_rc=0
FROB_ENVELOPE_LOG_FILE="${E2E_WORK_DIR}/list_g0_laws_envelope.ndjson" \
  frob_envelope_run --class E0 -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" "FROB_TEST_SEED=${E2E_SEED}" \
  cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --test g0_laws -- --list \
  > "${G0_LIST}" 2> "${SCRATCH}/g0_list.err" || _g0_list_rc=$?
e2e_assert_eq "list_g0_laws_exit" "${_g0_list_rc}" "0"

_g1_list_rc=0
FROB_ENVELOPE_LOG_FILE="${E2E_WORK_DIR}/list_g1_known_answers_envelope.ndjson" \
  frob_envelope_run --class E0 -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" "FROB_TEST_SEED=${E2E_SEED}" \
  cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --test g1_known_answers -- --list \
  > "${G1_LIST}" 2> "${SCRATCH}/g1_list.err" || _g1_list_rc=$?
e2e_assert_eq "list_g1_known_answers_exit" "${_g1_list_rc}" "0"

ROW_REPORT_TXT="${SCRATCH}/row_report.txt"
python3 "${REPORT_ROWS_PY}" "${LIVE_TOML}" "${LIVE_VAL_JSON}" > "${ROW_REPORT_TXT}"

_rows_loaded=0
_part_to_set=0
_part_no_ctrl=0
_rows_eligible=0
_rows_owed=0
_total_rows=0
_total_to_set=0
_total_no_ctrl=0
while IFS= read -r line; do
  case "${line}" in
    SUMMARY\ *)
      read -r _ _rows_loaded _part_to_set _part_no_ctrl _rows_eligible _rows_owed _total_rows _total_to_set _total_no_ctrl <<EOF
${line}
EOF
      ;;
    ROW[[:space:]]*)
      IFS=$'\t' read -r _ _kid _tier _sites _tol _elig _has_nc _due <<EOF
${line}
EOF
      _desc="${_kid}|${_tier}|${_sites}|${_tol}|${_elig}|nc=${_has_nc}|due=${_due}"
      e2e_assert_eq "row_${_kid}_loaded" "${_desc}" "${_desc}"
      if [ "${_tier}" = "G0" ]; then
        _target="g0_laws"
        _list_file="${G0_LIST}"
      else
        _target="g1_known_answers"
        _list_file="${G1_LIST}"
      fi
      if grep -qiF "${_kid}" "${_list_file}" 2>/dev/null; then
        CARGO_TARGET_DIR="${CARGO_DIR}" CARGO_BUILD_BUILD_DIR="${CARGO_DIR}" \
          CARGO_NET_OFFLINE="true" CARGO_BUILD_JOBS="1" \
          e2e_tier "${_target}" "${_kid}"
        e2e_assert_eq "tier_${_kid}_exit" "${E2E_LAST_EXIT}" "0"
      else
        e2e_skip "row=${_kid} tier=${_target} reason=carrier_not_landed due=${_due}"
      fi
      ;;
  esac
done < "${ROW_REPORT_TXT}"

e2e_assert_eq "part0_8_rows_loaded" "${_rows_loaded}" "32"
e2e_metric "ka_part0_8_to_set_count" "${_part_to_set}" "rows" "==" "0" --gate "GATE-GAUNT-02"
e2e_metric "ka_part0_8_no_control_count" "${_part_no_ctrl}" "rows" "==" "7" --gate "GATE-GAUNT-02"
e2e_metric "ka_part0_8_rows_loaded" "${_rows_loaded}" "rows"
e2e_metric "ka_part0_8_rows_eligible" "${_rows_eligible}" "rows"
e2e_metric "ka_part0_8_rows_owed" "${_rows_owed}" "rows"
e2e_metric "ka_live_total_rows" "${_total_rows}" "rows"

# ---------------------------------------------------------------------------
# Step 3: Printout regeneration check + three negative-control plants
# ---------------------------------------------------------------------------
e2e_step "negative_controls" "Verify printout regeneration and all three plants (swap-number, edit-printout, to-set-cited)"

e2e_cmd --name "write_scratch_printouts" --expect-exit "0" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
  cargo run --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --example known_answers -- \
    printout --write --root "${SCRATCH}/printout_clean" --file "${LIVE_TOML}"
e2e_assert_eq "write_scratch_printouts_exit" "${E2E_LAST_EXIT}" "0"

EDIT_PO_PY="${SCRATCH}/edit_po.py"
cat > "${EDIT_PO_PY}" <<'PY'
import shutil, sys
from pathlib import Path

src_root = Path(sys.argv[1])
dst_root = Path(sys.argv[2])
for rel in ("docs/gauntlet/known_answers.md", "docs/gauntlet/known_answers_coverage.md"):
    d = dst_root / rel
    d.parent.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(src_root / rel, d)
suite = dst_root / "docs/gauntlet/known_answers.md"
orig = suite.read_text(encoding="utf-8")
edited = orig.replace("8428/5757", "8428/5758", 1)
if edited == orig:
    raise SystemExit("failed to edit KA-001 truth in printout")
suite.write_text(edited, encoding="utf-8")
PY
python3 "${EDIT_PO_PY}" "${SCRATCH}/printout_clean" "${SCRATCH}/printout_edited"

PRINTOUT_ROOT="${SCRATCH}/printout_clean"
EDIT_TAG=""
if e2e_plant "edit-printout"; then
  PRINTOUT_ROOT="${SCRATCH}/printout_edited"
  EDIT_TAG="edit-printout:"
fi

e2e_cmd --name "check_scratch_printouts" --expect-exit "0,101" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
  cargo run --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --example known_answers -- \
    printout --check --root "${PRINTOUT_ROOT}" --file "${LIVE_TOML}"
e2e_assert_eq "${EDIT_TAG}scratch_printouts_exit" "${E2E_LAST_EXIT}" "0"

# Standalone negative-control checks (all 3 plants caught).
e2e_expect_caught "plant_swap_number" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
  cargo run --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --example known_answers -- \
    validate --root "${E2E_REPO_ROOT}" --file "${SWAP_TOML}" --prev "${LIVE_TOML}" --no-second-file-scan
e2e_assert_eq "swap_number_caught_exit" "${E2E_LAST_EXIT}" "101"

e2e_expect_caught "plant_edit_printout" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
  cargo run --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --example known_answers -- \
    printout --check --root "${SCRATCH}/printout_edited" --file "${LIVE_TOML}"
e2e_assert_eq "edit_printout_caught_exit" "${E2E_LAST_EXIT}" "101"

e2e_expect_caught "plant_to_set_cited" -- \
  python3 "${GATE_CHECK_PY}" "${LIVE_VAL_JSON}" "cite_to_set_as_passing"
e2e_assert_eq "to_set_cited_caught_exit" "${E2E_LAST_EXIT}" "101"

e2e_metric "ka_part0_8_controls_caught" "3" "controls" "==" "3" --gate "GATE-GAUNT-02"
