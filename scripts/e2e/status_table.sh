#!/usr/bin/env bash
# e2e: bead=BD-002 milestone=M0 labels=delivery,gate,m0,registry,solid,workspace gates=GATE-GAUNT-10 seed=0 timeout_s=600 needs=cpu plants=hand-edited-block,pass-without-measured,status-block-digest
#
# scripts/e2e/status_table.sh
# End-to-end verification of the README honest-status table generator (BD-002,
# GATE-GAUNT-10, INV-GAUNT-06). Copies the repository into a scratch workspace,
# plants the 5-row synthetic gate fixture (not-run, valid pass, pass with empty
# measured, killed, no-claim), verifies the empty-measured pass refusal, blesses
# the 4-row fixture, verifies the printed statuses and block digest, verifies
# clean check without FROB_BLESS, verifies hand-edit refusal naming the first
# differing line, and exercises N34p4-03 cargo xtask check-generated [--write]
# on the same fixtures.
#
# Bash 3.2 compatible; never deletes files or directories (COMMON.md 9b).

set -euo pipefail

# RCH sets these for remote commands, and the pinned Cargo test passes them through.
if [ "${RCH_CARGO_WRAPPER_BYPASS:-}" != "1" ] || [ "${RCH_CARGO_WRAPPER_ORIGIN:-}" != "rch" ]; then
  printf '%s\n' 'Run the pinned status-table lane with the sibling revisions bound in RCH.' \
    'rch exec --require-remote --base COMMIT --clean-overlay --no-overlay -- cargo test --offline -j 1 -p xtask --test e2e_status_table -- --ignored' >&2
  exit 2
fi

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

e2e_init "status_table" "BD-002" "$@"
e2e_gate "GATE-GAUNT-10"

REPO_COPY="${E2E_WORK_DIR}/repo_copy"
TARGET_DIR="$(mktemp -d "${RCH_TARGET_BASE:-${TMPDIR:-/tmp}}/frob-status-table-e2e.XXXXXXXX")"
mkdir -p "${REPO_COPY}"

# ---------------------------------------------------------------------------
# Step 1: Copy workspace into scratch directory (read-only on repo; no deletions)
# ---------------------------------------------------------------------------
e2e_step "copy_workspace" "Copy workspace skeleton, xtask, frob-core, README, and registries into scratch copy"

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
PY

e2e_assert_file "scratch_readme_exists" "${REPO_COPY}/README.md"
e2e_assert_file "scratch_gates_exists" "${REPO_COPY}/registries/gates.toml"

# ---------------------------------------------------------------------------
# Step 2: Plant 5-row synthetic fixture (includes invalid pass with empty measured)
# ---------------------------------------------------------------------------
e2e_step "planted_pass_empty_measured" "Verify FROB_BLESS=1 fails on pass row with empty measured value"

cat > "${REPO_COPY}/registries/gates.toml" <<'EOF'
schema = "frob.gates/1"

[[gate]]
id = "GATE-SYN-01-NOTRUN"
claim = "known-answer"
claim_id = "clm:syn-01"
section = "38.13"
threshold = "exact"
milestone = "M1"
tier = ["G1:host"]
controls = ["NC-0001"]

[[gate.part]]
milestone = "M1"
status = "not-run"
measured = ""
evidence = []
recorded = { date = "", session = "", implemented_by = "" }

[[gate]]
id = "GATE-SYN-02-PASS"
claim = "known-answer"
claim_id = "clm:syn-02"
section = "38.13"
threshold = "561 cells"
milestone = "M1"
tier = ["G1:host"]
controls = ["NC-0002"]

[[gate.part]]
milestone = "M1"
status = "pass"
measured = "561 of 561 cells"
evidence = ["seq:10"]
recorded = { date = "2026-11-24", session = "session:reviewer", implemented_by = "session:author" }

[[gate]]
id = "GATE-SYN-03-BADPASS"
claim = "known-answer"
claim_id = "clm:syn-03"
section = "38.13"
threshold = "exact"
milestone = "M1"
tier = ["G1:host"]
controls = ["NC-0003"]

[[gate.part]]
milestone = "M1"
status = "pass"
measured = ""
evidence = ["seq:11"]
recorded = { date = "2026-11-24", session = "session:reviewer", implemented_by = "session:author" }

[[gate]]
id = "GATE-SYN-04-KILLED"
claim = "parity"
claim_id = "clm:syn-04"
section = "38.13"
threshold = "parity"
milestone = "M1"
tier = ["G2:host"]
controls = ["NC-0004"]

[[gate.part]]
milestone = "M1"
status = "killed"
measured = ""
evidence = ["seq:12"]
recorded = { date = "2026-11-24", session = "session:reviewer", implemented_by = "session:author" }
kill_gate = "KILL-FSIM"
fallback = "pinned worker process"

[[gate]]
id = "GATE-SYN-05-NOCLAIM"
claim = "reality"
claim_id = "clm:syn-05"
section = "38.13"
threshold = "bench"
milestone = "M5"
tier = ["G1:host"]
controls = []

[[gate.part]]
milestone = "M5"
status = "no-claim"
measured = ""
evidence = []
recorded = { date = "2026-11-24", session = "session:reviewer", implemented_by = "" }
EOF

if e2e_plant "pass-without-measured"; then
  # Planted negative-control verification: invert expectation so --verify-plants confirms failure detection.
  e2e_cmd --name pass-without-measured --expect-exit "0" -- \
    env "FROB_STATUS_ROOT=${REPO_COPY}" FROB_BLESS=1 "CARGO_TARGET_DIR=${TARGET_DIR}" \
    cargo test --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" --offline -j 1 -p xtask --test status_table readme_block_is_current -- --exact
else
  e2e_expect_caught "pass_without_measured" --gate "GATE-GAUNT-10" -- \
    env "FROB_STATUS_ROOT=${REPO_COPY}" FROB_BLESS=1 "CARGO_TARGET_DIR=${TARGET_DIR}" \
    cargo test --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" --offline -j 1 -p xtask --test status_table readme_block_is_current -- --exact
  if grep -q "GATE-SYN-03-BADPASS" "${E2E_LAST_STDOUT}" "${E2E_LAST_STDERR}" 2>/dev/null; then
    e2e_assert_eq "empty_measured_names_row" "named" "named" --gate "GATE-GAUNT-10"
  else
    e2e_assert_eq "empty_measured_names_row" "missing" "named" --gate "GATE-GAUNT-10"
  fi
fi

# ---------------------------------------------------------------------------
# Step 3: Remove invalid row, bless README block, verify 4 statuses + digest
# ---------------------------------------------------------------------------
e2e_step "bless_valid_4row" "Bless 4-row fixture and assert open, pass, killed, no-claim statuses and digest"

cat > "${REPO_COPY}/registries/gates.toml" <<'EOF'
schema = "frob.gates/1"

[[gate]]
id = "GATE-SYN-01-NOTRUN"
claim = "known-answer"
claim_id = "clm:syn-01"
section = "38.13"
threshold = "exact"
milestone = "M1"
tier = ["G1:host"]
controls = ["NC-0001"]

[[gate.part]]
milestone = "M1"
status = "not-run"
measured = ""
evidence = []
recorded = { date = "", session = "", implemented_by = "" }

[[gate]]
id = "GATE-SYN-02-PASS"
claim = "known-answer"
claim_id = "clm:syn-02"
section = "38.13"
threshold = "561 cells"
milestone = "M1"
tier = ["G1:host"]
controls = ["NC-0002"]

[[gate.part]]
milestone = "M1"
status = "pass"
measured = "561 of 561 cells"
evidence = ["seq:10"]
recorded = { date = "2026-11-24", session = "session:reviewer", implemented_by = "session:author" }

[[gate]]
id = "GATE-SYN-04-KILLED"
claim = "parity"
claim_id = "clm:syn-04"
section = "38.13"
threshold = "parity"
milestone = "M1"
tier = ["G2:host"]
controls = ["NC-0004"]

[[gate.part]]
milestone = "M1"
status = "killed"
measured = ""
evidence = ["seq:12"]
recorded = { date = "2026-11-24", session = "session:reviewer", implemented_by = "session:author" }
kill_gate = "KILL-FSIM"
fallback = "pinned worker process"

[[gate]]
id = "GATE-SYN-05-NOCLAIM"
claim = "reality"
claim_id = "clm:syn-05"
section = "38.13"
threshold = "bench"
milestone = "M5"
tier = ["G1:host"]
controls = []

[[gate.part]]
milestone = "M5"
status = "no-claim"
measured = ""
evidence = []
recorded = { date = "2026-11-24", session = "session:reviewer", implemented_by = "" }
EOF

e2e_cmd --name bless_4row --expect-exit "0" -- \
  env "FROB_STATUS_ROOT=${REPO_COPY}" FROB_BLESS=1 "CARGO_TARGET_DIR=${TARGET_DIR}" \
  cargo test --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" --offline -j 1 -p xtask --test status_table readme_block_is_current -- --exact

BLOCK_FILE="${E2E_WORK_DIR}/blessed_block.md"
python3 - "${REPO_COPY}/README.md" "${BLOCK_FILE}" "${E2E_PLANT_FAILURE:-}" <<'PY'
import sys
txt = open(sys.argv[1], encoding="utf-8").read()
b = txt.index("<!-- status:begin -->\n") + len("<!-- status:begin -->\n")
e = txt.index("<!-- status:end -->")
block = txt[b:e]
if sys.argv[3] == "status-block-digest":
    block = block.replace("561 of 561 cells", "560 of 561 cells", 1)
open(sys.argv[2], "w", encoding="utf-8").write(block)
PY

BLOCK_SHA="$("${FROB_E2E_TOOL}" cmp sha256 "${BLOCK_FILE}")"
# Pinned from the four expected rows, N38b-20 7-column spacing, and exact counts.
e2e_assert_digest_eq "status-block-digest" "${BLOCK_SHA}" \
  "5645b313f6e499b8bc00191eeb556caa21a1a22aa4d95f37bae43892437614f4" --gate "GATE-GAUNT-10"

# ---------------------------------------------------------------------------
# Step 4: Verify clean check without FROB_BLESS (exit 0)
# ---------------------------------------------------------------------------
e2e_step "verify_clean_check" "Run readme_block_is_current without FROB_BLESS and assert exit 0"

e2e_cmd --name check_clean --expect-exit "0" -- \
  env "FROB_STATUS_ROOT=${REPO_COPY}" "CARGO_TARGET_DIR=${TARGET_DIR}" \
  cargo test --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" --offline -j 1 -p xtask --test status_table readme_block_is_current -- --exact

# ---------------------------------------------------------------------------
# Step 5: Negative control — hand-edit README block and assert diff names line
# ---------------------------------------------------------------------------
e2e_step "hand_edit_control" "Edit README status block by hand and verify non-zero exit naming first differing line"

python3 - "${REPO_COPY}/README.md" <<'PY'
import sys
p = sys.argv[1]
txt = open(p, encoding="utf-8").read()
assert "Summary: 4 gates" in txt
txt = txt.replace("Summary: 4 gates", "Summary: 999 gates", 1)
open(p, "w", encoding="utf-8").write(txt)
PY

if e2e_plant "hand-edited-block"; then
  e2e_cmd --name hand-edited-block --expect-exit "0" -- \
    env "FROB_STATUS_ROOT=${REPO_COPY}" "CARGO_TARGET_DIR=${TARGET_DIR}" \
    cargo test --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" --offline -j 1 -p xtask --test status_table readme_block_is_current -- --exact
else
  e2e_expect_caught "hand_edited_readme_block" --gate "GATE-GAUNT-10" -- \
    env "FROB_STATUS_ROOT=${REPO_COPY}" "CARGO_TARGET_DIR=${TARGET_DIR}" \
    cargo test --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" --offline -j 1 -p xtask --test status_table readme_block_is_current -- --exact
  if grep -q "first differing line: line " "${E2E_LAST_STDOUT}" "${E2E_LAST_STDERR}" 2>/dev/null; then
    e2e_assert_eq "hand_edit_names_diff_line" "named" "named" --gate "GATE-GAUNT-10"
  else
    e2e_assert_eq "hand_edit_names_diff_line" "missing" "named" --gate "GATE-GAUNT-10"
  fi
fi

# ---------------------------------------------------------------------------
# Step 6: N34p4-03 cargo xtask check-generated [--write] steps (GATE-GAUNT-10)
# ---------------------------------------------------------------------------
e2e_step "check_generated_invalid_5row" "Run check-generated --write on 5-row fixture with invalid empty-measured pass and assert exit 2 + gen.status-invalid"

cat > "${REPO_COPY}/registries/gates.toml" <<'EOF'
schema = "frob.gates/1"

[[gate]]
id = "GATE-SYN-01-NOTRUN"
claim = "known-answer"
claim_id = "clm:syn-01"
section = "38.13"
threshold = "exact"
milestone = "M1"
tier = ["G1:host"]
controls = ["NC-0001"]

[[gate.part]]
milestone = "M1"
status = "not-run"
measured = ""
evidence = []
recorded = { date = "", session = "", implemented_by = "" }

[[gate]]
id = "GATE-SYN-02-PASS"
claim = "known-answer"
claim_id = "clm:syn-02"
section = "38.13"
threshold = "561 cells"
milestone = "M1"
tier = ["G1:host"]
controls = ["NC-0002"]

[[gate.part]]
milestone = "M1"
status = "pass"
measured = "561 of 561 cells"
evidence = ["seq:10"]
recorded = { date = "2026-11-24", session = "session:reviewer", implemented_by = "session:author" }

[[gate]]
id = "GATE-SYN-03-BADPASS"
claim = "known-answer"
claim_id = "clm:syn-03"
section = "38.13"
threshold = "exact"
milestone = "M1"
tier = ["G1:host"]
controls = ["NC-0003"]

[[gate.part]]
milestone = "M1"
status = "pass"
measured = ""
evidence = ["seq:11"]
recorded = { date = "2026-11-24", session = "session:reviewer", implemented_by = "session:author" }

[[gate]]
id = "GATE-SYN-04-KILLED"
claim = "parity"
claim_id = "clm:syn-04"
section = "38.13"
threshold = "parity"
milestone = "M1"
tier = ["G2:host"]
controls = ["NC-0004"]

[[gate.part]]
milestone = "M1"
status = "killed"
measured = ""
evidence = ["seq:12"]
recorded = { date = "2026-11-24", session = "session:reviewer", implemented_by = "session:author" }
kill_gate = "KILL-FSIM"
fallback = "pinned worker process"

[[gate]]
id = "GATE-SYN-05-NOCLAIM"
claim = "reality"
claim_id = "clm:syn-05"
section = "38.13"
threshold = "bench"
milestone = "M5"
tier = ["G1:host"]
controls = []

[[gate.part]]
milestone = "M5"
status = "no-claim"
measured = ""
evidence = []
recorded = { date = "2026-11-24", session = "session:reviewer", implemented_by = "" }
EOF

e2e_cmd --name check_generated_write_5row_invalid --expect-exit "2" -- \
  env "CARGO_TARGET_DIR=${TARGET_DIR}" \
  cargo run --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" --offline -j 1 -p xtask -- check-generated --root "${REPO_COPY}" --json --write
e2e_assert_json "check_generated_5row_rule" "/findings/0/rule" "gen.status-invalid" --gate "GATE-GAUNT-10"

e2e_step "check_generated_valid_4row" "Remove invalid row, run check-generated --write then check-generated, assert exit 0"

mkdir -p "${REPO_COPY}/docs/delivery/logs"
cat > "${REPO_COPY}/docs/delivery/logs/BD-SYN-02.ndjson" <<'EOF'
{"claim_ids":["clm:syn-02"],"date":"2026-11-24","evidence":["seq:10"],"gate":"GATE-SYN-02-PASS","kind":"gate-record","part":"M1","receipt":"b3:0000000000000000000000000000000000000000000000000000000000000000","recorded_by":"session:reviewer","schema":"frob.beadlog/1","verdict":"pass"}
EOF

cat > "${REPO_COPY}/registries/gates.toml" <<'EOF'
schema = "frob.gates/1"

[[gate]]
id = "GATE-SYN-01-NOTRUN"
claim = "known-answer"
claim_id = "clm:syn-01"
section = "38.13"
threshold = "exact"
milestone = "M1"
tier = ["G1:host"]
controls = ["NC-0001"]

[[gate.part]]
milestone = "M1"
status = "not-run"
measured = ""
evidence = []
recorded = { date = "", session = "", implemented_by = "" }

[[gate]]
id = "GATE-SYN-02-PASS"
claim = "known-answer"
claim_id = "clm:syn-02"
section = "38.13"
threshold = "561 cells"
milestone = "M1"
tier = ["G1:host"]
controls = ["NC-0002"]

[[gate.part]]
milestone = "M1"
status = "pass"
measured = "561 of 561 cells"
evidence = ["seq:10"]
recorded = { date = "2026-11-24", session = "session:reviewer", implemented_by = "session:author" }

[[gate]]
id = "GATE-SYN-04-KILLED"
claim = "parity"
claim_id = "clm:syn-04"
section = "38.13"
threshold = "parity"
milestone = "M1"
tier = ["G2:host"]
controls = ["NC-0004"]

[[gate.part]]
milestone = "M1"
status = "killed"
measured = ""
evidence = ["seq:12"]
recorded = { date = "2026-11-24", session = "session:reviewer", implemented_by = "session:author" }
kill_gate = "KILL-FSIM"
fallback = "pinned worker process"

[[gate]]
id = "GATE-SYN-05-NOCLAIM"
claim = "reality"
claim_id = "clm:syn-05"
section = "38.13"
threshold = "bench"
milestone = "M5"
tier = ["G1:host"]
controls = []

[[gate.part]]
milestone = "M5"
status = "no-claim"
measured = ""
evidence = []
recorded = { date = "2026-11-24", session = "session:reviewer", implemented_by = "" }
EOF

e2e_cmd --name check_generated_write_4row --expect-exit "0" -- \
  env "CARGO_TARGET_DIR=${TARGET_DIR}" \
  cargo run --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" --offline -j 1 -p xtask -- check-generated --root "${REPO_COPY}" --json --write
e2e_assert_json "check_generated_write_ok" "/ok" "true" --gate "GATE-GAUNT-10"

e2e_cmd --name check_generated_verify_4row --expect-exit "0" -- \
  env "CARGO_TARGET_DIR=${TARGET_DIR}" \
  cargo run --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" --offline -j 1 -p xtask -- check-generated --root "${REPO_COPY}" --json
e2e_assert_json "check_generated_verify_ok" "/ok" "true" --gate "GATE-GAUNT-10"

e2e_step "check_generated_hand_edit" "Hand-edit README status block and assert check-generated exits 2 with gen.differs and line number"

EDIT_LINE="$(python3 - "${REPO_COPY}/README.md" <<'PY'
import sys
p = sys.argv[1]
txt = open(p, encoding="utf-8").read()
assert "Summary: 4 gates" in txt
line_no = next(i for i, l in enumerate(txt.splitlines(), 1) if "Summary: 4 gates" in l)
txt = txt.replace("Summary: 4 gates", "Summary: 999 gates", 1)
open(p, "w", encoding="utf-8").write(txt)
print(line_no)
PY
)"

e2e_cmd --name check_generated_hand_edit_fail --expect-exit "2" -- \
  env "CARGO_TARGET_DIR=${TARGET_DIR}" \
  cargo run --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" --offline -j 1 -p xtask -- check-generated --root "${REPO_COPY}" --json
e2e_assert_json "check_generated_hand_edit_rule" "/findings/0/rule" "gen.differs" --gate "GATE-GAUNT-10"
e2e_assert_json "check_generated_hand_edit_path" "/findings/0/path" "README.md" --gate "GATE-GAUNT-10"
e2e_assert_json "check_generated_hand_edit_line" "/findings/0/line" "${EDIT_LINE}" --gate "GATE-GAUNT-10"
