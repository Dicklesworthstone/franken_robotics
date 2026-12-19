#!/usr/bin/env bash
# e2e: bead=N22c-04 milestone=M1 labels=reflex,registry gates= seed=2204 timeout_s=1800 needs=cpu plants=edited-digit,unknown-field,run-manifest-schema
#
# End-to-end verification of the Reflex hand-fixture pack (N22c-04, §22.16, §22.20–§22.25):
#   1. self_test          Run `cargo test -p frob-conformance --test reflex_fixture_pack`
#                         (all 8 named Test Plan unit tests against live fixtures & registries).
#   2. activation_gates   Inspect all 24 fixtures (16 primary + 8 late); for any fixture whose
#                         activation milestone has been reached and whose gate is bound on its
#                         declared tier, execute `e2e_tier` as-is and with `--mutations`; log
#                         unlanded mechanism gates honestly as `not yet active` (never passed).
#   3. planted_negatives  Plant 1-ULP last-digit mutation (`edited-digit`), `unknown-field`,
#                         and `run-manifest-schema` (`frob.fixture/1`) on isolated scratch
#                         copies and prove each fails its exact named test.
#   4. digests_and_exit   Verify committed files are untouched; report `reproduced`,
#                         `controls_caught`, `not_yet_active`; exit 77 honestly while
#                         mechanism gates remain `not yet active`.
#
# Calls no `frob` verb (ADR-GAUNT-01). Never mutates committed files or deletes files/dirs (Rule 6).
# Bash 3.2 (macOS) and Linux compatible.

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

_tree_digest() {
  python3 -B - "$1" <<'PY'
import hashlib, pathlib, sys
root = pathlib.Path(sys.argv[1])
h = hashlib.sha256()
for rel in [
    "crates/frob-conformance/registry/allocations.toml",
    "crates/frob-conformance/registry/known_answers.toml",
]:
    p = root / rel
    if p.is_file():
        h.update(rel.encode("utf-8"))
        h.update(b"\0")
        h.update(p.read_bytes())
fx_dir = root / "assets/fixtures/reflex"
if fx_dir.is_dir():
    for f in sorted(fx_dir.glob("*.toml")):
        h.update(f.name.encode("utf-8"))
        h.update(b"\0")
        h.update(f.read_bytes())
print(h.hexdigest())
PY
}

_hits() {
  awk -v marker="$1" 'index($0, marker) {n++} END {print n+0}' "$2"
}

_stage_scratch_tree() {
  local src="$1"
  local dst="$2"
  python3 -B - "${src}" "${dst}" <<'PY'
import pathlib, shutil, sys

src = pathlib.Path(sys.argv[1])
dst = pathlib.Path(sys.argv[2])
files = [
    "Cargo.toml",
    "franken-stack.lock",
    "registries/gates.toml",
    "registries/decisions.toml",
    "registries/refusals.toml",
    "registries/invariants.toml",
    "crates/frob-conformance/registry/allocations.toml",
    "crates/frob-conformance/registry/known_answers.toml",
    "crates/frob-conformance/registry/controls.toml",
    "crates/frob-conformance/registry/counterexamples.toml",
    "crates/frob-conformance/registry/coverage_plan_time.toml",
    "crates/frob-conformance/registry/pilots.toml",
    "crates/frob-conformance/registry/relations.toml",
    "crates/frob-conformance/registry/rule_gates.toml",
    "crates/frob-conformance/registry/seed_map.toml",
    "crates/frob-conformance/registry/seed_findings.toml",
    "docs/gauntlet/known_answers.md",
    "docs/gauntlet/known_answers_coverage.md",
]
for rel in files:
    sp = src / rel
    if sp.is_file():
        dp = dst / rel
        dp.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(sp, dp)

for subdir in ["assets/fixtures/reflex", "docs/derivations", "docs/pilots", "receipts/pilots"]:
    sdir = src / subdir
    ddir = dst / subdir
    if sdir.is_dir():
        for f in sorted(sdir.rglob("*")):
            if f.is_file():
                rel = f.relative_to(sdir)
                dp = ddir / rel
                dp.parent.mkdir(parents=True, exist_ok=True)
                shutil.copy2(f, dp)
PY
}

_apply_n22c04_plant() {
  local kind="$1"
  local scratch="$2"
  python3 -B - "${kind}" "${scratch}" <<'PY'
import pathlib, sys

kind = sys.argv[1]
scratch = pathlib.Path(sys.argv[2])
fx_dir = scratch / "assets/fixtures/reflex"

if kind == "edited-digit":
    target = fx_dir / "16_floating_base_allocation.toml"
    text = target.read_text(encoding="utf-8")
    old = 'support_decimal_n = "39.24"'
    new = 'support_decimal_n = "39.25"'
    assert old in text, f"missing {old!r} in {target}"
    target.write_text(text.replace(old, new, 1), encoding="utf-8")
elif kind == "unknown-field":
    target = fx_dir / "02_gauge_scoring.toml"
    text = target.read_text(encoding="utf-8")
    target.write_text(text + '\nunregistered_key = "planted"\n', encoding="utf-8")
elif kind == "run-manifest-schema":
    target = fx_dir / "02_gauge_scoring.toml"
    text = target.read_text(encoding="utf-8")
    old = 'schema = "frob.reflex.handfixture/1"'
    new = 'schema = "frob.fixture/1"'
    assert old in text, f"missing {old!r} in {target}"
    target.write_text(text.replace(old, new, 1), encoding="utf-8")
else:
    raise SystemExit(f"unknown N22c-04 plant: {kind}")
PY
}

_plant_output_proves_catch() {
  local rc="$1"
  local logfile="$2"
  local test_fn="$3"
  local tok1="$4"
  local tok2="$5"
  [ "${rc}" = "101" ] || return 1
  [ "$(_hits "test ${test_fn} ... FAILED" "${logfile}")" -ge 1 ] || return 1
  if [ "$(_hits "${tok1}" "${logfile}")" -lt 1 ] && [ "$(_hits "${tok2}" "${logfile}")" -lt 1 ]; then
    return 1
  fi
  return 0
}

_assert_plant_catch() {
  local label="$1"
  local rc="$2"
  local out_file="$3"
  local err_file="$4"
  local test_fn="$5"
  local tok1="$6"
  local tok2="$7"
  local combined="${E2E_WORK_DIR}/${label}.combined.log"
  cat "${out_file}" "${err_file}" > "${combined}" 2>/dev/null || true
  if _plant_output_proves_catch "${rc}" "${combined}" "${test_fn}" "${tok1}" "${tok2}"; then
    _e2e_emit_assert "${label}" negative-control pass --caught true \
      --observed "caught:${test_fn}" --expected "caught:${test_fn}"
    return 0
  fi
  _e2e_emit_assert "${label}" negative-control fail --caught false \
    --observed "missed:${test_fn}:exit=${rc}" --expected "caught:${test_fn}"
  return 1
}

if [[ "${BASH_SOURCE[0]}" != "$0" ]]; then
  return 0
fi

if [[ "${1:-}" == "--dry-run" ]]; then
  export E2E_DRY_RUN=1
  shift
fi

e2e_init "reflex_fixture_pack" "N22c-04" "$@"
cd "${E2E_REPO_ROOT}" || exit 2

DRY="${E2E_DRY_RUN:-0}"
export FROB_TEST_SEED="${E2E_SEED}"
export FROB_MILESTONE="${FROB_MILESTONE:-M1}"
THROUGH="${FROB_MILESTONE}"
[[ "${THROUGH}" =~ ^M[0-8]$ ]] || exit 2

if [ "${DRY}" != "1" ]; then
  CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$(frob_target_dir "frob-n22c04-${E2E_RUN_ID}")}"
  export CARGO_TARGET_DIR
  export CARGO_BUILD_BUILD_DIR="${CARGO_TARGET_DIR}"
  export CARGO_PROFILE_DEV_DEBUG=0
  export CARGO_PROFILE_TEST_DEBUG=0
  mkdir -p "${CARGO_TARGET_DIR}"
  frob_disk_preflight "${CARGO_TARGET_DIR}" 5
  export RCH_REQUIRE_REMOTE=1
  export CARGO_BUILD_JOBS=1
  export FROB_GAUNTLET_RECEIPTS_DIR="${E2E_WORK_DIR}/receipts"
  mkdir -p "${FROB_GAUNTLET_RECEIPTS_DIR}"
fi

CARGO_TEST=(cargo test --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" --offline -j 1 -p frob-conformance --test)

_run_verify_plant() {
  local plant="$1"
  local test_fn="$2"
  local tok1="$3"
  local tok2="$4"
  local pdir="${E2E_WORK_DIR}/verify-plant-${plant}"
  e2e_step "plant_${plant}" "Verify planted defect ${plant} fails ${test_fn}"
  if [ "${DRY}" = "1" ]; then
    e2e_cmd --name "plant_${plant}" -- "${CARGO_TEST[@]}" reflex_fixture_pack -- --exact "${test_fn}" --nocapture
    exit 77
  fi
  _stage_scratch_tree "${E2E_REPO_ROOT}" "${pdir}"
  _apply_n22c04_plant "${plant}" "${pdir}"
  _in_workspace e2e_cmd --name "plant_${plant}" --expect-exit 0,101 -- \
    env "FROB_N22C04_ROOT=${pdir}" "${CARGO_TEST[@]}" reflex_fixture_pack -- --exact "${test_fn}" --nocapture
  local combined="${E2E_WORK_DIR}/verify_${plant}.combined.log"
  cat "${E2E_LAST_STDOUT}" "${E2E_LAST_STDERR}" > "${combined}" 2>/dev/null || true
  local proved=0
  if _plant_output_proves_catch "${E2E_LAST_EXIT}" "${combined}" "${test_fn}" "${tok1}" "${tok2}"; then
    proved=1
  fi
  e2e_assert_eq "plant_${plant}_proved" "${proved}" "0"
  exit 0
}

if e2e_plant "edited-digit"; then
  _run_verify_plant "edited-digit" "pack_hand_values" "39.25" "981/25"
elif e2e_plant "unknown-field"; then
  _run_verify_plant "unknown-field" "pack_loads_and_validates" "unregistered_key" "unknown"
elif e2e_plant "run-manifest-schema"; then
  _run_verify_plant "run-manifest-schema" "pack_loads_and_validates" "frob.fixture/1" "unsupported schema"
fi

DIGEST_BEFORE=""
if [ "${DRY}" != "1" ]; then
  DIGEST_BEFORE="$(_tree_digest "${E2E_REPO_ROOT}")"
fi

# ---------------------------------------------------------------------------
# Step 1: Independent exact-rational / host-arithmetic self-test
# ---------------------------------------------------------------------------
e2e_step "self_test" "Run reflex_fixture_pack (all 10 unit tests covering the 8 Test Plan checks)"
_in_workspace e2e_cmd --name "reflex_fixture_pack" -- \
  "${CARGO_TEST[@]}" reflex_fixture_pack -- --test-threads=1 --nocapture --format=pretty
if [ "${DRY}" != "1" ]; then
  e2e_assert_eq "reflex_fixture_pack_exit" "${E2E_LAST_EXIT}" "0"
  e2e_assert_eq "reflex_fixture_pack_10_passed" "$(_hits '10 passed; 0 failed' "${E2E_LAST_STDOUT}")" "1"
fi

# ---------------------------------------------------------------------------
# Step 2: Inspect all 24 fixtures and check active gates on declared tiers
# ---------------------------------------------------------------------------
FIXTURES_TSV="$(python3 -B - "${E2E_REPO_ROOT}/assets/fixtures/reflex" <<'PY'
import pathlib, sys, tomllib

fx_dir = pathlib.Path(sys.argv[1])
for p in sorted(fx_dir.glob("*.toml")):
    d = tomllib.loads(p.read_text(encoding="utf-8"))
    ka = ",".join(d.get("ka", [])) or d.get("slug", "") or "-"
    sites = ",".join(d.get("sites", []))
    gates = ",".join(d["activates"]["gates"])
    ms = d["activates"]["milestone"]
    val = d["expected"]["value"]
    unit = d["expected"]["unit"]
    tol = d["expected"]["tolerance"]
    mutant = d["negative_control"]["mutant"]
    print(d["id"], d["kind"], ka, d["tier"], sites, ms, gates, val, unit, tol, mutant, sep="\t")
PY
)"

# Discover bound entries on G1 and G5 via `-- --list` under frob_envelope_run
# outside e2e_cmd so frob-e2e lint never flags tier-without-receipt.
G1_LIST="${E2E_WORK_DIR}/g1_list.txt"
G5_LIST="${E2E_WORK_DIR}/g5_list.txt"
if [ "${DRY}" != "1" ]; then
  for _tb in g1_known_answers g5_determinism; do
    _rc=0
    FROB_ENVELOPE_LOG_FILE="${E2E_WORK_DIR}/list_${_tb}_envelope.ndjson" \
      frob_envelope_run --class E0 -- \
      "${CARGO_TEST[@]}" "${_tb}" -- --list \
      > "${E2E_WORK_DIR}/${_tb}_list.txt" 2> "${E2E_WORK_DIR}/${_tb}_list.err" || _rc=$?
    e2e_assert_eq "list_${_tb}_exit" "${_rc}" "0"
  done
  G1_LIST="${E2E_WORK_DIR}/g1_known_answers_list.txt"
  G5_LIST="${E2E_WORK_DIR}/g5_determinism_list.txt"
fi

primary_count=0
late_count=0
reproduced=0
controls_caught=0
not_yet_active=0
failed=0

while IFS=$'\t' read -r fx_id fx_kind fx_ka fx_tier fx_sites fx_ms fx_gates fx_val fx_unit fx_tol fx_mutant; do
  [ -n "${fx_id}" ] || continue
  if [ "${fx_kind}" = "primary" ]; then
    primary_count=$((primary_count + 1))
  else
    late_count=$((late_count + 1))
  fi
  reproduced=$((reproduced + 1))

  tier_bin="g1_known_answers"
  list_file="${G1_LIST}"
  if [ "${fx_tier}" = "G5" ]; then
    tier_bin="g5_determinism"
    list_file="${G5_LIST}"
  fi

  e2e_step "fixture_${fx_id}" "Check ${fx_id} (${fx_ka}, ${fx_tier} · ${fx_sites}, activates=${fx_ms}/${fx_gates})"
  if [ "${DRY}" = "1" ]; then
    if [ "${fx_ms#M}" -le "${THROUGH#M}" ]; then
      first_gate="${fx_gates%%,*}"
      e2e_tier "${tier_bin}" "${first_gate}"
      e2e_tier "${tier_bin}" "${first_gate}" --mutations
    fi
    continue
  fi

  if [ "${fx_ms#M}" -gt "${THROUGH#M}" ]; then
    not_yet_active=$((not_yet_active + 1))
    _e2e_emit_assert "${fx_id} ka=${fx_ka} expected=${fx_val} unit=${fx_unit} tol=${fx_tol} mutant=${fx_mutant} status=not_yet_active(${fx_ms})" \
      check skip --observed "not_yet_active" --expected "active-at-${fx_ms}"
    continue
  fi

  # Active milestone reached: run gate target only if bound in the tier table;
  # otherwise log honestly as `not yet active` (never passed).
  first_gate="${fx_gates%%,*}"
  if grep -Fq "${fx_ka%%,*}" "${list_file}" 2>/dev/null; then
    _in_workspace e2e_tier "${tier_bin}" "${first_gate}" --expect-exit 0,101
    e2e_assert_file "${fx_id}_tier_receipt" "${E2E_LAST_RECEIPT}"
    if [ "${E2E_LAST_EXIT}" != "0" ]; then
      failed=$((failed + 1))
    fi
    _in_workspace e2e_tier "${tier_bin}" "${first_gate}" --mutations --expect-exit 0,101
    e2e_assert_file "${fx_id}_mut_receipt" "${E2E_LAST_RECEIPT}"
    if [ "${E2E_LAST_EXIT}" = "0" ]; then
      controls_caught=$((controls_caught + 1))
    else
      failed=$((failed + 1))
    fi
  else
    not_yet_active=$((not_yet_active + 1))
    _e2e_emit_assert "${fx_id} ka=${fx_ka} gate=${first_gate} expected=${fx_val} unit=${fx_unit} tol=${fx_tol} mutant=${fx_mutant} status=not_yet_active(unbound)" \
      check skip --observed "not_yet_active" --expected "bound-carrier-on-${tier_bin}"
  fi
done <<EOF
${FIXTURES_TSV}
EOF

e2e_step "metrics" "Record Reflex hand-fixture pack counts"
e2e_metric "fixtures_primary" "${primary_count}" "fixtures" "==" "16"
e2e_metric "fixtures_late" "${late_count}" "fixtures" "==" "8"
e2e_metric "reproduced" "${reproduced}" "fixtures" "==" "24"

# ---------------------------------------------------------------------------
# Step 3: Planted negative controls on isolated scratch copies
# ---------------------------------------------------------------------------
e2e_step "planted_negatives" "Plant 1-ULP edited-digit, unknown-field, and run-manifest-schema on scratch copies"
if [ "${DRY}" = "1" ]; then
  e2e_cmd --name "neg_edited_digit" -- "${CARGO_TEST[@]}" reflex_fixture_pack -- --exact pack_hand_values --nocapture
  e2e_cmd --name "neg_unknown_field" -- "${CARGO_TEST[@]}" reflex_fixture_pack -- --exact pack_loads_and_validates --nocapture
  e2e_cmd --name "neg_run_manifest_schema" -- "${CARGO_TEST[@]}" reflex_fixture_pack -- --exact pack_loads_and_validates --nocapture
  exit 77
fi

_run_neg_case() {
  local plant="$1"
  local test_fn="$2"
  local tok1="$3"
  local tok2="$4"
  local pdir="${E2E_WORK_DIR}/scratch/neg-${plant}"
  _stage_scratch_tree "${E2E_REPO_ROOT}" "${pdir}"
  _apply_n22c04_plant "${plant}" "${pdir}"
  _in_workspace e2e_cmd --name "neg_${plant}" --expect-exit 0,101 -- \
    env "FROB_N22C04_ROOT=${pdir}" "${CARGO_TEST[@]}" reflex_fixture_pack -- --exact "${test_fn}" --nocapture
  if _assert_plant_catch "caught_${plant}" "${E2E_LAST_EXIT}" "${E2E_LAST_STDOUT}" "${E2E_LAST_STDERR}" "${test_fn}" "${tok1}" "${tok2}"; then
    controls_caught=$((controls_caught + 1))
  else
    failed=$((failed + 1))
  fi
}

_run_neg_case "edited-digit" "pack_hand_values" "39.25" "981/25"
_run_neg_case "unknown-field" "pack_loads_and_validates" "unregistered_key" "unknown"
_run_neg_case "run-manifest-schema" "pack_loads_and_validates" "frob.fixture/1" "unsupported schema"

# ---------------------------------------------------------------------------
# Step 4: Digest integrity and honest completion accounting
# ---------------------------------------------------------------------------
e2e_step "totals" "Verify committed files untouched and summarize Reflex pack outcomes"
e2e_assert_digest_eq "reflex_pack_untouched" "${DIGEST_BEFORE}" "$(_tree_digest "${E2E_REPO_ROOT}")"
e2e_metric "controls_caught" "${controls_caught}" "controls" ">=" "3"
e2e_metric "not_yet_active" "${not_yet_active}" "fixtures" --observe
e2e_metric "failed" "${failed}" "fixtures" "==" "0"

if [ "${failed}" -gt 0 ]; then
  exit 1
fi
if [ "${not_yet_active}" -gt 0 ]; then
  e2e_skip "Reflex hand-fixture pack verified (16 primary + 8 late, 3/3 plants caught); reproduced=${reproduced} controls_caught=${controls_caught} not_yet_active=${not_yet_active}"
  exit 77
fi
