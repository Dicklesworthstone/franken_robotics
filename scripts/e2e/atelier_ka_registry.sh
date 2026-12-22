#!/usr/bin/env bash
# e2e: bead=N28-KA milestone=M1 labels=atelier,registry gates=GATE-GAUNT-02,GATE-ATEL-02,GATE-ATEL-05 seed=0 timeout_s=1800 needs=cpu plants=edited-truth,private-file,broken-equivalence,changed-bundle,missing-receipt
#
# End-to-end verification of the Atelier known-answer registry (N28-KA, KA-680..=KA-706).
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
for rel in [
    "crates/frob-conformance/registry/known_answers.toml",
    "crates/frob-conformance/registry/pilots.toml",
    "crates/frob-conformance/registry/allocations.toml",
    "registries/gates.toml",
]:
    s = src / rel
    if s.is_file():
        d = dst / rel
        d.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(s, d)
deriv_src = src / "docs/derivations"
deriv_dst = dst / "docs/derivations"
deriv_dst.mkdir(parents=True, exist_ok=True)
for md in deriv_src.rglob("*.md"):
    rel = md.relative_to(deriv_src)
    d = deriv_dst / rel
    d.parent.mkdir(parents=True, exist_ok=True)
    shutil.copy2(md, d)
PY
}

_apply_n28_ka_plant() {
  local plant="$1" root="$2"
  python3 -B - "${plant}" "${root}" <<'PY'
import pathlib, sys, tomllib
plant, root = sys.argv[1], pathlib.Path(sys.argv[2])
ka_p = root / "crates/frob-conformance/registry/known_answers.toml"
raw = ka_p.read_text(encoding="utf-8")
if plant == "edited-truth":
    s = raw.index('id = "KA-694"')
    nxt = raw.index('[[ka]]', s + 1)
    edited = raw[:s] + raw[s:nxt].replace("0.04573", "0.04537") + raw[nxt:]
    ka_p.write_text(edited, encoding="utf-8")
elif plant == "private-file":
    bad = root / "crates/frob-conformance/registry/known_answers/atelier.toml"
    bad.parent.mkdir(parents=True, exist_ok=True)
    bad.write_text('schema = "frob.gauntlet.known-answers/1"\n', encoding="utf-8")
elif plant == "broken-equivalence":
    s = raw.index('id = "KA-683"')
    nxt = raw.index('[[ka]]', s + 1)
    edited = raw[:s] + raw[s:nxt].replace('same_as = "KA-113"', 'same_as = ""', 1) + raw[nxt:]
    ka_p.write_text(edited, encoding="utf-8")
elif plant == "changed-bundle":
    path = root / "docs/derivations/atelier-camera-revalidate.md"
    body = path.read_text(encoding="utf-8")
    start = body.index("sha256:") + len("sha256:")
    path.write_text(body[:start] + "0" * 64 + body[start + 64:], encoding="utf-8")
elif plant == "missing-receipt":
    # Keep PT-01 intact. KA-682 also needs PT-02 to support the spring loads.
    path = ka_p.with_name("pilots.toml")
    body = path.read_text(encoding="utf-8")
    stance = next(p for p in tomllib.loads(body)["pilot"] if p["id"] == "PILOT-PT-02")
    digest = stance["result"][0]["receipt"]
    path.write_text(body.replace(digest, "blake3:" + "0" * 64, 1), encoding="utf-8")
else:
    raise SystemExit(f"unknown plant: {plant}")
PY
}

_audit_n28_ka_rows() {
  local root="$1"
  python3 -I -B - "${root}" "${E2E_REPO_ROOT}" <<'PY'
import hashlib, json, pathlib, re, sys, tomllib, zipfile

root = pathlib.Path(sys.argv[1])
repo = pathlib.Path(sys.argv[2])
sys.path.insert(0, str(repo / "tools/oracle/design_canon"))
from blake3_ref import hash_hex

errors = []

if (root / "crates/frob-conformance/registry/known_answers/atelier.toml").exists():
    errors.append("private-file: forbidden second file registry/known_answers/atelier.toml exists")

ka_rows = tomllib.loads((root / "crates/frob-conformance/registry/known_answers.toml").read_text(encoding="utf-8"))["ka"]
gates = {g["id"] for g in tomllib.loads((root / "registries/gates.toml").read_text(encoding="utf-8"))["gate"]}
by_id = {r["id"]: r for r in ka_rows}

equivs = {"KA-683": "KA-113", "KA-684": "KA-154", "KA-686": "KA-610", "KA-693": "KA-612", "KA-698": "KA-127"}
no_ctrl = {"KA-694", "KA-703", "KA-706"}
fact_rows = {
    "KA-682": (("PILOT-PT-01", "PILOT-PT-02"), "mor/repro/P01-results.json"),
    "KA-686": (("PILOT-PT-17",), "followups/wheel_sample.txt"),
    "KA-699": (("PILOT-PT-11",), "information/reuse_check.txt"),
    "KA-701": (("PILOT-PT-07",), "followups/docking_support.txt"),
}
removed_check_rows = {"KA-680", "KA-682", "KA-687"}
pilot_file = root / "crates/frob-conformance/registry/pilots.toml"
pilots = {p["id"]: p for p in tomllib.loads(pilot_file.read_text(encoding="utf-8"))["pilot"]}
with zipfile.ZipFile(repo / "planning/astra-10x-reproduction.zip") as archive:
    bundles = {path: hashlib.sha256(archive.read(path)).hexdigest() for _, path in fact_rows.values()}


def reproduced(rid, derivation):
    before = len(errors)
    sources, member = fact_rows[rid]
    text = derivation.read_text(encoding="utf-8")
    front = tomllib.loads(text.split("+++", 2)[1])
    if front.get("pilot") != sources[0]:
        errors.append(f"{rid}: wrong source pilot")
    digest = "sha256:" + bundles[member]
    confirmed = True
    for source in sources:
        p = pilots[source]
        if source not in text or member not in text or digest not in text or p["bundle_receipt"] != digest:
            errors.append(f"changed-bundle: {rid} does not bind {source} to {member}")
        if p["status"] != "reproduced":
            confirmed = False
            continue
        protocol = "blake3:" + hash_hex((repo / p["protocol"]["path"]).read_bytes())
        results = p.get("result", [])
        if protocol != p["protocol"]["blake3"] or not any(r["archive_revision"] == p["tool"]["pin"] for r in results):
            errors.append(f"{rid}: stale protocol or missing cited revision for {source}")
        for result in results:
            h = result["receipt"].removeprefix("blake3:")
            path = repo / "receipts/pilots" / f"{h}.json"
            if not re.fullmatch("[0-9a-f]{64}", h) or not path.is_file():
                errors.append(f"missing-receipt: {rid} {source} {h}")
                continue
            raw = path.read_bytes()
            receipt = json.loads(raw)
            fields = ("archive_revision", "archive_digest", "bead", "protocol_blake3")
            if (hash_hex(raw) != h or result["verdict"] != "reproduced"
                    or result["protocol_blake3"] != protocol
                    or any(receipt[k] != result[k] for k in fields)
                    or receipt["values"] != {v["name"]: v["observed"] for v in result["values"]}):
                errors.append(f"{rid}: {source} disagrees with receipt {h}")
            if source == "PILOT-PT-11" and receipt["driver_stdout_sha256"]["reuse_check"] != bundles[member]:
                errors.append(f"changed-bundle: {rid} camera replay does not match the per-state counts")
    return confirmed and len(errors) == before

for n in range(680, 707):
    rid = f"KA-{n}"
    row = by_id.get(rid)
    if row is None:
        errors.append(f"missing Atelier KA row {rid}")
        continue
    if row.get("owner") not in gates:
        errors.append(f"{rid}: unknown owner gate `{row.get('owner')}`")
    if rid in equivs and row.get("same_as") != equivs[rid]:
        errors.append(f"broken-equivalence: {rid} expected same_as={equivs[rid]}, got `{row.get('same_as', '')}`")
    dp = root / row.get("derivation", "")
    if not dp.is_file() or rid not in dp.read_text(encoding="utf-8"):
        errors.append(f"{rid}: derivation `{row.get('derivation')}` missing or omits {rid}")
    ctrl = row.get("control") or {}
    ctrl_text = str(ctrl.get("text", "")).strip()
    is_no_ctrl = ctrl_text.lower().startswith("none stated")
    if is_no_ctrl != (rid in no_ctrl):
        errors.append(f"{rid}: unexpected control text state `{ctrl_text}`")
    if rid in removed_check_rows and not str(ctrl.get("removed_check", "")).strip():
        errors.append(f"{rid}: missing control.removed_check (BD-025 Rule 5)")
    label = str(row.get("label", "")).strip()
    is_fact = label == "FACT" or label.startswith("FACT ")
    if is_fact != (rid in fact_rows):
        errors.append(f"{rid}: unexpected FACT label `{label}`")
    missing = []
    if is_no_ctrl or not ctrl.get("nc"):
        missing.append("control")
    if rid in fact_rows and (not dp.is_file() or not reproduced(rid, dp)):
        missing.append("rerun")
    elig = "obligation:" + "+".join(missing) if missing else "eligible"
    cls = "no_ctrl" if is_no_ctrl else ("fact" if is_fact else "design")
    print(f"ROW\t{rid}\t{row.get('tier','')}\t{row.get('due','')}\t{elig}\t{cls}")

ka694 = by_id.get("KA-694")
exp_b = f"{1.0 - (0.05 ** (1.0 / 64.0)):.5f}"
assert exp_b == "0.04573"
if ka694 is not None and exp_b not in str(ka694.get("truth", {}).get("value", "")):
    errors.append(f"edited-truth: KA-694 truth missing {exp_b}")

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

if [ -n "${FROB_N28_KA_BUILD_FREE:-}" ]; then export E2E_SMALL=1; fi
e2e_init "atelier_ka_registry" "N28-KA"
e2e_gate "GATE-GAUNT-02"
e2e_gate "GATE-ATEL-02"
e2e_gate "GATE-ATEL-05"
cd "${E2E_REPO_ROOT}" || exit 2

DRY="${E2E_DRY_RUN:-0}"
export FROB_TEST_SEED="${E2E_SEED}"

if [ "${DRY}" != "1" ] && [ -z "${FROB_N28_KA_BUILD_FREE:-}" ]; then
  CARGO_TARGET_DIR="$(frob_target_dir "frob-n28ka-${E2E_RUN_ID}")"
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
  e2e_step "plant_${plant}" "Verify planted defect ${plant} fails N28-KA audit"
  if [ "${DRY}" = "1" ]; then
    e2e_cmd --name "plant_${plant}" -- bash -c "true"
    exit 77
  fi
  _stage_scratch_tree "${E2E_REPO_ROOT}" "${pdir}"
  _apply_n28_ka_plant "${plant}" "${pdir}"
  local pout="${E2E_WORK_DIR}/plant_${plant}.out"
  local rc=0
  _audit_n28_ka_rows "${pdir}" >"${pout}" 2>&1 || rc=$?
  local caught=0
  if [ "${rc}" -eq 1 ] && grep -q -- "^FAIL: ${plant}:" "${pout}"; then
    caught=1
  fi
  e2e_assert_eq "plant_${plant}_caught" "${caught}" "0"
  # The assertion must cause the failure. A missed plant must exit cleanly
  # so the verifier can distinguish it from a detected fault.
  exit 0
}

PLANTS=(edited-truth private-file broken-equivalence changed-bundle missing-receipt)
for _p in "${PLANTS[@]}"; do
  if e2e_plant "${_p}"; then
    _run_verify_plant "${_p}"
  fi
done

KA_LIVE="${E2E_REPO_ROOT}/crates/frob-conformance/registry/known_answers.toml"
KA_BEFORE=""
if [ "${DRY}" != "1" ]; then
  KA_BEFORE="$(_file_sha256 "${KA_LIVE}")"
fi

e2e_step "unit_and_registry" "Run ka_registry_atelier and registry_check unit tests"
if [ -n "${FROB_N28_KA_BUILD_FREE:-}" ]; then
  e2e_cmd --name "n28_ka_build_free" -- python3 -B -c "print('build-free N28-KA audit mode; cargo tests run centrally')"
else
  _in_workspace e2e_cmd --name "cargo_ka_registry_atelier" -- cargo test -p frob-conformance --test ka_registry_atelier
  if [ "${DRY}" != "1" ]; then
    e2e_assert_eq "cargo_ka_registry_atelier_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-02"
  fi
  _in_workspace e2e_cmd --name "cargo_registry_check" -- cargo test -p frob-conformance --test registry_check
  if [ "${DRY}" != "1" ]; then
    e2e_assert_eq "cargo_registry_check_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-02"
  fi
fi

e2e_step "row_audit" "Audit all 27 Atelier KA rows (KA-680..=KA-706), equivalences, and eligibility"
if [ "${DRY}" != "1" ]; then
  AUDIT_TSV="${E2E_WORK_DIR}/n28_ka_rows.tsv"
  AUDIT_ERR="${E2E_WORK_DIR}/n28_ka_rows.err"
  AUDIT_RC=0
  _audit_n28_ka_rows "${E2E_REPO_ROOT}" >"${AUDIT_TSV}" 2>"${AUDIT_ERR}" || AUDIT_RC=$?
  if [ "${AUDIT_RC}" != "0" ]; then
    cat "${AUDIT_ERR}" >&2
  fi
  e2e_assert_eq "n28_ka_27_rows_valid" "${AUDIT_RC}" "0" --gate "GATE-GAUNT-02"

  ROWS_TOTAL=0
  DESIGN_STATED_TOTAL=0
  FACT_TOTAL=0
  FACT_RERUN_TOTAL=0
  NO_CTRL_TOTAL=0
  ELIGIBLE_LIVE_TOTAL=0
  OBLIGATIONS_LIVE_TOTAL=0
  while IFS=$'\t' read -r tag rid tier due elig cls; do
    [ "${tag}" = "ROW" ] || continue
    ROWS_TOTAL=$((ROWS_TOTAL + 1))
    case "${cls}" in
      design) DESIGN_STATED_TOTAL=$((DESIGN_STATED_TOTAL + 1)) ;;
      fact)
        FACT_TOTAL=$((FACT_TOTAL + 1))
        if [[ "$elig" == *rerun* ]]; then FACT_RERUN_TOTAL=$((FACT_RERUN_TOTAL + 1)); fi
        ;;
      no_ctrl) NO_CTRL_TOTAL=$((NO_CTRL_TOTAL + 1)) ;;
      *) exit 2 ;;
    esac
    if [ "${elig}" = "eligible" ]; then
      ELIGIBLE_LIVE_TOTAL=$((ELIGIBLE_LIVE_TOTAL + 1))
    else
      OBLIGATIONS_LIVE_TOTAL=$((OBLIGATIONS_LIVE_TOTAL + 1))
    fi
    e2e_metric "row_${rid}_${tier}_${due}_${elig}" 1 count --observe
  done < "${AUDIT_TSV}"
  e2e_metric "entries_total" "${ROWS_TOTAL}" "count" "==" "27" --gate "GATE-GAUNT-02"
  e2e_metric "stated_control_design_rows" "${DESIGN_STATED_TOTAL}" "count" "==" "20" --gate "GATE-ATEL-02"
  e2e_metric "fact_rows" "${FACT_TOTAL}" "count" "==" "4" --gate "GATE-ATEL-02"
  e2e_metric "fact_rerun_rows" "${FACT_RERUN_TOTAL}" count --observe
  e2e_metric "no_stated_control_rows" "${NO_CTRL_TOTAL}" "count" "==" "3" --gate "GATE-ATEL-05"
  e2e_metric "eligible_live_rows" "${ELIGIBLE_LIVE_TOTAL}" count --observe
  e2e_metric "obligation_live_rows" "${OBLIGATIONS_LIVE_TOTAL}" count --observe
fi

e2e_step "planted_defects" "Verify all 3 planted Atelier KA defects fail closed"
PLANTS_CAUGHT=0
PLANTS_FAILED=0
if [ "${DRY}" != "1" ]; then
  for _plant in "${PLANTS[@]}"; do
    _pdir="${E2E_WORK_DIR}/inline-plant-${_plant}"
    _stage_scratch_tree "${E2E_REPO_ROOT}" "${_pdir}"
    _apply_n28_ka_plant "${_plant}" "${_pdir}"
    _pout="${E2E_WORK_DIR}/inline_plant_${_plant}.out"
    _prc=0
    _audit_n28_ka_rows "${_pdir}" >"${_pout}" 2>&1 || _prc=$?
    if [ "${_prc}" -eq 1 ] && grep -q -- "^FAIL: ${_plant}:" "${_pout}"; then
      PLANTS_CAUGHT=$((PLANTS_CAUGHT + 1))
      _e2e_emit_assert "caught_${_plant}_gaunt" negative-control pass \
        --caught true --gate "GATE-GAUNT-02" \
        --observed "exit=${_prc}:${_plant}" --expected "exit!=0:${_plant}"
      _e2e_emit_assert "caught_${_plant}_atel02" negative-control pass \
        --caught true --gate "GATE-ATEL-02" \
        --observed "exit=${_prc}:${_plant}" --expected "exit!=0:${_plant}"
      _e2e_emit_assert "caught_${_plant}_atel05" negative-control pass \
        --caught true --gate "GATE-ATEL-05" \
        --observed "exit=${_prc}:${_plant}" --expected "exit!=0:${_plant}"
    else
      PLANTS_FAILED=$((PLANTS_FAILED + 1))
      _e2e_emit_assert "caught_${_plant}_gaunt" negative-control fail \
        --caught false --gate "GATE-GAUNT-02" \
        --observed "exit=${_prc}" --expected "exit!=0:${_plant}"
    fi
  done
  e2e_metric "plants_caught" "${PLANTS_CAUGHT}" "count" "==" "${#PLANTS[@]}" --gate "GATE-GAUNT-02"
  e2e_assert_eq "registry_untouched" "$(_file_sha256 "${KA_LIVE}")" "${KA_BEFORE}" --gate "GATE-GAUNT-02"
fi

if [ "${DRY}" = "1" ]; then
  exit 77
fi
[ "${PLANTS_FAILED}" -eq 0 ]
