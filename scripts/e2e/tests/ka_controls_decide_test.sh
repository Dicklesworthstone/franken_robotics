#!/usr/bin/env bash
# Build-free self-test for `scripts/e2e/ka_controls_decide.sh` (`N38b-33`).
# Verifies:
#   1. Valid bash syntax and canonical e2e header matching `N38b-33`.
#   2. `--dry-run` exits 77 and prints all four steps.
#   3. `_enumerate_n38b33_controls_tsv` emits all 29 rows (4+1+11+8+2+3) and 36 controls
#      with 0 missing once controls.toml is updated.
#   4. `_resolve_n38b33_control_route` routes G0/G1/G2/G3 rows cleanly and preserves each
#      record's `crate/id` `FROB_PLANTED` spec verbatim.
#   5. `_extract_six_chapters_burndown_tsv` parses synthetic `obligations.json` cleanly.
#   6. Compile errors are rejected and never mistaken for caught mutations.
#   7. `_make_scratch_root` stages workspace manifests and `decide_controls.toml` cleanly.
#   8. Zero destructive commands outside scratch directories (AGENTS.md Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../../.." && pwd -P)"
TARGET="${REPO_ROOT}/scripts/e2e/ka_controls_decide.sh"

PASS=0
FAIL=0

ok()   { PASS=$((PASS + 1)); printf 'PASS: %s\n' "$1"; }
fail() { FAIL=$((FAIL + 1)); printf 'FAIL: %s\n' "$1" >&2; }

# 1. Syntax & header
if bash -n "${TARGET}"; then
  ok "bash -n syntax valid"
else
  fail "bash -n syntax invalid"
fi

if grep -Fq "# e2e: bead=N38b-33 milestone=M1 labels=gauntlet,registry gates=GATE-GAUNT-01,GATE-GAUNT-02 seed=0 timeout_s=600 needs=cpu plants=safe-side-count,two-first-records" "${TARGET}"; then
  ok "canonical e2e header matches N38b-33 spec"
else
  fail "canonical e2e header mismatch"
fi

# 2. --dry-run exits 77 and prints all 4 steps
_dry_out="$(mktemp "${TMPDIR:-/tmp}/n38b33-dry.XXXXXX")"
_dry_rc=0
bash "${TARGET}" --dry-run > "${_dry_out}" 2>&1 || _dry_rc=$?
if [ "${_dry_rc}" = "77" ] \
  && grep -Fq "step 1 (check)" "${_dry_out}" \
  && grep -Fq "step 2 (run)" "${_dry_out}" \
  && grep -Fq "step 3 (burn-down)" "${_dry_out}" \
  && grep -Fq "step 4 (plants)" "${_dry_out}"; then
  ok "--dry-run exits 77 with all four steps"
else
  fail "--dry-run failed (rc=${_dry_rc})"
fi

# 3. Source helpers in library-only mode
export FROB_E2E_LIB_ONLY=1
# shellcheck source=scripts/e2e/ka_controls_decide.sh
source "${TARGET}"

_tsv_file="$(mktemp "${TMPDIR:-/tmp}/n38b33-tsv.XXXXXX")"
_enumerate_n38b33_controls_tsv "${REPO_ROOT}" > "${_tsv_file}"

_total_lines="$(wc -l < "${_tsv_file}" | tr -d ' ')"
_unique_kas="$(cut -f1 "${_tsv_file}" | sort -u | wc -l | tr -d ' ')"
_missing_cnt="$(awk -F'\t' '$7 == "missing" { c++ } END { print c+0 }' "${_tsv_file}")"
_reflex_kas="$(awk -F'\t' '$2 == "Reflex" { print $1 }' "${_tsv_file}" | sort -u | wc -l | tr -d ' ')"
_cortex_kas="$(awk -F'\t' '$2 == "Cortex" { print $1 }' "${_tsv_file}" | sort -u | wc -l | tr -d ' ')"
_arena_kas="$(awk -F'\t' '$2 == "Arena" { print $1 }' "${_tsv_file}" | sort -u | wc -l | tr -d ' ')"
_augur_kas="$(awk -F'\t' '$2 == "Augur" { print $1 }' "${_tsv_file}" | sort -u | wc -l | tr -d ' ')"
_autopsy_kas="$(awk -F'\t' '$2 == "Autopsy" { print $1 }' "${_tsv_file}" | sort -u | wc -l | tr -d ' ')"
_atelier_kas="$(awk -F'\t' '$2 == "Atelier" { print $1 }' "${_tsv_file}" | sort -u | wc -l | tr -d ' ')"
_m1_cnt="$(awk -F'\t' '$5 == "M1" { c++ } END { print c+0 }' "${_tsv_file}")"

if [ "${_total_lines}" = "36" ] && [ "${_unique_kas}" = "29" ] && [ "${_missing_cnt}" = "0" ]; then
  ok "enumerated 29 unique KA rows and 36 registered control records with 0 missing"
else
  fail "enumeration mismatch: lines=${_total_lines} kas=${_unique_kas} missing=${_missing_cnt}"
fi

if [ "${_reflex_kas}" = "4" ] && [ "${_cortex_kas}" = "1" ] && [ "${_arena_kas}" = "11" ] \
  && [ "${_augur_kas}" = "8" ] && [ "${_autopsy_kas}" = "2" ] && [ "${_atelier_kas}" = "3" ]; then
  ok "exact chapter counts 4, 1, 11, 8, 2, 3"
else
  fail "chapter counts mismatch: ${_reflex_kas},${_cortex_kas},${_arena_kas},${_augur_kas},${_autopsy_kas},${_atelier_kas}"
fi

if [ "${_m1_cnt}" = "17" ]; then
  ok "exact 17 M1-due controls (10 Arena first + KA-613 second + KA-636 + KA-657 x2 + KA-658 x2 + KA-694)"
else
  fail "expected 17 M1-due controls, got ${_m1_cnt}"
fi

# 4. Route resolution across G0, G1, G2, G3
_r_g0="$(_resolve_n38b33_control_route mutation frob-conformance/nc-2688 KA-694 NC-2688)"
_r_g1="$(_resolve_n38b33_control_route mutation frob-conformance/nc-0399 KA-613 NC-0399)"
_r_g2="$(_resolve_n38b33_control_route mutation frob-conformance/nc-2683 KA-658 NC-2683)"
_r_g3="$(_resolve_n38b33_control_route mutation frob-conformance/nc-2671 KA-617 NC-2671)"

if [ "${_r_g0}" = "$(printf 'tier-target\tfrob-conformance\tg0_laws\tKA-694\tfrob-conformance/nc-2688')" ] \
  && [ "${_r_g1}" = "$(printf 'tier-target\tfrob-conformance\tg1_known_answers\tKA-613\tfrob-conformance/nc-0399')" ] \
  && [ "${_r_g2}" = "$(printf 'tier-target\tfrob-conformance\tg2_parity\tKA-658\tfrob-conformance/nc-2683')" ] \
  && [ "${_r_g3}" = "$(printf 'tier-target\tfrob-conformance\tg3_metamorphic\tKA-617\tfrob-conformance/nc-2671')" ]; then
  ok "G0/G1/G2/G3 tier routing preserves FROB_PLANTED crate/id specs verbatim"
else
  fail "tier routing mismatch: g0=${_r_g0} g1=${_r_g1} g2=${_r_g2} g3=${_r_g3}"
fi

# 5. Burn-down extractor parses synthetic obligations.json for all 6 chapters
_syn_oblig="$(mktemp "${TMPDIR:-/tmp}/n38b33-oblig.XXXXXX")"
cat > "${_syn_oblig}" <<'JSON'
{
  "by_chapter": [
    {"chapter": "Reflex",  "rows_total": 18, "columns": {"control": 0}, "due_by_m3": {"control": 0}},
    {"chapter": "Cortex",  "rows_total": 14, "columns": {"control": 0}, "due_by_m3": {"control": 0}},
    {"chapter": "Arena",   "rows_total": 31, "columns": {"control": 0}, "due_by_m3": {"control": 0}},
    {"chapter": "Augur",   "rows_total": 25, "columns": {"control": 0}, "due_by_m3": {"control": 0}},
    {"chapter": "Autopsy", "rows_total": 12, "columns": {"control": 0}, "due_by_m3": {"control": 0}},
    {"chapter": "Atelier", "rows_total": 20, "columns": {"control": 0}, "due_by_m3": {"control": 0}}
  ]
}
JSON
_bd_out="$(_extract_six_chapters_burndown_tsv "${_syn_oblig}")"
_bd_lines="$(printf '%s\n' "${_bd_out}" | wc -l | tr -d ' ')"
if [ "${_bd_lines}" = "6" ] && printf '%s\n' "${_bd_out}" | grep -Fq "$(printf 'Arena\t0\t0\t31')"; then
  ok "burn-down extractor parses all 6 chapters cleanly"
else
  fail "burn-down extractor failed: ${_bd_out}"
fi

# 6. Runtime catch verifiers distinguish compile errors from real runtime catches
_compile_err_out="$(mktemp "${TMPDIR:-/tmp}/n38b33-cerr.XXXXXX")"
_cerr_crate=frob-conformance
printf '%s\n' 'error[E0425]: cannot find function `foo`' \
  "error: could not compile \`${_cerr_crate}\` (lib) due to 1 previous error" > "${_compile_err_out}"

_tier_fail_out="$(mktemp "${TMPDIR:-/tmp}/n38b33-tfail.XXXXXX")"
cat > "${_tier_fail_out}" <<'TXT'
tier=G1 filter=KA-614 seed=0 stack_receipt=abc stack_dev=false build_identity=exact
  entry ka:KA-614@host [host]: fail diff=KA-614 failed: reports 0.04504 bound against exact 0.04573
receipt: target/gauntlet/receipts/0123.json
error: test failed, to rerun pass `-p frob-conformance --test g1_known_answers`
TXT

_plant_fail_out="$(mktemp "${TMPDIR:-/tmp}/n38b33-pfail.XXXXXX")"
cat > "${_plant_fail_out}" <<'TXT'
running 1 test
test reflex_to_atelier::probe_plant_safe_side_count ... FAILED
cannot-fail safe-side-count on KA-559
test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out
error: test failed, to rerun pass `-p frob-conformance --test control_obligations`
TXT

if ! _mutation_output_proves_runtime_catch "101" "KA-614" "${_compile_err_out}" \
  && _mutation_output_proves_runtime_catch "101" "KA-614" "${_tier_fail_out}" \
  && _plant_output_proves_catch "101" "reflex_to_atelier::probe_plant_safe_side_count" "cannot-fail" "${_plant_fail_out}"; then
  ok "runtime catch verifiers reject compile errors and accept real failures with Cargo footer"
else
  fail "runtime catch verifier mismatch"
fi

# 7. _make_scratch_root stages required manifests and decide_controls.toml
_scratch_test="$(mktemp -d "${TMPDIR:-/tmp}/n38b33-scratch.XXXXXX")"
_make_scratch_root "${_scratch_test}" "${REPO_ROOT}"
if [ -f "${_scratch_test}/Cargo.toml" ] \
  && [ -f "${_scratch_test}/crates/frob-conformance/registry/decide_controls.toml" ] \
  && [ -f "${_scratch_test}/crates/frob-conformance/src/planted.rs" ] \
  && [ -f "${_scratch_test}/crates/frob-conformance/src/lib.rs" ]; then
  ok "_make_scratch_root stages workspace manifests, decide_controls.toml, planted.rs, and lib.rs"
else
  fail "_make_scratch_root missing required files"
fi

# 8. Rule 6 hygiene and valid e2e_metric operator
if grep -En '(^|[[:space:];|&])(rm|unlink|rmdir)[[:space:]]' "${TARGET}" >/dev/null 2>&1; then
  fail "target script contains destructive command (Rule 6 violation)"
elif grep -Fq -- "--eq" "${TARGET}"; then
  fail "target script uses invalid --eq option"
else
  ok "Rule 6 hygiene and e2e_metric == syntax clean"
fi

# 9. Milestone comparison helper
if _milestone_le "M1" "M1" && ! _milestone_le "M2" "M1" && _milestone_le "M3" "M4"; then
  ok "milestone comparison helper handles M1..M6 due gating"
else
  fail "milestone comparison helper failed"
fi

printf 'SUMMARY: pass=%d fail=%d\n' "${PASS}" "${FAIL}"
[ "${FAIL}" = "0" ]
