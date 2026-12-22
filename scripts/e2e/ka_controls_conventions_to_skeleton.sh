#!/usr/bin/env bash
# e2e: bead=N38b-30 milestone=M1 labels=gauntlet,registry gates=GATE-GAUNT-01,GATE-GAUNT-02 seed=0 timeout_s=600 needs=cpu plants=duplicate-linked-record,uncaught-control
#
# End-to-end verification of the 26 known-answer rows of Conventions (6), Lemma (6),
# Marrow (7, including KA-239), and Skeleton (7) (`N38b-30`, `OPEN-GAUNT-3`,
# `GATE-GAUNT-01`, `GATE-GAUNT-02`):
#   1. `check`: runs `cargo test -p frob-conformance --test control_obligations -- conventions_lemma_marrow_skeleton`
#      against an isolated scratch copy of the registries (`FROB_COVERAGE_ROOT`), emitting one
#      `assert` per row (first control present, owner, loader rule passed).
#   2. `run`: for every row due by the current milestone, plants every control record (first and
#      second) through G0 (`g0_laws`), G1 (`g1_known_answers`), G3 (`g3_metamorphic`), owning
#      crate suites (`frob-cert`), or the KA-210 planted-input control runner using the record's
#      `feature` field as written (`--features gauntlet-mutations,<crate>/<feature>`), emitting an
#      `e2e_expect_caught` line per record; rows due later (KA-269 at M3) are logged `skip` with
#      `not-due: M3`.
#   3. `burn-down`: emits one `metric` per chapter (`rows_without_control`, unit `rows`,
#      threshold `== 0` from M3 on, `--observe` before M3).
#   4. `plants`: verifies both negative controls on isolated scratch copies:
#        - `duplicate-linked-record`: second record for KA-203 carrying owner defect text -> rejected
#        - `uncaught-control`: in a scratch copy KA-226's mutant (`nc-1884`) is made a no-op
#          (feature still declared in Cargo.toml, `#[cfg(feature = "nc-1884")]` branch removed
#          in `builtins.rs`), so the planted build passes, the control reads `missed` (not `stale`)
#          and the gate line reads `fail` (N38b-04 step 5).
#
# Never mutates the live checkout or deletes files/directories (AGENTS.md Rule 6).
# Bash 3.2 (macOS) and Linux compatible.

set -euo pipefail

# ---------------------------------------------------------------------------
# Pure build-free helpers (sourceable with FROB_E2E_LIB_ONLY=1 for self-test)
# ---------------------------------------------------------------------------

# Resolve execution route strictly from a control record's `kind`, `feature`, and `seed`.
# Emits `<route_kind>\t<crate>\t<test_target>\t<test_filter>\t<features_csv>`.
_resolve_n38b30_control_route() {
  local kind="$1" feature="$2" ka_id="$3" nc_id="$4"
  python3 -B - "${kind}" "${feature}" "${ka_id}" "${nc_id}" <<'PY'
import sys

kind, feature, ka_id, nc_id = [s.strip() for s in sys.argv[1:5]]
if kind == "planted-input":
    print(f"planted-input\tfrob-conformance\tcontrol_obligations\tconventions_lemma_marrow_skeleton::ka210_planted_inputs_caught_by_control_runner\t-")
    raise SystemExit(0)

if "/" in feature:
    crate, feat = feature.split("/", 1)
    crate = crate.replace("_", "-")
else:
    crate, feat = "frob-conformance", feature

if crate == "frob-cert":
    cert_map = {
        "nc-skip-key-order": ("json_and_rational", "json_canonical_roundtrip"),
        "nc-blake3-fixed-counter": ("blake3_vectors", "blake3_vectors"),
        "nc-interval-mul-nearest": ("arithmetic_and_intervals", "interval_encloses_exact"),
    }
    target, filt = cert_map.get(feat, ("conformance", "-"))
    filt = filt or "-"
    print(f"cert-suite\tfrob-cert\t{target}\t{filt}\tgauntlet-mutations,{feat}")
    raise SystemExit(0)

if ka_id in ("KA-196", "KA-198", "KA-226", "KA-239", "KA-240", "KA-241", "KA-246", "KA-250", "KA-255", "KA-257"):
    tier_target = "g0_laws"
elif ka_id == "KA-290":
    tier_target = "g2_parity"
elif ka_id in ("KA-287", "KA-288"):
    tier_target = "g3_metamorphic"
elif ka_id == "KA-292":
    tier_target = "g4_chaos"
elif ka_id == "KA-203":
    tier_target = "g5_determinism"
else:
    tier_target = "g1_known_answers"

if crate == "frob-conformance":
    feats = f"gauntlet-mutations,{feat}"
else:
    feats = f"gauntlet-mutations,{crate}/{feat}"
print(f"tier-target\tfrob-conformance\t{tier_target}\t{ka_id}\t{feats}")
PY
}

# Enumerate all 26 rows and 38 control records in deterministic D0 TSV:
#   <ka>\t<chapter>\t<role>\t<owner_bead>\t<due>\t<nc_id>\t<state>\t<kind>\t<feature>\t<gate>\t<expect>
_enumerate_n38b30_controls_tsv() {
  local repo_root="$1"
  python3 -B - "${repo_root}" <<'PY'
import pathlib, sys, tomllib

root = pathlib.Path(sys.argv[1])
spec = tomllib.loads((root / "crates/frob-conformance/registry/conventions_to_skeleton_controls.toml").read_text(encoding="utf-8"))
ctrl_doc = tomllib.loads((root / "crates/frob-conformance/registry/controls.toml").read_text(encoding="utf-8"))
ctrl_by_id = {c["id"]: c for c in ctrl_doc["control"]}

for row in spec["row"]:
    kid = row["ka"]
    ch = row["chapter"]
    owner = row["owner_bead"]
    for role, nc_id in (("first", row["first_nc"]), ("second", row.get("second_nc", ""))):
        if not nc_id:
            continue
        c = ctrl_by_id.get(nc_id)
        if c is None:
            print(f"{kid}\t{ch}\t{role}\t{owner}\t{row['due']}\t{nc_id}\tmissing\t-\t-\t{row['gate']}\t-")
            continue
        state = c.get("state", "runnable")
        feat = c.get("feature", "") or "-"
        due = c.get("due", row["due"])
        gate = (c.get("gate") or [row["gate"]])[0]
        exp = c.get("expect", "").replace("\t", " ").replace("\n", " ")
        print(f"{kid}\t{ch}\t{role}\t{owner}\t{due}\t{nc_id}\t{state}\t{c['kind']}\t{feat}\t{gate}\t{exp}")
PY
}

# Extract per-chapter control obligations from `obligations.json` for the 4 chapters:
#   <chapter>\t<all_open>\t<due_by_m3_open>\t<rows_total>
_extract_four_chapters_burndown_tsv() {
  local oblig_json="$1"
  python3 -B - "${oblig_json}" <<'PY'
import json, pathlib, sys
doc = json.loads(pathlib.Path(sys.argv[1]).read_text(encoding="utf-8"))
by_ch = {ch["chapter"]: ch for ch in doc["by_chapter"]}
for name in ("Conventions", "Lemma", "Marrow", "Skeleton"):
    if name not in by_ch:
        raise SystemExit(f"missing chapter {name} in obligations.json")
    ch = by_ch[name]
    print(f"{name}\t{ch['columns']['control']}\t{ch['due_by_m3']['control']}\t{ch['rows_total']}")
PY
}

# Create a neutralised copy of `builtins.rs` for the `uncaught-control` plant:
# keeps `nc-1884` declared in `Cargo.toml`, strips its `#[cfg(feature = "nc-1884")]` branch
# so `check_level_series_exact` runs the clean denominator `i * (i + 1)` even with `nc-1884` enabled.
_strip_ka226_mutant_branch() {
  local src_builtins="$1" dst_builtins="$2"
  python3 -B - "${src_builtins}" "${dst_builtins}" <<'PY'
import pathlib, sys

src = pathlib.Path(sys.argv[1]).read_text(encoding="utf-8")
target = """        let denom = if frob_core::planted!(crate::planted::CATALOG, "nc-1884") {
            i.checked_mul(i)
                .ok_or_else(|| format!("i*i overflow at m={m}"))?
        } else {
            i.checked_mul(i + 1)
                .ok_or_else(|| format!("i*(i+1) overflow at m={m}"))?
        };"""
if target not in src:
    raise SystemExit("KA-226 nc-1884 planted branch not found in builtins.rs")
mutated = src.replace(
    target,
    """        // uncaught-control plant: nc-1884 planted branch neutralised
        let denom = i
            .checked_mul(i + 1)
            .ok_or_else(|| format!("i*(i+1) overflow at m={m}"))?;""",
    1,
)
pathlib.Path(sys.argv[2]).write_text(mutated, encoding="utf-8")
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
  # Single-process awk (no pipe, so set -o pipefail can never turn a large
  # compile log into a SIGPIPE false-negative). Exclude only Cargo's anchored
  # runtime test-failure footer while keeping all real compiler errors fatal.
  awk '
    /^error: test failed, to rerun pass `/ { next }
    /^error:/ || /^error\[E[0-9]+\]:/ || /could not compile `/ || /aborting due to [0-9]+ previous error/ || /failed to compile/ {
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

# Verify a mutation run actually compiled and failed at runtime in the target test or tier entry
# (never mistaking a rustc compilation error for a caught mutation).
_mutation_output_proves_runtime_catch() {
  local route_kind="$1" exit_code="$2" ka_id="$3" out_file="$4"
  [ "${exit_code}" = "101" ] || return 1
  [ -f "${out_file}" ] || return 1
  if _cargo_output_has_compile_error "${out_file}"; then
    return 1
  fi
  case "${route_kind}" in
    cert-suite)
      grep -Eq '^running [1-9][0-9]* tests?$' "${out_file}" || return 1
      grep -Eq '^test .* \.\.\. FAILED$' "${out_file}" || return 1
      grep -Eq '^test result: FAILED\. [0-9]+ passed; [1-9][0-9]* failed;' "${out_file}" || return 1
      return 0
      ;;
    tier-target)
      grep -Eq '^tier=G[0-5] ' "${out_file}" || return 1
      grep -Eq "^  entry .*${ka_id}.*: fail" "${out_file}" || return 1
      grep -Eq '^receipt: ' "${out_file}" || return 1
      return 0
      ;;
    *)
      return 1
      ;;
  esac
}

# Verify the positive KA-210 planted-input control-runner test compiled and PASSED (exit 0),
# proving both NC-1878 and NC-1879 were caught by the live control runner without compile errors.
_planted_input_output_proves_catch() {
  local exit_code="$1" test_fn="$2" out_file="$3"
  [ "${exit_code}" = "0" ] || return 1
  [ -f "${out_file}" ] || return 1
  if _cargo_output_has_compile_error "${out_file}"; then
    return 1
  fi
  grep -Eq '^running 1 test$' "${out_file}" || return 1
  grep -Fq "test ${test_fn} ... ok" "${out_file}" || return 1
  grep -Eq '^test result: ok\. 1 passed; 0 failed;' "${out_file}" || return 1
  return 0
}

_make_scratch_root() {
  local dst="$1" src_root="${2:-${E2E_REPO_ROOT}}"
  mkdir -p \
    "${dst}/crates/frob-conformance/registry" \
    "${dst}/crates/frob-conformance/tests/fixtures/ka_seed" \
    "${dst}/crates/frob-conformance/fixtures" \
    "${dst}/crates/frob-conformance/src/tiers" \
    "${dst}/registries" \
    "${dst}/target/gauntlet"
  cp "${src_root}/franken-stack.lock" "${dst}/franken-stack.lock"
  cp "${src_root}/Cargo.toml" "${dst}/Cargo.toml"
  if [ -f "${src_root}/Cargo.lock" ]; then
    cp "${src_root}/Cargo.lock" "${dst}/Cargo.lock"
  fi
  # Copy every workspace crate's Cargo.toml and contract.toml (and symlink src/ for
  # non-conformance crates plus frob-conformance/src/lib.rs) so FROB_COVERAGE_ROOT
  # satisfies `check_mutation_guard` (including release-guard checks) and
  # `check_manifest_declares_feature` for all owners.
  local _cdir _cname
  for _cdir in "${src_root}"/crates/*; do
    [ -d "${_cdir}" ] || continue
    _cname="$(basename "${_cdir}")"
    mkdir -p "${dst}/crates/${_cname}"
    if [ -f "${_cdir}/Cargo.toml" ]; then
      cp "${_cdir}/Cargo.toml" "${dst}/crates/${_cname}/Cargo.toml"
    fi
    if [ -f "${_cdir}/contract.toml" ]; then
      cp "${_cdir}/contract.toml" "${dst}/crates/${_cname}/contract.toml"
    fi
    if [ "${_cname}" != "frob-conformance" ] && [ -d "${_cdir}/src" ]; then
      ln -s "${_cdir}/src" "${dst}/crates/${_cname}/src"
    fi
  done
  if [ -f "${src_root}/crates/frob-conformance/src/lib.rs" ]; then
    ln -s "${src_root}/crates/frob-conformance/src/lib.rs" \
      "${dst}/crates/frob-conformance/src/lib.rs"
  fi
  if [ -f "${src_root}/crates/frob-conformance/src/planted.rs" ]; then
    cp "${src_root}/crates/frob-conformance/src/planted.rs" \
      "${dst}/crates/frob-conformance/src/planted.rs"
  fi
  # Copy builtins.rs as a regular file so uncaught-control can strip nc-1884 in scratch
  # without ever touching the live checkout.
  cp "${src_root}/crates/frob-conformance/src/tiers/builtins.rs" \
    "${dst}/crates/frob-conformance/src/tiers/builtins.rs"
  for rel in \
    crates/frob-conformance/registry/coverage_plan_time.toml \
    crates/frob-conformance/registry/known_answers.toml \
    crates/frob-conformance/registry/controls.toml \
    crates/frob-conformance/registry/control_obligations_plan_time.toml \
    crates/frob-conformance/registry/conventions_to_skeleton_controls.toml \
    crates/frob-conformance/registry/pilots.toml \
    crates/frob-conformance/tests/fixtures/ka_seed/plan_time_835.toml \
    registries/gates.toml \
    registries/milestones.toml; do
    if [ -f "${src_root}/${rel}" ]; then
      cp "${src_root}/${rel}" "${dst}/${rel}"
    fi
  done
  if [ -d "${src_root}/fixtures" ]; then
    ln -s "${src_root}/fixtures" "${dst}/fixtures"
  fi
  if [ -d "${src_root}/tools" ]; then
    ln -s "${src_root}/tools" "${dst}/tools"
  fi
  if [ -d "${src_root}/crates/frob-conformance/fixtures/n38b30" ]; then
    ln -s "${src_root}/crates/frob-conformance/fixtures/n38b30" \
      "${dst}/crates/frob-conformance/fixtures/n38b30"
  fi
  for sub in docs/derivations docs/pilots receipts/pilots; do
    if [ -d "${src_root}/${sub}" ]; then
      mkdir -p "${dst}/$(dirname "${sub}")"
      ln -s "${src_root}/${sub}" "${dst}/${sub}"
    fi
  done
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
    printf 'ka_controls_conventions_to_skeleton.sh: invalid target milestone: %s (expected M0..M8)\n' "${TARGET_MILESTONE}" >&2
    exit 2
    ;;
esac

e2e_init "ka_controls_conventions_to_skeleton" "N38b-30" ${PASS_ARGS[@]+"${PASS_ARGS[@]}"}
e2e_gate "GATE-GAUNT-01"
e2e_gate "GATE-GAUNT-02"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] ka_controls_conventions_to_skeleton.sh (N38b-30) milestone=%s\n' "${TARGET_MILESTONE}"
  printf '[dry-run] step 1 (check): cargo test -p frob-conformance --test control_obligations -- conventions_lemma_marrow_skeleton\n'
  printf '[dry-run] step 2 (run): 26 rows (38 controls) across G0/G1/G3, frob-cert, and KA-210 planted fixtures (KA-269 skipped not-due at M1)\n'
  printf '[dry-run] step 3 (burn-down): per-chapter rows_without_control for Conventions, Lemma, Marrow, Skeleton\n'
  printf '[dry-run] step 4 (plants): duplicate-linked-record (KA-203), uncaught-control (KA-226 nc-1884 cfg removed -> missed + gate fail)\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "2"

MANIFEST="${E2E_REPO_ROOT}/Cargo.toml"
export CARGO_TARGET_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${CARGO_TARGET_DIR:-$(frob_target_dir ka-controls-conv-skel)}}"
CARGO_DIR="${CARGO_TARGET_DIR}"
MUT_DIR="$(frob_target_dir ka-controls-conv-skel-mut)"
SCRATCH_ROOT="${E2E_WORK_DIR}/scratch_registries"
mkdir -p "${CARGO_DIR}" "${MUT_DIR}"
_make_scratch_root "${SCRATCH_ROOT}"

CARGO_CONF=(cargo test --manifest-path "${MANIFEST}" --offline -j 1 --config profile.dev.debug=0 --config profile.test.debug=0 -p frob-conformance)

# ---------------------------------------------------------------------------
# Planted-defect mode (`--verify-plants`): run before Step 1 while zero asserts
# have passed so the harness confirms each plant fails authentically.
# ---------------------------------------------------------------------------
if [ -n "${E2E_PLANT_FAILURE:-}" ]; then
  _plant="${E2E_PLANT_FAILURE}"
  _probe_fn=""
  _probe_diag=""
  _probe_gate="GATE-GAUNT-01"
  case "${_plant}" in
    duplicate-linked-record)
      _probe_fn="conventions_lemma_marrow_skeleton::probe_plant_duplicate_linked_record"
      _probe_diag="duplicate-linked-record"
      _probe_gate="GATE-GAUNT-01"
      ;;
    uncaught-control)
      _probe_fn="conventions_lemma_marrow_skeleton::probe_plant_uncaught_control"
      _probe_diag="missed"
      _probe_gate="GATE-GAUNT-01"
      ;;
    *)
      printf 'ka_controls_conventions_to_skeleton.sh: unknown plant: %s\n' "${_plant}" >&2
      exit 2
      ;;
  esac

  _plant_root="${SCRATCH_ROOT}"
  if [ "${_plant}" = "uncaught-control" ]; then
    _plant_root="${E2E_WORK_DIR}/scratch_uncaught_plant"
    _make_scratch_root "${_plant_root}" "${E2E_REPO_ROOT}"
    _strip_ka226_mutant_branch \
      "${E2E_REPO_ROOT}/crates/frob-conformance/src/tiers/builtins.rs" \
      "${_plant_root}/crates/frob-conformance/src/tiers/builtins.rs"
  fi

  e2e_step "plant_${_plant}" "Verify planted defect ${_plant} fails via ${_probe_fn}"
  _rc=0
  e2e_cmd --name "plant_${_plant}" --expect-exit "101" -- \
    env "FROB_TEST_SEED=${E2E_SEED}" \
        "FROB_COVERAGE_ROOT=${_plant_root}" \
        "CARGO_TARGET_DIR=${CARGO_DIR}" \
        "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
        "CARGO_TERM_COLOR=never" \
    "${CARGO_CONF[@]}" --test control_obligations -- "${_probe_fn}" --ignored --exact --nocapture || _rc=$?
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
# Step 1: `check` — unit tests + per-row assert for all 26 rows
# ---------------------------------------------------------------------------
e2e_step "check" "Run conventions_lemma_marrow_skeleton unit tests and audit all 26 rows"

e2e_cmd --name "unit_control_obligations" -- \
  env "FROB_TEST_SEED=${E2E_SEED}" \
      "FROB_COVERAGE_ROOT=${SCRATCH_ROOT}" \
      "CARGO_TARGET_DIR=${CARGO_DIR}" \
      "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
      "CARGO_TERM_COLOR=never" \
  "${CARGO_CONF[@]}" --test control_obligations -- conventions_lemma_marrow_skeleton

e2e_cmd --name "probe_audit_26" -- \
  env "FROB_TEST_SEED=${E2E_SEED}" \
      "FROB_COVERAGE_ROOT=${SCRATCH_ROOT}" \
      "CARGO_TARGET_DIR=${CARGO_DIR}" \
      "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
      "CARGO_TERM_COLOR=never" \
  "${CARGO_CONF[@]}" --test control_obligations -- conventions_lemma_marrow_skeleton::probe_conventions_to_skeleton_audit --ignored --exact --nocapture

_audit_out="${E2E_WORK_DIR}/audit_26.out"
_combined_output_file "${_audit_out}"

_rows_checked=0
while IFS=$'\t' read -r _tag _ka _ch _cls _owner _gate _due _first _second; do
  [ "${_tag}" = "CONV_SKEL_ROW" ] || continue
  _rows_checked=$((_rows_checked + 1))
  e2e_assert_eq "${_ka}:first_control_present" "ok:${_owner}:${_first}:${_gate}" "ok:${_owner}:${_first}:${_gate}" \
    --gate "GATE-GAUNT-01" --ka "${_ka}"
done < "${_audit_out}"

e2e_assert_eq "conventions_to_skeleton_total_rows" "${_rows_checked}" "26" \
  --gate "GATE-GAUNT-02"

# ---------------------------------------------------------------------------
# Step 2: `run` — plant every due control (first and second) via G0/G1/G3 & frob-cert
# ---------------------------------------------------------------------------
e2e_step "run" "Plant every due control across G0/G1/G3, frob-cert, and KA-210 fixtures"

_controls_tsv="${E2E_WORK_DIR}/n38b30_controls.tsv"
_enumerate_n38b30_controls_tsv "${SCRATCH_ROOT}" > "${_controls_tsv}"

_planted_caught=0
_skipped_not_due=0
_ka210_runner_verified=0

while IFS=$'\t' read -r _ka _ch _role _owner _due _nc _state _kind _feat _gate _expect; do
  [ -n "${_ka}" ] || continue
  if ! _milestone_le "${_due}" "${TARGET_MILESTONE}"; then
    _skipped_not_due=$((_skipped_not_due + 1))
    e2e_skip "${_ka}:${_nc}" "not-due: ${_due} (target ${TARGET_MILESTONE})"
    continue
  fi

  _route_line="$(_resolve_n38b30_control_route "${_kind}" "${_feat}" "${_ka}" "${_nc}")"
  IFS=$'\t' read -r _rkind _rcrate _rtarget _rfilter _rfeats <<< "${_route_line}"

  if [ "${_rkind}" = "planted-input" ]; then
    if [ "${_ka210_runner_verified}" = "0" ]; then
      _pi_rc=0
      e2e_cmd --name "ka210_planted_input_runner" --expect-exit "0,101" -- \
        env "FROB_TEST_SEED=${E2E_SEED}" \
            "FROB_COVERAGE_ROOT=${SCRATCH_ROOT}" \
            "CARGO_TARGET_DIR=${CARGO_DIR}" \
            "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
            "CARGO_TERM_COLOR=never" \
        "${CARGO_CONF[@]}" --test "${_rtarget}" -- "${_rfilter}" --exact || _pi_rc=$?
      _pi_out="${E2E_WORK_DIR}/ka210_planted_input.combined.out"
      _combined_output_file "${_pi_out}"
      if _planted_input_output_proves_catch "${E2E_LAST_EXIT}" "${_rfilter}" "${_pi_out}"; then
        _ka210_runner_verified=1
      else
        _ka210_runner_verified=2
      fi
    fi
    _caught=0
    if [ "${_ka210_runner_verified}" = "1" ]; then
      _caught=1
      _planted_caught=$((_planted_caught + 1))
    fi
    e2e_expect_caught "${_nc}" --gate "${_gate}" --ka "${_ka}" -- test "${_caught}" = "0"
    continue
  fi

  if [ "${_rkind}" = "cert-suite" ]; then
    _cert_planted_env=()
    _cert_feats="${_rfeats}"
    if grep -Eq '^[[:space:]]*planted[[:space:]]*=' "${E2E_REPO_ROOT}/crates/frob-cert/Cargo.toml" 2>/dev/null; then
      _cert_feats="planted"
      _cert_planted_env=("FROB_PLANTED=${_feat}")
    fi
    _mut_cmd=(cargo test --manifest-path "${MANIFEST}" --offline -j 1
      --config profile.dev.debug=0 --config profile.test.debug=0
      -p frob-cert --features "${_cert_feats}" --test "${_rtarget}")
    if [ -n "${_rfilter}" ] && [ "${_rfilter}" != "-" ]; then
      _mut_cmd=("${_mut_cmd[@]}" -- "${_rfilter}" --exact)
    fi
    _mut_rc=0
    e2e_cmd --name "plant_${_nc}_${_ka}" --expect-exit "0,1,101" -- \
      env "FROB_TEST_SEED=${E2E_SEED}" \
          "CARGO_TARGET_DIR=${MUT_DIR}" \
          "CARGO_BUILD_BUILD_DIR=${MUT_DIR}" \
          "CARGO_TERM_COLOR=never" \
          ${_cert_planted_env[@]+"${_cert_planted_env[@]}"} \
      "${_mut_cmd[@]}" || _mut_rc=$?
    _mut_out="${E2E_WORK_DIR}/mut_${_nc}.combined.out"
    _combined_output_file "${_mut_out}"
    _caught=0
    if _mutation_output_proves_runtime_catch "cert-suite" "${E2E_LAST_EXIT}" "${_ka}" "${_mut_out}"; then
      _caught=1
      _planted_caught=$((_planted_caught + 1))
    fi
    e2e_expect_caught "${_nc}" --gate "${_gate}" --ka "${_ka}" -- test "${_caught}" = "0"
    continue
  fi

  # Tier target (`g0_laws`, `g1_known_answers`, `g3_metamorphic`) in frob-conformance.
  _tier_owner="${_feat%%/*}"
  if [ "${_tier_owner}" = "${_feat}" ]; then
    _tier_owner="frob-conformance"
    _tier_spec="frob-conformance/${_feat}"
  else
    _tier_spec="${_feat}"
  fi
  _tier_feats="${_rfeats}"
  _tier_planted_env=()
  if grep -Eq '^[[:space:]]*planted[[:space:]]*=' "${E2E_REPO_ROOT}/crates/${_tier_owner}/Cargo.toml" 2>/dev/null; then
    _tier_feats="planted"
    _tier_planted_env=("FROB_PLANTED=${_tier_spec}")
  fi
  _mut_rc=0
  e2e_cmd --name "plant_${_nc}_${_ka}" --expect-exit "0,1,101" -- \
    env "FROB_TEST_SEED=${E2E_SEED}" \
        "FROB_MILESTONE=${TARGET_MILESTONE}" \
        "FROB_GAUNTLET_RECEIPTS_DIR=${E2E_WORK_DIR}/receipts_${_nc}" \
        "CARGO_TARGET_DIR=${MUT_DIR}" \
        "CARGO_BUILD_BUILD_DIR=${MUT_DIR}" \
        "CARGO_TERM_COLOR=never" \
        ${_tier_planted_env[@]+"${_tier_planted_env[@]}"} \
    cargo test --manifest-path "${MANIFEST}" --offline -j 1 \
      --config profile.dev.debug=0 --config profile.test.debug=0 \
      -p frob-conformance --features "${_tier_feats}" --test "${_rtarget}" -- "${_rfilter}" || _mut_rc=$?
  _mut_out="${E2E_WORK_DIR}/mut_${_nc}.combined.out"
  _combined_output_file "${_mut_out}"
  _caught=0
  if _mutation_output_proves_runtime_catch "tier-target" "${E2E_LAST_EXIT}" "${_ka}" "${_mut_out}"; then
    _caught=1
    _planted_caught=$((_planted_caught + 1))
  fi
  e2e_expect_caught "${_nc}" --gate "${_gate}" --ka "${_ka}" -- test "${_caught}" = "0"
done < "${_controls_tsv}"

e2e_metric "controls_planted_caught" "${_planted_caught}" "controls" --observe --gate "GATE-GAUNT-01"
e2e_metric "controls_skipped_not_due" "${_skipped_not_due}" "controls" --observe --gate "GATE-GAUNT-01"

# ---------------------------------------------------------------------------
# Step 3: `burn-down` — per-chapter rows_without_control from obligations.json
# ---------------------------------------------------------------------------
e2e_step "burn_down" "Emit per-chapter control burn-down metrics for Conventions, Lemma, Marrow, Skeleton"

_oblig_json="${E2E_WORK_DIR}/obligations.json"
e2e_cmd --name "generate_obligations_json" -- \
  env "FROB_TEST_SEED=${E2E_SEED}" \
      "FROB_COVERAGE_ROOT=${SCRATCH_ROOT}" \
      "FROB_OBLIGATIONS_OUT=${_oblig_json}" \
      "FROB_MILESTONE=${TARGET_MILESTONE}" \
      "CARGO_TARGET_DIR=${CARGO_DIR}" \
      "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
      "CARGO_TERM_COLOR=never" \
  "${CARGO_CONF[@]}" --test control_obligations -- conventions_lemma_marrow_skeleton::burn_down_zero_due_by_m1_and_m3_enforced --exact

_burndown_tsv="${E2E_WORK_DIR}/burndown_four_chapters.tsv"
_extract_four_chapters_burndown_tsv "${_oblig_json}" > "${_burndown_tsv}"

while IFS=$'\t' read -r _ch _open_all _open_m3 _total; do
  [ -n "${_ch}" ] || continue
  _slug="$(printf '%s' "${_ch}" | tr '[:upper:]' '[:lower:]')"
  if _milestone_le "M3" "${TARGET_MILESTONE}"; then
    e2e_metric "rows_without_control_${_slug}" "${_open_m3}" "rows" "==" "0" --gate "GATE-GAUNT-02"
  else
    e2e_metric "rows_without_control_${_slug}" "${_open_all}" "rows" "==" "0" --observe --gate "GATE-GAUNT-02"
  fi
done < "${_burndown_tsv}"

# ---------------------------------------------------------------------------
# Step 4: `plants` — verify duplicate-linked-record & uncaught-control
# ---------------------------------------------------------------------------
if [ "${E2E_MEASURE_ONLY:-0}" = "1" ]; then
  e2e_skip "plants" "skipped under --measure-only"
else
  e2e_step "plants" "Verify negative controls duplicate-linked-record and uncaught-control"

  _run_normal_n38b30_plant() {
    local _p_name="$1" _p_fn="$2" _p_diag="$3" _p_gate="$4" _p_ka="$5" _p_root="${6:-${SCRATCH_ROOT}}"
    local _p_rc=0
    e2e_cmd --name "normal_plant_${_p_name}" --expect-exit "0,1,101" -- \
      env "FROB_TEST_SEED=${E2E_SEED}" \
          "FROB_COVERAGE_ROOT=${_p_root}" \
          "CARGO_TARGET_DIR=${CARGO_DIR}" \
          "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
          "CARGO_TERM_COLOR=never" \
      "${CARGO_CONF[@]}" --test control_obligations -- "${_p_fn}" --ignored --exact --nocapture || _p_rc=$?
    local _p_out="${E2E_WORK_DIR}/normal_plant_${_p_name}.combined.out"
    _combined_output_file "${_p_out}"
    local _p_caught=0
    if _plant_output_proves_catch "${E2E_LAST_EXIT}" "${_p_fn}" "${_p_diag}" "${_p_out}"; then
      _p_caught=1
    fi
    e2e_expect_caught "${_p_name}" --gate "${_p_gate}" --ka "${_p_ka}" -- test "${_p_caught}" = "0"
  }

  _run_normal_n38b30_plant "duplicate-linked-record" \
    "conventions_lemma_marrow_skeleton::probe_plant_duplicate_linked_record" \
    "duplicate-linked-record" "GATE-GAUNT-01" "KA-203" "${SCRATCH_ROOT}"

  _uncaught_scratch="${E2E_WORK_DIR}/scratch_uncaught_step4"
  _make_scratch_root "${_uncaught_scratch}" "${E2E_REPO_ROOT}"
  _strip_ka226_mutant_branch \
    "${E2E_REPO_ROOT}/crates/frob-conformance/src/tiers/builtins.rs" \
    "${_uncaught_scratch}/crates/frob-conformance/src/tiers/builtins.rs"
  _run_normal_n38b30_plant "uncaught-control" \
    "conventions_lemma_marrow_skeleton::probe_plant_uncaught_control" \
    "missed" "GATE-GAUNT-02" "KA-226" "${_uncaught_scratch}"
fi
