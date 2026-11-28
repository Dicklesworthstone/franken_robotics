#!/usr/bin/env bash
# e2e: bead=N00-05 milestone=M0 labels=delivery,e2e,m0,registry,solid,test seed=0 timeout_s=1200 needs=cpu plants=edit-round-3
#
# End-to-end verification of the specification provenance record and append-only
# review log (bead N00-05):
#   1. Run `cargo test -p frob-conformance --test review_log` on the subject tree
#      (the clean repo normally, or a self-contained scratch git repo initialized
#      from the review log files with an uncommitted edit to round 3's counts when
#      `e2e_plant "edit-round-3"` is active).
#   2. Verify `cargo xtask check-generated --generator provenance-review-log` passes.
#   3. In an isolated scratch git repo (works even on commit-pinned clean-overlay
#      archives that have no `.git` directory), commit the review log files as HEAD,
#      plant an uncommitted edit to round 3's counts in both `review_log.toml` and
#      `REVIEW_LOG.md` (preserving the 32+38+2+2+2=76 sum and MD sync so only the
#      git append-only check against HEAD can catch it), and assert that
#      `review_log_clean_tree` with `FROB_REVIEW_LOG_REQUIRE_GIT=1` refuses it with
#      `revlog.round-edited` naming `round:3`.
#
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (COMMON.md 9b).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

e2e_init "review_log" "N00-05" "$@"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] review_log.sh\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"

MANIFEST="${E2E_REPO_ROOT}/Cargo.toml"
TARGET_BASE="${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-review-log-${E2E_RUN_ID}"
# Share one isolated cargo target directory across all sequential steps in this
# script so xtask and conformance reuse compiled dependencies instead of building
# the workspace closure twice from scratch on a cold worker.
CARGO_DIR="${TARGET_BASE}/cargo"
mkdir -p "${CARGO_DIR}"

_combined_output() {
  if [ -n "${E2E_LAST_STDOUT:-}" ] && [ -f "${E2E_LAST_STDOUT}" ]; then
    cat "${E2E_LAST_STDOUT}"
  fi
  if [ -n "${E2E_LAST_STDERR:-}" ] && [ -f "${E2E_LAST_STDERR}" ]; then
    cat "${E2E_LAST_STDERR}"
  fi
}

# Build a self-contained scratch git repository containing the committed review
# log files as HEAD. Does not depend on `${E2E_REPO_ROOT}/.git`, so it works
# identically on commit-pinned clean-overlay archive checkouts.
_init_scratch_git_repo() {
  local label="$1"
  local dir="$2"
  mkdir -p "${dir}/docs/provenance"
  cp "${E2E_REPO_ROOT}/docs/provenance/review_log.toml" "${dir}/docs/provenance/review_log.toml"
  cp "${E2E_REPO_ROOT}/docs/provenance/REVIEW_LOG.md" "${dir}/docs/provenance/REVIEW_LOG.md"
  if [ -f "${E2E_REPO_ROOT}/.beads/issues.jsonl" ]; then
    mkdir -p "${dir}/.beads"
    cp "${E2E_REPO_ROOT}/.beads/issues.jsonl" "${dir}/.beads/issues.jsonl"
  fi

  e2e_cmd --name "git_init_${label}" -- \
    git --no-optional-locks -C "${dir}" init -q
  e2e_assert_eq "git_init_${label}_exit" "${E2E_LAST_EXIT}" "0"

  e2e_cmd --name "git_add_${label}" -- \
    git --no-optional-locks -C "${dir}" add docs/provenance/review_log.toml docs/provenance/REVIEW_LOG.md
  e2e_assert_eq "git_add_${label}_exit" "${E2E_LAST_EXIT}" "0"

  e2e_cmd --name "git_commit_${label}" -- \
    git --no-optional-locks -C "${dir}" \
      -c user.name="frob-e2e" \
      -c user.email="e2e@franken-robotics.local" \
      -c commit.gpgsign=false \
      commit -q -m "base review log"
  e2e_assert_eq "git_commit_${label}_exit" "${E2E_LAST_EXIT}" "0"
}

# Mutate round 3 counts (31->32, 39->38) in both review_log.toml and REVIEW_LOG.md
# so the arithmetic sum (76) and generated-markdown parity stay intact and ONLY
# the append-only git-base check against HEAD catches the edit.
_plant_round_3_edit() {
  local dir="$1"
  python3 - "${dir}/docs/provenance/review_log.toml" "${dir}/docs/provenance/REVIEW_LOG.md" <<'PY'
import sys
from pathlib import Path
old = "31 confirmed, 39 partially supported"
new = "32 confirmed, 38 partially supported"
for raw in sys.argv[1:]:
    p = Path(raw)
    txt = p.read_text(encoding="utf-8")
    if old not in txt:
        raise SystemExit(f"round 3 expected text not found in {p}")
    p.write_text(txt.replace(old, new, 1), encoding="utf-8")
PY
}

# ---------------------------------------------------------------------------
# Step 1: Run `cargo test -p frob-conformance --test review_log` on subject tree
# ---------------------------------------------------------------------------
e2e_step "clean_tree_review_log" "Run frob-conformance review_log unit and clean-tree suite"

SUBJECT_ROOT="${E2E_REPO_ROOT}"
REQUIRE_GIT="0"
if e2e_plant "edit-round-3"; then
  PLANT_SUBJECT_DIR="${E2E_WORK_DIR}/plant_subject_repo"
  _init_scratch_git_repo "plant_subject" "${PLANT_SUBJECT_DIR}"
  _plant_round_3_edit "${PLANT_SUBJECT_DIR}"
  SUBJECT_ROOT="${PLANT_SUBJECT_DIR}"
  REQUIRE_GIT="1"
fi

e2e_cmd --name "cargo_test_review_log_clean" --expect-exit "0,101" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
  "FROB_REVIEW_LOG_ROOT=${SUBJECT_ROOT}" \
  "FROB_REVIEW_LOG_REQUIRE_GIT=${REQUIRE_GIT}" \
  cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --test review_log
e2e_assert_eq "clean_review_log_exit:edit-round-3" "${E2E_LAST_EXIT}" "0"

# ---------------------------------------------------------------------------
# Step 2: Verify `cargo xtask check-generated --generator provenance-review-log`
# ---------------------------------------------------------------------------
e2e_step "xtask_check_generated_pair" "Verify xtask check-generated covers docs/provenance/REVIEW_LOG.md"

e2e_cmd --name "xtask_check_generated_review_log" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
  cargo run --manifest-path "${MANIFEST}" --offline -j 1 -p xtask -- \
    check-generated --root "${E2E_REPO_ROOT}" --generator provenance-review-log --json
e2e_assert_eq "xtask_check_generated_exit" "${E2E_LAST_EXIT}" "0"

# ---------------------------------------------------------------------------
# Step 3: Scratch git repo with planted uncommitted edit of round 3's counts
# ---------------------------------------------------------------------------
e2e_step "planted_edit_round_3" "Plant uncommitted edit of round 3 counts in scratch git repo (base=HEAD) and assert refusal"

SCRATCH_REPO="${E2E_WORK_DIR}/scratch_repo"
_init_scratch_git_repo "scratch" "${SCRATCH_REPO}"
_plant_round_3_edit "${SCRATCH_REPO}"

e2e_metric "planted_round_touched" "3" "round"

e2e_expect_caught "plant_edit_round_3_refusal" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
  "FROB_REVIEW_LOG_ROOT=${SCRATCH_REPO}" \
  "FROB_REVIEW_LOG_REQUIRE_GIT=1" \
  cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --test review_log -- \
    review_log_clean_tree --exact --nocapture

_caught="0"
if [ "${E2E_LAST_EXIT}" = "101" ] \
  && _combined_output | grep -F "revlog.round-edited" >/dev/null \
  && _combined_output | grep -F "round:3" >/dev/null; then
  _caught="1"
fi

e2e_assert_eq "planted_round_3_caught" "${_caught}" "1"
