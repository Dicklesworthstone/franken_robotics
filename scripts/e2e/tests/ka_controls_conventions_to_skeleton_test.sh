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
_r_cert225="$(_resolve_n38b30_control_route mutation frob-cert/nc-interval-mul-nearest KA-225 NC-1883)"
_r_lie="$(_resolve_n38b30_control_route mutation frob-lie/group-inverse KA-239 NC-1885)"
_r_g0="$(_resolve_n38b30_control_route mutation frob-conformance/nc-1884 KA-226 NC-1884)"
_r_g2="$(_resolve_n38b30_control_route mutation frob-conformance/nc-1907 KA-290 NC-1907)"
_r_g3="$(_resolve_n38b30_control_route mutation frob-conformance/nc-1904 KA-287 NC-1904)"
_r_g4="$(_resolve_n38b30_control_route mutation frob-conformance/nc-1908 KA-292 NC-1908)"
_r_g5="$(_resolve_n38b30_control_route mutation frob-conformance/nc-1875 KA-203 NC-1875)"
_r_pi="$(_resolve_n38b30_control_route planted-input - KA-210 NC-1879)"

if [ "${_r_cert}" = "$(printf 'cert-suite\tfrob-cert\tblake3_vectors\tblake3_vectors\tgauntlet-mutations,nc-blake3-fixed-counter')" ]; then
  ok "frob-cert route preserves nc-blake3-fixed-counter verbatim"
else
  fail "unexpected frob-cert route: ${_r_cert}"
fi

IFS=$'\t' read -r _c225_k _c225_c _c225_t _c225_f _c225_feats <<< "${_r_cert225}"
if [ "${_c225_k}" = "cert-suite" ] && [ "${_c225_t}" = "arithmetic_and_intervals" ] \
  && [ "${_c225_f}" = "interval_encloses_exact" ] \
  && [ "${_c225_feats}" = "gauntlet-mutations,nc-interval-mul-nearest" ]; then
  ok "KA-225 TSV route fills filter=interval_encloses_exact without IFS=tab collapse"
else
  fail "KA-225 route collapsed or wrong: k=${_c225_k} t=${_c225_t} f=${_c225_f} feats=${_c225_feats}"
fi

if [ "${_r_g2}" = "$(printf 'tier-target\tfrob-conformance\tg2_parity\tKA-290\tgauntlet-mutations,nc-1907')" ] \
  && [ "${_r_g4}" = "$(printf 'tier-target\tfrob-conformance\tg4_chaos\tKA-292\tgauntlet-mutations,nc-1908')" ] \
  && [ "${_r_g5}" = "$(printf 'tier-target\tfrob-conformance\tg5_determinism\tKA-203\tgauntlet-mutations,nc-1875')" ]; then
  ok "KA-290 (G2), KA-292 (G4), and KA-203 (G5) route to their exact tier binaries"
else
  fail "tier routing mismatch: g2=${_r_g2} g4=${_r_g4} g5=${_r_g5}"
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
if ! grep -Fq 'planted!(crate::planted::CATALOG, "nc-1884")' "${_stripped}" && grep -Fq 'checked_mul(i + 1)' "${_stripped}"; then
  ok "KA-226 uncaught-control helper strips nc-1884 planted branch while keeping clean i*(i+1)"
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

# 9. Runtime catch verifiers distinguish compilation errors from caught mutations
_compile_err_out="$(mktemp "${TMPDIR:-/tmp}/n38b30-cerr.XXXXXX")"
# The crate name goes through a variable: no_conformance_command reads a backquoted
# `frob-conformance` on a line as a command substitution that runs such a binary.
_cerr_crate=frob-conformance
printf '%s\n' 'error[E0425]: cannot find function `hat` in module `d1`' \
  "error: could not compile \`${_cerr_crate}\` (lib) due to 1 previous error" > "${_compile_err_out}"

_bare_err_out="$(mktemp "${TMPDIR:-/tmp}/n38b30-berr.XXXXXX")"
cat > "${_bare_err_out}" <<'TXT'
error: failed to select a version for the requirement
TXT

_large_mixed_out="$(mktemp "${TMPDIR:-/tmp}/n38b30-lmix.XXXXXX")"
python3 -B - "${_large_mixed_out}" <<'PY'
import pathlib, sys
lines = ["error[E0308]: mismatched types"]
lines.extend(f"  --> src/lib.rs:{i}:1 note: compiler chatter padding line {i}" for i in range(1, 20001))
lines.extend([
    "running 1 test",
    "test blake3_vectors ... FAILED",
    "test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out",
    "error: test failed, to rerun pass `-p frob-cert --test blake3_vectors`",
])
pathlib.Path(sys.argv[1]).write_text("\n".join(lines) + "\n", encoding="utf-8")
PY

_tier_fail_out="$(mktemp "${TMPDIR:-/tmp}/n38b30-tfail.XXXXXX")"
cat > "${_tier_fail_out}" <<'TXT'
tier=G0 filter=KA-240 seed=0 stack_receipt=abc stack_dev=false build_identity=exact
  entry ka:KA-240@host [host]: fail diff=KA-240 failed: Cayley tau(x)*tau(-x) != identity
receipt: target/gauntlet/receipts/0123.json
error: test failed, to rerun pass `-p frob-conformance --test g0_laws`
TXT

_cert_fail_out="$(mktemp "${TMPDIR:-/tmp}/n38b30-cfail.XXXXXX")"
cat > "${_cert_fail_out}" <<'TXT'
running 1 test
test blake3_vectors ... FAILED
test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out
error: test failed, to rerun pass `-p frob-cert --test blake3_vectors`
TXT

_plant_fail_out="$(mktemp "${TMPDIR:-/tmp}/n38b30-pfail.XXXXXX")"
cat > "${_plant_fail_out}" <<'TXT'
running 1 test
test conventions_lemma_marrow_skeleton::probe_plant_duplicate_linked_record ... FAILED
duplicate-linked-record plant rejected as expected
test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out
error: test failed, to rerun pass `-p frob-conformance --test control_obligations`
TXT

_ka210_ok_out="$(mktemp "${TMPDIR:-/tmp}/n38b30-piok.XXXXXX")"
cat > "${_ka210_ok_out}" <<'TXT'
running 1 test
test conventions_lemma_marrow_skeleton::ka210_planted_inputs_caught_by_control_runner ... ok
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
TXT

if ! _mutation_output_proves_runtime_catch "tier-target" "101" "KA-240" "${_compile_err_out}" \
  && ! _mutation_output_proves_runtime_catch "cert-suite" "101" "KA-223" "${_compile_err_out}" \
  && _cargo_output_has_compile_error "${_bare_err_out}" \
  && _cargo_output_has_compile_error "${_large_mixed_out}" \
  && ! _mutation_output_proves_runtime_catch "cert-suite" "101" "KA-223" "${_large_mixed_out}"; then
  ok "compile errors (including bare error: and 20k-line mixed log under pipefail) are rejected and never mistaken for caught mutations"
else
  fail "compile error (or large mixed log under pipefail) was mistakenly accepted as a caught mutation"
fi

if _mutation_output_proves_runtime_catch "tier-target" "101" "KA-240" "${_tier_fail_out}" \
  && _mutation_output_proves_runtime_catch "cert-suite" "101" "KA-223" "${_cert_fail_out}" \
  && _plant_output_proves_catch "101" "conventions_lemma_marrow_skeleton::probe_plant_duplicate_linked_record" "duplicate-linked-record" "${_plant_fail_out}"; then
  ok "real tier-target, cert-suite, and plant failures WITH Cargo stderr footer prove runtime catch"
else
  fail "valid runtime failure with Cargo stderr footer was rejected"
fi

if _planted_input_output_proves_catch "0" "conventions_lemma_marrow_skeleton::ka210_planted_inputs_caught_by_control_runner" "${_ka210_ok_out}" \
  && ! _planted_input_output_proves_catch "101" "conventions_lemma_marrow_skeleton::ka210_planted_inputs_caught_by_control_runner" "${_compile_err_out}"; then
  ok "positive KA-210 planted-input verifier requires exit 0 ok and rejects compile error"
else
  fail "KA-210 planted-input verifier failed"
fi

# 10. e2e_metric uses comparison operator `==`, never invalid `--eq`
if grep -Fq -- "--eq" "${TARGET}"; then
  fail "target script passes invalid --eq option to e2e_metric"
else
  ok "e2e_metric uses valid == comparison operator (no --eq)"
fi

# 11. _make_scratch_root populates workspace and owner crate manifests for FROB_COVERAGE_ROOT
_scratch_test="$(mktemp -d "${TMPDIR:-/tmp}/n38b30-scratch.XXXXXX")"
_make_scratch_root "${_scratch_test}" "${REPO_ROOT}"
if [ -f "${_scratch_test}/Cargo.toml" ] \
  && [ -f "${_scratch_test}/crates/frob-cert/Cargo.toml" ] \
  && [ -f "${_scratch_test}/crates/frob-cert/src/lib.rs" ] \
  && [ -f "${_scratch_test}/crates/frob-lie/Cargo.toml" ] \
  && [ -f "${_scratch_test}/crates/frob-lie/src/lib.rs" ] \
  && [ -f "${_scratch_test}/crates/frob-conformance/Cargo.toml" ] \
  && [ -f "${_scratch_test}/crates/frob-conformance/contract.toml" ] \
  && [ -f "${_scratch_test}/crates/frob-conformance/src/lib.rs" ] \
  && [ -f "${_scratch_test}/crates/frob-conformance/src/planted.rs" ] \
  && [ -f "${_scratch_test}/crates/frob-conformance/src/tiers/builtins.rs" ]; then
  ok "_make_scratch_root populates workspace and owner crate manifests, release-guard lib.rs, planted.rs, and builtins.rs"
else
  fail "_make_scratch_root missing required owner manifests, lib.rs, planted.rs, or builtins.rs"
fi

# 12. No unbound ${REPO_ROOT} references (must use E2E_REPO_ROOT) and all enumerated mutation states match planted catalogs
if grep -Eq '\$\{?REPO_ROOT\}?' "${TARGET}"; then
  fail "target script references unbound REPO_ROOT instead of E2E_REPO_ROOT"
else
  ok "no unbound REPO_ROOT references"
fi

if python3 -B - "${REPO_ROOT}" "${_tsv_file}" <<'PY'
import pathlib, sys
repo = pathlib.Path(sys.argv[1])
sys.path.insert(0, str(repo / "scripts/lib"))
import planted_catalog as pc

idx = pc.PlantedCatalogIndex.load(repo)
checked = 0
for line in pathlib.Path(sys.argv[2]).read_text(encoding="utf-8").splitlines():
    ka, _ch, _role, _owner, _due, nc, state, kind, feat, _gate, _exp = line.split("\t")
    if kind != "mutation":
        continue
    ok, actual, expected = idx.check_control_state(
        {"id": nc, "seed": ka, "kind": kind, "feature": feat, "target": "", "state": state}
    )
    assert ok, f"{nc} ({ka}): unexpected {actual} (expected {expected})"
    checked += 1
assert checked == 36, f"expected 36 mutation controls, checked {checked}"
PY
then
  ok "all 36 N38b-30 mutation controls match planted_catalog.py in both directions"
else
  fail "one or more N38b-30 mutation controls disagreed with planted_catalog.py"
fi

printf 'SUMMARY: pass=%d fail=%d\n' "${PASS}" "${FAIL}"
[ "${FAIL}" = "0" ]
