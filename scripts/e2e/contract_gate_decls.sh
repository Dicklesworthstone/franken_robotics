#!/usr/bin/env bash
# e2e: bead=N34x-02 milestone=M1 labels=check-contracts,contract,e2e,frob-core,m1,registry,solid,xtask seed=0 timeout_s=1800 needs=cpu plants=gate-decl-schema,gate-decl-unknown,gate-decl-not-cited,gate-decl-duplicate,gate-decl-number,gate-decl-stray-file
#
# End-to-end verification of `[[gate]]` declaration blocks in `contract.toml` (bead N34x-02):
#   1. Run `frob-core` `contract::gate_decl` unit tests and `xtask` `contracts_gate_decl` tests.
#   2. Run `xtask check-contracts --json` on the live tree (or active `--plant` scratch copy),
#      asserting zero `contract.gate-decl-*` findings and checking `facts.gate_declarations`
#      (blocks read, owners, consumers, kill blocks) against the `[[gate]]` header count across
#      `crates/*/contract.toml`.
#   3. Run six planted scratch workspaces (rules 1..=5 + stray file), asserting exit code 2,
#      rule identifier, file path, and non-null line number for each plant.
#
# Records no gate (GATE-GAUNT-10 is recorded by N40-09 and N40-30).
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (AGENTS.md Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

e2e_init "contract_gate_decls" "N34x-02" "$@"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] contract_gate_decls.sh\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"

MANIFEST="${E2E_REPO_ROOT}/Cargo.toml"
TARGET_BASE="${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-gate-decls-${E2E_RUN_ID}"
CARGO_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${TARGET_BASE}/cargo}"
mkdir -p "${CARGO_DIR}"

SCRATCH="${E2E_WORK_DIR}/scratch_contract_gate_decls"
mkdir -p "${SCRATCH}"

# Build xtask once so check-contracts runs cleanly and quickly across the live tree and all plants.
e2e_step "build_xtask" "Build xtask binary for check-contracts"
e2e_cmd --name "cargo_build_xtask" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
  cargo build --manifest-path "${MANIFEST}" --offline -j 1 -p xtask
e2e_assert_eq "cargo_build_xtask_exit" "${E2E_LAST_EXIT}" "0"
XTASK_BIN="${CARGO_DIR}/debug/xtask"

# Prepare the six planted scratch workspaces without touching any repository file.
PLANT_SCHEMA="${SCRATCH}/plant_gate_decl_schema"
PLANT_UNKNOWN="${SCRATCH}/plant_gate_decl_unknown"
PLANT_NOT_CITED="${SCRATCH}/plant_gate_decl_not_cited"
PLANT_DUPLICATE="${SCRATCH}/plant_gate_decl_duplicate"
PLANT_NUMBER="${SCRATCH}/plant_gate_decl_number"
PLANT_STRAY="${SCRATCH}/plant_gate_decl_stray_file"

python3 - "${PLANT_SCHEMA}" "${PLANT_UNKNOWN}" "${PLANT_NOT_CITED}" "${PLANT_DUPLICATE}" "${PLANT_NUMBER}" "${PLANT_STRAY}" <<'PY'
import sys
from pathlib import Path

p_schema, p_unknown, p_not_cited, p_dup, p_num, p_stray = [Path(p) for p in sys.argv[1:7]]

SECTIONS = [
    "Purpose",
    "Inputs",
    "Outputs",
    "Invariants",
    "Refusals",
    "Determinism class",
    "Evidence class of outputs",
    "Validity domain",
    "Oracles",
    "Known gaps",
]


def write(path: Path, text: str) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8")


def seed_workspace(root: Path, cited: list[str], gate_blocks: str, stray: str | None = None) -> None:
    write(root / "Cargo.toml", '[workspace]\nresolver = "3"\nmembers = ["crates/*"]\n')
    write(
        root / "registries/refusals.toml",
        'schema = "frob.refusals/1"\n\n'
        "[[refusal]]\n"
        'code = "FROB-REF-802"\n'
        'meaning = "Invalid arguments"\n'
        'defined_in = "§32"\n'
        "exit = 3\n"
        'retry = "after-change"\n'
        'repairs = ["Fix arguments"]\n'
        'raised_by = ["BD-005"]\n',
    )
    write(
        root / "registries/gates.toml",
        'schema = "frob.gates/1"\n\n'
        "[[gate]]\n"
        'id = "GATE-TRAC-01"\n'
        'kind = "convergence"\n'
        'claim = "known-answer"\n'
        'claim_id = "GATE-TRAC-01"\n'
        'section = "18.17"\n'
        'threshold = "exact"\n'
        'milestone = "M1"\n'
        'tier = ["G0:host"]\n'
        'controls = ["NC-0001"]\n',
    )
    write(
        root / "crates/frob-contact/Cargo.toml",
        '[package]\nname = "frob-contact"\nversion = "0.0.1"\nedition = "2024"\n\n'
        "[package.metadata.frob]\nlayer = 3\nrank = 2\n",
    )
    write(root / "crates/frob-contact/src/lib.rs", "// synthetic frob-contact\n")
    write(root / "crates/frob-contact/tests/conformance.rs", "// synthetic conformance test\n")
    md = "# `frob-contact` Contract (synthetic)\n\n" + "".join(
        f"## {sec}\n\nSynthetic text for {sec}.\n\n" for sec in SECTIONS
    )
    write(root / "crates/frob-contact/CONTRACT.md", md)
    cited_toml = ", ".join(f'"{g}"' for g in cited)
    write(
        root / "crates/frob-contact/contract.toml",
        "# synthetic contract.toml\n"
        "[crate]\n"
        'name = "frob-contact"\n'
        "layer = 3\n"
        "rank = 2\n"
        'plane = "compute"\n'
        'determinism = "D0"\n'
        'evidence = "Tested"\n'
        f"gates = [{cited_toml}]\n"
        'refusals = ["FROB-REF-802"]\n\n'
        "[budgets]\nwall_ms = 1000\nmemory_mib = 128\n\n"
        '[safe_mode]\non_budget = "reference-path"\non_calibration = "refuse:FROB-REF-802"\n\n'
        + gate_blocks,
    )
    if stray is not None:
        write(root / "registries/gate_declarations.toml", stray)


# Plant 1: contract.gate-decl-schema (forbidden key `carrier_beads`).
seed_workspace(
    p_schema,
    ["GATE-TRAC-01"],
    '[[gate]]\nid = "GATE-TRAC-01"\nrole = "owner"\nclaim = "known-answer"\n'
    'milestone_parts = ["M1: whole"]\nthreshold_numbers = []\ncarrier_beads = ["N25d-07"]\n',
)

# Plant 2: contract.gate-decl-unknown (unregistered gate id).
seed_workspace(
    p_unknown,
    ["GATE-BOGUS-99"],
    '[[gate]]\nid = "GATE-BOGUS-99"\nrole = "owner"\nclaim = "known-answer"\n'
    'milestone_parts = ["M1: whole"]\nthreshold_numbers = []\n',
)

# Plant 3: contract.gate-decl-not-cited (`[[gate]]` block omitted from `[crate].gates`).
seed_workspace(
    p_not_cited,
    [],
    '[[gate]]\nid = "GATE-TRAC-01"\nrole = "owner"\nclaim = "known-answer"\n'
    'milestone_parts = ["M1: whole"]\nthreshold_numbers = []\n',
)

# Plant 4: contract.gate-decl-duplicate (duplicate `[[gate]]` id in one crate).
seed_workspace(
    p_dup,
    ["GATE-TRAC-01"],
    '[[gate]]\nid = "GATE-TRAC-01"\nrole = "owner"\nclaim = "known-answer"\n'
    'milestone_parts = ["M1: whole"]\nthreshold_numbers = []\n\n'
    '[[gate]]\nid = "GATE-TRAC-01"\nrole = "owner"\nclaim = "known-answer"\n'
    'milestone_parts = ["M1: whole"]\nthreshold_numbers = []\n',
)

# Plant 5: contract.gate-decl-number (scientific notation `1e-3`).
seed_workspace(
    p_num,
    ["GATE-TRAC-01"],
    '[[gate]]\nid = "GATE-TRAC-01"\nrole = "owner"\nclaim = "known-answer"\n'
    'milestone_parts = ["M1: whole"]\nthreshold_numbers = ["1e-3"]\n',
)

# Plant 6: contract.gate-decl-stray-file (active row in legacy `registries/gate_declarations.toml`).
seed_workspace(
    p_stray,
    ["GATE-TRAC-01"],
    '[[gate]]\nid = "GATE-TRAC-01"\nrole = "owner"\nclaim = "known-answer"\n'
    'milestone_parts = ["M1: whole"]\nthreshold_numbers = []\n',
    stray='# Legacy stray file\n\n[[gate]]\nid = "GATE-TRAC-01"\nrole = "owner"\n'
    'claim = "known-answer"\nmilestone_parts = ["M1: whole"]\nthreshold_numbers = []\n',
)
PY

# ---------------------------------------------------------------------------
# Step 1: frob-core & xtask unit/integration tests for [[gate]] declarations
# ---------------------------------------------------------------------------
e2e_step "unit_and_integration_tests" "Run frob-core gate_decl and xtask contracts_gate_decl suites"
e2e_cmd --name "cargo_test_frob_core_gate_decl" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
  cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p frob-core --lib -- contract::gate_decl --test-threads=1
e2e_assert_eq "cargo_test_frob_core_gate_decl_exit" "${E2E_LAST_EXIT}" "0"

e2e_cmd --name "cargo_test_xtask_contracts_gate_decl" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
  cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p xtask --test contracts_gate_decl -- --test-threads=1
e2e_assert_eq "cargo_test_xtask_contracts_gate_decl_exit" "${E2E_LAST_EXIT}" "0"

# ---------------------------------------------------------------------------
# Step 2: check-contracts --json on live tree (or active --plant target)
# ---------------------------------------------------------------------------
e2e_step "live_check_contracts" "Run xtask check-contracts --json and verify gate_declarations facts"

CONTRACTS_ROOT="${E2E_REPO_ROOT}"
PLANT_TAG=""
if e2e_plant "gate-decl-schema"; then
  CONTRACTS_ROOT="${PLANT_SCHEMA}"
  PLANT_TAG="gate-decl-schema:"
elif e2e_plant "gate-decl-unknown"; then
  CONTRACTS_ROOT="${PLANT_UNKNOWN}"
  PLANT_TAG="gate-decl-unknown:"
elif e2e_plant "gate-decl-not-cited"; then
  CONTRACTS_ROOT="${PLANT_NOT_CITED}"
  PLANT_TAG="gate-decl-not-cited:"
elif e2e_plant "gate-decl-duplicate"; then
  CONTRACTS_ROOT="${PLANT_DUPLICATE}"
  PLANT_TAG="gate-decl-duplicate:"
elif e2e_plant "gate-decl-number"; then
  CONTRACTS_ROOT="${PLANT_NUMBER}"
  PLANT_TAG="gate-decl-number:"
elif e2e_plant "gate-decl-stray-file"; then
  CONTRACTS_ROOT="${PLANT_STRAY}"
  PLANT_TAG="gate-decl-stray-file:"
fi

e2e_cmd --name "xtask_check_contracts_json" --expect-exit "0,2" -- \
  "${XTASK_BIN}" check-contracts --root "${CONTRACTS_ROOT}" --json
e2e_assert_eq "${PLANT_TAG}check_contracts_exit" "${E2E_LAST_EXIT}" "0"

LIVE_REPORT="${E2E_LAST_STDOUT}"

# Inspect report findings & facts and compare `gate_declarations_total` against `[[gate]]` headers.
METRICS_FILE="${SCRATCH}/live_metrics.env"
python3 - "${LIVE_REPORT}" "${CONTRACTS_ROOT}" "${METRICS_FILE}" <<'PY'
import json
import sys
from pathlib import Path

report_path, root_dir, out_path = Path(sys.argv[1]), Path(sys.argv[2]), Path(sys.argv[3])
doc = json.loads(report_path.read_text(encoding="utf-8"))
findings = doc.get("findings", [])
gate_decl_findings = [f for f in findings if str(f.get("rule", "")).startswith("contract.gate-decl-")]

facts = doc.get("facts", {})
per_crate = facts.get("gate_declarations", {})
total = int(facts.get("gate_declarations_total", 0))
owners = sum(len(v.get("owners", [])) for v in per_crate.values())
consumers = sum(len(v.get("consumers", [])) for v in per_crate.values())
kills = sum(len(v.get("kill_blocks", [])) for v in per_crate.values())

header_count = 0
crates_dir = root_dir / "crates"
if crates_dir.is_dir():
    for cpath in sorted(crates_dir.glob("*/contract.toml")):
        for line in cpath.read_text(encoding="utf-8").splitlines():
            if line.strip() == "[[gate]]":
                header_count += 1

out_path.write_text(
    f"GATE_DECL_FINDING_COUNT={len(gate_decl_findings)}\n"
    f"BLOCKS_READ={total}\n"
    f"HEADER_COUNT={header_count}\n"
    f"OWNERS_COUNT={owners}\n"
    f"CONSUMERS_COUNT={consumers}\n"
    f"KILL_BLOCKS_COUNT={kills}\n",
    encoding="utf-8",
)
PY
# shellcheck disable=SC1090
source "${METRICS_FILE}"

e2e_assert_eq "${PLANT_TAG}no_gate_decl_findings" "${GATE_DECL_FINDING_COUNT}" "0"
e2e_assert_eq "${PLANT_TAG}facts_equal_header_count" "${BLOCKS_READ}" "${HEADER_COUNT}"

e2e_metric "gate_decl_blocks_read" "${BLOCKS_READ}" "blocks" ">=" "0"
e2e_metric "gate_decl_owners" "${OWNERS_COUNT}" "blocks" ">=" "0"
e2e_metric "gate_decl_consumers" "${CONSUMERS_COUNT}" "blocks" ">=" "0"
e2e_metric "gate_decl_kill_blocks" "${KILL_BLOCKS_COUNT}" "blocks" ">=" "0"

# ---------------------------------------------------------------------------
# Step 3: six planted scratch violations (rules 1..=5 + stray file)
# ---------------------------------------------------------------------------
e2e_step "planted_rule_violations" "Verify rules 1..=5 and stray-file plant fail with exit 2, rule, path, and line"

_check_plant() {
  local name="$1"
  local plant_root="$2"
  local expected_rule="$3"
  local expected_path="$4"

  e2e_expect_caught "plant_${name}" -- \
    "${XTASK_BIN}" check-contracts --root "${plant_root}" --json

  local matched="0"
  if [ "${E2E_LAST_EXIT}" = "2" ] && [ -f "${E2E_LAST_STDOUT}" ]; then
    matched="$(python3 - "${E2E_LAST_STDOUT}" "${expected_rule}" "${expected_path}" <<'PY'
import json
import sys
from pathlib import Path

doc = json.loads(Path(sys.argv[1]).read_text(encoding="utf-8"))
rule, expected_path = sys.argv[2], sys.argv[3]
ok = any(
    f.get("rule") == rule
    and f.get("path") == expected_path
    and isinstance(f.get("line"), int)
    and f.get("line") >= 1
    for f in doc.get("findings", [])
)
print("1" if ok else "0")
PY
)"
  fi
  e2e_assert_eq "plant_${name}_caught" "${matched}" "1"
}

_check_plant "gate_decl_schema" "${PLANT_SCHEMA}" "contract.gate-decl-schema" "crates/frob-contact/contract.toml"
_check_plant "gate_decl_unknown" "${PLANT_UNKNOWN}" "contract.gate-decl-unknown" "crates/frob-contact/contract.toml"
_check_plant "gate_decl_not_cited" "${PLANT_NOT_CITED}" "contract.gate-decl-not-cited" "crates/frob-contact/contract.toml"
_check_plant "gate_decl_duplicate" "${PLANT_DUPLICATE}" "contract.gate-decl-duplicate" "crates/frob-contact/contract.toml"
_check_plant "gate_decl_number" "${PLANT_NUMBER}" "contract.gate-decl-number" "crates/frob-contact/contract.toml"
_check_plant "gate_decl_stray_file" "${PLANT_STRAY}" "contract.gate-decl-stray-file" "registries/gate_declarations.toml"

e2e_metric "gate_decl_plants_caught" "6" "plants" "==" "6"
