#!/usr/bin/env bash
# e2e: bead=N00-03 milestone=M0 labels=e2e,frob-conformance,gauntlet,m0,registry,solid,test seed=0 timeout_s=1200 needs=cpu plants=removed-gate,redefined-refusal,reused-ka,unmapped-crate,unresolved-citation
#
# End-to-end verification of stable identifiers, subsystem crate map, append-only
# tombstone lint, and citation resolution (bead N00-03, §0.3, §0.5, INV-GAUNT-07):
#   1. Run `cargo test -p frob-conformance --test identifiers` on the clean tree (or
#      on a self-contained scratch git repo carrying the active `e2e_plant` commit).
#   2. In self-contained scratch git repos (works identically on commit-pinned
#      clean-overlay archives without `.git`), apply all five planted defects as
#      commits (`removed-gate`, `redefined-refusal`, `reused-ka`, `unmapped-crate`,
#      `unresolved-citation`), run `clean_tree_identifiers_lint`, and assert each
#      expected error class (`removed`, `redefined`, `reused`, `crate-unmapped`,
#      `unresolved-citation`) with commit SHA, identifier, and 5/5 summary tally.
#
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (COMMON.md 9b).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

e2e_init "identifiers" "N00-03" "$@"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] identifiers.sh\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"

MANIFEST="${E2E_REPO_ROOT}/Cargo.toml"
TARGET_BASE="${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-n00-03-${E2E_RUN_ID}"
CARGO_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${TARGET_BASE}/cargo}"
mkdir -p "${CARGO_DIR}"

_combined_output() {
  if [ -n "${E2E_LAST_STDOUT:-}" ] && [ -f "${E2E_LAST_STDOUT}" ]; then
    cat "${E2E_LAST_STDOUT}"
  fi
  if [ -n "${E2E_LAST_STDERR:-}" ] && [ -f "${E2E_LAST_STDERR}" ]; then
    cat "${E2E_LAST_STDERR}"
  fi
}

# Build a self-contained scratch git repository containing all checked registries,
# minimal workspace manifests matching real crates, and a clean doc citing only
# registered identifiers. Works with or without `${E2E_REPO_ROOT}/.git`.
_init_scratch_repo() {
  local label="$1"
  local dir="$2"
  mkdir -p "${dir}/registries" "${dir}/crates/frob-conformance/registry" "${dir}/docs"

  cp "${E2E_REPO_ROOT}/Cargo.toml" "${dir}/Cargo.toml"
  cp "${E2E_REPO_ROOT}/franken-stack.lock" "${dir}/franken-stack.lock"
  cp "${E2E_REPO_ROOT}/registries/identifiers.toml" "${dir}/registries/identifiers.toml"
  cp "${E2E_REPO_ROOT}/registries/subsystems.toml" "${dir}/registries/subsystems.toml"
  cp "${E2E_REPO_ROOT}/registries/gates.toml" "${dir}/registries/gates.toml"
  cp "${E2E_REPO_ROOT}/registries/formats.toml" "${dir}/registries/formats.toml"
  cp "${E2E_REPO_ROOT}/registries/verbs.toml" "${dir}/registries/verbs.toml"
  cp "${E2E_REPO_ROOT}/crates/frob-conformance/registry/controls.toml" \
    "${dir}/crates/frob-conformance/registry/controls.toml"
  cp "${E2E_REPO_ROOT}/crates/frob-conformance/registry/counterexamples.toml" \
    "${dir}/crates/frob-conformance/registry/counterexamples.toml"

  # The refusal table holds every registered code and every code that the gates cite ahead of its
  # registration, without cross-references to M1+: FROB_IDS_STRICT_CITATIONS=1 then passes on the
  # base snapshot, and only a planted citation fails.
  python3 - "${E2E_REPO_ROOT}/registries/refusals.toml" "${dir}/registries/refusals.toml" \
    "${dir}/registries/gates.toml" <<'PY'
import re
import sys
import tomllib

with open(sys.argv[1], "rb") as f:
    codes = [row["code"] for row in tomllib.load(f)["refusal"]]
with open(sys.argv[3], encoding="utf-8") as f:
    codes += sorted(set(re.findall(r"FROB-REF-[0-9]{3}", f.read())) - set(codes))
with open(sys.argv[2], "x", encoding="utf-8") as out:
    out.write('# synthetic\nschema = "frob.refusals/1"\n')
    for code in codes:
        out.write(f"""
[[refusal]]
code = "{code}"
meaning = "scratch row of a registered code"
defined_in = "§35.11"
exit = 3
retry = "after-change"
repairs = ["none, a scratch row"]
raised_by = ["BD-005"]
related = []
""")
PY

  # Copy member Cargo.toml manifests so workspace crate-map check inspects the real crate set.
  local cr_dir cr_name
  for cr_dir in "${E2E_REPO_ROOT}"/crates/*; do
    if [ -f "${cr_dir}/Cargo.toml" ]; then
      cr_name="$(basename "${cr_dir}")"
      mkdir -p "${dir}/crates/${cr_name}"
      cp "${cr_dir}/Cargo.toml" "${dir}/crates/${cr_name}/Cargo.toml"
    fi
  done

  # Seed one tombstoned KA in base commit (KA-009 retired -> KA-010) and a clean doc.
  cat > "${dir}/crates/frob-conformance/registry/known_answers.toml" <<'EOF'
# synthetic
schema = "frob.gauntlet.known-answers/1"

[[known_answer]]
id = "KA-010"
case = "baseline synthetic known answer"
truth = "1.0"
EOF

  cat >> "${dir}/registries/identifiers.toml" <<'EOF'

[[tombstone]]
id = "KA-009"
retired = "2026-11-28"
reason = "retired synthetic known answer for reuse control"
replaced_by = "KA-010"
EOF

  cat > "${dir}/docs/clean_refs.md" <<'EOF'
# Clean identifier citations
Verified gate: GATE-GAUNT-01
Verified format: FMT-FBOT
Verified known answer: KA-010
EOF

  e2e_cmd --name "git_init_${label}" -- \
    git --no-optional-locks -C "${dir}" init -q
  e2e_assert_eq "git_init_${label}_exit" "${E2E_LAST_EXIT}" "0"

  e2e_cmd --name "git_add_${label}" -- \
    git --no-optional-locks -C "${dir}" add .
  e2e_assert_eq "git_add_${label}_exit" "${E2E_LAST_EXIT}" "0"

  e2e_cmd --name "git_commit_base_${label}" -- \
    git --no-optional-locks -C "${dir}" \
      -c user.name="frob-e2e" \
      -c user.email="e2e@franken-robotics.local" \
      -c commit.gpgsign=false \
      commit -q -m "base identifiers snapshot"
  e2e_assert_eq "git_commit_base_${label}_exit" "${E2E_LAST_EXIT}" "0"
}

_commit_plant() {
  local label="$1"
  local dir="$2"
  local kind="$3"

  python3 - "${dir}" "${kind}" <<'PY'
import sys
from pathlib import Path

root = Path(sys.argv[1])
kind = sys.argv[2]

if kind == "removed-gate":
    p = root / "registries/gates.toml"
    raw = p.read_text(encoding="utf-8")
    marker = "\n[[gate]]\n"
    parts = raw.split(marker)
    kept = [parts[0]]
    removed = False
    for blk in parts[1:]:
        if 'id = "GATE-GAUNT-05"' in blk:
            removed = True
            continue
        kept.append(blk)
    if not removed:
        raise SystemExit("GATE-GAUNT-05 block not found")
    p.write_text(marker.join(kept), encoding="utf-8")
elif kind == "redefined-refusal":
    p = root / "registries/refusals.toml"
    raw = p.read_text(encoding="utf-8")
    marker = "\n[[refusal]]\n"
    parts = raw.split(marker)
    changed = False
    for idx in range(1, len(parts)):
        if 'code = "FROB-REF-247"' in parts[idx]:
            lines = parts[idx].splitlines()
            for j, ln in enumerate(lines):
                if ln.startswith("meaning = "):
                    lines[j] = 'meaning = "Planted silent redefinition without amendment"'
                    changed = True
                    break
            parts[idx] = "\n".join(lines)
            break
    if not changed:
        raise SystemExit("FROB-REF-247 meaning not found")
    p.write_text(marker.join(parts), encoding="utf-8")
elif kind == "reused-ka":
    p = root / "crates/frob-conformance/registry/known_answers.toml"
    raw = p.read_text(encoding="utf-8")
    raw += '\n[[known_answer]]\nid = "KA-009"\ncase = "reintroduced tombstoned id"\ntruth = "0.0"\n'
    p.write_text(raw, encoding="utf-8")
elif kind == "unmapped-crate":
    cr = root / "crates/frob-unmapped-plant"
    cr.mkdir(parents=True, exist_ok=True)
    (cr / "Cargo.toml").write_text(
        '[package]\nname = "frob-unmapped-plant"\nversion = "0.0.1"\n',
        encoding="utf-8",
    )
elif kind == "unresolved-citation":
    p = root / "docs/planted_citation.md"
    p.write_text(
        "# Planted citation\nValid: GATE-GAUNT-01\nBad: GATE-SPARK-99\n",
        encoding="utf-8",
    )
else:
    raise SystemExit(f"unknown plant kind: {kind}")
PY

  e2e_cmd --name "git_add_plant_${label}" -- \
    git --no-optional-locks -C "${dir}" add .
  e2e_assert_eq "git_add_plant_${label}_exit" "${E2E_LAST_EXIT}" "0"

  e2e_cmd --name "git_commit_plant_${label}" -- \
    git --no-optional-locks -C "${dir}" \
      -c user.name="frob-e2e" \
      -c user.email="e2e@franken-robotics.local" \
      -c commit.gpgsign=false \
      commit -q -m "plant ${kind}"
  e2e_assert_eq "git_commit_plant_${label}_exit" "${E2E_LAST_EXIT}" "0"
}

# ---------------------------------------------------------------------------
# Step 1: Run `cargo test -p frob-conformance --test identifiers` on subject
# ---------------------------------------------------------------------------
e2e_step "identifiers_unit_and_clean" "Run frob-conformance identifiers unit and clean-tree suite"

ACTIVE_PLANT=""
if e2e_plant "removed-gate"; then
  ACTIVE_PLANT="removed-gate"
elif e2e_plant "redefined-refusal"; then
  ACTIVE_PLANT="redefined-refusal"
elif e2e_plant "reused-ka"; then
  ACTIVE_PLANT="reused-ka"
elif e2e_plant "unmapped-crate"; then
  ACTIVE_PLANT="unmapped-crate"
elif e2e_plant "unresolved-citation"; then
  ACTIVE_PLANT="unresolved-citation"
fi

if [ -n "${ACTIVE_PLANT}" ]; then
  PLANT_SUBJ="${E2E_WORK_DIR}/subject_${ACTIVE_PLANT}"
  _init_scratch_repo "subj_${ACTIVE_PLANT}" "${PLANT_SUBJ}"
  _commit_plant "subj_${ACTIVE_PLANT}" "${PLANT_SUBJ}" "${ACTIVE_PLANT}"
  e2e_cmd --name "cargo_test_identifiers_subject" --expect-exit "0,101" -- \
    env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
    "FROB_IDS_ROOT=${PLANT_SUBJ}" "FROB_IDS_REQUIRE_GIT=1" "FROB_IDS_STRICT_CITATIONS=1" \
    cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --test identifiers
  e2e_assert_eq "identifiers_subject_exit:${ACTIVE_PLANT}" "${E2E_LAST_EXIT}" "0"
else
  e2e_cmd --name "cargo_test_identifiers_clean" -- \
    env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
    cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --test identifiers
  e2e_assert_eq "identifiers_clean_exit" "${E2E_LAST_EXIT}" "0"

  BASE_SCRATCH="${E2E_WORK_DIR}/clean_base_scratch"
  _init_scratch_repo "clean_base" "${BASE_SCRATCH}"
  e2e_cmd --name "cargo_test_identifiers_clean_base_strict" -- \
    env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
    "FROB_IDS_ROOT=${BASE_SCRATCH}" "FROB_IDS_REQUIRE_GIT=1" "FROB_IDS_STRICT_CITATIONS=1" \
    cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --test identifiers -- \
      clean_tree_identifiers_lint --exact --nocapture
  e2e_assert_eq "identifiers_clean_base_strict_exit" "${E2E_LAST_EXIT}" "0"
fi

# ---------------------------------------------------------------------------
# Step 2: Apply all 5 planted commits in isolated scratch git repos
# ---------------------------------------------------------------------------
e2e_step "identifiers_five_planted_commits" "Apply all 5 planted defects as commits and assert expected error classes"

CAUGHT_COUNT=0

_run_plant_control() {
  local plant_kind="$1"
  local expected_id="$2"
  local expected_class="$3"
  local repo="${E2E_WORK_DIR}/ctrl_${plant_kind}"

  _init_scratch_repo "${plant_kind}" "${repo}"
  _commit_plant "${plant_kind}" "${repo}" "${plant_kind}"

  local sha
  sha="$(git --no-optional-locks -C "${repo}" rev-parse --short HEAD)"

  e2e_expect_caught "plant_${plant_kind}" -- \
    env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
    "FROB_IDS_ROOT=${repo}" "FROB_IDS_REQUIRE_GIT=1" "FROB_IDS_STRICT_CITATIONS=1" \
    cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --test identifiers -- \
      clean_tree_identifiers_lint --exact --nocapture

  local ok="0"
  if [ "${E2E_LAST_EXIT}" = "101" ] \
    && _combined_output | grep -F "${expected_id}" >/dev/null \
    && _combined_output | grep -F "[${expected_class}]" >/dev/null; then
    ok="1"
    CAUGHT_COUNT=$((CAUGHT_COUNT + 1))
  fi
  e2e_assert_eq "plant:${plant_kind}:${sha}:${expected_id}:${expected_class}" "${ok}" "1"
}

_run_plant_control "removed-gate" "GATE-GAUNT-05" "removed"
_run_plant_control "redefined-refusal" "FROB-REF-247" "redefined"
_run_plant_control "reused-ka" "KA-009" "reused"
_run_plant_control "unmapped-crate" "frob-unmapped-plant" "crate-unmapped"
_run_plant_control "unresolved-citation" "GATE-SPARK-99" "unresolved-citation"

e2e_metric "identifiers_plants_caught" "${CAUGHT_COUNT}" "count" "==" "5"
