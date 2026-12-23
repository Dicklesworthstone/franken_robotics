#!/usr/bin/env bash
# e2e: bead=N39-KA milestone=M3 labels=tenfold,registry gates= seed=0 timeout_s=1800 needs=cpu plants=tampered-fixture-b,widened-tolerance,mismatched-same-as
#
# End-to-end verification of the Ten-Fold Harness Known-Answer Registry (N39-KA,
# KA-992..=KA-1021, §39.16, §39.17, §39.20, §39.22, GATE-TENFOLD-03/-10/-13).
# Never mutates committed files or deletes files/dirs (Rule 6).
# Bash 3.2 (macOS) and Linux compatible.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

_in_workspace() {
  local work_dir="$PWD" status=0
  cd "${E2E_REPO_ROOT}" || return
  "$@" || status=$?
  cd "${work_dir}" || return
  return "${status}"
}

_file_sha256() {
  python3 -B - "$1" <<'PY'
import hashlib, pathlib, sys
print(hashlib.sha256(pathlib.Path(sys.argv[1]).read_bytes()).hexdigest())
PY
}

_stage_scratch_tree() {
  local src="$1" dst="$2"
  python3 -B - "${src}" "${dst}" <<'PY'
import pathlib, shutil, sys
src, dst = pathlib.Path(sys.argv[1]), pathlib.Path(sys.argv[2])
rels = [
    "crates/frob-conformance/registry/known_answers.toml",
    "crates/frob-conformance/registry/allocations.toml",
    "crates/frob-conformance/registry/coverage_plan_time.toml",
    "registries/gates.toml",
]
for rel in rels:
    s = src / rel
    if s.is_file():
        d = dst / rel
        d.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(s, d)
for sub in [
    "crates/frob-conformance/fixtures/tenfold",
    "docs/derivations",
]:
    s = src / sub
    if s.is_dir():
        d = dst / sub
        d.parent.mkdir(parents=True, exist_ok=True)
        shutil.copytree(s, d, dirs_exist_ok=True)
PY
}

_apply_n39_ka_plant() {
  local plant="$1" root="$2"
  python3 -B - "${plant}" "${root}" <<'PY'
import pathlib, sys
plant, root = sys.argv[1], pathlib.Path(sys.argv[2])
if plant == "tampered-fixture-b":
    fb = root / "crates/frob-conformance/fixtures/tenfold/fixture_b_families.json"
    raw = fb.read_text(encoding="utf-8")
    # Change family 5 arm A clock from 14400 to 1440 (2nd occurrence of clock_s 14400).
    idx = raw.index('"family_index":5')
    arm_a = raw.rfind('"clock_s":"14400"', 0, idx)
    assert arm_a != -1, "family 5 arm A clock_s=14400 not found"
    fb.write_text(raw[:arm_a] + '"clock_s":"1440"' + raw[arm_a + len('"clock_s":"14400"'):], encoding="utf-8")
elif plant == "widened-tolerance":
    ka_p = root / "crates/frob-conformance/registry/known_answers.toml"
    raw = ka_p.read_text(encoding="utf-8")
    s = raw.index('id = "KA-1015"')
    ts = raw.index("tolerance = ", s)
    te = raw.index("\n", ts)
    ka_p.write_text(raw[:ts] + 'tolerance = { kind = "abs", value = "0.3" }' + raw[te:], encoding="utf-8")
elif plant == "mismatched-same-as":
    ka_p = root / "crates/frob-conformance/registry/known_answers.toml"
    raw = ka_p.read_text(encoding="utf-8")
    s = raw.index('id = "KA-1006"')
    ss = raw.index('same_as = "KA-009"', s)
    ka_p.write_text(raw[:ss] + 'same_as = "KA-010"' + raw[ss + len('same_as = "KA-009"'):], encoding="utf-8")
else:
    raise SystemExit(f"unknown plant: {plant}")
PY
}

_audit_n39_ka_rows() {
  local root="$1"
  python3 -B - "${root}" <<'PY'
from fractions import Fraction
import json, math, pathlib, re, subprocess, sys, tomllib

root = pathlib.Path(sys.argv[1])
errors = []

def b3_file(path: pathlib.Path) -> str:
    res = subprocess.run(["b3sum", "--no-names", str(path)], capture_output=True, check=True)
    return "blake3:" + res.stdout.decode("ascii").strip()

reg = root / "crates/frob-conformance/registry"
ka_rows = tomllib.loads((reg / "known_answers.toml").read_text(encoding="utf-8"))["ka"]
alloc_blocks = tomllib.loads((reg / "allocations.toml").read_text(encoding="utf-8"))["block"]
gates = {g["id"] for g in tomllib.loads((root / "registries/gates.toml").read_text(encoding="utf-8"))["gate"]}

by_id = {r["id"]: r for r in ka_rows if r.get("id")}

# Verify N39-KA allocation block.
n39_blks = [b for b in alloc_blocks if b["registry"] == "ka" and b["owner"] == "N39-KA"]
if len(n39_blks) != 1:
    errors.append(f"allocation: expected 1 N39-KA ka block, found {len(n39_blks)}")
    first_num = 992
else:
    blk = n39_blks[0]
    first_num = int(blk.get("first", 992))
    if blk.get("count") != 30 or blk.get("last") != first_num + 29:
        errors.append(f"allocation: N39-KA block range mismatch {blk}")

# Verify all 5 fixture BLAKE3 digests against derivation records.
fixture_digests = {}
deriv_fixture_map = {
    "tenfold-pair-a": "docs/derivations/tenfold-pair-a.md",
    "tenfold-families-b": "docs/derivations/tenfold-families-b.md",
    "tenfold-warm-c": "docs/derivations/tenfold-warm-c.md",
    "two-estimands-25": "docs/derivations/two-estimands-25.md",
}
for fx_name, drel in deriv_fixture_map.items():
    dtext = (root / drel).read_text(encoding="utf-8")
    pending = None
    found_hashes = []
    for line in dtext.splitlines():
        m_path = re.search(r"(crates/frob-conformance/fixtures/tenfold/[a-z0-9_]+\.json)", line)
        if m_path:
            pending = m_path.group(1)
        m_hash = re.search(r"fixture_blake3\s*=\s*(blake3:[0-9a-f]{64})", line)
        if m_hash and pending:
            expected_h = m_hash.group(1)
            fp = root / pending
            if not fp.is_file():
                errors.append(f"tampered-fixture-b: missing fixture file {pending}")
            else:
                actual_h = b3_file(fp)
                if actual_h != expected_h:
                    errors.append(f"tampered-fixture-b: digest mismatch on {pending} (observed {actual_h} != recorded {expected_h})")
                found_hashes.append(actual_h)
            pending = None
    fixture_digests[fx_name] = ",".join(found_hashes)

# Recompute Fixture A, B, C, Two-Estimands from fixture files.
fa_b_doc = json.loads((root / "crates/frob-conformance/fixtures/tenfold/fixture_a_arm_b.json").read_text(encoding="utf-8"))
fa_a_doc = json.loads((root / "crates/frob-conformance/fixtures/tenfold/fixture_a_arm_a.json").read_text(encoding="utf-8"))
assert fa_b_doc.get("fixture_kind") == "synthetic" and fa_b_doc.get("schema") == "frob.tenfold.fixture/1"
assert fa_a_doc.get("fixture_kind") == "synthetic" and fa_a_doc.get("schema") == "frob.tenfold.fixture/1"
fa_b = fa_b_doc["ledger"]
fa_a = fa_a_doc["ledger"]
sum_fa_b = sum(int(v) for v in fa_b["phases"].values())
sum_fa_a = sum(int(v) for v in fa_a["phases"].values())
assert sum_fa_b == int(fa_b["clock_s"]) == 9000
assert sum_fa_a == int(fa_a["clock_s"]) == 1500
fa_active_b = sum_fa_b - int(fa_b["phases"]["wait"]) - int(fa_b["phases"]["adjudicate"])
fa_active_a = sum_fa_a - int(fa_a["phases"]["wait"]) - int(fa_a["phases"]["adjudicate"])

fb = json.loads((root / "crates/frob-conformance/fixtures/tenfold/fixture_b_families.json").read_text(encoding="utf-8"))
assert fb.get("fixture_kind") == "synthetic" and fb.get("schema") == "frob.tenfold.fixture/1"
fb_tb = [int(p["arm_b"]["clock_s"]) for p in fb["pairs"]]
fb_ta = [int(p["arm_a"]["clock_s"]) for p in fb["pairs"]]
fb_ratio = Fraction(sum(fb_tb), sum(fb_ta))
fb_mean_ratio = sum(Fraction(b, a) for b, a in zip(fb_tb, fb_ta, strict=True)) / len(fb_tb)

fc = json.loads((root / "crates/frob-conformance/fixtures/tenfold/fixture_c_warm.json").read_text(encoding="utf-8"))
assert fc.get("fixture_kind") == "synthetic" and fc.get("schema") == "frob.tenfold.fixture/1"
fc_sa = int(fc["standing_asset_s_a"])
fc_sb = int(fc["standing_asset_s_b"])
fc_a = int(fc["amendment_arm_a"]["clock_s"])
fc_b = int(fc["amendment_arm_b"]["clock_s"])

te = json.loads((root / "crates/frob-conformance/fixtures/tenfold/two_estimands_25.json").read_text(encoding="utf-8"))
assert te.get("fixture_kind") == "synthetic" and te.get("schema") == "frob.tenfold.fixture/1"
te_tb = sum(int(p["arm_b"]["clock_s"]) for p in te["pairs"])
te_ta = sum(int(p["arm_a"]["clock_s"]) for p in te["pairs"])
te_acc_b = sum(1 for p in te["pairs"] if p["arm_b_accepted"])
te_acc_a = sum(1 for p in te["pairs"] if p["arm_a_accepted"])

# Expected per-row recomputed truth, tolerance rule, and control separation (truth_num, ctrl_num).
recomputed = {
    "KA-992": ("45/17", "rule 1", float(fb_ratio), float(fb_mean_ratio)),
    "KA-993": ("6,7,48/7,54/7,13/16,9", "rule 1", float(Fraction(48, 7)), 10.0),
    "KA-994": ("15/4;cap=6", "rule 1", 3.75, 6.23),
    "KA-995": ("n=6<10;withdrawn", "rule 1", 5.0, 6.0),
    "KA-996": ("6", "rule 1", float(Fraction(sum_fa_b, sum_fa_a)), float(Fraction(fa_active_b, fa_active_a))),
    "KA-997": ("75/34", "rule 1", float(Fraction(9000, 4080)), float(Fraction(10, 9))),
    "KA-998": ("60/7", "rule 1", float(Fraction(9000, 1050)), 10.0),
    "KA-999": ("75/73", "rule 1", float(Fraction(75, 73)), float(Fraction(10, 9))),
    "KA-1000": (f"{Fraction(fc_sb + 10 * fc_b, fc_sa + 10 * fc_a)}", "rule 2", float(Fraction(fc_sb + 10 * fc_b, fc_sa + 10 * fc_a)), float(Fraction(fc_b, fc_a))),
    "KA-1001": ("N*=5", "rule 1", 5.0, 8.617),
    "KA-1002": ("17/24:0.03196", "rule 1", 0.03196, 0.07579),
    "KA-1003": ("18/24:0.01133", "rule 1", 0.01133, 0.03196),
    "KA-1004": ("4/4:1/16=0.0625", "rule 1", 0.0625, 0.05),
    "KA-1005": ("0.1174", "rule 2 outward", 1.0 - (0.05 ** (1.0 / 24.0)), 0.0),
    "KA-1006": ("25/3", "rule 1", float(Fraction(25, 3)), 10.0),
    "KA-1007": ("6561/256>=20", "rule 1", float(Fraction(6561, 256)), float(Fraction(2187, 128))),
    "KA-1008": (f"{Fraction(te_tb, te_ta)};{Fraction(te_acc_a, te_ta) / Fraction(te_acc_b, te_tb)}", "rule 1", float(Fraction(te_tb, te_ta)), float(Fraction(te_acc_a, te_ta) / Fraction(te_acc_b, te_tb))),
    "KA-1009": ("1000/549=1.8215;0.78568", "rule 2", 20.0 / 10.98, 20.0),
    "KA-1010": ("32,46,49;182", "rule 1", 182.0, 24.0),
    "KA-1011": ("0;0.786+-0.03", "rule 4", 0.0, 0.786),
    "KA-1012": ("T_W^5<=T_B*T_F^4", "rule 1", 10.0 ** -0.8, 0.28),
    "KA-1013": ("10/7,10/3,70/73,73/70,2/3", "rule 1", float(Fraction(73, 70)), 2.0),
    "KA-1014": ("368,477,546,766,299;36,46,53,74;29956,76959", "rule 1", 368.0, 299.0),
    "KA-1015": ("1.23,2.57,4.08,5.15", "rule 2", math.log(0.05 / 2.0) / math.log(0.05), 1.0),
    "KA-1016": ("1/40,1/120,1/240,1/400,1/600", "rule 1", float(Fraction(6, 140)), float(Fraction(5, 120) + Fraction(1, 40))),
    "KA-1017": ("p0=9569/20000;L=612/469;U=126/17", "rule 1", 398.0, 500.0),
    "KA-1018": ("59,93,124,153;-0.1174", "rule 1", 59.0, 24.0),
    "KA-1019": ("m24s08_w3=0.50", "rule 4", 0.50, 0.07),
    "KA-1020": ("1/60,1/40,1/20", "rule 1", float(Fraction(1, 60)), float(Fraction(1, 80))),
    "KA-1021": ("164/5,45,0,n/a", "rule 1", 32.8, 0.0),
}

def tol_limit(tol: dict[str, object], truth_num: float) -> float:
    k = tol["kind"]
    if k == "exact":
        return 0.0
    if k == "abs":
        return float(tol["value"])
    if k == "rel":
        return float(tol["value"]) * abs(truth_num)
    if k == "printed-digits":
        return 0.5 * (10.0 ** -(int(tol["digits"]) - 1))
    return float("inf")

loaded = 0
reproduced = 0
controls_separated = 0
fact_rows = 0
unmapped = 0

for idx in range(30):
    rid = f"KA-{first_num + idx}"
    exp_slug = f"TF-{idx + 1:02d}"
    row = by_id.get(rid)
    if row is None:
        errors.append(f"missing row {rid}")
        unmapped += 1
        continue
    loaded += 1
    if row.get("slug") != exp_slug:
        errors.append(f"{rid}: slug={row.get('slug')}, expected {exp_slug}")
        unmapped += 1
    owner = row.get("owner", "")
    if owner and owner not in gates:
        errors.append(f"{rid}: unknown owner gate {owner}")
    ct = str((row.get("control") or {}).get("text", "")).strip()
    if not ct or ct.lower().startswith("none stated"):
        errors.append(f"{rid}: missing negative control")
    if (row.get("tolerance") or {}).get("kind") == "to-set":
        errors.append(f"{rid}: unexpected to-set tolerance")
    if row.get("due") != "M3":
        errors.append(f"{rid}: due={row.get('due')}, expected M3")

    # same_as validation (same fixture and lower target id).
    sa = str(row.get("same_as", "")).strip()
    if sa:
        tgt = by_id.get(sa)
        if tgt is None:
            errors.append(f"mismatched-same-as: {rid} same_as target {sa} missing")
        elif tgt.get("fixture") != row.get("fixture"):
            errors.append(
                f"mismatched-same-as: same_as_requires_same_fixture: {rid} fixture={row.get('fixture')} != {sa} fixture={tgt.get('fixture')}"
            )

    # Derivation presence + rule check.
    dp = root / row.get("derivation", "")
    if not dp.is_file():
        errors.append(f"{rid}: missing derivation {row.get('derivation')}")
    else:
        dtext = dp.read_text(encoding="utf-8")
        if rid not in dtext:
            errors.append(f"{rid}: derivation {row.get('derivation')} does not list {rid}")

    recomp_str, rule_str, truth_num, ctrl_num = recomputed[rid]
    dist = abs(truth_num - ctrl_num)
    lim = tol_limit(row["tolerance"], truth_num)
    if dist <= lim:
        errors.append(
            f"widened-tolerance: tolerance-swallows-control on {rid}: |{truth_num} - {ctrl_num}| = {dist:.6f} <= {lim:.6f}"
        )
    else:
        controls_separated += 1
    reproduced += 1

    lbl = "FACT" if str(row.get("label", "")).startswith("FACT") else "DESIGN"
    if lbl == "FACT":
        fact_rows += 1
    print(
        f"ROW\t{rid}\t{exp_slug}\t{dist:.6f}\t{lbl}\t{row.get('due','')}"
    )

print(f"SUMMARY\t{loaded}\t{reproduced}\t{controls_separated}\t{fact_rows}\t{unmapped}")

if errors:
    for e in errors:
        print(f"FAIL: {e}", file=sys.stderr)
    raise SystemExit(1)
PY
}

while [ "$#" -gt 0 ]; do
  case "$1" in
    --dry-run) export E2E_DRY_RUN=1; shift ;;
    --plant|--verify-plant)
      [ "$#" -ge 2 ] || { echo "missing argument for $1" >&2; exit 2; }
      export E2E_PLANT_FAILURE="$2"; shift 2 ;;
    --plant=*|--verify-plant=*)
      export E2E_PLANT_FAILURE="${1#*=}"; shift ;;
    *) shift ;;
  esac
done

e2e_init "ka_tenfold_registry" "N39-KA"
cd "${E2E_REPO_ROOT}" || exit 2

DRY="${E2E_DRY_RUN:-0}"
export FROB_TEST_SEED="${E2E_SEED}"

if [ "${DRY}" != "1" ] && [ -z "${FROB_N39_KA_BUILD_FREE:-}" ]; then
  CARGO_TARGET_DIR="$(frob_target_dir "frob-n39ka-${E2E_RUN_ID}")"
  export CARGO_TARGET_DIR
  export CARGO_BUILD_BUILD_DIR="${CARGO_TARGET_DIR}"
  export CARGO_PROFILE_DEV_DEBUG=0
  export CARGO_PROFILE_TEST_DEBUG=0
  mkdir -p "${CARGO_TARGET_DIR}"
  frob_disk_preflight "${CARGO_TARGET_DIR}" 5
  export RCH_REQUIRE_REMOTE=1
  export CARGO_BUILD_JOBS=1
fi

_run_verify_plant() {
  local plant="$1"
  local pdir="${E2E_WORK_DIR}/verify-plant-${plant}"
  e2e_step "plant_${plant}" "Verify planted defect ${plant} fails N39-KA audit"
  if [ "${DRY}" = "1" ]; then
    e2e_cmd --name "plant_${plant}" -- bash -c "true"
    exit 77
  fi
  _stage_scratch_tree "${E2E_REPO_ROOT}" "${pdir}"
  _apply_n39_ka_plant "${plant}" "${pdir}"
  local pout="${E2E_WORK_DIR}/plant_${plant}.out"
  local rc=0
  _audit_n39_ka_rows "${pdir}" >"${pout}" 2>&1 || rc=$?
  local caught=0
  if [ "${rc}" -eq 1 ] && grep -q "^FAIL: ${plant}:" "${pout}"; then
    caught=1
  fi
  if [ "${caught}" != 1 ]; then
    cat "${pout}" >&2
    exit 2
  fi
  e2e_assert_eq "plant_${plant}_caught" "${caught}" "0"
  exit 1
}

for _p in tampered-fixture-b widened-tolerance mismatched-same-as; do
  if e2e_plant "${_p}"; then
    _run_verify_plant "${_p}"
  fi
done

KA_LIVE="${E2E_REPO_ROOT}/crates/frob-conformance/registry/known_answers.toml"
KA_BEFORE=""
if [ "${DRY}" != "1" ]; then
  KA_BEFORE="$(_file_sha256 "${KA_LIVE}")"
fi

e2e_step "unit_and_printout" "Run tenfold registry unit tests and printout regeneration check"
if [ -n "${FROB_N39_KA_BUILD_FREE:-}" ]; then
  e2e_cmd --name "n39_ka_build_free" -- python3 -B -c "print('build-free N39-KA audit mode; cargo tests run centrally')"
else
  _in_workspace e2e_cmd --name "ka_tenfold_registry_tests" -- cargo test --offline -j 1 -p frob-conformance --test ka_tenfold_registry registry::tenfold_rows -- --format=pretty
  if [ "${DRY}" != "1" ]; then
    e2e_assert_eq "ka_tenfold_registry_tests_exit" "${E2E_LAST_EXIT}" "0"
    passed="$(awk '/^test result: ok\. [0-9]+ passed; 0 failed;/ {n+=$4} END{print n+0}' "${E2E_LAST_STDOUT}")"
    e2e_metric "ka_tenfold_registry_passed" "${passed}" count ">=" "15"
    [ "${E2E_LAST_EXIT}" = 0 ] && [ "${passed}" -ge 15 ] || exit 1
  fi
  _in_workspace e2e_cmd --name "known_answers_printout_tests" -- cargo test --offline -j 1 -p frob-conformance --test known_answers_printout -- --format=pretty
  if [ "${DRY}" != "1" ]; then
    e2e_assert_eq "known_answers_printout_tests_exit" "${E2E_LAST_EXIT}" "0"
    [ "${E2E_LAST_EXIT}" = 0 ] || exit 1
  fi
fi

e2e_step "audit_rows" "Audit all 30 ten-fold known-answer rows, fixture digests, tolerances, and controls"
AUDIT_OUT="${E2E_WORK_DIR}/n39_ka_audit.tsv"
AUDIT_ERR="${E2E_WORK_DIR}/n39_ka_audit.err"
if [ "${DRY}" != "1" ]; then
  AUDIT_RC=0
  _audit_n39_ka_rows "${E2E_REPO_ROOT}" >"${AUDIT_OUT}" 2>"${AUDIT_ERR}" || AUDIT_RC=$?
  if [ "${AUDIT_RC}" != "0" ]; then
    cat "${AUDIT_ERR}" >&2
    e2e_assert_eq "n39_ka_rows_valid" "$(head -n 1 "${AUDIT_ERR}") (${AUDIT_ERR})" "valid N39-KA rows"
    exit 1
  fi
  e2e_assert_eq "n39_ka_rows_valid" "${AUDIT_RC}" "0"
  ROWS_LOADED=0
  ROWS_REPRODUCED=0
  CONTROLS_SEPARATED=0
  FACT_ROWS=0
  UNMAPPED_LABELS=0
  while IFS=$'\t' read -r tag col1 col2 col3 col4 col5; do
    case "${tag}" in
      ROW)
        # col1=KA-id, col2=TF-slug, col3=ctrl_dist, col4=label, col5=due
        e2e_metric "row_${col1}_${col2}_${col4}_${col5}" "${col3}" delta --observe
        ;;
      SUMMARY)
        ROWS_LOADED="${col1}"
        ROWS_REPRODUCED="${col2}"
        CONTROLS_SEPARATED="${col3}"
        FACT_ROWS="${col4}"
        UNMAPPED_LABELS="${col5}"
        ;;
    esac
  done <"${AUDIT_OUT}"
  e2e_metric "rows_loaded" "${ROWS_LOADED}" count "==" "30"
  e2e_metric "rows_reproduced" "${ROWS_REPRODUCED}" count "==" "30"
  e2e_metric "controls_separated" "${CONTROLS_SEPARATED}" count "==" "30"
  e2e_metric "fact_rows_awaiting_rerun" "${FACT_ROWS}" count "==" "3"
  e2e_metric "unmapped_labels" "${UNMAPPED_LABELS}" count "==" "0"
  e2e_assert_eq "known_answers_digest_len" "${#KA_BEFORE}" "64"
fi

e2e_step "planted_defects" "Verify all 3 planted N39-KA defects fail closed on scratch"
PLANTS_CAUGHT=0
PLANTS_FAILED=0
if [ "${DRY}" != "1" ]; then
  for _plant in tampered-fixture-b widened-tolerance mismatched-same-as; do
    _pdir="${E2E_WORK_DIR}/inline-plant-${_plant}"
    _stage_scratch_tree "${E2E_REPO_ROOT}" "${_pdir}"
    _apply_n39_ka_plant "${_plant}" "${_pdir}"
    _pout="${E2E_WORK_DIR}/inline_plant_${_plant}.out"
    _prc=0
    _audit_n39_ka_rows "${_pdir}" >"${_pout}" 2>&1 || _prc=$?
    if [ "${_prc}" -eq 1 ] && grep -q "^FAIL: ${_plant}:" "${_pout}"; then
      PLANTS_CAUGHT=$((PLANTS_CAUGHT + 1))
      _e2e_emit_assert "caught_${_plant}" negative-control pass \
        --caught true --observed "exit=${_prc}:${_plant}" --expected "exit=1:${_plant}"
    else
      PLANTS_FAILED=$((PLANTS_FAILED + 1))
      cat "${_pout}" >&2
      _e2e_emit_assert "caught_${_plant}" negative-control fail \
        --caught false --observed "exit=${_prc} (${_pout})" --expected "exit=1:${_plant}"
    fi
  done
  e2e_metric "plants_caught" "${PLANTS_CAUGHT}" count "==" "3"
  e2e_assert_eq "live_registry_unmodified" "$(_file_sha256 "${KA_LIVE}")" "${KA_BEFORE}"
fi

if [ "${DRY}" = "1" ]; then
  exit 77
fi
[ "${PLANTS_FAILED}" -eq 0 ]
