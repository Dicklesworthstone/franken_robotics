#!/usr/bin/env bash
# e2e: bead=N10a-02 milestone=M0 labels=frob-conformance,gate,gauntlet,m0,registry,solid,spine,test gates=GATE-GAUNT-08,GATE-GAUNT-09 seed=0 timeout_s=600 needs=cpu plants=five-active-moonshots,frontier-empty-pilot,unknown-pilot-id,ceiling-changed-after-result,claim-above-ceiling,nested-factor-sets,experiment-no-comparator,tie-ships-specialized,moonshot-on-m3-critical-path
#
# End-to-end verification of doctrine rules D-6 (Moonshot cap of four & critical-path
# isolation), D-10 (pilot register, ceiling-before-timing, thesis::general_bound ceilings),
# and D-17 (generic comparator; ties ship generic) (N10a-02, GATE-GAUNT-08, GATE-GAUNT-09):
#   1. Run the three test families (`d6`, `d10`, `d17`) on the committed registries.
#   2. Run `d6_d10_d17_committed_funding_and_receipt` twice on the unchanged tree; verify
#      printed registry BLAKE3 hashes match the written G0 receipt and repeat identically (D0).
#   3. Run against eight scratch copies carrying each planted registry violation plus a
#      synthetic bead-graph export with a `moonshot` bead among the M3 exit review's ancestors,
#      asserting non-zero exit, expected diagnostic, and distinct content hashes per plant.
#   4. Emit structured NDJSON metrics and summary line with GATE-GAUNT-08 and GATE-GAUNT-09.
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

_make_scratch_tree() {
  local label="$1"
  local dst="${E2E_WORK_DIR}/tree_${label}"
  mkdir -p "${dst}/crates/frob-conformance/registry" "${dst}/registries" "${dst}/.beads"
  cp "${E2E_REPO_ROOT}/franken-stack.lock" "${dst}/franken-stack.lock"
  if [ -f "${E2E_REPO_ROOT}/rust-toolchain.toml" ]; then
    cp "${E2E_REPO_ROOT}/rust-toolchain.toml" "${dst}/rust-toolchain.toml"
  fi
  cp "${E2E_REPO_ROOT}/registries/ev_matrix.toml" "${dst}/registries/ev_matrix.toml"
  cp "${E2E_REPO_ROOT}/registries/gates.toml" "${dst}/registries/gates.toml"
  cp "${E2E_REPO_ROOT}/registries/milestones.toml" "${dst}/registries/milestones.toml"
  cp "${E2E_REPO_ROOT}/crates/frob-conformance/registry/constructions.toml" \
    "${dst}/crates/frob-conformance/registry/constructions.toml"
  cp "${E2E_REPO_ROOT}/crates/frob-conformance/registry/pilots.toml" \
    "${dst}/crates/frob-conformance/registry/pilots.toml"
  # Copy clean Cargo.toml manifests for default-feature scanning.
  cp "${E2E_REPO_ROOT}/Cargo.toml" "${dst}/Cargo.toml"
  printf '%s' "${dst}"
}

_apply_plant_python() {
  local tree="$1"
  local mode="$2"
  python3 -B - "${tree}" "${mode}" <<'PY'
import pathlib, re, sys, tomllib

root = pathlib.Path(sys.argv[1])
mode = sys.argv[2]

def row_match(text, table, key):
    header = rf"^\[\[{table}\]\]"
    matches = [m for m in re.finditer(rf"(?ms){header}.*?(?={header}|\Z)", text)
               if tomllib.loads(m[0])[table][0]["id"] == key]
    if len(matches) != 1:
        raise SystemExit(f"expected one {table} {key}, found {len(matches)}")
    return matches[0]

if mode == "five-active-moonshots":
    p = root / "registries/ev_matrix.toml"
    txt = p.read_text(encoding="utf-8")
    for mq in ("MQ-01", "MQ-02", "MQ-03", "MQ-04", "MQ-05"):
        m = row_match(txt, "moonshot_queue", mq)
        blk = m[0]
        blk, n1 = re.subn(r'(?m)^state = ".*"$', 'state = "active"', blk)
        blk, n2 = re.subn(r'(?m)^adr = ".*"$', 'adr = "docs/adr/ADR-PLANT-5-ACTIVE.md"', blk)
        if n1 != 1 or n2 != 1:
            raise SystemExit(f"failed planting {mq}")
        txt = txt[:m.start()] + blk + txt[m.end():]
    tomllib.loads(txt)
    p.write_text(txt, encoding="utf-8")

elif mode == "frontier-empty-pilot":
    p = root / "crates/frob-conformance/registry/constructions.toml"
    txt = p.read_text(encoding="utf-8")
    m = row_match(txt, "construction", "C-01")
    blk = m[0]
    blk, n1 = re.subn(r'(?m)^gates = \[.*\]$', 'gates = ["GATE-GAUNT-01"]', blk)
    blk, n2 = re.subn(r'(?m)^pilot = \[.*\]$', 'pilot = []', blk)
    if n1 != 1 or n2 != 1:
        raise SystemExit("failed planting frontier-empty-pilot on C-01")
    txt = txt[:m.start()] + blk + txt[m.end():]
    tomllib.loads(txt)
    p.write_text(txt, encoding="utf-8")

elif mode == "unknown-pilot-id":
    p = root / "crates/frob-conformance/registry/constructions.toml"
    txt = p.read_text(encoding="utf-8")
    m = row_match(txt, "construction", "C-01")
    blk = m[0]
    blk, n = re.subn(r'(?m)^pilot = \[.*\]$', 'pilot = ["PILOT-C-06"]', blk)
    if n != 1:
        raise SystemExit("failed planting unknown-pilot-id on C-01")
    txt = txt[:m.start()] + blk + txt[m.end():]
    tomllib.loads(txt)
    p.write_text(txt, encoding="utf-8")

elif mode == "ceiling-changed-after-result":
    p = root / "crates/frob-conformance/registry/pilots.toml"
    orig = p.read_text(encoding="utf-8")
    (root / "crates/frob-conformance/registry/pilots.previous.toml").write_text(orig, encoding="utf-8")
    changed, n = re.subn(
        r'value = "none on speed"',
        'value = "3.0x (planted post-result edit)"',
        orig,
        count=1,
    )
    if n != 1:
        raise SystemExit("failed planting ceiling-changed-after-result")
    tomllib.loads(changed)
    p.write_text(changed, encoding="utf-8")

elif mode == "claim-above-ceiling":
    p = root / "crates/frob-conformance/registry/speed_comparisons.toml"
    txt = """# synthetic planted speed comparison (KA-001 / CX-001)
schema = "frob.doctrine.speed-comparisons/1"

[[comparison]]
id = "KA-001-PLANT"
baseline = "strongest-baseline-critical-path"
f = "2671/8428"
r = "inf"
h = "0"
claimed_ratio = "1.6"
"""
    tomllib.loads(txt)
    p.write_text(txt, encoding="utf-8")

elif mode == "nested-factor-sets":
    p = root / "crates/frob-conformance/registry/speed_comparisons.toml"
    txt = """# synthetic planted nested-factor-sets comparison (CX-007)
schema = "frob.doctrine.speed-comparisons/1"

[[comparison]]
id = "CX-007-PLANT"
baseline = "strongest-baseline-critical-path"
f = "0.5"
r = "4"
h = "0"
claimed_ratio = "1.5"
factors = [
  { name = "prune", work_set = "all-candidates", prunes_work = true, pruned_to = "post-prune-survivors", ratio = "4" },
  { name = "kernel", work_set = "post-prune-survivors", subset_of = "all-candidates", prunes_work = false, ratio = "3" }
]
"""
    tomllib.loads(txt)
    p.write_text(txt, encoding="utf-8")

elif mode == "experiment-no-comparator":
    p = root / "crates/frob-conformance/registry/method_experiments.toml"
    txt = """# synthetic planted method experiment without generic comparator (CX-016)
schema = "frob.doctrine.method-experiments/1"

[[experiment]]
id = "EXP-NO-COMP-PLANT"
construction = "C-08"
claims_advantage = true
generic_comparator = ""
outcome = "specialized-wins"
ships = "specialized"
arms = [
  { name = "specialized-only", is_generic_comparator = false, budget_units = 100 }
]
"""
    tomllib.loads(txt)
    p.write_text(txt, encoding="utf-8")

elif mode == "tie-ships-specialized":
    p = root / "crates/frob-conformance/registry/method_experiments.toml"
    txt = """# synthetic planted tie shipping specialized (KA-033 / CX-016)
schema = "frob.doctrine.method-experiments/1"

[[experiment]]
id = "EXP-TIE-PLANT"
construction = "C-17"
claims_advantage = true
generic_comparator = "lifted robust LP"
outcome = "tie"
ships = "specialized"
arms = [
  { name = "lifted robust LP", is_generic_comparator = true, budget_units = 100 },
  { name = "specialized projection", is_generic_comparator = false, budget_units = 100 }
]
"""
    tomllib.loads(txt)
    p.write_text(txt, encoding="utf-8")

elif mode == "moonshot-on-m3-critical-path":
    p = root / ".beads/issues.jsonl"
    txt = (
        '{"id":"frob-bd-319-synth","external_ref":"BD-319","title":"[BD-319] M3 exit review","labels":["exit-review","m3"],"dependencies":[{"depends_on_id":"frob-mid-synth","type":"blocks"}]}\n'
        '{"id":"frob-mid-synth","external_ref":"N99-MID","title":"[N99-MID] M3 solid task","labels":["solid","m3"],"dependencies":[{"depends_on_id":"frob-moon-synth","type":"blocks"}]}\n'
        '{"id":"frob-moon-synth","external_ref":"N99-PLANT","title":"[N99-PLANT] planted moonshot on M3 critical path","labels":["moonshot","m3"],"dependencies":[]}\n'
    )
    p.write_text(txt, encoding="utf-8")

else:
    raise SystemExit(f"unknown plant mode: {mode}")
PY
}

_extract_funding_fields() {
  python3 -B - "$1" "$2" "$3" "${E2E_REPO_ROOT}" <<'PY'
import json, re, sys
from pathlib import Path

stdout, receipts, root, repo = map(Path, sys.argv[1:])
sys.path.insert(0, str(repo / "tools/oracle/design_canon"))
from blake3_ref import hash_hex

txt = stdout.read_text(encoding="utf-8")
m_sum = re.findall(r"^doctrine_funding_summary: (.+)$", txt, flags=re.M)
m_ceil = re.findall(r"^doctrine_ceilings: (.+)$", txt, flags=re.M)
paths = re.findall(r"^receipt: (.+)$", txt, flags=re.M)
if len(m_sum) != 1 or len(paths) != 1 or len(m_ceil) != 1:
    raise SystemExit(
        f"expected one doctrine_funding_summary, doctrine_ceilings, and receipt, got {len(m_sum)}, {len(m_ceil)}, and {len(paths)}"
    )

kv = dict(tok.split("=", 1) for tok in m_sum[0].split() if "=" in tok)
ckv = dict(tok.split("=", 1) for tok in m_ceil[0].split() if "=" in tok)
rpath = Path(paths[0]).resolve()
if rpath.parent != receipts.resolve():
    raise SystemExit(f"receipt outside run directory: {rpath}")
raw = rpath.read_bytes()
if rpath.name != hash_hex(raw) + ".json":
    raise SystemExit(f"receipt filename does not match BLAKE3 of contents: {rpath}")
doc = json.loads(raw)
entries = {e["id"]: e for e in doc["entries"]}

# Verify stdout hashes match receipt hashes AND actual file contents under root.
checks = [
    ("ev_matrix_blake3", "doctrine:d6", root / "registries/ev_matrix.toml"),
    ("pilots_blake3", "doctrine:d10", root / "crates/frob-conformance/registry/pilots.toml"),
    ("constructions_blake3", "doctrine:d17", root / "crates/frob-conformance/registry/constructions.toml"),
]
for key, eid, fpath in checks:
    expected_file_hash = hash_hex(fpath.read_bytes())
    r_val = entries[eid]["measured"]["value"]
    if kv[key] != r_val or kv[key] != expected_file_hash:
        raise SystemExit(f"hash mismatch for {key}: stdout={kv[key]} receipt={r_val} file={expected_file_hash}")

for opt_key, eid, rel in [
    ("speed_comparisons_blake3", "doctrine:d10:speed_comparisons", "crates/frob-conformance/registry/speed_comparisons.toml"),
    ("method_experiments_blake3", "doctrine:d17:method_experiments", "crates/frob-conformance/registry/method_experiments.toml"),
]:
    if opt_key in kv:
        expected_file_hash = hash_hex((root / rel).read_bytes())
        r_val = entries[eid]["measured"]["value"]
        if kv[opt_key] != r_val or kv[opt_key] != expected_file_hash:
            raise SystemExit(f"hash mismatch for {opt_key}: stdout={kv[opt_key]} receipt={r_val} file={expected_file_hash}")

print(
    kv["milestone"],
    kv["active_moonshots"],
    kv["cap"],
    kv["queue_items"],
    kv["d6_failing"],
    kv["d10_failing"],
    kv["d17_failing"],
    kv["ev_matrix_blake3"],
    kv["constructions_blake3"],
    kv["pilots_blake3"],
    kv.get("speed_comparisons_blake3", "none"),
    kv.get("method_experiments_blake3", "none"),
    ckv["case1"],
    ckv["case2"],
    ckv["case3"],
)
PY
}

if [ "${BASH_SOURCE[0]}" != "$0" ]; then
  return 0
fi

e2e_init "doctrine_funding" "N10a-02" "$@"
e2e_gate "GATE-GAUNT-08"
e2e_gate "GATE-GAUNT-09"
if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] doctrine_funding.sh\n'
  exit 77
fi
frob_disk_preflight "${E2E_WORK_DIR}" "1"

CARGO_TEST=(cargo test --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" -p frob-conformance --test g0_doctrine)

# ---------------------------------------------------------------------------
# Step 1: Run all three test families (d6, d10, d17) on the committed registries
# ---------------------------------------------------------------------------
e2e_step "clean_d6_unit" "Run D-6 unit & committed registry checks"
_in_workspace e2e_cmd --name clean_d6_unit -- \
  "${CARGO_TEST[@]}" -- d6 --nocapture --test-threads=1
e2e_assert_eq "clean_d6_unit_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-08"

e2e_step "clean_d10_unit" "Run D-10 unit, ceiling & pilot register checks"
_in_workspace e2e_cmd --name clean_d10_unit -- \
  "${CARGO_TEST[@]}" -- d10 --nocapture --test-threads=1
e2e_assert_eq "clean_d10_unit_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-08"

e2e_step "clean_d17_unit" "Run D-17 generic comparator & tie-ships-generic checks"
_in_workspace e2e_cmd --name clean_d17_unit -- \
  "${CARGO_TEST[@]}" -- d17 --nocapture --test-threads=1
e2e_assert_eq "clean_d17_unit_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-09"

# ---------------------------------------------------------------------------
# Step 2: Two clean committed-tree receipt runs (D0 repeatability + metrics;
#         honors E2E_PLANT_FAILURE override if set)
# ---------------------------------------------------------------------------
e2e_step "clean_funding_run1" "Committed registries receipt check (run 1)"
RUN_ROOT="${E2E_REPO_ROOT}"
ACTIVE_PLANT=""
for _p in five-active-moonshots frontier-empty-pilot unknown-pilot-id \
  ceiling-changed-after-result claim-above-ceiling nested-factor-sets \
  experiment-no-comparator tie-ships-specialized moonshot-on-m3-critical-path; do
  if e2e_plant "${_p}"; then
    ACTIVE_PLANT="${_p}"
    RUN_ROOT="$(_make_scratch_tree "active_${_p}")"
    _apply_plant_python "${RUN_ROOT}" "${_p}"
    break
  fi
done

RECEIPTS_1="${E2E_WORK_DIR}/receipts_run1"
mkdir -p "${RECEIPTS_1}"
if [ -n "${ACTIVE_PLANT}" ]; then
  _in_workspace e2e_cmd --name clean_funding_run1 --expect-exit "0,101" -- \
    env FROB_LINT_ROOT="${RUN_ROOT}" FROB_MILESTONE="M0" FROB_GAUNTLET_RECEIPTS_DIR="${RECEIPTS_1}" \
    "${CARGO_TEST[@]}" -- d6_d10_d17_committed_funding_and_receipt --exact --nocapture
else
  _in_workspace e2e_cmd --name clean_funding_run1 -- \
    env FROB_LINT_ROOT="${RUN_ROOT}" FROB_GAUNTLET_RECEIPTS_DIR="${RECEIPTS_1}" \
    "${CARGO_TEST[@]}" -- d6_d10_d17_committed_funding_and_receipt --exact --nocapture
fi
e2e_assert_eq "clean_funding_run1_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-08"

read -r _ms1 _act1 _cap1 _q1 _f6_1 _f10_1 _f17_1 _ev1 _c1 _p1 _sc1 _me1 _ceil1 _ceil2 _ceil3 < <(
  _extract_funding_fields "${E2E_LAST_STDOUT}" "${RECEIPTS_1}" "${RUN_ROOT}")
e2e_metric "active_moonshots" "${_act1}" "items" --threshold 4 --op "<=" --gate "GATE-GAUNT-08"
e2e_metric "queue_items" "${_q1}" "items"
e2e_metric "ceiling_case1_4000_over_297" "${_ceil1}" "x" --threshold 13.47 --op "==" --gate "GATE-GAUNT-08"
e2e_metric "ceiling_case2_20_over_3" "${_ceil2}" "x" --threshold 10 --op "<" --gate "GATE-GAUNT-08"
e2e_metric "ceiling_case3_8428_over_5757" "${_ceil3}" "x" --threshold 1.464 --op "==" --gate "GATE-GAUNT-08"
e2e_assert_eq "clean_queue_items_21" "${_q1}" "21" --gate "GATE-GAUNT-08"
e2e_assert_eq "clean_d6_failing_0" "${_f6_1}" "0" --gate "GATE-GAUNT-08"
e2e_assert_eq "clean_d10_failing_0" "${_f10_1}" "0" --gate "GATE-GAUNT-08"
e2e_assert_eq "clean_d17_failing_0" "${_f17_1}" "0" --gate "GATE-GAUNT-09"

e2e_step "clean_funding_run2" "Committed registries receipt check (run 2, D0 repeatability)"
RECEIPTS_2="${E2E_WORK_DIR}/receipts_run2"
mkdir -p "${RECEIPTS_2}"
_in_workspace e2e_cmd --name clean_funding_run2 -- \
  env FROB_LINT_ROOT="${E2E_REPO_ROOT}" FROB_GAUNTLET_RECEIPTS_DIR="${RECEIPTS_2}" \
  "${CARGO_TEST[@]}" -- d6_d10_d17_committed_funding_and_receipt --exact --nocapture
e2e_assert_eq "clean_funding_run2_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-08"

read -r _ms2 _act2 _cap2 _q2 _f6_2 _f10_2 _f17_2 _ev2 _c2 _p2 _sc2 _me2 _ceil1_2 _ceil2_2 _ceil3_2 < <(
  _extract_funding_fields "${E2E_LAST_STDOUT}" "${RECEIPTS_2}" "${E2E_REPO_ROOT}")
e2e_assert_eq "d0_ev_matrix_hash_repeatable" "${_ev2}" "${_ev1}" --gate "GATE-GAUNT-08"
e2e_assert_eq "d0_constructions_hash_repeatable" "${_c2}" "${_c1}" --gate "GATE-GAUNT-09"
e2e_assert_eq "d0_pilots_hash_repeatable" "${_p2}" "${_p1}" --gate "GATE-GAUNT-08"

# ---------------------------------------------------------------------------
# Step 3: Eight planted registry defects + synthetic M3 critical-path export
# ---------------------------------------------------------------------------
_run_plant() {
  local plant_name="$1"
  local expected_pattern="$2"
  local changed_slot="$3"
  local baseline_hash="$4"
  local gate_id="$5"

  local scratch_tree
  scratch_tree="$(_make_scratch_tree "${plant_name}")"
  _apply_plant_python "${scratch_tree}" "${plant_name}"

  e2e_step "plant_${plant_name}" "Verify planted defect rejected: ${plant_name}"
  local rdir="${E2E_WORK_DIR}/receipts_${plant_name}"
  mkdir -p "${rdir}"
  _in_workspace e2e_cmd --name "plant_${plant_name}" --expect-exit "1,101" -- \
    env FROB_LINT_ROOT="${scratch_tree}" FROB_MILESTONE="M0" FROB_GAUNTLET_RECEIPTS_DIR="${rdir}" \
    "${CARGO_TEST[@]}" -- d6_d10_d17_committed_funding_and_receipt --exact --nocapture

  local nonzero=0
  if [ "${E2E_LAST_EXIT}" -ne 0 ]; then
    nonzero=1
  fi
  e2e_assert_eq "plant_${plant_name}_nonzero" "${nonzero}" "1" --gate "${gate_id}"

  local matched=0
  if grep -E "${expected_pattern}" "${E2E_LAST_STDOUT}" >/dev/null; then
    matched=1
  fi
  e2e_assert_eq "plant_${plant_name}_message" "${matched}" "1" --gate "${gate_id}"

  read -r _pms _pact _pcap _pq _pf6 _pf10 _pf17 _pev _pc _pp _psc _pme _pc1 _pc2 _pc3 < <(
    _extract_funding_fields "${E2E_LAST_STDOUT}" "${rdir}" "${scratch_tree}")

  local observed_hash=""
  case "${changed_slot}" in
    ev_matrix) observed_hash="${_pev}" ;;
    constructions) observed_hash="${_pc}" ;;
    pilots) observed_hash="${_pp}" ;;
    speed_comparisons) observed_hash="${_psc}" ;;
    method_experiments) observed_hash="${_pme}" ;;
    bead_graph) observed_hash="bead-graph" ;;
    *) echo "unknown changed_slot ${changed_slot}" >&2; exit 2 ;;
  esac

  if [ "${changed_slot}" != "bead_graph" ]; then
    local hash_differs=0
    if [ "${observed_hash}" != "${baseline_hash}" ] && [ "${observed_hash}" != "none" ]; then
      hash_differs=1
    fi
    e2e_assert_eq "plant_${plant_name}_hash_differs" "${hash_differs}" "1" --gate "${gate_id}"
    printf '%s %s %s\n' "${plant_name}" "${changed_slot}" "${observed_hash}" >> "${E2E_WORK_DIR}/plant_hashes.txt"
  fi
}

: > "${E2E_WORK_DIR}/plant_hashes.txt"
_run_plant "five-active-moonshots" "d6\\.moonshot-cap-exceeded" "ev_matrix" "${_ev1}" "GATE-GAUNT-08"
_run_plant "frontier-empty-pilot" "d10\\.missing-pilot-list" "constructions" "${_c1}" "GATE-GAUNT-08"
_run_plant "unknown-pilot-id" "d10\\.unknown-pilot.*PILOT-C-06" "constructions" "${_c1}" "GATE-GAUNT-08"
_run_plant "ceiling-changed-after-result" "d10\\.ceiling-changed-after-result" "pilots" "${_p1}" "GATE-GAUNT-08"
_run_plant "claim-above-ceiling" "d10\\.claim-exceeds-ceiling" "speed_comparisons" "none" "GATE-GAUNT-08"
_run_plant "nested-factor-sets" "d10\\.nested-factor-work-sets" "speed_comparisons" "none" "GATE-GAUNT-08"
_run_plant "experiment-no-comparator" "d17\\.missing-generic-comparator" "method_experiments" "none" "GATE-GAUNT-09"
_run_plant "tie-ships-specialized" "d17\\.tie-must-ship-generic" "method_experiments" "none" "GATE-GAUNT-09"
_run_plant "moonshot-on-m3-critical-path" "CRITICAL_PATH_VIOLATION.*N99-PLANT.*M3" "bead_graph" "none" "GATE-GAUNT-08"

# Verify all 8 planted registry hashes are mutually distinct from each other as well.
e2e_step "distinct_plant_hashes" "Verify all 8 planted registry content hashes are mutually distinct"
_unique_plant_hashes="$(python3 -B - "${E2E_WORK_DIR}/plant_hashes.txt" <<'PY'
import sys
rows = [ln.split() for ln in open(sys.argv[1], "r", encoding="utf-8") if ln.strip()]
hashes = [h for _, _, h in rows]
print(len(set(hashes)))
PY
)"
e2e_assert_eq "distinct_plant_hashes_count" "${_unique_plant_hashes}" "8" --gate "GATE-GAUNT-08"
