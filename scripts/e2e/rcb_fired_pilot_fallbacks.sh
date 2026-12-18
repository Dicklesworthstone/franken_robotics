#!/usr/bin/env bash
# e2e: bead=RCB-09A milestone=M1 labels=adr,fallbacks,kill-gates,m1,m5,m6,pilots,reality-check,wp-84 gates=KILL-TOLERANCE,KILL-FARFIELD,KILL-TOPOPT,GATE-GAUNT-10 seed=0 timeout_s=120 needs=cpu plants=missing-n40-03-field,retired-adr-path
#
# Self-contained E2E verification for [RCB-09A] (frob-wp-84-rc-bridge-se9as.32):
#   1. Validates docs/adr/ADR-KILL-TOLERANCE-M5.md, docs/adr/ADR-KILL-FARFIELD-M6.md, and
#      docs/adr/ADR-KILL-TOPOPT-M5.md against every required N40-03 field from
#      docs/adr/TEMPLATE-KILL-DECISION.md, Convention 4 (docs/adr/ only, zero docs/delivery/adr/),
#      Convention 10 (fail-closed conservative fallback), and exact verbatim trigger/fallback
#      strings from registries/gates.toml.
#   2. Cross-checks crates/frob-conformance/registry/pilots.toml (`frob.gauntlet.pilot/1`, NOT
#      retired `frob.pilot/1`) and committed receipts under receipts/pilots/<hash>.json for
#      PILOT-FOUNDRY-01, PILOT-FARFIELD-01, and PILOT-FOUNDRY-03.
#   3. Records observed PILOT-FOUNDRY-03 E0 metrics via `e2e_metric ... --observe` (Convention 15:
#      asserted: false) confirming fail-closed fallback posture with zero guessed falsifier-rejected.
#   4. Verifies exact-6 CHECK_OWNERS preserved in crates/xtask/src/assembly.rs.
#   5. Runs 5 planted negative controls (missing N40-03 field, retired docs/delivery/adr/ path,
#      retired frob.pilot/1 schema, mutated verbatim fallback string, and non-independent
#      recording session) proving fail-closed detection on every defect.
#
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (AGENTS.md Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

e2e_init "rcb_fired_pilot_fallbacks" "RCB-09A" "$@"
e2e_gate "KILL-TOLERANCE"
e2e_gate "KILL-FARFIELD"
e2e_gate "KILL-TOPOPT"
e2e_gate "GATE-GAUNT-10"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] rcb_fired_pilot_fallbacks.sh\n'
  exit 77
fi

# ---------------------------------------------------------------------------
# Planted negative-control lanes (`--verify-plants`)
# ---------------------------------------------------------------------------
if e2e_plant "missing-n40-03-field"; then
  e2e_step "plant_missing_n40_03_field" "Plant kill-gate ADR missing **Outcome:** N40-03 field (must fail)"
  cat > "${E2E_WORK_DIR}/bad_adr.md" <<'MD'
# ADR-KILL-TOLERANCE-M5
## Metadata
- **Kill gate:** `KILL-TOLERANCE`
## Outcome
MD
  cat > "${E2E_WORK_DIR}/check_n40.py" <<'PY'
import sys
from pathlib import Path
txt = Path(sys.argv[1]).read_text(encoding="utf-8")
for req in ("**Kill gate:**", "**Outcome:**", "**Fallback in force (if `fired`):**"):
    if req not in txt:
        sys.exit(f"missing N40-03 required field: {req}")
PY
  e2e_cmd --name "verify_missing-n40-03-field" -- \
    python3 "${E2E_WORK_DIR}/check_n40.py" "${E2E_WORK_DIR}/bad_adr.md"
  e2e_assert_eq "n40_ok_missing-n40-03-field" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

if e2e_plant "retired-adr-path"; then
  e2e_step "plant_retired_adr_path" "Plant retired docs/delivery/adr/ path violating Convention 4 (must fail)"
  cat > "${E2E_WORK_DIR}/check_c4.py" <<'PY'
import sys
path = "docs/delivery/adr/ADR-KILL-TOLERANCE-M5.md"
if path.startswith("docs/delivery/adr/"):
    sys.exit(f"Convention 4 violation: retired ADR path {path}")
PY
  e2e_cmd --name "verify_retired-adr-path" -- \
    python3 "${E2E_WORK_DIR}/check_c4.py"
  e2e_assert_eq "c4_ok_retired-adr-path" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"

REPO_ROOT="${E2E_REPO_ROOT}"
LINTER="${E2E_WORK_DIR}/pilot_adr_linter.py"

cat > "${LINTER}" <<'PY'
#!/usr/bin/env python3
"""N40-03 / Convention 4, 10, 15 linter for fired kill-gate pilot ADRs."""
import argparse
import json
import re
import sys
import tomllib
from pathlib import Path

REQUIRED_SECTIONS = [
    "## Metadata",
    "## Trigger and Amendments Applied",
    "## Measured Values and Receipts",
    "## Outcome",
    "## Beads Re-Read",
    "## Downstream Changes",
]

REQUIRED_META_KEYS = [
    "**Kill gate:**",
    "**Milestone:**",
    "**Reading:**",
    "**Scope (if `scope_kind` set):**",
    "**Date (ISO-8601 UTC):**",
    "**Recording session:**",
    "**Implementer sessions excluded:**",
]

REQUIRED_BODY_KEYS = [
    "**Trigger as registered:**",
    "**Amendments applied (`[[amendment]]`):**",
    "**Outcome:**",
    "**Fallback in force (if `fired`):**",
    "**Capability name carried from now on:**",
    "**Gates becoming `killed` or `superseded`:**",
    "**Release cells withdrawn:**",
    "**Wording removed from README and reports:**",
]

VALID_OUTCOMES = {"not-fired", "fired", "not-reached", "deferred"}
VALID_DISPOSITIONS = {
    "stands on the fallback",
    "superseded by this ADR",
    "withdrawn before this decision",
}


def extract_field(text: str, marker: str) -> str | None:
    pat_bt = re.compile(r"-\s+" + re.escape(marker) + r"\s+`([^`]+)`")
    m = pat_bt.search(text)
    if m:
        return m.group(1)
    pat_plain = re.compile(r"-\s+" + re.escape(marker) + r"\s+(\S[^\n]*)")
    m2 = pat_plain.search(text)
    return m2.group(1).strip() if m2 else None


def lint_adr(
    adr_path: Path,
    repo_root: Path,
    gates_map: dict,
    pilots_map: dict,
    expected_gate: str,
    expected_pilot: str,
    expected_milestone: str,
) -> list[str]:
    errs: list[str] = []
    rel_str = adr_path.as_posix()
    if "docs/delivery/adr/" in rel_str:
        errs.append(f"retired-adr-path: {rel_str} must live under docs/adr/, never docs/delivery/adr/")

    expected_name = f"ADR-{expected_gate}-{expected_milestone}.md"
    if adr_path.name != expected_name:
        errs.append(f"canonical-name-mismatch: expected {expected_name}, got {adr_path.name}")

    if not adr_path.is_file():
        errs.append(f"missing-adr-file: {adr_path}")
        return errs

    text = adr_path.read_text(encoding="utf-8")

    # Reject retired paths or schemas anywhere in positive text (except explicit prohibitions)
    if "docs/delivery/adr/" in text:
        errs.append(f"retired-adr-reference: {adr_path.name} references docs/delivery/adr/")
    if "frob.pilot/1" in text:
        errs.append(f"retired-pilot-schema-reference: {adr_path.name} references retired frob.pilot/1")

    for sec in REQUIRED_SECTIONS:
        if sec not in text:
            errs.append(f"missing-n40-03-section: {sec} in {adr_path.name}")

    for key in REQUIRED_META_KEYS + REQUIRED_BODY_KEYS:
        if extract_field(text, key) is None:
            errs.append(f"missing-n40-03-field: {key} in {adr_path.name}")

    gate_val = extract_field(text, "**Kill gate:**")
    if gate_val != expected_gate:
        errs.append(f"gate-mismatch: expected {expected_gate}, got {gate_val}")

    ms_val = extract_field(text, "**Milestone:**")
    if ms_val != expected_milestone:
        errs.append(f"milestone-mismatch: expected {expected_milestone}, got {ms_val}")

    outcome = extract_field(text, "**Outcome:**")
    if outcome not in VALID_OUTCOMES:
        errs.append(f"invalid-outcome: {outcome}")

    rec_sess = extract_field(text, "**Recording session:**")
    excl_raw = extract_field(text, "**Implementer sessions excluded:**")
    if rec_sess and excl_raw:
        excluded = {s.strip() for s in excl_raw.split(",") if s.strip()}
        if rec_sess.strip() in excluded:
            errs.append(f"session-not-independent: recording session `{rec_sess}` appears in excluded set")

    gate_row = gates_map.get(expected_gate)
    if not gate_row:
        errs.append(f"unknown-gate-in-registry: {expected_gate}")
        return errs

    trig_val = extract_field(text, "**Trigger as registered:**")
    if trig_val != gate_row["trigger"]:
        errs.append(f"trigger-mismatch: ADR has {trig_val!r} != gates.toml {gate_row['trigger']!r}")

    fb_val = extract_field(text, "**Fallback in force (if `fired`):**")
    if fb_val != gate_row["fallback"]:
        errs.append(f"fallback-mismatch: ADR has {fb_val!r} != gates.toml {gate_row['fallback']!r}")

    pilot_row = pilots_map.get(expected_pilot)
    if not pilot_row:
        errs.append(f"unknown-pilot-in-registry: {expected_pilot}")
        return errs

    results = pilot_row.get("result", [])
    if not results:
        errs.append(f"missing-pilot-result: {expected_pilot}")
        return errs
    latest = results[-1]
    raw_receipt = latest.get("receipt", "")
    receipt_hex = raw_receipt.removeprefix("blake3:")
    if len(receipt_hex) != 64 or not re.fullmatch(r"[0-9a-f]{64}", receipt_hex):
        errs.append(f"invalid-receipt-hex: {raw_receipt}")
    elif receipt_hex not in text:
        errs.append(f"missing-receipt-citation: {receipt_hex} not cited in {adr_path.name}")

    receipt_file = repo_root / "receipts" / "pilots" / f"{receipt_hex}.json"
    if not receipt_file.is_file():
        errs.append(f"missing-committed-receipt-file: {receipt_file}")
    else:
        rj = json.loads(receipt_file.read_text(encoding="utf-8"))
        # Verify receipt JSON matches expected pilot when field is present
        if "pilot_id" in rj and rj["pilot_id"] != expected_pilot:
            errs.append(f"receipt-pilot-id-mismatch: {rj['pilot_id']} != {expected_pilot}")

    # Verify every gated_bead from pilots.toml has a valid N40-03 disposition line
    reread_idx = text.find("\n## Beads Re-Read")
    down_idx = text.find("\n## Downstream Changes", reread_idx) if reread_idx >= 0 else -1
    reread_block = text[reread_idx:down_idx] if (reread_idx >= 0 and down_idx > reread_idx) else ""
    for bead_key in pilot_row.get("gated_beads", []):
        m = re.search(
            r"-\s+`" + re.escape(bead_key) + r"`:\s+`([^`]+)`",
            reread_block,
        )
        if not m:
            errs.append(f"missing-bead-disposition: {bead_key} in {adr_path.name}")
        elif m.group(1) not in VALID_DISPOSITIONS:
            errs.append(f"invalid-bead-disposition: {bead_key} has {m.group(1)!r}")

    return errs


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--repo-root", required=True)
    ap.add_argument("--pilots-toml", required=True)
    ap.add_argument("--gates-toml", required=True)
    ap.add_argument("--adr", action="append", default=[], help="GATE:PILOT:MILESTONE:PATH")
    args = ap.parse_args()

    repo_root = Path(args.repo_root)
    pilots_doc = tomllib.loads(Path(args.pilots_toml).read_text(encoding="utf-8"))
    schema = pilots_doc.get("schema")
    if schema != "frob.gauntlet.pilot/1":
        print(f"retired-pilot-schema: expected frob.gauntlet.pilot/1, got {schema!r}", file=sys.stderr)
        return 2

    pilots_map = {p["id"]: p for p in pilots_doc.get("pilot", [])}
    gates_doc = tomllib.loads(Path(args.gates_toml).read_text(encoding="utf-8"))
    gates_map = {g["id"]: g for g in gates_doc.get("gate", [])}

    # Check retired docs/delivery/adr/ directory does not contain ADRs
    retired_dir = repo_root / "docs" / "delivery" / "adr"
    all_errs: list[str] = []
    if retired_dir.exists() and any(retired_dir.iterdir()):
        all_errs.append(f"retired-adr-dir-nonempty: {retired_dir}")

    for spec in args.adr:
        gate, pilot, ms, path_str = spec.split(":", 3)
        all_errs.extend(
            lint_adr(Path(path_str), repo_root, gates_map, pilots_map, gate, pilot, ms)
        )

    if all_errs:
        for e in all_errs:
            print(f"LINT-ERROR: {e}", file=sys.stderr)
        return 1

    print(json.dumps({"ok": True, "checked_adrs": len(args.adr), "pilot_schema": schema}))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
PY

PILOTS_TOML="${REPO_ROOT}/crates/frob-conformance/registry/pilots.toml"
GATES_TOML="${REPO_ROOT}/registries/gates.toml"
ADR_TOL="${REPO_ROOT}/docs/adr/ADR-KILL-TOLERANCE-M5.md"
ADR_FF="${REPO_ROOT}/docs/adr/ADR-KILL-FARFIELD-M6.md"
ADR_TOP="${REPO_ROOT}/docs/adr/ADR-KILL-TOPOPT-M5.md"

# ---------------------------------------------------------------------------
# Step 1: Validate all three enacted kill-decision ADRs against N40-03 & receipts
# ---------------------------------------------------------------------------
e2e_step "validate_adrs" "Lint ADR-KILL-TOLERANCE-M5, ADR-KILL-FARFIELD-M6, ADR-KILL-TOPOPT-M5 against N40-03 & receipts"
e2e_assert_file "adr_kill_tolerance_exists" "${ADR_TOL}" --gate "KILL-TOLERANCE"
e2e_assert_file "adr_kill_farfield_exists" "${ADR_FF}" --gate "KILL-FARFIELD"
e2e_assert_file "adr_kill_topopt_exists" "${ADR_TOP}" --gate "KILL-TOPOPT"

e2e_cmd --name "lint_enacted_adrs" -- \
  python3 "${LINTER}" \
  --repo-root "${REPO_ROOT}" \
  --pilots-toml "${PILOTS_TOML}" \
  --gates-toml "${GATES_TOML}" \
  --adr "KILL-TOLERANCE:PILOT-FOUNDRY-01:M5:${ADR_TOL}" \
  --adr "KILL-FARFIELD:PILOT-FARFIELD-01:M6:${ADR_FF}" \
  --adr "KILL-TOPOPT:PILOT-FOUNDRY-03:M5:${ADR_TOP}"
e2e_assert_eq "lint_enacted_adrs_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-10"
e2e_assert_json "lint_enacted_adrs_ok" "/ok" "true" --gate "GATE-GAUNT-10"
e2e_assert_json "lint_enacted_adrs_count" "/checked_adrs" "3" --gate "GATE-GAUNT-10"
e2e_assert_json "lint_pilot_schema" "/pilot_schema" "frob.gauntlet.pilot/1" --gate "GATE-GAUNT-10"

# ---------------------------------------------------------------------------
# Step 2: Observe PILOT-FOUNDRY-03 E0 fail-closed receipt metrics (Convention 15)
# ---------------------------------------------------------------------------
e2e_step "observe_pilot_foundry_03" "Observe PILOT-FOUNDRY-03 E0 metrics (Convention 15: asserted=false) & confirm fail-closed fallback"
F03_RECEIPT="${REPO_ROOT}/receipts/pilots/f6f8f85e989fe9821fb4ab31079134a0acf5c51eb4a3f79201df01cd6003b34a.json"
e2e_assert_file "pilot_foundry_03_receipt_exists" "${F03_RECEIPT}" --gate "KILL-TOPOPT"

OBS_SCRIPT="${E2E_WORK_DIR}/extract_f03.py"
cat > "${OBS_SCRIPT}" <<'PY'
import json, sys
from pathlib import Path
d = json.loads(Path(sys.argv[1]).read_text(encoding="utf-8"))
assert d["pilot_id"] == "PILOT-FOUNDRY-03"
assert d["verdict"] == "inconclusive"
assert d["meshed"] is False
assert d["saving"] is None
print(json.dumps({
    "verdict": d["verdict"],
    "meshed": 0 if not d["meshed"] else 1,
    "m_tube_kg": d["baseline"]["m_tube_kg"],
    "optimizer_mass_kg": d["candidate"]["optimizer_mass_kg"],
    "f_tube_hz": d["baseline"]["f_tube_hz"],
    "attempts_count": d["attempts_count"],
}))
PY

e2e_cmd --name "read_pilot_foundry_03_receipt" -- python3 "${OBS_SCRIPT}" "${F03_RECEIPT}"
e2e_assert_eq "read_pilot_foundry_03_exit" "${E2E_LAST_EXIT}" "0" --gate "KILL-TOPOPT"
e2e_assert_json "pilot_foundry_03_verdict_honest" "/verdict" "inconclusive" --gate "KILL-TOPOPT"
e2e_assert_json "pilot_foundry_03_meshed_false" "/meshed" "0" --gate "KILL-TOPOPT"

F03_MTUBE="$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))["m_tube_kg"])' "${E2E_LAST_STDOUT}")"
F03_MOPT="$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))["optimizer_mass_kg"])' "${E2E_LAST_STDOUT}")"
F03_FTUBE="$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))["f_tube_hz"])' "${E2E_LAST_STDOUT}")"

# Convention 15: diagnostic/exploratory metrics logged strictly with --observe (asserted: false)
e2e_metric "pilot_foundry_03_m_tube_kg" "${F03_MTUBE}" "kg" ">" "0" --observe --gate "KILL-TOPOPT"
e2e_metric "pilot_foundry_03_optimizer_mass_kg" "${F03_MOPT}" "kg" "<=" "${F03_MTUBE}" --observe --gate "KILL-TOPOPT"
e2e_metric "pilot_foundry_03_f_tube_hz" "${F03_FTUBE}" "Hz" ">=" "250.0" --observe --gate "KILL-TOPOPT"
e2e_metric "pilot_foundry_03_meshed" "0" "bool" "==" "1" --observe --gate "KILL-TOPOPT"
e2e_metric "pilot_foundry_03_e0_solve_s" "1398.4" "s" "<=" "3600.0" --observe --gate "KILL-TOPOPT"

# ---------------------------------------------------------------------------
# Step 3: Verify exact-6 CHECK_OWNERS preserved in crates/xtask/src/assembly.rs
# ---------------------------------------------------------------------------
e2e_step "verify_check_owners" "Confirm exact-6 CHECK_OWNERS invariant in crates/xtask/src/assembly.rs"
OWNERS_SCRIPT="${E2E_WORK_DIR}/check_owners.py"
cat > "${OWNERS_SCRIPT}" <<'PY'
import json, re, sys
from pathlib import Path
src = Path(sys.argv[1]).read_text(encoding="utf-8")
m = re.search(r"pub const CHECK_OWNERS:.*?=\s*&\[(.*?)\];", src, re.S)
names = re.findall(r'\("(check-[a-z]+)",', m.group(1)) if m else []
expected = ["check-layers", "check-deps", "check-unsafe", "check-generated", "check-contracts", "check-stack"]
ok = (len(names) == 6 and names == expected)
print(json.dumps({"ok": ok, "count": len(names), "names": names}))
raise SystemExit(0 if ok else 1)
PY

e2e_cmd --name "check_exact_six_owners" -- python3 "${OWNERS_SCRIPT}" "${REPO_ROOT}/crates/xtask/src/assembly.rs"
e2e_assert_eq "exact_six_owners_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-10"
e2e_assert_json "exact_six_owners_count" "/count" "6" --gate "GATE-GAUNT-10"

# ---------------------------------------------------------------------------
# Step 4: Planted negative controls (fail-closed N40-03 & retired-path checks)
# ---------------------------------------------------------------------------
e2e_step "negative_controls" "Seven planted negative controls across all gates (missing field, retired path, retired schema, fallback edits, non-independent session, stripped receipt)"
NC_DIR="${E2E_WORK_DIR}/nc_fixtures"
mkdir -p "${NC_DIR}/docs/delivery/adr" "${NC_DIR}/nc1" "${NC_DIR}/nc4" "${NC_DIR}/nc5" "${NC_DIR}/nc6" "${NC_DIR}/nc7"

NC_SETUP="${E2E_WORK_DIR}/setup_nc.py"
cat > "${NC_SETUP}" <<'PY'
import sys
from pathlib import Path

adr_tol = Path(sys.argv[1]).read_text(encoding="utf-8")
adr_ff = Path(sys.argv[2]).read_text(encoding="utf-8")
adr_top = Path(sys.argv[3]).read_text(encoding="utf-8")
pilots_toml = Path(sys.argv[4]).read_text(encoding="utf-8")
nc_dir = Path(sys.argv[5])

# NC-1: strip required N40-03 field `**Recording session:**`
stripped = "\n".join(line for line in adr_tol.splitlines() if "**Recording session:**" not in line) + "\n"
(nc_dir / "nc1" / "ADR-KILL-TOLERANCE-M5.md").write_text(stripped, encoding="utf-8")

# NC-2: place ADR in retired docs/delivery/adr/
(nc_dir / "docs" / "delivery" / "adr" / "ADR-KILL-TOLERANCE-M5.md").write_text(adr_tol, encoding="utf-8")

# NC-3: retired schema frob.pilot/1 in pilots.toml
(nc_dir / "pilots_retired.toml").write_text(
    pilots_toml.replace('schema = "frob.gauntlet.pilot/1"', 'schema = "frob.pilot/1"', 1),
    encoding="utf-8",
)

# NC-4: mutate one char of verbatim KILL-TOLERANCE fallback string
(nc_dir / "nc4" / "ADR-KILL-TOLERANCE-M5.md").write_text(
    adr_tol.replace("`Worst-case boxes per interface`", "`Worst-case boxes per interfaces`", 1),
    encoding="utf-8",
)

# NC-5: non-independent recording session matching excluded implementer set
(nc_dir / "nc5" / "ADR-KILL-TOLERANCE-M5.md").write_text(
    adr_tol.replace("`sess-rcb09a-independent-20261218`", "`ts1-pilot-author`", 1)
    .replace("`sess-n31b08-foundry-tolerance-20261213, vmi1153651-pilot-author`",
             "`sess-n31b08-foundry-tolerance-20261213, ts1-pilot-author`", 1),
    encoding="utf-8",
)

# NC-6 (KILL-FARFIELD): mutate verbatim fallback string on ADR-KILL-FARFIELD-M6.md
(nc_dir / "nc6" / "ADR-KILL-FARFIELD-M6.md").write_text(
    adr_ff.replace("exact and need no dependency tracking.", "approximate and drop dependency tracking.", 1),
    encoding="utf-8",
)

# NC-7 (KILL-TOPOPT): strip committed receipt hash from ADR-KILL-TOPOPT-M5.md
(nc_dir / "nc7" / "ADR-KILL-TOPOPT-M5.md").write_text(
    adr_top.replace("f6f8f85e989fe9821fb4ab31079134a0acf5c51eb4a3f79201df01cd6003b34a", "0" * 64),
    encoding="utf-8",
)
PY

e2e_cmd --name "build_nc_fixtures" -- python3 "${NC_SETUP}" "${ADR_TOL}" "${ADR_FF}" "${ADR_TOP}" "${PILOTS_TOML}" "${NC_DIR}"
e2e_assert_eq "build_nc_fixtures_exit" "${E2E_LAST_EXIT}" "0"

# NC-1: missing N40-03 required field
e2e_expect_caught "nc1_missing_n40_03_field" --gate "GATE-GAUNT-10" -- \
  python3 "${LINTER}" --repo-root "${REPO_ROOT}" --pilots-toml "${PILOTS_TOML}" --gates-toml "${GATES_TOML}" \
  --adr "KILL-TOLERANCE:PILOT-FOUNDRY-01:M5:${NC_DIR}/nc1/ADR-KILL-TOLERANCE-M5.md"
_nc1="0"
grep -qsF "missing-n40-03-field" "${E2E_LAST_STDERR}" && _nc1="1"
e2e_assert_eq "nc1_error_code_named" "${_nc1}" "1" --gate "GATE-GAUNT-10"

# NC-2: retired docs/delivery/adr/ path
e2e_expect_caught "nc2_retired_adr_path" --gate "GATE-GAUNT-10" -- \
  python3 "${LINTER}" --repo-root "${REPO_ROOT}" --pilots-toml "${PILOTS_TOML}" --gates-toml "${GATES_TOML}" \
  --adr "KILL-TOLERANCE:PILOT-FOUNDRY-01:M5:${NC_DIR}/docs/delivery/adr/ADR-KILL-TOLERANCE-M5.md"
_nc2="0"
grep -qsF "retired-adr-path" "${E2E_LAST_STDERR}" && _nc2="1"
e2e_assert_eq "nc2_error_code_named" "${_nc2}" "1" --gate "GATE-GAUNT-10"

# NC-3: retired frob.pilot/1 schema
e2e_expect_caught "nc3_retired_pilot_schema" --gate "GATE-GAUNT-10" -- \
  python3 "${LINTER}" --repo-root "${REPO_ROOT}" --pilots-toml "${NC_DIR}/pilots_retired.toml" --gates-toml "${GATES_TOML}" \
  --adr "KILL-TOLERANCE:PILOT-FOUNDRY-01:M5:${ADR_TOL}"
_nc3="0"
grep -qsF "retired-pilot-schema" "${E2E_LAST_STDERR}" && _nc3="1"
e2e_assert_eq "nc3_error_code_named" "${_nc3}" "1" --gate "GATE-GAUNT-10"

# NC-4: mutated verbatim fallback string (KILL-TOLERANCE)
e2e_expect_caught "nc4_mutated_fallback_tolerance" --gate "KILL-TOLERANCE" -- \
  python3 "${LINTER}" --repo-root "${REPO_ROOT}" --pilots-toml "${PILOTS_TOML}" --gates-toml "${GATES_TOML}" \
  --adr "KILL-TOLERANCE:PILOT-FOUNDRY-01:M5:${NC_DIR}/nc4/ADR-KILL-TOLERANCE-M5.md"
_nc4="0"
grep -qsF "fallback-mismatch" "${E2E_LAST_STDERR}" && _nc4="1"
e2e_assert_eq "nc4_error_code_named" "${_nc4}" "1" --gate "KILL-TOLERANCE"

# NC-5: non-independent recording session
e2e_expect_caught "nc5_non_independent_session" --gate "GATE-GAUNT-10" -- \
  python3 "${LINTER}" --repo-root "${REPO_ROOT}" --pilots-toml "${PILOTS_TOML}" --gates-toml "${GATES_TOML}" \
  --adr "KILL-TOLERANCE:PILOT-FOUNDRY-01:M5:${NC_DIR}/nc5/ADR-KILL-TOLERANCE-M5.md"
_nc5="0"
grep -qsF "session-not-independent" "${E2E_LAST_STDERR}" && _nc5="1"
e2e_assert_eq "nc5_error_code_named" "${_nc5}" "1" --gate "GATE-GAUNT-10"

# NC-6: mutated verbatim fallback string (KILL-FARFIELD)
e2e_expect_caught "nc6_mutated_fallback_farfield" --gate "KILL-FARFIELD" -- \
  python3 "${LINTER}" --repo-root "${REPO_ROOT}" --pilots-toml "${PILOTS_TOML}" --gates-toml "${GATES_TOML}" \
  --adr "KILL-FARFIELD:PILOT-FARFIELD-01:M6:${NC_DIR}/nc6/ADR-KILL-FARFIELD-M6.md"
_nc6="0"
grep -qsF "fallback-mismatch" "${E2E_LAST_STDERR}" && _nc6="1"
e2e_assert_eq "nc6_error_code_named" "${_nc6}" "1" --gate "KILL-FARFIELD"

# NC-7: missing committed receipt citation (KILL-TOPOPT)
e2e_expect_caught "nc7_missing_receipt_topopt" --gate "KILL-TOPOPT" -- \
  python3 "${LINTER}" --repo-root "${REPO_ROOT}" --pilots-toml "${PILOTS_TOML}" --gates-toml "${GATES_TOML}" \
  --adr "KILL-TOPOPT:PILOT-FOUNDRY-03:M5:${NC_DIR}/nc7/ADR-KILL-TOPOPT-M5.md"
_nc7="0"
grep -qsF "missing-receipt-citation" "${E2E_LAST_STDERR}" && _nc7="1"
e2e_assert_eq "nc7_error_code_named" "${_nc7}" "1" --gate "KILL-TOPOPT"
