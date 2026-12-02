#!/usr/bin/env bash
# e2e: bead=N38b-20 milestone=M0 labels=gauntlet,registry gates=GATE-GAUNT-10 seed=0 timeout_s=600 needs=cpu plants=edit-readme-cell,edit-register-printout
#
# scripts/e2e/status_views.sh
# End-to-end verification of all N38b-20 generated status views (GATE-GAUNT-10,
# INV-GAUNT-06) in an isolated scratch copy of the repository:
#   1. Regenerate every view with `cargo xtask check-generated --write`, verify
#      `cargo test -p frob-conformance --test status_views`, and verify
#      `cargo xtask check-generated --json` exits 0.
#   2. Assert milestone identifiers and names in `docs/release/STATUS.md` equal
#      `registries/milestones.toml` in exact order.
#   3. In scratch `registries/gates.toml`, plant a stored `fail` part on
#      `GATE-SPARK-04` and a `fired` decision on `KILL-METAL` (with ADR under
#      `docs/adr/ADR-KILL-METAL-M2.md`), regenerate, and assert BOTH `README.md`
#      and `docs/delivery/register/REGISTER.md` print the adopted fallback name
#      and never print the killed capability as passed or plain `FAIL`.
#   4. Restore scratch, plant a hand-edited README cell (`open` -> `pass`;
#      N40-CX RC-06), and assert BOTH `status_table` and `check-generated` fail
#      (exit 2 with `gen.differs` naming the line).
#   5. Restore README, plant a hand-edited line in `docs/delivery/register/REGISTER.md`,
#      and assert `check-generated` fails with exit 2, `gen.differs`, and the line.
#
# Checkout files are never mutated (verified by start/end BLAKE3 digest of
# `registries/gates.toml`). Bash 3.2 compatible; never deletes files.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

e2e_init "status_views" "N38b-20" "$@"
e2e_gate "GATE-GAUNT-10"

REPO_COPY="${E2E_WORK_DIR}/repo_copy"
TARGET_DIR="${CARGO_TARGET_DIR:-$(mktemp -d "${RCH_TARGET_BASE:-${TMPDIR:-/tmp}}/frob-status-views-e2e.XXXXXXXX")}"
mkdir -p "${REPO_COPY}"

GATES_START_DIGEST="$("${FROB_E2E_TOOL}" cmp sha256 "${E2E_REPO_ROOT}/registries/gates.toml")"
e2e_metric "checkout_gates_sha256_start" "${GATES_START_DIGEST}" "sha256"

# ---------------------------------------------------------------------------
# Step 1: Copy generated-view inputs & outputs into scratch and verify clean regen
# ---------------------------------------------------------------------------
e2e_step "regenerate_and_verify" "Copy repository files to scratch, run check-generated --write, status_views tests, and check-generated"

python3 - "${E2E_REPO_ROOT}" "${REPO_COPY}" <<'PY'
import os, shutil, sys

src, dst = sys.argv[1:3]
rel_files = [
    "README.md",
    "AGENTS.md",
    "DEPENDENCY_ADMISSION.md",
    "franken-stack.lock",
    "crates/frob-core/src/refusal/code_gen.rs",
    "crates/frob-core/src/qty_gen.rs",
    "crates/frob-conformance/registry/bets.toml",
    "crates/frob-conformance/registry/controls.toml",
    "crates/frob-conformance/registry/control_history.ndjson",
    "crates/frob-conformance/registry/counterexamples.toml",
    "crates/frob-conformance/registry/generated.toml",
    "crates/frob-verbs/src/registry/derive.rs",
    "crates/xtask/src/stack/lock.rs",
    "docs/generated/refusals.md",
    "docs/delivery/register/REGISTER.md",
    "docs/release/STATUS.md",
    "docs/registers/COUNTEREXAMPLES.md",
    "docs/registers/CONTROLS.md",
    "docs/provenance/review_log.toml",
    "docs/provenance/REVIEW_LOG.md",
    "docs/GLOSSARY.md",
    "docs/SOURCES.md",
    "docs/decisions/ev-matrix.md",
    "docs/adr/spark-routes-not-taken.md",
]
for rel in rel_files:
    sp = os.path.join(src, rel)
    if os.path.isfile(sp):
        dp = os.path.join(dst, rel)
        os.makedirs(os.path.dirname(dp), exist_ok=True)
        shutil.copy2(sp, dp)

for rel_dir in ["registries", "schemas", "receipts", "kernels"]:
    sp = os.path.join(src, rel_dir)
    if os.path.isdir(sp):
        shutil.copytree(sp, os.path.join(dst, rel_dir), dirs_exist_ok=True)
os.makedirs(os.path.join(dst, "docs/adr"), exist_ok=True)
PY

e2e_cmd --name check_generated_write_clean --expect-exit "0" -- \
  env "CARGO_TARGET_DIR=${TARGET_DIR}" \
  cargo run --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" --offline -j 1 -p xtask -- \
    check-generated --root "${REPO_COPY}" --json --write
e2e_assert_json "check_generated_write_clean_ok" "/ok" "true" --gate "GATE-GAUNT-10"

e2e_cmd --name conformance_status_views_tests --expect-exit "0" -- \
  env "CARGO_TARGET_DIR=${TARGET_DIR}" \
  cargo test --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" --offline -j 1 -p frob-conformance --test status_views
e2e_assert_eq "status_views_tests_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-10"

e2e_cmd --name check_generated_clean --expect-exit "0" -- \
  env "CARGO_TARGET_DIR=${TARGET_DIR}" \
  cargo run --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" --offline -j 1 -p xtask -- \
    check-generated --root "${REPO_COPY}" --json
e2e_assert_json "check_generated_clean_ok" "/ok" "true" --gate "GATE-GAUNT-10"

for rel_view in \
  "README.md" \
  "docs/release/STATUS.md" \
  "docs/delivery/register/REGISTER.md" \
  "docs/registers/COUNTEREXAMPLES.md" \
  "docs/registers/CONTROLS.md"; do
  view_key="$(printf '%s' "${rel_view}" | tr '/.' '__')"
  view_sha="$("${FROB_E2E_TOOL}" cmp sha256 "${REPO_COPY}/${rel_view}")"
  e2e_metric "view_sha256_${view_key}" "${view_sha}" "sha256"
done

# ---------------------------------------------------------------------------
# Step 2: Compare milestone identifiers and names in STATUS.md against milestones.toml
# ---------------------------------------------------------------------------
e2e_step "compare_rubric_milestones" "Verify milestone IDs and names in docs/release/STATUS.md equal registries/milestones.toml"

MILESTONE_CHECK_OUT="${E2E_WORK_DIR}/milestones_check.json"
python3 - "${REPO_COPY}/registries/milestones.toml" "${REPO_COPY}/docs/release/STATUS.md" "${MILESTONE_CHECK_OUT}" <<'PY'
import json, sys, tomllib
from pathlib import Path

ms_doc = tomllib.loads(Path(sys.argv[1]).read_text(encoding="utf-8"))
expected = [f"## {m['id']}: {m['name']}" for m in ms_doc.get("milestone", [])]
status_lines = Path(sys.argv[2]).read_text(encoding="utf-8").splitlines()
observed = [l for l in status_lines if l.startswith("## M")]
Path(sys.argv[3]).write_text(
    json.dumps({"equal": expected == observed, "count": len(observed), "expected": expected, "observed": observed}),
    encoding="utf-8",
)
PY

e2e_cmd --name read_milestone_check --expect-exit "0" -- cat "${MILESTONE_CHECK_OUT}"
e2e_assert_json "rubric_milestones_match" "/equal" "true" --gate "GATE-GAUNT-10"
e2e_assert_json "rubric_milestones_count" "/count" "9" --gate "GATE-GAUNT-10"

# ---------------------------------------------------------------------------
# Step 3: Plant stored `fail` + fired kill decision in scratch and verify fallback propagation
# ---------------------------------------------------------------------------
e2e_step "fired_kill_decision_propagation" "Plant fail on GATE-SPARK-04 + fired KILL-METAL decision in scratch, regenerate, assert fallback name in README.md and REGISTER.md"

cat > "${REPO_COPY}/docs/adr/ADR-KILL-METAL-M2.md" <<'EOF'
# ADR-KILL-METAL-M2: Synthetic fired decision for N38b-20 E2E

## Status

accepted

## Decision

KILL-METAL fired in synthetic scratch test; fallback adopted.
EOF

python3 - "${REPO_COPY}/registries/gates.toml" <<'PY'
import sys
from pathlib import Path

p = Path(sys.argv[1])
txt = p.read_text(encoding="utf-8")

# 1. Change GATE-SPARK-04's M2 part from not-run to stored `fail` with a real measured value.
spark_anchor = 'id = "GATE-SPARK-04"'
idx = txt.index(spark_anchor)
next_gate = txt.index("\n[[gate]]", idx + len(spark_anchor))
spark_block = txt[idx:next_gate]
assert 'status = "not-run"' in spark_block, "GATE-SPARK-04 must start not-run"
spark_block_new = spark_block.replace(
    'status = "not-run"\nmeasured = ""\nevidence = []\nrecorded = { date = "", session = "", implemented_by = "" }',
    'status = "fail"\nmeasured = "0.18x incumbent"\nevidence = ["seq:999"]\nrecorded = { date = "2027-02-20", session = "session:e2e-reviewer", implemented_by = "session:e2e-author" }',
    1,
)
assert spark_block_new != spark_block, "failed to update GATE-SPARK-04 part"
txt = txt[:idx] + spark_block_new + txt[next_gate:]

# 2. Add a `fired` decision with N40-03 required fields to KILL-METAL.
kill_anchor = 'id = "KILL-METAL"'
kidx = txt.index(kill_anchor)
knext = txt.index("\n[[gate]]", kidx + len(kill_anchor))
kill_block = txt[kidx:knext]
decision_line = (
    '\ndecision = { outcome = "fired", adr = "docs/adr/ADR-KILL-METAL-M2.md", '
    'date = "2027-02-21", session = "session:e2e-exit", receipts = [] }'
)
kill_block_new = kill_block.rstrip() + decision_line + "\n"
txt = txt[:kidx] + kill_block_new + txt[knext:]
p.write_text(txt, encoding="utf-8")
PY

e2e_cmd --name check_generated_write_fired --expect-exit "0" -- \
  env "CARGO_TARGET_DIR=${TARGET_DIR}" \
  cargo run --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" --offline -j 1 -p xtask -- \
    check-generated --root "${REPO_COPY}" --json --write
e2e_assert_json "check_generated_write_fired_ok" "/ok" "true" --gate "GATE-GAUNT-10"

FIRED_CHECK_OUT="${E2E_WORK_DIR}/fired_check.json"
python3 - "${REPO_COPY}/README.md" "${REPO_COPY}/docs/delivery/register/REGISTER.md" "${FIRED_CHECK_OUT}" <<'PY'
import json, sys
from pathlib import Path

readme = Path(sys.argv[1]).read_text(encoding="utf-8")
register = Path(sys.argv[2]).read_text(encoding="utf-8")

readme_row = next(l for l in readme.splitlines() if l.startswith("| GATE-SPARK-04 "))
readme_cells = [c.strip() for c in readme_row.split("|")[1:8]]
readme_status = readme_cells[3]

reg_row = next(l for l in register.splitlines() if l.startswith("| GATE-SPARK-04 "))
reg_cells = [c.strip() for c in reg_row.split("|")[1:8]]
reg_status = reg_cells[4]

ok = (
    readme_status.startswith("killed: fallback adopted (")
    and reg_status.startswith("killed: fallback adopted (")
    and "pass" not in readme_status
    and "FAIL" not in readme_status
    and "pass" not in reg_status
    and "FAIL" not in reg_status
)
Path(sys.argv[3]).write_text(
    json.dumps({
        "ok": ok,
        "readme_status": readme_status,
        "register_status": reg_status,
    }),
    encoding="utf-8",
)
PY

e2e_cmd --name read_fired_check --expect-exit "0" -- cat "${FIRED_CHECK_OUT}"
e2e_assert_json "fired_kill_propagates_to_readme_and_register" "/ok" "true" --gate "GATE-GAUNT-10"

# ---------------------------------------------------------------------------
# Step 4: Plant hand-edited README cell (`open` -> `pass`, N40-CX RC-06)
# ---------------------------------------------------------------------------
e2e_step "plant_edit_readme_cell" "Restore clean scratch, hand-edit one README cell (open -> pass), expect both status_table and check-generated to fail"

cp "${E2E_REPO_ROOT}/registries/gates.toml" "${REPO_COPY}/registries/gates.toml"
cp "${E2E_REPO_ROOT}/README.md" "${REPO_COPY}/README.md"
cp "${E2E_REPO_ROOT}/docs/release/STATUS.md" "${REPO_COPY}/docs/release/STATUS.md"
cp "${E2E_REPO_ROOT}/docs/delivery/register/REGISTER.md" "${REPO_COPY}/docs/delivery/register/REGISTER.md"

README_EDIT_LINE="$(python3 - "${REPO_COPY}/README.md" <<'PY'
import sys
from pathlib import Path

p = Path(sys.argv[1])
lines = p.read_text(encoding="utf-8").splitlines(keepends=True)
in_block = False
edited = None
for idx, line in enumerate(lines, 1):
    if "<!-- status:begin -->" in line:
        in_block = True
        continue
    if "<!-- status:end -->" in line:
        break
    if in_block and "| open " in line:
        lines[idx - 1] = line.replace("| open ", "| pass ", 1)
        edited = idx
        break
assert edited is not None, "could not find an open row in README status block"
p.write_text("".join(lines), encoding="utf-8")
print(edited)
PY
)"
e2e_metric "readme_planted_edit_line" "${README_EDIT_LINE}" "line"

if e2e_plant "edit-readme-cell"; then
  e2e_cmd --name plant_edit_readme_cell_xtask --expect-exit "0" -- \
    env "CARGO_TARGET_DIR=${TARGET_DIR}" \
    cargo run --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" --offline -j 1 -p xtask -- \
      check-generated --root "${REPO_COPY}" --json
else
  e2e_expect_caught "edit_readme_cell_check_generated" --gate "GATE-GAUNT-10" -- \
    env "CARGO_TARGET_DIR=${TARGET_DIR}" \
    cargo run --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" --offline -j 1 -p xtask -- \
      check-generated --root "${REPO_COPY}" --json
  e2e_assert_eq "edit_readme_cell_xtask_exit2" "${E2E_LAST_EXIT}" "2" --gate "GATE-GAUNT-10"
  e2e_assert_json "edit_readme_cell_rule" "/findings/0/rule" "gen.differs" --gate "GATE-GAUNT-10"
  e2e_assert_json "edit_readme_cell_path" "/findings/0/path" "README.md" --gate "GATE-GAUNT-10"
  e2e_assert_json "edit_readme_cell_line" "/findings/0/line" "${README_EDIT_LINE}" --gate "GATE-GAUNT-10"

  e2e_expect_caught "edit_readme_cell_status_table_test" --gate "GATE-GAUNT-10" -- \
    env "FROB_STATUS_ROOT=${REPO_COPY}" "CARGO_TARGET_DIR=${TARGET_DIR}" \
    cargo test --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" --offline -j 1 -p xtask --test status_table readme_block_is_current -- --exact
fi

# ---------------------------------------------------------------------------
# Step 5: Restore README, plant hand-edited line in REGISTER.md, expect gen.differs
# ---------------------------------------------------------------------------
e2e_step "plant_edit_register_printout" "Restore README, hand-edit one line of REGISTER.md, expect check-generated exit 2 with gen.differs naming the line"

cp "${E2E_REPO_ROOT}/README.md" "${REPO_COPY}/README.md"

REGISTER_EDIT_LINE="$(python3 - "${REPO_COPY}/docs/delivery/register/REGISTER.md" <<'PY'
import sys
from pathlib import Path

p = Path(sys.argv[1])
lines = p.read_text(encoding="utf-8").splitlines(keepends=True)
edited = None
for idx, line in enumerate(lines, 1):
    if "| open |" in line:
        lines[idx - 1] = line.replace("| open |", "| pass |", 1)
        edited = idx
        break
assert edited is not None, "could not find an open row in REGISTER.md"
p.write_text("".join(lines), encoding="utf-8")
print(edited)
PY
)"
e2e_metric "register_planted_edit_line" "${REGISTER_EDIT_LINE}" "line"

if e2e_plant "edit-register-printout"; then
  e2e_cmd --name plant_edit_register_xtask --expect-exit "0" -- \
    env "CARGO_TARGET_DIR=${TARGET_DIR}" \
    cargo run --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" --offline -j 1 -p xtask -- \
      check-generated --root "${REPO_COPY}" --json
else
  e2e_expect_caught "edit_register_printout_check_generated" --gate "GATE-GAUNT-10" -- \
    env "CARGO_TARGET_DIR=${TARGET_DIR}" \
    cargo run --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" --offline -j 1 -p xtask -- \
      check-generated --root "${REPO_COPY}" --json
  e2e_assert_eq "edit_register_xtask_exit2" "${E2E_LAST_EXIT}" "2" --gate "GATE-GAUNT-10"
  e2e_assert_json "edit_register_rule" "/findings/0/rule" "gen.differs" --gate "GATE-GAUNT-10"
  e2e_assert_json "edit_register_path" "/findings/0/path" "docs/delivery/register/REGISTER.md" --gate "GATE-GAUNT-10"
  e2e_assert_json "edit_register_line" "/findings/0/line" "${REGISTER_EDIT_LINE}" --gate "GATE-GAUNT-10"
fi

# ---------------------------------------------------------------------------
# Final check: checkout's registries/gates.toml is byte-identical start to end
# ---------------------------------------------------------------------------
GATES_END_DIGEST="$("${FROB_E2E_TOOL}" cmp sha256 "${E2E_REPO_ROOT}/registries/gates.toml")"
e2e_metric "checkout_gates_sha256_end" "${GATES_END_DIGEST}" "sha256"
e2e_assert_digest_eq "checkout_gates_untouched" "${GATES_END_DIGEST}" "${GATES_START_DIGEST}" --gate "GATE-GAUNT-10"
