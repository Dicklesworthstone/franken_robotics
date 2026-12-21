#!/usr/bin/env bash
# Build-free self-test for scripts/e2e/ka_controls_constructions.sh (N38b-29, STD-E2E).
# Verifies header metadata, dry-run exit 77, helper routing (Round-4 Note #1: record feature
# field used as written), 72-row enumeration, and bash 3.2 syntax cleanliness.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../../.." && pwd -P)"
TARGET="${REPO_ROOT}/scripts/e2e/ka_controls_constructions.sh"

PASS=0
FAIL=0
pass() { PASS=$((PASS + 1)); printf 'PASS: %s\n' "$1"; }
fail() { FAIL=$((FAIL + 1)); printf 'FAIL: %s\n' "$1" >&2; }

# 1. Syntax & executable bit.
if bash -n "${TARGET}"; then
  pass "ka_controls_constructions.sh passes bash -n"
else
  fail "ka_controls_constructions.sh syntax error"
fi

if [ -x "${TARGET}" ]; then
  pass "ka_controls_constructions.sh is executable"
else
  fail "ka_controls_constructions.sh not executable"
fi

# 2. STD-E2E header matches N38b-29 specification.
HEADER="$(sed -n '2p' "${TARGET}")"
if printf '%s\n' "${HEADER}" | grep -Fq 'bead=N38b-29' \
  && printf '%s\n' "${HEADER}" | grep -Fq 'milestone=M1' \
  && printf '%s\n' "${HEADER}" | grep -Fq 'labels=gauntlet,registry' \
  && printf '%s\n' "${HEADER}" | grep -Fq 'gates=GATE-GAUNT-01,GATE-GAUNT-02' \
  && printf '%s\n' "${HEADER}" | grep -Fq 'plants=unregistered-row,second-registered,coinciding-alternate'; then
  pass "STD-E2E header declares bead, milestone, labels, gates, and all 3 plants"
else
  fail "STD-E2E header mismatch: ${HEADER}"
fi

# 3. --dry-run exits 77 cleanly with no builds.
DRY_RC=0
DRY_OUT="$(bash "${TARGET}" --dry-run 2>&1)" || DRY_RC=$?
if [ "${DRY_RC}" = "77" ] && printf '%s\n' "${DRY_OUT}" | grep -Fq 'constructions'; then
  pass "--dry-run exits 77 cleanly"
else
  fail "--dry-run expected exit 77, got rc=${DRY_RC}: ${DRY_OUT}"
fi

# 4. Source pure helpers and test feature routing (Round-4 Note #1) + 72-row enumeration.
FROB_E2E_LIB_ONLY=1 source "${TARGET}"

R_LAW="$(_resolve_construction_control_route "frob-lie::tests::laws_c01::s2_closure_and_class" "mutation" "nc-0464" "KA-039")"
if [ "${R_LAW}" = "$(printf 'law-suite\tfrob-lie\tlaws_c01\ts2_closure_and_class\tnc-0464')" ]; then
  pass "law-suite route uses owning crate and record feature as written"
else
  fail "unexpected law-suite route: ${R_LAW}"
fi

R_CONF_LAW="$(_resolve_construction_control_route "frob-conformance::tests::laws_c12::s4_gear_law" "mutation" "nc-0532" "KA-078")"
if [ "${R_CONF_LAW}" = "$(printf 'law-suite\tfrob-conformance\tlaws_c12\ts4_gear_law\tgauntlet-mutations,nc-0532')" ]; then
  pass "frob-conformance law-suite adds gauntlet-mutations beside record feature"
else
  fail "unexpected frob-conformance law-suite route: ${R_CONF_LAW}"
fi

R_QUAL="$(_resolve_construction_control_route "SPEC-C-09:ka-071" "mutation" "frob-algebra/ka-071" "KA-071")"
if [ "${R_QUAL}" = "$(printf 'g1-tier\tfrob-conformance\tg1_known_answers\tKA-071\tgauntlet-mutations,frob-algebra/ka-071')" ]; then
  pass "qualified crate/feature (Round-4 Note #1) passed verbatim to g1_known_answers"
else
  fail "unexpected qualified feature route: ${R_QUAL}"
fi

R_KA3="$(_resolve_construction_control_route "frob-conformance::control_runner::ka3_constructions::ka_176" "planted-input" "-" "KA-176")"
if printf '%s\n' "${R_KA3}" | grep -Fq 'control-runner'; then
  pass "planted-input KA3 control routes to control-runner"
else
  fail "unexpected KA3 route: ${R_KA3}"
fi

ENUM_OUT="$(_enumerate_construction_controls_tsv "${REPO_ROOT}")"
UNIQUE_KAS="$(printf '%s\n' "${ENUM_OUT}" | awk -F'\t' '{print $1}' | sort -u | wc -l | tr -d ' ')"
if [ "${UNIQUE_KAS}" = "72" ]; then
  pass "live enumeration covers all 72 unique construction KA rows"
else
  fail "expected 72 unique KA rows in enumeration, got ${UNIQUE_KAS}"
fi

if printf '%s\n' "${ENUM_OUT}" | grep -Fq "$(printf 'KA-085\talternate\t')" \
  && printf '%s\n' "${ENUM_OUT}" | grep -Fq 'NC-0488'; then
  pass "accepted alternate NC-0488 on KA-085 appears in control enumeration"
else
  fail "accepted alternate NC-0488 missing from enumeration"
fi

if grep -Fq 'frob_target_dir' "${TARGET}" \
  && grep -Fq 'frob_disk_preflight' "${TARGET}" \
  && ! grep -Eq '(^|[[:space:];|&])(rm|rmdir|unlink)[[:space:]]' "${TARGET}"; then
  pass "ka_controls_constructions.sh honors Rules 2, 3, and 6 (frob_target_dir, disk preflight, zero deletes)"
else
  fail "ka_controls_constructions.sh violated Rules 2, 3, or 6"
fi

if bash "${REPO_ROOT}/scripts/e2e/run-all.sh" --script ka_controls_constructions --list | grep -Fq 'N38b-29'; then
  pass "run-all.sh --script ka_controls_constructions --list discovers N38b-29"
else
  fail "run-all.sh failed to discover ka_controls_constructions.sh"
fi

if [ -x "${REPO_ROOT}/scripts/e2e/lint.sh" ]; then
  if bash "${REPO_ROOT}/scripts/e2e/lint.sh" "${TARGET}"; then
    pass "STD-E2E lint.sh accepts ka_controls_constructions.sh"
  else
    fail "STD-E2E lint.sh rejected ka_controls_constructions.sh"
  fi
fi

printf 'SUMMARY: pass=%d fail=%d\n' "${PASS}" "${FAIL}"
[ "${FAIL}" -eq 0 ]
