#!/usr/bin/env bash
# e2e: bead=N24-KA milestone=M1 labels=arena,registry gates= seed=2401 timeout_s=3300 needs=cpu plants=edited-truth,dropped-row,unregistered-control
#
# End-to-end verification of the Arena known-answer registry (N24-KA, KA-594..=KA-623
# plus the eight late rows KA-ARENA-W1..KA-ARENA-E2; GATE-ARENA-03..15, GATE-QUAL-01..03):
#
#   1. registry_tests     Run `registry_check`, `known_answers_arena` (all 11 unit tests),
#                         `known_answer_registry`, `known_answers_delivery`, and
#                         `registry_allocations`.
#   2. tier_rows          Run all 38 Arena rows on their declared tiers (`g1_known_answers`,
#                         `g0_laws`, `g3_metamorphic`, `g4_chaos`, `g5_determinism`) with
#                         `FROB_TEST_SEED=2401` and with `--features gauntlet-mutations`,
#                         logging each row's outcome (`pass`, `fail`, `obligation`, `unbound`)
#                         without ever counting an unbound carrier as passed.
#   3. planted_negatives  Plant all three registry negative controls on isolated scratch
#                         copies (`edited-truth`, `dropped-row`, `unregistered-control`)
#                         and prove each fails its exact named test with expected diagnostics.
#   4. digests_and_exit   Verify committed registries are untouched; exit 0 only when all
#                         38 rows pass and no control is missed; exit 77 honestly while
#                         carrying mechanism beads remain unbound.
#
# Calls no `frob` verb (ADR-GAUNT-01). Never mutates committed files or calls `record_gate`.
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

_hits() {
  awk -v marker="$1" 'index($0, marker) {n++} END {print n+0}' "$2"
}

_stage_scratch_tree() {
  local src="$1"
  local dst="$2"
  python3 -B - "${src}" "${dst}" <<'PY'
import os, pathlib, shutil, sys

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

deriv_src = src / "docs/derivations"
deriv_dst = dst / "docs/derivations"
if deriv_src.is_dir():
    for f in sorted(deriv_src.rglob("*.md")):
        rel = f.relative_to(deriv_src)
        dp = deriv_dst / rel
        dp.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(f, dp)

for rel_dir in ["fixtures", "receipts"]:
    sp = src / rel_dir
    dp = dst / rel_dir
    if sp.is_dir() and not dp.exists():
        dp.parent.mkdir(parents=True, exist_ok=True)
        os.symlink(sp, dp)
PY
}

_apply_n24_plant() {
  local kind="$1"
  local scratch="$2"
  python3 -B - "${kind}" "${scratch}" <<'PY'
import pathlib, sys

kind = sys.argv[1]
scratch = pathlib.Path(sys.argv[2])
ka_path = scratch / "crates/frob-conformance/registry/known_answers.toml"
text = ka_path.read_text(encoding="utf-8")

if kind == "edited-truth":
    old = "625/256"
    new = "624/256"
    assert old in text, "missing 625/256 marker in KA-602"
    ka_path.write_text(text.replace(old, new, 1), encoding="utf-8")
elif kind == "dropped-row":
    start = text.index('[[ka]]\nid = "KA-611"\n')
    end = text.index('\n[[ka]]\nid = "KA-612"\n', start)
    ka_path.write_text(text[:start] + text[end + 1:], encoding="utf-8")
elif kind == "unregistered-control":
    old = 'control = { text = "Composition of raw margins: the raw minimum is 0.02 in metres (clearance binds) and 3 with the clearance in millimetres (thermal binds)", nc = [] }'
    new = 'control = { text = "", nc = [] }'
    assert old in text, "missing KA-594 control marker"
    ka_path.write_text(text.replace(old, new, 1), encoding="utf-8")
else:
    raise SystemExit(f"unknown plant kind: {kind}")
PY
}

_plant_output_proves_catch() {
  local rc="$1"
  local logfile="$2"
  local test_fn="$3"
  local tok1="$4"
  local tok2="$5"
  if [ "${rc}" != "101" ]; then
    return 1
  fi
  if [ "$(_hits "test ${test_fn} ... FAILED" "${logfile}")" -lt 1 ]; then
    return 1
  fi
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
    e2e_assert_eq "${label}" "1" "1"
    return 0
  fi
  e2e_assert_eq "${label}" "0" "1"
  return 1
}

_tier_bin_for() {
  case "$1" in
    G0) printf 'g0_laws\n' ;;
    G1) printf 'g1_known_answers\n' ;;
    G3) printf 'g3_metamorphic\n' ;;
    G4) printf 'g4_chaos\n' ;;
    G5) printf 'g5_determinism\n' ;;
    *) printf 'g1_known_answers\n' ;;
  esac
}

if [[ "${BASH_SOURCE[0]}" != "$0" ]]; then
  return 0
fi

if [[ "${1:-}" == "--dry-run" ]]; then
  export E2E_DRY_RUN=1
  shift
fi

e2e_init "known_answers_arena" "N24-KA" "$@"
cd "${E2E_REPO_ROOT}" || exit 2

DRY="${E2E_DRY_RUN:-0}"
export FROB_TEST_SEED="${E2E_SEED}"
export FROB_MILESTONE="${FROB_MILESTONE:-M1}"
THROUGH="${FROB_MILESTONE}"
[[ "${THROUGH}" =~ ^M[0-8]$ ]] || exit 2

if [ "${DRY}" != "1" ]; then
  CARGO_TARGET_DIR="$(frob_target_dir "frob-n24-ka-${E2E_RUN_ID}")"
  export CARGO_TARGET_DIR
  mkdir -p "${CARGO_TARGET_DIR}"
  frob_disk_preflight "${CARGO_TARGET_DIR}" 5
  export RCH_REQUIRE_REMOTE=1
  export CARGO_BUILD_JOBS=1
  export FROB_GAUNTLET_RECEIPTS_DIR="${E2E_WORK_DIR}/receipts"
  export FROB_KA_SCRATCH="${E2E_WORK_DIR}/scratch"
  mkdir -p "${FROB_GAUNTLET_RECEIPTS_DIR}" "${FROB_KA_SCRATCH}"
fi

CARGO_TEST=(cargo test --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" -j 1 -p frob-conformance --test)

_run_verify_plant() {
  local plant="$1"
  local test_fn="$2"
  local tok1="$3"
  local tok2="$4"
  local pdir="${E2E_WORK_DIR}/verify-plant-${plant}"
  e2e_step "plant_${plant}" "Verify planted defect ${plant} fails ${test_fn}"
  if [ "${DRY}" = "1" ]; then
    e2e_cmd --name "plant_${plant}" -- "${CARGO_TEST[@]}" known_answers_arena -- --exact "${test_fn}" --nocapture
    exit 77
  fi
  _stage_scratch_tree "${E2E_REPO_ROOT}" "${pdir}"
  _apply_n24_plant "${plant}" "${pdir}"
  _in_workspace e2e_cmd --name "plant_${plant}" --expect-exit 0,101 -- \
    env "FROB_N24_KA_ROOT=${pdir}" "${CARGO_TEST[@]}" known_answers_arena -- --exact "${test_fn}" --nocapture
  local combined="${E2E_WORK_DIR}/verify_${plant}.combined.log"
  cat "${E2E_LAST_STDOUT}" "${E2E_LAST_STDERR}" > "${combined}" 2>/dev/null || true
  local proved=0
  if _plant_output_proves_catch "${E2E_LAST_EXIT}" "${combined}" "${test_fn}" "${tok1}" "${tok2}"; then
    proved=1
  fi
  e2e_assert_eq "plant_${plant}_proved" "${proved}" "0"
  exit 0
}

if e2e_plant "edited-truth"; then
  _run_verify_plant "edited-truth" "derived_values_recompute" "KA-602" "625/256"
elif e2e_plant "dropped-row"; then
  _run_verify_plant "dropped-row" "arena_registry_loads" "KA-611" "gap"
elif e2e_plant "unregistered-control"; then
  _run_verify_plant "unregistered-control" "arena_registry_loads" "KA-594" "control.text"
fi

LIVE_KA="${E2E_REPO_ROOT}/crates/frob-conformance/registry/known_answers.toml"
LIVE_ALLOC="${E2E_REPO_ROOT}/crates/frob-conformance/registry/allocations.toml"
LIVE_CONTROLS="${E2E_REPO_ROOT}/crates/frob-conformance/registry/controls.toml"
KA_BEFORE=""
ALLOC_BEFORE=""
CONTROLS_BEFORE=""
if [ "${DRY}" != "1" ]; then
  KA_BEFORE="$(_file_digest "${LIVE_KA}")"
  ALLOC_BEFORE="$(_file_digest "${LIVE_ALLOC}")"
  CONTROLS_BEFORE="$(_file_digest "${LIVE_CONTROLS}")"
fi

# ---------------------------------------------------------------------------
# Step 1: Registry suite tests
# ---------------------------------------------------------------------------
for target in registry_check known_answers_arena known_answer_registry known_answers_delivery registry_allocations; do
  e2e_step "${target}" "Run ${target} against live registries"
  _in_workspace e2e_cmd --name "${target}" -- \
    "${CARGO_TEST[@]}" "${target}" -- --test-threads=1 --nocapture --format=pretty
  if [ "${DRY}" = "1" ]; then continue; fi
  e2e_assert_eq "${target}_exit" "${E2E_LAST_EXIT}" "0"
  if [ "${target}" = "known_answers_arena" ]; then
    e2e_assert_eq "known_answers_arena_11_passed" "$(_hits '11 passed; 0 failed' "${E2E_LAST_STDOUT}")" "1"
  fi
done

# ---------------------------------------------------------------------------
# Step 2: Inspect all 38 Arena rows and run declared tier + mutation lanes
# ---------------------------------------------------------------------------
ROWS_TSV="$(python3 -B - "${LIVE_KA}" <<'PY'
import pathlib, sys, tomllib

ka_path = pathlib.Path(sys.argv[1])
rows = tomllib.loads(ka_path.read_text("utf-8"))["ka"]
late_slugs = {
    "KA-ARENA-W1", "KA-ARENA-W2", "KA-ARENA-A1", "KA-ARENA-A2",
    "KA-ARENA-I1", "KA-ARENA-I2", "KA-ARENA-E1", "KA-ARENA-E2",
}
for r in rows:
    rid = r.get("id", "")
    slug = r.get("slug", "")
    is_num = rid.startswith("KA-") and rid[3:].isdigit() and 594 <= int(rid[3:]) <= 623
    if not (is_num or slug in late_slugs):
        continue
    key = rid if rid else slug
    tol = r["tolerance"]["kind"]
    if tol == "gate":
        tol = f"gate({r['tolerance']['id']})"
    elif tol == "rel":
        tol = f"rel({r['tolerance']['value']})"
    elif tol == "printed-digits":
        tol = f"printed-digits({r['tolerance']['digits']})"
    ctrl_txt = r["control"]["text"].strip()
    ctrl_yes = "no" if (not ctrl_txt or ctrl_txt.lower().startswith("none stated")) else "yes"
    owner = r.get("owner", "") or "none"
    print(key, r["due"], r["tier"], ",".join(r["sites"]), tol, owner, ctrl_yes, sep="\t")
PY
)"

ROW_COUNT="$(printf '%s\n' "${ROWS_TSV}" | awk 'NF{n++} END{print n+0}')"
e2e_assert_eq "arena_total_rows" "${ROW_COUNT}" "38"

passed=0
failed=0
obligations=0
unbound=0
numbered_count=0
late_count=0

while IFS=$'\t' read -r key due tier sites tol owner ctrl_yes; do
  [ -n "${key}" ] || continue
  if [[ "${key}" == KA-ARENA-* ]]; then
    late_count=$((late_count + 1))
  else
    numbered_count=$((numbered_count + 1))
  fi
  if [ "${ctrl_yes}" = "no" ]; then
    obligations=$((obligations + 1))
  fi

  tier_bin="$(_tier_bin_for "${tier}")"
  e2e_step "row_${key}" "Inspect Arena row ${key} (${tier} · ${sites}, owner=${owner}, due=${due}, tol=${tol}, ctrl=${ctrl_yes})"
  _in_workspace e2e_tier "${tier_bin}" "ka:${key}" --expect-exit 0,101
  if [ "${DRY}" = "1" ]; then
    continue
  fi

  receipt="${E2E_LAST_RECEIPT}"
  e2e_assert_file "${key}_receipt" "${receipt}"
  state="$(python3 -B - "${receipt}" "${ctrl_yes}" <<'PY'
import json, pathlib, sys
doc = json.loads(pathlib.Path(sys.argv[1]).read_text("utf-8"))
ctrl_yes = sys.argv[2]
entries = doc.get("entries", [])
if not entries:
    print("unbound")
    sys.exit(0)
outcomes = [e.get("outcome", "") for e in entries]
if any(o not in ("pass", "unbound", "obligation", "skipped", "conditional") for o in outcomes):
    print("fail")
elif any(o == "pass" and ctrl_yes == "no" for o in outcomes):
    print("fail")
elif any(o == "unbound" for o in outcomes):
    print("unbound")
elif any(o in ("obligation", "skipped", "conditional") for o in outcomes):
    print("obligation")
elif all(o == "pass" for o in outcomes):
    print("pass")
else:
    print("fail")
PY
)"
  verdict="skip"
  case "${state}" in
    pass) passed=$((passed + 1)); verdict="pass" ;;
    fail) failed=$((failed + 1)); verdict="fail" ;;
    unbound) unbound=$((unbound + 1)); verdict="skip" ;;
    obligation) verdict="skip" ;;
  esac
  _e2e_emit_assert "${key} owner=${owner} tol=${tol} tier=${tier} sites=${sites} control=${ctrl_yes} outcome=${state}" \
    check "${verdict}" --ka "${key}" --observed "${state}" --expected "valid-runner-outcome"
done <<EOF
${ROWS_TSV}
EOF

# Mutation lane pass with --features gauntlet-mutations across declared Arena tiers.
e2e_step "tier_mutations" "Verify registered Arena controls under --features gauntlet-mutations"
for tier_bin in g1_known_answers g0_laws g3_metamorphic g4_chaos g5_determinism; do
  _in_workspace e2e_cmd --name "mut_${tier_bin}" --expect-exit 0,101 -- \
    cargo test --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" -j 1 -p frob-conformance \
      --features gauntlet-mutations --test "${tier_bin}" -- "ka:KA-59"
  if [ "${DRY}" = "1" ]; then continue; fi
  if [ "${E2E_LAST_EXIT}" != "0" ]; then
    failed=$((failed + 1))
  fi
done

# ---------------------------------------------------------------------------
# Step 3: Metrics
# ---------------------------------------------------------------------------
e2e_step "metrics" "Record Arena registry counts and gate coverage"
e2e_metric "arena_rows_total" "${ROW_COUNT}" "rows" "==" "38"
e2e_metric "arena_rows_numbered" "${numbered_count}" "rows" "==" "30"
e2e_metric "arena_rows_late" "${late_count}" "rows" "==" "8"
e2e_metric "arena_rows_control_obligations" "${obligations}" "rows" "==" "11"

# ---------------------------------------------------------------------------
# Step 4: Planted registry negative controls on isolated scratch copies
# ---------------------------------------------------------------------------
e2e_step "planted_negatives" "Plant edited-truth, dropped-row, and unregistered-control on scratch copies"
if [ "${DRY}" = "1" ]; then
  e2e_cmd --name "neg_edited_truth" -- "${CARGO_TEST[@]}" known_answers_arena -- --exact derived_values_recompute --nocapture
  e2e_cmd --name "neg_dropped_row" -- "${CARGO_TEST[@]}" known_answers_arena -- --exact arena_registry_loads --nocapture
  e2e_cmd --name "neg_unregistered_control" -- "${CARGO_TEST[@]}" known_answers_arena -- --exact arena_registry_loads --nocapture
  exit 77
fi

_run_neg_case() {
  local plant="$1"
  local test_fn="$2"
  local tok1="$3"
  local tok2="$4"
  local pdir="${E2E_WORK_DIR}/scratch/neg-${plant}"
  _stage_scratch_tree "${E2E_REPO_ROOT}" "${pdir}"
  _apply_n24_plant "${plant}" "${pdir}"
  _in_workspace e2e_cmd --name "neg_${plant}" --expect-exit 0,101 -- \
    env "FROB_N24_KA_ROOT=${pdir}" "${CARGO_TEST[@]}" known_answers_arena -- --exact "${test_fn}" --nocapture
  if ! _assert_plant_catch "caught_${plant}" "${E2E_LAST_EXIT}" "${E2E_LAST_STDOUT}" "${E2E_LAST_STDERR}" "${test_fn}" "${tok1}" "${tok2}"; then
    failed=$((failed + 1))
  fi
}

_run_neg_case "edited-truth" "derived_values_recompute" "KA-602" "625/256"
_run_neg_case "dropped-row" "arena_registry_loads" "KA-611" "gap"
_run_neg_case "unregistered-control" "arena_registry_loads" "KA-594" "control.text"

# ---------------------------------------------------------------------------
# Step 5: Digest integrity and honest completion accounting
# ---------------------------------------------------------------------------
e2e_step "totals" "Verify committed registries untouched and summarize Arena outcomes"
e2e_assert_digest_eq "known_answers_untouched" "${KA_BEFORE}" "$(_file_digest "${LIVE_KA}")"
e2e_assert_digest_eq "allocations_untouched" "${ALLOC_BEFORE}" "$(_file_digest "${LIVE_ALLOC}")"
e2e_assert_digest_eq "controls_untouched" "${CONTROLS_BEFORE}" "$(_file_digest "${LIVE_CONTROLS}")"
e2e_metric "rows_passed" "${passed}" "rows" --observe
e2e_metric "rows_failed" "${failed}" "rows" "==" "0"
e2e_metric "rows_unbound" "${unbound}" "rows" --observe
e2e_metric "rows_obligations" "${obligations}" "rows" --observe

if [ "${failed}" -gt 0 ]; then
  exit 1
fi
if [ "${passed}" -ne 38 ]; then
  e2e_skip "Arena registry verified (30 numbered + 8 late, 11 control obligations, 3/3 plants caught); mechanism rows passed=${passed} unbound=${unbound}"
  exit 77
fi
