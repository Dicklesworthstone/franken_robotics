#!/usr/bin/env bash
# Fast zero-build self-test for `scripts/e2e/illustrative_cards.sh` (bead N38b-48).
#
# Exercises the real `illustrative_cards.sh` harness (clean run, dry-run, `--plant swapped-cards`,
# `--plant merged-fixture`, `--plant same-fixture-mark`, `--verify-plants`, NDJSON event &
# summary schema, and `frob-e2e lint`) against a lightweight Python evaluator reading the real
# staged `known_answers.toml`, card derivations, formula derivations, and committed printouts.
# Compiles zero Rust and never deletes files or directories (AGENTS.md rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../../.." && pwd -P)"
E2E_SCRIPT="${REPO_ROOT}/scripts/e2e/illustrative_cards.sh"
if [ -n "${FROB_E2E_SCRIPT_OVERRIDE:-}" ]; then
  E2E_SCRIPT="${FROB_E2E_SCRIPT_OVERRIDE}"
fi
if [ -n "${FROB_TEST_REPO_ROOT:-}" ]; then
  REPO_ROOT="${FROB_TEST_REPO_ROOT}"
fi

TMP_BASE="${BIG_SCRATCH:-${TMPDIR:-/tmp}}/frob-illustrative-cards-selftest-$$"
mkdir -p "${TMP_BASE}/logs" "${TMP_BASE}/bin"

PASS=0
FAIL=0

assert_ok() {
  local label="$1"
  shift
  if "$@"; then
    printf 'PASS: %s\n' "${label}"
    PASS=$((PASS + 1))
  else
    printf 'FAIL: %s\n' "${label}" >&2
    FAIL=$((FAIL + 1))
  fi
}

# Build a lightweight zero-compile Python runner that faithfully evaluates the real staged
# `known_answers.toml`, derivation citations, printout match, and same_as count under
# `FROB_ILLUSTRATIVE_ROOT`.
RUNNER="${TMP_BASE}/bin/mock_illustrative_runner.py"
cat > "${RUNNER}" <<'PY'
#!/usr/bin/env python3
import json
import math
import os
import re
import sys
from pathlib import Path

root = Path(os.environ.get("FROB_ILLUSTRATIVE_ROOT", "."))
args = [a for a in sys.argv[1:] if a not in ("--", "--nocapture")]
filt = args[0] if args else ""

ka_path = root / "crates/frob-conformance/registry/known_answers.toml"
text = ka_path.read_text(encoding="utf-8")
parts = re.split(r'(?m)(?=^\[\[ka\]\]\n)', text)[1:]

rows = {}
same_as_rows = []
for blk in parts:
    m_id = re.search(r'(?m)^id = "([^"]*)"$', blk)
    if not m_id:
        continue
    rid = m_id.group(1)
    def field(name):
        m = re.search(rf'(?m)^{re.escape(name)} = "([^"]*)"$', blk)
        return m.group(1) if m else ""
    m_const = re.search(r'(?m)^constants = \{([^}]*)\}$', blk)
    consts = {}
    if m_const:
        for k, v in re.findall(r'([A-Za-z0-9_]+)\s*=\s*"([^"]*)"', m_const.group(1)):
            consts[k] = v
    m_truth = re.search(r'(?m)^truth = \{ kind = "[^"]*", value = "(.*)" \}$', blk)
    truth = m_truth.group(1) if m_truth else ""
    sa = field("same_as")
    if sa:
        same_as_rows.append((rid, sa))
    rows[rid] = {
        "id": rid,
        "fixture": field("fixture"),
        "same_as": sa,
        "formula": field("formula"),
        "derivation": field("derivation"),
        "constants": consts,
        "truth": truth,
    }


def eval_backlash(c):
    n = float(c["N"])
    jr = float(c["J_r"])
    j2 = float(c["J_2"])
    j1 = n * n * jr
    dw = float(c["delta_omega"]) if "delta_omega" in c else float(c["omega_0"]) / n
    wc = j1 * dw / (j1 + j2)
    de = 0.5 * (j1 * j2 / (j1 + j2)) * dw * dw
    t_ms = None
    if "beta_deg" in c and "omega_0" in c:
        t_ms = (float(c["beta_deg"]) * math.pi / 180.0) * n / float(c["omega_0"]) * 1000.0
    return j1, wc, de, t_ms


def eval_thermal(c):
    return math.sqrt(float(c["G"]) / (float(c["R_0"]) * float(c["alpha"])))


def rel_err(obs, exp):
    return abs(obs - exp) / abs(exp)


def check_ka302():
    r = rows["KA-302"]
    assert r["fixture"] == "backlash-closure/actuator-card"
    assert r["formula"] == "inelastic-closure"
    assert r["same_as"] == ""
    _, wc, de, _ = eval_backlash(r["constants"])
    e_w, e_d = rel_err(wc, 0.577), rel_err(de, 0.0115)
    print(f"CARD_VALUE\tKA-302\tcommon_speed\t{wc:.6f}\trad/s\t0.577000\t{e_w:.6f}\t0.010000")
    print(f"CARD_VALUE\tKA-302\tenergy_lost\t{de:.6f}\tJ\t0.011500\t{e_d:.6f}\t0.010000")
    if e_w > 0.01 or e_d > 0.01:
        raise SystemExit(f"KA-302 out of tolerance: wc={wc} de={de}")


def check_ka403():
    r = rows["KA-403"]
    assert r["fixture"] == "backlash-closure/contact-card"
    assert r["formula"] == "inelastic-closure"
    assert r["same_as"] == ""
    _, wc, _, t_ms = eval_backlash(r["constants"])
    e_w = rel_err(wc, 0.083)
    if t_ms is not None:
        e_t = rel_err(t_ms, 17.5)
        print(f"CARD_VALUE\tKA-403\tcrossing_time\t{t_ms:.6f}\tms\t17.500000\t{e_t:.6f}\t0.010000")
        if e_t > 0.01:
            raise SystemExit(f"KA-403 crossing_time out of tolerance: {t_ms}")
    print(f"CARD_VALUE\tKA-403\toutput_speed\t{wc:.6f}\trad/s\t0.083000\t{e_w:.6f}\t0.010000")
    if e_w > 0.01 or t_ms is None:
        raise SystemExit(f"KA-403 out of tolerance: wc={wc} t_ms={t_ms}")


def check_thermal():
    for kid, fix, exp in (
        ("KA-308", "thermal-runaway/chapter-card", 31.9),
        ("KA-185", "thermal-runaway/construction-card", 35.8),
    ):
        r = rows[kid]
        assert r["fixture"] == fix
        assert r["formula"] == "thermal-critical-current"
        assert r["same_as"] == ""
        ic = eval_thermal(r["constants"])
        err = rel_err(ic, exp)
        print(f"CARD_VALUE\t{kid}\ti_crit\t{ic:.6f}\tA\t{exp:.6f}\t{err:.6f}\t0.005000")
        if err > 0.005:
            raise SystemExit(f"{kid} out of tolerance: {ic} vs {exp}")


def check_same_as():
    for kid in ("KA-185", "KA-302", "KA-308", "KA-403"):
        if rows[kid]["same_as"] != "":
            raise SystemExit(f"{kid} has non-empty same_as={rows[kid]['same_as']}; marks would read 15")


def check_listed():
    check_same_as()
    # Printout check for KA-403 truth text against committed docs/gauntlet/known_answers.md
    suite_md = (root / "docs/gauntlet/known_answers.md").read_text(encoding="utf-8")
    if rows["KA-403"]["truth"] not in suite_md:
        raise SystemExit("KA-403 truth disagrees with docs/gauntlet/known_answers.md")
    # Formula derivation citation check & listing
    groups = {"inelastic-closure": [], "thermal-critical-current": []}
    for rid in sorted(rows.keys(), key=lambda x: int(x.split("-")[1]) if x.startswith("KA-") and x[3:].isdigit() else 999999):
        r = rows[rid]
        if r["formula"] in groups:
            fdoc = root / f"docs/derivations/formulas/{r['formula']}.md"
            if not fdoc.is_file():
                raise SystemExit(f"missing formula derivation {fdoc}")
            cdoc = (root / r["derivation"]).read_text(encoding="utf-8")
            if f"formulas/{r['formula']}.md" not in cdoc:
                raise SystemExit(f"{r['derivation']} does not cite formulas/{r['formula']}.md")
            groups[r["formula"]].append({
                "constants": r["constants"],
                "derivation": r["derivation"],
                "fixture": r["fixture"],
                "id": r["id"],
                "same_as": r["same_as"],
                "values": {},
            })
    for fname in sorted(groups.keys()):
        if len({x["fixture"] for x in groups[fname]}) != 2:
            raise SystemExit(f"{fname} does not have 2 distinct fixtures")
        print("FORMULA_JSON " + json.dumps({
            "fixtures": groups[fname],
            "formula": fname,
            "formula_derivation": f"docs/derivations/formulas/{fname}.md",
        }, sort_keys=True))
    print('ILLUSTRATIVE_META {"formula_groups":2,"same_fixture_marks":14}')


try:
    if filt == "backlash_card_actuator":
        check_ka302()
    elif filt == "backlash_card_contact":
        check_ka403()
    elif filt == "critical_current_cards":
        check_thermal()
    elif filt == "formula_rows_listed":
        check_listed()
    elif filt == "same_fixture_marks_count_is_14":
        check_same_as()
    else:
        check_ka302()
        check_ka403()
        check_thermal()
        check_same_as()
        check_listed()
except (AssertionError, KeyError, SystemExit) as exc:
    print(f"FAILED: {exc}", file=sys.stderr)
    sys.exit(101)
PY
chmod +x "${RUNNER}"

# 1. Header check
assert_ok "header_declares_bead_and_plants" \
  grep -q '# e2e: bead=N38b-48 milestone=M1 labels=gauntlet,registry gates=GATE-GAUNT-02 .*plants=swapped-cards,merged-fixture,same-fixture-mark' "${E2E_SCRIPT}"

# 2. Dry-run returns 77
set +e
E2E_LOGS_ROOT="${TMP_BASE}/dry_logs" \
E2E_SCRATCH_ROOT="${TMP_BASE}/dry_scratch" \
FROB_ILLUSTRATIVE_TEST_RUNNER="${RUNNER}" \
  bash "${E2E_SCRIPT}" --dry-run > "${TMP_BASE}/dry.out" 2>&1
DRY_RC=$?
set -e
assert_ok "dry_run_exits_77" test "${DRY_RC}" -eq 77

# 3. Clean run succeeds and writes valid NDJSON log
CLEAN_LOGS="${TMP_BASE}/logs_clean"
CLEAN_SCRATCH="${TMP_BASE}/scratch_clean"
mkdir -p "${CLEAN_LOGS}" "${CLEAN_SCRATCH}"
set +e
E2E_LOGS_ROOT="${CLEAN_LOGS}" \
E2E_SCRATCH_ROOT="${CLEAN_SCRATCH}" \
FROB_ILLUSTRATIVE_TEST_RUNNER="${RUNNER}" \
  bash "${E2E_SCRIPT}" > "${TMP_BASE}/clean.out" 2>"${TMP_BASE}/clean.err"
CLEAN_RC=$?
set -e
assert_ok "clean_run_exits_0" test "${CLEAN_RC}" -eq 0

CLEAN_STAMP="$(cat "${CLEAN_LOGS}/illustrative_cards/LATEST" 2>/dev/null || true)"
CLEAN_NDJSON="${CLEAN_LOGS}/illustrative_cards/${CLEAN_STAMP}.ndjson"
assert_ok "clean_ndjson_exists" test -f "${CLEAN_NDJSON}"

# 4. Validate NDJSON schema, metrics, plants caught, and GATE-GAUNT-02 summary
assert_ok "clean_ndjson_schema_and_metrics" python3 -B - "${CLEAN_NDJSON}" <<'PY'
import json, sys
from pathlib import Path

lines = [json.loads(l) for l in Path(sys.argv[1]).read_text(encoding="utf-8").splitlines() if l.strip()]
assert lines, "empty ndjson"
for row in lines:
    for k in ("ts", "script", "bead", "step", "event"):
        assert k in row, f"missing key {k} in {row}"
    assert row["bead"] == "N38b-48", row

metrics = {r["name"]: r for r in lines if r["event"] == "metric"}
for needed in (
    "ka_302_common_speed_value",
    "ka_302_energy_lost_value",
    "ka_403_crossing_time_value",
    "ka_403_output_speed_value",
    "ka_308_i_crit_value",
    "ka_185_i_crit_value",
    "same_fixture_marks",
):
    assert needed in metrics, f"missing metric {needed} in {sorted(metrics.keys())}"
assert metrics["same_fixture_marks"]["value"] == 14

caught = [
    r for r in lines
    if r["event"] == "assert" and r.get("kind") == "negative-control" and r.get("caught") is True
]
assert len(caught) >= 6, f"expected >= 6 caught controls, got {len(caught)}"

summaries = [r for r in lines if r["event"] == "summary"]
assert len(summaries) == 1, f"expected 1 summary, got {len(summaries)}"
s = summaries[0]
assert s["exit"] == 0 and s["asserts_failed"] == 0, s
assert s["controls_caught"] >= 6 and s["gates_claimable"] is True, s
gates = {g["id"]: g for g in s["gates"]}
assert "GATE-GAUNT-02" in gates, s
assert gates["GATE-GAUNT-02"]["measured_ok"] is True, s
assert gates["GATE-GAUNT-02"]["controls_caught"] >= 6, s
PY

# 5. Each declared plant exits 1 with >=1 matching failed assert and 0 unrelated fails
for plant in swapped-cards merged-fixture same-fixture-mark; do
  PLANT_LOGS="${TMP_BASE}/logs_plant_${plant}"
  PLANT_SCRATCH="${TMP_BASE}/scratch_plant_${plant}"
  mkdir -p "${PLANT_LOGS}" "${PLANT_SCRATCH}"
  set +e
  E2E_LOGS_ROOT="${PLANT_LOGS}" \
  E2E_SCRATCH_ROOT="${PLANT_SCRATCH}" \
  E2E_PLANT_FAILURE="${plant}" \
  FROB_ILLUSTRATIVE_TEST_RUNNER="${RUNNER}" \
    bash "${E2E_SCRIPT}" > "${TMP_BASE}/plant_${plant}.out" 2>"${TMP_BASE}/plant_${plant}.err"
  PRC=$?
  set -e
  PSTAMP="$(cat "${PLANT_LOGS}/illustrative_cards/LATEST" 2>/dev/null || true)"
  PNDJSON="${PLANT_LOGS}/illustrative_cards/${PSTAMP}.ndjson"
  assert_ok "plant_${plant}_caught_cleanly" python3 -B - "${PRC}" "${PNDJSON}" "${plant}" <<'PY'
import json, sys
from pathlib import Path

rc = int(sys.argv[1])
ndjson = Path(sys.argv[2])
plant = sys.argv[3]
assert rc == 1, f"expected rc=1 for plant {plant}, got {rc}"
assert ndjson.is_file(), f"missing ndjson {ndjson}"
lines = [json.loads(l) for l in ndjson.read_text(encoding="utf-8").splitlines() if l.strip()]
failed = [l for l in lines if l.get("event") == "assert" and l.get("status") == "fail"]
unrelated = [l for l in failed if plant not in (l.get("name") or "")]
assert len(failed) >= 1, f"expected >= 1 failed assert for {plant}, got 0"
assert len(unrelated) == 0, f"unexpected unrelated fails for {plant}: {unrelated}"
PY
done

# 6. Run `frob-e2e lint` on the clean log (if binary exists)
E2E_BIN="${FROB_E2E_TOOL:-}"
if [ -z "${E2E_BIN}" ] || [ ! -x "${E2E_BIN}" ]; then
  for cand in \
    "${REPO_ROOT}/target/debug/frob-e2e" \
    "${REPO_ROOT}/target/release/frob-e2e" \
    "${RCH_TARGET_BASE:-${TMPDIR:-/tmp}}/frob-e2e/debug/frob-e2e" \
    "${RCH_TARGET_BASE:-${TMPDIR:-/tmp}}/frob-e2e/release/frob-e2e"; do
    if [ -x "${cand}" ]; then
      E2E_BIN="${cand}"
      break
    fi
  done
fi
if [ -z "${E2E_BIN}" ] && command -v frob-e2e >/dev/null 2>&1; then
  E2E_BIN="$(command -v frob-e2e)"
fi
if [ -n "${E2E_BIN}" ] && [ -x "${E2E_BIN}" ]; then
  assert_ok "frob_e2e_lint_zero_diagnostics" "${E2E_BIN}" lint "${CLEAN_NDJSON}"
else
  printf 'SKIP: frob-e2e binary not built locally\n'
fi

printf 'illustrative_cards_test.sh: %d passed, %d failed\n' "${PASS}" "${FAIL}"
test "${FAIL}" -eq 0
