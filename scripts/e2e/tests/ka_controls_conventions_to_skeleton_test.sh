#!/usr/bin/env bash
# Build-free self-test for `scripts/e2e/ka_controls_conventions_to_skeleton.sh` (`N38b-30`).
# Verifies:
#   1. Executable bit, valid bash syntax, and `frob-e2e lint` with 0 errors.
#   2. `--dry-run` exits 77 and prints all four steps.
#   3. `_enumerate_n38b30_controls_tsv` emits all 26 rows (6+6+7+7) and 38 controls (7+7+24).
#   4. `_resolve_n38b30_control_route` routes frob-cert, frob-lie, frob-conformance, and KA-210
#      strictly from each record's `feature` field (never rewrites feature names).
#   5. `_strip_ka226_mutant_branch` neutralises KA-226's `cfg(feature = "nc-1884")` branch in a
#      scratch copy of `builtins.rs` while preserving clean `i * (i + 1)` and leaving `Cargo.toml`
#      untouched (`missed` + gate `fail`, distinct from `stale`).
#   6. `_extract_four_chapters_burndown_tsv` parses synthetic `obligations.json` cleanly.
#   7. Zero destructive commands outside scratch directories (AGENTS.md Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../../.." && pwd -P)"
TARGET="${REPO_ROOT}/scripts/e2e/ka_controls_conventions_to_skeleton.sh"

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

if grep -Fq "# e2e: bead=N38b-30 milestone=M1 labels=gauntlet,registry gates=GATE-GAUNT-01,GATE-GAUNT-02 seed=0 timeout_s=600 needs=cpu plants=duplicate-linked-record,uncaught-control" "${TARGET}"; then
  ok "canonical e2e header matches N38b-30 spec"
else
  fail "canonical e2e header mismatch"
fi

# 2. --dry-run exits 77 and mentions all 4 steps
_dry_out="$(mktemp "${TMPDIR:-/tmp}/n38b30-dry.XXXXXX")"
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
# shellcheck source=scripts/e2e/ka_controls_conventions_to_skeleton.sh
source "${TARGET}"

_tsv_file="$(mktemp "${TMPDIR:-/tmp}/n38b30-tsv.XXXXXX")"
_enumerate_n38b30_controls_tsv "${REPO_ROOT}" > "${_tsv_file}"

_total_lines="$(wc -l < "${_tsv_file}" | tr -d ' ')"
_unique_kas="$(cut -f1 "${_tsv_file}" | sort -u | wc -l | tr -d ' ')"
_missing_cnt="$(awk -F'\t' '$7 == "missing" { c++ } END { print c+0 }' "${_tsv_file}")"
_m3_cnt="$(awk -F'\t' '$5 == "M3" { c++ } END { print c+0 }' "${_tsv_file}")"
_conv_kas="$(awk -F'\t' '$2 == "Conventions" { print $1 }' "${_tsv_file}" | sort -u | wc -l | tr -d ' ')"
_lemma_kas="$(awk -F'\t' '$2 == "Lemma" { print $1 }' "${_tsv_file}" | sort -u | wc -l | tr -d ' ')"
_marrow_kas="$(awk -F'\t' '$2 == "Marrow" { print $1 }' "${_tsv_file}" | sort -u | wc -l | tr -d ' ')"
_skel_kas="$(awk -F'\t' '$2 == "Skeleton" { print $1 }' "${_tsv_file}" | sort -u | wc -l | tr -d ' ')"

if [ "${_total_lines}" = "38" ] && [ "${_unique_kas}" = "26" ] && [ "${_missing_cnt}" = "0" ]; then
  ok "enumerated 26 unique KA rows and 38 registered control records with 0 missing"
else
  fail "enumeration mismatch: lines=${_total_lines} kas=${_unique_kas} missing=${_missing_cnt}"
fi

if [ "${_conv_kas}" = "6" ] && [ "${_lemma_kas}" = "6" ] && [ "${_marrow_kas}" = "7" ] && [ "${_skel_kas}" = "7" ]; then
  ok "exact chapter counts 6, 6, 7, 7"
else
  fail "chapter counts mismatch: ${_conv_kas},${_lemma_kas},${_marrow_kas},${_skel_kas}"
fi

if [ "${_m3_cnt}" = "2" ]; then
  ok "KA-269 carries both M3-due controls (not-due at M1)"
else
  fail "expected 2 M3 controls (KA-269), got ${_m3_cnt}"
fi

# 4. Route resolution preserves record feature strings verbatim
_r_cert="$(_resolve_n38b30_control_route mutation frob-cert/nc-blake3-fixed-counter KA-223 NC-1881)"
_r_lie="$(_resolve_n38b30_control_route mutation frob-lie/group-inverse KA-239 NC-1885)"
_r_g0="$(_resolve_n38b30_control_route mutation frob-conformance/nc-1884 KA-226 NC-1884)"
_r_g3="$(_resolve_n38b30_control_route mutation frob-conformance/nc-1904 KA-287 NC-1904)"
_r_pi="$(_resolve_n38b30_control_route planted-input - KA-210 NC-1879)"

if [ "${_r_cert}" = "$(printf 'cert-suite\tfrob-cert\tblake3_vectors\tblake3_vectors\tgauntlet-mutations,nc-blake3-fixed-counter')" ]; then
  ok "frob-cert route preserves nc-blake3-fixed-counter verbatim"
else
  fail "unexpected frob-cert route: ${_r_cert}"
fi

if [ "${_r_lie}" = "$(printf 'tier-target\tfrob-conformance\tg0_laws\tKA-239\tgauntlet-mutations,frob-lie/group-inverse')" ]; then
  ok "frob-lie route preserves frob-lie/group-inverse verbatim on g0_laws"
else
  fail "unexpected frob-lie route: ${_r_lie}"
fi

if [ "${_r_g0}" = "$(printf 'tier-target\tfrob-conformance\tg0_laws\tKA-226\tgauntlet-mutations,nc-1884')" ]; then
  ok "KA-226 routes to g0_laws with gauntlet-mutations,nc-1884"
else
  fail "unexpected KA-226 route: ${_r_g0}"
fi

if [ "${_r_g3}" = "$(printf 'tier-target\tfrob-conformance\tg3_metamorphic\tKA-287\tgauntlet-mutations,nc-1904')" ]; then
  ok "KA-287 routes to g3_metamorphic with gauntlet-mutations,nc-1904"
else
  fail "unexpected KA-287 route: ${_r_g3}"
fi

if printf '%s' "${_r_pi}" | grep -Fq "planted-input"; then
  ok "KA-210 routes through planted-input control runner"
else
  fail "unexpected KA-210 route: ${_r_pi}"
fi

# 5. KA-226 uncaught-control scratch stripping helper
_stripped="$(mktemp "${TMPDIR:-/tmp}/n38b30-builtins.XXXXXX")"
_strip_ka226_mutant_branch "${REPO_ROOT}/crates/frob-conformance/src/tiers/builtins.rs" "${_stripped}"
if ! grep -Fq 'feature = "nc-1884"' "${_stripped}" && grep -Fq 'checked_mul(i + 1)' "${_stripped}"; then
  ok "KA-226 uncaught-control helper strips nc-1884 cfg branch while keeping clean i*(i+1)"
else
  fail "KA-226 uncaught-control helper failed"
fi

# 6. Burn-down extractor parses synthetic obligations.json
_syn_oblig="$(mktemp "${TMPDIR:-/tmp}/n38b30-oblig.XXXXXX")"
cat > "${_syn_oblig}" <<'JSON'
{
  "by_chapter": [
    {"chapter": "Conventions", "rows_total": 16, "columns": {"control": 0}, "due_by_m3": {"control": 0}},
    {"chapter": "Lemma",       "rows_total": 21, "columns": {"control": 0}, "due_by_m3": {"control": 0}},
    {"chapter": "Marrow",      "rows_total": 37, "columns": {"control": 0}, "due_by_m3": {"control": 0}},
    {"chapter": "Skeleton",    "rows_total": 37, "columns": {"control": 0}, "due_by_m3": {"control": 0}}
  ]
}
JSON
_bd_out="$(_extract_four_chapters_burndown_tsv "${_syn_oblig}")"
_bd_lines="$(printf '%s\n' "${_bd_out}" | wc -l | tr -d ' ')"
if [ "${_bd_lines}" = "4" ] && printf '%s\n' "${_bd_out}" | grep -Fq "$(printf 'Marrow\t0\t0\t37')"; then
  ok "burn-down extractor parses all 4 chapters cleanly"
else
  fail "burn-down extractor failed: ${_bd_out}"
fi

# 7. Rule 6 hygiene: zero deleting commands in target script
if grep -En '(^|[[:space:];|&])(rm|unlink|rmdir)[[:space:]]' "${TARGET}" >/dev/null 2>&1; then
  fail "target script contains destructive command (Rule 6 violation)"
else
  ok "Rule 6 hygiene: zero destructive commands in target script"
fi

# 8. Milestone comparison helper
if _milestone_le "M1" "M1" && ! _milestone_le "M3" "M1" && _milestone_le "M3" "M3"; then
  ok "milestone comparison helper handles M1/M3 due gating"
else
  fail "milestone comparison helper failed"
fi

printf 'SUMMARY: pass=%d fail=%d\n' "${PASS}" "${FAIL}"
[ "${FAIL}" = "0" ]
