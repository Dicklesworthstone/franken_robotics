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
# shellcheck disable=SC1090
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

R_C09="$(_resolve_construction_control_route "SPEC-C-09:ka-071" "mutation" "frob-algebra/ka-071" "KA-071")"
if [ "${R_C09}" = "$(printf 'law-suite\tfrob-algebra\tlaws_c09\t-\tka-071')" ]; then
  pass "SPEC-C-09:ka-071 routes to frob-algebra laws_c09 with '-' empty-filter placeholder"
else
  fail "unexpected SPEC-C-09:ka-071 route: ${R_C09}"
fi

R_C03="$(_resolve_construction_control_route "SPEC-C-03:ka-045" "mutation" "frob-algebra/ka-045" "KA-045")"
if [ "${R_C03}" = "$(printf 'law-suite\tfrob-algebra\tlaws_c03\t-\tka-045')" ]; then
  pass "SPEC-C-03:ka-045 routes to frob-algebra laws_c03 with '-' empty-filter placeholder"
else
  fail "unexpected SPEC-C-03:ka-045 route: ${R_C03}"
fi

# Regression test (RC2-43 #55169): verify Bash `IFS=$'\t' read` does NOT collapse an empty
# filter field into `_rfeats` for KA-045, KA-071, or a suite-wide law target without `::fn`.
_empty_filter_ok=1
for _case in \
  "SPEC-C-03:ka-045|frob-algebra/ka-045|KA-045|frob-algebra|laws_c03|ka-045|frob-algebra/ka-045" \
  "SPEC-C-09:ka-071|frob-algebra/ka-071|KA-071|frob-algebra|laws_c09|ka-071|frob-algebra/ka-071" \
  "frob-lie::tests::laws_c01|nc-0464|KA-039|frob-lie|laws_c01|nc-0464|frob-lie/nc-0464"; do
  IFS='|' read -r _ctgt _cfeat _cka _cexp_crate _cexp_suite _cexp_rfeats _cexp_spec <<< "${_case}"
  _cline="$(_resolve_construction_control_route "${_ctgt}" "mutation" "${_cfeat}" "${_cka}")"
  IFS="$(printf '\t')" read -r _tkind _tcrate _tsuite _tfilter _tfeats <<< "${_cline}"
  _tpargs="$(_resolve_construction_planted_args "${REPO_ROOT}" "${_tcrate}" "${_tfeats}")"
  IFS="$(printf '\t')" read -r _tcfeats _tpspec <<< "${_tpargs}"
  if [ "${_tkind}" != "law-suite" ] \
    || [ "${_tcrate}" != "${_cexp_crate}" ] \
    || [ "${_tsuite}" != "${_cexp_suite}" ] \
    || [ "${_tfilter}" != "-" ] \
    || [ "${_tfeats}" != "${_cexp_rfeats}" ] \
    || [ "${_tcfeats}" != "planted" ] \
    || [ "${_tpspec}" != "${_cexp_spec}" ]; then
    fail "empty-filter IFS read regression on ${_cka}: got (${_tkind}, ${_tcrate}, ${_tsuite}, ${_tfilter}, ${_tfeats}) planted=(${_tcfeats}, ${_tpspec})"
    _empty_filter_ok=0
  fi
done
if [ "${_empty_filter_ok}" = "1" ]; then
  pass "empty-filter routes (KA-045, KA-071, suite-wide law target) survive Bash IFS-tab read intact"
fi

# Regression test (RC2-43 #55169): _mutation_output_proves_runtime_catch accepts only real
# runtime test/tier failures and rejects compile errors, exit-97 aborts, and 0-test runs.
_SCRATCH_CATCH="${BIG_SCRATCH:-${TMPDIR:-/tmp}}/ka-controls-constructions-test-$$"
mkdir -p "${_SCRATCH_CATCH}"
cat > "${_SCRATCH_CATCH}/law_real_fail.out" <<'EOF'
running 7 tests
test s3_mass_support_equality ... FAILED
test result: FAILED. 6 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out
error: test failed, to rerun pass `-p frob-algebra --test laws_c03`
EOF
cat > "${_SCRATCH_CATCH}/law_compile_err.out" <<'EOF'
error[E0425]: cannot find value `x` in this scope
error: could not compile `frob-algebra` (test "laws_c03") due to 1 previous error
EOF
cat > "${_SCRATCH_CATCH}/law_exit97.out" <<'EOF'
running 7 tests
frob-planted: unknown or malformed selection: FROB_PLANTED=frob-algebra/ (crate `frob-algebra`; exit 97)
error: test failed, to rerun pass `-p frob-algebra --test laws_c03`
Caused by:
  process didn't exit successfully: `target/debug/deps/laws_c03` (exit status: 97)
EOF
cat > "${_SCRATCH_CATCH}/law_zero_tests.out" <<'EOF'
running 0 tests
test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 7 filtered out
EOF
cat > "${_SCRATCH_CATCH}/g1_real_fail.out" <<'EOF'
tier=G1 filter=GATE-MARROW-02 seed=0 stack_receipt=sr:abc stack_dev=false build_identity=dev-salt
  entry ka:KA-067@host [host]: fail projector not idempotent
  control NC-1268 (GATE-MARROW-02): caught
receipt: target/gauntlet/receipts/0000.json
error: test failed, to rerun pass `-p frob-conformance --test g1_known_answers`
EOF
cat > "${_SCRATCH_CATCH}/g1_wrong_ka.out" <<'EOF'
tier=G1 filter=GATE-MARROW-02 seed=0 stack_receipt=sr:abc stack_dev=false build_identity=dev-salt
  entry ka:KA-999@host [host]: fail unrelated
  control NC-1268 (GATE-MARROW-02): caught
receipt: target/gauntlet/receipts/0000.json
EOF
# Real g1-tier output from NC-1268 (KA-067 witnessed inside KA-258 diff after `: fail`).
cat > "${_SCRATCH_CATCH}/g1_nc1268_witness_diff.out" <<'EOF'
tier=G1 filter=GATE-MARROW-02 seed=0 stack_receipt=sr:abc stack_dev=false build_identity=dev-salt
  entry ka:KA-258@host [host]: fail diff=KA-258: KA-067 KA-249 C3 observed trace numerator -3-3*z, fixes mode one false, expected 3*z and true
  control NC-1268 (GATE-MARROW-02): caught
receipt: target/gauntlet/receipts/0000.json
EOF
cat > "${_SCRATCH_CATCH}/g1_nc1268_other_control.out" <<'EOF'
tier=G1 filter=GATE-MARROW-02 seed=0 stack_receipt=sr:abc stack_dev=false build_identity=dev-salt
  entry ka:KA-258@host [host]: fail diff=KA-258: KA-067 KA-249 C3 observed trace numerator -3-3*z, fixes mode one false, expected 3*z and true
  control NC-9999 (GATE-MARROW-02): caught
receipt: target/gauntlet/receipts/0000.json
EOF
cat > "${_SCRATCH_CATCH}/g1_nc1268_missing_ka.out" <<'EOF'
tier=G1 filter=GATE-MARROW-02 seed=0 stack_receipt=sr:abc stack_dev=false build_identity=dev-salt
  entry ka:KA-258@host [host]: fail diff=KA-258: KA-249 C3 observed trace numerator -3-3*z, fixes mode one false, expected 3*z and true
  control NC-1268 (GATE-MARROW-02): caught
receipt: target/gauntlet/receipts/0000.json
EOF
cat > "${_SCRATCH_CATCH}/g1_nc1268_missing_verdict.out" <<'EOF'
tier=G1 filter=GATE-MARROW-02 seed=0 stack_receipt=sr:abc stack_dev=false build_identity=dev-salt
  entry ka:KA-258@host [host]: fail diff=KA-258: KA-067 KA-249 C3 observed trace numerator -3-3*z, fixes mode one false, expected 3*z and true
receipt: target/gauntlet/receipts/0000.json
EOF
cat > "${_SCRATCH_CATCH}/g1_nc1268_ka_prefix_collision.out" <<'EOF'
tier=G1 filter=GATE-MARROW-02 seed=0 stack_receipt=sr:abc stack_dev=false build_identity=dev-salt
  entry ka:KA-258@host [host]: fail diff=KA-258: KA-0671 KA-249 C3 observed trace numerator -3-3*z
  control NC-1268 (GATE-MARROW-02): caught
receipt: target/gauntlet/receipts/0000.json
EOF

if _mutation_output_proves_runtime_catch "law-suite" "101" "KA-045" "${_SCRATCH_CATCH}/law_real_fail.out" "NC-1201" \
  && ! _mutation_output_proves_runtime_catch "law-suite" "101" "KA-045" "${_SCRATCH_CATCH}/law_compile_err.out" "NC-1201" \
  && ! _mutation_output_proves_runtime_catch "law-suite" "101" "KA-045" "${_SCRATCH_CATCH}/law_exit97.out" "NC-1201" \
  && ! _mutation_output_proves_runtime_catch "law-suite" "0" "KA-045" "${_SCRATCH_CATCH}/law_zero_tests.out" "NC-1201" \
  && _mutation_output_proves_runtime_catch "g1-tier" "101" "KA-067" "${_SCRATCH_CATCH}/g1_real_fail.out" "NC-1268" \
  && _mutation_output_proves_runtime_catch "g1-tier" "101" "KA-067" "${_SCRATCH_CATCH}/g1_nc1268_witness_diff.out" "NC-1268" \
  && ! _mutation_output_proves_runtime_catch "g1-tier" "101" "KA-067" "${_SCRATCH_CATCH}/law_compile_err.out" "NC-1268" \
  && ! _mutation_output_proves_runtime_catch "g1-tier" "101" "KA-067" "${_SCRATCH_CATCH}/g1_wrong_ka.out" "NC-1268" \
  && ! _mutation_output_proves_runtime_catch "g1-tier" "101" "KA-067" "${_SCRATCH_CATCH}/g1_nc1268_other_control.out" "NC-1268" \
  && ! _mutation_output_proves_runtime_catch "g1-tier" "101" "KA-067" "${_SCRATCH_CATCH}/g1_nc1268_missing_ka.out" "NC-1268" \
  && ! _mutation_output_proves_runtime_catch "g1-tier" "101" "KA-067" "${_SCRATCH_CATCH}/g1_nc1268_missing_verdict.out" "NC-1268" \
  && ! _mutation_output_proves_runtime_catch "g1-tier" "101" "KA-067" "${_SCRATCH_CATCH}/g1_nc1268_ka_prefix_collision.out" "NC-1268" \
  && ! _mutation_output_proves_runtime_catch "g1-tier" "101" "KA-067" "${_SCRATCH_CATCH}/g1_nc1268_witness_diff.out" ""; then
  pass "_mutation_output_proves_runtime_catch requires real test/tier failure, exact control verdict, and word-bounded KA on either side of : fail"
else
  fail "_mutation_output_proves_runtime_catch misclassified one or more synthetic outputs"
fi

R_C06="$(_resolve_construction_control_route "SPEC-C-06:ka-056" "mutation" "frob-algebra/ka-056" "KA-056")"
if [ "${R_C06}" = "$(printf 'law-suite\tfrob-algebra\tlaws_c06\ts1_projection_three_cases_exact\tka-056')" ]; then
  pass "SPEC-C-06:ka-056 routes to frob-algebra laws_c06::s1_projection_three_cases_exact"
else
  fail "unexpected SPEC-C-06:ka-056 route: ${R_C06}"
fi

R_C09_CONF="$(_resolve_construction_control_route "SPEC-C-09:ka-067" "mutation" "frob-conformance/ka-067" "KA-067")"
if [ "${R_C09_CONF}" = "$(printf 'g1-tier\tfrob-conformance\tg1_known_answers\tGATE-MARROW-02\tgauntlet-mutations,ka-067')" ]; then
  pass "SPEC-C-09:ka-067 routes to g1_known_answers GATE-MARROW-02 matching control_runner::mutation"
else
  fail "unexpected SPEC-C-09:ka-067 route: ${R_C09_CONF}"
fi

R_C12_DES="$(_resolve_construction_control_route "N10a-11:ka-077" "mutation" "frob-design/ka-077" "KA-077")"
if [ "${R_C12_DES}" = "$(printf 'law-suite\tfrob-design\tlaws_c12_budget\tb3_divergent_loop\tka-077')" ]; then
  pass "N10a-11:ka-077 routes to frob-design laws_c12_budget::b3_divergent_loop"
else
  fail "unexpected N10a-11:ka-077 route: ${R_C12_DES}"
fi

R_KA3="$(_resolve_construction_control_route "frob-conformance::control_runner::ka3_constructions::ka_176" "planted-input" "-" "KA-176")"
if printf '%s\n' "${R_KA3}" | grep -Fq 'control-runner'; then
  pass "planted-input KA3 control routes to control-runner"
else
  fail "unexpected KA3 route: ${R_KA3}"
fi

ENUM_OUT="$(_enumerate_construction_controls_tsv "${REPO_ROOT}")"
# Verify every runnable mutation control in live enumeration resolves to an existing test file
# and a declared Cargo.toml feature in its routed crate, matching control_runner/mutation.rs.
if python3 -B - "${REPO_ROOT}" "${TARGET}" <<'PY'
import pathlib, subprocess, sys

repo = pathlib.Path(sys.argv[1])
script = sys.argv[2]
sys.path.insert(0, str(repo / "scripts/lib"))
import planted_catalog as pc

catalog_index = pc.PlantedCatalogIndex.load(repo)
enum_raw = subprocess.check_output(
    ["bash", "-c", f'FROB_E2E_LIB_ONLY=1 source "{script}" && _enumerate_construction_controls_tsv "{repo}"'],
    text=True,
)
checked = 0
for line in enum_raw.splitlines():
    parts = line.split("\t")
    if len(parts) < 11:
        continue
    ka, role, _owner, _oms, _due, nc, state, kind, target, feat, _gate = parts[:11]
    if role == "open" or kind != "mutation":
        continue
    # Enforce two-way planted-catalog agreement on every registered construction mutation control.
    ok, actual, expected = catalog_index.check_control_state(
        {"id": nc, "seed": ka, "kind": kind, "target": target, "feature": feat, "state": state}
    )
    assert ok, f"{nc} ({ka}): unexpected state {actual} (expected {expected})"
    if state != "runnable":
        continue
    route_raw = subprocess.check_output(
        ["bash", "-c", f'FROB_E2E_LIB_ONLY=1 source "{script}" && _resolve_construction_control_route "$1" "$2" "$3" "$4"',
         "_", target, kind, feat, ka],
        text=True,
    ).strip()
    assert "\t\t" not in route_raw, f"{nc} ({ka}): consecutive tabs collapse under Bash IFS-tab read: {route_raw!r}"
    parts_route = route_raw.split("\t")
    assert len(parts_route) == 5 and all(parts_route), f"{nc} ({ka}): empty field in route: {parts_route!r}"
    rkind, rcrate, rsuite, rfilter, rfeats = parts_route
    test_file = repo / "crates" / rcrate / "tests" / f"{rsuite}.rs"
    assert test_file.is_file(), f"{nc} ({ka}): missing test target {test_file}"
    planted_raw = subprocess.check_output(
        ["bash", "-c", f'FROB_E2E_LIB_ONLY=1 source "{script}" && _resolve_construction_planted_args "$1" "$2" "$3"',
         "_", str(repo), rcrate, rfeats],
        text=True,
    ).strip()
    cargo_feats, planted_spec = planted_raw.split("\t")
    if planted_spec != "-":
        assert cargo_feats == "planted", f"{nc} ({ka}): expected cargo_feats=planted, got {cargo_feats}"
        assert "," not in planted_spec and "gauntlet-mutations" not in planted_spec, (
            f"{nc} ({ka}): malformed FROB_PLANTED={planted_spec}"
        )
        p_crate, p_id = planted_spec.split("/", 1)
        assert p_crate and p_id, f"{nc} ({ka}): empty crate or defect in FROB_PLANTED={planted_spec}"
        assert p_crate in catalog_index.catalogs and catalog_index.catalogs[p_crate].contains(p_id), (
            f"{nc} ({ka}): FROB_PLANTED={planted_spec} missing from crates/{p_crate}/src/planted.rs"
        )
    # Verify SPEC-C-09:ka-071 and SPEC-C-03:ka-045 emit `-` placeholder for empty filter,
    # and KA-067 / KA-075 / KA-078 resolve to clean FROB_PLANTED specs without gauntlet-mutations.
    if nc == "NC-2524":
        assert (rkind, rcrate, rsuite, rfilter, rfeats) == ("law-suite", "frob-algebra", "laws_c03", "-", "ka-045"), route_raw
        assert (cargo_feats, planted_spec) == ("planted", "frob-algebra/ka-045"), planted_raw
    if nc == "NC-1272":
        assert (rkind, rcrate, rsuite, rfilter, rfeats) == ("law-suite", "frob-algebra", "laws_c09", "-", "ka-071"), route_raw
        assert (cargo_feats, planted_spec) == ("planted", "frob-algebra/ka-071"), planted_raw
    if nc == "NC-1268":
        assert (cargo_feats, planted_spec) == ("planted", "frob-conformance/ka-067"), planted_raw
    if nc == "NC-0525":
        assert (cargo_feats, planted_spec) == ("planted", "frob-conformance/nc-0525"), planted_raw
    if nc == "NC-0532":
        assert (cargo_feats, planted_spec) == ("planted", "frob-conformance/nc-0532"), planted_raw
    checked += 1
assert checked >= 15, f"expected >= 15 runnable mutation controls, checked {checked}"
PY
then
  pass "all live runnable construction mutation routes resolve to real test files and declared features"
else
  fail "one or more live runnable construction mutation routes failed target/feature verification"
fi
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
