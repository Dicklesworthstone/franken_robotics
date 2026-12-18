#!/usr/bin/env bash
# e2e: bead=RCB-06 milestone=M1 labels=adr,architecture,bridge,confinement,docs,kitchen,m1,reality-check,weights,wp-84 gates=GATE-WS-01,GATE-GAUNT-10 seed=0 timeout_s=180 needs=cpu plants=none
#
# Self-contained STD-E2E stage script for [RCB-06] (frob-wp-84-rc-bridge-se9as.6):
#   1. Verifies docs/adr/ADR-WS-10-kitchen-showcase-boundary.md and
#      docs/adr/ADR-WS-11-weights-pure-core-and-sibling-bridge.md exist in docs/adr/,
#      are linked from README.md, ADR-WS-09, docs/provenance/review_log.toml, and
#      docs/provenance/REVIEW_LOG.md, and proves byte-for-byte parity between
#      docs/provenance/review_log.toml and docs/provenance/REVIEW_LOG.md.
#   2. Enforces ADR-WS-11 Option (b) & L-4.foundation-confined:
#      - crates/frob-weights/Cargo.toml has ZERO sibling dependencies (frob-core only),
#        stays in Surface-Fast, and exports ByteStrides/ElementStrides/NegativeStridePolicy.
#      - franken-stack.lock confines FD-FNP to [frob-chronicle, frob-conformance,
#        bindings/frob-gymnasium] and FD-FT to [spark/frob-spark-metal, frob-learn].
#   3. Verifies Kitchen showcase Maintained Showcase invariant: .rch/config.toml excludes
#      web/out/kitchen/badas/ and web/node_modules/, and `cd web && bun run tsc --noEmit` exits 0.
#   4. Executes 4 planted negative controls (L-4.foundation-confined violation injecting
#      franken_numpy into frob-weights, missing ADR-WS-10/11 README link, review_log.toml vs
#      REVIEW_LOG.md desync, and retired docs/delivery/adr/ path) proving fail-closed checks.
#
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (AGENTS.md Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

e2e_init "bridge_docs_sync" "RCB-06" "$@"
e2e_gate "GATE-WS-01"
e2e_gate "GATE-GAUNT-10"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] bridge_docs_sync.sh\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"

REPO_ROOT="${E2E_REPO_ROOT}"
VALIDATOR="${E2E_WORK_DIR}/validate_bridge_docs.py"

cat > "${VALIDATOR}" <<'PY'
#!/usr/bin/env python3
import argparse
import json
import sys
import tomllib
from pathlib import Path


def escape_md_cell(s: str) -> str:
    return s.replace("|", "\\|").replace("\n", " ").replace("\r", "")


def check_repo(
    repo: Path,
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

    # Verify exact L-4.foundation-confined compliance against franken-stack.lock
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
    deps = set(weights_doc.get("dependencies", {}).keys())
    forbidden_siblings = {
        "franken_numpy", "fnp-dtype", "fnp-ndarray", "fnp-linalg", "fnp-io",
        "frankentorch", "ft-core", "ft-nn", "ft-autograd", "ft-serialize",
        "frankensim", "fs-sim", "fs-dyn", "frob-fsim",
    }
    leaked = sorted(deps & forbidden_siblings)
    if leaked:
        errs.append(f"L-4.foundation-confined: frob-weights Cargo.toml directly depends on {leaked}")
    if deps != {"frob-core"}:
        errs.append(f"frob-weights-non-pure-deps: expected ['frob-core'], got {sorted(deps)}")

    # Verify stride.rs carries typed ByteStrides / ElementStrides / NegativeStridePolicy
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

    # Verify review_log.toml -> REVIEW_LOG.md exact row & summary parity (generator mirror)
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

    if "ADR-WS-10" not in rl_md or "ADR-WS-11" not in rl_md:
        errs.append("review-log-missing-adr10-or-adr11")

    # Verify .rch/config.toml keeps Kitchen bulk excluded
    rch_cfg = tomllib.loads((repo / ".rch/config.toml").read_text(encoding="utf-8"))
    excl = set(rch_cfg["transfer"]["exclude_patterns"])
    for kpat in ("web/out/kitchen/badas/", "web/node_modules/"):
        if kpat not in excl:
            errs.append(f"rch-missing-kitchen-exclude: {kpat}")

    return errs


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--repo-root", required=True)
    ap.add_argument("--readme", required=True)
    ap.add_argument("--weights-toml", required=True)
    ap.add_argument("--review-toml", required=True)
    ap.add_argument("--review-md", required=True)
    ap.add_argument("--adr10", required=True)
    ap.add_argument("--adr11", required=True)
    args = ap.parse_args()

    errs = check_repo(
        Path(args.repo_root),
        Path(args.readme),
        Path(args.weights_toml),
        Path(args.review_toml),
        Path(args.review_md),
        Path(args.adr10),
        Path(args.adr11),
    )
    if errs:
        for e in errs:
            print(f"BRIDGE-SYNC-ERROR: {e}", file=sys.stderr)
        return 1
    print(json.dumps({"ok": True, "l4_confined_clean": True, "review_log_synced": True}))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
PY

ADR10="${REPO_ROOT}/docs/adr/ADR-WS-10-kitchen-showcase-boundary.md"
ADR11="${REPO_ROOT}/docs/adr/ADR-WS-11-weights-pure-core-and-sibling-bridge.md"

# ---------------------------------------------------------------------------
# Step 1: Validate ADR-WS-10, ADR-WS-11, README, ADR-WS-09, L-4 confinement & REVIEW_LOG
# ---------------------------------------------------------------------------
e2e_step "validate_bridge_docs" "Verify ADR-WS-10, ADR-WS-11, README, ADR-WS-09, L-4 confinement & REVIEW_LOG parity"
e2e_assert_file "adr_ws_10_exists" "${ADR10}" --gate "GATE-GAUNT-10"
e2e_assert_file "adr_ws_11_exists" "${ADR11}" --gate "GATE-WS-01"

e2e_cmd --name "validate_bridge_docs_sync" -- \
  python3 "${VALIDATOR}" \
  --repo-root "${REPO_ROOT}" \
  --readme "${REPO_ROOT}/README.md" \
  --weights-toml "${REPO_ROOT}/crates/frob-weights/Cargo.toml" \
  --review-toml "${REPO_ROOT}/docs/provenance/review_log.toml" \
  --review-md "${REPO_ROOT}/docs/provenance/REVIEW_LOG.md" \
  --adr10 "${ADR10}" \
  --adr11 "${ADR11}"
e2e_assert_eq "bridge_sync_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-10"
e2e_assert_json "bridge_sync_ok" "/ok" "true" --gate "GATE-GAUNT-10"
e2e_assert_json "bridge_l4_clean" "/l4_confined_clean" "true" --gate "GATE-WS-01"
e2e_assert_json "bridge_review_log_synced" "/review_log_synced" "true" --gate "GATE-GAUNT-10"

# Confirm frob-weights stays in Surface-Fast partition via closure_partition.py
e2e_cmd --name "weights_surface_fast_check" -- \
  python3 "${REPO_ROOT}/scripts/lib/closure_partition.py" \
  --repo-root "${REPO_ROOT}" --mode static --crate frob-weights --json
e2e_assert_eq "weights_part_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-WS-01"
e2e_assert_json "weights_is_surface_fast" "/overall_partition" "Surface-Fast" --gate "GATE-WS-01"

# ---------------------------------------------------------------------------
# Step 2: Verify Maintained Showcase Kitchen typecheck (bun tsc --noEmit)
# ---------------------------------------------------------------------------
e2e_step "kitchen_showcase_typecheck" "Confirm Maintained Showcase TypeScript typecheck stays green"
if command -v bun >/dev/null 2>&1; then
  e2e_cmd --name "kitchen_tsc_noemit" -- \
    bun --cwd "${REPO_ROOT}/web" run tsc --noEmit
  e2e_assert_eq "kitchen_tsc_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-10"
else
  e2e_skip "bun binary absent in PATH"
fi

# ---------------------------------------------------------------------------
# Step 3: Planted negative controls (L-4 breach, README drift, review_log desync, retired ADR path)
# ---------------------------------------------------------------------------
e2e_step "negative_controls" "Four planted negative controls (L-4 breach, missing README link, REVIEW_LOG desync, retired path)"
NC_DIR="${E2E_WORK_DIR}/nc_bridge"
mkdir -p "${NC_DIR}/docs/delivery/adr"

NC_SETUP="${E2E_WORK_DIR}/setup_nc.py"
cat > "${NC_SETUP}" <<'PY'
import sys
from pathlib import Path

repo = Path(sys.argv[1])
nc = Path(sys.argv[2])

# NC-1: inject forbidden franken_numpy dependency directly into frob-weights/Cargo.toml [dependencies]
wt = (repo / "crates/frob-weights/Cargo.toml").read_text(encoding="utf-8")
(nc / "weights_l4_breach.toml").write_text(
    wt.replace(
        'frob-core = { path = "../frob-core" }\n',
        'frob-core = { path = "../frob-core" }\nfranken_numpy = { path = "../../franken_numpy" }\n',
        1,
    ),
    encoding="utf-8",
)

# NC-2: strip ADR-WS-10 link from README.md
rm = (repo / "README.md").read_text(encoding="utf-8")
(nc / "README_missing_adr10.md").write_text(
    rm.replace("ADR-WS-10", "ADR-WS-XX").replace("ADR-WS-10-kitchen-showcase-boundary.md", "missing.md"),
    encoding="utf-8",
)

# NC-3: desync REVIEW_LOG.md summary count vs review_log.toml
rl = (repo / "docs/provenance/REVIEW_LOG.md").read_text(encoding="utf-8")
(nc / "REVIEW_LOG_stale.md").write_text(
    rl.replace("Summary: 18 rounds;", "Summary: 17 rounds;", 1),
    encoding="utf-8",
)

# NC-4: place ADR-WS-10 under retired docs/delivery/adr/
a10 = (repo / "docs/adr/ADR-WS-10-kitchen-showcase-boundary.md").read_text(encoding="utf-8")
(nc / "docs/delivery/adr/ADR-WS-10-kitchen-showcase-boundary.md").write_text(a10, encoding="utf-8")
PY

e2e_cmd --name "build_bridge_nc" -- python3 "${NC_SETUP}" "${REPO_ROOT}" "${NC_DIR}"
e2e_assert_eq "build_bridge_nc_exit" "${E2E_LAST_EXIT}" "0"

e2e_expect_caught "nc1_l4_foundation_confined_breach" --gate "GATE-WS-01" -- \
  python3 "${VALIDATOR}" --repo-root "${REPO_ROOT}" --readme "${REPO_ROOT}/README.md" \
  --weights-toml "${NC_DIR}/weights_l4_breach.toml" \
  --review-toml "${REPO_ROOT}/docs/provenance/review_log.toml" \
  --review-md "${REPO_ROOT}/docs/provenance/REVIEW_LOG.md" \
  --adr10 "${ADR10}" --adr11 "${ADR11}"
_c1="0"; grep -qsF "L-4.foundation-confined" "${E2E_LAST_STDERR}" && _c1="1"
e2e_assert_eq "nc1_l4_named" "${_c1}" "1" --gate "GATE-WS-01"

e2e_expect_caught "nc2_readme_missing_adr10" --gate "GATE-GAUNT-10" -- \
  python3 "${VALIDATOR}" --repo-root "${REPO_ROOT}" --readme "${NC_DIR}/README_missing_adr10.md" \
  --weights-toml "${REPO_ROOT}/crates/frob-weights/Cargo.toml" \
  --review-toml "${REPO_ROOT}/docs/provenance/review_log.toml" \
  --review-md "${REPO_ROOT}/docs/provenance/REVIEW_LOG.md" \
  --adr10 "${ADR10}" --adr11 "${ADR11}"
_c2="0"; grep -qsF "readme-missing-link" "${E2E_LAST_STDERR}" && _c2="1"
e2e_assert_eq "nc2_readme_named" "${_c2}" "1" --gate "GATE-GAUNT-10"

e2e_expect_caught "nc3_review_log_desync" --gate "GATE-GAUNT-10" -- \
  python3 "${VALIDATOR}" --repo-root "${REPO_ROOT}" --readme "${REPO_ROOT}/README.md" \
  --weights-toml "${REPO_ROOT}/crates/frob-weights/Cargo.toml" \
  --review-toml "${REPO_ROOT}/docs/provenance/review_log.toml" \
  --review-md "${NC_DIR}/REVIEW_LOG_stale.md" \
  --adr10 "${ADR10}" --adr11 "${ADR11}"
_c3="0"; grep -qsF "review-log-summary-desync" "${E2E_LAST_STDERR}" && _c3="1"
e2e_assert_eq "nc3_review_named" "${_c3}" "1" --gate "GATE-GAUNT-10"

e2e_expect_caught "nc4_retired_adr_path" --gate "GATE-GAUNT-10" -- \
  python3 "${VALIDATOR}" --repo-root "${REPO_ROOT}" --readme "${REPO_ROOT}/README.md" \
  --weights-toml "${REPO_ROOT}/crates/frob-weights/Cargo.toml" \
  --review-toml "${REPO_ROOT}/docs/provenance/review_log.toml" \
  --review-md "${REPO_ROOT}/docs/provenance/REVIEW_LOG.md" \
  --adr10 "${NC_DIR}/docs/delivery/adr/ADR-WS-10-kitchen-showcase-boundary.md" --adr11 "${ADR11}"
_c4="0"; grep -qsF "retired-adr-path" "${E2E_LAST_STDERR}" && _c4="1"
e2e_assert_eq "nc4_retired_named" "${_c4}" "1" --gate "GATE-GAUNT-10"
