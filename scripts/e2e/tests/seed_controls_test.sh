#!/usr/bin/env bash
# Build-free regression test for scripts/e2e/seed_controls.sh and N38b-05 registries.
# Verifies:
#   1. Header metadata (`bead=N38b-05`, `gates=GATE-GAUNT-01`, `plants=...`), `E2E_DRY_RUN=1` (exit 77),
#      and `frob-e2e list` discovery.
#   2. All three plant generators (`drop-seed-row`, `orphan-control`, `pilot-pair-disagrees`) produce
#      valid TOML mutations with distinct content digests in isolated scratch trees.
#   3. Metric extractors `_extract_seed_metrics` and `_extract_join_metrics` parse real output lines
#      accurately and detect missing/failing output honestly.
#   4. Committed N38b-05 registries (`rule_gates.toml`, `seed_map.toml`, `seed_findings.toml`) parse
#      cleanly, satisfy schema & uniqueness invariants, and reference only existing gates/controls.
#
# Never deletes files or directories (AGENTS.md Rule 6).

set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd -P)"
SCRIPT="${REPO_ROOT}/scripts/e2e/seed_controls.sh"

# Create isolated scratch dir under TMPDIR / BIG_SCRATCH (Rule 2).
SCRATCH_BASE="${BIG_SCRATCH:-${TMPDIR:-/tmp}}/frob-seed-controls-test-$$"
mkdir -p "${SCRATCH_BASE}"

pass_count=0
ok() {
  pass_count=$((pass_count + 1))
  printf 'PASS: %s\n' "$1"
}

fail() {
  printf 'FAIL: %s\n' "$1" >&2
  exit 1
}

# 1. Syntax & dry-run
bash -n "${SCRIPT}" || fail "bash -n seed_controls.sh"
ok "syntax check passes"

set +e
E2E_DRY_RUN=1 FROB_E2E_TOOL="${REPO_ROOT}/target/debug/frob-e2e" "${SCRIPT}" >"${SCRATCH_BASE}/dry_run.out" 2>&1
dry_exit=$?
set -e
[ "${dry_exit}" -eq 77 ] || fail "expected dry-run exit 77, got ${dry_exit}"
grep -F "[dry-run] seed_controls.sh" "${SCRATCH_BASE}/dry_run.out" >/dev/null || fail "missing dry-run banner"
ok "E2E_DRY_RUN=1 exits 77"

# 2. Header metadata & frob-e2e discovery
header_line="$(sed -n '2p' "${SCRIPT}")"
for tok in "bead=N38b-05" "milestone=M0" "gates=GATE-GAUNT-01" "plants=drop-seed-row,orphan-control,pilot-pair-disagrees"; do
  case "${header_line}" in
    *"${tok}"*) ;;
    *) fail "header missing ${tok}: ${header_line}" ;;
  esac
done
ok "header metadata matches N38b-05 contract"

if [ -x "${REPO_ROOT}/target/debug/frob-e2e" ]; then
  list_out="$("${REPO_ROOT}/target/debug/frob-e2e" list --scripts-dir "${REPO_ROOT}/scripts/e2e" --bead N38b-05)"
  printf '%s\n' "${list_out}" | grep -F "scripts/e2e/seed_controls.sh" >/dev/null || fail "frob-e2e list did not find seed_controls.sh"
  ok "frob-e2e list discovers seed_controls.sh under N38b-05"
fi

# 3. Source helper functions from seed_controls.sh and test plants + metric extractors
# shellcheck source=scripts/e2e/seed_controls.sh
source "${SCRIPT}"
export E2E_REPO_ROOT="${REPO_ROOT}"
export E2E_WORK_DIR="${SCRATCH_BASE}/work"
mkdir -p "${E2E_WORK_DIR}"

base_tree="$(_make_scratch_tree "base")"
for plant in drop-seed-row orphan-control pilot-pair-disagrees; do
  ptree="$(_make_scratch_tree "test_${plant}")"
  _apply_plant_python "${ptree}" "${plant}" || fail "plant ${plant} failed to apply"
  ok "plant ${plant} applies cleanly with valid TOML"
done

# Verify distinct mutations actually changed their target files
[ "$(_file_digest "${base_tree}/crates/frob-conformance/registry/seed_map.toml")" != \
  "$(_file_digest "${E2E_WORK_DIR}/tree_test_drop-seed-row/crates/frob-conformance/registry/seed_map.toml")" ] \
  || fail "drop-seed-row did not mutate seed_map.toml"
[ "$(_file_digest "${base_tree}/crates/frob-conformance/registry/controls.toml")" != \
  "$(_file_digest "${E2E_WORK_DIR}/tree_test_orphan-control/crates/frob-conformance/registry/controls.toml")" ] \
  || fail "orphan-control did not mutate controls.toml"
[ "$(_file_digest "${base_tree}/crates/frob-conformance/registry/pilots.toml")" != \
  "$(_file_digest "${E2E_WORK_DIR}/tree_test_pilot-pair-disagrees/crates/frob-conformance/registry/pilots.toml")" ] \
  || fail "pilot-pair-disagrees did not mutate pilots.toml"
[ "$(_file_digest "${base_tree}/crates/frob-conformance/registry/counterexamples.toml")" != \
  "$(_file_digest "${E2E_WORK_DIR}/tree_test_pilot-pair-disagrees/crates/frob-conformance/registry/counterexamples.toml")" ] \
  || fail "pilot-pair-disagrees did not mutate counterexamples.toml"
ok "all 3 plants mutate their target registries distinctly"

# Verify metric extractors
printf 'running 1 test\nseed_controls: plan_time=384 appended=2 pending=0 controls=420 obligations=18 findings=3 allocated=1 noop=true controls_blake3=deadbeef\ntest seed ... ok\n' > "${SCRATCH_BASE}/seed.log"
read -r m_pt m_app m_pend m_ctrl m_obl m_find m_alloc m_noop m_b3 < <(_extract_seed_metrics "${SCRATCH_BASE}/seed.log")
[ "${m_pt}" = "384" ] && [ "${m_app}" = "2" ] && [ "${m_pend}" = "0" ] && [ "${m_ctrl}" = "420" ] && [ "${m_obl}" = "18" ] && [ "${m_find}" = "3" ] && [ "${m_alloc}" = "1" ] && [ "${m_noop}" = "true" ] && [ "${m_b3}" = "deadbeef" ] \
  || fail "_extract_seed_metrics mismatch: ${m_pt} ${m_app} ${m_pend} ${m_ctrl} ${m_obl} ${m_find} ${m_alloc} ${m_noop} ${m_b3}"
ok "_extract_seed_metrics parses real output accurately"

printf 'seed_join: cx_rows=10 ka_rows=20 controls=30 findings_exempt=5 pending_chapter_controls=2 errors=1\n  FAIL reason=unmatched-seed CX-001:p1: missing\n' > "${SCRATCH_BASE}/join.log"
read -r j_cx j_ka j_ctrl j_ex j_pend j_err j_fail < <(_extract_join_metrics "${SCRATCH_BASE}/join.log")
[ "${j_cx}" = "10" ] && [ "${j_ka}" = "20" ] && [ "${j_ctrl}" = "30" ] && [ "${j_ex}" = "5" ] && [ "${j_pend}" = "2" ] && [ "${j_err}" = "1" ] && [ "${j_fail}" = "reason=unmatched-seed CX-001:p1: missing" ] \
  || fail "_extract_join_metrics mismatch: ${j_cx} ${j_ka} ${j_ctrl} ${j_ex} ${j_pend} ${j_err} ${j_fail}"
ok "_extract_join_metrics parses join stats and first failure"

# 4. Validate committed N38b-05 registries (rule_gates.toml, seed_map.toml, seed_findings.toml)
python3 -B - "${REPO_ROOT}" <<'PY'
import pathlib, tomllib, sys

root = pathlib.Path(sys.argv[1])
gates = {
    g["id"] for g in tomllib.loads((root / "registries/gates.toml").read_text())["gate"]
    if g.get("kind") != "kill" and not g["id"].startswith("KILL-")
}
controls = {
    c["id"] for c in tomllib.loads((root / "crates/frob-conformance/registry/controls.toml").read_text())["control"]
}

rg = tomllib.loads((root / "crates/frob-conformance/registry/rule_gates.toml").read_text())
assert rg["schema"] == "frob.gauntlet.rule-gates/1"
seen_rules = set()
for r in rg.get("rule", []):
    rid = r["id"]
    assert rid and rid not in seen_rules, f"duplicate/empty rule {rid}"
    seen_rules.add(rid)
    assert r["gates"], f"rule {rid} has empty gates"
    for g in r["gates"]:
        assert g in gates, f"rule {rid} references non-existent/kill gate {g}"
assert len(seen_rules) >= 150, f"expected >= 150 rules in rule_gates.toml, got {len(seen_rules)}"

sm = tomllib.loads((root / "crates/frob-conformance/registry/seed_map.toml").read_text())
assert sm["schema"] == "frob.gauntlet.seed-map/1"
seen_keys = set()
for e in sm.get("entry", []):
    k = (e["seed"], e["plant"])
    assert k not in seen_keys, f"duplicate seed_map key {k}"
    seen_keys.add(k)
    assert e["nc"] in controls, f"seed_map entry {k} points to missing control {e['nc']}"
assert len(seen_keys) >= 20, f"expected >= 20 seed_map entries, got {len(seen_keys)}"

sf = tomllib.loads((root / "crates/frob-conformance/registry/seed_findings.toml").read_text())
assert sf["schema"] == "frob.gauntlet.seed-findings/1"
for f in sf.get("finding", []):
    assert f["reason"] in ("rule-without-gate", "plant-changed"), f"bad reason {f['reason']}"
    if f["reason"] == "rule-without-gate":
        assert f["dispositions"] == ["gate-added", "withdrawn"]
    else:
        assert f["dispositions"] == ["restored", "new-plant"]
print(f"Committed N38b-05 registries valid: rule_gates={len(seen_rules)} seed_map={len(seen_keys)} seed_findings={len(sf.get('finding', []))}")
PY
ok "committed rule_gates.toml, seed_map.toml, and seed_findings.toml validated"

# 5. Static E2E harness hygiene (valid e2e_metric ops + e2e_expect_caught for GATE-GAUNT-01)
if grep -E 'e2e_metric[[:space:]].*--eq' "${SCRIPT}" >/dev/null; then
  fail "seed_controls.sh uses invalid --eq flag with e2e_metric (must use ==)"
fi
grep -F 'e2e_expect_caught' "${SCRIPT}" | grep -F 'GATE-GAUNT-01' >/dev/null || fail "seed_controls.sh missing GATE-GAUNT-01 e2e_expect_caught"
ok "e2e_metric operator and GATE-GAUNT-01 e2e_expect_caught coverage verified"

printf 'ALL %d CHECKS PASSED\n' "${pass_count}"
