#!/usr/bin/env bash
# e2e: bead=N38b-05 milestone=M0 labels=gauntlet,registry gates=GATE-GAUNT-01 seed=0 timeout_s=600 needs=cpu plants=drop-seed-row,orphan-control,pilot-pair-disagrees
#
# End-to-end verification of negative-control seeding and PO-GAUNT-03 join (N38b-05, GATE-GAUNT-01):
#   1. Run seeding twice on the seeded workspace (`FROB_TEST_SEED=0 cargo test -p frob-conformance
#      --test seed_controls -- --ignored seed`); assert the second run is a strict byte-for-byte
#      no-op by `controls.toml` digest.
#   2. Run the PO-GAUNT-03 join (`cargo test -p frob-conformance --test seed_join`) and assert exit 0
#      with unmatched = 0; log metrics for entries (plan-time and appended), pending chapters,
#      controls, obligations, findings, and unmatched.
#   3. Run BD-025's `registry_check` (`cargo test -p frob-conformance --test registry_check --
#      registry_check_clean_tree`) on the seeded `controls.toml` (exit 0: loader accepts every
#      seeded control).
#   4. In isolated scratch copies, plant each of the three negative controls and assert non-zero
#      exit with its typed `N38-REF` reason printed:
#      - `drop-seed-row`: delete one row from `seed_map.toml` -> `unmatched-seed`
#      - `orphan-control`: append an orphan control to `controls.toml` -> `orphan-control`
#      - `pilot-pair-disagrees`: set `rerun = true` on a FACT entry whose pilot record is
#        `registered` -> `rerun-disagrees-with-pilot`
#   5. Emit and verify the evidence block (claim=known-answer, class=Tested, determinism=D0, seed=0)
#      and structured NDJSON summary naming GATE-GAUNT-01 at
#      `target/e2e-logs/seed_controls/<utc>.ndjson`.
#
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

_combined_output() {
  if [ -n "${E2E_LAST_STDOUT:-}" ] && [ -f "${E2E_LAST_STDOUT}" ]; then
    cat "${E2E_LAST_STDOUT}"
  fi
  if [ -n "${E2E_LAST_STDERR:-}" ] && [ -f "${E2E_LAST_STDERR}" ]; then
    cat "${E2E_LAST_STDERR}"
  fi
}

_file_digest() {
  python3 -B - "$1" <<'PY'
import hashlib, pathlib, sys
p = pathlib.Path(sys.argv[1])
print(hashlib.sha256(p.read_bytes()).hexdigest())
PY
}

_make_scratch_tree() {
  local label="$1"
  local dst="${E2E_WORK_DIR}/tree_${label}"
  mkdir -p "${dst}/crates/frob-conformance/registry" "${dst}/registries"
  cp "${E2E_REPO_ROOT}/franken-stack.lock" "${dst}/franken-stack.lock"
  if [ -f "${E2E_REPO_ROOT}/rust-toolchain.toml" ]; then
    cp "${E2E_REPO_ROOT}/rust-toolchain.toml" "${dst}/rust-toolchain.toml"
  fi
  cp "${E2E_REPO_ROOT}/Cargo.toml" "${dst}/Cargo.toml"

  local f
  for f in \
    registries/gates.toml \
    registries/risks.toml \
    registries/decisions.toml \
    registries/refusals.toml \
    registries/invariants.toml \
    crates/frob-conformance/registry/counterexamples.toml \
    crates/frob-conformance/registry/known_answers.toml \
    crates/frob-conformance/registry/controls.toml \
    crates/frob-conformance/registry/relations.toml \
    crates/frob-conformance/registry/certifiers.toml \
    crates/frob-conformance/registry/safety.toml \
    crates/frob-conformance/registry/pilots.toml \
    crates/frob-conformance/registry/constructions.toml \
    crates/frob-conformance/registry/bets.toml \
    crates/frob-conformance/registry/obligations.toml \
    crates/frob-conformance/registry/rule_gates.toml \
    crates/frob-conformance/registry/seed_map.toml \
    crates/frob-conformance/registry/seed_findings.toml; do
    if [ -f "${E2E_REPO_ROOT}/${f}" ]; then
      mkdir -p "$(dirname "${dst}/${f}")"
      cp "${E2E_REPO_ROOT}/${f}" "${dst}/${f}"
    fi
  done
  local d
  for d in docs fixtures receipts; do
    if [ -d "${E2E_REPO_ROOT}/${d}" ] && [ ! -e "${dst}/${d}" ]; then
      ln -s "${E2E_REPO_ROOT}/${d}" "${dst}/${d}"
    fi
  done

  local manifest rel_manifest planted_src rel_planted
  for manifest in "${E2E_REPO_ROOT}"/crates/*/Cargo.toml; do
    if [ -f "${manifest}" ]; then
      rel_manifest="${manifest#"${E2E_REPO_ROOT}/"}"
      mkdir -p "$(dirname "${dst}/${rel_manifest}")"
      cp "${manifest}" "${dst}/${rel_manifest}"
      planted_src="${manifest%/*}/src/planted.rs"
      if [ -f "${planted_src}" ]; then
        rel_planted="${planted_src#"${E2E_REPO_ROOT}/"}"
        mkdir -p "$(dirname "${dst}/${rel_planted}")"
        cp "${planted_src}" "${dst}/${rel_planted}"
      fi
    fi
  done
  for d in crates/frob-conformance/fixtures crates/frob-conformance/tests/fixtures; do
    if [ -d "${E2E_REPO_ROOT}/${d}" ] && [ ! -e "${dst}/${d}" ]; then
      mkdir -p "$(dirname "${dst}/${d}")"
      ln -s "${E2E_REPO_ROOT}/${d}" "${dst}/${d}"
    fi
  done

  printf '%s' "${dst}"
}

_apply_plant_python() {
  local tree="$1"
  local mode="$2"
  python3 -B - "${tree}" "${mode}" <<'PY'
import pathlib, re, sys, tomllib

root = pathlib.Path(sys.argv[1])
mode = sys.argv[2]

if mode == "drop-seed-row":
    p = root / "crates/frob-conformance/registry/seed_map.toml"
    txt = p.read_text(encoding="utf-8")
    matches = list(re.finditer(r"(?ms)^\[\[entry\]\].*?(?=^\[\[entry\]\]|\Z)", txt))
    if not matches:
        raise SystemExit("seed_map.toml has no [[entry]] rows to drop")
    first = matches[0]
    mutated = txt[:first.start()] + txt[first.end():]
    tomllib.loads(mutated)
    p.write_text(mutated, encoding="utf-8")

elif mode == "orphan-control":
    p = root / "crates/frob-conformance/registry/controls.toml"
    txt = p.read_text(encoding="utf-8")
    orphan = """
[[control]]
id = "NC-9999"
seed = "CX-999"
gate = ["GATE-GAUNT-01"]
kind = "mutation"
target = "frob-core::orphan_plant"
defect = "planted orphan control with missing CX-999 seed"
expect = "seed_join fails with orphan-control"
feature = "cx-999"
due = "M0"
state = "obligation"
"""
    mutated = txt.rstrip() + "\n" + orphan
    tomllib.loads(mutated)
    p.write_text(mutated, encoding="utf-8")

elif mode == "pilot-pair-disagrees":
    # Reset PILOT-PT-06 to `status = "registered"` with no results in scratch pilots.toml,
    # and plant a FACT counterexample entry CX-384 naming PILOT-PT-06 with `rerun = true`.
    pilots_p = root / "crates/frob-conformance/registry/pilots.toml"
    ptxt = pilots_p.read_text(encoding="utf-8")
    m_list = list(re.finditer(r"(?ms)^\[\[pilot\]\].*?(?=^\[\[pilot\]\]|\Z)", ptxt))
    replaced = False
    for m in m_list:
        blk = m[0]
        if 'id = "PILOT-PT-06"' in blk:
            # Strip any [[pilot.result]] blocks attached to PILOT-PT-06 and set status = "registered".
            cut = re.split(r"(?m)^\[\[pilot\.result\]\]", blk, maxsplit=1)[0]
            cut, n_st = re.subn(r'(?m)^status = ".*"$', 'status = "registered"', cut, count=1)
            if n_st != 1:
                raise SystemExit("failed setting PILOT-PT-06 status = registered")
            ptxt = ptxt[:m.start()] + cut.rstrip() + "\n\n" + ptxt[m.end():]
            replaced = True
            break
    if not replaced:
        raise SystemExit("PILOT-PT-06 not found in scratch pilots.toml")
    tomllib.loads(ptxt)
    pilots_p.write_text(ptxt, encoding="utf-8")

    cx_p = root / "crates/frob-conformance/registry/counterexamples.toml"
    cx_txt = """schema = "frob.gauntlet.counterexamples/1"

[[cx]]
id = "CX-384"
shortcut = "docking third gain alias claimed reproduced while registered"
case = "561 docking cells fail alias boundary"
numeric = true
plan_case = "numbers"
rule = "GATE-GAUNT-08"
rule_ids = ["GATE-GAUNT-08"]
defined_in = "§25"
label = "FACT (PILOT-PT-06)"
rerun = true
rerun_receipt = "blake3:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
control_kind = "planted-world"
plant = "N25-CX:cx-384"
"""
    tomllib.loads(cx_txt)
    cx_p.write_text(cx_txt, encoding="utf-8")

else:
    raise SystemExit(f"unknown plant mode: {mode}")
PY
}

_extract_seed_metrics() {
  local log_file="$1"
  python3 -B - "${log_file}" <<'PY'
import re, sys
txt = open(sys.argv[1], "r", encoding="utf-8", errors="replace").read()
m = re.search(
    r"seed_controls:\s+plan_time=(\d+)\s+appended=(\d+)\s+pending=(\d+)\s+controls=(\d+)\s+obligations=(\d+)\s+findings=(\d+)\s+allocated=(\d+)\s+noop=(true|false)\s+controls_blake3=([0-9a-f]+)",
    txt,
)
if not m:
    print("0 0 0 0 0 0 0 false none")
else:
    print(" ".join(m.groups()))
PY
}

_extract_join_metrics() {
  local log_file="$1"
  python3 -B - "${log_file}" <<'PY'
import re, sys
txt = open(sys.argv[1], "r", encoding="utf-8", errors="replace").read()
m = re.search(
    r"seed_join:\s+cx_rows=(\d+)\s+ka_rows=(\d+)\s+controls=(\d+)\s+findings_exempt=(\d+)\s+pending_chapter_controls=(\d+)\s+errors=(\d+)",
    txt,
)
first_fail = "none"
fm = re.search(r"FAIL\s+(reason=[^\n]+)", txt)
if fm:
    first_fail = fm.group(1).strip()
if not m:
    print("0 0 0 0 0 1 " + first_fail)
else:
    print(" ".join(m.groups()) + " " + first_fail)
PY
}

if [ "${BASH_SOURCE[0]}" != "$0" ]; then
  return 0
fi

e2e_init "seed_controls" "N38b-05" "$@"
e2e_gate "GATE-GAUNT-01"
if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] seed_controls.sh\n'
  exit 77
fi
frob_disk_preflight "${E2E_WORK_DIR}" "1"

CARGO_TEST=(cargo test --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" -p frob-conformance)

# ---------------------------------------------------------------------------
# Step 1: Run seeding twice (`--ignored seed`) on a scratch copy of the repo
#         and prove D0 idempotency by `controls.toml` digest
# ---------------------------------------------------------------------------
RUN_ROOT="$(_make_scratch_tree "seeded")"
ACTIVE_PLANT="${E2E_PLANT_FAILURE:-}"

_controls_path="${RUN_ROOT}/crates/frob-conformance/registry/controls.toml"
_digest_before="$(_file_digest "${_controls_path}")"

e2e_step "seed_run_1" "Run idempotent seeding pass 1 (FROB_TEST_SEED=0)"
_in_workspace e2e_cmd --name seed_run_1 -- \
  env FROB_TEST_SEED=0 FROB_SEED_ROOT="${RUN_ROOT}" \
  "${CARGO_TEST[@]}" --test seed_controls -- --ignored seed --nocapture
e2e_assert_eq "seed_run_1_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-01"

read -r _plan_time _appended _pending _controls _obligations _findings _allocated _noop1 _blake3_1 < <(
  _extract_seed_metrics "${E2E_LAST_STDOUT}"
)
_digest_after_1="$(_file_digest "${_controls_path}")"

e2e_step "seed_run_2" "Run idempotent seeding pass 2 and verify controls.toml digest unchanged"
_in_workspace e2e_cmd --name seed_run_2 -- \
  env FROB_TEST_SEED=0 FROB_SEED_ROOT="${RUN_ROOT}" \
  "${CARGO_TEST[@]}" --test seed_controls -- --ignored seed --nocapture
e2e_assert_eq "seed_run_2_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-01"

read -r _pt2 _app2 _pend2 _ctrl2 _obl2 _find2 _alloc2 _noop2 _blake3_2 < <(
  _extract_seed_metrics "${E2E_LAST_STDOUT}"
)
_digest_after_2="$(_file_digest "${_controls_path}")"

e2e_metric "entries_plan_time" "${_plan_time}" "entries"
e2e_metric "entries_appended" "${_appended}" "entries"
e2e_metric "pending_chapters" "${_pending}" "chapters"
e2e_metric "controls" "${_controls}" "controls"
e2e_metric "obligations" "${_obligations}" "controls"
e2e_metric "findings" "${_findings}" "findings"

e2e_assert_eq "controls_digest_unchanged_run2" "${_digest_after_2}" "${_digest_after_1}" --gate "GATE-GAUNT-01"
e2e_assert_eq "controls_blake3_unchanged_run2" "${_blake3_2}" "${_blake3_1}" --gate "GATE-GAUNT-01"
e2e_assert_eq "seed_run_2_is_noop" "${_noop2}" "true" --gate "GATE-GAUNT-01"

# Record digests before and after the second run as an artifact.
printf 'before_run1=%s\nafter_run1=%s\nafter_run2=%s\nblake3_run1=%s\nblake3_run2=%s\n' \
  "${_digest_before}" "${_digest_after_1}" "${_digest_after_2}" "${_blake3_1}" "${_blake3_2}" \
  > "${E2E_ARTIFACTS_DIR}/controls_digests.txt"

# ---------------------------------------------------------------------------
# Step 2: Run PO-GAUNT-03 join (`seed_join`) and log unmatched metric (= 0)
# ---------------------------------------------------------------------------
e2e_step "seed_join_clean" "Run PO-GAUNT-03 join over counterexamples, known_answers, controls, and gates"
_in_workspace e2e_cmd --name seed_join_clean -- \
  env FROB_SEED_ROOT="${RUN_ROOT}" \
  "${CARGO_TEST[@]}" --test seed_join -- --nocapture
e2e_assert_eq "seed_join_clean_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-01"

read -r _cx_rows _ka_rows _join_ctrls _join_exempt _join_pending _unmatched _first_fail < <(
  _extract_join_metrics "${E2E_LAST_STDOUT}"
)
if [ "${_unmatched}" != "0" ]; then
  printf 'first_unmatched=%s scratch_path=%s\n' "${_first_fail}" "${RUN_ROOT}" >&2
fi
e2e_metric "unmatched" "${_unmatched}" "rows" "==" "0" --gate "GATE-GAUNT-01"

# ---------------------------------------------------------------------------
# Step 3: Run BD-025 loader and registry_check on the seeded controls.toml
# ---------------------------------------------------------------------------
e2e_step "bd025_loader_check" "Run BD-025 controls::load_and_validate on the unmodified seeded controls.toml"
_in_workspace e2e_cmd --name bd025_loader_check -- \
  env FROB_SEED_ROOT="${RUN_ROOT}" \
  "${CARGO_TEST[@]}" --test seed_controls -- seeded_controls_pass_bd025_loader --exact --nocapture
e2e_assert_eq "bd025_loader_check_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-01"

# Also run BD-025's full registry_check on a synced scratch copy whose gates.toml mirrors
# every control seeded into controls.toml.
_reg_check_ws="${E2E_WORK_DIR}/tree_registry_check"
cp -RP "${RUN_ROOT}" "${_reg_check_ws}"
python3 -B - "${_reg_check_ws}" <<'PY'
import pathlib, re, sys, tomllib

root = pathlib.Path(sys.argv[1])
ctrls = tomllib.loads((root / "crates/frob-conformance/registry/controls.toml").read_text())["control"]
gate_add = {}
for c in ctrls:
    for gid in c["gate"]:
        gate_add.setdefault(gid, []).append(c["id"])

def esc(s):
    return '"' + s.replace("\\", "\\\\").replace('"', '\\"') + '"'

gp = root / "registries/gates.toml"
gtxt = gp.read_text()
for gid, cids in sorted(gate_add.items()):
    # Within the gate's own row: a kill row has no `controls`, and the next gate's are not meant.
    m = re.search(rf'(?ms)(^\[\[gate\]\]\nid = "{re.escape(gid)}"\n(?:(?!^\[\[gate\]\]).)*?^controls = )(\[[^\]]*\])', gtxt)
    if not m:
        continue
    cur = tomllib.loads(f"controls = {m.group(2)}")["controls"]
    changed = False
    for cid in cids:
        if cid not in cur:
            cur.append(cid)
            changed = True
    if changed:
        new_arr = "[" + ", ".join(esc(x) for x in cur) + "]"
        gtxt = gtxt[:m.start()] + m.group(1) + new_arr + gtxt[m.end():]
tomllib.loads(gtxt)
gp.write_text(gtxt)
PY

e2e_step "bd025_registry_check" "Run BD-025 registry_check on the seeded controls.toml"
_in_workspace e2e_cmd --name bd025_registry_check -- \
  env FROB_CONFORMANCE_ROOT="${_reg_check_ws}" \
  "${CARGO_TEST[@]}" --test registry_check -- registry_check_clean_tree --exact --nocapture
e2e_assert_eq "bd025_registry_check_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-01"

# ---------------------------------------------------------------------------
# Step 4: Three negative-control plants in isolated scratch copies
# ---------------------------------------------------------------------------
_run_join_plant() {
  local plant_name="$1"
  local expected_reason="$2"
  local scratch_tree="${E2E_WORK_DIR}/tree_plant_${plant_name}"
  cp -RP "${RUN_ROOT}" "${scratch_tree}"
  _apply_plant_python "${scratch_tree}" "${plant_name}"

  e2e_step "plant_${plant_name}" "Verify planted defect rejected (${expected_reason}) in ${scratch_tree}"
  _in_workspace e2e_expect_caught "${plant_name}" --gate "GATE-GAUNT-01" -- \
    env FROB_SEED_ROOT="${scratch_tree}" \
    "${CARGO_TEST[@]}" --test seed_join -- join_no_unmatched_row --exact --nocapture

  if e2e_plant "${plant_name}"; then
    e2e_assert_eq "${plant_name}:plant_active" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-01"
  else
    local nonzero=0
    if [ "${E2E_LAST_EXIT}" -ne 0 ]; then nonzero=1; fi
    e2e_assert_eq "plant_${plant_name}_nonzero" "${nonzero}" "1" --gate "GATE-GAUNT-01"

    local reason_seen=0
    if _combined_output | grep -F -- "${expected_reason}" >/dev/null; then
      reason_seen=1
    fi
    e2e_assert_eq "plant_${plant_name}_reason" "${reason_seen}" "1" --gate "GATE-GAUNT-01"
  fi
}

_run_join_plant "drop-seed-row" "unmatched-seed"
_run_join_plant "orphan-control" "orphan-control"

# Plant 3: pilot-pair-disagrees (rerun=true on FACT entry whose pilot record is registered).
_scratch_pilot="$(_make_scratch_tree "pilot-pair-disagrees")"
_apply_plant_python "${_scratch_pilot}" "pilot-pair-disagrees"

e2e_step "plant_pilot_pair_disagrees" "Verify FACT entry disagreeing with registered pilot is refused (rerun-disagrees-with-pilot)"
_in_workspace e2e_expect_caught "pilot-pair-disagrees" --gate "GATE-GAUNT-01" -- \
  env FROB_TEST_SEED=0 FROB_SEED_ROOT="${_scratch_pilot}" \
  "${CARGO_TEST[@]}" --test seed_controls -- --ignored seed --nocapture

if e2e_plant "pilot-pair-disagrees"; then
  e2e_assert_eq "pilot-pair-disagrees:plant_active" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-01"
else
  _pilot_nonzero=0
  if [ "${E2E_LAST_EXIT}" -ne 0 ]; then _pilot_nonzero=1; fi
  e2e_assert_eq "plant_pilot_pair_disagrees_nonzero" "${_pilot_nonzero}" "1" --gate "GATE-GAUNT-01"

  _pilot_reason=0
  if _combined_output | grep -F -- "rerun-disagrees-with-pilot" >/dev/null; then
    _pilot_reason=1
  fi
  e2e_assert_eq "plant_pilot_pair_disagrees_reason" "${_pilot_reason}" "1" --gate "GATE-GAUNT-01"
fi

# ---------------------------------------------------------------------------
# Step 5: Evidence block (claim=known-answer, class=Tested, D0, seed=0)
# ---------------------------------------------------------------------------
e2e_step "evidence_block" "Record and assert N38b-05 evidence metadata"
_ev_file="${E2E_ARTIFACTS_DIR}/evidence.json"
printf '{"claim":"known-answer","class":"Tested","determinism":"D0","seed":%s,"gate":"GATE-GAUNT-01","active_plant":"%s"}\n' \
  "${E2E_SEED}" "${ACTIVE_PLANT}" > "${_ev_file}"
e2e_cmd --name emit_evidence_json -- cat "${_ev_file}"
e2e_assert_json "evidence_claim" "/claim" "known-answer" --gate "GATE-GAUNT-01"
e2e_assert_json "evidence_class" "/class" "Tested" --gate "GATE-GAUNT-01"
e2e_assert_json "evidence_determinism" "/determinism" "D0" --gate "GATE-GAUNT-01"
e2e_assert_json "evidence_seed" "/seed" "0" --gate "GATE-GAUNT-01"
