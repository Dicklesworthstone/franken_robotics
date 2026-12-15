#!/usr/bin/env bash
# Exercise the real D-6 / D-10 / D-17 scratch plants and receipt parser without building.
# Receipt inputs here are synthetic parser cases, never gate evidence.
set -euo pipefail
# shellcheck source=scripts/e2e/doctrine_funding.sh
source "$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)/doctrine_funding.sh"
E2E_WORK_DIR="$(mktemp -d "$(frob_scratch_dir doctrine-funding-test.XXXXXXXX)")"

for plant in five-active-moonshots frontier-empty-pilot unknown-pilot-id \
  ceiling-changed-after-result claim-above-ceiling nested-factor-sets \
  experiment-no-comparator tie-ships-specialized moonshot-on-m3-critical-path; do
  _apply_plant_python "$(_make_scratch_tree "$plant")" "$plant"
done

python3 -B - "$E2E_REPO_ROOT" "$E2E_WORK_DIR" <<'PY'
import json, sys, tomllib
from pathlib import Path

repo, work = map(Path, sys.argv[1:])
sys.path.insert(0, str(repo / "tools/oracle/design_canon"))
from blake3_ref import hash_hex

pairs = [
    ("five-active-moonshots", "registries/ev_matrix.toml"),
    ("frontier-empty-pilot", "crates/frob-conformance/registry/constructions.toml"),
    ("unknown-pilot-id", "crates/frob-conformance/registry/constructions.toml"),
    ("ceiling-changed-after-result", "crates/frob-conformance/registry/pilots.toml"),
    ("claim-above-ceiling", "crates/frob-conformance/registry/speed_comparisons.toml"),
    ("nested-factor-sets", "crates/frob-conformance/registry/speed_comparisons.toml"),
    ("experiment-no-comparator", "crates/frob-conformance/registry/method_experiments.toml"),
    ("tie-ships-specialized", "crates/frob-conformance/registry/method_experiments.toml"),
]

hashes = []
for mode, rel in pairs:
    p = work / f"tree_{mode}" / rel
    raw = p.read_bytes()
    tomllib.loads(raw.decode("utf-8"))
    h = hash_hex(raw)
    orig = repo / rel
    if orig.is_file():
        assert h != hash_hex(orig.read_bytes()), f"{mode} did not alter {rel}"
    hashes.append(h)

assert len(set(hashes)) == 8, f"expected 8 distinct plant hashes, got {len(set(hashes))}"

# Verify five-active-moonshots activates MQ-01..MQ-05 with ADR set.
ev = tomllib.loads((work / "tree_five-active-moonshots/registries/ev_matrix.toml").read_text())
active_ids = sorted(q["id"] for q in ev["moonshot_queue"] if q["state"] == "active")
assert active_ids == ["MQ-01", "MQ-02", "MQ-03", "MQ-04", "MQ-05"], active_ids

# Verify ceiling-changed-after-result preserves pilots.previous.toml.
prev = work / "tree_ceiling-changed-after-result/crates/frob-conformance/registry/pilots.previous.toml"
assert prev.read_bytes() == (repo / "crates/frob-conformance/registry/pilots.toml").read_bytes()

# Verify moonshot-on-m3-critical-path writes 3 valid JSONL lines.
lines = (work / "tree_moonshot-on-m3-critical-path/.beads/issues.jsonl").read_text().splitlines()
assert len(lines) == 3 and all(json.loads(ln)["id"] for ln in lines)

# Build synthetic receipt parser test cases (including paths with spaces).
rdir = work / "receipts with spaces"
rdir.mkdir()
ev_h = hash_hex((repo / "registries/ev_matrix.toml").read_bytes())
c_h = hash_hex((repo / "crates/frob-conformance/registry/constructions.toml").read_bytes())
p_h = hash_hex((repo / "crates/frob-conformance/registry/pilots.toml").read_bytes())

for case in ("clean", "tampered-name", "hash-mismatch"):
    entries = [
        {"id": "doctrine:d6", "outcome": "pass", "measured": {"name": "ev_matrix_blake3", "value": ev_h}},
        {"id": "doctrine:d10", "outcome": "pass", "measured": {"name": "pilots_blake3", "value": p_h}},
        {"id": "doctrine:d17", "outcome": "pass", "measured": {"name": "constructions_blake3", "value": c_h}},
    ]
    if case == "hash-mismatch":
        entries[0]["measured"]["value"] = "0" * 64
    raw = json.dumps({"tier": "G0", "filter": "d6 d10 d17", "entries": entries}).encode()
    rpath = rdir / (("0" * 64 if case == "tampered-name" else hash_hex(raw)) + ".json")
    rpath.write_bytes(raw)
    (work / f"stdout_{case}").write_text(
        f"doctrine_funding_summary: milestone=M0 active_moonshots=0 cap=4 queue_items=21 "
        f"d6_failing=0 d10_failing=0 d17_failing=0 ev_matrix_blake3={ev_h} "
        f"constructions_blake3={c_h} pilots_blake3={p_h}\n"
        f"doctrine_ceilings: case1=13.47 case2=6.67 case3=1.464\n"
        f"receipt: {rpath}\n"
    )
PY

receipts="$E2E_WORK_DIR/receipts with spaces"
read -r ms act cap qi f6 f10 f17 evh ch ph _sc _me c1 c2 c3 < <(
  _extract_funding_fields "$E2E_WORK_DIR/stdout_clean" "$receipts" "$E2E_REPO_ROOT")
[[ "$ms" = M0 && "$act" = 0 && "$cap" = 4 && "$qi" = 21 && "$f6" = 0 && "$f10" = 0 && "$f17" = 0 ]]
[[ -n "$evh" && -n "$ch" && -n "$ph" && "$c1" = 13.47 && "$c2" = 6.67 && "$c3" = 1.464 ]]

expect_rejection() {
  if "$@"; then
    printf 'Unexpected success: %s\n' "$*" >&2
    exit 1
  fi
}
expect_rejection _extract_funding_fields "$E2E_WORK_DIR/stdout_tampered-name" "$receipts" "$E2E_REPO_ROOT"
expect_rejection _extract_funding_fields "$E2E_WORK_DIR/stdout_hash-mismatch" "$receipts" "$E2E_REPO_ROOT"
expect_rejection _extract_funding_fields "$E2E_WORK_DIR/stdout_clean" "$E2E_WORK_DIR" "$E2E_REPO_ROOT"
expect_rejection _extract_funding_fields "$E2E_WORK_DIR/stdout_clean" "$receipts" "$E2E_WORK_DIR/tree_five-active-moonshots"

# Verify libtest inline prefix (`test ... ... doctrine_funding_summary:`) AND panic-echoed
# identical summary line parse cleanly, while conflicting summary lines are rejected.
sed 's/^doctrine_funding_summary:/test doctrine_funding_tests::d6_d10_d17_committed_funding_and_receipt ... doctrine_funding_summary:/' \
  "$E2E_WORK_DIR/stdout_clean" > "$E2E_WORK_DIR/stdout_prefixed"
read -r pms pact pcap pqi pf6 pf10 pf17 pevh pch pph _psc _pme pc1 pc2 pc3 < <(
  _extract_funding_fields "$E2E_WORK_DIR/stdout_prefixed" "$receipts" "$E2E_REPO_ROOT")
[[ "$pms" = M0 && "$pact" = 0 && "$pcap" = 4 && "$pqi" = 21 && "$pf6" = 0 && "$pf10" = 0 && "$pf17" = 0 ]]
[[ "$pevh" = "$evh" && "$pch" = "$ch" && "$pph" = "$ph" && "$pc1" = 13.47 && "$pc2" = 6.67 && "$pc3" = 1.464 ]]

{
  cat "$E2E_WORK_DIR/stdout_prefixed"
  grep '^doctrine_funding_summary:' "$E2E_WORK_DIR/stdout_clean"
} > "$E2E_WORK_DIR/stdout_echoed_panic"
read -r ems eact _ecap eqi ef6 ef10 ef17 eevh ech eph _esc _eme ec1 ec2 ec3 < <(
  _extract_funding_fields "$E2E_WORK_DIR/stdout_echoed_panic" "$receipts" "$E2E_REPO_ROOT")
[[ "$ems" = M0 && "$eact" = 0 && "$eqi" = 21 && "$ef6" = 0 && "$ef10" = 0 && "$ef17" = 0 ]]
[[ "$eevh" = "$evh" && "$ech" = "$ch" && "$eph" = "$ph" && "$ec1" = 13.47 && "$ec2" = 6.67 && "$ec3" = 1.464 ]]

{
  cat "$E2E_WORK_DIR/stdout_clean"
  sed 's/d6_failing=0/d6_failing=1/' "$E2E_WORK_DIR/stdout_clean" | grep '^doctrine_funding_summary:'
} > "$E2E_WORK_DIR/stdout_conflicting"
expect_rejection _extract_funding_fields "$E2E_WORK_DIR/stdout_conflicting" "$receipts" "$E2E_REPO_ROOT"

# Static hygiene checks against STD-E2E lib.sh contract and --verify-plants rules.
SCRIPT_PATH="${E2E_REPO_ROOT}/scripts/e2e/doctrine_funding.sh"
if grep -E 'e2e_metric.*--(threshold|op|eq)\b' "${SCRIPT_PATH}" >/dev/null; then
  printf 'FAIL: doctrine_funding.sh uses unsupported --threshold/--op/--eq flags on e2e_metric\n' >&2
  exit 1
fi
grep -F 'doctrine_funding_tests::d6_d10_d17_committed_funding_and_receipt' "${SCRIPT_PATH}" >/dev/null
# shellcheck disable=SC2016
grep -F 'e2e_expect_caught "${plant_name}" --gate "${gate_id}" --' "${SCRIPT_PATH}" >/dev/null
# shellcheck disable=SC2016
grep -F 'e2e_assert_eq "${plant_name}:plant_active"' "${SCRIPT_PATH}" >/dev/null

printf 'PASS D-6/D-10/D-17 plants (9), distinct hashes (8), receipt parser cases (8), hygiene checks (4)\n'
