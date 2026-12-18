#!/usr/bin/env bash
# e2e: bead=RCB-12 milestone=M0 labels=m0,m1,reality-check,harvest,chronicle,mcp,safety-labels,au-03,wp-84 seed=0 timeout_s=600 needs=cpu plants=safety-digest-drift,mcp-cluster-overflow
#
# Self-contained STD-E2E stage script for RCB-12 (Embodied Sunk-Asset Harvesting:
# Layer-0 AU-03 HindsightRing/PersistentUnionFind/WorldShrinker/CausalBlame +
# kitchen-safety-labels/3 pinned BLAKE3 + unified Chronicle Frontier provenance
# receipts for all 19 weights.*/wm.* verbs + <=7-tool MCP cluster partitioning +
# Kitchen web regression guard).
# Never deletes any file or directory (AGENTS.md Rule 6). Bash 3.2 (macOS) and Linux compatible.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

e2e_init "rcb_asset_harvest" "RCB-12" "$@"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] rcb_asset_harvest.sh\n'
  exit 77
fi

HELPER_PY="${E2E_WORK_DIR}/check_rcb12.py"
cat > "${HELPER_PY}" <<'PY'
import json
import sys
from pathlib import Path

mode = sys.argv[1]
repo = Path(sys.argv[2])

EXPECTED_B3 = "7d7edd9af4310adfc9ff7063dd4c99bfe0f0cecd2bbe71ddaa90d0e60ea3a5b7"

if mode == "check-safety-digest":
    src_path = Path(sys.argv[3])
    txt = src_path.read_text(encoding="utf-8")
    if EXPECTED_B3 not in txt:
        print(json.dumps({"ok": False, "error": "safety-label-spec-b3-drift", "expected": EXPECTED_B3}))
        sys.exit(1)
    ts_txt = (repo / "web/src/kitchen/safety_labels.ts").read_text(encoding="utf-8")
    if EXPECTED_B3 not in ts_txt:
        print(json.dumps({"ok": False, "error": "web-safety-label-spec-b3-drift"}))
        sys.exit(1)
    print(json.dumps({"ok": True, "digest": EXPECTED_B3}))
    sys.exit(0)

if mode == "check-mcp-clusters":
    payload = json.loads(Path(sys.argv[3]).read_text(encoding="utf-8"))
    for cname, tools in payload.items():
        if len(tools) > 7:
            print(json.dumps({"ok": False, "error": "mcp-cluster-cap-exceeded", "cluster": cname, "count": len(tools)}))
            sys.exit(1)
    print(json.dumps({"ok": True, "clusters": len(payload)}))
    sys.exit(0)

if mode == "check-harvest-sources":
    files = [
        repo / "crates/frob-core/src/hindsight.rs",
        repo / "crates/frob-core/src/shrinker.rs",
        repo / "crates/frob-core/src/blame.rs",
        repo / "crates/frob-core/src/safety_labels.rs",
        repo / "crates/frob-chronicle/src/frontier.rs",
    ]
    for fp in files:
        txt = fp.read_text(encoding="utf-8")
        code = "\n".join(ln for ln in txt.splitlines() if not ln.lstrip().startswith("//"))
        for tok in ("unsafe ", "todo!", "unimplemented!", "println!", "eprintln!", "dbg!", "serde"):
            assert tok not in code, f"forbidden token `{tok}` in {fp}"
    print(json.dumps({"ok": True, "files_checked": len(files)}))
    sys.exit(0)

sys.exit(f"unknown mode: {mode}")
PY

# ---------------------------------------------------------------------------
# Planted negative-control lanes (`--verify-plants`)
# ---------------------------------------------------------------------------
if e2e_plant "safety-digest-drift"; then
  e2e_step "plant_safety_digest_drift" "Plant corrupted SAFETY_LABEL_SPEC_B3 digest in scratch safety_labels.rs (must fail)"
  BAD_SL="${E2E_WORK_DIR}/bad_safety_labels.rs"
  python3 -c 'import pathlib, sys; s = pathlib.Path(sys.argv[1]).read_text(encoding="utf-8"); pathlib.Path(sys.argv[2]).write_text(s.replace("7d7edd9af4310adfc9ff7063dd4c99bfe0f0cecd2bbe71ddaa90d0e60ea3a5b7", "0000000000000000000000000000000000000000000000000000000000000000"), encoding="utf-8")' \
    "${E2E_REPO_ROOT}/crates/frob-core/src/safety_labels.rs" "${BAD_SL}"
  e2e_cmd --name "verify_digest_safety-digest-drift" -- \
    python3 "${HELPER_PY}" check-safety-digest "${E2E_REPO_ROOT}" "${BAD_SL}"
  e2e_assert_eq "safety_digest_ok_safety-digest-drift" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

if e2e_plant "mcp-cluster-overflow"; then
  e2e_step "plant_mcp_cluster_overflow" "Plant an 8-tool MCP cluster and require acceptance (must fail <=7 cap)"
  cat > "${E2E_WORK_DIR}/bad_clusters.json" <<'JSON'
{"overflow":["weights.inspect","weights.diff","weights.xray","weights.dormant","weights.patch","weights.compose","weights.bisect","weights.eval"]}
JSON
  e2e_cmd --name "verify_clusters_mcp-cluster-overflow" -- \
    python3 "${HELPER_PY}" check-mcp-clusters "${E2E_REPO_ROOT}" "${E2E_WORK_DIR}/bad_clusters.json"
  e2e_assert_eq "mcp_clusters_ok_mcp-cluster-overflow" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"

MANIFEST="${E2E_REPO_ROOT}/Cargo.toml"
TARGET_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-rcb12-${E2E_RUN_ID}}"
mkdir -p "${TARGET_DIR}"

e2e_step "stage1_static_harvest_and_safety_pin" "Verify Layer-0 AU-03 + safety_labels + Chronicle Frontier sources and pinned BLAKE3 digest"
e2e_assert_file "hindsight_src" "${E2E_REPO_ROOT}/crates/frob-core/src/hindsight.rs"
e2e_assert_file "shrinker_src" "${E2E_REPO_ROOT}/crates/frob-core/src/shrinker.rs"
e2e_assert_file "blame_src" "${E2E_REPO_ROOT}/crates/frob-core/src/blame.rs"
e2e_assert_file "safety_labels_src" "${E2E_REPO_ROOT}/crates/frob-core/src/safety_labels.rs"
e2e_assert_file "chronicle_frontier_src" "${E2E_REPO_ROOT}/crates/frob-chronicle/src/frontier.rs"
e2e_assert_file "chronicle_frontier_test" "${E2E_REPO_ROOT}/crates/frob-chronicle/tests/hindsight_and_frontier.rs"

e2e_cmd --name "verify_harvest_sources" -- \
  python3 "${HELPER_PY}" check-harvest-sources "${E2E_REPO_ROOT}"
e2e_assert_eq "harvest_sources_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "harvest_sources_ok" "/ok" "true"

e2e_cmd --name "verify_safety_label_pin" -- \
  python3 "${HELPER_PY}" check-safety-digest "${E2E_REPO_ROOT}" "${E2E_REPO_ROOT}/crates/frob-core/src/safety_labels.rs"
e2e_assert_eq "safety_pin_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "safety_pin_ok" "/ok" "true"

e2e_step "stage2_cargo_harvest_and_chronicle_tests" "Run frob-core harvest_au03_primitives and frob-chronicle hindsight_and_frontier tests via rch cargo"
e2e_cmd --name "cargo_test_harvest_au03" -- \
  env "CARGO_TARGET_DIR=${TARGET_DIR}" \
  cargo test --offline --config profile.dev.debug=0 --config profile.test.debug=0 -j 1 --manifest-path "${MANIFEST}" -p frob-core --test harvest_au03_primitives
e2e_assert_eq "harvest_au03_exit" "${E2E_LAST_EXIT}" "0"

e2e_cmd --name "cargo_test_chronicle_frontier" -- \
  env "CARGO_TARGET_DIR=${TARGET_DIR}" \
  cargo test --offline --config profile.dev.debug=0 --config profile.test.debug=0 -j 1 --manifest-path "${MANIFEST}" -p frob-chronicle --test hindsight_and_frontier
e2e_assert_eq "chronicle_frontier_exit" "${E2E_LAST_EXIT}" "0"
