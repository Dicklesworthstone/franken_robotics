#!/usr/bin/env bash
# e2e: bead=N33-CX milestone=M0 labels=gauntlet,registry,suite gates=GATE-WS-06,GATE-WS-09 seed=0 timeout_s=600 needs=cpu plants=ftx-drape-pin-conflict,noop-suite-control
#
# End-to-end verification of the Suite consumption counterexample registry (N33-CX:
# CX-352..CX-357 and CX-428..CX-436) and its landed + planted negative controls:
#
#   1. registry-tests          Run `cargo test -p frob-conformance --test registry_cx_suite`
#                              and emit per-row control telemetry + counts by kind and milestone.
#   2. landed-and-due-plants   Verify landed fixtures (`CX-354` torque_plus_energy.rs,
#                              `CX-430` pin_conflict_probe_test.sh) and log not-yet-landed
#                              E2E plant rows (`CX-356` BD-038, `CX-355` N33c-25) honestly as
#                              `not-run` with their owning beads (never counted as caught).
#   3. plant-ftx-drape-pin     Build an offline local directory registry (`serde_json` 1.0.151
#                              vs 1.0.154) with an optional `cloth-oracle` feature; assert
#                              default features resolve while enabling `cloth-oracle` is caught
#                              as `outcome=conflict` (`GATE-WS-06`).
#   4. plant-noop-control      Run N33-CX's own negative control (a synthetic row whose no-op
#                              mutation changes nothing) and assert it is rejected (`GATE-WS-09`).
#   5. summary                 Confirm checkout `counterexamples.toml` and `allocations.toml`
#                              are unchanged, print summary counts by kind/milestone and gates
#                              touched, and emit evidence JSON.
#
# Never mutates the live checkout or invokes record_gate (STD-E2E).
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (AGENTS.md Rule 6).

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

_file_digest() {
  python3 -B - "$1" <<'PY'
import hashlib, pathlib, sys
print(hashlib.sha256(pathlib.Path(sys.argv[1]).read_bytes()).hexdigest())
PY
}

# Build a self-contained offline local directory registry with synthetic serde_json
# 1.0.151 and 1.0.154 plus a crate placing `=1.0.151` behind optional `cloth-oracle`
# (CX-430 / N33c-38) and run scripts/admission/pin_conflict_probe.sh against it.
_run_ftx_drape_pin_plant() {
  local base="$1"
  local probe_sh="$2"
  local reg="${base}/local-reg"
  local out_dir="${base}/out"
  mkdir -p "${reg}" "${out_dir}"

  local ver dir
  for ver in 1.0.151 1.0.154; do
    dir="${reg}/synth_json-${ver}"
    mkdir -p "${dir}/src"
    cat > "${dir}/Cargo.toml" <<EOF
[package]
name = "synth_json"
version = "${ver}"
edition = "2021"
EOF
    printf '// synthetic synth_json %s\n' "${ver}" > "${dir}/src/lib.rs"
    printf '{"files":{}}\n' > "${dir}/.cargo-checksum.json"
  done

  local cargo_cfg="${base}/cargo-config.toml"
  cat > "${cargo_cfg}" <<EOF
[source.crates-io]
replace-with = "local-reg"

[source.local-reg]
directory = "${reg}"
EOF

  mkdir -p "${base}/fsim_side/src" "${base}/ftx_side/src"
  cat > "${base}/fsim_side/Cargo.toml" <<'EOF'
[package]
name = "fsim-side"
version = "0.1.0"
edition = "2021"

[dependencies]
synth_json = "=1.0.154"
EOF
  printf '// synthetic fsim side\n' > "${base}/fsim_side/src/lib.rs"

  cat > "${base}/ftx_side/Cargo.toml" <<'EOF'
[package]
name = "ftx-drape-sim"
version = "0.1.0"
edition = "2021"

[features]
default = []
cloth-oracle = ["dep:synth_json"]

[dependencies]
synth_json = { version = "=1.0.151", optional = true }
EOF
  printf '// synthetic ftx-drape optional feature\n' > "${base}/ftx_side/src/lib.rs"

  local json_out="${out_dir}/pin_probe.json"
  /bin/bash "${probe_sh}" \
    --package "synth_json" \
    --cargo-config "${cargo_cfg}" \
    --skip-watched \
    --no-write \
    --json \
    --date "2026-11-25T00:00:00Z" \
    --probe-pair "ftx_cloth_off|${base}/fsim_side|${base}/ftx_side|true|" \
    --probe-pair "ftx_cloth_on|${base}/fsim_side|${base}/ftx_side|true|cloth-oracle" \
    > "${json_out}"

  python3 -B - "${json_out}" <<'PY'
import json, sys
doc = json.load(open(sys.argv[1], encoding="utf-8"))
probes = doc.get("record", doc).get("probes", [])
by_label = {p["label"]: p for p in probes}
off = by_label.get("ftx_cloth_off", {})
on = by_label.get("ftx_cloth_on", {})
print(f"OFF_OUTCOME={off.get('outcome')}")
print(f"ON_OUTCOME={on.get('outcome')}")
if off.get("outcome") != "resolves":
    raise SystemExit(f"expected cloth-oracle off to resolve, got {off}")
if on.get("outcome") != "conflict":
    raise SystemExit(f"expected cloth-oracle on to conflict, got {on}")
reqs = {r.get("requirement") for r in on.get("requirements", [])}
if "=1.0.151" not in reqs or "=1.0.154" not in reqs:
    raise SystemExit(f"expected both =1.0.151 and =1.0.154 in conflict requirements, got {reqs}")
# Exit non-zero so e2e_expect_caught records the pin conflict as caught!
raise SystemExit(3)
PY
}

if [ "${BASH_SOURCE[0]}" != "$0" ]; then
  return 0
fi

if [ "${1:-}" = "--run-ftx-drape-pin-plant" ]; then
  [ "$#" -eq 3 ] || { printf 'suite_controls.sh: --run-ftx-drape-pin-plant requires <base> <probe_sh>\n' >&2; exit 2; }
  _run_ftx_drape_pin_plant "$2" "$3"
  exit "$?"
fi

INIT_ARGS=()
while [ "$#" -gt 0 ]; do
  case "$1" in
    --dry-run)
      export E2E_DRY_RUN=1
      shift
      ;;
    *)
      INIT_ARGS=("${INIT_ARGS[@]}" "$1")
      shift
      ;;
  esac
done

e2e_init "suite_controls" "N33-CX" ${INIT_ARGS[@]+"${INIT_ARGS[@]}"}
e2e_gate "GATE-WS-06"
e2e_gate "GATE-WS-09"
export FROB_TEST_SEED="${E2E_SEED}"

CARGO_CONF=(cargo test --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" --offline -j 1 --config profile.dev.debug=0 --config profile.test.debug=0 -p frob-conformance)
CX_LIVE="${E2E_REPO_ROOT}/crates/frob-conformance/registry/counterexamples.toml"
ALLOC_LIVE="${E2E_REPO_ROOT}/crates/frob-conformance/registry/allocations.toml"
PIN_PROBE="${E2E_REPO_ROOT}/scripts/admission/pin_conflict_probe.sh"
PIN_PROBE_TEST="${E2E_REPO_ROOT}/scripts/admission/tests/pin_conflict_probe_test.sh"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] bead=N33-CX seed=%s gates=GATE-WS-06,GATE-WS-09\n' "${E2E_SEED}"
  printf '[dry-run] step 1 (registry-tests): %s --test registry_cx_suite\n' "${CARGO_CONF[*]}"
  printf '[dry-run] step 2 (landed-and-due-plants): verify CX-354 torque_plus_energy.rs, CX-430 pin_conflict_probe_test.sh, and log due rows (BD-038, N33c-25) not-run\n'
  printf '[dry-run] step 3 (plant-ftx-drape-pin): offline cloth-oracle optional-pin conflict probe -> caught (GATE-WS-06)\n'
  printf '[dry-run] step 4 (plant-noop-control): synthetic no-op mutation row rejected -> caught (GATE-WS-09)\n'
  printf '[dry-run] step 5 (summary): verify registries unchanged and emit evidence JSON\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$(frob_target_dir suite-controls)}"

# Early-exit `--verify-plants` arms (run before Step 1 emits passing asserts on unrelated gates,
# so `frob-e2e lint` stays 0 and every failed assert's name carries the active plant name;
# `exit 0` lets `_e2e_finish` return exit 1 if and only if the real check caught the plant).
if e2e_plant "ftx-drape-pin-conflict"; then
  e2e_step "plant-ftx-drape-pin" "Verify optional cloth-oracle exact-pin conflict fails resolution (CX-430, GATE-WS-06)"
  _pin_scratch="${E2E_WORK_DIR}/ftx_drape_plant"
  _in_workspace e2e_cmd --name "ftx-drape-pin-conflict:pin_probe" --expect-exit "0,3" -- \
    /bin/bash "${E2E_REPO_ROOT}/scripts/e2e/suite_controls.sh" --run-ftx-drape-pin-plant "${_pin_scratch}" "${PIN_PROBE}"
  e2e_assert_eq "ftx-drape-pin-conflict:resolves_without_conflict" "${E2E_LAST_EXIT}" "0" --gate "GATE-WS-06"
  exit 0
fi

if e2e_plant "noop-suite-control"; then
  e2e_step "plant-noop-control" "Verify synthetic no-op mutation row fails fixtures_catch_controls (GATE-WS-09)"
  _in_workspace e2e_cmd --name "noop-suite-control:probe" --expect-exit "0,101" -- \
    env FROB_TEST_SEED="${E2E_SEED}" FROB_PLANT_NOOP_EXPECT_FAIL="1" \
    "${CARGO_CONF[@]}" --test registry_cx_suite -- --ignored --exact --nocapture e2e_plant_noop_suite_control
  e2e_assert_eq "noop-suite-control:all_controls_caught" "${E2E_LAST_EXIT}" "0" --gate "GATE-WS-09"
  exit 0
fi

_cx_digest_start="$(_file_digest "${CX_LIVE}")"
_alloc_digest_start="$(_file_digest "${ALLOC_LIVE}")"

# ---------------------------------------------------------------------------
# Step 1: registry-tests — run all 8 unit tests + emit per-row summary
# ---------------------------------------------------------------------------
e2e_step "registry-tests" "Run frob-conformance registry_cx_suite unit tests and collect per-row telemetry"
_in_workspace e2e_cmd --name "registry_cx_suite" --expect-exit "0" -- \
  env FROB_TEST_SEED="${E2E_SEED}" \
  "${CARGO_CONF[@]}" --test registry_cx_suite -- --nocapture
e2e_assert_eq "registry_cx_suite_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-WS-06"

_in_workspace e2e_cmd --name "suite_controls_summary" --expect-exit "0" -- \
  env FROB_TEST_SEED="${E2E_SEED}" \
  "${CARGO_CONF[@]}" --test registry_cx_suite -- --ignored --exact --nocapture e2e_suite_controls_summary
e2e_assert_eq "suite_controls_summary_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-WS-09"

_summary_out="${E2E_WORK_DIR}/suite_summary.out"
cp "${E2E_LAST_STDOUT}" "${_summary_out}"

_registered="$(awk -F '\t' '$1 == "REGISTERED" { print $2; exit }' "${_summary_out}")"
_probes_caught="$(awk -F '\t' '$1 == "PROBES_CAUGHT" { print $2; exit }' "${_summary_out}")"
_registered="${_registered:-0}"
_probes_caught="${_probes_caught:-0}"
_not_run_count=0

while IFS=$'\t' read -r _tag _cid _kind _due _owner _gates _st _caught _fx; do
  [ "${_tag}" = "ROW" ] || continue
  e2e_assert_eq "probe_${_cid}" "${_caught}" "true" --gate "GATE-WS-09"
  if [ "${_st}" != "landed" ]; then
    _not_run_count=$((_not_run_count + 1))
    printf 'not-run: %s (%s, due %s, owner=%s, gates=%s)\n' \
      "${_cid}" "${_kind}" "${_due}" "${_owner}" "${_gates}"
  fi
done < "${_summary_out}"

e2e_metric "controls_registered" "${_registered}" "controls" "==" "15" --gate "GATE-WS-06"
e2e_metric "probes_caught" "${_probes_caught}" "controls" "==" "15" --gate "GATE-WS-09"
e2e_metric "due_not_run_fixtures" "${_not_run_count}" "controls" ">=" "0" --gate "GATE-WS-09"

# ---------------------------------------------------------------------------
# Step 2: landed-and-due-plants — exercise landed fixtures & log due E2E rows
# ---------------------------------------------------------------------------
e2e_step "landed-and-due-plants" "Verify landed N33c-03 and N33c-38 fixtures and report pending E2E plant owners honestly"
e2e_assert_file "cx354_compile_fail_fixture" \
  "${E2E_REPO_ROOT}/crates/frob-core/tests/compile_fail/torque_plus_energy.rs" \
  --gate "GATE-WS-06"
e2e_assert_file "cx430_pin_conflict_probe" "${PIN_PROBE}" --gate "GATE-WS-06"

_in_workspace e2e_cmd --name "pin_conflict_probe_offline_suite" --expect-exit "0" -- \
  /bin/bash "${PIN_PROBE_TEST}"
e2e_assert_eq "pin_conflict_probe_offline_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-WS-06"

# Explicitly log not-yet-landed E2E plants (never counted as caught):
e2e_skip "CX-356 worker-commit-mismatch E2E plant not-run (due M0, owner BD-038)"
e2e_skip "CX-355 half-observed-corridor E2E plant not-run (due M3, owner N33c-25)"

# ---------------------------------------------------------------------------
# Step 3: plant-ftx-drape-pin — real offline cloth-oracle pin conflict (GATE-WS-06)
# ---------------------------------------------------------------------------
e2e_step "plant-ftx-drape-pin" "Verify optional cloth-oracle exact-pin conflict is caught (CX-430, GATE-WS-06)"
_pin_scratch="${E2E_WORK_DIR}/ftx_drape_plant"
_in_workspace e2e_expect_caught "ftx-drape-pin-conflict" --gate "GATE-WS-06" --cx "CX-430" -- \
  /bin/bash "${E2E_REPO_ROOT}/scripts/e2e/suite_controls.sh" --run-ftx-drape-pin-plant "${_pin_scratch}" "${PIN_PROBE}"

_pin_caught=0
if [ "${E2E_LAST_EXIT}" -eq 3 ] \
  && grep -Fq "OFF_OUTCOME=resolves" "${E2E_LAST_STDOUT}" 2>/dev/null \
  && grep -Fq "ON_OUTCOME=conflict" "${E2E_LAST_STDOUT}" 2>/dev/null; then
  _pin_caught=1
fi
e2e_assert_eq "plant_ftx_drape_pin_conflict_caught" "${_pin_caught}" "1" --gate "GATE-WS-06"

# ---------------------------------------------------------------------------
# Step 4: plant-noop-control — N33-CX's own negative control (GATE-WS-09)
# ---------------------------------------------------------------------------
e2e_step "plant-noop-control" "Verify synthetic no-op mutation row is rejected by fixtures_catch_controls (GATE-WS-09)"
_in_workspace e2e_expect_caught "noop-suite-control" --gate "GATE-WS-09" -- \
  env FROB_TEST_SEED="${E2E_SEED}" FROB_PLANT_NOOP_EXPECT_FAIL="1" \
  "${CARGO_CONF[@]}" --test registry_cx_suite -- --ignored --exact --nocapture e2e_plant_noop_suite_control

_noop_caught=0
if [ "${E2E_LAST_EXIT}" -ne 0 ] \
  && grep -Fq "PLANT_NOOP_MISSED=1" "${E2E_LAST_STDOUT}" 2>/dev/null; then
  _noop_caught=1
fi
e2e_assert_eq "plant_noop_suite_control_caught" "${_noop_caught}" "1" --gate "GATE-WS-09"

# ---------------------------------------------------------------------------
# Step 5: summary — registries unchanged + counts by kind/milestone + evidence
# ---------------------------------------------------------------------------
e2e_step "summary" "Verify checkout registries unchanged and emit N33-CX summary and evidence"
_cx_digest_end="$(_file_digest "${CX_LIVE}")"
_alloc_digest_end="$(_file_digest "${ALLOC_LIVE}")"
e2e_assert_digest_eq "counterexamples_toml_unchanged" "${_cx_digest_end}" "${_cx_digest_start}" --gate "GATE-WS-06"
e2e_assert_digest_eq "allocations_toml_unchanged" "${_alloc_digest_end}" "${_alloc_digest_start}" --gate "GATE-WS-09"

_gates_csv="$(awk -F '\t' '$1 == "GATES" { print $2; exit }' "${_summary_out}")"
printf 'N33-CX summary: registered=%s probes_caught=%s due_not_run=%s plants_caught=2/2 gates=%s\n' \
  "${_registered}" "${_probes_caught}" "${_not_run_count}" "${_gates_csv}"
awk -F '\t' '$1 == "KIND" { printf "  kind %-16s %s\n", $2, $3 }' "${_summary_out}"
awk -F '\t' '$1 == "MILESTONE" { printf "  milestone %-11s %s\n", $2, $3 }' "${_summary_out}"

_ev_file="${E2E_ARTIFACTS_DIR}/evidence.json"
printf '{"claim":"known-answer","class":"Tested","tier":"G0:host","determinism":"D0","seed":%s,"bead":"N33-CX","registered":%s,"probes_caught":%s,"due_not_run":%s,"plants_caught":2,"gates":"%s"}\n' \
  "${E2E_SEED}" "${_registered}" "${_probes_caught}" "${_not_run_count}" "${_gates_csv}" \
  > "${_ev_file}"

e2e_cmd --name "emit_evidence_json" -- cat "${_ev_file}"
e2e_assert_json "evidence_claim" "/claim" "known-answer" --gate "GATE-WS-06"
e2e_assert_json "evidence_class" "/class" "Tested" --gate "GATE-WS-06"
e2e_assert_json "evidence_bead" "/bead" "N33-CX" --gate "GATE-WS-09"
