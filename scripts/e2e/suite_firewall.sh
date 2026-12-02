#!/usr/bin/env bash
# e2e: bead=N33b-01 milestone=M0 labels=m0,registry,solid,suite,workspace,xtask seed=0 timeout_s=600 needs=cpu plants=m1-fourth-required,missing-optional-at,parenthesized-required,missing-admission-gate
#
# scripts/e2e/suite_firewall.sh
# End-to-end verification of the dependency firewall as data (bead N33b-01, §33.7).
# Step `data` runs `cargo xtask check-stack --report firewall --milestone M0`,
# runs the `frob-conformance` firewall consistency test suite, and verifies
# planted inconsistencies on isolated scratch copies of `franken-stack.lock` and
# `registries/gates.toml`. N33b-02 adds step `m1_isolation`.
#
# Bash 3.2 compatible; never deletes files or directories (COMMON.md 9b).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

e2e_init "suite_firewall" "N33b-01" "$@"

TARGET_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${CARGO_TARGET_DIR:-${RCH_TARGET_BASE:-${TMPDIR:-/tmp}}/frob-suite-firewall-e2e}}"
XTASK_BIN="${FROB_XTASK_BIN:-${TARGET_DIR}/debug/xtask}"

e2e_step "data" "Verify dependency firewall report at M0, conformance tests, and planted inconsistencies"

if [ ! -x "${XTASK_BIN}" ]; then
  e2e_cmd --name build_xtask --expect-exit "0" -- \
    env "CARGO_TARGET_DIR=${TARGET_DIR}" \
    cargo build --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" --offline -j 1 -p xtask --bin xtask
fi
e2e_assert_file "xtask_bin_exists" "${XTASK_BIN}"

# 1. Run check-stack --report firewall --milestone M0 on the real tree.
e2e_cmd --name firewall_report_m0 --expect-exit "0" -- \
  "${XTASK_BIN}" check-stack --root "${E2E_REPO_ROOT}" --report firewall --milestone M0 --json
e2e_assert_json "firewall_m0_ok" "/ok" "true"
e2e_assert_json "firewall_m0_schema" "/facts/schema" "frob.check-stack.firewall/1"
e2e_assert_json "firewall_m0_milestone" "/facts/milestone" "M0"

REQ_ADMITTED="$(e2e_get "/facts/required_admitted_count")"
REQ_FALLBACK="$(e2e_get "/facts/required_fallback_adopted_count")"
REQ_MISSING="$(e2e_get "/facts/required_missing_count")"
OPT_ADMITTED="$(e2e_get "/facts/optional_admitted_count")"
LOCK_DIGEST="$(e2e_get "/facts/stack_lock_digest")"

e2e_metric "required_admitted" "${REQ_ADMITTED}" "foundations" ">=" "0"
e2e_metric "required_fallback_adopted" "${REQ_FALLBACK}" "foundations" ">=" "0"
e2e_metric "required_missing" "${REQ_MISSING}" "foundations" ">=" "0"
e2e_metric "optional_admitted" "${OPT_ADMITTED}" "foundations" ">=" "0"
e2e_assert_eq "stack_lock_digest_len" "${#LOCK_DIGEST}" "64"

# 2. Run frob-conformance firewall consistency suite (all 10 named tests).
if [ -n "${FROB_FIREWALL_TEST_BIN:-}" ] && [ -x "${FROB_FIREWALL_TEST_BIN}" ]; then
  e2e_cmd --name conformance_firewall_tests --expect-exit "0" -- \
    env "FROB_XTASK_BIN=${XTASK_BIN}" \
    "${FROB_FIREWALL_TEST_BIN}" --test-threads=1
else
  e2e_cmd --name conformance_firewall_tests --expect-exit "0" -- \
    env "CARGO_TARGET_DIR=${TARGET_DIR}" "FROB_XTASK_BIN=${XTASK_BIN}" \
    cargo test --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" --offline -j 1 -p frob-conformance --test firewall -- --test-threads=1
fi

# 3. Planted inconsistencies on scratch copies (4 negative controls).
make_scratch() {
  local tag="$1"
  local dir="${E2E_WORK_DIR}/scratch_${tag}"
  mkdir -p "${dir}/registries"
  cp "${E2E_REPO_ROOT}/franken-stack.lock" "${dir}/franken-stack.lock"
  cp "${E2E_REPO_ROOT}/registries/gates.toml" "${dir}/registries/gates.toml"
  printf '%s' "${dir}"
}

PLANTED_CAUGHT=0

# Plant A: 4th foundation added to M1 required_at (FD-FT).
SCRATCH_M1="$(make_scratch "m1_fourth")"
python3 - "${SCRATCH_M1}/franken-stack.lock" <<'PY'
import sys
p = sys.argv[1]
txt = open(p, encoding="utf-8").read()
assert 'id = "FD-FT"' in txt
old = 'required_at = ["M2", "M4"]'
new = 'required_at = ["M1", "M2", "M4"]'
assert old in txt
open(p, "w", encoding="utf-8").write(txt.replace(old, new, 1))
PY

if e2e_plant "m1-fourth-required"; then
  e2e_cmd --name m1-fourth-required --expect-exit "0" -- \
    "${XTASK_BIN}" check-stack --root "${SCRATCH_M1}" --report firewall --milestone M1 --json
else
  e2e_cmd --name plant_m1_fourth --expect-exit "2" -- \
    "${XTASK_BIN}" check-stack --root "${SCRATCH_M1}" --report firewall --milestone M1 --json
  e2e_assert_json "plant_m1_fourth_rule" "/findings/0/rule" "stack.firewall"
  e2e_assert_json "plant_m1_fourth_subject" "/findings/0/subject" "M1"
  PLANTED_CAUGHT=$((PLANTED_CAUGHT + 1))
fi

# Plant B: missing optional_at on FD-CUDA.
SCRATCH_OPT="$(make_scratch "missing_opt")"
python3 - "${SCRATCH_OPT}/franken-stack.lock" <<'PY'
import sys
p = sys.argv[1]
txt = open(p, encoding="utf-8").read()
idx = txt.index('id = "FD-CUDA"')
end = txt.index('\n[[foundation]]', idx)
blk = txt[idx:end].replace('optional_at = []\n', '', 1)
assert blk != txt[idx:end]
open(p, "w", encoding="utf-8").write(txt[:idx] + blk + txt[end:])
PY

if e2e_plant "missing-optional-at"; then
  e2e_cmd --name missing-optional-at --expect-exit "0" -- \
    "${XTASK_BIN}" check-stack --root "${SCRATCH_OPT}" --report firewall --milestone M0 --json
else
  e2e_cmd --name plant_missing_opt --expect-exit "2" -- \
    "${XTASK_BIN}" check-stack --root "${SCRATCH_OPT}" --report firewall --milestone M0 --json
  e2e_assert_json "plant_missing_opt_rule" "/findings/0/rule" "stack.lock-schema"
  e2e_assert_json "plant_missing_opt_subject" "/findings/0/subject" "FD-CUDA"
  PLANTED_CAUGHT=$((PLANTED_CAUGHT + 1))
fi

# Plant C: parenthesized foundation marked required (FD-FTUI at M3).
SCRATCH_PAREN="$(make_scratch "parenthesized")"
python3 - "${SCRATCH_PAREN}/franken-stack.lock" <<'PY'
import sys
p = sys.argv[1]
txt = open(p, encoding="utf-8").read()
idx = txt.index('id = "FD-FTUI"')
end = txt.index('\n[[foundation]]', idx)
blk = txt[idx:end].replace('required_at = []\noptional_at = ["M3"]', 'required_at = ["M3"]\noptional_at = []', 1)
assert blk != txt[idx:end]
open(p, "w", encoding="utf-8").write(txt[:idx] + blk + txt[end:])
PY

if e2e_plant "parenthesized-required"; then
  e2e_cmd --name parenthesized-required --expect-exit "0" -- \
    "${XTASK_BIN}" check-stack --root "${SCRATCH_PAREN}" --report firewall --milestone M3 --json
else
  e2e_cmd --name plant_parenthesized --expect-exit "2" -- \
    "${XTASK_BIN}" check-stack --root "${SCRATCH_PAREN}" --report firewall --milestone M3 --json
  e2e_assert_json "plant_parenthesized_rule" "/findings/0/rule" "stack.firewall"
  e2e_assert_json "plant_parenthesized_subject" "/findings/0/subject" "FD-FTUI"
  PLANTED_CAUGHT=$((PLANTED_CAUGHT + 1))
fi

# Plant D: required foundation naming an admission gate absent from registries/gates.toml.
SCRATCH_GATE="$(make_scratch "missing_gate")"
python3 - "${SCRATCH_GATE}/registries/gates.toml" <<'PY'
import sys
p = sys.argv[1]
txt = open(p, encoding="utf-8").read()
assert 'id = "INT-CUDA-01"' in txt
open(p, "w", encoding="utf-8").write(txt.replace('id = "INT-CUDA-01"', 'id = "INT-CUDA-99"', 1))
PY

if e2e_plant "missing-admission-gate"; then
  e2e_cmd --name missing-admission-gate --expect-exit "0" -- \
    "${XTASK_BIN}" check-stack --root "${SCRATCH_GATE}" --report firewall --milestone M0 --json
else
  e2e_cmd --name plant_missing_gate --expect-exit "2" -- \
    "${XTASK_BIN}" check-stack --root "${SCRATCH_GATE}" --report firewall --milestone M0 --json
  e2e_assert_json "plant_missing_gate_rule" "/findings/0/rule" "stack.firewall"
  e2e_assert_json "plant_missing_gate_subject" "/findings/0/subject" "FD-CUDA"
  PLANTED_CAUGHT=$((PLANTED_CAUGHT + 1))
fi

e2e_metric "planted_caught" "${PLANTED_CAUGHT}" "plants" ">=" "0"
