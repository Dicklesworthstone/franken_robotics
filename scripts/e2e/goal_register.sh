#!/usr/bin/env bash
# e2e: bead=N00-22 milestone=M0 labels=delivery,frob-conformance,gauntlet,m0,registry,solid,test gates=GATE-GAUNT-10 seed=0 timeout_s=600 needs=cpu plants=empty-goal-gates,hand-typed-status,readme-hand-edit
#
# End-to-end verification of the program goal register (`N00-22`, §6.1,
# `GOAL-01`..`GOAL-43`, `GATE-GAUNT-10`):
#   1. Runs `cargo test --offline -j 1 -p frob-conformance --test goals` and
#      `cargo run --offline -j 1 -p xtask -- check-generated --generator goals-table --json`
#      on the live tree (or against planted scratch trees under
#      `E2E_PLANT_FAILURE=empty-goal-gates|hand-typed-status|readme-hand-edit`).
#   2. Joins `registries/goals.toml` against `registries/gates.toml` and the
#      tracker export (`.beads/issues.jsonl`, falling back to
#      `planning/fable/beads/defs/**/*.md` when `.beads/` is excluded) to print
#      the status table and log per-goal id, tier, gates with statuses, bead
#      count, computed status, and summary counts (open, met, met-by-fallback,
#      withdrawn).
#   3. Exercises all three negative controls (`empty-goal-gates`,
#      `hand-typed-status`, `readme-hand-edit`) via `e2e_expect_caught`.
#
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (AGENTS.md Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

e2e_init "goal_register" "N00-22" "$@"
e2e_gate "GATE-GAUNT-10"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] goal_register.sh\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"

MANIFEST="${E2E_REPO_ROOT}/Cargo.toml"
TARGET_BASE="${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-n00-22-${E2E_RUN_ID}"
CARGO_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${CARGO_TARGET_DIR:-${TARGET_BASE}/conformance}}"
mkdir -p "${CARGO_DIR}"

_make_scratch_root() {
  local label="$1"
  local dst="${E2E_WORK_DIR}/ws_${label}"
  mkdir -p "${dst}/registries" "${dst}/crates/frob-conformance/registry"
  cp "${E2E_REPO_ROOT}/registries/goals.toml" "${dst}/registries/goals.toml"
  cp "${E2E_REPO_ROOT}/registries/gates.toml" "${dst}/registries/gates.toml"
  cp "${E2E_REPO_ROOT}/README.md" "${dst}/README.md"
  cp "${E2E_REPO_ROOT}/crates/frob-conformance/registry/generated.toml" \
    "${dst}/crates/frob-conformance/registry/generated.toml"
  if [ -d "${E2E_REPO_ROOT}/.beads" ]; then
    ln -s "${E2E_REPO_ROOT}/.beads" "${dst}/.beads"
  fi
  if [ -d "${E2E_REPO_ROOT}/planning" ]; then
    ln -s "${E2E_REPO_ROOT}/planning" "${dst}/planning"
  fi
  if [ -d "${E2E_REPO_ROOT}/docs" ]; then
    ln -s "${E2E_REPO_ROOT}/docs" "${dst}/docs"
  fi
  printf '%s' "${dst}"
}

_plant_empty_goal_gates() {
  local toml_path="$1"
  python3 - "${toml_path}" <<'PY'
import sys
p = sys.argv[1]
txt = open(p, "r", encoding="utf-8").read()
mutated = txt.replace('gates = ["GATE-NEMESIS-04"]', 'gates = []', 1)
assert mutated != txt, "failed to empty GOAL-27 gates"
open(p, "w", encoding="utf-8").write(mutated)
PY
}

_plant_hand_typed_status() {
  local toml_path="$1"
  python3 - "${toml_path}" <<'PY'
import sys
p = sys.argv[1]
txt = open(p, "r", encoding="utf-8").read()
mutated = txt.replace('first_milestone = "M1"\n', 'first_milestone = "M1"\nstatus = "met"\n', 1)
assert mutated != txt, "failed to inject status key"
open(p, "w", encoding="utf-8").write(mutated)
PY
}

_plant_readme_hand_edit() {
  local readme_path="$1"
  python3 - "${readme_path}" <<'PY'
import sys
p = sys.argv[1]
txt = open(p, "r", encoding="utf-8").read()
needle = '| `GOAL-01` | S | Kinesis | `GATE-KIN-01`, `GATE-KIN-02`, `GATE-KIN-04` | open |'
repl = '| `GOAL-01` | S | Kinesis | `GATE-KIN-01`, `GATE-KIN-02`, `GATE-KIN-04` | met |'
mutated = txt.replace(needle, repl, 1)
assert mutated != txt, "failed to hand-edit GOAL-01 line in README.md"
open(p, "w", encoding="utf-8").write(mutated)
PY
}

# ---------------------------------------------------------------------------
# Step 1: Run `frob-conformance --test goals` (and xtask check-generated)
# ---------------------------------------------------------------------------
e2e_step "run_goal_register_tests" "Load registries/goals.toml and run all N00-22 traceability and view checks"

ACTIVE_PLANT=""
if e2e_plant "empty-goal-gates"; then
  ACTIVE_PLANT="empty-goal-gates"
  WS_PLANTED="$(_make_scratch_root "plant_empty_gates")"
  _plant_empty_goal_gates "${WS_PLANTED}/registries/goals.toml"
  e2e_cmd --name goal_register_planted_empty_gates --expect-exit "0,101" -- \
    env "CARGO_TARGET_DIR=${CARGO_DIR}" "FROB_GOALS_ROOT=${WS_PLANTED}" \
    cargo test --offline -j 1 --manifest-path "${MANIFEST}" -p frob-conformance --test goals -- forty_three_goals
  e2e_assert_eq "goal_register_exit:${ACTIVE_PLANT}" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-10"
elif e2e_plant "hand-typed-status"; then
  ACTIVE_PLANT="hand-typed-status"
  WS_PLANTED="$(_make_scratch_root "plant_hand_status")"
  _plant_hand_typed_status "${WS_PLANTED}/registries/goals.toml"
  e2e_cmd --name goal_register_planted_hand_status --expect-exit "0,101" -- \
    env "CARGO_TARGET_DIR=${CARGO_DIR}" "FROB_GOALS_ROOT=${WS_PLANTED}" \
    cargo test --offline -j 1 --manifest-path "${MANIFEST}" -p frob-conformance --test goals -- forty_three_goals
  e2e_assert_eq "goal_register_exit:${ACTIVE_PLANT}" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-10"
elif e2e_plant "readme-hand-edit"; then
  ACTIVE_PLANT="readme-hand-edit"
  WS_PLANTED="$(_make_scratch_root "plant_readme_edit")"
  _plant_readme_hand_edit "${WS_PLANTED}/README.md"
  e2e_cmd --name goal_register_planted_readme_edit --expect-exit "0,101" -- \
    env "CARGO_TARGET_DIR=${CARGO_DIR}" "FROB_GOALS_ROOT=${WS_PLANTED}" \
    cargo test --offline -j 1 --manifest-path "${MANIFEST}" -p frob-conformance --test goals -- forty_three_goals
  e2e_assert_eq "goal_register_exit:${ACTIVE_PLANT}" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-10"
else
  e2e_cmd --name goal_register_unit_tests -- \
    env "CARGO_TARGET_DIR=${CARGO_DIR}" \
    cargo test --offline -j 1 --manifest-path "${MANIFEST}" -p frob-conformance --test goals -- --test-threads=1
  e2e_assert_eq "goal_register_unit_tests_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-10"

  e2e_cmd --name xtask_check_generated_goals -- \
    env "CARGO_TARGET_DIR=${CARGO_DIR}" \
    cargo run --offline -j 1 --manifest-path "${MANIFEST}" -p xtask -- check-generated --generator goals-table --json
  e2e_assert_eq "xtask_check_generated_goals_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-10"
  e2e_assert_json "xtask_check_generated_goals_ok" "/ok" "true" --gate "GATE-GAUNT-10"
fi

# ---------------------------------------------------------------------------
# Step 2: Print goal status table and emit per-goal + summary metrics
# ---------------------------------------------------------------------------
e2e_step "log_goals_and_summary" "Print goal status table and log per-goal gates, bead counts, and status summary"

REPORT_TSV="${E2E_WORK_DIR}/goal_register_rows.tsv"
TABLE_TXT="${E2E_ARTIFACTS_DIR}/goal_status_table.txt"

python3 - "${E2E_REPO_ROOT}" "${REPORT_TSV}" "${TABLE_TXT}" <<'PY'
import glob, json, os, re, sys, tomllib

repo_root, out_tsv, out_table = sys.argv[1:4]
goals_doc = tomllib.load(open(os.path.join(repo_root, "registries/goals.toml"), "rb"))
gates_doc = tomllib.load(open(os.path.join(repo_root, "registries/gates.toml"), "rb"))

gates_by_id = {}
kills_by_id = {}
for g in gates_doc.get("gate", []):
    if g.get("kind") == "kill":
        kills_by_id[g["id"]] = g
    else:
        gates_by_id[g["id"]] = g

def ms_rank(m):
    return int(m[1:]) if isinstance(m, str) and len(m) == 2 and m[0] == "M" and m[1].isdigit() else 0

def latest_status(gid):
    g = gates_by_id.get(gid)
    if not g:
        return "missing"
    parts = g.get("part", [])
    if not parts:
        return "not-run"
    best = max(enumerate(parts), key=lambda pair: (ms_rank(pair[1].get("milestone", "M0")), pair[0]))[1]
    return best.get("status", "not-run")

# Count bead mentions from .beads/issues.jsonl or fallback to defs/**/*.md
bead_counts = {g["id"]: 0 for g in goals_doc["goal"]}
jsonl_path = os.path.join(repo_root, ".beads/issues.jsonl")
goal_re = re.compile(r"\bGOAL-(?:0[1-9]|[1-3][0-9]|4[0-3])\b")
if os.path.isfile(jsonl_path):
    with open(jsonl_path, "r", encoding="utf-8") as fh:
        for line in fh:
            line = line.strip()
            if not line:
                continue
            obj = json.loads(line)
            if obj.get("status") in ("deleted", "tombstone", "cancelled"):
                continue
            blob = " ".join([
                str(obj.get("title", "")),
                str(obj.get("description", "")),
                str(obj.get("body", "")),
                str(obj.get("external_ref", "")),
                " ".join(obj.get("plan_refs", [])) if isinstance(obj.get("plan_refs"), list) else str(obj.get("plan_refs", "")),
            ])
            for m in set(goal_re.findall(blob)):
                if m in bead_counts:
                    bead_counts[m] += 1
else:
    for p in sorted(glob.glob(os.path.join(repo_root, "planning/fable/beads/defs/**/*.md"), recursive=True)):
        txt = open(p, "r", encoding="utf-8").read()
        for m in set(goal_re.findall(txt)):
            if m in bead_counts:
                bead_counts[m] += 1

def tier_flags(tier_str):
    toks = [t for t in re.split(r"[^A-Za-z0-9]+", tier_str) if t]
    return ("S" in toks, ("F" in toks) or ("M" in toks))

tsv_lines = []
table_lines = ["ID\tTier\tGatesWithStatus\tBeadCount\tComputedStatus"]
c_open = c_met = c_fallback = c_withdrawn = 0
c_solid = c_pure_fm = 0

for g in goals_doc["goal"]:
    gid = g["id"]
    has_s, has_fm = tier_flags(g["tier"])
    if has_s:
        c_solid += 1
    if (not has_s) and has_fm:
        c_pure_fm += 1

    g_statuses = [(x, latest_status(x)) for x in g["gates"]]
    gates_str = ", ".join(f"{x}={s}" for x, s in g_statuses)
    if g.get("withdrawn_by"):
        st = f"withdrawn({g['withdrawn_by']})"
        c_withdrawn += 1
    elif all(s == "pass" for _, s in g_statuses):
        st = "met"
        c_met += 1
    elif all(s in ("pass", "killed") for _, s in g_statuses) and any(s == "killed" for _, s in g_statuses):
        st = "met-by-fallback"
        c_fallback += 1
    else:
        st = "open"
        c_open += 1

    bc = bead_counts[gid]
    tsv_lines.append(f"ROW\t{gid}\t{g['tier']}\t{len(g['gates'])}\t{bc}\t{st}\t{gates_str}")
    table_lines.append(f"{gid}\t{g['tier']}\t{gates_str}\t{bc}\t{st}")

tsv_lines.append(
    f"SUMMARY\t{len(goals_doc['goal'])}\t{c_solid}\t{c_pure_fm}\t{c_open}\t{c_met}\t{c_fallback}\t{c_withdrawn}"
)
open(out_tsv, "w", encoding="utf-8").write("\n".join(tsv_lines) + "\n")
table_txt = "\n".join(table_lines) + "\n"
open(out_table, "w", encoding="utf-8").write(table_txt)
sys.stdout.write(table_txt)
PY

e2e_assert_file "goal_status_table_artifact" "${TABLE_TXT}" --gate "GATE-GAUNT-10"

while IFS=$'\t' read -r _kind _a _b _c _d _e _f _g; do
  case "${_kind}" in
    ROW)
      e2e_metric "goal_${_a}_gates" "${_c}" "gates" ">=" "1" --gate "GATE-GAUNT-10"
      e2e_metric "goal_${_a}_beads" "${_d}" "beads" ">=" "1" --gate "GATE-GAUNT-10"
      ;;
    SUMMARY)
      e2e_metric "goals_total" "${_a}" "goals" "==" "43" --gate "GATE-GAUNT-10"
      e2e_metric "goals_with_solid" "${_b}" "goals" "==" "31" --gate "GATE-GAUNT-10"
      e2e_metric "goals_purely_fm" "${_c}" "goals" "==" "12" --gate "GATE-GAUNT-10"
      e2e_metric "summary_open" "${_d}" "goals" "==" "43" --gate "GATE-GAUNT-10"
      e2e_metric "summary_met" "${_e}" "goals" --observe
      e2e_metric "summary_met_by_fallback" "${_f}" "goals" --observe
      e2e_metric "summary_withdrawn" "${_g}" "goals" --observe
      ;;
  esac
done < "${REPORT_TSV}"

# ---------------------------------------------------------------------------
# Step 3: Negative controls (`empty-goal-gates`, `hand-typed-status`, `readme-hand-edit`)
# ---------------------------------------------------------------------------
e2e_step "negative_controls" "Verify empty GOAL-27 gates, hand-typed status key, and hand-edited README line are caught"

WS_EMPTY="$(_make_scratch_root "neg_empty_gates")"
_plant_empty_goal_gates "${WS_EMPTY}/registries/goals.toml"
e2e_expect_caught "empty-goal-gates" --gate "GATE-GAUNT-10" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "FROB_GOALS_ROOT=${WS_EMPTY}" \
  cargo test --offline -j 1 --manifest-path "${MANIFEST}" -p frob-conformance --test goals -- forty_three_goals

WS_STATUS="$(_make_scratch_root "neg_hand_status")"
_plant_hand_typed_status "${WS_STATUS}/registries/goals.toml"
e2e_expect_caught "hand-typed-status" --gate "GATE-GAUNT-10" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "FROB_GOALS_ROOT=${WS_STATUS}" \
  cargo test --offline -j 1 --manifest-path "${MANIFEST}" -p frob-conformance --test goals -- forty_three_goals

WS_README="$(_make_scratch_root "neg_readme_edit")"
_plant_readme_hand_edit "${WS_README}/README.md"
e2e_expect_caught "readme-hand-edit" --gate "GATE-GAUNT-10" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "FROB_GOALS_ROOT=${WS_README}" \
  cargo test --offline -j 1 --manifest-path "${MANIFEST}" -p frob-conformance --test goals -- forty_three_goals
