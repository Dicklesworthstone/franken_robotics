#!/usr/bin/env bash
# e2e: bead=UBR-05 milestone=M0 labels=docs,m0,solid,web,workspace gates=GATE-WS-01 seed=1 timeout_s=600 needs=cpu plants=hand-edited-gate-pass,stale-readme-claim
#
# End-to-end documentation, provenance, and web honesty sync verification for UBR-05:
#   - check_generated: runs `xtask check-generated --json` and asserts exit 0 / ok=true
#   - adr_links: verifies ADR-WS-08 / ADR-WS-09 links in README.md and REVIEW_LOG.md resolve on disk
#                and checks README.md has no stale Nov-25 "no Rust source" contradictions
#   - web_honesty: checks web/src/home.ts against banned ungrounded claims and runs web typecheck/tests
#                  when web/node_modules + bun exist (or emits explicit e2e_skip if absent)
#   - unit_tests: runs xtask check_generated unit tests
#   - negative_controls: hand-edits a README gate row in a scratch repo copy from open -> PASS and
#                        verifies xtask check-generated exits 2 (RULE_DIFFERS)
#
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (AGENTS.md Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
FIRST_RUN="${SCRIPT_DIR}/tests/studio_first_run.py"
# Standalone, build-free subsets. The verifier supplies both centrally built CLIs
# via FROB_DEFAULT_BIN and FROB_REFEREE_BIN. A missing build exits 77.
case "${1:-}" in
  --offline-status) exec python3 -B "${FIRST_RUN}" ;;
  --first-run) exec python3 -B "${FIRST_RUN}" --first-run ;;
esac
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

e2e_init "bridge_docs_sync" "UBR-05" "$@"
e2e_gate "GATE-WS-01"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] bridge_docs_sync.sh\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"

MANIFEST="${E2E_REPO_ROOT}/Cargo.toml"
TARGET_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${CARGO_TARGET_DIR:-${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-ubr05-e2e}}"
mkdir -p "${TARGET_DIR}"

XTASK_BIN="${FROB_E2E_XTASK_BIN:-${TARGET_DIR}/debug/xtask}"
if [ -z "${FROB_E2E_PREBUILT_XTASK:-}" ] || [ ! -x "${XTASK_BIN}" ]; then
  e2e_step "build_xtask" "Build xtask binary for check-generated verification"
  e2e_cmd --name "cargo_build_xtask" -- \
    env "CARGO_TARGET_DIR=${TARGET_DIR}" \
    cargo build --manifest-path "${MANIFEST}" --offline -j 1 -p xtask --bin xtask
  e2e_assert_eq "cargo_build_xtask_exit" "${E2E_LAST_EXIT}" "0"
fi
e2e_assert_file "xtask_bin_exists" "${XTASK_BIN}"

HELPER_PY="${E2E_WORK_DIR}/ubr05_helper.py"
cat > "${HELPER_PY}" <<'PY'
import re, shutil, sys
from pathlib import Path

repo = Path(sys.argv[1])
cmd = sys.argv[2]


def check_readme_text(readme_path: Path, review_log_path: Path) -> None:
    readme = readme_path.read_text(encoding="utf-8")
    low = readme.lower()
    for stale in (
        "there is no rust source yet",
        "no rust source yet",
        "with nine crates",
        "there is no `frob` command yet",
    ):
        if stale in low:
            sys.exit(f"stale README status claim present: {stale}")

    review_log = review_log_path.read_text(encoding="utf-8")
    adrs = sorted(
        set(
            re.findall(r"docs/adr/ADR-WS-0[89][^\s)`\"']+\.md", readme)
            + re.findall(r"docs/adr/ADR-WS-0[89][^\s)`\"']+\.md", review_log)
        )
    )
    if len(adrs) < 2:
        sys.exit(f"expected ADR-WS-08 and ADR-WS-09 links, found: {adrs}")
    for rel in adrs:
        if not (repo / rel).is_file():
            sys.exit(f"ADR link does not resolve on disk: {rel}")
        if rel not in readme or rel not in review_log:
            sys.exit(f"ADR link {rel} must appear in both README.md and REVIEW_LOG.md")

    for required in ("2026-11-29", "WP-81", "WP-82", "WP-83"):
        if required not in review_log:
            sys.exit(f"REVIEW_LOG.md missing required UBR-05 marker: {required}")


def check_web_home(home_path: Path) -> None:
    text = home_path.read_text(encoding="utf-8")
    low = text.lower()
    for banned in (
        "no rust code",
        "no rust source",
        "all gates pass",
        "gates passed: 577",
        "simulation verified",
        "patch verified",
    ):
        if banned in low:
            sys.exit(f"banned ungrounded claim in web/src/home.ts: {banned}")


def stage_hand_edited_readme(dst: Path) -> None:
    (dst / "registries").mkdir(parents=True, exist_ok=True)
    shutil.copy2(repo / "registries/gates.toml", dst / "registries/gates.toml")
    readme = (repo / "README.md").read_text(encoding="utf-8")
    planted = readme.replace("| open                   |", "| PASS                   |", 1)
    if planted == readme:
        sys.exit("failed planting PASS into README status table")
    (dst / "README.md").write_text(planted, encoding="utf-8")


if cmd == "check-docs":
    check_readme_text(Path(sys.argv[3]), Path(sys.argv[4]))
    print("DOCS_OK")
elif cmd == "check-web":
    check_web_home(Path(sys.argv[3]))
    print("WEB_HONESTY_OK")
elif cmd == "stage-hand-edit":
    stage_hand_edited_readme(Path(sys.argv[3]))
    print("STAGED_OK")
elif cmd == "stage-stale-readme":
    dst = Path(sys.argv[3])
    dst.parent.mkdir(parents=True, exist_ok=True)
    readme = (repo / "README.md").read_text(encoding="utf-8")
    dst.write_text("There is no Rust source yet.\n" + readme, encoding="utf-8")
    print("STAGED_STALE_OK")
else:
    sys.exit(f"unknown subcommand: {cmd}")
PY

# ---------------------------------------------------------------------------
# Planted negative-control lanes (`--verify-plants`)
# ---------------------------------------------------------------------------
if e2e_plant "hand-edited-gate-pass"; then
  e2e_step "plant_hand_edited_gate" "Plant open->PASS edit in scratch README.md and run xtask check-generated"
  SCRATCH_PLANT="${E2E_WORK_DIR}/plant_hand_edit"
  e2e_cmd --name "stage_plant_hand_edit" -- \
    python3 "${HELPER_PY}" "${E2E_REPO_ROOT}" stage-hand-edit "${SCRATCH_PLANT}"
  e2e_cmd --name "xtask_check_generated_hand-edited-gate-pass" -- \
    "${XTASK_BIN}" check-generated --root "${SCRATCH_PLANT}" --generator honest-status-table --json
  e2e_assert_eq "xtask_check_generated_exit_zero_hand-edited-gate-pass" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

if e2e_plant "stale-readme-claim"; then
  e2e_step "plant_stale_readme" "Plant stale Nov-25 no-Rust-source sentence into scratch README.md"
  STALE_README="${E2E_WORK_DIR}/plant_stale/README.md"
  e2e_cmd --name "stage_stale_readme" -- \
    python3 "${HELPER_PY}" "${E2E_REPO_ROOT}" stage-stale-readme "${STALE_README}"
  e2e_cmd --name "check_docs_stale-readme-claim" -- \
    python3 "${HELPER_PY}" "${E2E_REPO_ROOT}" check-docs "${STALE_README}" "${E2E_REPO_ROOT}/docs/provenance/REVIEW_LOG.md"
  e2e_assert_eq "check_docs_exit_zero_stale-readme-claim" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

# ---------------------------------------------------------------------------
# Step 1: xtask check-generated --json
# ---------------------------------------------------------------------------
e2e_step "check_generated" "Run xtask check-generated --json over live repository"
e2e_cmd --name "xtask_check_generated" -- \
  "${XTASK_BIN}" check-generated --root "${E2E_REPO_ROOT}" --json
e2e_assert_eq "xtask_check_generated_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "xtask_check_generated_ok" "/ok" "true"

# ---------------------------------------------------------------------------
# Step 2: ADR links and stale-claim checks in README.md and REVIEW_LOG.md
# ---------------------------------------------------------------------------
e2e_step "adr_links" "Verify ADR-WS-08/09 links resolve on disk and README/REVIEW_LOG are consistent"
e2e_cmd --name "check_docs_sync" -- \
  python3 "${HELPER_PY}" "${E2E_REPO_ROOT}" check-docs \
    "${E2E_REPO_ROOT}/README.md" "${E2E_REPO_ROOT}/docs/provenance/REVIEW_LOG.md"
e2e_assert_eq "check_docs_sync_exit" "${E2E_LAST_EXIT}" "0"

# ---------------------------------------------------------------------------
# Step 3: web/ honesty check and offline typecheck/test
# ---------------------------------------------------------------------------
e2e_step "web_honesty" "Audit web/src/home.ts honesty claims and run web typecheck when local node_modules exist"
e2e_cmd --name "check_web_home" -- \
  python3 "${HELPER_PY}" "${E2E_REPO_ROOT}" check-web "${E2E_REPO_ROOT}/web/src/home.ts"
e2e_assert_eq "check_web_home_exit" "${E2E_LAST_EXIT}" "0"

e2e_step "first_run" "Compare README examples, generated rows and web pass counts with their sources"
e2e_cmd --name first_run_offline -- python3 -B "${FIRST_RUN}"
e2e_assert_eq first_run_offline_exit "${E2E_LAST_EXIT}" 0
e2e_cmd --name first_run_examples --expect-exit 0,77 -- python3 -B "${FIRST_RUN}" --first-run
if [ "${E2E_LAST_EXIT}" = 77 ]; then
  e2e_skip "First-run CLI examples incomplete. See first_run_examples for each untested build."
fi

if [ -d "${E2E_REPO_ROOT}/web/node_modules" ] && command -v bun >/dev/null 2>&1; then
  e2e_cmd --name "web_bun_test" -- bash -c "cd '${E2E_REPO_ROOT}/web' && bun run test"
  e2e_assert_eq "web_bun_test_exit" "${E2E_LAST_EXIT}" "0"
else
  e2e_skip "web/node_modules or bun unavailable on this host; web typecheck skipped honestly"
fi

# ---------------------------------------------------------------------------
# Step 4: xtask unit tests
# ---------------------------------------------------------------------------
e2e_step "unit_tests" "Run xtask check_generated unit tests for README and gates.toml parity"
e2e_cmd --name "cargo_test_xtask_check_generated" -- \
  env "CARGO_TARGET_DIR=${TARGET_DIR}" \
  cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p xtask --lib check_generated::tests
e2e_assert_eq "xtask_check_generated_tests_exit" "${E2E_LAST_EXIT}" "0"

# ---------------------------------------------------------------------------
# Step 5: Live negative control (hand-edited README gate row open -> PASS)
# ---------------------------------------------------------------------------
e2e_step "negative_controls" "Verify hand-edited README gate row open->PASS fails xtask check-generated with exit 2"
SCRATCH_NC="${E2E_WORK_DIR}/nc_hand_edit"
e2e_cmd --name "stage_nc_hand_edit" -- \
  python3 "${HELPER_PY}" "${E2E_REPO_ROOT}" stage-hand-edit "${SCRATCH_NC}"
e2e_assert_eq "stage_nc_hand_edit_exit" "${E2E_LAST_EXIT}" "0"

e2e_expect_caught "hand-edited-gate-pass" --gate "GATE-WS-01" -- \
  "${XTASK_BIN}" check-generated --root "${SCRATCH_NC}" --generator honest-status-table --json
