#!/usr/bin/env bash
# e2e: bead=N22b-27 milestone=M3 labels=frob-shield,owner-decision,reflex gates= seed=0 timeout_s=1800 needs=cpu plants=missing-field,second-definition,late-record,unsigned-record
#
# The numbers a runtime shield is judged by (N22b-27, OPEN-SHIELD-2), as every reader gets them:
#   1. Record the commit and the compiler, build the `shield_levels` example, and print the entry of
#      this checkout. No crate or script may define the numbers a second time.
#   2. The arithmetic of the decision: 999 calibration episodes, 110 of 10,000 outside the margin,
#      and the bounds without any event.
#   3. The loader tests.
#   4. Four defects, each in a scratch root of its own, each of which must be refused.
# With `--plant <name>` step 4 expects that one defect to be accepted, so the script fails while the
# loader works.
#
# The numbers feed GATE-SHIELD-03 and GATE-SHIELD-04, but this script runs no gate episode, so it names no gate as measured.
#
# At M4 scripts/e2e/shield_runtime.sh (N22b-32) continues with the shield verbs that read this entry.
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (AGENTS.md Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

e2e_init "shield_levels" "N22b-27" "$@"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] shield_levels.sh: entry in force, arithmetic, loader tests, four refused defects\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "5"

ENTRY="registries/shield_levels.toml"
RECORD="docs/adr/ADR-OPEN-SHIELD-2.md"
REGISTER="registries/open.toml"
TARGET_BASE="${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-n22b-27-${E2E_RUN_ID}"
CARGO_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${TARGET_BASE}/conformance}"
LEVELS="${CARGO_DIR}/debug/examples/shield_levels"
mkdir -p "${CARGO_DIR}"

CARGO_ENV=(env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" "FROB_TEST_SEED=${E2E_SEED}")
CONFORMANCE=(--manifest-path "${E2E_REPO_ROOT}/Cargo.toml" --locked --offline -j 1 -p frob-conformance)

# ---------------------------------------------------------------------------
e2e_step "in_force" "Print the entry of this checkout and look for second definitions"
e2e_cmd --name "commit" -- git -C "${E2E_REPO_ROOT}" rev-parse HEAD
e2e_cmd --name "rustc" -- rustc -V
e2e_cmd --name "build_example" -- \
  "${CARGO_ENV[@]}" cargo build "${CONFORMANCE[@]}" --example shield_levels
e2e_assert_file "example_built" "${LEVELS}"

e2e_cmd --name "entry" -- "${LEVELS}" --json --lint --root "${E2E_REPO_ROOT}"
e2e_assert_eq "entry_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "alpha" "/alpha" "1/1000"
e2e_assert_json "violation_budget" "/violation_budget/default" "1/1000"
e2e_assert_json "confidence" "/confidence" "19/20"
# The entry and the register's row must agree on who decided. Nobody has, so the default is in force.
e2e_assert_json "source" "/source" "default: OPEN-SHIELD-2 undecided"
e2e_assert_json "register_row" "/question/status" "open"

# ---------------------------------------------------------------------------
e2e_step "arithmetic" "What the numbers ask of the calibration and the gates"
e2e_assert_json "calibration_episodes_min" "/arithmetic/calibration_episodes_min" "999"
e2e_assert_json "exceedances_allowed" "/arithmetic/exceedances_allowed_of_10000" "110"
e2e_assert_close "zero_violations_upper_at_5000" \
  "$(e2e_get "/arithmetic/zero_violations_upper_at_5000")" "0.000599" rel 0.005
e2e_assert_close "smallest_stated_bound_at_15000" \
  "$(e2e_get "/arithmetic/smallest_stated_bound_at_15000")" "0.000819" rel 0.005

# ---------------------------------------------------------------------------
e2e_step "loader_tests" "Run the loader's own tests"
e2e_cmd --name "loader_tests" -- \
  "${CARGO_ENV[@]}" cargo test "${CONFORMANCE[@]}" --test shield_levels
e2e_assert_eq "loader_tests_exit" "${E2E_LAST_EXIT}" "0"

# ---------------------------------------------------------------------------
e2e_step "defects" "Refuse a missing field, a second definition, a late record and an unsigned record"

# A root with this checkout's entry, register and records.
scratch_root() {
  local root="${E2E_WORK_DIR}/root_$1"
  mkdir -p "${root}/registries" "${root}/docs/adr" "${root}/scripts"
  cp "${E2E_REPO_ROOT}/registries/open.toml" "${E2E_REPO_ROOT}/registries/open.lock" \
     "${E2E_REPO_ROOT}/registries/subsystems.toml" "${E2E_REPO_ROOT}/${ENTRY}" "${root}/registries/"
  cp "${E2E_REPO_ROOT}/docs/adr/ADR-OPEN-SUITE-2.md" "${E2E_REPO_ROOT}/${RECORD}" "${root}/docs/adr/"
  printf '%s' "${root}"
}

# Entry and register row say that the record decided the question on the given day.
decide() {
  python3 -B - "$1" "$2" "${ENTRY}" "${REGISTER}" "${RECORD}" <<'PY'
import pathlib, sys

root, day, entry, register, record = sys.argv[1:]
root = pathlib.Path(root)


def edit(path, start, old, new):
    text = path.read_text(encoding="utf-8")
    at = text.index(old, text.index(start))
    path.write_text(text[:at] + new + text[at + len(old):], encoding="utf-8")


edit(root / entry, "schema =", 'source = "default"', f'source = "{record}"\ndecided_on = "{day}"')
row = 'id = "OPEN-SHIELD-2"'
edit(root / register, row, 'status = "open"', 'status = "decided"')
edit(root / register, row, 'adr = ""', f'adr = "{record}"')
PY
}

# refused <plant> <exit> <words in the refusal> <arguments...>: that exit and a refusal that says why.
refused() {
  local plant="$1" want="$2" words="$3" said="no"
  shift 3
  e2e_cmd --name "defect_${plant}" --expect-exit "0,3" -- "${LEVELS}" --root "${E2E_WORK_DIR}/root_${plant}" "$@"
  e2e_assert_eq "exit:${plant}" "${E2E_LAST_EXIT}" "${want}"
  if grep -qF -- "${words}" "${E2E_LAST_STDERR}"; then said="yes"; fi
  e2e_assert_eq "names_the_cause:${plant}" "${said}" "yes"
}

root="$(scratch_root missing-field)"
grep -v '^confidence = ' "${E2E_REPO_ROOT}/${ENTRY}" > "${root}/${ENTRY}"
want=3
if e2e_plant "missing-field"; then want=0; fi
refused "missing-field" "${want}" "\`confidence\`: is missing"

root="$(scratch_root second-definition)"
printf '%s=%s\n' "alpha" "0.001" > "${root}/scripts/gate.sh"
want=3
if e2e_plant "second-definition"; then want=0; fi
refused "second-definition" "${want}" "scripts/gate.sh:1: \`alpha\`" --lint

# Synthetic signature: it exists only in this scratch root.
root="$(scratch_root late-record)"
printf '# Synthetic test record\n\n- Signed by: Owner\n' > "${root}/${RECORD}"
decide "${root}" "2027-01-15"
e2e_cmd --name "decided_in_time" -- "${LEVELS}" --json --root "${root}" --first-episode "2027-01-16"
e2e_assert_json "decided_source" "/source" "decided on 2027-01-15: ${RECORD}"
want=3
if e2e_plant "late-record"; then want=0; fi
refused "late-record" "${want}" "a level is fixed before the data it judges" --first-episode "2027-01-14"

root="$(scratch_root unsigned-record)"
decide "${root}" "2027-01-15"
want=3
if e2e_plant "unsigned-record"; then want=0; fi
refused "unsigned-record" "${want}" "to be signed as the owner's decision"
