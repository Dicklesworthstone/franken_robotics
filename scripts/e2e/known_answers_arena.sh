#!/usr/bin/env bash
# e2e: bead=N24-KA milestone=M1 labels=arena,registry gates= seed=2401 timeout_s=3300 needs=cpu plants=edited-truth,dropped-row,unregistered-control
#
# End-to-end verification of the Arena known-answer registry (N24-KA, KA-594..=KA-623
# plus the eight late rows KA-ARENA-W1..KA-ARENA-E2; GATE-ARENA-03..15, GATE-QUAL-01..03):
#
#   1. registry_tests     Run `registry_check`, `known_answers_arena` (all 11 unit tests),
#                         `known_answer_registry`, `known_answers_delivery`, and
#                         `registry_allocations`.
#   2. tier_rows          Inspect all 38 Arena rows through `g1_known_answers`'s cross-tier
#                         dispatcher (`tier_main_with_peers` across G0/G1/G3/G4/G5) with
#                         `FROB_TEST_SEED=2401` (raising `FROB_MILESTONE` per future-due row
#                         without awarding current credit) and run the chapter mutation lane
#                         (`e2e_tier g1_known_answers ch:24 --mutations`), logging each row's
#                         outcome (`pass`, `fail`, `obligation`, `unbound`) without ever
#                         counting an unbound carrier as passed.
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
  export CARGO_BUILD_BUILD_DIR="${CARGO_TARGET_DIR}"
  export CARGO_PROFILE_DEV_DEBUG=0
  export CARGO_PROFILE_TEST_DEBUG=0
  mkdir -p "${CARGO_TARGET_DIR}"
  frob_disk_preflight "${CARGO_TARGET_DIR}" 5
  export RCH_REQUIRE_REMOTE=1
  export CARGO_BUILD_JOBS=1
  export FROB_GAUNTLET_RECEIPTS_DIR="${E2E_WORK_DIR}/receipts"
  export FROB_KA_SCRATCH="${E2E_WORK_DIR}/scratch"
  mkdir -p "${FROB_GAUNTLET_RECEIPTS_DIR}" "${FROB_KA_SCRATCH}"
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
extra_failed=0
control_obligations=0
row_obligations=0
unbound=0
numbered_count=0
late_count=0

while IFS=$'\t' read -r key due tier sites tol owner ctrl_yes; do
  [ -n "${key}" ] || continue
  [[ "${due}" =~ ^M[0-8]$ ]] || exit 2
  if [[ "${key}" == KA-ARENA-* ]]; then
    late_count=$((late_count + 1))
  else
    numbered_count=$((numbered_count + 1))
  fi
  if [ "${ctrl_yes}" = "no" ]; then
    control_obligations=$((control_obligations + 1))
  fi

  # A future-due row (M2/M3 when THROUGH=M1) gets an empty selection in
  # g1_known_answers unless inspected at its own due milestone; never award
  # current credit for a future-milestone pass.
  FROB_MILESTONE="${THROUGH}"
  if [ "${due#M}" -gt "${THROUGH#M}" ]; then
    FROB_MILESTONE="${due}"
  fi
  export FROB_MILESTONE

  tier_bin="$(_tier_bin_for "${tier}")"
  e2e_step "row_${key}" "Inspect Arena row ${key} (${tier}/${tier_bin} · ${sites}, owner=${owner}, due=${due}, queried=${FROB_MILESTONE}, tol=${tol}, ctrl=${ctrl_yes})"
  # Dispatch through g1_known_answers (`tier_main_with_peers` across G0/G1/G2/G3/G4/G5):
  # bare tier binaries (e.g. g5_determinism for KA-597) reject unbound rows with
  # EmptySelection and write no receipt, whereas g1_known_answers routes to the
  # declared peer tier and always emits an auditable Gauntlet receipt.
  _in_workspace e2e_tier "g1_known_answers" "ka:${key}" --expect-exit 0,101
  if [ "${DRY}" = "1" ]; then
    continue
  fi

  receipt="${E2E_LAST_RECEIPT}"
  e2e_assert_file "${key}_receipt" "${receipt}"
  state="$(python3 -B - "${receipt}" "${key}" "${sites}" "${ctrl_yes}" "${E2E_LAST_EXIT}" <<'PY'
import json, pathlib, sys
doc = json.loads(pathlib.Path(sys.argv[1]).read_text("utf-8"))
expected_key = sys.argv[2]
expected_sites = {s for s in sys.argv[3].split(",") if s}
ctrl_yes = sys.argv[4]
exit_code = int(sys.argv[5])

if doc.get("filter") != f"ka:{expected_key}" or not expected_sites:
    print("fail")
    sys.exit(0)
ka = (doc.get("counts") or {}).get("known_answers") or {}
if ka.get("due") != 1 or ka.get("failed", -1) != 0 or ka.get("controls_missed", -1) != 0:
    print("fail")
    sys.exit(0)
controls = doc.get("controls", [])
if not isinstance(controls, list):
    print("fail")
    sys.exit(0)
if any(not isinstance(c, dict) or c.get("outcome") != "caught" for c in controls):
    print("fail")
    sys.exit(0)
caught_ids = {c.get("id", "") for c in controls}
if "NC-0544" not in caught_ids or "NC-0545" not in caught_ids:
    print("fail")
    sys.exit(0)
entries = doc.get("entries", [])
if not isinstance(entries, list) or not entries:
    print("fail")
    sys.exit(0)
seen_ids = set()
seen_sites = set()
outcomes = []
for e in entries:
    if not isinstance(e, dict):
        print("fail")
        sys.exit(0)
    eid = e.get("id", "")
    esite = e.get("site", "")
    if not esite or eid != f"ka:{expected_key}@{esite}" or esite not in expected_sites or eid in seen_ids:
        print("fail")
        sys.exit(0)
    seen_ids.add(eid)
    seen_sites.add(esite)
    out = e.get("outcome", "")
    if out not in ("pass", "unbound", "obligation", "skipped", "conditional"):
        print("fail")
        sys.exit(0)
    if out == "pass":
        if ctrl_yes == "no":
            print("fail")
            sys.exit(0)
        m = e.get("measured")
        if (
            not isinstance(m, dict)
            or not str(m.get("value", "")).strip()
            or not str(m.get("threshold", "")).strip()
        ):
            print("fail")
            sys.exit(0)
    outcomes.append(out)
if seen_sites != expected_sites:
    print("fail")
    sys.exit(0)
if any(o == "unbound" for o in outcomes):
    print("unbound")
elif any(o in ("obligation", "skipped", "conditional") for o in outcomes):
    print("obligation")
elif all(o == "pass" for o in outcomes):
    print("pass" if exit_code == 0 else "fail")
else:
    print("fail")
PY
)"
  if [ "${state}" = "pass" ] && [ "${FROB_MILESTONE}" != "${THROUGH}" ]; then
    state="obligation"
  fi
  verdict="skip"
  case "${state}" in
    pass) passed=$((passed + 1)); verdict="pass" ;;
    fail) failed=$((failed + 1)); verdict="fail" ;;
    unbound) unbound=$((unbound + 1)); verdict="skip" ;;
    obligation) row_obligations=$((row_obligations + 1)); verdict="skip" ;;
  esac
  _e2e_emit_assert "${key} owner=${owner} tol=${tol} tier=${tier} target=${tier_bin} sites=${sites} due=${due} queried=${FROB_MILESTONE} control=${ctrl_yes} outcome=${state}" \
    check "${verdict}" --ka "${key}" --observed "${state}" --expected "valid-runner-outcome"
done <<EOF
${ROWS_TSV}
EOF
FROB_MILESTONE="${THROUGH}"
export FROB_MILESTONE

# Mutation lane pass with --features gauntlet-mutations through G1's cross-tier
# chapter selector (`ch:24` covers all 38 §24 Arena rows across G0/G1/G3/G4/G5,
# runs registered controls including NC-0544/NC-0545 plus seeded Arena controls,
# and captures a canonical Gauntlet receipt via e2e_tier).
e2e_step "tier_mutations" "Verify Arena chapter and registered controls under --features gauntlet-mutations"
FROB_MILESTONE="M3"
if [ "${THROUGH#M}" -gt 3 ]; then
  FROB_MILESTONE="${THROUGH}"
fi
export FROB_MILESTONE
_in_workspace e2e_tier "g1_known_answers" "ch:24" --mutations --expect-exit 0,101
if [ "${DRY}" != "1" ]; then
  mut_receipt="${E2E_LAST_RECEIPT}"
  e2e_assert_file "tier_mutations_ch24_receipt" "${mut_receipt}"
  arena_rows_file="${E2E_SCRATCH_DIR}/arena_rows.tsv"
  printf '%s\n' "${ROWS_TSV}" > "${arena_rows_file}"
  mut_check="$(python3 -B - "${mut_receipt}" "${arena_rows_file}" "${E2E_LAST_EXIT}" <<'PY'
import json, pathlib, sys
doc = json.loads(pathlib.Path(sys.argv[1]).read_text("utf-8"))
rows_path = pathlib.Path(sys.argv[2])
exit_code = int(sys.argv[3])

expected_pairs = {}
for line in rows_path.read_text("utf-8").splitlines():
    if not line.strip():
        continue
    key, _due, _tier, sites_csv, _tol, _owner, ctrl_yes = line.split("\t")
    for s in sites_csv.split(","):
        if s:
            expected_pairs[(key, s)] = ctrl_yes

ka = (doc.get("counts") or {}).get("known_answers") or {}
due = ka.get("due", 0)
missed = ka.get("controls_missed", -1)
failed_rows = ka.get("failed", -1)
unbound_rows = ka.get("unbound", 0)
oblig_rows = ka.get("obligations", 0)
skipped_sites = ka.get("skipped_sites", 0)

controls = doc.get("controls", [])
controls_ok = (
    isinstance(controls, list)
    and all(isinstance(c, dict) and c.get("outcome") == "caught" for c in controls)
)
caught_ids = {c.get("id", "") for c in controls if isinstance(c, dict) and c.get("outcome") == "caught"}

entries = doc.get("entries", [])
entries_ok = isinstance(entries, list) and bool(expected_pairs)
seen_pairs = set()
non_pass_entries = 0
if entries_ok:
    for e in entries:
        if not isinstance(e, dict):
            entries_ok = False
            break
        eid = e.get("id", "")
        esite = e.get("site", "")
        if not eid.startswith("ka:") or "@" not in eid:
            entries_ok = False
            break
        ekey, id_site = eid[3:].split("@", 1)
        pair = (ekey, esite)
        if not ekey or id_site != esite or pair not in expected_pairs or pair in seen_pairs:
            entries_ok = False
            break
        seen_pairs.add(pair)
        out = e.get("outcome", "")
        if out not in ("pass", "unbound", "obligation", "skipped", "conditional"):
            entries_ok = False
            break
        if out == "pass":
            if expected_pairs[pair] == "no":
                entries_ok = False
                break
            m = e.get("measured")
            if (
                not isinstance(m, dict)
                or not str(m.get("value", "")).strip()
                or not str(m.get("threshold", "")).strip()
            ):
                entries_ok = False
                break
        else:
            non_pass_entries += 1
if entries_ok and seen_pairs != set(expected_pairs.keys()):
    entries_ok = False

all_clear_exit_ok = (
    exit_code == 0 or (non_pass_entries > 0 and (unbound_rows > 0 or oblig_rows > 0 or skipped_sites > 0))
)
ok = (
    doc.get("filter") == "ch:24"
    and due == 38
    and missed == 0
    and failed_rows == 0
    and controls_ok
    and entries_ok
    and all_clear_exit_ok
    and "NC-0544" in caught_ids
    and "NC-0545" in caught_ids
)
print(f"{1 if ok else 0}\t{due}\t{missed}\t{failed_rows}\t{1 if entries_ok else 0}")
PY
)"
  IFS=$'\t' read -r mut_ok mut_due mut_missed mut_failed mut_entries_ok <<EOF
${mut_check}
EOF
  e2e_assert_eq "tier_mutations_ch24_due" "${mut_due}" "38"
  e2e_assert_eq "tier_mutations_ch24_controls_missed" "${mut_missed}" "0"
  e2e_assert_eq "tier_mutations_ch24_failed" "${mut_failed}" "0"
  e2e_assert_eq "tier_mutations_ch24_entries_covered" "${mut_entries_ok}" "1"
  e2e_assert_eq "tier_mutations_ch24_ok" "${mut_ok}" "1"
  if [ "${mut_ok}" != "1" ]; then
    extra_failed=$((extra_failed + 1))
  fi
fi
FROB_MILESTONE="${THROUGH}"
export FROB_MILESTONE

# ---------------------------------------------------------------------------
# Step 3: Metrics
# ---------------------------------------------------------------------------
e2e_step "metrics" "Record Arena registry counts and gate coverage"
e2e_metric "arena_rows_total" "${ROW_COUNT}" "rows" "==" "38"
e2e_metric "arena_rows_numbered" "${numbered_count}" "rows" "==" "30"
e2e_metric "arena_rows_late" "${late_count}" "rows" "==" "8"
e2e_metric "arena_rows_control_obligations" "${control_obligations}" "rows" "==" "11"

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
    extra_failed=$((extra_failed + 1))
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
e2e_metric "rows_obligations" "${row_obligations}" "rows" --observe
e2e_assert_eq "rows_denominator" "$((passed + failed + unbound + row_obligations))" "38"

if [ "$((failed + extra_failed))" -gt 0 ]; then
  exit 1
fi
if [ "${passed}" -ne 38 ]; then
  e2e_skip "Arena registry verified (30 numbered + 8 late, ${control_obligations} plan-time control obligations, 3/3 plants caught); mechanism rows passed=${passed} obligation=${row_obligations} unbound=${unbound}"
  exit 77
fi
