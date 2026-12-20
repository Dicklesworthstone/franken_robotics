#!/usr/bin/env bash
# e2e: bead=N22-KA milestone=M1 labels=reflex,registry gates= seed=0 timeout_s=1800 needs=cpu plants=edited-truth,deleted-row,swapped-controls
#
# End-to-end verification of the Reflex known-answer registry (N22-KA, KA-553..=KA-575).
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
  mkdir -p "${dst}/crates/frob-conformance/registry" "${dst}/registries" "${dst}/docs/derivations"
  local f
  for f in \
    crates/frob-conformance/registry/allocations.toml \
    crates/frob-conformance/registry/known_answers.toml \
    crates/frob-conformance/registry/counterexamples.toml \
    crates/frob-conformance/registry/controls.toml \
    crates/frob-conformance/registry/coverage_plan_time.toml \
    registries/gates.toml; do
    if [ -f "${src}/${f}" ]; then
      cp "${src}/${f}" "${dst}/${f}"
    fi
  done
  cp "${src}"/docs/derivations/reflex-ka-*.md "${dst}/docs/derivations/"
}

_apply_n22_ka_plant() {
  local plant="$1" root="$2"
  python3 -B - "${plant}" "${root}" <<'PY'
import pathlib, sys

plant, root = sys.argv[1], pathlib.Path(sys.argv[2])
ka_p = root / "crates/frob-conformance/registry/known_answers.toml"
raw = ka_p.read_text(encoding="utf-8")
if plant == "edited-truth":
    s = raw.index('id = "KA-565"')
    e = raw.index('\n[[ka]]\n', s)
    edited = raw[:s] + raw[s:e].replace('"25/3"', '"8"', 1) + raw[e:]
    ka_p.write_text(edited, encoding="utf-8")
elif plant == "deleted-row":
    s = raw.index('[[ka]]\nid = "KA-560"')
    nxt = raw.find('\n[[ka]]\n', s + 1)
    edited = raw[:s] + (raw[nxt + 1:] if nxt != -1 else "")
    ka_p.write_text(edited, encoding="utf-8")
elif plant == "swapped-controls":
    s1 = raw.index('id = "KA-556"')
    c1s = raw.index('control = { text = "', s1)
    c1e = raw.index('\n', c1s)
    s2 = raw.index('id = "KA-571"')
    c2s = raw.index('control = { text = "', s2)
    c2e = raw.index('\n', c2s)
    line1 = raw[c1s:c1e]
    line2 = raw[c2s:c2e]
    edited = raw[:c1s] + line2 + raw[c1e:c2s] + line1 + raw[c2e:]
    ka_p.write_text(edited, encoding="utf-8")
else:
    raise SystemExit(f"unknown plant: {plant}")
PY
}

_audit_n22_ka_rows() {
  local root="$1"
  python3 -B - "${root}" <<'PY'
from collections import Counter
from fractions import Fraction
import pathlib, sys, tomllib

root = pathlib.Path(sys.argv[1])
errors = []

registry = root / "crates/frob-conformance/registry"
ka_rows = tomllib.loads((registry / "known_answers.toml").read_text())["ka"]
controls = tomllib.loads((registry / "controls.toml").read_text())["control"]
by_nc = {c["id"]: c for c in controls}
if len(by_nc) != len(controls):
    errors.append("duplicate control identifier")
gates = {g["id"] for g in tomllib.loads((root / "registries/gates.toml").read_text(encoding="utf-8"))["gate"]}
by_id = {r["id"]: r for r in ka_rows if r.get("id")}
counts = Counter(r.get("id") for r in ka_rows)

no_ctrl = {"KA-559", "KA-561", "KA-567", "KA-569"}
to_set = {"KA-562", "KA-563"}

for n in range(553, 576):
    rid = f"KA-{n}"
    row = by_id.get(rid)
    if row is None:
        errors.append(f"deleted-row: {rid} absent from known_answers.toml")
        continue
    if counts[rid] != 1:
        errors.append(f"duplicate-row: {rid} occurs {counts[rid]} times")
    if row.get("owner") not in gates:
        errors.append(f"{rid}: unknown owner gate `{row.get('owner')}`")
    dp = root / row.get("derivation", "")
    if not dp.is_file():
        errors.append(f"{rid}: obligation:derivation missing {dp}")
        continue
    doc = dp.read_text(encoding="utf-8")
    meta = tomllib.loads(doc.split("+++", 2)[1])
    carriers = [c.strip() for c in meta["carrier"].split(",")]
    if rid not in meta["rows"] or not all(carriers) or not (meta.get("tests") or meta.get("pending")):
        errors.append(f"{rid}: missing row, owner or test binding in {dp}")
    if "pending" in meta and meta["pending"] not in carriers:
        errors.append(f"{rid}: unrelated pending bead {meta['pending']}")
    for field, value in [
        ("Owner gate", row["owner"]),
        ("Tier / sites", f"`{row['tier']}` · {', '.join(row['sites'])}"),
        ("Due", f"`{row['due']}`"),
        ("Truth", row["truth"]["value"]),
    ]:
        if f"- **{field}:** {value}" not in doc.splitlines():
            errors.append(f"{rid}: {field}={value!r} differs from {dp}")
    cell = row["control"]
    links = cell["nc"]
    absent = cell["text"].strip().lower() == "none stated"
    if not cell["text"].strip() or absent != (rid in no_ctrl) or (absent and links):
        errors.append(f"{rid}: unexpected control status")
    if len(links) != len(set(links)):
        errors.append(f"{rid}: duplicate control link")
    for nc in links:
        ctrl = by_nc.get(nc)
        if not ctrl or ctrl["seed"] != rid or row["owner"] not in ctrl["gate"]:
            errors.append(f"{rid}: {nc} does not protect {row['owner']}")
    unset = row["tolerance"]["kind"] == "to-set"
    if unset != (rid in to_set):
        errors.append(f"{rid}: unexpected tolerance status")
    missing = [name for name, needed in (("control", not links), ("tolerance", unset)) if needed]
    st = "obligation:" + "+".join(missing) if missing else "eligible"
    print(f"ROW\t{rid}\t{row.get('tier','')}\t{row.get('due','')}\t{st}")

ka565 = by_id.get("KA-565")
support = Fraction(25, 10) / Fraction(3, 10)
if ka565 is not None and ka565.get("truth", {}).get("value", "").strip() != str(support):
    errors.append("edited-truth: KA-565 stored truth differs from exact 25/3")

ka556 = by_id.get("KA-556")
ka571 = by_id.get("KA-571")
if ka556 is not None and "dual cone" not in ka556.get("control", {}).get("text", "").lower():
    errors.append("swapped-controls: KA-556 control does not match GATE-REFLEX-05 dual-cone certificate")
if ka571 is not None and "box" not in ka571.get("control", {}).get("text", "").lower():
    errors.append("swapped-controls: KA-571 control does not match GATE-SHIELD-02 shield projection")

if errors:
    for e in errors:
        print(f"FAIL: {e}", file=sys.stderr)
    raise SystemExit(1)
PY
}

# N38a-13 selects the carrier table from each row's tier. A chapter run also
# includes the later slug-only cases, which must balance but are outside N22-KA.
_n22_tier_outcomes() {
  python3 -B - "$@" <<'PY'
from collections import Counter
import json, pathlib, sys, tomllib

root, receipt, seed, code = sys.argv[1:]
registry = pathlib.Path(root) / "crates/frob-conformance/registry"
data = json.loads(pathlib.Path(receipt).read_bytes())

def require(ok, detail):
    if not ok:
        raise SystemExit(f"FAIL: {receipt}: {detail}")

for key, expected in [("schema", "frob.gauntlet.receipt/1"), ("tier", "G1"),
                      ("filter", "ch:22"), ("seed", int(seed))]:
    require(data[key] == expected, f"{key}={data[key]!r}, expected {expected!r}")
chapter = {f"KA-{n}" for n in range(553, 576)}
rows = {r["id"] or r["slug"]: r
        for r in tomllib.loads((registry / "known_answers.toml").read_text())["ka"]
        if r["id"] in chapter or (not r["id"] and r["section"].startswith("§22.") and int(r["due"][1:]) <= 4)}
require(chapter <= rows.keys(), f"missing rows {chapter - rows.keys()}")
expected = Counter((f"ka:{rid}@{s}", s) for rid, r in rows.items() for s in r["sites"])
actual = Counter((e["id"], e["site"]) for e in data["entries"])
require(actual == expected, f"missing={expected-actual}, unexpected={actual-expected}")
entries = {e["id"]: e for e in data["entries"]}
counts, reflex = Counter(), Counter()
gate = "GATE-GAUNT-02"
controls = {"NC-0544": gate, "NC-0545": gate}
for rid, row in rows.items():
    states = set()
    pending = not row["control"]["nc"] or row["tolerance"]["kind"] == "to-set"
    for site in row["sites"]:
        entry = entries[f"ka:{rid}@{site}"]
        state = entry["outcome"]
        require(state in (("obligation",) if pending else ("pass", "unbound")),
                f"{entry['id']} {state}: {entry.get('first_diff')}")
        if state == "pass":
            measured = entry.get("measured") or {}
            require(measured.get("value") and measured.get("threshold"), f"{entry['id']}: no measurement")
        states.add(state)
        if rid in chapter:
            print(f"site_{rid}_{row['tier']}_{site}_{state}\t1")
    outcome = "unbound" if "unbound" in states else state
    counts[outcome] += 1
    if rid in chapter:
        reflex[outcome] += 1
    if pending:
        counts["overdue"] += int(row["due"][1:]) <= 3
    else:
        controls.update(dict.fromkeys(row["control"]["nc"], row["owner"]))

seen = Counter((c["id"], c["gate"], c["outcome"]) for c in data["controls"])
require(seen == Counter((nc, owner, "caught") for nc, owner in controls.items()),
        f"missing, unexpected or missed controls: {seen}")
account = data["counts"]["known_answers"]
for key, value in dict(due=len(rows), passed=counts["pass"], unbound=counts["unbound"],
                       obligations=counts["obligation"], obligations_due_by_m3=counts["overdue"],
                       eligible=counts["pass"] + counts["unbound"], conditional=0, failed=0,
                       skipped_sites=0, controls_missed=0, controls_run=len(controls),
                       controls_caught=len(controls)).items():
    require(account[key] == value, f"{key}={account[key]}, expected {value}")
# Exit 101 also covers compilation errors. Accept only the documented
# reduced verdict with a complete receipt and no failed site or missed control.
blocked = counts["unbound"] or counts["overdue"]
verdict = "fail" if blocked else "pass"
require(data["gates"] == [dict(id=gate, line=verdict, reduced=True)], f"unexpected gate {data['gates']}")
require(int(code) == (101 if blocked else 0), f"exit {code} disagrees with {verdict}")
for state in ("pass", "fail", "obligation", "unbound"):
    print(f"runner_rows_{state}\t{reflex[state]}")
PY
}

# Allow the build-free self-test to exercise the receipt reader in isolation.
if [[ "${BASH_SOURCE[0]}" != "$0" ]]; then return 0; fi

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

e2e_init "reflex_ka_registry" "N22-KA"
cd "${E2E_REPO_ROOT}" || exit 2

DRY="${E2E_DRY_RUN:-0}"
export FROB_TEST_SEED="${E2E_SEED}"

if [ "${DRY}" != "1" ] && [ -z "${FROB_N22_KA_BUILD_FREE:-}" ]; then
  CARGO_TARGET_DIR="$(frob_target_dir "frob-n22ka-${E2E_RUN_ID}")"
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
  e2e_step "plant_${plant}" "Verify planted defect ${plant} fails N22-KA audit"
  if [ "${DRY}" = "1" ]; then
    e2e_cmd --name "plant_${plant}" -- bash -c "true"
    exit 77
  fi
  _stage_scratch_tree "${E2E_REPO_ROOT}" "${pdir}"
  _apply_n22_ka_plant "${plant}" "${pdir}"
  local pout="${E2E_WORK_DIR}/plant_${plant}.out"
  local rc=0
  _audit_n22_ka_rows "${pdir}" >"${pout}" 2>&1 || rc=$?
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

for _p in edited-truth deleted-row swapped-controls; do
  if e2e_plant "${_p}"; then
    _run_verify_plant "${_p}"
  fi
done

KA_LIVE="${E2E_REPO_ROOT}/crates/frob-conformance/registry/known_answers.toml"
KA_BEFORE=""
if [ "${DRY}" != "1" ]; then
  KA_BEFORE="$(_file_sha256 "${KA_LIVE}")"
fi

e2e_step "unit_and_registry" "Run registry_check and known_answers_reflex unit tests"
if [ -n "${FROB_N22_KA_BUILD_FREE:-}" ]; then
  e2e_cmd --name "n22_ka_build_free" -- python3 -B -c "print('build-free N22-KA audit mode; cargo tests run centrally')"
else
  for target in registry_check known_answers_reflex; do
    _in_workspace e2e_cmd --name "cargo_${target}" -- cargo test -p frob-conformance --test "${target}" -- --format=pretty
    if [ "${DRY}" != "1" ]; then
      e2e_assert_eq "cargo_${target}_exit" "${E2E_LAST_EXIT}" "0"
      passed=$(awk '/^test result: ok\. [0-9]+ passed; 0 failed;/ {n+=$4} END{print n+0}' "${E2E_LAST_STDOUT}")
      minimum=1
      if [ "${target}" = known_answers_reflex ]; then minimum=5; fi
      e2e_metric "${target}_passed" "${passed}" count '>=' "${minimum}"
      [ "${E2E_LAST_EXIT}" = 0 ] && [ "${passed}" -ge "${minimum}" ] || exit 1
    fi
  done
fi

e2e_step "row_audit" "Audit all 23 Reflex KA rows (KA-553..=KA-575), eligibility, and controls"
if [ "${DRY}" != "1" ]; then
  AUDIT_TSV="${E2E_WORK_DIR}/n22_ka_rows.tsv"
  AUDIT_ERR="${E2E_WORK_DIR}/n22_ka_rows.err"
  AUDIT_RC=0
  _audit_n22_ka_rows "${E2E_REPO_ROOT}" >"${AUDIT_TSV}" 2>"${AUDIT_ERR}" || AUDIT_RC=$?
  if [ "${AUDIT_RC}" != 0 ]; then
    cat "${AUDIT_ERR}" >&2
    e2e_assert_eq "n22_ka_23_rows_valid" "$(head -n 1 "${AUDIT_ERR}") (${AUDIT_ERR})" "valid rows"
    exit 1
  fi

  ROWS_TOTAL=0
  ELIGIBLE_TOTAL=0
  OBL_TOL_TOTAL=0
  OBL_CTRL_TOTAL=0
  while IFS=$'\t' read -r tag rid tier due st; do
    [ "${tag}" = "ROW" ] || continue
    ROWS_TOTAL=$((ROWS_TOTAL + 1))
    case "${st}" in
      eligible) ELIGIBLE_TOTAL=$((ELIGIBLE_TOTAL + 1)) ;;
      obligation:*)
        if [[ "${st}" == *control* ]]; then OBL_CTRL_TOTAL=$((OBL_CTRL_TOTAL + 1)); fi
        if [[ "${st}" == *tolerance* ]]; then OBL_TOL_TOTAL=$((OBL_TOL_TOTAL + 1)); fi ;;
      *) exit 2 ;;
    esac
    e2e_metric "row_${rid}_${tier}_${due}_${st}" 1 count --observe
  done < "${AUDIT_TSV}"
  e2e_metric "entries_total" "${ROWS_TOTAL}" "count" "==" "23"
  e2e_metric "eligible_rows" "${ELIGIBLE_TOTAL}" count --observe
  e2e_metric "obligation_tolerance_rows" "${OBL_TOL_TOTAL}" "count" "==" "2"
  e2e_metric "obligation_control_rows" "${OBL_CTRL_TOTAL}" count '>=' 4
fi

e2e_step "tier_rows" "Inspect Reflex sites through M4 using the G1 cross-tier dispatcher"
if [ -n "${FROB_N22_KA_BUILD_FREE:-}" ]; then
  if [ "${DRY}" != 1 ]; then e2e_metric runner_executed 0 count --observe; fi
else
  export FROB_MILESTONE=M4 FROB_GAUNTLET_RECEIPTS_DIR="${E2E_WORK_DIR}/receipts"
  _in_workspace e2e_tier g1_known_answers ch:22 --expect-exit 0,101
  if [ "${DRY}" != 1 ]; then
    receipt="${E2E_LAST_RECEIPT}"
    e2e_assert_file receipt "${receipt}"
    [ -f "${receipt}" ] || exit 1
    digest=$(b3sum --no-names "${receipt}")
    e2e_assert_eq receipt_digest "${digest}.json" "${receipt##*/}"
    [ "${digest}.json" = "${receipt##*/}" ] || exit 1
    results="${E2E_WORK_DIR}/tier.tsv"
    if ! _n22_tier_outcomes "${E2E_REPO_ROOT}" "${receipt}" "${E2E_SEED}" "${E2E_LAST_EXIT}" >"${results}" 2>"${results}.err"; then
      cat "${results}.err" >&2
      e2e_assert_eq receipt_coverage "$(head -n 1 "${results}.err") (${results}.err)" "complete Reflex receipt"
      exit 1
    fi
    e2e_metric runner_executed 1 count --observe
    while IFS=$'\t' read -r name value; do
      e2e_metric "${name}" "${value}" count --observe
    done < "${results}"
  fi
fi

e2e_step "planted_defects" "Verify all 3 planted Reflex KA defects fail closed on scratch"
PLANTS_CAUGHT=0
PLANTS_FAILED=0
if [ "${DRY}" != "1" ]; then
  for _plant in edited-truth deleted-row swapped-controls; do
    _pdir="${E2E_WORK_DIR}/inline-plant-${_plant}"
    _stage_scratch_tree "${E2E_REPO_ROOT}" "${_pdir}"
    _apply_n22_ka_plant "${_plant}" "${_pdir}"
    _pout="${E2E_WORK_DIR}/inline_plant_${_plant}.out"
    _prc=0
    _audit_n22_ka_rows "${_pdir}" >"${_pout}" 2>&1 || _prc=$?
    if [ "${_prc}" -eq 1 ] && grep -q "^FAIL: ${_plant}:" "${_pout}"; then
      PLANTS_CAUGHT=$((PLANTS_CAUGHT + 1))
      _e2e_emit_assert "caught_${_plant}" negative-control pass \
        --caught true --observed "exit=${_prc}:${_plant}" --expected "exit!=0:${_plant}"
    else
      PLANTS_FAILED=$((PLANTS_FAILED + 1))
      cat "${_pout}" >&2
      _e2e_emit_assert "caught_${_plant}" negative-control fail \
        --caught false --observed "exit=${_prc} (${_pout})" --expected "exit=1:${_plant}"
    fi
  done
  e2e_metric "plants_caught" "${PLANTS_CAUGHT}" "count" "==" "3"
  e2e_assert_eq "registry_untouched" "$(_file_sha256 "${KA_LIVE}")" "${KA_BEFORE}"
fi

if [ "${DRY}" = "1" ]; then
  exit 77
fi
[ "${PLANTS_FAILED}" -eq 0 ]
