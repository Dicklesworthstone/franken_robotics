#!/usr/bin/env bash
# e2e: bead=N00-36 milestone=M0 labels=delivery,e2e,exit-review,gauntlet,m0,solid seed=0 timeout_s=1200 needs=cpu plants=unclassified-number-delta
#
# End-to-end verification of plan-delta tracking against integrated commits
# (bead N00-36, Appendix K.2):
#   1. Query git log for COMPREHENSIVE_PLAN_FOR_FRANKEN_ROBOTICS__ASTRA.md
#      (47e8e89..HEAD) and COMPREHENSIVE_PLAN_FOR_FRANKEN_ROBOTICS__NEON.md
#      (1f5703d..HEAD), verifying diff hunk counts match classified records in
#      docs/provenance/review_log.toml.
#   2. Run `cargo test -p frob-conformance --test review_log` (including the four
#      N00-36 delta-round tests) and `xtask check-generated --generator
#      provenance-review-log`.
#   3. Negative control in a self-contained scratch git repository: plant one
#      commit modifying a number in COMPREHENSIVE_PLAN_FOR_FRANKEN_ROBOTICS__NEON.md
#      and assert that the checker reports 1 commit, 1 hunk of kind
#      `correction-to-number`, and fails until the hunk is classified and recomputed.
#
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (COMMON.md 9b).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

e2e_init "plan_delta" "N00-36" "$@"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] plan_delta.sh\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"

MANIFEST="${E2E_REPO_ROOT}/Cargo.toml"
TARGET_BASE="${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-plan-delta-${E2E_RUN_ID}"
# A wrapper lane passes its shared target so the plain run and every plant run reuse one build.
CARGO_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${TARGET_BASE}/cargo}"
mkdir -p "${CARGO_DIR}"

ASTRA_DOC="COMPREHENSIVE_PLAN_FOR_FRANKEN_ROBOTICS__ASTRA.md"
NEON_DOC="COMPREHENSIVE_PLAN_FOR_FRANKEN_ROBOTICS__NEON.md"
ASTRA_BASE_REV="47e8e89"
NEON_BASE_REV="1f5703d"

_combined_output() {
  if [ -n "${E2E_LAST_STDOUT:-}" ] && [ -f "${E2E_LAST_STDOUT}" ]; then
    cat "${E2E_LAST_STDOUT}"
  fi
  if [ -n "${E2E_LAST_STDERR:-}" ] && [ -f "${E2E_LAST_STDERR}" ]; then
    cat "${E2E_LAST_STDERR}"
  fi
}

# Pure-stdlib Python verifier: queries git log & diff hunks for ASTRA and NEON
# over the configured base commits and verifies every diff hunk is classified
# (and any correction-to-number carries a recompute_record) in review_log.toml.
_write_delta_checker() {
  local script_path="$1"
  cat >"${script_path}" <<'PY'
import json
import re
import subprocess
import sys
from pathlib import Path

repo_root = Path(sys.argv[1])
astra_rev = sys.argv[2]
neon_rev = sys.argv[3]
review_log_path = repo_root / "docs" / "provenance" / "review_log.toml"

docs = [
    ("COMPREHENSIVE_PLAN_FOR_FRANKEN_ROBOTICS__ASTRA.md", astra_rev),
    ("COMPREHENSIVE_PLAN_FOR_FRANKEN_ROBOTICS__NEON.md", neon_rev),
]

def run_git(*args):
    return subprocess.run(
        ["git", "--no-optional-locks", "-C", str(repo_root), *args],
        capture_output=True,
        text=True,
    )

is_git = run_git("rev-parse", "--is-inside-work-tree").returncode == 0
results = []
total_commits = 0
total_hunks = 0
by_kind = {}
by_classification = {}
open_findings = 0

for doc, base in docs:
    if not is_git:
        results.append({
            "document": doc,
            "range": f"{base}..HEAD",
            "commits_found": 0,
            "hunks": 0,
            "git_skipped": True,
        })
        continue

    has_base = run_git("rev-parse", "--verify", "--quiet", base).returncode == 0
    if not has_base:
        print(f"ERROR: base commit {base} not found for {doc}", file=sys.stderr)
        sys.exit(2)

    log_proc = run_git("log", "--oneline", f"{base}..HEAD", "--", doc)
    if log_proc.returncode != 0:
        print(f"ERROR: git log failed for {doc}: {log_proc.stderr}", file=sys.stderr)
        sys.exit(2)
    commits = [line for line in log_proc.stdout.splitlines() if line.strip()]
    commit_count = len(commits)
    total_commits += commit_count

    hunk_count = 0
    detected_number_change = False
    if commit_count > 0:
        diff_proc = run_git("diff", "-U0", f"{base}..HEAD", "--", doc)
        if diff_proc.returncode != 0:
            print(f"ERROR: git diff failed for {doc}: {diff_proc.stderr}", file=sys.stderr)
            sys.exit(2)
        for line in diff_proc.stdout.splitlines():
            if line.startswith("@@ "):
                hunk_count += 1
            elif (line.startswith("+") or line.startswith("-")) and not line.startswith(("+++", "---")):
                if re.search(r"\b\d+(?:\.\d+)?\b", line):
                    detected_number_change = True

    total_hunks += hunk_count
    if hunk_count > 0:
        kind = "correction-to-number" if detected_number_change else "correction-to-statement"
        by_kind[kind] = by_kind.get(kind, 0) + hunk_count

    results.append({
        "document": doc,
        "range": f"{base}..HEAD",
        "commits_found": commit_count,
        "hunks": hunk_count,
    })

# Count classified findings recorded in the latest [[delta_round]] of review_log.toml.
classified_count = 0
recomputed_number_count = 0
if review_log_path.is_file():
    txt = review_log_path.read_text(encoding="utf-8")
    delta_blocks = txt.split("[[delta_round]]")
    if len(delta_blocks) > 1:
        last_block = delta_blocks[-1]
        m = re.search(r"hunks_total\s*=\s*(\d+)", last_block)
        if m:
            classified_count = int(m.group(1))
        recomputed_number_count = len(re.findall(r"recompute_record\s*=\s*\"[^\"]+\"", last_block))

if total_hunks != classified_count:
    open_findings = abs(total_hunks - classified_count)

number_hunks = by_kind.get("correction-to-number", 0)
recompute_missing = max(0, number_hunks - recomputed_number_count)

report = {
    "documents": results,
    "commits_found": total_commits,
    "hunks": total_hunks,
    "classified_hunks": classified_count,
    "by_kind": by_kind,
    "by_classification": by_classification,
    "open_findings": open_findings,
    "recompute_missing": recompute_missing,
}
print(json.dumps(report, sort_keys=True))

if total_hunks != classified_count:
    print(
        f"FAIL: unclassified diff hunks (commits={total_commits}, hunks={total_hunks}, "
        f"classified={classified_count}, kinds={by_kind})",
        file=sys.stderr,
    )
    sys.exit(1)

if recompute_missing > 0:
    print(
        f"FAIL: correction-to-number hunk(s) lack recompute_record "
        f"(kind=correction-to-number, missing={recompute_missing})",
        file=sys.stderr,
    )
    sys.exit(1)
PY
}

_init_planted_delta_repo() {
  local label="$1"
  local dir="$2"
  mkdir -p "${dir}/docs/provenance"
  cp "${E2E_REPO_ROOT}/docs/provenance/review_log.toml" "${dir}/docs/provenance/review_log.toml"
  cp "${E2E_REPO_ROOT}/docs/provenance/REVIEW_LOG.md" "${dir}/docs/provenance/REVIEW_LOG.md"
  printf '# ASTRA plan snapshot\n\nTolerance: 1.0e-6\n' >"${dir}/${ASTRA_DOC}"
  printf '# NEON plan snapshot\n\nKnown-answer threshold: 42.0\n' >"${dir}/${NEON_DOC}"

  e2e_cmd --name "git_init_${label}" -- \
    git --no-optional-locks -C "${dir}" init -q
  e2e_assert_eq "git_init_${label}_exit" "${E2E_LAST_EXIT}" "0"

  e2e_cmd --name "git_add_base_${label}" -- \
    git --no-optional-locks -C "${dir}" add \
      "${ASTRA_DOC}" "${NEON_DOC}" \
      docs/provenance/review_log.toml docs/provenance/REVIEW_LOG.md
  e2e_assert_eq "git_add_base_${label}_exit" "${E2E_LAST_EXIT}" "0"

  e2e_cmd --name "git_commit_base_${label}" -- \
    git --no-optional-locks -C "${dir}" \
      -c user.name="frob-e2e" \
      -c user.email="e2e@franken-robotics.local" \
      -c commit.gpgsign=false \
      commit -q -m "base integrated plan snapshots"
  e2e_assert_eq "git_commit_base_${label}_exit" "${E2E_LAST_EXIT}" "0"

  # Plant one commit modifying a number in NEON without classifying or recomputing.
  printf '# NEON plan snapshot\n\nKnown-answer threshold: 43.5\n' >"${dir}/${NEON_DOC}"
  e2e_cmd --name "git_commit_plant_${label}" -- \
    git --no-optional-locks -C "${dir}" \
      -c user.name="frob-e2e" \
      -c user.email="e2e@franken-robotics.local" \
      -c commit.gpgsign=false \
      commit -q -am "plant numeric change in NEON plan doc"
  e2e_assert_eq "git_commit_plant_${label}_exit" "${E2E_LAST_EXIT}" "0"
}

CHECKER_PY="${E2E_WORK_DIR}/check_plan_delta.py"
_write_delta_checker "${CHECKER_PY}"

# ---------------------------------------------------------------------------
# Step 1: Run git-log plan-delta range check on subject repository
# ---------------------------------------------------------------------------
e2e_step "plan_delta_range_check" "Check ASTRA (47e8e89..HEAD) and NEON (1f5703d..HEAD) git ranges"

SUBJECT_DIR="${E2E_REPO_ROOT}"
SUBJECT_ASTRA_REV="${ASTRA_BASE_REV}"
SUBJECT_NEON_REV="${NEON_BASE_REV}"
if e2e_plant "unclassified-number-delta"; then
  PLANT_SUBJECT="${E2E_WORK_DIR}/plant_subject_repo"
  _init_planted_delta_repo "plant_subject" "${PLANT_SUBJECT}"
  BASE_SHA="$(git --no-optional-locks -C "${PLANT_SUBJECT}" rev-parse HEAD~1)"
  SUBJECT_DIR="${PLANT_SUBJECT}"
  SUBJECT_ASTRA_REV="${BASE_SHA}"
  SUBJECT_NEON_REV="${BASE_SHA}"
fi

e2e_cmd --name "check_plan_delta_subject" --expect-exit "0,1" -- \
  python3 "${CHECKER_PY}" "${SUBJECT_DIR}" "${SUBJECT_ASTRA_REV}" "${SUBJECT_NEON_REV}"
e2e_assert_eq "plan_delta_subject_exit:unclassified-number-delta" "${E2E_LAST_EXIT}" "0"

_metrics="$(python3 - "${E2E_LAST_STDOUT}" <<'PY'
import json, sys
from pathlib import Path
d = json.loads(Path(sys.argv[1]).read_text(encoding="utf-8"))
astra = next((x["commits_found"] for x in d["documents"] if "ASTRA" in x["document"]), 0)
neon = next((x["commits_found"] for x in d["documents"] if "NEON" in x["document"]), 0)
print(f"{astra} {neon} {d['hunks']} {d['open_findings']}")
PY
)"
read -r _astra_c _neon_c _hunks_c _open_c <<EOF
${_metrics}
EOF
e2e_metric "astra_commits_found" "${_astra_c}" "commits"
e2e_metric "neon_commits_found" "${_neon_c}" "commits"
e2e_metric "plan_delta_hunks" "${_hunks_c}" "hunks"
e2e_metric "plan_delta_open_findings" "${_open_c}" "findings"

# ---------------------------------------------------------------------------
# Step 2: Run review_log unit tests and xtask check-generated pair check
# ---------------------------------------------------------------------------
e2e_step "review_log_unit_and_generated" "Run frob-conformance review_log tests and provenance-review-log generator"

e2e_cmd --name "cargo_test_review_log_n00_36" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
  cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --test review_log
e2e_assert_eq "review_log_tests_exit" "${E2E_LAST_EXIT}" "0"

e2e_cmd --name "xtask_check_generated_provenance" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
  cargo run --manifest-path "${MANIFEST}" --offline -j 1 -p xtask -- \
    check-generated --root "${E2E_REPO_ROOT}" --generator provenance-review-log --json
e2e_assert_eq "xtask_check_generated_exit" "${E2E_LAST_EXIT}" "0"

# ---------------------------------------------------------------------------
# Step 3: Negative control — scratch repo with planted numeric change in NEON
# ---------------------------------------------------------------------------
e2e_step "planted_number_delta_control" "Plant one numeric change in NEON plan doc in scratch git repo and assert refusal"

SCRATCH_REPO="${E2E_WORK_DIR}/scratch_plan_delta"
_init_planted_delta_repo "scratch" "${SCRATCH_REPO}"
SCRATCH_BASE="$(git --no-optional-locks -C "${SCRATCH_REPO}" rev-parse HEAD~1)"

e2e_expect_caught "plant_unclassified_number_delta" -- \
  python3 "${CHECKER_PY}" "${SCRATCH_REPO}" "${SCRATCH_BASE}" "${SCRATCH_BASE}"

_caught="0"
if [ "${E2E_LAST_EXIT}" = "1" ] \
  && _combined_output | grep -F '"commits_found": 1' >/dev/null \
  && _combined_output | grep -F '"hunks": 1' >/dev/null \
  && _combined_output | grep -F '"correction-to-number": 1' >/dev/null; then
  _caught="1"
fi

e2e_assert_eq "planted_number_delta_caught" "${_caught}" "1"
