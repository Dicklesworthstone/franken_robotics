#!/usr/bin/env bash
# e2e: bead=N40-10 milestone=M0 labels=delivery,e2e,frob-conformance,gate,gauntlet,m0,registry,solid seed=0 timeout_s=1800 needs=cpu plants=omitted-late-gate,missing-kill-decided,truncated-brief,expodomain-sensorium,unblocked-two-claim
#
# End-to-end verification of the 76 late-subsection convergence gates, 25 late-subsection kill
# gates, and four amended rows in registries/gates.toml (bead N40-10, §40.8, §40.9):
#   1. Run the register::late:: unit target (11 tests) on registries/gates.toml (or the active plant).
#   2. Regenerate the printed register into scratch with print_register and verify byte & BLAKE3
#      identity with docs/delivery/register/REGISTER.md, absence of any "added after the register
#      was compiled" section, presence of "Verification program (§38)", and all nine exit reports
#      (M0..M8) via validate_register --due-at / --kill-due (RC-33).
#   3. Log per-exit late convergence part counts (8,12,23,21,16,3,4,0,3 = 90) and late kill decision
#      counts (0,1,4,6,9,0,4,0,2 = 26) as metrics alongside the register BLAKE3 digest.
#   4. Plant five defects in scratch copies of registries/gates.toml:
#        (a) omitted late gate (GATE-WS-05) -> caught by late_counts
#        (b) late kill gate with no decision point (KILL-FOIL) -> caught by the load (RC-43)
#        (c) brief cut at §40.9's fixed width (GATE-SKEL-11) -> caught by no_truncated_brief (RC-34)
#        (d) KILL-EXPODOMAIN with Sensorium's section -> caught by the load and name_collisions (RC-35)
#        (e) two-claim row (GATE-KIN-08) entered not-run without claim-reading detail -> caught by
#            one_claim_or_blocked.
#
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (COMMON.md 9b).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

e2e_init "late_gates" "N40-10" "$@"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] late_gates.sh\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"

MANIFEST="${E2E_REPO_ROOT}/Cargo.toml"
GATES_SRC="${E2E_REPO_ROOT}/registries/gates.toml"
PRINTOUT_SRC="${E2E_REPO_ROOT}/docs/delivery/register/REGISTER.md"
TARGET_BASE="${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-late-gates-${E2E_RUN_ID}"
CARGO_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${TARGET_BASE}/cargo}"
mkdir -p "${CARGO_DIR}"

_combined_output() {
  if [ -n "${E2E_LAST_STDOUT:-}" ] && [ -f "${E2E_LAST_STDOUT}" ]; then
    cat "${E2E_LAST_STDOUT}"
  fi
  if [ -n "${E2E_LAST_STDERR:-}" ] && [ -f "${E2E_LAST_STDERR}" ]; then
    cat "${E2E_LAST_STDERR}"
  fi
}

SCRATCH="${E2E_WORK_DIR}/scratch_late_gates"
mkdir -p "${SCRATCH}"

OMITTED_TOML="${SCRATCH}/gates_omitted_late_gate.toml"
MISSING_DEC_TOML="${SCRATCH}/gates_missing_kill_decided.toml"
TRUNCATED_TOML="${SCRATCH}/gates_truncated_brief.toml"
EXPODOMAIN_TOML="${SCRATCH}/gates_expodomain_sensorium.toml"
UNBLOCKED_TOML="${SCRATCH}/gates_unblocked_two_claim.toml"

# Prepare the five planted scratch copies without modifying any repository file.
python3 - "${GATES_SRC}" "${OMITTED_TOML}" "${MISSING_DEC_TOML}" "${TRUNCATED_TOML}" \
  "${EXPODOMAIN_TOML}" "${UNBLOCKED_TOML}" <<'PY'
import sys
from pathlib import Path

text = Path(sys.argv[1]).read_text(encoding="utf-8")


def block(gate_id):
    header = f'[[gate]]\nid = "{gate_id}"\n'
    start = text.index(header)
    body = start + len("[[gate]]")
    end_g = text.find("\n[[gate]]\n", body)
    end_a = text.find("\n[[amendment]]\n", body)
    ends = [x for x in (end_g, end_a) if x >= 0]
    end = min(ends) if ends else len(text)
    return text[start:end + 1] if end < len(text) else text[start:]


def write(path, planted, what):
    if planted == text:
        raise SystemExit(f"failed to plant {what}")
    Path(path).write_text(planted, encoding="utf-8")


ws05 = block("GATE-WS-05")
foil = block("KILL-FOIL")
skel11 = block("GATE-SKEL-11")
expo = block("KILL-EXPODOMAIN")
kin08 = block("GATE-KIN-08")

# (a) a late gate omitted from the file.
write(sys.argv[2], text.replace(ws05, "", 1), "omitted late gate")

# (b) a late kill gate with no decision point (RC-43).
foil_no_dec = foil.replace('decided = "M3"\n', "", 1)
write(sys.argv[3], text.replace(foil, foil_no_dec, 1), "missing kill decided")

# (c) a brief cut at §40.9's fixed width (RC-34).
cut_skel11 = (
    "Known answer. On 10³ random trees with fixed joints the folded model's mass, first moment "
    "and pseudo-inertia equal the sums over the unfolded links exactly in rationals and to "
    "10⁻¹² relative in double precision; forward dynamics of the folded model and of the "
    "unfolded model with the joints held as constraints on the referee agre"
)
lines = skel11.splitlines(keepends=True)
new_lines = [
    f'threshold = "{cut_skel11}"\n' if ln.startswith("threshold = ") else ln
    for ln in lines
]
write(sys.argv[4], text.replace(skel11, "".join(new_lines), 1), "truncated brief")

# (d) KILL-EXPODOMAIN entered with Sensorium's section (RC-35).
expo_sens = expo.replace('section = "24.22"', 'section = "20.21"', 1)
write(sys.argv[5], text.replace(expo, expo_sens, 1), "expodomain sensorium")

# (e) a two-claim row entered with not-run and no claim-reading detail.
kin08_unblocked = kin08.replace('status = "blocked"', 'status = "not-run"', 1).replace(
    'detail = "claim-reading: N16c-05"\n', "", 1
)
write(sys.argv[6], text.replace(kin08, kin08_unblocked, 1), "unblocked two-claim row")
PY

# ---------------------------------------------------------------------------
# Step 1: run register::late:: unit suite on registries/gates.toml (or active plant)
# ---------------------------------------------------------------------------
e2e_step "late_unit_suite" "Run the register::late:: unit target on registries/gates.toml"

SUBJECT_GATES="${GATES_SRC}"
PLANT_TAG=""
if e2e_plant "omitted-late-gate"; then
  SUBJECT_GATES="${OMITTED_TOML}"
  PLANT_TAG="omitted-late-gate:"
elif e2e_plant "missing-kill-decided"; then
  SUBJECT_GATES="${MISSING_DEC_TOML}"
  PLANT_TAG="missing-kill-decided:"
elif e2e_plant "truncated-brief"; then
  SUBJECT_GATES="${TRUNCATED_TOML}"
  PLANT_TAG="truncated-brief:"
elif e2e_plant "expodomain-sensorium"; then
  SUBJECT_GATES="${EXPODOMAIN_TOML}"
  PLANT_TAG="expodomain-sensorium:"
elif e2e_plant "unblocked-two-claim"; then
  SUBJECT_GATES="${UNBLOCKED_TOML}"
  PLANT_TAG="unblocked-two-claim:"
fi

e2e_cmd --name "cargo_test_register_late" --expect-exit "0,101" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
  "FROB_GATES_FILE=${SUBJECT_GATES}" \
  cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --lib -- register::late:: --test-threads=1
e2e_assert_eq "${PLANT_TAG}late_unit_suite_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-10"
_late_passed="$(sed -n 's/^test result: [a-zA-Z]*\. \([0-9][0-9]*\) passed.*/\1/p' "${E2E_LAST_STDOUT}" | head -n 1)"
e2e_assert_eq "${PLANT_TAG}late_unit_tests_passed" "${_late_passed:-0}" "11" --gate "GATE-GAUNT-10"

# ---------------------------------------------------------------------------
# Step 2: regenerate register printout and verify all nine exit reports (M0..M8)
# ---------------------------------------------------------------------------
e2e_step "regenerate_printout_and_exits" "Regenerate REGISTER.md and verify all nine exit reports (M0..M8)"

REGEN_PRINTOUT="${SCRATCH}/REGISTER.md"
e2e_cmd --name "print_register" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
  cargo run --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --example print_register -- \
    --file "${GATES_SRC}" --out "${REGEN_PRINTOUT}" --committed "${PRINTOUT_SRC}"
e2e_assert_eq "print_register_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-10"
_printed_b3="$(sed -n 's/^printed_blake3 //p' "${E2E_LAST_STDOUT}")"
_committed_b3="$(sed -n 's/^committed_blake3 //p' "${E2E_LAST_STDOUT}")"
e2e_metric "printout_committed_blake3" "${_committed_b3:-missing}" "blake3" --observe
e2e_metric "printout_regenerated_blake3" "${_printed_b3:-missing}" "blake3" --observe
e2e_assert_digest_eq "printout_blake3_equals_committed" "${_printed_b3:-missing}" "${_committed_b3:-missing}" \
  --gate "GATE-GAUNT-10"

e2e_cmd --name "cmp_printout" --expect-exit "0,1" -- cmp "${PRINTOUT_SRC}" "${REGEN_PRINTOUT}"
e2e_assert_eq "printout_bytes_equal_committed" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-10"

_no_late_section="1"
if grep -iF "added after the register was compiled" "${REGEN_PRINTOUT}" >/dev/null 2>&1; then
  _no_late_section="0"
fi
e2e_assert_eq "printout_has_no_late_index_section" "${_no_late_section}" "1" --gate "GATE-GAUNT-10"

_has_verif_prog="0"
if grep -F "### Verification program (§38)" "${REGEN_PRINTOUT}" >/dev/null 2>&1; then
  _has_verif_prog="1"
fi
e2e_assert_eq "printout_has_verification_program_section" "${_has_verif_prog}" "1" --gate "GATE-GAUNT-10"

# Generate all nine exit reports via validate_register (--due-at and --kill-due).
EXIT_DIR="${SCRATCH}/exits"
mkdir -p "${EXIT_DIR}"
for _m in M0 M1 M2 M3 M4 M5 M6 M7 M8; do
  e2e_cmd --name "exit_report_${_m}" -- \
    env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
    cargo run --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --example validate_register -- \
      --file "${GATES_SRC}" --due-at "${_m}" --kill-due "${_m}" --json
  e2e_assert_eq "exit_report_${_m}_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-02"
  cp "${E2E_LAST_STDOUT}" "${EXIT_DIR}/${_m}.json"
done

_exit_check="$(python3 - "${EXIT_DIR}" "${GATES_SRC}" <<'PY'
import json
import sys
import tomllib
from pathlib import Path

exit_dir = Path(sys.argv[1])
reg = tomllib.loads(Path(sys.argv[2]).read_text(encoding="utf-8"))

LATE_CONV = {
    "GATE-WS-05", "GATE-WS-06", "GATE-WS-07", "GATE-WS-09",
    "GATE-GAUNT-02", "GATE-GAUNT-05", "GATE-GAUNT-08", "GATE-GAUNT-10",
    "GATE-MARROW-06", "GATE-SKEL-11", "GATE-SINEW-10", "GATE-TRAC-12",
    "GATE-AUGUR-31", "GATE-AUGUR-32", "GATE-CHRON-14", "GATE-WS-08",
    "GATE-FID-09", "GATE-GAUNT-04", "GATE-GAUNT-09", "GATE-GAUNT-11",
    "GATE-KIN-08", "GATE-KIN-11", "GATE-KIN-12", "GATE-KIN-13",
    "GATE-PHYLUM-09", "GATE-SENS-15", "GATE-SENS-18", "GATE-SPARK-23",
    "GATE-CORTEX-18", "GATE-CORTEX-19", "GATE-CORTEX-20", "GATE-ARENA-10",
    "GATE-ARENA-14", "GATE-HAB-16", "GATE-GAUNT-03", "GATE-GAUNT-06",
    "GATE-GAUNT-07", "GATE-SKEL-09", "GATE-SENS-16", "GATE-REFLEX-11",
    "GATE-CORTEX-21", "GATE-ARENA-11", "GATE-ARENA-12", "GATE-ARENA-13",
    "GATE-ARENA-15", "GATE-AUGUR-26", "GATE-AUGUR-27", "GATE-AUGUR-33",
    "GATE-AUTOPSY-09", "GATE-ATEL-17", "GATE-ATEL-19", "GATE-FOUNDRY-15",
    "GATE-TETHER-15", "GATE-TETHER-16", "GATE-SKEL-10", "GATE-TRAC-11",
    "GATE-SENS-17", "GATE-SHIELD-06", "GATE-SHIELD-07", "GATE-GAIT-04",
    "GATE-GAIT-05", "GATE-AUGUR-25", "GATE-AUGUR-28", "GATE-AUGUR-29",
    "GATE-AUGUR-30", "GATE-AUGUR-34", "GATE-AUGUR-35", "GATE-ATEL-18",
    "GATE-FOUNDRY-13", "GATE-FOUNDRY-14", "GATE-GROUND-11", "GATE-KIN-10",
    "GATE-HAB-15", "GATE-REFLEX-10", "GATE-CORTEX-22", "GATE-KIN-09",
}
LATE_KILL = {
    "KILL-DEVORACLE", "KILL-ROWQUEUE", "KILL-LOOPELIM", "KILL-ANCESTOR", "KILL-LIMBKERNEL",
    "KILL-MPCRECORD", "KILL-FOIL", "KILL-ITEMBANK", "KILL-EXPODOMAIN", "KILL-ENSEMBLE",
    "KILL-REPLAYPACK", "KILL-SKEL-CELL", "KILL-VISIBILITY", "KILL-AUGUR-BRACKET",
    "KILL-SYNTH-REGRESSOR", "KILL-WEAKVAR", "KILL-BUDGETCURVE", "KILL-FREEPERIOD",
    "KILL-STRIDESEQ", "KILL-COUPLING", "KILL-STEPADJOINT", "KILL-FARFIELD",
    "KILL-SOILLIFT", "KILL-SHORTGRAD", "KILL-INTERACT",
}

due_by_exit = {}
kdue_by_exit = {}
for m in range(9):
    ms = f"M{m}"
    rep = json.loads((exit_dir / f"{ms}.json").read_text(encoding="utf-8"))
    due_by_exit[ms] = set(rep.get("due_at", []))
    kdue_by_exit[ms] = {it["gate_id"] for it in rep.get("kill_due", [])}

mismatches = []
by_id = {g["id"]: g for g in reg["gate"]}
for gid in sorted(LATE_CONV):
    g = by_id[gid]
    recurring = bool(g.get("recurring", False))
    first = int(g["milestone"][1:])
    expected = {f"M{m}" for m in range(first, 9)} if recurring else {p["milestone"] for p in g.get("part", [])}
    observed = {ms for ms, s in due_by_exit.items() if gid in s}
    if observed != expected:
        mismatches.append(f"{gid}: expected exits {sorted(expected)}, observed {sorted(observed)}")

for kid in sorted(LATE_KILL):
    g = by_id[kid]
    expected = {g["decided"]} | set(g.get("reread", []))
    observed = {ms for ms, s in kdue_by_exit.items() if kid in s}
    if observed != expected:
        mismatches.append(f"{kid}: expected kill exits {sorted(expected)}, observed {sorted(observed)}")

if mismatches:
    print("FAIL " + mismatches[0])
else:
    print("OK 101")
PY
)"
_exit_ok="0"
if [ "${_exit_check}" = "OK 101" ]; then
  _exit_ok="1"
fi
e2e_assert_eq "all_late_gates_match_nine_exit_reports" "${_exit_ok}" "1" --gate "GATE-GAUNT-02" --cx "RC-33"

# ---------------------------------------------------------------------------
# Step 3: log late parts and late kill decisions per exit against expected
# ---------------------------------------------------------------------------
e2e_step "count_and_exit_metrics" "Measure late convergence parts and late kill decisions per exit"

_metrics_out="$(python3 - "${GATES_SRC}" <<'PY'
import hashlib
import sys
import tomllib
from pathlib import Path

raw = Path(sys.argv[1]).read_bytes()
reg = tomllib.loads(raw.decode("utf-8"))
sha = hashlib.sha256(raw).hexdigest()

LATE_CONV = {
    "GATE-WS-05", "GATE-WS-06", "GATE-WS-07", "GATE-WS-09",
    "GATE-GAUNT-02", "GATE-GAUNT-05", "GATE-GAUNT-08", "GATE-GAUNT-10",
    "GATE-MARROW-06", "GATE-SKEL-11", "GATE-SINEW-10", "GATE-TRAC-12",
    "GATE-AUGUR-31", "GATE-AUGUR-32", "GATE-CHRON-14", "GATE-WS-08",
    "GATE-FID-09", "GATE-GAUNT-04", "GATE-GAUNT-09", "GATE-GAUNT-11",
    "GATE-KIN-08", "GATE-KIN-11", "GATE-KIN-12", "GATE-KIN-13",
    "GATE-PHYLUM-09", "GATE-SENS-15", "GATE-SENS-18", "GATE-SPARK-23",
    "GATE-CORTEX-18", "GATE-CORTEX-19", "GATE-CORTEX-20", "GATE-ARENA-10",
    "GATE-ARENA-14", "GATE-HAB-16", "GATE-GAUNT-03", "GATE-GAUNT-06",
    "GATE-GAUNT-07", "GATE-SKEL-09", "GATE-SENS-16", "GATE-REFLEX-11",
    "GATE-CORTEX-21", "GATE-ARENA-11", "GATE-ARENA-12", "GATE-ARENA-13",
    "GATE-ARENA-15", "GATE-AUGUR-26", "GATE-AUGUR-27", "GATE-AUGUR-33",
    "GATE-AUTOPSY-09", "GATE-ATEL-17", "GATE-ATEL-19", "GATE-FOUNDRY-15",
    "GATE-TETHER-15", "GATE-TETHER-16", "GATE-SKEL-10", "GATE-TRAC-11",
    "GATE-SENS-17", "GATE-SHIELD-06", "GATE-SHIELD-07", "GATE-GAIT-04",
    "GATE-GAIT-05", "GATE-AUGUR-25", "GATE-AUGUR-28", "GATE-AUGUR-29",
    "GATE-AUGUR-30", "GATE-AUGUR-34", "GATE-AUGUR-35", "GATE-ATEL-18",
    "GATE-FOUNDRY-13", "GATE-FOUNDRY-14", "GATE-GROUND-11", "GATE-KIN-10",
    "GATE-HAB-15", "GATE-REFLEX-10", "GATE-CORTEX-22", "GATE-KIN-09",
}
LATE_KILL = {
    "KILL-DEVORACLE", "KILL-ROWQUEUE", "KILL-LOOPELIM", "KILL-ANCESTOR", "KILL-LIMBKERNEL",
    "KILL-MPCRECORD", "KILL-FOIL", "KILL-ITEMBANK", "KILL-EXPODOMAIN", "KILL-ENSEMBLE",
    "KILL-REPLAYPACK", "KILL-SKEL-CELL", "KILL-VISIBILITY", "KILL-AUGUR-BRACKET",
    "KILL-SYNTH-REGRESSOR", "KILL-WEAKVAR", "KILL-BUDGETCURVE", "KILL-FREEPERIOD",
    "KILL-STRIDESEQ", "KILL-COUPLING", "KILL-STEPADJOINT", "KILL-FARFIELD",
    "KILL-SOILLIFT", "KILL-SHORTGRAD", "KILL-INTERACT",
}

parts = [0] * 9
kills = [0] * 9
for g in reg["gate"]:
    gid = g["id"]
    if gid in LATE_CONV:
        for p in g.get("part", []):
            parts[int(p["milestone"][1:])] += 1
    elif gid in LATE_KILL:
        kills[int(g["decided"][1:])] += 1
        if g.get("scope_kind") == "clause":
            for rr in g.get("reread", []):
                kills[int(rr[1:])] += 1

exp_parts = [8, 12, 23, 21, 16, 3, 4, 0, 3]
exp_kills = [0, 1, 4, 6, 9, 0, 4, 0, 2]
print(f"DIGEST {sha}")
for m in range(9):
    print(f"METRIC late_conv_parts_M{m} {parts[m]} {exp_parts[m]} parts")
for m in range(9):
    print(f"METRIC late_kill_decisions_M{m} {kills[m]} {exp_kills[m]} decisions")
PY
)"
_n_metrics=0
while read -r _tag _a _b _c _d; do
  [ -n "${_tag}" ] || continue
  if [ "${_tag}" = "DIGEST" ]; then
    e2e_metric "gates_toml_sha256" "${_a}" "sha256" --observe
  elif [ "${_tag}" = "METRIC" ]; then
    e2e_metric "${_a}" "${_b}" "${_d}" "==" "${_c}"
    _n_metrics=$((_n_metrics + 1))
  fi
done <<EOF
${_metrics_out}
EOF
e2e_assert_eq "exit_metrics_logged" "${_n_metrics}" "18" --gate "GATE-GAUNT-10"

# ---------------------------------------------------------------------------
# Step 4: five planted faults, each caught by its owning check naming the row
# ---------------------------------------------------------------------------
e2e_step "negative_controls" "Plant omitted late gate, missing kill decided, truncated brief, KILL-EXPODOMAIN collision, and unblocked two-claim row"

# (a) Omitted late gate -> caught by late_counts naming GATE-WS-05 (RC-33: missing from exit report -> GATE-GAUNT-02).
e2e_expect_caught "plant_omitted_late_gate" --gate "GATE-GAUNT-02" --cx "RC-33" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
  "FROB_GATES_FILE=${OMITTED_TOML}" \
  cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --lib -- register::late::tests::late_counts --exact
_caught="0"
if [ "${E2E_LAST_EXIT}" = "101" ] \
  && _combined_output | grep -F "late::tests::late_counts ... FAILED" >/dev/null \
  && _combined_output | grep -F "GATE-WS-05" >/dev/null; then
  _caught="1"
fi
e2e_assert_eq "omitted_late_gate_caught_by_late_counts" "${_caught}" "1" --cx "RC-33"

# (b) Late kill gate with no decision point -> caught by the load (validate_register exits 3 naming KILL-FOIL).
e2e_expect_caught "plant_missing_kill_decided" --gate "GATE-GAUNT-10" --cx "RC-43" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
  cargo run --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --example validate_register -- \
    --file "${MISSING_DEC_TOML}"
_caught="0"
if [ "${E2E_LAST_EXIT}" = "3" ] \
  && _combined_output | grep -F "kill-missing-decided" >/dev/null \
  && _combined_output | grep -F "KILL-FOIL" >/dev/null; then
  _caught="1"
fi
e2e_assert_eq "missing_kill_decided_caught_by_load" "${_caught}" "1" --cx "RC-43"

# (c) Brief cut at §40.9's fixed width -> caught by no_truncated_brief naming GATE-SKEL-11 and RC-34.
e2e_expect_caught "plant_truncated_brief" --gate "GATE-GAUNT-10" --cx "RC-34" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
  "FROB_GATES_FILE=${TRUNCATED_TOML}" \
  cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --lib -- register::late::tests::no_truncated_brief --exact
_caught="0"
if [ "${E2E_LAST_EXIT}" = "101" ] \
  && _combined_output | grep -F "late::tests::no_truncated_brief ... FAILED" >/dev/null \
  && _combined_output | grep -F "GATE-SKEL-11" >/dev/null \
  && _combined_output | grep -F "RC-34" >/dev/null; then
  _caught="1"
fi
e2e_assert_eq "truncated_brief_caught_by_no_truncated_brief" "${_caught}" "1" --cx "RC-34"

# (d) KILL-EXPODOMAIN with Sensorium's section -> caught by name_collisions and load naming KILL-EXPODOMAIN (RC-35).
e2e_expect_caught "plant_expodomain_sensorium" --gate "GATE-GAUNT-10" --cx "RC-35" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
  "FROB_GATES_FILE=${EXPODOMAIN_TOML}" \
  cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --lib -- register::late::tests::name_collisions --exact
_caught="0"
if [ "${E2E_LAST_EXIT}" = "101" ] \
  && _combined_output | grep -F "late::tests::name_collisions ... FAILED" >/dev/null \
  && _combined_output | grep -F "KILL-EXPODOMAIN" >/dev/null \
  && _combined_output | grep -F "kill-name-collision" >/dev/null; then
  _caught="1"
fi
e2e_assert_eq "expodomain_sensorium_caught_by_name_collisions" "${_caught}" "1" --cx "RC-35"

# (e) Two-claim row entered not-run with no claim-reading detail -> caught by one_claim_or_blocked naming GATE-KIN-08.
e2e_expect_caught "plant_unblocked_two_claim" --gate "GATE-GAUNT-10" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
  "FROB_GATES_FILE=${UNBLOCKED_TOML}" \
  cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --lib -- register::late::tests::one_claim_or_blocked --exact
_caught="0"
if [ "${E2E_LAST_EXIT}" = "101" ] \
  && _combined_output | grep -F "late::tests::one_claim_or_blocked ... FAILED" >/dev/null \
  && _combined_output | grep -F "GATE-KIN-08" >/dev/null; then
  _caught="1"
fi
e2e_assert_eq "unblocked_two_claim_caught_by_one_claim_or_blocked" "${_caught}" "1"

# ---------------------------------------------------------------------------
# Evidence block ({claim: known-answer, class: Tested, tier: G0:host, determinism: D0, seed: 0})
# ---------------------------------------------------------------------------
e2e_metric "evidence_claim_known_answer" "1" "count" --observe
e2e_metric "evidence_class_tested" "1" "count" --observe
e2e_metric "evidence_tier_g0_host_d0_seed0" "0" "seed" --observe
e2e_gate "GATE-GAUNT-10"
e2e_gate "GATE-GAUNT-02"
