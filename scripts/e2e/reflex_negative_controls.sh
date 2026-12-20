#!/usr/bin/env bash
# e2e: bead=N22-CX milestone=M1 labels=reflex,registry,frob-conformance gates=GATE-GAUNT-01,GATE-REFLEX-03,GATE-REFLEX-05,GATE-REFLEX-06,GATE-REFLEX-07,GATE-REFLEX-08,GATE-REFLEX-10,GATE-REFLEX-11,GATE-GAIT-01,GATE-GAIT-02,GATE-GAIT-04,GATE-GAIT-05,GATE-SHIELD-01,GATE-SHIELD-02,GATE-SHIELD-03,GATE-SHIELD-04,GATE-SHIELD-06,GATE-SHIELD-07 seed=0 timeout_s=900 needs=cpu plants=drop-plant,missing-bead,later-same-as,unknown-gate,unallocated-number,missed-history
#
# End-to-end verification of the Reflex counterexample registry (N22-CX, CX-234..CX-245
# and issued late block CX-513..CX-521 with slugs reflex-lift-resid..reflex-delay-kappa,
# 21 negative controls across 17 Reflex/Gait/Shield gates plus GATE-GAUNT-01):
#
#   1. unit-tests       Run `cargo test -p frob-conformance --test cx_reflex`
#                       covering every named N22-CX host arithmetic test, all 21 CX
#                       bindings, allocation validation, CX-243 fixture 16, CX-012
#                       linkage, and scratch negative controls.
#   2. seed-and-join    Stage an isolated scratch copy of the registry tree (never mutating
#                       the live checkout), run `seed_controls -- --ignored --exact seed`
#                       twice asserting byte-identical `controls.toml` digest, run
#                       `seed_join`, and run `e2e_n22_cx_verify_and_seed` to inspect
#                       `registry/control_history.ndjson` and report caught/missed/
#                       never_run/pending controls (failing if any control is `missed`).
#   3. planted-defects  Verify all six declared registry/history plants on isolated scratch
#                       copies with authentic libtest failure + specific row & rejection
#                       diagnostic: drop-plant, missing-bead, later-same-as, unknown-gate,
#                       unallocated-number, and missed-history.
#   4. summary          Confirm live checkout counterexamples.toml, allocations.toml, and
#                       controls.toml are untouched, emit caught/missed/never_run/pending
#                       metrics and touched gates, and write summary evidence JSON.
#
# Calls only cargo targets of its dependencies (no `frob` command).
# Never mutates the live checkout or records gate verdicts (STD-E2E).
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

_kv_field() {
  local line="$1" key="$2"
  local tok
  for tok in ${line}; do
    case "${tok}" in
      "${key}="*)
        printf '%s' "${tok#*=}"
        return 0
        ;;
    esac
  done
  return 1
}

# Reconcile the driver's independent seed pass with the scratch registries,
# including the last append for each NC. Pending is a subset of never_run.
_read_reflex_controls() {
  python3 -B - "$@" <<'PY'
from collections import Counter
import json, pathlib, re, subprocess, sys, tomllib

registry, stdout, summary = map(pathlib.Path, sys.argv[1:])

def require(ok, reason):
    if not ok:
        raise SystemExit(f"{stdout}: {reason}")

def digest(name):
    return subprocess.check_output(["b3sum", "--no-names", registry / name], text=True).strip()

def records(marker):
    # libtest can prefix the first line with "test <name> ... ".
    for line in lines:
        if marker in line:
            fields = {}
            for token in line.split(marker, 1)[1].split():
                key, _, value = token.partition("=")
                require(key and value and key not in fields, f"invalid token {token!r}")
                fields[key] = value
            yield fields

lines = stdout.read_text().splitlines()
summaries = list(records("REFLEX_CX_SUMMARY "))
require(len(summaries) == 1, f"expected one driver summary, got {len(summaries)}")
reported = summaries[0]
expected = {f"CX-{n}" for n in (*range(234, 246), *range(513, 522))}
rows = list(records("REFLEX_CX_CONTROL "))
require(Counter(r["seed"] for r in rows) == Counter(expected), "missing, duplicate or extra Reflex control")
catalogue = tomllib.loads((registry / "counterexamples.toml").read_text())["cx"]
cases = {c["id"]: c for c in catalogue if c["id"] in expected}
controls = [c for c in tomllib.loads((registry / "controls.toml").read_text())["control"] if c["seed"] in expected]
require(Counter(c["seed"] for c in controls) == Counter(expected), "expected one seeded NC per CX")
by_nc = {c["id"]: c for c in controls}
require(len(by_nc) == len(controls), "reused NC identifier")
latest = {}
history = registry / "control_history.ndjson"
if history.is_file():
    for line in history.read_text().splitlines():
        if line.strip():
            event = json.loads(line)
            latest[event["id"]] = event["outcome"]

counts = dict(entries=len(rows), plants=len(controls), caught=0, missed=0, pending=0, never_run=0)
gates = set()
for r in rows:
    cx, nc = r["seed"], r["control"]
    case = cases[cx]
    plant, = case["plant"]
    require(nc in by_nc and by_nc[nc]["seed"] == cx, f"{cx}: incorrect NC {nc}")
    require(r["slug"] == (case.get("slug") or "-") and r["plant"] == plant["id"] and
            r["bead"] == plant["id"].split(":")[0], f"{cx}: wrong slug, plant or bead")
    require(sorted(r["gates"].split(",")) == sorted(plant["gates"]) and
            set(plant["gates"]) <= set(by_nc[nc]["gate"]), f"{cx}: wrong gates")
    gates.update(plant["gates"])
    require(r["state"] in ("stale", "runnable") and re.fullmatch(r"M[0-9]+", r["milestone"]),
            f"{cx}: invalid plant state or milestone")
    outcome = r["latest"]
    require(outcome == latest.get(nc, "never-run"), f"{cx}: {nc} disagrees with history")
    if outcome == "caught":
        counts["caught"] += 1
    elif outcome in ("missed", "caught-unexpected"):
        counts["missed"] += 1
    else:
        require(outcome in ("never-run", "stale", "not-yet-due", "obligation"), f"{cx}: {outcome}")
        counts["never_run"] += 1
        counts["pending"] += r["state"] == "stale"
for key, count in counts.items():
    require(reported.get(key) == str(count), f"{key}={reported.get(key)}, expected {count}")
require(reported["gates"].split(",") == sorted(gates), "incomplete gate list")
ctrl = digest("controls.toml")
cx_hash = digest("counterexamples.toml")
require(reported["ctrl1_blake3"] == reported["ctrl2_blake3"] == ctrl, "seeded controls digest mismatch")
require(reported["cx_blake3"] == cx_hash, "counterexample digest mismatch")
summary.write_text(json.dumps(dict(bead="N22-CX", **counts, cx_blake3=cx_hash,
                                   controls_pass1_blake3=ctrl, controls_pass2_blake3=ctrl,
                                   gates=sorted(gates), controls=rows), indent=2, sort_keys=True) + "\n")
for r in rows:
    print(r["seed"], r["control"], r["latest"], " ".join(f"{k}={v}" for k, v in r.items()), sep="\t")
PY
}

_emit_reflex_controls() {
  local rows="$1" summary="$2" cx nc latest details status key
  while IFS=$'\t' read -r cx nc latest details; do
    case "${latest}" in
      caught) status=pass ;;
      missed|caught-unexpected) status=fail ;;
      *) status=skip ;;
    esac
    _e2e_emit_assert "${details}" check "${status}" --cx "${cx}" --nc "${nc}" \
      --observed "${latest}" --expected caught --diff-path "${cx}/${nc}/latest"
  done < "${rows}"
  for key in entries plants; do
    e2e_metric "${key}" "$(e2e_get --file "${summary}" "/${key}")" count == 21
  done
  for key in caught never_run pending; do
    e2e_metric "${key}" "$(e2e_get --file "${summary}" "/${key}")" count --observe
  done
  e2e_metric missed "$(e2e_get --file "${summary}" /missed)" count == 0 --gate GATE-GAUNT-01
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

_require_tests() {
  local label="$1" minimum="$2" count
  count=$(awk '/^test result: ok\. [0-9]+ passed; 0 failed;/ {n+=$4} END{print n+0}' "${E2E_LAST_STDOUT}")
  e2e_assert_eq "${label}_exit" "${E2E_LAST_EXIT}" 0 --gate GATE-GAUNT-01
  e2e_metric "${label}_passed" "${count}" count '>=' "${minimum}"
  [ "${E2E_LAST_EXIT}" = 0 ] && [ "${count}" -ge "${minimum}" ] || exit 1
}

_plant_output_proves_catch() {
  local exit_code="$1" driver_fn="$2" expected_reason="$3" expected_row="$4" out_file="$5"
  [ "${exit_code}" = "101" ] || return 1
  [ -f "${out_file}" ] || return 1
  grep -Fq "test ${driver_fn} ... FAILED" "${out_file}" || return 1
  grep -Fq "${expected_reason}" "${out_file}" || return 1
  grep -Fq "${expected_row}" "${out_file}" || return 1
  return 0
}

_stage_seed_scratch() {
  local src="$1" dst="$2"
  python3 -B - "${src}" "${dst}" <<'PY'
import pathlib, shutil, sys

src = pathlib.Path(sys.argv[1])
dst = pathlib.Path(sys.argv[2])
dst.mkdir(parents=True, exist_ok=True)

files = [
    "franken-stack.lock",
    "Cargo.toml",
    "registries/gates.toml",
    "registries/risks.toml",
    "registries/decisions.toml",
    "registries/refusals.toml",
    "registries/invariants.toml",
    "crates/frob-conformance/registry/allocations.toml",
    "crates/frob-conformance/registry/counterexamples.toml",
    "crates/frob-conformance/registry/known_answers.toml",
    "crates/frob-conformance/registry/controls.toml",
    "crates/frob-conformance/registry/rule_gates.toml",
    "crates/frob-conformance/registry/seed_map.toml",
    "crates/frob-conformance/registry/seed_findings.toml",
    "crates/frob-conformance/registry/relations.toml",
    "crates/frob-conformance/registry/pilots.toml",
    "crates/frob-conformance/registry/certifiers.toml",
    "crates/frob-conformance/registry/safety.toml",
    "crates/frob-conformance/registry/constructions.toml",
    "crates/frob-conformance/registry/bets.toml",
    "crates/frob-conformance/registry/obligations.toml",
    "crates/frob-conformance/registry/carried_v02.toml",
    "crates/frob-conformance/registry/control_history.ndjson",
    "crates/frob-conformance/registry/control_reviews.toml",
]
for rel in files:
    s = src / rel
    if s.is_file():
        d = dst / rel
        d.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(s, d)

for rel_dir in ("docs", "receipts", "fixtures"):
    s = src / rel_dir
    d = dst / rel_dir
    if s.is_dir() and not d.exists():
        d.symlink_to(s)
PY
}

if [ "${BASH_SOURCE[0]}" != "$0" ]; then
  return 0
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

e2e_init "reflex_negative_controls" "N22-CX" ${INIT_ARGS[@]+"${INIT_ARGS[@]}"}
for _g in \
  "GATE-GAUNT-01" \
  "GATE-REFLEX-03" \
  "GATE-REFLEX-05" \
  "GATE-REFLEX-06" \
  "GATE-REFLEX-07" \
  "GATE-REFLEX-08" \
  "GATE-REFLEX-10" \
  "GATE-REFLEX-11" \
  "GATE-GAIT-01" \
  "GATE-GAIT-02" \
  "GATE-GAIT-04" \
  "GATE-GAIT-05" \
  "GATE-SHIELD-01" \
  "GATE-SHIELD-02" \
  "GATE-SHIELD-03" \
  "GATE-SHIELD-04" \
  "GATE-SHIELD-06" \
  "GATE-SHIELD-07"; do
  e2e_gate "${_g}"
done
export FROB_TEST_SEED="${E2E_SEED}"

CARGO_CONF=(cargo test --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" --offline -j 1 --config profile.dev.debug=0 --config profile.test.debug=0 -p frob-conformance)

CX_LIVE="${E2E_REPO_ROOT}/crates/frob-conformance/registry/counterexamples.toml"
ALLOC_LIVE="${E2E_REPO_ROOT}/crates/frob-conformance/registry/allocations.toml"
CONTROLS_LIVE="${E2E_REPO_ROOT}/crates/frob-conformance/registry/controls.toml"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] bead=N22-CX seed=%s gates=GATE-GAUNT-01,GATE-REFLEX-03..11,GATE-GAIT-01..05,GATE-SHIELD-01..07\n' "${E2E_SEED}"
  printf '[dry-run] step 1 (unit-tests): %s --test cx_reflex\n' "${CARGO_CONF[*]}"
  printf '[dry-run] step 2 (seed-and-join): seed_controls -- --ignored --exact seed (x2 on scratch), seed_join, and e2e_n22_cx_verify_and_seed\n'
  printf '[dry-run] step 3 (planted-defects): drop-plant, missing-bead, later-same-as, unknown-gate, unallocated-number, missed-history\n'
  printf '[dry-run] step 4 (summary): verify live registries unchanged and emit caught/missed/never_run/pending metrics\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"
CARGO_TARGET_DIR="$(frob_target_dir "reflex-negative-controls-${E2E_RUN_ID}")"
export CARGO_TARGET_DIR CARGO_BUILD_BUILD_DIR="${CARGO_TARGET_DIR}" RCH_REQUIRE_REMOTE=1
mkdir -p "${CARGO_TARGET_DIR}"
frob_disk_preflight "${CARGO_TARGET_DIR}" 5

# Early-exit `--verify-plants` arms (precede Step 1 so `frob-e2e lint` stays 0 and every
# failed assert's name carries the active plant name; fails closed with exit 2 on launch/
# build/unrelated errors so missing cargo or compile failures never count as caught).
_run_plant_arm() {
  local _pname="$1" _pgate="$2" _preason="$3" _prow="$4"
  e2e_step "plant-${_pname}" "Verify Reflex registry plant ${_pname} is rejected on isolated scratch copy (${_pgate})"
  _in_workspace e2e_cmd --name "${_pname}:registry_check" --expect-exit "0,101" -- \
    env FROB_TEST_SEED="${E2E_SEED}" FROB_N22_CX_PLANT="${_pname}" \
    "${CARGO_CONF[@]}" --test cx_reflex -- --ignored --exact --nocapture --format=pretty e2e_n22_cx_verify_and_seed
  local _out_file="${E2E_WORK_DIR}/plant_${_pname}.combined.out"
  _combined_output_file "${_out_file}"
  if _plant_output_proves_catch "${E2E_LAST_EXIT}" "e2e_n22_cx_verify_and_seed" "${_preason}" "${_prow}" "${_out_file}"; then
    e2e_assert_eq "${_pname}:registry_check_rejected" "rejected:${_preason}:${_prow}" "accepted" --gate "${_pgate}"
    exit 0
  fi
  e2e_assert_eq "harness_driver_execution_error" "exit=${E2E_LAST_EXIT}" "libtest_failure_with_diagnostic" --gate "${_pgate}"
  exit 2
}

if e2e_plant "drop-plant"; then _run_plant_arm "drop-plant" "GATE-REFLEX-03" "PlantMissing" "CX-234"; fi
if e2e_plant "missing-bead"; then _run_plant_arm "missing-bead" "GATE-REFLEX-05" "plant-missing-bead" "CX-235"; fi
if e2e_plant "later-same-as"; then _run_plant_arm "later-same-as" "GATE-GAUNT-01" "SameAsInvalid" "CX-234"; fi
if e2e_plant "unknown-gate"; then _run_plant_arm "unknown-gate" "GATE-GAUNT-01" "unknown-gate" "GATE-SHIELD-999"; fi
if e2e_plant "unallocated-number"; then _run_plant_arm "unallocated-number" "GATE-GAUNT-01" "UnallocatedNumber" "CX-999"; fi
if e2e_plant "missed-history"; then _run_plant_arm "missed-history" "GATE-REFLEX-03" "control-missed" "CX-234"; fi

_cx_digest_start="$(_file_digest "${CX_LIVE}")"
_alloc_digest_start="$(_file_digest "${ALLOC_LIVE}")"
_controls_digest_start="$(_file_digest "${CONTROLS_LIVE}")"

# ---------------------------------------------------------------------------
# Step 1: unit-tests — run all named N22-CX host arithmetic & registry tests
# ---------------------------------------------------------------------------
e2e_step "unit-tests" "Run frob-conformance cx_reflex unit tests (CX-234..CX-245, CX-513..CX-521)"
_in_workspace e2e_cmd --name "cx_reflex_unit" --expect-exit "0" -- \
  env FROB_TEST_SEED="${E2E_SEED}" \
  "${CARGO_CONF[@]}" --test cx_reflex -- --nocapture --format=pretty
_require_tests cx_reflex_unit 31

# ---------------------------------------------------------------------------
# Step 2: seed-and-join — run seed_controls twice on scratch, verify digest & join
# ---------------------------------------------------------------------------
e2e_step "seed-and-join" "Run N38b-05 seeding twice on isolated scratch, verify digest idempotency, run seed_join, and inspect control_history.ndjson"
_seed_scratch="${E2E_WORK_DIR}/seed_scratch"
_stage_seed_scratch "${E2E_REPO_ROOT}" "${_seed_scratch}"
_scratch_controls="${_seed_scratch}/crates/frob-conformance/registry/controls.toml"

_in_workspace e2e_cmd --name "seed_controls_pass1" --expect-exit "0" -- \
  env FROB_TEST_SEED="${E2E_SEED}" FROB_SEED_ROOT="${_seed_scratch}" \
  "${CARGO_CONF[@]}" --test seed_controls -- --ignored --exact --nocapture --format=pretty seed
_require_tests seed_controls_pass1 1
_seed_ctrl_sha1="$(_file_digest "${_scratch_controls}")"

_in_workspace e2e_cmd --name "seed_controls_pass2" --expect-exit "0" -- \
  env FROB_TEST_SEED="${E2E_SEED}" FROB_SEED_ROOT="${_seed_scratch}" \
  "${CARGO_CONF[@]}" --test seed_controls -- --ignored --exact --nocapture --format=pretty seed
_require_tests seed_controls_pass2 1
_seed_line=$(grep -F "seed_controls: " "${E2E_LAST_STDOUT}")
e2e_assert_eq "seed_second_pass_noop" "$(_kv_field "${_seed_line}" noop)" true --gate GATE-GAUNT-01
e2e_assert_digest_eq "seed_scratch_output" "$(_kv_field "${_seed_line}" controls_blake3)" \
  "$(b3sum --no-names "${_scratch_controls}")" --gate GATE-GAUNT-01
_seed_ctrl_sha2="$(_file_digest "${_scratch_controls}")"

e2e_assert_digest_eq "seed_controls_second_pass_noop" "${_seed_ctrl_sha1}" "${_seed_ctrl_sha2}" --gate "GATE-GAUNT-01"

_in_workspace e2e_cmd --name "seed_join_scratch" --expect-exit "0" -- \
  env FROB_TEST_SEED="${E2E_SEED}" FROB_SEED_ROOT="${_seed_scratch}" \
  "${CARGO_CONF[@]}" --test seed_join -- --nocapture --format=pretty
_require_tests seed_join_scratch 4

_in_workspace e2e_cmd --name "n22_cx_verify_and_seed" --expect-exit "0" -- \
  env FROB_TEST_SEED="${E2E_SEED}" \
  "${CARGO_CONF[@]}" --test cx_reflex -- --ignored --exact --nocapture --format=pretty e2e_n22_cx_verify_and_seed

_summary_json="${E2E_WORK_DIR}/n22_cx_summary.json"
_rows="${E2E_WORK_DIR}/reflex_controls.tsv"
if ! _read_reflex_controls "${_scratch_controls%/*}" "${E2E_LAST_STDOUT}" "${_summary_json}" >"${_rows}" 2>"${_rows}.err"; then
  cat "${_rows}.err" >&2
  e2e_assert_eq driver_output "$(head -n 1 "${_rows}.err")" "complete seeded Reflex controls"
  exit 1
fi
_emit_reflex_controls "${_rows}" "${_summary_json}"
_require_tests n22_cx_verify_and_seed 1

# ---------------------------------------------------------------------------
# Step 3: planted-defects — confirm all six negative controls are rejected
# ---------------------------------------------------------------------------
e2e_step "planted-defects" "Verify all six N22-CX scratch plants fail with expected diagnostics"
_verify_inline_plant() {
  local _pname="$1" _pgate="$2" _preason="$3" _prow="$4"
  _in_workspace e2e_cmd --name "inline_plant_${_pname}" --expect-exit "101" -- \
    env FROB_TEST_SEED="${E2E_SEED}" FROB_N22_CX_PLANT="${_pname}" \
    "${CARGO_CONF[@]}" --test cx_reflex -- --ignored --exact --nocapture --format=pretty e2e_n22_cx_verify_and_seed
  local _out_file="${E2E_WORK_DIR}/inline_plant_${_pname}.combined.out"
  _combined_output_file "${_out_file}"
  if _plant_output_proves_catch "${E2E_LAST_EXIT}" "e2e_n22_cx_verify_and_seed" "${_preason}" "${_prow}" "${_out_file}"; then
    _e2e_emit_assert "inline_plant_${_pname}_caught" negative-control pass --caught true \
      --observed "exit=101 ${_preason} ${_prow}" --expected "driver rejection" --gate "${_pgate}"
  else
    e2e_assert_eq "inline_plant_${_pname}_caught" "missed_or_error(exit=${E2E_LAST_EXIT})" "caught" --gate "${_pgate}"
  fi
}

_verify_inline_plant "drop-plant" "GATE-REFLEX-03" "PlantMissing" "CX-234"
_verify_inline_plant "missing-bead" "GATE-REFLEX-05" "plant-missing-bead" "CX-235"
_verify_inline_plant "later-same-as" "GATE-GAUNT-01" "SameAsInvalid" "CX-234"
_verify_inline_plant "unknown-gate" "GATE-GAUNT-01" "unknown-gate" "GATE-SHIELD-999"
_verify_inline_plant "unallocated-number" "GATE-GAUNT-01" "UnallocatedNumber" "CX-999"
_verify_inline_plant "missed-history" "GATE-REFLEX-03" "control-missed" "CX-234"

# ---------------------------------------------------------------------------
# Step 4: summary — assert live registries untouched and emit summary artifact
# ---------------------------------------------------------------------------
e2e_step "summary" "Verify live checkout untouched and write N22-CX summary artifact"
_cx_digest_end="$(_file_digest "${CX_LIVE}")"
_alloc_digest_end="$(_file_digest "${ALLOC_LIVE}")"
_controls_digest_end="$(_file_digest "${CONTROLS_LIVE}")"

e2e_assert_digest_eq "live_counterexamples_unchanged" "${_cx_digest_start}" "${_cx_digest_end}" --gate "GATE-GAUNT-01"
e2e_assert_digest_eq "live_allocations_unchanged" "${_alloc_digest_start}" "${_alloc_digest_end}" --gate "GATE-GAUNT-01"
e2e_assert_digest_eq "live_controls_unchanged" "${_controls_digest_start}" "${_controls_digest_end}" --gate "GATE-GAUNT-01"

e2e_assert_file "n22_cx_summary" "${_summary_json}" --gate "GATE-GAUNT-01"
