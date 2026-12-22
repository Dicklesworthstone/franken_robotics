#!/usr/bin/env bash
# e2e: bead=UBR-05 milestone=M0 labels=docs,m0,solid,web,workspace,adr,bridge,confinement,wp-84 gates=GATE-WS-01 seed=1 timeout_s=600 needs=cpu plants=hand-edited-gate-pass,stale-readme-claim,hand-edited-crate-status
#
# End-to-end documentation, provenance, web honesty, and WP-84 bridge sync verification (UBR-05 + RCB-06):
#   - check_generated: runs `xtask check-generated --json` and asserts exit 0 / ok=true (unless --rcb06-offline)
#   - adr_links: verifies ADR-WS-08 / ADR-WS-09 / ADR-WS-10 / ADR-WS-11 links in README.md, ADR-WS-09,
#                review_log.toml, and REVIEW_LOG.md resolve on disk with exact review_log parity and
#                no stale Nov-25 "no Rust source" contradictions
#   - rcb06_confinement: enforces ADR-WS-11 Option (b) & L-4.foundation-confined (pure-Rust D0 frob-weights
#                with frob-core only, Surface-Fast membership, typed ByteStrides/ElementStrides in stride.rs,
#                franken-stack.lock FD-FNP/FD-FT confinement, and .rch/config.toml Kitchen bulk exclusions)
#   - web_honesty & first_run: checks web/src/home.ts against banned ungrounded claims, runs studio_first_run.py,
#                and runs web typecheck/tests when web/node_modules + bun exist
#   - unit_tests: runs xtask check_generated unit tests (unless --rcb06-offline)
#   - negative_controls: UBR-05 open->PASS README edit caught by xtask check-generated, plus 4 RCB-06 controls
#                (L-4.foundation-confined breach, missing ADR-WS-10 link, REVIEW_LOG desync, retired ADR path)
#
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (AGENTS.md Rule 6).

set -euo pipefail

# Avoid macOS Homebrew bash 5.3.x pipe-heredoc deadlock when launched via bare `bash`.
if [ "$(uname -s)" = "Darwin" ] && [ "${BASH_VERSINFO[0]:-3}" -ge 5 ] && [ -x /bin/bash ] && [ -z "${FROB_REEXEC_BIN_BASH:-}" ]; then
  exec env FROB_REEXEC_BIN_BASH=1 /bin/bash "$0" "$@"
fi

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
FIRST_RUN="${SCRIPT_DIR}/tests/studio_first_run.py"
# Standalone, build-free subsets. The verifier supplies both centrally built CLIs
# via FROB_DEFAULT_BIN and FROB_REFEREE_BIN. A missing build exits 77.
RCB06_OFFLINE=0
case "${1:-}" in
  --offline-status) exec python3 -B "${FIRST_RUN}" ;;
  --first-run) exec python3 -B "${FIRST_RUN}" --first-run ;;
  --rcb06-offline)
    RCB06_OFFLINE=1
    shift
    ;;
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
if [ "${RCB06_OFFLINE}" = "0" ]; then
  if [ -z "${FROB_E2E_PREBUILT_XTASK:-}" ] || [ ! -x "${XTASK_BIN}" ]; then
    e2e_step "build_xtask" "Build xtask binary for check-generated verification"
    e2e_cmd --name "cargo_build_xtask" -- \
      env "CARGO_TARGET_DIR=${TARGET_DIR}" \
      cargo build --manifest-path "${MANIFEST}" --offline -j 1 -p xtask --bin xtask
    e2e_assert_eq "cargo_build_xtask_exit" "${E2E_LAST_EXIT}" "0"
  fi
  e2e_assert_file "xtask_bin_exists" "${XTASK_BIN}"
fi

HELPER_PY="${E2E_WORK_DIR}/ubr05_helper.py"
cat > "${HELPER_PY}" <<'PY'
import json, re, shutil, sys, tomllib
from pathlib import Path

repo = Path(sys.argv[1])
cmd = sys.argv[2]


def escape_md_cell(s: str) -> str:
    return s.replace("|", "\\|").replace("\n", " ").replace("\r", "")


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
    if re.search(r"lossless[^\n]*(?:urdf|mjcf|import)|(?:urdf|mjcf|import)[^\n]*lossless", low):
        sys.exit("README still describes URDF/MJCF import as lossless")
    if "URDF and MJCF import with a loss report" not in readme:
        sys.exit("README missing honest 'URDF and MJCF import with a loss report' description")
    if "RC2-01" not in readme or "RC2-02" not in readme:
        sys.exit("README missing reaffirmed kitchen freeze boundary (RC2-01 and RC2-02)")

    review_log = review_log_path.read_text(encoding="utf-8")
    adrs = sorted(
        set(
            re.findall(r"docs/adr/ADR-WS-(?:0[89]|1[01])[^\s)`\"']+\.md", readme)
            + re.findall(r"docs/adr/ADR-WS-(?:0[89]|1[01])[^\s)`\"']+\.md", review_log)
        )
    )
    if len(adrs) < 4:
        sys.exit(f"expected ADR-WS-08..11 links, found: {adrs}")
    for rel in adrs:
        if not (repo / rel).is_file():
            sys.exit(f"ADR link does not resolve on disk: {rel}")
        if rel not in readme or rel not in review_log:
            sys.exit(f"ADR link {rel} must appear in both README.md and REVIEW_LOG.md")

    for required in ("2026-11-29", "WP-81", "WP-82", "WP-83", "ADR-WS-10", "ADR-WS-11"):
        if required not in review_log:
            sys.exit(f"REVIEW_LOG.md missing required marker: {required}")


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


def stage_hand_edited_crate_status(dst: Path) -> None:
    stage_repo = dst / "repo"
    stage_repo.mkdir(parents=True, exist_ok=True)
    # Link sibling checkouts beside `dst/repo` so relative `../frankensim/...` paths in Cargo.toml resolve.
    for sib in sorted(repo.parent.iterdir()):
        if sib.name == repo.name or not sib.is_dir():
            continue
        sib_link = dst / sib.name
        if not sib_link.exists():
            sib_link.symlink_to(sib)
    shutil.copy2(repo / "Cargo.toml", stage_repo / "Cargo.toml")
    for sub in ("crates", "surface", "registries"):
        link = stage_repo / sub
        if not link.exists():
            link.symlink_to(repo / sub)
    readme = (repo / "README.md").read_text(encoding="utf-8")
    target = "| `frob-io` | library with tests, not reachable yet | — | — |"
    replacement = "| `frob-io` | runs from frob | `frob` | — |"
    planted = readme.replace(target, replacement, 1)
    if planted == readme:
        sys.exit("failed planting reachable frob-io into README crates table")
    (stage_repo / "README.md").write_text(planted, encoding="utf-8")


def check_rcb06(
    readme_path: Path,
    weights_toml_path: Path,
    review_toml_path: Path,
    review_md_path: Path,
    adr10_path: Path,
    adr11_path: Path,
) -> list[str]:
    errs: list[str] = []
    for label, p in (("ADR-WS-10", adr10_path), ("ADR-WS-11", adr11_path)):
        if "docs/delivery/adr/" in p.as_posix():
            errs.append(f"retired-adr-path: {p}")
        if not p.is_file():
            errs.append(f"missing-adr: {label} at {p}")

    readme = readme_path.read_text(encoding="utf-8")
    for needle in (
        "docs/adr/ADR-WS-10-kitchen-showcase-boundary.md",
        "docs/adr/ADR-WS-11-weights-pure-core-and-sibling-bridge.md",
        "ADR-WS-10",
        "ADR-WS-11",
    ):
        if needle not in readme:
            errs.append(f"readme-missing-link: {needle}")

    adr09 = (repo / "docs/adr/ADR-WS-09-worldmodel-and-weights-crates.md").read_text(encoding="utf-8")
    if "ADR-WS-11" not in adr09:
        errs.append("adr09-missing-adr11-amendment")

    lock_doc = tomllib.loads((repo / "franken-stack.lock").read_text(encoding="utf-8"))
    foundations = {f["id"]: f for f in lock_doc.get("foundation", [])}

    def all_confined(row: dict) -> set[str]:
        out = set(row.get("confined_to", []))
        for u in row.get("uses", []):
            out.update(u.get("confined_to", []))
        return out

    fnp_confined = all_confined(foundations["FD-FNP"])
    ft_confined = all_confined(foundations["FD-FT"])
    if fnp_confined != {"frob-chronicle", "frob-conformance", "bindings/frob-gymnasium"}:
        errs.append(f"unexpected-fnp-confinement: {sorted(fnp_confined)}")
    if ft_confined != {"spark/frob-spark-metal", "frob-learn"}:
        errs.append(f"unexpected-ft-confinement: {sorted(ft_confined)}")

    weights_doc = tomllib.loads(weights_toml_path.read_text(encoding="utf-8"))
    deps_tbl = weights_doc.get("dependencies", {})
    deps = set(deps_tbl.keys())
    default_deps = {
        k for k, v in deps_tbl.items()
        if not (isinstance(v, dict) and v.get("optional") is True)
    }
    optional_deps = deps - default_deps
    default_features = set(weights_doc.get("features", {}).get("default", []))
    forbidden_siblings = {
        "franken_numpy", "fnp-dtype", "fnp-ndarray", "fnp-linalg", "fnp-io",
        "frankentorch", "ft-core", "ft-nn", "ft-autograd", "ft-serialize",
        "frankensim", "fs-sim", "fs-dyn", "frob-fsim",
    }
    leaked = sorted(deps & forbidden_siblings)
    if leaked:
        errs.append(f"L-4.foundation-confined: frob-weights Cargo.toml directly depends on {leaked}")
    if default_deps != {"frob-core"}:
        errs.append(f"frob-weights-non-pure-default-deps: expected ['frob-core'], got {sorted(default_deps)}")
    if default_features:
        errs.append(f"frob-weights-non-empty-default-features: expected [], got {sorted(default_features)}")
    bad_opt = sorted(
        k for k in optional_deps
        if not k.startswith("frob-") or not (isinstance(deps_tbl[k], dict) and "path" in deps_tbl[k])
    )
    if bad_opt:
        errs.append(f"frob-weights-non-pure-optional-deps: {bad_opt}")

    stride_rs = (repo / "crates/frob-weights/src/stride.rs").read_text(encoding="utf-8")
    for sym in (
        "pub struct ByteStrides",
        "pub struct ElementStrides",
        "pub enum NegativeStridePolicy",
        "RefuseZeroCopy",
        "MaterializeCopy",
        "pub fn to_element_strides",
        "pub fn convert_buffer",
    ):
        if sym not in stride_rs:
            errs.append(f"stride-missing-symbol: {sym}")

    rl_doc = tomllib.loads(review_toml_path.read_text(encoding="utf-8"))
    rl_md = review_md_path.read_text(encoding="utf-8")
    rounds = rl_doc.get("round", [])
    if not rounds:
        errs.append("review-log-empty-rounds")
    else:
        for r in rounds:
            row = (
                f"| {r['n']} | {escape_md_cell(r['date'])} | {escape_md_cell(r['examined'])} | "
                f"{escape_md_cell(r['by'])} | {escape_md_cell(r['findings'])} | {escape_md_cell(r['changed'])} |"
            )
            if row not in rl_md:
                errs.append(f"review-log-desync: round {r['n']} row missing or mismatched in REVIEW_LOG.md")
        active_nh = sum(1 for x in rl_doc.get("not_happened", []) if "discharged_by" not in x)
        discharged_nh = len(rl_doc.get("not_happened", [])) - active_nh
        active_lim = sum(1 for x in rl_doc.get("limits", []) if "discharged_by" not in x)
        discharged_lim = len(rl_doc.get("limits", [])) - active_lim
        want_summary = (
            f"Summary: {len(rounds)} rounds; not_happened: {active_nh} active ({discharged_nh} discharged); "
            f"limits: {active_lim} active ({discharged_lim} discharged)."
        )
        if want_summary not in rl_md:
            errs.append(f"review-log-summary-desync: expected {want_summary!r}")

    rch_cfg = tomllib.loads((repo / ".rch/config.toml").read_text(encoding="utf-8"))
    excl = set(rch_cfg["transfer"]["exclude_patterns"])
    for kpat in ("web/out/kitchen/badas/", "web/node_modules/"):
        if kpat not in excl:
            errs.append(f"rch-missing-kitchen-exclude: {kpat}")

    return errs


if cmd == "check-docs":
    check_readme_text(Path(sys.argv[3]), Path(sys.argv[4]))
    print("DOCS_OK")
elif cmd == "check-web":
    check_web_home(Path(sys.argv[3]))
    print("WEB_HONESTY_OK")
elif cmd == "stage-hand-edit":
    stage_hand_edited_readme(Path(sys.argv[3]))
    print("STAGED_OK")
elif cmd == "stage-hand-edit-crate-status":
    stage_hand_edited_crate_status(Path(sys.argv[3]))
    print("STAGED_CRATE_OK")
elif cmd == "stage-stale-readme":
    dst = Path(sys.argv[3])
    dst.parent.mkdir(parents=True, exist_ok=True)
    readme = (repo / "README.md").read_text(encoding="utf-8")
    dst.write_text("There is no Rust source yet.\n" + readme, encoding="utf-8")
    print("STAGED_STALE_OK")
elif cmd == "check-rcb06":
    errs = check_rcb06(
        Path(sys.argv[3]), Path(sys.argv[4]), Path(sys.argv[5]),
        Path(sys.argv[6]), Path(sys.argv[7]), Path(sys.argv[8]),
    )
    if errs:
        for e in errs:
            print(f"BRIDGE-SYNC-ERROR: {e}", file=sys.stderr)
        sys.exit(1)
    print(json.dumps({"ok": True, "l4_confined_clean": True, "review_log_synced": True}))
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

if e2e_plant "hand-edited-crate-status"; then
  e2e_step "plant_hand_edited_crate_status" "Plant frob-io reachable edit in scratch README.md and run xtask check-generated"
  SCRATCH_CRATE_PLANT="${E2E_WORK_DIR}/plant_hand_edit_crate"
  e2e_cmd --name "stage_plant_hand_edit_crate" -- \
    python3 "${HELPER_PY}" "${E2E_REPO_ROOT}" stage-hand-edit-crate-status "${SCRATCH_CRATE_PLANT}"
  e2e_cmd --name "xtask_check_generated_hand-edited-crate-status" -- \
    "${XTASK_BIN}" check-generated --root "${SCRATCH_CRATE_PLANT}/repo" --generator crate-status-table --json
  e2e_assert_eq "xtask_check_generated_exit_zero_hand-edited-crate-status" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

# ---------------------------------------------------------------------------
# Step 1: xtask check-generated --json (skipped in --rcb06-offline mode)
# ---------------------------------------------------------------------------
if [ "${RCB06_OFFLINE}" = "0" ]; then
  e2e_step "check_generated" "Run xtask check-generated --json over live repository"
  e2e_cmd --name "xtask_check_generated" -- \
    "${XTASK_BIN}" check-generated --root "${E2E_REPO_ROOT}" --json
  e2e_assert_eq "xtask_check_generated_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-WS-01"
  e2e_assert_json "xtask_check_generated_ok" "/ok" "true" --gate "GATE-WS-01"
fi

# ---------------------------------------------------------------------------
# Step 2: ADR links (ADR-WS-08..11), stale claims, and RCB-06 L-4 confinement
# ---------------------------------------------------------------------------
ADR10="${E2E_REPO_ROOT}/docs/adr/ADR-WS-10-kitchen-showcase-boundary.md"
ADR11="${E2E_REPO_ROOT}/docs/adr/ADR-WS-11-weights-pure-core-and-sibling-bridge.md"

e2e_step "adr_links" "Verify ADR-WS-08..11 links, L-4 confinement, Surface-Fast membership, and REVIEW_LOG parity"
e2e_assert_file "adr_ws_10_exists" "${ADR10}" --gate "GATE-WS-01"
e2e_assert_file "adr_ws_11_exists" "${ADR11}" --gate "GATE-WS-01"
e2e_cmd --name "check_docs_sync" -- \
  python3 "${HELPER_PY}" "${E2E_REPO_ROOT}" check-docs \
    "${E2E_REPO_ROOT}/README.md" "${E2E_REPO_ROOT}/docs/provenance/REVIEW_LOG.md"
e2e_assert_eq "check_docs_sync_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-WS-01"

e2e_cmd --name "check_rcb06_confinement" -- \
  python3 "${HELPER_PY}" "${E2E_REPO_ROOT}" check-rcb06 \
    "${E2E_REPO_ROOT}/README.md" \
    "${E2E_REPO_ROOT}/crates/frob-weights/Cargo.toml" \
    "${E2E_REPO_ROOT}/docs/provenance/review_log.toml" \
    "${E2E_REPO_ROOT}/docs/provenance/REVIEW_LOG.md" \
    "${ADR10}" "${ADR11}"
e2e_assert_eq "check_rcb06_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-WS-01"
e2e_assert_json "check_rcb06_ok" "/ok" "true" --gate "GATE-WS-01"
e2e_assert_json "check_rcb06_l4_clean" "/l4_confined_clean" "true" --gate "GATE-WS-01"
e2e_assert_json "check_rcb06_review_log_synced" "/review_log_synced" "true" --gate "GATE-WS-01"

e2e_cmd --name "weights_surface_fast_check" -- \
  python3 "${E2E_REPO_ROOT}/scripts/lib/closure_partition.py" \
  --repo-root "${E2E_REPO_ROOT}" --mode static --crate frob-weights --json
e2e_assert_eq "weights_part_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-WS-01"
e2e_assert_json "weights_is_surface_fast" "/overall_partition" "Surface-Fast" --gate "GATE-WS-01"

# ---------------------------------------------------------------------------
# Step 3: web/ honesty check and first-run status verification
# ---------------------------------------------------------------------------
e2e_step "web_honesty" "Audit web/src/home.ts honesty claims and run web typecheck"
e2e_cmd --name "check_web_home" -- \
  python3 "${HELPER_PY}" "${E2E_REPO_ROOT}" check-web "${E2E_REPO_ROOT}/web/src/home.ts"
e2e_assert_eq "check_web_home_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-WS-01"

e2e_step "first_run" "Compare README examples, generated rows and web pass counts with their sources"
e2e_cmd --name first_run_offline -- python3 -B "${FIRST_RUN}"
e2e_assert_eq first_run_offline_exit "${E2E_LAST_EXIT}" 0 --gate "GATE-WS-01"

if [ "${RCB06_OFFLINE}" = "0" ]; then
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
else
  if command -v bun >/dev/null 2>&1; then
    e2e_cmd --name "kitchen_tsc_noemit" -- bun --cwd "${E2E_REPO_ROOT}/web" run tsc --noEmit
    e2e_assert_eq "kitchen_tsc_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-WS-01"
  else
    e2e_skip "bun binary absent in PATH"
  fi
fi

# ---------------------------------------------------------------------------
# Step 4: xtask unit tests (skipped in --rcb06-offline mode)
# ---------------------------------------------------------------------------
if [ "${RCB06_OFFLINE}" = "0" ]; then
  e2e_step "unit_tests" "Run xtask check_generated unit tests for README and gates.toml parity"
  e2e_cmd --name "cargo_test_xtask_check_generated" -- \
    env "CARGO_TARGET_DIR=${TARGET_DIR}" \
    cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p xtask --lib check_generated::tests
  e2e_assert_eq "xtask_check_generated_tests_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-WS-01"
fi

# ---------------------------------------------------------------------------
# Step 5: Live negative controls (UBR-05 + RCB-06)
# ---------------------------------------------------------------------------
e2e_step "negative_controls" "Planted negative controls (L-4 breach, missing ADR link, REVIEW_LOG desync, retired ADR path, stale README)"
NC_DIR="${E2E_WORK_DIR}/nc_bridge"
mkdir -p "${NC_DIR}/docs/delivery/adr"

NC_SETUP="${E2E_WORK_DIR}/setup_nc.py"
cat > "${NC_SETUP}" <<'PY'
import re
import sys
from pathlib import Path

repo = Path(sys.argv[1])
nc = Path(sys.argv[2])

wt = (repo / "crates/frob-weights/Cargo.toml").read_text(encoding="utf-8")
(nc / "weights_l4_breach.toml").write_text(
    wt.replace(
        'frob-core = { path = "../frob-core" }\n',
        'frob-core = { path = "../frob-core" }\nfranken_numpy = { path = "../../franken_numpy" }\n',
        1,
    ),
    encoding="utf-8",
)

rm = (repo / "README.md").read_text(encoding="utf-8")
(nc / "README_missing_adr10.md").write_text(
    rm.replace("ADR-WS-10", "ADR-WS-XX").replace("ADR-WS-10-kitchen-showcase-boundary.md", "missing.md"),
    encoding="utf-8",
)

rl = (repo / "docs/provenance/REVIEW_LOG.md").read_text(encoding="utf-8")
rl_stale, n_sub = re.subn(
    r"Summary: (\d+) rounds;",
    lambda m: f"Summary: {int(m.group(1)) - 1} rounds;",
    rl,
    count=1,
)
assert n_sub == 1, "expected Summary: <N> rounds; in REVIEW_LOG.md"
(nc / "REVIEW_LOG_stale.md").write_text(rl_stale, encoding="utf-8")

a10 = (repo / "docs/adr/ADR-WS-10-kitchen-showcase-boundary.md").read_text(encoding="utf-8")
(nc / "docs/delivery/adr/ADR-WS-10-kitchen-showcase-boundary.md").write_text(a10, encoding="utf-8")
PY

e2e_cmd --name "build_bridge_nc" -- python3 "${NC_SETUP}" "${E2E_REPO_ROOT}" "${NC_DIR}"
e2e_assert_eq "build_bridge_nc_exit" "${E2E_LAST_EXIT}" "0"

e2e_expect_caught "nc1_l4_foundation_confined_breach" --gate "GATE-WS-01" -- \
  python3 "${HELPER_PY}" "${E2E_REPO_ROOT}" check-rcb06 \
    "${E2E_REPO_ROOT}/README.md" "${NC_DIR}/weights_l4_breach.toml" \
    "${E2E_REPO_ROOT}/docs/provenance/review_log.toml" "${E2E_REPO_ROOT}/docs/provenance/REVIEW_LOG.md" \
    "${ADR10}" "${ADR11}"
_c1="0"; grep -qsF "L-4.foundation-confined" "${E2E_LAST_STDERR}" && _c1="1"
e2e_assert_eq "nc1_l4_named" "${_c1}" "1" --gate "GATE-WS-01"

e2e_expect_caught "nc2_readme_missing_adr10" --gate "GATE-WS-01" -- \
  python3 "${HELPER_PY}" "${E2E_REPO_ROOT}" check-rcb06 \
    "${NC_DIR}/README_missing_adr10.md" "${E2E_REPO_ROOT}/crates/frob-weights/Cargo.toml" \
    "${E2E_REPO_ROOT}/docs/provenance/review_log.toml" "${E2E_REPO_ROOT}/docs/provenance/REVIEW_LOG.md" \
    "${ADR10}" "${ADR11}"
_c2="0"; grep -qsF "readme-missing-link" "${E2E_LAST_STDERR}" && _c2="1"
e2e_assert_eq "nc2_readme_named" "${_c2}" "1" --gate "GATE-WS-01"

e2e_expect_caught "nc3_review_log_desync" --gate "GATE-WS-01" -- \
  python3 "${HELPER_PY}" "${E2E_REPO_ROOT}" check-rcb06 \
    "${E2E_REPO_ROOT}/README.md" "${E2E_REPO_ROOT}/crates/frob-weights/Cargo.toml" \
    "${E2E_REPO_ROOT}/docs/provenance/review_log.toml" "${NC_DIR}/REVIEW_LOG_stale.md" \
    "${ADR10}" "${ADR11}"
_c3="0"; grep -qsF "review-log-summary-desync" "${E2E_LAST_STDERR}" && _c3="1"
e2e_assert_eq "nc3_review_named" "${_c3}" "1" --gate "GATE-WS-01"

e2e_expect_caught "nc4_retired_adr_path" --gate "GATE-WS-01" -- \
  python3 "${HELPER_PY}" "${E2E_REPO_ROOT}" check-rcb06 \
    "${E2E_REPO_ROOT}/README.md" "${E2E_REPO_ROOT}/crates/frob-weights/Cargo.toml" \
    "${E2E_REPO_ROOT}/docs/provenance/review_log.toml" "${E2E_REPO_ROOT}/docs/provenance/REVIEW_LOG.md" \
    "${NC_DIR}/docs/delivery/adr/ADR-WS-10-kitchen-showcase-boundary.md" "${ADR11}"
_c4="0"; grep -qsF "retired-adr-path" "${E2E_LAST_STDERR}" && _c4="1"
e2e_assert_eq "nc4_retired_named" "${_c4}" "1" --gate "GATE-WS-01"

if [ "${RCB06_OFFLINE}" = "0" ]; then
  SCRATCH_NC="${E2E_WORK_DIR}/nc_hand_edit"
  e2e_cmd --name "stage_nc_hand_edit" -- \
    python3 "${HELPER_PY}" "${E2E_REPO_ROOT}" stage-hand-edit "${SCRATCH_NC}"
  e2e_assert_eq "stage_nc_hand_edit_exit" "${E2E_LAST_EXIT}" "0"

  e2e_expect_caught "hand-edited-gate-pass" --gate "GATE-WS-01" -- \
    "${XTASK_BIN}" check-generated --root "${SCRATCH_NC}" --generator honest-status-table --json

  SCRATCH_CRATE_NC="${E2E_WORK_DIR}/nc_hand_edit_crate"
  e2e_cmd --name "stage_nc_hand_edit_crate" -- \
    python3 "${HELPER_PY}" "${E2E_REPO_ROOT}" stage-hand-edit-crate-status "${SCRATCH_CRATE_NC}"
  e2e_assert_eq "stage_nc_hand_edit_crate_exit" "${E2E_LAST_EXIT}" "0"

  e2e_expect_caught "hand-edited-crate-status" --gate "GATE-WS-01" -- \
    "${XTASK_BIN}" check-generated --root "${SCRATCH_CRATE_NC}/repo" --generator crate-status-table --json
  _cc="0"; grep -qsF "frob-io" "${E2E_LAST_STDOUT}" && _cc="1"
  e2e_assert_eq "nc_crate_status_names_frob_io" "${_cc}" "1" --gate "GATE-WS-01"
fi
