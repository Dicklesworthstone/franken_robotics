#!/usr/bin/env bash
# e2e: bead=N38b-29 milestone=M1 labels=gauntlet,registry gates=GATE-GAUNT-01,GATE-GAUNT-02 seed=0 timeout_s=1800 needs=cpu plants=unregistered-row,second-registered,coinciding-alternate
#
# End-to-end verification of the 72 construction known-answer rows printed without a stated
# negative control (`N38b-29`, `OPEN-GAUNT-3`, `GATE-GAUNT-01`, `GATE-GAUNT-02`):
#   1. `check`: runs `cargo test -p frob-conformance --test control_obligations -- constructions`
#      in an isolated scratch copy of the registries (`FROB_COVERAGE_ROOT`), emitting one
#      `assert` per landed row (registered record present, owner, loader rule passed) or one
#      `skip` with `open: owner <key> (<milestone>)` for unlanded owners.
#   2. `run`: for every landed row due by the current milestone, plants its registered control
#      (and any accepted alternate) using the control record's `feature` field as written
#      (Round-4 Note #1: `<crate>/<feature>` or bare `<feature>`, one control per build) across
#      G0/G1 targets and owning crate law suites (`laws_c<nn>`), emitting `negative-control`
#      lines for due runnable rows and `skip not-due` for future-due rows.
#   3. `burn-down`: reads the constructions row of `target/gauntlet/obligations.json` and emits
#      `rows_without_control` (unit `rows`, threshold `== 0` from M3 on, `--observe` before M3).
#   4. `plants`: verifies all three negative controls on isolated scratch copies:
#        - `unregistered-row` (`KA-150`'s `NC-1418` removed: reported `open: owner SPEC-C-30`
#          and fails the M3 burn-down rule)
#        - `second-registered` (alternate carrying `registered = true` beside owner: rejected)
#        - `coinciding-alternate` (`KA-176` alternate registered as duplicate record: rejected)
#
# Never mutates the live checkout or deletes files/directories (AGENTS.md Rule 6).
# Bash 3.2 (macOS) and Linux compatible.

set -euo pipefail

# ---------------------------------------------------------------------------
# Pure build-free helpers (sourceable with FROB_E2E_LIB_ONLY=1 for self-test)
# ---------------------------------------------------------------------------

# Parse a control record's target and `feature` field as written (Round-4 Note #1),
# matching `crates/frob-conformance/src/control_runner/mutation.rs::resolve_mutation_route`
# and `inspect_cargo_args`, and emit:
#   `<route_kind>\t<crate>\t<test_target>\t<test_filter>\t<features_csv>`.
_resolve_construction_control_route() {
  local target="$1" kind="$2" feature="$3" ka_id="$4"
  python3 -B - "${target}" "${kind}" "${feature}" "${ka_id}" <<'PY'
import re, sys

target, kind, feature, ka_id = [s.strip() for s in sys.argv[1:5]]
if kind != "mutation":
    print("control-runner\tfrob-conformance\tcontrol_obligations\tconstructions::runnable_due_controls_caught_and_future_not_due\t-")
    raise SystemExit(0)

# Extract crate/feature strictly from the record's `feature` field as written (never hardcode nc-nnnn).
if "/" in feature:
    feat_crate, feat_name = feature.split("/", 1)
    feat_crate = feat_crate.replace("_", "-")
else:
    feat_crate, feat_name = "", feature

if not feat_crate and target == "SPEC-C-12:cx-037" and feat_name == "cx-037":
    feat_crate = "frob-design"

# Match `control_runner/mutation.rs::resolve_mutation_route` catalogue target arms verbatim.
if feat_crate == "frob-conformance" and (target, feat_name) in {
    ("SPEC-C-09:ka-067", "ka-067"),
    ("N13-14:cx-122", "cx-122"),
    ("N13-18:M8", "M8"),
}:
    print(f"g1-tier\tfrob-conformance\tg1_known_answers\tGATE-MARROW-02\tgauntlet-mutations,{feat_name}")
    raise SystemExit(0)

if feat_crate == "frob-algebra" and feat_name in {"ka-043", "ka-044", "ka-045", "ka-046"} and target == f"SPEC-C-03:{feat_name}":
    print(f"law-suite\tfrob-algebra\tlaws_c03\t-\t{feat_name}")
    raise SystemExit(0)

if feat_crate == "frob-algebra" and feat_name in {"ka-066", "ka-068", "ka-069", "ka-070", "ka-071", "cx-032"} and target == f"SPEC-C-09:{feat_name}":
    print(f"law-suite\tfrob-algebra\tlaws_c09\t-\t{feat_name}")
    raise SystemExit(0)

if feat_crate == "frob-algebra" and target == f"SPEC-C-06:{feat_name}":
    c06_map = {
        "ka-055": "s7_pyramid_excess",
        "cx-026": "s7_pyramid_excess",
        "ka-056": "s1_projection_three_cases_exact",
        "negative-curvature": "s4_hessian_psd",
        "ka-057": "s6_factor_reuse_bound",
    }
    if feat_name in c06_map:
        print(f"law-suite\tfrob-algebra\tlaws_c06\t{c06_map[feat_name]}\t{feat_name}")
        raise SystemExit(0)

if feat_crate == "frob-design":
    c12_map = {
        ("N10a-11:ka-077", "ka-077"): "b3_divergent_loop",
        ("N10a-11:ka-079", "ka-079"): "b6_controls",
        ("N10a-11:ka-080", "ka-080"): "b5_two_finger_bus",
        ("SPEC-C-12:cx-037", "cx-037"): "b8_hash_only_reuse_refused",
    }
    if (target, feat_name) in c12_map:
        print(f"law-suite\tfrob-design\tlaws_c12_budget\t{c12_map[(target, feat_name)]}\t{feat_name}")
        raise SystemExit(0)

if target == "frob-cert::tests::schema::unknown_kind_consistent_hashes_rejects" and feat_crate == "frob-cert" and feat_name == "shortcut-accept-on-hashes":
    print("law-suite\tfrob-cert\tschema\tunknown_kind_consistent_hashes_rejects\tgauntlet-mutations,shortcut-accept-on-hashes")
    raise SystemExit(0)

m_law = re.match(r"^([a-zA-Z0-9_-]+)::tests::(laws_c\d+)(?:::(.+))?$", target)
if not m_law:
    m_law = re.match(r"^crates/([a-zA-Z0-9_-]+)/tests/(laws_c\d+)\.rs(?:::(.+))?$", target)
if m_law:
    crate = m_law.group(1).replace("_", "-")
    suite = m_law.group(2)
    fn_name = m_law.group(3) or "-"
    if crate in {"frob-conformance", "frob-cert"}:
        feats = f"gauntlet-mutations,{feat_name}"
    else:
        feats = feat_name
    print(f"law-suite\t{crate}\t{suite}\t{fn_name}\t{feats}")
    raise SystemExit(0)

# Tier target (`g1_known_answers` in frob-conformance) matching `inspect_cargo_args`.
if feat_crate and feat_crate != "frob-conformance":
    feat_arg = f"{feat_crate}/{feat_name}"
else:
    feat_arg = feat_name
print(f"g1-tier\tfrob-conformance\tg1_known_answers\t{ka_id}\tgauntlet-mutations,{feat_arg}")
PY
}

# Convert a resolved mutation route `(rcrate, rfeats)` into `(cargo_feats, planted_spec)`
# (`planted_spec` is `-` when a compile-time Cargo feature is used directly).
_resolve_construction_planted_args() {
  local repo_root="$1" rcrate="$2" rfeats="$3"
  python3 -B - "${repo_root}" "${rcrate}" "${rfeats}" <<'PY'
import pathlib, sys, tomllib

repo_root = pathlib.Path(sys.argv[1])
rcrate = sys.argv[2].strip()
rfeats = sys.argv[3].strip()

meta = {"default", "planted", "conformance", "gauntlet-mutations", "test-support", "testkit"}
parts = [p.strip() for p in rfeats.split(",") if p.strip() and p.strip() != "gauntlet-mutations"]
defect_tok = parts[-1] if parts else rfeats
if "/" in defect_tok:
    owner_crate, defect_id = defect_tok.split("/", 1)
    owner_crate = owner_crate.strip().replace("_", "-")
    defect_id = defect_id.strip()
else:
    owner_crate, defect_id = rcrate, defect_tok

def declared_features(crate: str) -> set[str]:
    mp = repo_root / "crates" / crate / "Cargo.toml"
    if not mp.is_file():
        return set()
    doc = tomllib.loads(mp.read_text(encoding="utf-8"))
    feats = doc.get("features", {})
    return set(feats.keys()) if isinstance(feats, dict) else set()

owner_feats = declared_features(owner_crate)
rcrate_feats = declared_features(rcrate)

if defect_id in owner_feats and defect_id not in meta:
    print(f"{rfeats}\t-")
elif "planted" in rcrate_feats:
    print(f"planted\t{owner_crate}/{defect_id}")
else:
    print(f"{rfeats}\t-")
PY
}

# Enumerate the 72 construction rows and their live control records in deterministic D0 TSV:
#   <ka>\t<status>\t<owner_bead>\t<owner_ms>\t<due>\t<nc_id>\t<state>\t<kind>\t<target>\t<feature>\t<gate>
_enumerate_construction_controls_tsv() {
  local repo_root="$1"
  python3 -B - "${repo_root}" <<'PY'
import pathlib, sys, tomllib

root = pathlib.Path(sys.argv[1])
spec = tomllib.loads((root / "crates/frob-conformance/registry/construction_controls.toml").read_text(encoding="utf-8"))
ka_doc = tomllib.loads((root / "crates/frob-conformance/registry/known_answers.toml").read_text(encoding="utf-8"))
ctrl_doc = tomllib.loads((root / "crates/frob-conformance/registry/controls.toml").read_text(encoding="utf-8"))

ka_by_id = {r["id"]: r for r in ka_doc["ka"] if r.get("id")}
ctrls_by_seed = {}
for c in ctrl_doc["control"]:
    ctrls_by_seed.setdefault(c["seed"], []).append(c)

for row in spec["row"]:
    kid = row["ka"]
    ka_row = ka_by_id.get(kid, {})
    due = ka_row.get("due", row["owner_milestone"])
    ka_nc_set = set(ka_row.get("control", {}).get("nc", []))
    seeded = ctrls_by_seed.get(kid, [])
    owners = [c for c in seeded if c["id"] in ka_nc_set]
    if not owners:
        print(f"{kid}\topen\t{row['owner_bead']}\t{row['owner_milestone']}\t{due}\t-\t-\t-\t-\t-\t-")
        continue
    for c in owners:
        state = c.get("state", "runnable")
        feat = c.get("feature", "") or "-"
        gate = (c.get("gate") or ["-"])[0]
        target_val = c.get("target", "") or "-"
        c_due = c.get("due", due)
        print(f"{kid}\tregistered\t{row['owner_bead']}\t{row['owner_milestone']}\t{c_due}\t{c['id']}\t{state}\t{c['kind']}\t{target_val}\t{feat}\t{gate}")
    alt_nc = row.get("alternate_nc")
    if row["disposition"] == "registered" and alt_nc:
        for c in seeded:
            if c["id"] == alt_nc:
                state = c.get("state", "runnable")
                feat = c.get("feature", "") or "-"
                gate = (c.get("gate") or ["-"])[0]
                target_val = c.get("target", "") or "-"
                c_due = c.get("due", due)
                print(f"{kid}\talternate\t{row['owner_bead']}\t{row['owner_milestone']}\t{c_due}\t{c['id']}\t{state}\t{c['kind']}\t{target_val}\t{feat}\t{gate}")
PY
}

# Extract the constructions row from `obligations.json` as `<all_open>\t<due_by_m3_open>\t<rows_total>`.
_extract_constructions_burndown_tsv() {
  local oblig_json="$1"
  python3 -B - "${oblig_json}" <<'PY'
import json, pathlib, sys
doc = json.loads(pathlib.Path(sys.argv[1]).read_text(encoding="utf-8"))
for ch in doc["by_chapter"]:
    if ch["chapter"] == "The constructions":
        print(f"{ch['columns']['control']}\t{ch['due_by_m3']['control']}\t{ch['rows_total']}")
        raise SystemExit(0)
raise SystemExit("The constructions chapter missing from obligations.json")
PY
}

_milestone_le() {
  local lhs="${1#M}" rhs="${2#M}"
  [ "${lhs}" -le "${rhs}" ]
}

_combined_output_file() {
  local dest="$1"
  : > "${dest}"
  if [ -n "${E2E_LAST_STDOUT:-}" ] && [ -f "${E2E_LAST_STDOUT}" ]; then
    cat "${E2E_LAST_STDOUT}" >> "${dest}"
  fi
  if [ -n "${E2E_LAST_STDERR:-}" ] && [ -f "${E2E_LAST_STDERR}" ]; then
    cat "${E2E_LAST_STDERR}" >> "${dest}"
  fi
}

_cargo_output_has_compile_error() {
  local out_file="$1"
  [ -f "${out_file}" ] || return 1
  # Single-process awk (no pipe, so set -o pipefail cannot mask a match).
  # Reject rustc compilation failures and frob-planted exit-97 aborts while
  # allowing Cargo's anchored runtime test-failure footer.
  awk '
    /^error: test failed, to rerun pass `/ { next }
    /^error:/ || /^error\[E[0-9]+\]:/ || /could not compile `/ || /aborting due to [0-9]+ previous error/ || /failed to compile/ || /frob-planted:/ || /\(exit status: 97\)/ {
      found = 1
      exit 0
    }
    END { exit(found ? 0 : 1) }
  ' "${out_file}"
}

_plant_output_proves_catch() {
  local exit_code="$1" test_fn="$2" expected_diag="$3" out_file="$4"
  [ "${exit_code}" = "101" ] || return 1
  [ -f "${out_file}" ] || return 1
  if _cargo_output_has_compile_error "${out_file}"; then
    return 1
  fi
  grep -Fq "test ${test_fn} ... FAILED" "${out_file}" || return 1
  grep -Fq "${expected_diag}" "${out_file}" || return 1
  return 0
}

# Verify a mutation run compiled and failed at runtime in an actual test (`law-suite`)
# or tier entry (`g1-tier`), never counting a compile error or exit-97 abort as caught.
_mutation_output_proves_runtime_catch() {
  local route_kind="$1" exit_code="$2" ka_id="$3" out_file="$4" nc_id="${5:-}"
  [ "${exit_code}" = "101" ] || return 1
  [ -f "${out_file}" ] || return 1
  if _cargo_output_has_compile_error "${out_file}"; then
    return 1
  fi
  case "${route_kind}" in
    law-suite)
      grep -Eq '^running [1-9][0-9]* tests?$' "${out_file}" || return 1
      grep -Eq '^test .+ \.\.\. FAILED$' "${out_file}" || return 1
      grep -Eq '^test result: FAILED\. [0-9]+ passed; [1-9][0-9]* failed;' "${out_file}" || return 1
      return 0
      ;;
    g1-tier)
      local failed_entries
      [ -n "${nc_id}" ] || return 1
      grep -Eq '^tier=G[0-5] ' "${out_file}" || return 1
      failed_entries="$(grep -E '^  entry .*: fail([[:space:]]|$)' "${out_file}" || true)"
      [ -n "${failed_entries}" ] || return 1
      printf '%s\n' "${failed_entries}" | grep -Eq "(^|[^0-9A-Za-z])${ka_id}([^0-9A-Za-z]|$)" || return 1
      grep -Eq "^  control ${nc_id} \([A-Z0-9-]+\): caught$" "${out_file}" || return 1
      grep -Eq '^receipt: ' "${out_file}" || return 1
      return 0
      ;;
    *)
      return 1
      ;;
  esac
}

_make_scratch_root() {
  local dst="$1"
  mkdir -p \
    "${dst}/crates/frob-conformance/registry" \
    "${dst}/crates/frob-conformance/tests/fixtures/ka_seed" \
    "${dst}/crates/frob-conformance/fixtures" \
    "${dst}/registries" \
    "${dst}/target/gauntlet"
  cp "${E2E_REPO_ROOT}/franken-stack.lock" "${dst}/franken-stack.lock"
  cp "${E2E_REPO_ROOT}/crates/frob-conformance/registry/coverage_plan_time.toml" \
    "${dst}/crates/frob-conformance/registry/coverage_plan_time.toml"
  cp "${E2E_REPO_ROOT}/crates/frob-conformance/registry/known_answers.toml" \
    "${dst}/crates/frob-conformance/registry/known_answers.toml"
  cp "${E2E_REPO_ROOT}/crates/frob-conformance/registry/controls.toml" \
    "${dst}/crates/frob-conformance/registry/controls.toml"
  cp "${E2E_REPO_ROOT}/crates/frob-conformance/registry/control_obligations_plan_time.toml" \
    "${dst}/crates/frob-conformance/registry/control_obligations_plan_time.toml"
  cp "${E2E_REPO_ROOT}/crates/frob-conformance/registry/construction_controls.toml" \
    "${dst}/crates/frob-conformance/registry/construction_controls.toml"
  cp "${E2E_REPO_ROOT}/registries/gates.toml" "${dst}/registries/gates.toml"
  if [ -f "${E2E_REPO_ROOT}/registries/milestones.toml" ]; then
    cp "${E2E_REPO_ROOT}/registries/milestones.toml" "${dst}/registries/milestones.toml"
  fi
  if [ -f "${E2E_REPO_ROOT}/crates/frob-conformance/registry/pilots.toml" ]; then
    cp "${E2E_REPO_ROOT}/crates/frob-conformance/registry/pilots.toml" \
      "${dst}/crates/frob-conformance/registry/pilots.toml"
  fi
  cp "${E2E_REPO_ROOT}/crates/frob-conformance/tests/fixtures/ka_seed/plan_time_835.toml" \
    "${dst}/crates/frob-conformance/tests/fixtures/ka_seed/plan_time_835.toml"
  if [ -d "${E2E_REPO_ROOT}/fixtures" ]; then
    ln -s "${E2E_REPO_ROOT}/fixtures" "${dst}/fixtures"
  fi
  if [ -d "${E2E_REPO_ROOT}/crates/frob-conformance/fixtures/ka3_controls" ]; then
    ln -s "${E2E_REPO_ROOT}/crates/frob-conformance/fixtures/ka3_controls" \
      "${dst}/crates/frob-conformance/fixtures/ka3_controls"
  fi
  if [ -d "${E2E_REPO_ROOT}/docs/derivations" ]; then
    mkdir -p "${dst}/docs"
    ln -s "${E2E_REPO_ROOT}/docs/derivations" "${dst}/docs/derivations"
  fi
  if [ -d "${E2E_REPO_ROOT}/docs/pilots" ]; then
    mkdir -p "${dst}/docs"
    ln -s "${E2E_REPO_ROOT}/docs/pilots" "${dst}/docs/pilots"
  fi
  if [ -d "${E2E_REPO_ROOT}/receipts/pilots" ]; then
    mkdir -p "${dst}/receipts"
    ln -s "${E2E_REPO_ROOT}/receipts/pilots" "${dst}/receipts/pilots"
  fi
}

if [ "${FROB_E2E_LIB_ONLY:-0}" = "1" ] || [ "${BASH_SOURCE[0]}" != "$0" ]; then
  # shellcheck disable=SC2317
  return 0 2>/dev/null || exit 0
fi

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

TARGET_MILESTONE="${E2E_THROUGH_MILESTONE:-${FROB_MILESTONE:-${E2E_MILESTONE:-M1}}}"
PASS_ARGS=()
while [ "$#" -gt 0 ]; do
  case "$1" in
    --dry-run)
      export E2E_DRY_RUN=1
      shift
      ;;
    M[0-8])
      TARGET_MILESTONE="$1"
      shift
      ;;
    *)
      PASS_ARGS=("${PASS_ARGS[@]}" "$1")
      shift
      ;;
  esac
done

case "${TARGET_MILESTONE}" in
  M[0-8]) ;;
  *)
    printf 'ka_controls_constructions.sh: invalid target milestone: %s (expected M0..M8)\n' "${TARGET_MILESTONE}" >&2
    exit 2
    ;;
esac

e2e_init "ka_controls_constructions" "N38b-29" ${PASS_ARGS[@]+"${PASS_ARGS[@]}"}
e2e_gate "GATE-GAUNT-01"
e2e_gate "GATE-GAUNT-02"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] ka_controls_constructions.sh (N38b-29) milestone=%s\n' "${TARGET_MILESTONE}"
  printf '[dry-run] step 1 (check): cargo test -p frob-conformance --test control_obligations -- constructions\n'
  printf '[dry-run] step 2 (run): due construction controls via record feature field (one per build) + ka3 runner\n'
  printf '[dry-run] step 3 (burn-down): constructions row of obligations.json (rows_without_control)\n'
  printf '[dry-run] step 4 (plants): unregistered-row, second-registered, coinciding-alternate\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "2"

MANIFEST="${E2E_REPO_ROOT}/Cargo.toml"
export CARGO_TARGET_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${CARGO_TARGET_DIR:-$(frob_target_dir ka-controls-constructions)}}"
CARGO_DIR="${CARGO_TARGET_DIR}"
MUT_DIR="$(frob_target_dir ka-controls-constructions-mut)"
SCRATCH_ROOT="${E2E_WORK_DIR}/scratch_registries"
mkdir -p "${CARGO_DIR}" "${MUT_DIR}"
_make_scratch_root "${SCRATCH_ROOT}"

CARGO_CONF=(cargo test --manifest-path "${MANIFEST}" --offline -j 1 --config profile.dev.debug=0 --config profile.test.debug=0 -p frob-conformance)

# ---------------------------------------------------------------------------
# Planted-defect mode (`--verify-plants`): run before Step 1 while zero asserts
# have passed so harness confirms each plant fails authentically.
# ---------------------------------------------------------------------------
if [ -n "${E2E_PLANT_FAILURE:-}" ]; then
  _plant="${E2E_PLANT_FAILURE}"
  _probe_fn=""
  _probe_diag=""
  _probe_gate="GATE-GAUNT-01"
  case "${_plant}" in
    unregistered-row)
      _probe_fn="constructions::probe_plant_unregistered_row"
      _probe_diag="open: owner SPEC-C-30"
      _probe_gate="GATE-GAUNT-02"
      ;;
    second-registered)
      _probe_fn="constructions::probe_plant_second_registered"
      _probe_diag="second-registered"
      _probe_gate="GATE-GAUNT-01"
      ;;
    coinciding-alternate)
      _probe_fn="constructions::probe_plant_coinciding_alternate"
      _probe_diag="coinciding-alternate"
      _probe_gate="GATE-GAUNT-01"
      ;;
    *)
      printf 'ka_controls_constructions.sh: unknown plant: %s\n' "${_plant}" >&2
      exit 2
      ;;
  esac

  e2e_step "plant_${_plant}" "Verify planted defect ${_plant} fails via ${_probe_fn}"
  e2e_cmd --name "plant_${_plant}" --expect-exit "101" -- \
    env "FROB_TEST_SEED=${E2E_SEED}" \
        "FROB_COVERAGE_ROOT=${SCRATCH_ROOT}" \
        "CARGO_TARGET_DIR=${CARGO_DIR}" \
        "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
        "CARGO_TERM_COLOR=never" \
    "${CARGO_CONF[@]}" --test control_obligations -- "${_probe_fn}" --ignored --exact --nocapture || true
  _out_file="${E2E_WORK_DIR}/plant_${_plant}.combined.out"
  _combined_output_file "${_out_file}"
  if _plant_output_proves_catch "${E2E_LAST_EXIT}" "${_probe_fn}" "${_probe_diag}" "${_out_file}"; then
    e2e_assert_eq "${_plant}:caught" "rejected:${_probe_diag}" "accepted" --gate "${_probe_gate}"
    exit 0
  fi
  e2e_assert_eq "${_plant}:driver_error" "exit=${E2E_LAST_EXIT}" "libtest_failure_with_diagnostic" --gate "${_probe_gate}"
  exit 2
fi

# ---------------------------------------------------------------------------
# Step 1: `check` — constructions unit tests + per-row assert / open skip
# ---------------------------------------------------------------------------
e2e_step "check" "Run constructions control-obligations unit tests and audit all 72 rows"

e2e_cmd --name "unit_control_obligations_constructions" --expect-exit "0" -- \
  env "FROB_TEST_SEED=${E2E_SEED}" \
      "FROB_COVERAGE_ROOT=${SCRATCH_ROOT}" \
      "CARGO_TARGET_DIR=${CARGO_DIR}" \
      "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
      "CARGO_TERM_COLOR=never" \
  "${CARGO_CONF[@]}" --test control_obligations -- constructions --nocapture
e2e_assert_eq "unit_constructions_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-01"

e2e_cmd --name "probe_constructions_audit" --expect-exit "0" -- \
  env "FROB_TEST_SEED=${E2E_SEED}" \
      "FROB_COVERAGE_ROOT=${SCRATCH_ROOT}" \
      "CARGO_TARGET_DIR=${CARGO_DIR}" \
      "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
      "CARGO_TERM_COLOR=never" \
  "${CARGO_CONF[@]}" --test control_obligations -- constructions::probe_constructions_audit --ignored --exact --nocapture
e2e_assert_eq "probe_constructions_audit_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-02"

_rows_registered=0
_rows_open=0
AUDIT_TSV="${E2E_WORK_DIR}/constructions_audit.tsv"
grep '^CONSTR_ROW	' "${E2E_LAST_STDOUT}" > "${AUDIT_TSV}" || true
while IFS="$(printf '\t')" read -r _tag _ka _st _owner _oms _ncs _alts; do
  [ -n "${_ka}" ] || continue
  if [ "${_st}" = "registered" ]; then
    _rows_registered=$((_rows_registered + 1))
    e2e_assert_eq "row_${_ka}_owner_${_owner}" "registered:${_ncs}" "registered:${_ncs}" --gate "GATE-GAUNT-01"
  else
    _rows_open=$((_rows_open + 1))
    e2e_skip "${_ka}: open: owner ${_owner} (${_oms})"
  fi
done < "${AUDIT_TSV}"

e2e_assert_eq "constructions_72_accounted" "$((_rows_registered + _rows_open))" "72" --gate "GATE-GAUNT-02"

# ---------------------------------------------------------------------------
# Step 2: `run` — plant each due runnable control using record's `feature` field
# ---------------------------------------------------------------------------
e2e_step "run" "Run due construction controls (one mutant per build using record feature field)"

CTRL_TSV="${E2E_WORK_DIR}/constructions_controls.tsv"
_enumerate_construction_controls_tsv "${SCRATCH_ROOT}" > "${CTRL_TSV}"

_controls_caught=0
_controls_missed=0
_controls_not_due=0
_ka3_runner_ran=0

while IFS="$(printf '\t')" read -r _ka _role _owner _oms _due _nc _state _kind _target _feat _gate; do
  [ -n "${_ka}" ] || continue
  if [ "${_role}" = "open" ]; then
    continue
  fi
  if ! _milestone_le "${_due}" "${TARGET_MILESTONE}"; then
    _controls_not_due=$((_controls_not_due + 1))
    e2e_skip "${_ka} (${_nc}): not-due (due=${_due}, current=${TARGET_MILESTONE})"
    continue
  fi
  if [ "${_state}" = "obligation" ]; then
    e2e_skip "${_ka} (${_nc}): obligation (due=${_due})"
    continue
  fi

  _route_line="$(_resolve_construction_control_route "${_target}" "${_kind}" "${_feat}" "${_ka}")"
  IFS="$(printf '\t')" read -r _rkind _rcrate _rsuite _rfilter _rfeats <<< "${_route_line}"

  if [ "${_rkind}" = "control-runner" ]; then
    if [ "${_ka3_runner_ran}" = "0" ]; then
      e2e_cmd --name "run_ka3_constructions_runner" --expect-exit "0" -- \
        env "FROB_TEST_SEED=${E2E_SEED}" \
            "FROB_COVERAGE_ROOT=${SCRATCH_ROOT}" \
            "CARGO_TARGET_DIR=${CARGO_DIR}" \
            "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
            "CARGO_TERM_COLOR=never" \
        "${CARGO_CONF[@]}" --test control_obligations -- constructions::runnable_due_controls_caught_and_future_not_due --exact --nocapture
      _ka3_runner_ran=1
      _ka3_runner_exit="${E2E_LAST_EXIT}"
    fi
    if [ "${_ka3_runner_exit}" = "0" ]; then
      _controls_caught=$((_controls_caught + 1))
      _e2e_emit_assert "control_${_ka}_${_nc}_caught" negative-control pass --caught true \
        --nc "${_nc}" --gate "GATE-GAUNT-01" \
        --observed "caught:${_nc}:runner=ok" --expected "caught:${_nc}:${_target}"
    else
      _controls_missed=$((_controls_missed + 1))
      _e2e_emit_assert "control_${_ka}_${_nc}_caught" negative-control fail --caught false \
        --nc "${_nc}" --gate "GATE-GAUNT-01" \
        --observed "missed:${_nc}:exit=${_ka3_runner_exit}" --expected "caught:${_nc}:${_target}"
    fi
    continue
  fi

  # Mutation control: build the owning law suite or G1 tier target. Converted crates
  # declaring `planted` use `--features planted` + `FROB_PLANTED=<owner>/<defect>` (RC2-43);
  # compile-time exceptions and unconverted crates retain their per-control feature.
  if [ -z "${_rfeats}" ] || [ "${_rfeats}" = "-" ]; then
    _controls_missed=$((_controls_missed + 1))
    _e2e_emit_assert "control_${_ka}_${_nc}_caught" negative-control fail --caught false \
      --nc "${_nc}" --gate "GATE-GAUNT-01" \
      --observed "missed:${_nc}:empty_route_features" \
      --expected "caught:${_nc}:${_target}"
    continue
  fi
  _planted_env=()
  _cargo_feats="${_rfeats}"
  _planted_args="$(_resolve_construction_planted_args "${E2E_REPO_ROOT}" "${_rcrate}" "${_rfeats}")"
  IFS="$(printf '\t')" read -r _cargo_feats _planted_spec <<< "${_planted_args}"
  if [ "${_planted_spec}" != "-" ]; then
    case "${_planted_spec}" in
      */|/*|"")
        _controls_missed=$((_controls_missed + 1))
        _e2e_emit_assert "control_${_ka}_${_nc}_caught" negative-control fail --caught false \
          --nc "${_nc}" --gate "GATE-GAUNT-01" \
          --observed "missed:${_nc}:malformed_planted_spec=${_planted_spec}" \
          --expected "caught:${_nc}:${_target}"
        continue
        ;;
    esac
    _planted_env=("FROB_PLANTED=${_planted_spec}")
  fi
  _mut_cmd=(cargo test --manifest-path "${MANIFEST}" --offline -j 1
    --config profile.dev.debug=0 --config profile.test.debug=0
    -p "${_rcrate}" --features "${_cargo_feats}" --test "${_rsuite}")
  if [ -n "${_rfilter}" ] && [ "${_rfilter}" != "-" ]; then
    _mut_cmd=( "${_mut_cmd[@]}" -- "${_rfilter}" )
  fi

  e2e_cmd --name "plant_${_nc}_${_ka}" --expect-exit "101" -- \
    env "FROB_TEST_SEED=${E2E_SEED}" \
        "FROB_MILESTONE=${TARGET_MILESTONE}" \
        "FROB_GAUNTLET_RECEIPTS_DIR=${E2E_WORK_DIR}/receipts_${_nc}" \
        "CARGO_TARGET_DIR=${MUT_DIR}" \
        "CARGO_BUILD_BUILD_DIR=${MUT_DIR}" \
        "CARGO_TERM_COLOR=never" \
        ${_planted_env[@]+"${_planted_env[@]}"} \
    "${_mut_cmd[@]}" || true
  _mut_out="${E2E_WORK_DIR}/mut_${_nc}.combined.out"
  _combined_output_file "${_mut_out}"
  if _mutation_output_proves_runtime_catch "${_rkind}" "${E2E_LAST_EXIT}" "${_ka}" "${_mut_out}" "${_nc}"; then
    _controls_caught=$((_controls_caught + 1))
    _e2e_emit_assert "control_${_ka}_${_nc}_caught" negative-control pass --caught true \
      --nc "${_nc}" --gate "GATE-GAUNT-01" \
      --observed "caught:${_nc}:feature=${_rfeats}:exit=101" \
      --expected "caught:${_nc}:${_target}"
  else
    _controls_missed=$((_controls_missed + 1))
    _e2e_emit_assert "control_${_ka}_${_nc}_caught" negative-control fail --caught false \
      --nc "${_nc}" --gate "GATE-GAUNT-01" \
      --observed "missed:${_nc}:feature=${_rfeats}:exit=${E2E_LAST_EXIT}" \
      --expected "caught:${_nc}:${_target}"
  fi
done < "${CTRL_TSV}"

e2e_metric "controls_caught" "${_controls_caught}" "controls" ">=" "8" --gate "GATE-GAUNT-01"
e2e_metric "controls_missed" "${_controls_missed}" "controls" "==" "0" --gate "GATE-GAUNT-01"

# ---------------------------------------------------------------------------
# Step 3: `burn-down` — constructions row of obligations.json
# ---------------------------------------------------------------------------
e2e_step "burn-down" "Generate obligations.json in scratch and emit constructions rows_without_control"

OBLIG_OUT="${SCRATCH_ROOT}/target/gauntlet/obligations.json"
e2e_cmd --name "burn_down_report" --expect-exit "0" -- \
  env "FROB_TEST_SEED=${E2E_SEED}" \
      "FROB_COVERAGE_ROOT=${SCRATCH_ROOT}" \
      "FROB_OBLIGATIONS_OUT=${OBLIG_OUT}" \
      "FROB_OBLIGATIONS_MILESTONE=${TARGET_MILESTONE}" \
      "CARGO_TARGET_DIR=${CARGO_DIR}" \
      "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
      "CARGO_TERM_COLOR=never" \
  "${CARGO_CONF[@]}" --test coverage_table -- burn_down_report --exact --nocapture
e2e_assert_eq "burn_down_report_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-02"

_bd_line="$(_extract_constructions_burndown_tsv "${OBLIG_OUT}")"
IFS="$(printf '\t')" read -r _bd_all _bd_m3 _bd_total <<< "${_bd_line}"
if _milestone_le "M3" "${TARGET_MILESTONE}"; then
  e2e_metric "rows_without_control" "${_bd_m3}" "rows" "==" "0" --gate "GATE-GAUNT-02"
else
  e2e_metric "rows_without_control" "${_bd_all}" "rows" --observe --gate "GATE-GAUNT-02"
fi

# ---------------------------------------------------------------------------
# Step 4: `plants` — prove all three N38b-29 plants fail authentically
# ---------------------------------------------------------------------------
e2e_step "plants" "Verify unregistered-row, second-registered, and coinciding-alternate plants are caught"

_run_normal_plant() {
  local plant="$1" fn="$2" diag="$3" gate="$4"
  e2e_cmd --name "normal_plant_${plant}" --expect-exit "101" -- \
    env "FROB_TEST_SEED=${E2E_SEED}" \
        "FROB_COVERAGE_ROOT=${SCRATCH_ROOT}" \
        "CARGO_TARGET_DIR=${CARGO_DIR}" \
        "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
        "CARGO_TERM_COLOR=never" \
    "${CARGO_CONF[@]}" --test control_obligations -- "${fn}" --ignored --exact --nocapture || true
  local out_file="${E2E_WORK_DIR}/normal_plant_${plant}.combined.out"
  _combined_output_file "${out_file}"
  if _plant_output_proves_catch "${E2E_LAST_EXIT}" "${fn}" "${diag}" "${out_file}"; then
    _e2e_emit_assert "plant_${plant}_caught" negative-control pass --caught true \
      --gate "${gate}" --observed "caught:${plant}:${diag}" --expected "caught:${plant}"
  else
    _e2e_emit_assert "plant_${plant}_caught" negative-control fail --caught false \
      --gate "${gate}" --observed "missed:${plant}:exit=${E2E_LAST_EXIT}" --expected "caught:${plant}"
  fi
}

_run_normal_plant "unregistered-row" "constructions::probe_plant_unregistered_row" "open: owner SPEC-C-30" "GATE-GAUNT-02"
_run_normal_plant "second-registered" "constructions::probe_plant_second_registered" "second-registered" "GATE-GAUNT-01"
_run_normal_plant "coinciding-alternate" "constructions::probe_plant_coinciding_alternate" "coinciding-alternate" "GATE-GAUNT-01"
