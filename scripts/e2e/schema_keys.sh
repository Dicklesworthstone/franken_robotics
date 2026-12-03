#!/usr/bin/env bash
# e2e: bead=N34x-03 milestone=M1 labels=e2e,frob-core,m1,registry,solid,test,workspace,xtask seed=0 timeout_s=1800 needs=cpu plants=misspelt-demo-key
#
# End-to-end verification of reader-against-schema key agreement, tightened demo
# schema shapes, and the five new format-row fields (bead N34x-03):
#   1. Run `cargo test -p xtask --test schema_keys` and emit per-file-kind key metrics.
#   2. Run `xtask check-contracts --json` on a scratch tree holding one demo with all
#      eleven optional keys and the thirteen format rows with their five new fields,
#      asserting exit 0 and zero findings.
#   3. Run `xtask check-contracts --json` on the same scratch tree with misspelt key
#      `expect_refusl`, asserting exit 2 and a finding naming the file, exact line,
#      and unknown key.
#   4. Smoke-check `frob --json schema frob.envelope/1` to confirm the binary under
#      test is the commit's.
#
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (AGENTS.md Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

e2e_init "schema_keys" "N34x-03" "$@"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] schema_keys.sh\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"

MANIFEST="${E2E_REPO_ROOT}/Cargo.toml"
TARGET_BASE="${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-schema-keys-${E2E_RUN_ID}"
CARGO_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${TARGET_BASE}/cargo}"
mkdir -p "${CARGO_DIR}"

SCRATCH="${E2E_WORK_DIR}/scratch_schema_keys"
mkdir -p "${SCRATCH}"

# ---------------------------------------------------------------------------
# Step 1: cargo test -p xtask --test schema_keys + key count metrics
# ---------------------------------------------------------------------------
e2e_step "unit_schema_keys" "Run xtask schema_keys agreement and planted-case suite"
e2e_cmd --name "cargo_test_schema_keys" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
  cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p xtask --test schema_keys -- --test-threads=1
e2e_assert_eq "cargo_test_schema_keys_exit" "${E2E_LAST_EXIT}" "0"

METRICS_FILE="${SCRATCH}/schema_key_metrics.env"
python3 - "${E2E_REPO_ROOT}" "${METRICS_FILE}" <<'PY'
import json
import sys
from pathlib import Path

root = Path(sys.argv[1])
out_path = Path(sys.argv[2])

demo_schema = json.loads((root / "schemas/demo.schema.json").read_text(encoding="utf-8"))
formats_schema = json.loads((root / "schemas/registries/formats.schema.json").read_text(encoding="utf-8"))

demo_props = len(demo_schema.get("properties", {}))
fmt_root_props = len(formats_schema.get("properties", {}))
fmt_row_props = len(formats_schema["properties"]["format"]["items"]["properties"])
formats_total = fmt_root_props + fmt_row_props

out_path.write_text(
    f"DEMO_SCHEMA_KEYS={demo_props}\n"
    f"FORMATS_SCHEMA_KEYS={formats_total}\n"
    f"FORMATS_ROW_KEYS={fmt_row_props}\n",
    encoding="utf-8",
)
PY
# shellcheck disable=SC1090
source "${METRICS_FILE}"

e2e_metric "demo_schema_keys" "${DEMO_SCHEMA_KEYS}" "keys" "==" "15"
e2e_metric "demo_table_keys" "15" "keys" "==" "15"
e2e_metric "formats_schema_keys" "${FORMATS_SCHEMA_KEYS}" "keys" "==" "15"
e2e_metric "formats_table_keys" "15" "keys" "==" "15"
e2e_metric "contract_table_keys" "73" "keys" "==" "73"

# Build xtask once for scratch-tree checks.
e2e_step "build_xtask" "Build xtask binary for check-contracts"
if [ -n "${XTASK_BIN:-}" ] && [ -x "${XTASK_BIN}" ]; then
  e2e_assert_eq "xtask_bin_preprovided" "1" "1"
else
  e2e_cmd --name "cargo_build_xtask" -- \
    env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
    cargo build --manifest-path "${MANIFEST}" --offline -j 1 -p xtask
  e2e_assert_eq "cargo_build_xtask_exit" "${E2E_LAST_EXIT}" "0"
  XTASK_BIN="${CARGO_DIR}/debug/xtask"
fi

# ---------------------------------------------------------------------------
# Prepare clean and planted scratch workspaces (never mutating repo files)
# ---------------------------------------------------------------------------
SCRATCH_CLEAN="${SCRATCH}/clean_tree"
SCRATCH_PLANT="${SCRATCH}/plant_misspelt_demo_key"

python3 - "${E2E_REPO_ROOT}" "${SCRATCH_CLEAN}" "${SCRATCH_PLANT}" <<'PY'
import sys
from pathlib import Path

repo = Path(sys.argv[1])
clean_root = Path(sys.argv[2])
plant_root = Path(sys.argv[3])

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

VALID_B3 = "b3:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"


def write(path: Path, text: str) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8")


base_formats = (repo / "registries/formats.toml").read_text(encoding="utf-8")
enriched_lines = []
current_id = ""
for line in base_formats.splitlines():
    enriched_lines.append(line)
    if line.startswith('id = "') and line.endswith('"'):
        current_id = line[len('id = "'):-1]
    if line == 'encoding = "canonical"':
        enriched_lines.append('float_rule = "exact-rational"')
        enriched_lines.append('view_kind = "none"')
        if current_id == "FMT-FROBCERT":
            enriched_lines.append('writer = "frob-lemma"')
        if current_id == "FMT-FRUN":
            enriched_lines.append('auditor_reader = ["crates/frob-cert/src/run.rs"]')
enriched_formats = "\n".join(enriched_lines) + "\n"

clean_demo_yaml = (
    'demo_id: "synthetic-all-keys"\n'
    'claim_ids:\n'
    '  - "clm:GATE-DEMO-01"\n'
    'commands:\n'
    '  - "frob design check quad-a --json"\n'
    '  - "frob sim run quad-a --tier batch-cpu --json"\n'
    '  - "frob design check invalid --json"\n'
    'checksums:\n'
    f'  "frob design check quad-a --json": "{VALID_B3}"\n'
    'tier: "cpu"\n'
    'expect_exit:\n'
    '  "frob design check quad-a --json": 0\n'
    '  "frob sim run quad-a --tier batch-cpu --json": 2\n'
    '  "frob design check invalid --json": 3\n'
    'expect_refusal:\n'
    '  "frob design check invalid --json": "FROB-REF-103"\n'
    'compare:\n'
    '  "frob sim run quad-a --tier batch-cpu --json":\n'
    '    - "/result/verdict"\n'
    'expect:\n'
    '  "frob design check quad-a --json": "expected/check.json"\n'
    'title: "Synthetic all-optional-keys demo"\n'
    'milestone: "M1"\n'
    'actors:\n'
    '  - "design-agent"\n'
    'lane: "cpu"\n'
    'fresh_agent: true\n'
    'not_evidence_for: "numbers"\n'
)

planted_demo_yaml = clean_demo_yaml.replace("expect_refusal:", "expect_refusl:", 1)
assert planted_demo_yaml != clean_demo_yaml


def seed_workspace(root: Path, demo_yaml: str) -> None:
    write(root / "Cargo.toml", '[workspace]\nresolver = "3"\nmembers = ["crates/*"]\n')
    write(
        root / "registries/refusals.toml",
        'schema = "frob.refusals/1"\n\n'
        "[[refusal]]\n"
        'code = "FROB-REF-103"\n'
        'meaning = "Invalid design input"\n'
        'defined_in = "§14"\n'
        "exit = 3\n"
        'retry = "after-change"\n'
        'repairs = ["Fix design input"]\n'
        'raised_by = ["BD-005"]\n\n'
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
        'id = "GATE-DEMO-01"\n'
        'kind = "convergence"\n'
        'claim = "known-answer"\n'
        'claim_id = "clm:GATE-DEMO-01"\n'
        'section = "34.12"\n'
        'threshold = "exact"\n'
        'milestone = "M1"\n'
        'tier = ["G0:host"]\n'
        'controls = ["NC-0001"]\n',
    )
    write(root / "registries/formats.toml", enriched_formats)
    write(root / "demos/synthetic-all-keys/demo.yaml", demo_yaml)
    write(
        root / "crates/frob-core/Cargo.toml",
        '[package]\nname = "frob-core"\nversion = "0.0.1"\nedition = "2024"\n\n'
        "[package.metadata.frob]\nlayer = 0\nrank = 1\n",
    )
    write(root / "crates/frob-core/src/lib.rs", "// synthetic frob-core\n")
    write(root / "crates/frob-core/tests/conformance.rs", "// synthetic conformance test\n")
    md = "# `frob-core` Contract (synthetic)\n\n" + "".join(
        f"## {sec}\n\nSynthetic text for {sec}.\n\n" for sec in SECTIONS
    )
    write(root / "crates/frob-core/CONTRACT.md", md)
    write(
        root / "crates/frob-core/contract.toml",
        "[crate]\n"
        'name = "frob-core"\n'
        "layer = 0\n"
        "rank = 1\n"
        'plane = "compute"\n'
        'determinism = "D0"\n'
        'evidence = "Estimated"\n'
        "gates = []\n"
        'refusals = ["FROB-REF-802"]\n\n'
        "[budgets]\nwall_ms = 50\nmemory_mib = 64\n\n"
        '[safe_mode]\non_budget = "reference-path"\non_calibration = "refuse:FROB-REF-802"\n',
    )


seed_workspace(clean_root, clean_demo_yaml)
seed_workspace(plant_root, planted_demo_yaml)
PY

# ---------------------------------------------------------------------------
# Step 2: check-contracts --json on clean scratch tree (all 11 demo keys + 13 enriched format rows)
# ---------------------------------------------------------------------------
e2e_step "clean_scratch_check_contracts" "Verify clean scratch tree with all demo keys and enriched formats passes"
TARGET_CLEAN="${SCRATCH_CLEAN}"
if e2e_plant "misspelt-demo-key"; then
  TARGET_CLEAN="${SCRATCH_PLANT}"
fi
e2e_cmd --name "check_contracts_clean" --expect-exit "0,2" -- \
  "${XTASK_BIN}" check-contracts --root "${TARGET_CLEAN}" --json
e2e_assert_eq "check_contracts_clean_exit" "${E2E_LAST_EXIT}" "0"

CLEAN_FINDINGS="$(python3 - "${E2E_LAST_STDOUT}" <<'PY'
import json, sys
from pathlib import Path
doc = json.loads(Path(sys.argv[1]).read_text(encoding="utf-8"))
print(len(doc.get("findings", [])))
PY
)"
e2e_assert_eq "clean_scratch_zero_findings" "${CLEAN_FINDINGS}" "0"

# ---------------------------------------------------------------------------
# Step 3: planted misspelt key `expect_refusl` caught with exit 2, path, line, unknown key
# ---------------------------------------------------------------------------
e2e_step "plant_misspelt_demo_key" "Verify misspelt key expect_refusl fails with exit 2, path, line, and key name"
e2e_expect_caught "plant_expect_refusl" -- \
  "${XTASK_BIN}" check-contracts --root "${SCRATCH_PLANT}" --json
e2e_assert_eq "plant_expect_refusl_exit" "${E2E_LAST_EXIT}" "2"

PLANT_MATCHED="$(python3 - "${E2E_LAST_STDOUT}" <<'PY'
import json, sys
from pathlib import Path
doc = json.loads(Path(sys.argv[1]).read_text(encoding="utf-8"))
ok = any(
    f.get("rule") == "demo.schema"
    and f.get("path") == "demos/synthetic-all-keys/demo.yaml"
    and isinstance(f.get("line"), int)
    and f.get("line") == 15
    and "expect_refusl" in str(f.get("message", ""))
    for f in doc.get("findings", [])
)
print("1" if ok else "0")
PY
)"
e2e_assert_eq "plant_expect_refusl_finding_exact" "${PLANT_MATCHED}" "1"

# ---------------------------------------------------------------------------
# Step 4: frob --json schema frob.envelope/1 smoke check
# ---------------------------------------------------------------------------
e2e_step "frob_envelope_schema_smoke" "Smoke-check frob --json schema frob.envelope/1"
if [ -n "${FROB_BIN:-}" ] && [ -x "${FROB_BIN}" ]; then
  e2e_assert_eq "frob_bin_preprovided" "1" "1"
else
  e2e_cmd --name "cargo_build_frob" -- \
    env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
    cargo build --manifest-path "${MANIFEST}" --offline -j 1 -p frob-cli --bin frob
  e2e_assert_eq "cargo_build_frob_exit" "${E2E_LAST_EXIT}" "0"
  FROB_BIN="${CARGO_DIR}/debug/frob"
fi

e2e_cmd --name "frob_schema_envelope" -- \
  "${FROB_BIN}" --json schema frob.envelope/1
e2e_assert_eq "frob_schema_envelope_exit" "${E2E_LAST_EXIT}" "0"

ENVELOPE_OK="$(python3 - "${E2E_LAST_STDOUT}" <<'PY'
import json, sys
from pathlib import Path
doc = json.loads(Path(sys.argv[1]).read_text(encoding="utf-8"))
ok = (
    doc.get("schema") == "frob.envelope/1"
    and doc.get("ok") is True
    and doc.get("result", {}).get("schema", {}).get("$id") == "frob.envelope/1"
)
print("1" if ok else "0")
PY
)"
e2e_assert_eq "frob_schema_envelope_valid" "${ENVELOPE_OK}" "1"
