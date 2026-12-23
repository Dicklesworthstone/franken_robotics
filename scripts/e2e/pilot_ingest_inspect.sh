#!/usr/bin/env bash
# e2e: bead=N19c-01 milestone=M3 labels=frob-scene,frontier,habitat,m3,pilot gates=KILL-INGEST seed=0 timeout_s=600 needs=cpu plants=three-landmarks
#
# Twin-package checklist inspector pilot E2E verification (PILOT-HAB-03, N19c-01, WP-32, KILL-INGEST).
# Runs `tools/pilots/ingest_inspect` on labeled synthetic package skeletons (complete, three-landmarks
# negative control, missing-coverage, unstated-axis), checks `pilot_register`, `pilots complete`,
# `pilots fundable --bead N19c-04`, and `pilots fundable --package WP-32`.
#
# Private packages are inspected strictly inside the private root; zero private content is logged.
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (AGENTS.md Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

# Read only the public register and the two funding responses. No private
# manifest or package path is an argument to this check.
ingest_funding() {
  python3 -B - "$@" <<'PY'
import json
from pathlib import Path
import re
import sys
import tomllib

def require(ok, field):
    if not ok:
        sys.exit("PILOT-HAB-03: invalid " + field)

registry, digest, *reports = sys.argv[1:]
with open(registry, "rb") as stream:
    register = tomllib.load(stream)
require(register["schema"] == "frob.gauntlet.pilot/1", "register schema")
pilot, = (row for row in register["pilot"] if row["id"] == "PILOT-HAB-03")
require(pilot["bead"] == "N19c-01" and pilot["work_package"] == "WP-32", "owner")
require(sorted(pilot["gated_beads"]) ==
        ["BD-398", "N19c-02", "N19c-03", "N19c-04", "N19c-05", "N19c-07"], "gated beads")
require(pilot["protocol"]["path"] == "docs/pilots/hab-ingest-inspect.md"
        and pilot["protocol"]["blake3"] == digest, "frozen protocol")
fallback = pilot["fallback"]
require(fallback["kill_gate"] == "KILL-INGEST" and "N19c-06" in fallback["ships"], "surveyed proxy")
results = pilot.get("result", [])
for result in results:
    require(result["protocol_blake3"] == digest and result["site"] == "host"
            and result.get("synthetic") is False, "inspection provenance")
    require(re.fullmatch(r"blake3:[0-9a-f]{64}", result["receipt"]), "result receipt")
    require(result["verdict"] in ("falsifier-holds", "falsifier-rejected"), "inspection verdict")
if not results:
    require(pilot["status"] == "registered", "status before inspection")
decision = results[-1]["verdict"] if results else "registered"
require(pilot["status"] == decision, "status for latest inspection")
if not reports:
    print(decision, results[0]["receipt"] if results else "-")
    sys.exit(0)

bead, package = (json.loads(Path(file).read_bytes()) for file in reports)
fundable = decision == "falsifier-rejected"
expected = {"fundable": fundable, "reason": None if fundable else decision,
            "fallback": None if fundable else fallback["ships"],
            "kill_gate": None if fundable else fallback["kill_gate"]}
require(bead["bead"] == "N19c-04" and bead["work_package"] == package["work_package"] == "WP-32",
        "funding scope")
require(len(bead["mechanisms"]) == 1, "independence of N19c-04 from other lanes")
for name, report in (("N19c-04", bead), ("WP-32", package)):
    lane, = (m for m in report["mechanisms"] if "PILOT-HAB-03" in m["pilot_ids"])
    require(lane["pilot_ids"] == ["PILOT-HAB-03"] and lane["mechanism"] == pilot["mechanism"],
            name + " twin-package lane")
    for field, value in expected.items():
        require(lane[field] == value and type(lane[field]) is type(value), name + " lane " + field)
        if name == "N19c-04":
            require(bead[field] == value and type(bead[field]) is type(value), name + " " + field)
# A drone or dressing result can change the package verdict independently.
flags = [m["fundable"] for m in package["mechanisms"]]
require(all(type(flag) is bool for flag in flags), "mechanism flags")
require(package["status"] == ("Fundable" if all(flags) else "Partial" if any(flags) else "Blocked"),
        "WP-32 aggregate")
print(decision)
PY
}

# Expose the same check to the build-free regression tests.
if [ "${BASH_SOURCE[0]}" != "$0" ]; then
  return 0
fi

MEASURE_ONLY="0"
PASS_ARGS=()
for arg in "$@"; do
  if [ "$arg" = "--measure-only" ]; then
    MEASURE_ONLY="1"
  else
    PASS_ARGS=(${PASS_ARGS[@]+"${PASS_ARGS[@]}"} "$arg")
  fi
done

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] pilot_ingest_inspect.sh\n'
  exit 77
fi

cd "${E2E_REPO_ROOT}" || exit 2
e2e_init "pilot_ingest_inspect" "N19c-01" ${PASS_ARGS[@]+"${PASS_ARGS[@]}"}
e2e_gate "KILL-INGEST"

frob_disk_preflight "${E2E_WORK_DIR}" "1"

TOOL_MANIFEST="${E2E_REPO_ROOT}/tools/pilots/ingest_inspect/Cargo.toml"
CHECKLIST="${E2E_REPO_ROOT}/docs/pilots/hab-ingest-inspect.md"
FIXTURES="${E2E_REPO_ROOT}/tools/pilots/ingest_inspect/fixtures"
TARGET_BASE="$(frob_target_dir "frob-n19c-01-${E2E_RUN_ID}")"
CARGO_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${CARGO_TARGET_DIR:-${TARGET_BASE}/tool}}"
frob_disk_preflight "${CARGO_DIR}" 1
mkdir -p "${CARGO_DIR}"

# ---------------------------------------------------------------------------
# Planted negative-control lane (`--verify-plants`)
# ---------------------------------------------------------------------------
if e2e_plant "three-landmarks"; then
  e2e_step "plant_three_landmarks" "Planted 3-landmark skeleton must be rejected by the inspector (CX-184)"
  TOOL_BIN="${FROB_INGEST_INSPECT_BIN:-${CARGO_DIR}/release/ingest_inspect_pilot}"
  if [ ! -x "${TOOL_BIN}" ]; then
    e2e_cmd --name "cargo_build_ingest_inspect_plant" -- \
      env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
      "RUSTUP_TOOLCHAIN=${RUSTUP_TOOLCHAIN:-nightly-2026-08-31}" \
      cargo build --locked --offline -j 2 --release --manifest-path "${TOOL_MANIFEST}"
  fi
  e2e_cmd --name "plant_three_landmarks_run" -- \
    "${TOOL_BIN}" "${FIXTURES}/three_landmarks.json" --checklist "${CHECKLIST}" --json
  # Plant expects the broken 3-landmark skeleton to falsely pass; the real inspector returns falsifier-holds.
  e2e_assert_json "plant_three-landmarks_not_rejected" "/verdict" "falsifier-rejected" --gate "KILL-INGEST" --cx "CX-184"
  exit 0
fi

# ---------------------------------------------------------------------------
# Step 1: Unit tests for ingest_inspect
# ---------------------------------------------------------------------------
e2e_step "preregistration" "Check the frozen checklist before reading any skeleton"
REGISTRY_REL="crates/frob-conformance/registry/pilots.toml"
REGISTRY="${E2E_REPO_ROOT}/${REGISTRY_REL}"
CHECKLIST_COMMIT="$(git -C "${E2E_REPO_ROOT}" log --diff-filter=A --format=%H -- docs/pilots/hab-ingest-inspect.md | tail -n 1)"
if [ -z "${CHECKLIST_COMMIT}" ]; then
  e2e_assert_eq "checklist_history" missing committed
  exit 1
fi
FROZEN="blake3:$(git -C "${E2E_REPO_ROOT}" show "${CHECKLIST_COMMIT}:docs/pilots/hab-ingest-inspect.md" | b3sum --no-names)"
CURRENT="blake3:$(b3sum --no-names "${CHECKLIST}")"
e2e_assert_digest_eq "checklist_unchanged" "${CURRENT#blake3:}" "${FROZEN#blake3:}"
if ! registration=$(ingest_funding "$REGISTRY" "$FROZEN"); then
  e2e_assert_eq "pilot_registration" invalid valid
  exit 1
fi
read -r decision first_receipt <<<"$registration"
before=HEAD
if [ "$first_receipt" != "-" ]; then
  before=$(git -C "$E2E_REPO_ROOT" log --reverse --format=%H -S"$first_receipt" -- "$REGISTRY_REL" | sed -n '1p')
  if [ -z "$before" ] || [ "$before" = "$CHECKLIST_COMMIT" ]; then
    e2e_assert_eq "first_result_commit" missing_or_simultaneous after_checklist
    exit 1
  fi
fi
e2e_cmd --name "checklist_before_result" -- git -C "${E2E_REPO_ROOT}" merge-base --is-ancestor "${CHECKLIST_COMMIT}" "$before"
e2e_assert_eq "checklist_is_ancestor" "${E2E_LAST_EXIT}" "0" --gate "KILL-INGEST"

e2e_step "unit_tests" "Run ingest_inspect tests for geometry, evidence, verdicts, privacy and digests"
e2e_cmd --name "cargo_test_ingest_inspect" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
  "RUSTUP_TOOLCHAIN=${RUSTUP_TOOLCHAIN:-nightly-2026-08-31}" \
  cargo test --locked --offline -j 2 --manifest-path "${TOOL_MANIFEST}" -- --test-threads=1
e2e_assert_eq "unit_tests_exit" "${E2E_LAST_EXIT}" "0" --gate "KILL-INGEST"

# ---------------------------------------------------------------------------
# Step 2: Synthetic skeleton inspections & planted three-landmarks control
# ---------------------------------------------------------------------------
e2e_step "synthetic_skeletons" "Inspect synthetic complete, three-landmarks (control), missing-coverage, and unstated-axis skeletons"
TOOL_BIN="${FROB_INGEST_INSPECT_BIN:-${CARGO_DIR}/release/ingest_inspect_pilot}"
if [ ! -x "${TOOL_BIN}" ]; then
  e2e_cmd --name "cargo_build_ingest_inspect" -- \
    env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
    "RUSTUP_TOOLCHAIN=${RUSTUP_TOOLCHAIN:-nightly-2026-08-31}" \
    cargo build --locked --offline -j 2 --release --manifest-path "${TOOL_MANIFEST}"
  e2e_assert_eq "build_tool_exit" "${E2E_LAST_EXIT}" "0" --gate "KILL-INGEST"
fi

e2e_cmd --name "skeleton_complete" -- "${TOOL_BIN}" "${FIXTURES}/complete.json" --checklist "${CHECKLIST}" --json
e2e_assert_eq "complete_exit" "${E2E_LAST_EXIT}" "0" --gate "KILL-INGEST"
e2e_assert_json "complete_synthetic" "/synthetic" "true" --gate "KILL-INGEST"
e2e_assert_json "inspected_checklist" "/checklist_blake3" "$FROZEN" --gate "KILL-INGEST"
e2e_assert_json "complete_verdict" "/verdict" "falsifier-rejected" --gate "KILL-INGEST"
e2e_assert_json "complete_rec" "/recommendation" "importer-first" --gate "KILL-INGEST"
e2e_assert_json "complete_scale" "/scale_label" "witnessed" --gate "KILL-INGEST"
TETRA_RATIO="$(e2e_get /tetra_ratio)"
e2e_metric "tetra_ratio" "${TETRA_RATIO}" "ratio" ">=" "0.01" --gate "KILL-INGEST"
# Orthogonal unit edges give V=1/6 and L=sqrt(2). The tool prints six decimals.
e2e_assert_close "unit_tetrahedron" "$TETRA_RATIO" 0.058925565098879 abs 0.0000005 ratio --gate "KILL-INGEST"

# Remove one label without moving any of the four points. Geometry alone
# must not fund the importer.
UNLABELLED="${E2E_WORK_DIR}/unlabelled.json"
python3 - "${FIXTURES}/complete.json" "${UNLABELLED}" <<'PY'
import json
import sys
with open(sys.argv[1], encoding="utf-8") as source:
    skeleton = json.load(source)
skeleton["landmarks"]["points"][0].pop("id")
with open(sys.argv[2], "w", encoding="utf-8") as out:
    json.dump(skeleton, out)
PY
e2e_cmd --name "skeleton_unlabelled" -- "${TOOL_BIN}" "${UNLABELLED}" --checklist "${CHECKLIST}" --json
e2e_assert_json "unlabelled_item" "/items/1/verdict" "absent" --gate "KILL-INGEST"
e2e_assert_json "unlabelled_rec" "/recommendation" "upstream-first" --gate "KILL-INGEST"

# Only synthetic markers here. The harness records the command itself.
for failure in missing extra; do
  marker="${E2E_WORK_DIR}/PRIVATE_SENTINEL_${failure}"
  if [ "${failure}" = missing ]; then
    e2e_cmd --name "missing_package" --expect-exit 2 -- "${TOOL_BIN}" "${marker}" --json
  else
    e2e_cmd --name "unexpected_argument" --expect-exit 3 -- "${TOOL_BIN}" "${FIXTURES}/complete.json" "${marker}" --json
  fi
  diagnostic_ok=0
  if [ ! -s "${E2E_LAST_STDOUT}" ] && grep -q '^ingest_inspect_pilot: ' "${E2E_LAST_STDERR}" \
      && ! grep -qF 'PRIVATE_SENTINEL' "${E2E_LAST_STDERR}"; then
    diagnostic_ok=1
  fi
  e2e_assert_eq "${failure}_path_redacted" "${diagnostic_ok}" "1" --gate "KILL-INGEST"
done

e2e_cmd --name "skeleton_three_landmarks" -- "${TOOL_BIN}" "${FIXTURES}/three_landmarks.json" --checklist "${CHECKLIST}" --json
e2e_assert_eq "three_landmarks_exit" "${E2E_LAST_EXIT}" "0" --gate "KILL-INGEST"
e2e_assert_json "three_landmarks_verdict" "/verdict" "falsifier-holds" --gate "KILL-INGEST" --cx "CX-184"
e2e_assert_json "three_landmarks_rec" "/recommendation" "upstream-first" --gate "KILL-INGEST" --cx "CX-184"
e2e_assert_json "three_landmarks_item" "/items/1/verdict" "absent" --gate "KILL-INGEST" --cx "CX-184"

e2e_cmd --name "skeleton_missing_coverage" -- "${TOOL_BIN}" "${FIXTURES}/missing_coverage.json" --checklist "${CHECKLIST}" --json
e2e_assert_eq "missing_coverage_exit" "${E2E_LAST_EXIT}" "0" --gate "KILL-INGEST"
e2e_assert_json "missing_coverage_verdict" "/verdict" "falsifier-holds" --gate "KILL-INGEST"
e2e_assert_json "missing_coverage_rec" "/recommendation" "upstream-first" --gate "KILL-INGEST"
e2e_assert_json "missing_coverage_item" "/items/3/verdict" "absent" --gate "KILL-INGEST"

e2e_cmd --name "skeleton_unstated_axis" -- "${TOOL_BIN}" "${FIXTURES}/unstated_axis.json" --checklist "${CHECKLIST}" --json
e2e_assert_eq "unstated_axis_exit" "${E2E_LAST_EXIT}" "0" --gate "KILL-INGEST"
e2e_assert_json "unstated_axis_item" "/items/4/verdict" "ambiguous" --gate "KILL-INGEST"
e2e_assert_json "unstated_axis_rec" "/recommendation" "importer-first" --gate "KILL-INGEST"

if [ "${MEASURE_ONLY}" = "1" ]; then
  e2e_skip "Native pilot_register and fundable checks require the central lane"
  exit 77
fi

# ---------------------------------------------------------------------------
# Step 3: Native pilot register, completeness, and WP-32 / N19c-04 funding checks
# ---------------------------------------------------------------------------
e2e_step "register_and_funding" "Run pilot_register tests and pilots complete/fundable queries for N19c-04 and WP-32"
CONF_TARGET="${TARGET_BASE}/conformance"
frob_disk_preflight "${CONF_TARGET}" 5
mkdir -p "${CONF_TARGET}"
PILOTS_CMD=(env "CARGO_TARGET_DIR=${CONF_TARGET}" "CARGO_BUILD_BUILD_DIR=${CONF_TARGET}"
  "RUSTUP_TOOLCHAIN=${RUSTUP_TOOLCHAIN:-nightly-2026-08-31}"
  cargo run --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" --offline -j 2 -p frob-conformance --example pilots --)

e2e_cmd --name "pilot_register_test" -- \
  env "CARGO_TARGET_DIR=${CONF_TARGET}" "CARGO_BUILD_BUILD_DIR=${CONF_TARGET}" \
  "RUSTUP_TOOLCHAIN=${RUSTUP_TOOLCHAIN:-nightly-2026-08-31}" \
  cargo test --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" --offline -j 2 -p frob-conformance --test pilot_register
e2e_assert_eq "pilot_register_exit" "${E2E_LAST_EXIT}" "0" --gate "KILL-INGEST"

e2e_cmd --name "pilots_complete" -- "${PILOTS_CMD[@]}" complete --root "${E2E_REPO_ROOT}" --json
e2e_assert_eq "pilots_complete_exit" "${E2E_LAST_EXIT}" "0" --gate "KILL-INGEST"

e2e_cmd --name "fundable_n19c_04" -- "${PILOTS_CMD[@]}" fundable --root "${E2E_REPO_ROOT}" --bead N19c-04 --json
e2e_assert_eq "fundable_n19c_04_exit" "${E2E_LAST_EXIT}" "0" --gate "KILL-INGEST"
e2e_assert_json "fundable_n19c_04_bead" "/bead" "N19c-04" --gate "KILL-INGEST"
e2e_assert_json "fundable_n19c_04_pilot" "/mechanisms/0/pilot_ids/0" "PILOT-HAB-03" --gate "KILL-INGEST"
bead_report="$E2E_LAST_STDOUT"

e2e_cmd --name "fundable_wp_32" -- "${PILOTS_CMD[@]}" fundable --root "${E2E_REPO_ROOT}" --package WP-32 --json
e2e_assert_eq "fundable_wp_32_exit" "${E2E_LAST_EXIT}" "0" --gate "KILL-INGEST"
e2e_assert_json "fundable_wp_32_package" "/work_package" WP-32 --gate "KILL-INGEST"
if ! observed=$(ingest_funding "$REGISTRY" "$FROZEN" "$bead_report" "$E2E_LAST_STDOUT"); then
  observed=invalid
fi
e2e_assert_eq "twin_funding_decision" "$observed" "$decision" --gate "KILL-INGEST"

e2e_cmd --name "surveyed_proxy" -- "${PILOTS_CMD[@]}" fundable --root "${E2E_REPO_ROOT}" --bead N19c-06 --json
e2e_assert_eq "surveyed_proxy_exit" "${E2E_LAST_EXIT}" "0" --gate "KILL-INGEST"
e2e_assert_json "surveyed_proxy_key" /bead N19c-06 --gate "KILL-INGEST"
e2e_assert_json "surveyed_proxy_available" /fundable true --gate "KILL-INGEST"
