#!/usr/bin/env bash
# Build-free self-test for scripts/e2e/register_controls.sh (N40-CX, CX-438..CX-507).
# Runs locally without invoking cargo or modifying any tracked file.
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (AGENTS.md Rule 6).
# Uses no `| grep -Fq` pipes under pipefail (SIGPIPE-free on Linux).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../../.." && pwd -P)"
TARGET_E2E_SCRIPT="${REPO_ROOT}/scripts/e2e/register_controls.sh"
INITIAL_FROB_E2E_TOOL="${FROB_E2E_TOOL:-}"
CX_TOML="${REPO_ROOT}/crates/frob-conformance/registry/counterexamples.toml"
CX_MD="${REPO_ROOT}/docs/registers/COUNTEREXAMPLES.md"
KA_TOML="${REPO_ROOT}/crates/frob-conformance/registry/known_answers.toml"
KA_MD="${REPO_ROOT}/docs/gauntlet/known_answers.md"
ALLOC_TOML="${REPO_ROOT}/crates/frob-conformance/registry/allocations.toml"
GATES_TOML="${REPO_ROOT}/registries/gates.toml"
IDMAP_JSON="${REPO_ROOT}/planning/fable/beads/integration/load_state/main/idmap.json"
TEST_RS="${REPO_ROOT}/crates/frob-conformance/tests/register_controls.rs"
FX_DIR="${REPO_ROOT}/crates/frob-conformance/fixtures/register_controls"

PASS=0
FAIL=0

check() {
  local name="$1"
  shift
  if "$@"; then
    printf 'PASS: %s\n' "${name}"
    PASS=$((PASS + 1))
  else
    printf 'FAIL: %s\n' "${name}" >&2
    FAIL=$((FAIL + 1))
  fi
}

check_contains() {
  local name="$1" file="$2" needle="$3"
  check "${name}" grep -Fq -- "${needle}" "${file}"
}

check_not_contains() {
  local name="$1" file="$2" needle="$3"
  if grep -Fq -- "${needle}" "${file}"; then
    printf 'FAIL: %s (unexpected match: %s)\n' "${name}" "${needle}" >&2
    FAIL=$((FAIL + 1))
  else
    printf 'PASS: %s\n' "${name}"
    PASS=$((PASS + 1))
  fi
}

# 1. Script syntax, executable bit, header metadata, and standing-rule guards
check "script_executable" test -x "${TARGET_E2E_SCRIPT}"
check "bash_syntax" /bin/bash -n "${TARGET_E2E_SCRIPT}"
check_contains "header_bead" "${TARGET_E2E_SCRIPT}" "bead=N40-CX"
check_contains "header_milestone" "${TARGET_E2E_SCRIPT}" "milestone=M0"
check_contains "header_labels" "${TARGET_E2E_SCRIPT}" "labels=delivery,registry"
check_contains "header_gates" "${TARGET_E2E_SCRIPT}" "gates=GATE-GAUNT-01,GATE-GAUNT-10"
check_contains "header_plants" "${TARGET_E2E_SCRIPT}" "plants=inert-plant,drop-plant,private-field,stale-tag"
check_contains "uses_frob_target_dir" "${TARGET_E2E_SCRIPT}" "frob_target_dir"
check_contains "uses_disk_preflight" "${TARGET_E2E_SCRIPT}" "frob_disk_preflight"
check_not_contains "no_record_gate" "${TARGET_E2E_SCRIPT}" "record_gate"
check_not_contains "no_rm_rf" "${TARGET_E2E_SCRIPT}" "rm -rf"
check_not_contains "no_abs_cargo" "${TARGET_E2E_SCRIPT}" "/cargo"
check_not_contains "no_generic_e2e_expect_caught" "${TARGET_E2E_SCRIPT}" "e2e_expect_caught"
check "no_private_register_toml" test ! -e "${REPO_ROOT}/crates/frob-conformance/registry/counterexamples/register.toml"

# 2. Dry-run mode exits 77 and supports --milestone <m>
_dry_out=""
_dry_rc=0
_dry_out="$(/bin/bash "${TARGET_E2E_SCRIPT}" --milestone M1 --dry-run 2>&1)" || _dry_rc=$?
check "dry_run_exits_77" test "${_dry_rc}" -eq 77
check "dry_run_prints_steps_and_milestone" python3 -B - "${_dry_out}" <<'PY'
import sys
out = sys.argv[1]
for tok in (
    "bead=N40-CX",
    "milestone=M1",
    "step 1 (unit-tests)",
    "step 2 (seed-and-bite)",
    "step 3 (planted-defects)",
    "step 4 (summary)",
):
    if tok not in out:
        raise SystemExit(f"missing {tok!r} in dry-run output:\n{out}")
PY

# 3. Verify isolated early-exit `--verify-plants` arms precede Step 1, check literal e2e_plant "<name>", and exit 0
check "verify_plants_arms_isolated" python3 -B - "${TARGET_E2E_SCRIPT}" <<'PY'
import pathlib, sys
text = pathlib.Path(sys.argv[1]).read_text(encoding="utf-8")
plant_pos = text.find('_run_plant_arm()')
step1_pos = text.find('e2e_step "unit-tests"')
assert plant_pos != -1 and step1_pos != -1 and plant_pos < step1_pos, "plant arms must precede Step 1"
arm = text[plant_pos:step1_pos]
assert 'e2e_assert_eq "${_pname}:registry_check_exit"' in arm, "plant assert must carry active plant name"
assert 'exit 0' in arm, "plant arm must exit 0 cleanly for _e2e_finish"
for p in ("inert-plant", "drop-plant", "private-field", "stale-tag"):
    assert f'e2e_plant "{p}"' in arm, f'missing literal e2e_plant "{p}" in early-exit arms'
PY

# 4. Verify helper functions can be sourced without side effects
check "source_kv_field_helper" /bin/bash -c "
  set -euo pipefail
  source '${TARGET_E2E_SCRIPT}'
  val=\"\$(_kv_field 'RC_SUMMARY milestone=M0 total=70 due=45 caught=30 pending=25 stale=15' 'total')\"
  test \"\${val}\" = '70'
"

# 5. Registry, allocation block, 70 .edit fixtures, Rule 5 zero tag leaks, and printout parity
check "n40_cx_catalogue_alloc_fixtures_and_rule5" python3 -B - \
  "${CX_TOML}" "${CX_MD}" "${ALLOC_TOML}" "${GATES_TOML}" "${IDMAP_JSON}" "${FX_DIR}" "${KA_TOML}" "${KA_MD}" <<'PY'
import json, pathlib, re, sys, tomllib

cx_doc = tomllib.loads(pathlib.Path(sys.argv[1]).read_text(encoding="utf-8"))
md_text = pathlib.Path(sys.argv[2]).read_text(encoding="utf-8")
alloc_doc = tomllib.loads(pathlib.Path(sys.argv[3]).read_text(encoding="utf-8"))
gates_doc = tomllib.loads(pathlib.Path(sys.argv[4]).read_text(encoding="utf-8"))
idmap = json.loads(pathlib.Path(sys.argv[5]).read_text(encoding="utf-8"))
fx_dir = pathlib.Path(sys.argv[6])
ka_text = pathlib.Path(sys.argv[7]).read_text(encoding="utf-8")
ka_md_text = pathlib.Path(sys.argv[8]).read_text(encoding="utf-8")

# Allocations block 438..=507 before pending N13-CX
cx_blocks = [b for b in alloc_doc["block"] if b["registry"] == "cx"]
n40_idx = next(i for i, b in enumerate(cx_blocks) if b["owner"] == "N40-CX")
n13_idx = next(i for i, b in enumerate(cx_blocks) if b["owner"] == "N13-CX")
assert n40_idx < n13_idx, "N40-CX block must precede pending N13-CX block"
blk = cx_blocks[n40_idx]
assert (blk["first"], blk["last"], blk["count"], blk["status"], blk["milestone"]) == (438, 507, 70, "filled", "M0")
assert blk["tags"] == [f"RC-{i:02d}" for i in range(1, 71)]

by_id = {r["id"]: r for r in cx_doc["cx"]}
gate_ids = {g["id"] for g in gates_doc["gate"] if g.get("kind") != "kill"}
assert "N40-CX" in idmap

due_counts = {"M0": 0, "M1": 0, "M2": 0}
edit_files = sorted(fx_dir.glob("*.edit"))
assert len(edit_files) == 70, f"expected 70 .edit files, found {len(edit_files)}"

for n in range(1, 71):
    cid = f"CX-{437 + n}"
    slug = f"RC-{n:02d}"
    assert cid in by_id, f"missing {cid}"
    row = by_id[cid]
    assert row["slug"] == slug, f"{cid} expected slug {slug}"
    assert row["numeric"] is True
    assert row["plan_case"] == "numbers"
    assert row["label"] == "DESIGN"
    assert row["control_kind"] == "planted-input"
    due = row["due"]
    assert due in due_counts, f"{cid} unexpected due {due}"
    due_counts[due] += 1
    assert len(row["plant"]) == 1
    p = row["plant"][0]
    assert p["id"].startswith("N40-CX:"), f"{cid} plant id {p['id']}"
    plant_name = p["id"].split(":", 1)[1]
    assert p.get("removed_check", "").strip(), f"{cid} missing removed_check"
    exp_gates = {"GATE-GAUNT-10", "GATE-GAUNT-01"} if n in (1, 2) else {"GATE-GAUNT-10"}
    assert set(p["gates"]) == exp_gates, f"{cid} gates {p['gates']} != {exp_gates}"
    for g in p["gates"]:
        assert g in gate_ids
    fx_p = fx_dir / f"{plant_name}.edit"
    assert fx_p.is_file(), f"missing fixture {fx_p}"
    fx_raw = fx_p.read_text(encoding="utf-8")
    assert "# synthetic" in "\n".join(fx_raw.splitlines()[:8]), f"{fx_p} missing # synthetic header"
    fx_doc = tomllib.loads(fx_raw)
    assert fx_doc["cx_id"] == cid and fx_doc["slug"] == slug and fx_doc["due"] == due
    assert f"| {cid} |" in md_text, f"COUNTEREXAMPLES.md missing {cid}"

assert due_counts == {"M0": 45, "M1": 20, "M2": 5}, f"unexpected due_counts: {due_counts}"
assert f"Summary: {len(cx_doc['cx'])} counterexamples." in md_text

# Zero RC-NN provisional tag leaks in known_answers.toml or known_answers.md
rc_pat = re.compile(r'(?<![A-Za-z0-9_-])RC-(?:0[1-9]|[1-6][0-9]|70)(?![A-Za-z0-9_-])')
assert not rc_pat.search(ka_text), "RC-NN tag leaked in known_answers.toml"
assert not rc_pat.search(ka_md_text), "RC-NN tag leaked in docs/gauntlet/known_answers.md"
PY

# 6. Verify _plant_output_proves_catch rejects missing-cargo (127), compile errors, and unrelated panics
test_plant_catch_proof() (
  set -euo pipefail
  # shellcheck source=scripts/e2e/register_controls.sh
  source "${TARGET_E2E_SCRIPT}"
  tmp_dir="$(mktemp -d "${TMPDIR:-/tmp}/rc-plant-proof.XXXXXX")"
  f_empty="${tmp_dir}/empty.out"
  f_compile="${tmp_dir}/compile.out"
  f_unrelated="${tmp_dir}/unrelated.out"
  f_wrong_row="${tmp_dir}/wrong_row.out"
  f_auth="${tmp_dir}/auth.out"
  : > "${f_empty}"
  printf 'error[E0425]: cannot find value in this scope\n' > "${f_compile}"
  printf 'test e2e_n40_cx_verify_and_seed ... FAILED\nthread panicked at unrelated IO error\n' > "${f_unrelated}"
  printf 'test e2e_n40_cx_verify_and_seed ... FAILED\nvalidate_cx failed: [CxValidationError { id: "CX-999", reason: PlantMissing }]\n' > "${f_wrong_row}"
  printf 'test e2e_n40_cx_verify_and_seed ... FAILED\nvalidate_cx failed: [CxValidationError { id: "CX-438", reason: PlantMissing }]\n' > "${f_auth}"

  if _plant_output_proves_catch 127 "e2e_n40_cx_verify_and_seed" "PlantMissing" "CX-438" "${f_empty}"; then exit 1; fi
  if _plant_output_proves_catch 101 "e2e_n40_cx_verify_and_seed" "PlantMissing" "CX-438" "${f_compile}"; then exit 1; fi
  if _plant_output_proves_catch 101 "e2e_n40_cx_verify_and_seed" "PlantMissing" "CX-438" "${f_unrelated}"; then exit 1; fi
  if _plant_output_proves_catch 101 "e2e_n40_cx_verify_and_seed" "PlantMissing" "CX-438" "${f_wrong_row}"; then exit 1; fi
  if _plant_output_proves_catch 0 "e2e_n40_cx_verify_and_seed" "PlantMissing" "CX-438" "${f_auth}"; then exit 1; fi
  _plant_output_proves_catch 101 "e2e_n40_cx_verify_and_seed" "PlantMissing" "CX-438" "${f_auth}"
)
check "plant_catch_proves_authentic_libtest_diagnostic" test_plant_catch_proof

# 7. Verify all 7 named unit tests, 70 cx_<nnn>_* bindings, and zero RC-NN tokens in Rust fn names
check "named_tests_70_bindings_and_no_rc_fn" python3 -B - "${TEST_RS}" <<'PY'
import pathlib, re, sys
src = pathlib.Path(sys.argv[1]).read_text(encoding="utf-8")
required = [
    "fn register_controls_bite(",
    "fn clean_fixture_passes_all(",
    "fn mutants_touch_scratch_only(",
    "fn ids_append_only(",
    "fn schema_fields_only(",
    "fn block_request_of_70(",
    "fn due_counts(",
    "fn e2e_n40_cx_verify_and_seed(",
]
for sig in required:
    assert sig in src, f"missing named test {sig}"
for num in range(438, 508):
    assert f"fn cx_{num}_" in src, f"missing generated test fn cx_{num}_*"
fn_names = re.findall(r'\bfn\s+([A-Za-z0-9_]+)\s*\(', src)
rc_fn = re.compile(r'(?<![a-z0-9])rc_(?:0[1-9]|[1-6][0-9]|70)(?![a-z0-9])')
for name in fn_names:
    assert not rc_fn.search(name.lower()), f"provisional RC tag leaked into fn `{name}`"
PY

# 8. Verify oracle fixture allowlist matches all 70 tracked .edit files and that all closed
#    catching tests exist as real non-ignored #[test] functions outside register_controls.rs.
check "oracle_allowlist_and_bound_catching_tests" python3 -B - \
  "${REPO_ROOT}" "${FX_DIR}" "${TEST_RS}" "${REPO_ROOT}/crates/frob-conformance/src/oracles.rs" <<'PY'
import pathlib, re, sys

root = pathlib.Path(sys.argv[1])
fx_dir = pathlib.Path(sys.argv[2])
test_rs = pathlib.Path(sys.argv[3]).read_text(encoding="utf-8")
oracles_rs = pathlib.Path(sys.argv[4]).read_text(encoding="utf-8")

# 1. Exact 70-for-70 match between fixtures/register_controls/*.edit and REGISTERED_REGISTER_CONTROL_EDITS
m = re.search(r"const REGISTERED_REGISTER_CONTROL_EDITS:\s*&\[&str\]\s*=\s*&\[(.*?)\];", oracles_rs, re.S)
assert m, "REGISTERED_REGISTER_CONTROL_EDITS missing in src/oracles.rs"
listed = set(re.findall(r'"(crates/frob-conformance/fixtures/register_controls/[^"]+\.edit)"', m.group(1)))
disk = {f"crates/frob-conformance/fixtures/register_controls/{p.name}" for p in fx_dir.glob("*.edit")}
assert len(listed) == 70 and listed == disk, f"oracle allowlist mismatch: listed={len(listed)} disk={len(disk)} diff={listed ^ disk}"

# 2. All closed catching tests exist as real non-ignored #[test] fns outside register_controls.rs
specs = re.findall(
    r'cx_id:\s*"(CX-\d+)".*?catching_test:\s*"([^"]+)".*?catching_bead_closed:\s*(true|false)',
    test_rs, re.S,
)
closed = [(cx, fn) for cx, fn, cl in specs if cl == "true"]
assert len(closed) == 43, f"expected 43 closed specs, found {len(closed)}"

found_tests = set()
for crate in ("frob-conformance", "xtask", "frob-core"):
    for sub in ("src", "tests"):
        base = root / "crates" / crate / sub
        if not base.is_dir():
            continue
        for rs in sorted(base.rglob("*.rs")):
            rel = rs.relative_to(root).as_posix()
            if rel == "crates/frob-conformance/tests/register_controls.rs":
                continue
            lines = rs.read_text(encoding="utf-8").splitlines()
            for idx, line in enumerate(lines):
                fm = re.match(r"^\s*(?:pub(?:\([^)]*\))?\s+)?(?:async\s+)?fn\s+([A-Za-z0-9_]+)\s*\(", line)
                if not fm:
                    continue
                ctx = lines[max(0, idx - 6):idx + 1]
                has_test = any(re.match(r"^\s*#\[test\]", l) for l in ctx)
                has_ignore = any(re.match(r"^\s*#\[ignore\b", l) for l in ctx)
                if has_test and not has_ignore:
                    found_tests.add(fm.group(1))

missing = [(cx, fn) for cx, fn in closed if fn not in found_tests]
assert not missing, f"closed N40-CX catching tests missing non-ignored #[test]: {missing}"
PY

# 9. End-to-end behavioral replay with stubbed cargo + real frob-e2e (when built)
_resolve_frob_e2e() {
  if [ -n "${INITIAL_FROB_E2E_TOOL}" ]; then
    if [ -x "${INITIAL_FROB_E2E_TOOL}" ]; then
      printf '%s' "${INITIAL_FROB_E2E_TOOL}"
      return 0
    fi
    return 1
  fi
  for _cand in \
    "${REPO_ROOT}/target/debug/frob-e2e" \
    "${RCH_TARGET_BASE:-/Volumes/SANDISK_SSD/build/rch-target}/frob-e2e/debug/frob-e2e"; do
    if [ -x "${_cand}" ]; then
      printf '%s' "${_cand}"
      return 0
    fi
  done
  return 1
}

_write_stub_cargo() {
  local stub_path="$1"
  cat > "${stub_path}" <<'STUB'
#!/usr/bin/env bash
set -euo pipefail
mode="${STUB_CARGO_MODE:-normal}"
plant="${FROB_N40_CX_PLANT:-}"
ms="${FROB_N40_CX_MILESTONE:-M0}"
is_e2e_driver=0
for arg in "$@"; do
  if [ "${arg}" = "e2e_n40_cx_verify_and_seed" ]; then
    is_e2e_driver=1
    break
  fi
done

if [ "${is_e2e_driver}" = "0" ]; then
  printf 'running 77 tests\ntest register_controls_bite ... ok\n\ntest result: ok. 77 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out\n'
  exit 0
fi

if [ -n "${plant}" ]; then
  case "${mode}" in
    survive)
      printf 'running 1 test\ntest e2e_n40_cx_verify_and_seed ... ok\n\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out\n'
      exit 0
      ;;
    compile_error)
      printf 'error[E0425]: cannot find value `missing` in this scope\n' >&2
      exit 101
      ;;
    missing_driver)
      printf 'stub cargo: simulated command not found\n' >&2
      exit 127
      ;;
    *)
      case "${plant}" in
        inert-plant)
          printf 'running 1 test\ntest e2e_n40_cx_verify_and_seed ... FAILED\n\nfailures:\n---- e2e_n40_cx_verify_and_seed stdout ----\nthread '\''e2e_n40_cx_verify_and_seed'\'' panicked at '\''N40-CX binding check not caught: CX-438 (RC-01)'\''\n\ntest result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out\n'
          exit 101
          ;;
        drop-plant)
          printf 'running 1 test\ntest e2e_n40_cx_verify_and_seed ... FAILED\n\nfailures:\n---- e2e_n40_cx_verify_and_seed stdout ----\nvalidate_cx failed: [CxValidationError { id: "CX-438", reason: PlantMissing }]\n\ntest result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out\n'
          exit 101
          ;;
        private-field)
          printf 'running 1 test\ntest e2e_n40_cx_verify_and_seed ... FAILED\n\nfailures:\n---- e2e_n40_cx_verify_and_seed stdout ----\nCounterexamples::load failed: unknown field `caught_by`\n\ntest result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out\n'
          exit 101
          ;;
        stale-tag)
          printf 'running 1 test\ntest e2e_n40_cx_verify_and_seed ... FAILED\n\nfailures:\n---- e2e_n40_cx_verify_and_seed stdout ----\nvalidate_provisional_tags failed: [TagViolation { tag: "RC-01", reason: ProvisionalTagPastDue }]\n\ntest result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out\n'
          exit 101
          ;;
        *)
          printf 'unknown plant %s\n' "${plant}" >&2
          exit 101
          ;;
      esac
      ;;
  esac
fi

# Normal Step 2 driver output
_emit_rows=70
if [ "${mode}" = "short_rows" ]; then
  _emit_rows=69
fi
_gates_h="aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
_ctrl_h="bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"
printf 'running 1 test\n'
_i=1
while [ "${_i}" -le "${_emit_rows}" ]; do
  _cx="CX-$((437 + _i))"
  _slug="$(printf 'RC-%02d' "${_i}")"
  if [ "${mode}" = "not_caught_row" ] && [ "${_i}" -eq 1 ]; then
    printf 'RC_ROW cx=%s slug=%s plant=p%d due=M0 status=not_caught expected=pass-without-control observed=none control=NC-0001\n' "${_cx}" "${_slug}" "${_i}"
  elif [ "${_i}" -le 30 ]; then
    printf 'RC_ROW cx=%s slug=%s plant=p%d due=M0 status=caught expected=ok observed=ok control=NC-%04d\n' "${_cx}" "${_slug}" "${_i}" "${_i}"
  elif [ "${_i}" -le 45 ]; then
    printf 'RC_ROW cx=%s slug=%s plant=p%d due=M0 status=stale beads=N40-05 control=NC-%04d\n' "${_cx}" "${_slug}" "${_i}" "${_i}"
  else
    printf 'RC_ROW cx=%s slug=%s plant=p%d due=M1 status=pending beads=N40-31 control=NC-%04d\n' "${_cx}" "${_slug}" "${_i}" "${_i}"
  fi
  _i=$((_i + 1))
done
if [ "${mode}" != "missing_summary" ]; then
  if [ "${mode}" = "bad_digest" ]; then
    _ctrl_h="not-a-blake3-digest"
  fi
  printf 'RC_SUMMARY milestone=%s total=70 due=45 caught=30 pending=25 stale=15 gates_blake3=%s ctrl1_blake3=%s ctrl2_blake3=%s scratch=/tmp/stub\n' \
    "${ms}" "${_gates_h}" "${_ctrl_h}" "${_ctrl_h}"
fi
printf 'test e2e_n40_cx_verify_and_seed ... ok\n\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out\n'
exit 0
STUB
  chmod +x "${stub_path}"
}

_REAL_FROB_E2E=""
if _REAL_FROB_E2E="$(_resolve_frob_e2e)"; then
  test_real_e2e_normal_and_lint() (
    set -euo pipefail
    tmp_dir="$(mktemp -d "${TMPDIR:-/tmp}/rc-e2e-normal.XXXXXX")"
    mkdir -p "${tmp_dir}/bin" "${tmp_dir}/logs" "${tmp_dir}/scratch"
    _write_stub_cargo "${tmp_dir}/bin/cargo"
    rc=0
    PATH="${tmp_dir}/bin:${PATH}" \
      FROB_E2E_TOOL="${_REAL_FROB_E2E}" \
      E2E_LOGS_ROOT="${tmp_dir}/logs" \
      E2E_SCRATCH_ROOT="${tmp_dir}/scratch" \
      STUB_CARGO_MODE="normal" \
      /bin/bash "${TARGET_E2E_SCRIPT}" --milestone M0 > "${tmp_dir}/run.out" 2> "${tmp_dir}/run.err" || rc=$?
    test "${rc}" -eq 0
    log_file="$(find "${tmp_dir}/logs" -name '*.ndjson' | head -n 1)"
    test -n "${log_file}" && test -f "${log_file}"
    "${_REAL_FROB_E2E}" lint --log "${log_file}" > "${tmp_dir}/lint.out" 2>&1
    python3 -B - "${log_file}" "${tmp_dir}/logs" <<'PY'
import json, pathlib, sys
events = [json.loads(line) for line in pathlib.Path(sys.argv[1]).read_text().splitlines() if line.strip()]
summary = [e for e in events if e.get("event") == "summary"]
assert len(summary) == 1, f"expected 1 summary event, got {len(summary)}"
assert summary[0].get("asserts_failed", 1) == 0, f"unexpected failed asserts: {summary[0]}"
neg_ctrls = [e for e in events if e.get("event") == "assert" and e.get("kind") == "negative-control" and e.get("status") == "pass" and e.get("caught") is True]
assert len(neg_ctrls) == 4, f"expected 4 passing negative-control asserts, got {len(neg_ctrls)}"
assert summary[0].get("gates_claimable") is True and summary[0].get("controls_caught") == 4, f"unexpected summary: {summary[0]}"
ev_json = next(pathlib.Path(sys.argv[2]).rglob("register_controls_summary.json"), None)
assert ev_json is not None, "missing register_controls_summary.json artifact"
doc = json.loads(ev_json.read_text())
assert doc["rows_total"] == 70 and doc["rows_due"] == 45 and doc["rows_caught"] == 30
PY
  )
  check "e2e_normal_replay_passes_real_frob_e2e_lint" test_real_e2e_normal_and_lint

  test_real_e2e_normal_fail_closed() (
    set -euo pipefail
    tmp_dir="$(mktemp -d "${TMPDIR:-/tmp}/rc-e2e-neg.XXXXXX")"
    mkdir -p "${tmp_dir}/bin"
    _write_stub_cargo "${tmp_dir}/bin/cargo"
    for bad_mode in missing_summary short_rows bad_digest not_caught_row survive; do
      mkdir -p "${tmp_dir}/${bad_mode}/logs" "${tmp_dir}/${bad_mode}/scratch"
      rc=0
      PATH="${tmp_dir}/bin:${PATH}" \
        FROB_E2E_TOOL="${_REAL_FROB_E2E}" \
        E2E_LOGS_ROOT="${tmp_dir}/${bad_mode}/logs" \
        E2E_SCRATCH_ROOT="${tmp_dir}/${bad_mode}/scratch" \
        STUB_CARGO_MODE="${bad_mode}" \
        /bin/bash "${TARGET_E2E_SCRIPT}" --milestone M0 > "${tmp_dir}/${bad_mode}/out" 2>&1 || rc=$?
      if [ "${rc}" -eq 0 ]; then
        printf 'expected non-zero exit for bad_mode=%s, got 0\n' "${bad_mode}" >&2
        exit 1
      fi
    done
  )
  check "e2e_normal_rejects_missing_summary_short_rows_bad_digest_uncaught_and_survived_plant" test_real_e2e_normal_fail_closed

  test_real_e2e_verify_plants_all_four() (
    set -euo pipefail
    tmp_dir="$(mktemp -d "${TMPDIR:-/tmp}/rc-e2e-plants.XXXXXX")"
    mkdir -p "${tmp_dir}/bin"
    _write_stub_cargo "${tmp_dir}/bin/cargo"
    for pname in inert-plant drop-plant private-field stale-tag; do
      mkdir -p "${tmp_dir}/${pname}/logs" "${tmp_dir}/${pname}/scratch"
      rc=0
      PATH="${tmp_dir}/bin:${PATH}" \
        FROB_E2E_TOOL="${_REAL_FROB_E2E}" \
        E2E_LOGS_ROOT="${tmp_dir}/${pname}/logs" \
        E2E_SCRATCH_ROOT="${tmp_dir}/${pname}/scratch" \
        E2E_PLANT_FAILURE="${pname}" \
        STUB_CARGO_MODE="normal" \
        /bin/bash "${TARGET_E2E_SCRIPT}" > "${tmp_dir}/${pname}/out" 2>&1 || rc=$?
      test "${rc}" -eq 1
      log_file="$(find "${tmp_dir}/${pname}/logs" -name '*.ndjson' | head -n 1)"
      test -n "${log_file}" && test -f "${log_file}"
      "${_REAL_FROB_E2E}" lint --log "${log_file}" > "${tmp_dir}/${pname}/lint.out" 2>&1
      python3 -B - "${log_file}" "${pname}" <<'PY'
import json, pathlib, sys
events = [json.loads(line) for line in pathlib.Path(sys.argv[1]).read_text().splitlines() if line.strip()]
pname = sys.argv[2]
failed = [e for e in events if e.get("event") == "assert" and e.get("status") == "fail"]
assert len(failed) == 1, f"{pname}: expected 1 failed assert, got {failed}"
assert pname in failed[0].get("name", ""), f"{pname}: failed assert name missing plant: {failed[0]}"
PY
    done
  )
  check "e2e_verify_plants_all_four_arms_exit_1_and_lint_0" test_real_e2e_verify_plants_all_four

  test_real_e2e_verify_plants_fail_closed() (
    set -euo pipefail
    tmp_dir="$(mktemp -d "${TMPDIR:-/tmp}/rc-e2e-plant-neg.XXXXXX")"
    mkdir -p "${tmp_dir}/bin"
    _write_stub_cargo "${tmp_dir}/bin/cargo"

    # Survived plant must exit 0 (so run-all.sh --verify-plants flags plant survival)
    mkdir -p "${tmp_dir}/survive/logs" "${tmp_dir}/survive/scratch"
    rc=0
    PATH="${tmp_dir}/bin:${PATH}" FROB_E2E_TOOL="${_REAL_FROB_E2E}" \
      E2E_LOGS_ROOT="${tmp_dir}/survive/logs" E2E_SCRATCH_ROOT="${tmp_dir}/survive/scratch" \
      E2E_PLANT_FAILURE="drop-plant" STUB_CARGO_MODE="survive" \
      /bin/bash "${TARGET_E2E_SCRIPT}" > "${tmp_dir}/survive/out" 2>&1 || rc=$?
    test "${rc}" -eq 0

    # Compile error (101 without libtest failure) and missing driver (127) must exit 2 (harness error)
    for err_mode in compile_error missing_driver; do
      mkdir -p "${tmp_dir}/${err_mode}/logs" "${tmp_dir}/${err_mode}/scratch"
      rc=0
      PATH="${tmp_dir}/bin:${PATH}" FROB_E2E_TOOL="${_REAL_FROB_E2E}" \
        E2E_LOGS_ROOT="${tmp_dir}/${err_mode}/logs" E2E_SCRATCH_ROOT="${tmp_dir}/${err_mode}/scratch" \
        E2E_PLANT_FAILURE="drop-plant" STUB_CARGO_MODE="${err_mode}" \
        /bin/bash "${TARGET_E2E_SCRIPT}" > "${tmp_dir}/${err_mode}/out" 2>&1 || rc=$?
      test "${rc}" -eq 2
    done
  )
  check "e2e_verify_plants_distinguishes_survived_compile_error_and_missing_driver" test_real_e2e_verify_plants_fail_closed
fi

printf '\nregister_controls_test: %d passed, %d failed\n' "${PASS}" "${FAIL}"
test "${FAIL}" -eq 0
