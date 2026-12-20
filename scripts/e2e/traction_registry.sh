#!/usr/bin/env bash
# e2e: bead=N18-KA milestone=M1 labels=traction,registry gates=GATE-GAUNT-02 seed=1 timeout_s=1800 needs=cpu plants=deleted-row,edited-truth,tag-past-due
#
# End-to-end verification of the Traction known-answer registry (N18-KA, KA-387..=KA-425 plus
# 4 late rows KA-940..=KA-943, GATE-GAUNT-02):
#   1. unit_tests      Run `registry_check`, `traction_known_answers`, and `registry_allocations`
#                      through cargo (or build-free registry audit when FROB_TRACTION_BUILD_FREE=1).
#   2. tier_selection  Verify all 43 rows (39 plan-time + 4 late), log per-row carrier/tier/sites/
#                      tolerance/eligibility/control assertions, SHA-256 of live registries, and
#                      select rows through their tier targets (`g0_laws`, `g1_known_answers`,
#                      `g2_parity`, `g3_metamorphic`, `g4_chaos`).
#   3. planted_defects On isolated scratch copies, verify `deleted-row`, `edited-truth`
#                      (0.288 -> 0.204), and `tag-past-due` (`trac-ka-` leak at M1 exit) fail closed.
#   4. immutability    Confirm live `known_answers.toml` and `allocations.toml` are untouched.
#
# Never mutates committed files or deletes files/dirs (Rule 6).
# Bash 3.2 (macOS) and Linux compatible.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

_file_sha256() {
  python3 -B - "$1" <<'PY'
import hashlib, pathlib, sys
p = pathlib.Path(sys.argv[1])
print(hashlib.sha256(p.read_bytes()).hexdigest())
PY
}

_stage_scratch_tree() {
  local src="$1" dst="$2"
  python3 -B - "${src}" "${dst}" <<'PY'
import pathlib, shutil, sys

src = pathlib.Path(sys.argv[1])
dst = pathlib.Path(sys.argv[2])
dst.mkdir(parents=True, exist_ok=False)
for rel in [
    "crates/frob-conformance/registry/known_answers.toml",
    "crates/frob-conformance/registry/allocations.toml",
    "crates/frob-conformance/registry/coverage_plan_time.toml",
]:
    s = src / rel
    if s.is_file():
        d = dst / rel
        d.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(s, d)
deriv_src = src / "docs/derivations"
deriv_dst = dst / "docs/derivations"
for p in deriv_src.rglob("*.md"):
    rel = p.relative_to(src)
    d = dst / rel
    d.parent.mkdir(parents=True, exist_ok=True)
    shutil.copy2(p, d)
PY
}

_apply_traction_plant() {
  local plant="$1" root="$2"
  python3 -B - "${plant}" "${root}" <<'PY'
import pathlib, sys

plant, root_s = sys.argv[1], sys.argv[2]
root = pathlib.Path(root_s)
ka_path = root / "crates/frob-conformance/registry/known_answers.toml"
raw = ka_path.read_text(encoding="utf-8")

if plant == "deleted-row":
    s = raw.index('[[ka]]\nid = "KA-400"')
    e = raw.index('[[ka]]\nid = "KA-401"')
    ka_path.write_text(raw[:s] + raw[e:], encoding="utf-8")
elif plant == "edited-truth":
    edited = raw.replace("0.288 s (0.2883 s)", "0.204 s (0.2039 s)", 1)
    assert edited != raw, "failed to plant edited-truth on KA-400"
    ka_path.write_text(edited, encoding="utf-8")
elif plant == "tag-past-due":
    dp = root / "docs/derivations/traction-response-batch-bound.md"
    dp.write_text(dp.read_text(encoding="utf-8") + "\nLeaked provisional tag: trac-ka-bound\n", encoding="utf-8")
else:
    raise SystemExit(f"unknown plant: {plant}")
PY
}

_audit_traction_rows() {
  local root="$1" exit_mode="${2:-0}"
  python3 -I -B - "${root}" "${exit_mode}" "${3:-}" "${4:-}" "${5:-}" "${6:-}" <<'PY'
import json, math, pathlib, re, sys, tomllib
from collections import Counter

root = pathlib.Path(sys.argv[1])
exit_mode = sys.argv[2] == "1"

ka_path = root / "crates/frob-conformance/registry/known_answers.toml"
alloc_path = root / "crates/frob-conformance/registry/allocations.toml"
ka_rows = tomllib.loads(ka_path.read_text(encoding="utf-8"))["ka"]
alloc = tomllib.loads(alloc_path.read_text(encoding="utf-8"))["block"]

n18_blocks = [b for b in alloc if b["registry"] == "ka" and b["owner"] == "N18-KA"]
errors = []
if len(n18_blocks) != 1:
    errors.append(f"expected 1 N18-KA block in allocations.toml, found {len(n18_blocks)}")
    late_ids = []
else:
    blk = n18_blocks[0]
    first, last = blk.get("first"), blk.get("last")
    if first is None or last is None or blk.get("count") != 4 or (last - first + 1) != 4:
        errors.append(f"N18-KA block invalid: {blk}")
        late_ids = []
    else:
        late_ids = [f"KA-{n}" for n in range(first, last + 1)]

by_id = {r["id"]: r for r in ka_rows if r.get("id")}
plan_ids = [f"KA-{n}" for n in range(387, 426)]
all_ids = plan_ids + late_ids
counts = Counter(r["id"] for r in ka_rows)
targets = {"G0":"g0_laws", "G1":"g1_known_answers", "G2":"g2_parity",
           "G3":"g3_metamorphic", "G4":"g4_chaos"}

# The independent, private seed run supplies NC identifiers. The chapter
# receipt describes the live bindings, which may still be absent.
seed_log, receipt, seed, rc = sys.argv[3:]
seeded, observed = {}, {}
if receipt:
    for line in pathlib.Path(seed_log).read_text().splitlines():
        if line.startswith("traction_seed\t"):
            _, key, eligibility, nc = line.split("\t")
            if key in seeded:
                errors.append(f"{key} repeated in seed output")
            seeded[key] = (eligibility, nc)
    if set(seeded) != set(all_ids):
        errors.append(f"seed rows differ: {sorted(set(seeded) ^ set(all_ids))}")
    report = json.loads(pathlib.Path(receipt).read_bytes())
    if (report["schema"], report["tier"], report["filter"], report["seed"]) != (
            "frob.gauntlet.receipt/1", "G1", "ch:18", int(seed)):
        errors.append(f"wrong chapter receipt: {receipt}")
    account = report["counts"]["known_answers"]
    caught = {c["id"] for c in report["controls"]
              if c["gate"] == "GATE-GAUNT-02" and c["outcome"] == "caught"}
    if (account["due"] != len(all_ids) or account["controls_missed"]
            or any(c["outcome"] != "caught" for c in report["controls"])
            or not {"NC-0544", "NC-0545"} <= caught):
        errors.append(f"bad chapter count or missing gate controls: {account}")
    for entry in report["entries"]:
        key = entry["id"]
        if key in observed:
            errors.append(f"repeated site {key}")
        observed[key] = entry
    # Only an accounted absence can explain a failing chapter gate.
    absent = account["unbound"] or account["obligations_due_by_m3"] or account["skipped_sites"]
    gate, = report["gates"]
    if (gate["id"] != "GATE-GAUNT-02" or gate.get("reduced") is not True or
            (gate["line"], rc) not in {("fail", "101"), ("pass", "0")} or
            bool(absent) != (rc == "101")):
        errors.append(f"unexplained chapter exit {rc}: {account}")
    outcomes = Counter(e["outcome"] for e in observed.values())
    if (outcomes["skipped"] != account["skipped_sites"]
            or bool(outcomes["unbound"]) != bool(account["unbound"])
            or (account["obligations_due_by_m3"] and not outcomes["obligation"])):
        errors.append(f"site outcomes disagree with chapter totals: {outcomes}")

if (root / "crates/frob-conformance/registry/known_answers/traction.toml").exists():
    errors.append("ka-second-file: traction.toml must not exist")

tag_re = re.compile(r"trac-ka-")
expected_slugs = ["trac-ka-bound", "trac-ka-mode", "trac-ka-flops", "trac-ka-arc"]
open_tols = 0
open_ctrls = 0
stated_ctrls = 0

for idx, rid in enumerate(all_ids):
    row = by_id.get(rid)
    if row is None:
        errors.append(f"deleted-row: missing {rid} in {ka_path}")
        continue
    if counts[rid] != 1:
        errors.append(f"{rid} not unique in {ka_path}")
    if row["tier"] not in targets or not row["sites"] or len(set(row["sites"])) != len(row["sites"]):
        errors.append(f"{rid} invalid tier or site list")
        continue
    if row["due"] not in {"M1", "M2", "M3", "M4", "M5"}:
        errors.append(f"{rid} outside the chapter's M5 horizon")
    tol_kind = row["tolerance"]["kind"]
    ctrl_txt = row["control"]["text"].strip()
    is_open_ctrl = ctrl_txt.lower() in ("", "none", "none stated", "n/a")
    is_open_tol = tol_kind == "to-set"
    if is_open_tol:
        open_tols += 1
    if is_open_ctrl:
        open_ctrls += 1
    else:
        stated_ctrls += 1

    if idx >= 39:
        exp_slug = expected_slugs[idx - 39]
        if row.get("slug") != exp_slug:
            errors.append(f"late slug mismatch on {rid}: got {row.get('slug')!r} expected {exp_slug!r}")
        for fld in ("fixture", "derivation", "case", "control"):
            val = row[fld]["text"] if fld == "control" else row[fld]
            if tag_re.search(val):
                errors.append(f"tag-past-due: {rid}.{fld} leaked provisional tag")

    dp = root / row["derivation"]
    carrier = ""
    if not dp.is_file():
        errors.append(f"missing derivation {row['derivation']} for {rid}")
    else:
        body = dp.read_text(encoding="utf-8")
        header = tomllib.loads(body.split("+++", 2)[1])
        defs = [d for d in header["row"] if d["id"] == rid]
        if len(defs) == 1 and defs[0].get("tests"):
            carrier = defs[0].get("carrier", header.get("carrier", ""))
        if not carrier.strip():
            errors.append(f"{rid} missing carrier or tests in {dp}")
        if exit_mode and tag_re.search(body):
            errors.append(f"tag-past-due: provisional tag leaked in {row['derivation']}")

    if is_open_tol != (rid in {"KA-390","KA-407"}) or is_open_ctrl != (rid in {"KA-398","KA-424"}):
        errors.append(f"{rid} wrong tolerance or control obligation")
    elig, nc = seeded.get(rid, ("not-run", "not-seeded"))
    actual = []
    if receipt:
        if is_open_tol and elig != "obligation: tolerance":
            errors.append(f"{rid} open tolerance reported as {elig}")
        if is_open_ctrl and (elig != "obligation: control" or nc != "none"):
            errors.append(f"{rid} unstated control reported as {elig} {nc}")
        if not is_open_ctrl and not re.fullmatch(r"NC-\d+(,NC-\d+)*", nc):
            errors.append(f"{rid} invalid seeded controls {nc}")
        for site in row["sites"]:
            key = f"ka:{rid}@{site}"
            entry = observed.pop(key, None)
            if not entry or entry["site"] != site:
                errors.append(f"{rid} missing site {site} in {receipt}")
                continue
            outcome, measurement = entry["outcome"], entry.get("measured")
            if outcome == "pass":
                if (elig != "eligible" or is_open_tol or is_open_ctrl or not measurement
                        or not measurement.get("value", "").strip() or not measurement.get("threshold", "").strip()
                        or entry.get("first_diff") is not None
                        or entry.get("synthetic") or not row["control"]["nc"]):
                    errors.append(f"{key} unsupported pass: {entry}")
            elif outcome not in {"obligation", "unbound", "conditional", "skipped"} or (
                    outcome != "obligation" and measurement is not None):
                errors.append(f"{key} failed: {entry}")
            actual.append(entry)
    sites = ",".join(row["sites"])
    print(rid, row["tier"], targets[row["tier"]], sites, tol_kind, int(not is_open_ctrl),
          carrier, elig, nc, json.dumps(actual, separators=(",",":")), sep="\t")

if observed:
    errors.append(f"unexpected sites: {sorted(observed)}")

# Recompute critical hand-checkable KA-400 truth (detects edited-truth 0.288 -> 0.204)
if "KA-400" in by_id:
    t_exact = math.sqrt(2.0) / (0.5 * 9.81)
    m = re.search(r"g\):\s*([0-9.]+)\s*s\s*\(", by_id["KA-400"]["truth"]["value"])
    if not m or m.group(1) != f"{t_exact:.3f}":
        errors.append(f"edited-truth: KA-400 stop time mismatch (expected {t_exact:.4f} s) in {ka_path}")

if not errors:
    if len(all_ids) != 43:
        errors.append(f"expected 43 rows, got {len(all_ids)}")
    if open_tols != 2:
        errors.append(f"expected 2 open tolerances, got {open_tols}")
    if open_ctrls != 2:
        errors.append(f"expected 2 open controls, got {open_ctrls}")
    if stated_ctrls != 41:
        errors.append(f"expected 41 stated controls, got {stated_ctrls}")

if errors:
    for e in errors:
        print(f"FAIL: {e}", file=sys.stderr)
    raise SystemExit(1)
PY
}

# Match all measured sites in both directions. The direct tier can omit
# unimplemented sites, but cannot invent sites or substitute a new reading.
_compare_direct() {
  jq -e --argjson expected "$2" --arg rid "$3" --arg tier "$4" --arg seed "$5" '
    def readings: map(select(.measured!=null) | del(.outcome,.first_diff)) | sort_by(.id);
    .schema=="frob.gauntlet.receipt/1" and .filter==$rid and .tier==$tier and
    (.seed|tostring)==$seed and
    ((.entries|map(.id)|unique|length)==(.entries|length)) and
    all(.entries[]; . as $e |
      any($expected[]; .id==$e.id and .site==$e.site) and
      (if .measured==null then .outcome=="skipped" or .outcome=="obligation"
       else .outcome=="pass" and .first_diff==null end)) and
    ($expected|readings|length)>0 and (.entries|readings)==($expected|readings)
  ' "$1" >/dev/null
}

if [[ ${BASH_SOURCE[0]} != "$0" ]]; then return 0; fi
while [ "$#" -gt 0 ]; do
  case "$1" in
    --dry-run)
      export E2E_DRY_RUN=1
      shift
      ;;
    --plant|--verify-plant)
      [ "$#" -ge 2 ] || { echo "missing argument for $1" >&2; exit 2; }
      export E2E_PLANT_FAILURE="$2"
      shift 2
      ;;
    --plant=*|--verify-plant=*)
      export E2E_PLANT_FAILURE="${1#*=}"
      shift
      ;;
    --seed) [ "$#" -ge 2 ] || exit 2; export FROB_E2E_SEED="$2"; shift 2 ;;
    --seed=*) export FROB_E2E_SEED="${1#*=}"; shift ;;
    *) echo "unknown option: $1" >&2; exit 2 ;;
  esac
done

e2e_init "traction_registry" "N18-KA"
e2e_gate "GATE-GAUNT-02"
cd "${E2E_REPO_ROOT}" || exit 2

DRY="${E2E_DRY_RUN:-0}"
export FROB_TEST_SEED="${E2E_SEED}"

BUILD_FREE=${FROB_TRACTION_BUILD_FREE:-0}
case "$BUILD_FREE" in
  0|1) ;;
  *) _e2e_harness_error "FROB_TRACTION_BUILD_FREE must be 0 or 1" ;;
esac
if [[ $DRY != 1 && $BUILD_FREE == 0 ]]; then
  export FROB_GAUNTLET_RECEIPTS_DIR="$E2E_WORK_DIR/receipts"
  CARGO_TARGET_DIR="$(frob_target_dir "frob-n18ka-${E2E_RUN_ID}")"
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
  e2e_step "plant_${plant}" "Verify planted defect ${plant} fails N18-KA audit"
  if [ "${DRY}" = "1" ]; then
    printf '[dry-run plant] %s\n' "$plant"
    exit 77
  fi
  _stage_scratch_tree "${E2E_REPO_ROOT}" "${pdir}"
  _apply_traction_plant "${plant}" "${pdir}"
  local pout="${E2E_WORK_DIR}/plant_${plant}.out"
  local rc=0
  _audit_traction_rows "${pdir}" "1" >"${pout}" 2>&1 || rc=$?
  if [[ $rc != 1 ]] || ! grep -Fq "FAIL: $plant:" "$pout"; then
    cat "$pout" >&2
    _e2e_harness_error "missing specific $plant diagnostic"
  fi
  e2e_assert_eq "plant_${plant}_caught" "$rc" 0
  exit 1
}

if e2e_plant "deleted-row"; then
  _run_verify_plant "deleted-row"
elif e2e_plant "edited-truth"; then
  _run_verify_plant "edited-truth"
elif e2e_plant "tag-past-due"; then
  _run_verify_plant "tag-past-due"
fi

if [[ -n ${E2E_PLANT_FAILURE:-} ]]; then _e2e_harness_error "unknown plant $E2E_PLANT_FAILURE"; fi
KA_LIVE="${E2E_REPO_ROOT}/crates/frob-conformance/registry/known_answers.toml"
ALLOC_LIVE="${E2E_REPO_ROOT}/crates/frob-conformance/registry/allocations.toml"
KA_BEFORE=""
ALLOC_BEFORE=""
if [ "${DRY}" != "1" ]; then
  KA_BEFORE="$(_file_sha256 "${KA_LIVE}")"
  ALLOC_BEFORE="$(_file_sha256 "${ALLOC_LIVE}")"
fi

# ---------------------------------------------------------------------------
# Step 1: Registry check, recompute tests, and allocation ledger tests
# ---------------------------------------------------------------------------
e2e_step "unit_tests" "Run registry_check, traction_known_answers, and registry_allocations"
SEED_LOG=""
if [[ $BUILD_FREE == 1 ]]; then
  e2e_skip "Build-free catalogue audit only, Rust seeding and all tier measurements pending"
else
  for suite in registry_check traction_known_answers registry_allocations; do
    e2e_cmd --name "cargo_$suite" -- cargo test -j 1 --manifest-path "$E2E_REPO_ROOT/Cargo.toml" \
      -p frob-conformance --test "$suite" -- --format=pretty --test-threads=1 --show-output
    if [[ $DRY == 1 ]]; then continue; fi
    e2e_assert_eq "cargo_${suite}_exit" "$E2E_LAST_EXIT" 0 --gate GATE-GAUNT-02
    [[ $E2E_LAST_EXIT == 0 ]] || exit 1
    if [[ $suite == traction_known_answers ]]; then
      SEED_LOG=$E2E_LAST_STDOUT
      for test in registry_complete truths_recompute late_rows_recompute negative_controls_registered carriers_exist; do
        e2e_assert_eq "ran_$test" "$(grep -Fxc "test ka_traction_$test ... ok" "$SEED_LOG" || :)" 1
      done
    fi
  done
fi

# ---------------------------------------------------------------------------
# Step 2: Per-row Traction audit and tier selection
# ---------------------------------------------------------------------------
_check_digest() {
  local file=$E2E_LAST_RECEIPT
  e2e_assert_file "$1 receipt" "$file"
  [[ -f $file ]] || exit 1
  local hash
  hash="$(b3sum --no-names "$file")"
  e2e_assert_eq "$1 digest" "${file##*/}" "$hash.json"
  [[ ${file##*/} == "$hash.json" ]] || exit 1
}

e2e_step "tier_selection" "Audit all 43 Traction rows and log per-row status"
# G1 dispatches each site to its declared tier and returns unbound or
# obligation for missing implementations. A bare KA filter cannot do so.
# Include even the final M5 case without promoting the M1 gate.
CHAPTER=""
CHAPTER_RC=""
if [[ $BUILD_FREE == 0 ]]; then
  export FROB_MILESTONE=M5
  e2e_tier g1_known_answers ch:18 --expect-exit 0,101
  if [[ $DRY != 1 ]]; then
    _check_digest chapter
    CHAPTER=$E2E_LAST_RECEIPT
    CHAPTER_RC=$E2E_LAST_EXIT
  fi
fi

_report_rows() {
  AUDIT_TSV="${E2E_WORK_DIR}/traction_rows.tsv"
  AUDIT_ERR="${E2E_WORK_DIR}/traction_rows.err"
  AUDIT_RC=0
  _audit_traction_rows "$E2E_REPO_ROOT" 1 "$SEED_LOG" "$CHAPTER" "$E2E_SEED" "$CHAPTER_RC" \
    >"$AUDIT_TSV" 2>"$AUDIT_ERR" || AUDIT_RC=$?
  if [[ $AUDIT_RC != 0 ]]; then
    e2e_assert_eq traction_43_rows_valid "exit=$AUDIT_RC $(head -1 "$AUDIT_ERR")" 0
    cat "$AUDIT_ERR" >&2
    exit 1
  fi
  e2e_assert_eq "traction_43_rows_valid" "${AUDIT_RC}" "0" --gate "GATE-GAUNT-02"

  ROWS_TOTAL=0
  OPEN_TOLS=0
  OPEN_CTRLS=0
  STATED_CTRLS=0
  REGISTERED=0
  MEASURED=0
  while IFS=$'\t' read -r rid tier target sites tol_kind has_ctrl carrier elig nc actual <&3; do
    if [[ $DRY == 1 ]]; then
      e2e_tier "$target" "$rid"
      continue
    fi
    ROWS_TOTAL=$((ROWS_TOTAL + 1))
    [ "${tol_kind}" = "to-set" ] && OPEN_TOLS=$((OPEN_TOLS + 1))
    if [ "${has_ctrl}" = "1" ]; then
      STATED_CTRLS=$((STATED_CTRLS + 1))
    else
      OPEN_CTRLS=$((OPEN_CTRLS + 1))
    fi
    if [[ $nc == NC-* ]]; then REGISTERED=$((REGISTERED + 1)); fi
    if jq -e 'any(.[]; .measured!=null)' <<<"$actual" >/dev/null; then
      e2e_tier "$target" "$rid"
      _check_digest "$rid"
      e2e_assert_eq "$rid direct exit" "$E2E_LAST_EXIT" 0
      if ! _compare_direct "$E2E_LAST_RECEIPT" "$actual" "$rid" "$tier" "$E2E_SEED"; then
        e2e_assert_eq "$rid direct mismatch" "$(jq -c '{filter,tier,seed,entries}' "$E2E_LAST_RECEIPT")" "$actual"
        exit 1
      fi
    fi
    verdict=skip
    if jq -e 'length>0 and all(.[]; .outcome=="pass")' <<<"$actual" >/dev/null; then
      verdict=pass
      MEASURED=$((MEASURED + 1))
    fi
    _e2e_emit_assert "row_${rid}_${tier} carrier=$carrier sites=$sites tolerance=$tol_kind seeded=$elig nc=$nc" \
      check "$verdict" --ka "$rid" --observed "$actual" --expected "$sites" \
      --reason "chapter=${CHAPTER:-not-run}"
  done 3< "$AUDIT_TSV"
  if [[ $DRY == 1 ]]; then return 0; fi

  e2e_metric "rows_total" "${ROWS_TOTAL}" "count" "==" "43" --gate "GATE-GAUNT-02"
  e2e_metric "open_tolerances" "${OPEN_TOLS}" "count" "==" "2" --gate "GATE-GAUNT-02"
  e2e_metric "open_controls" "${OPEN_CTRLS}" "count" "==" "2" --gate "GATE-GAUNT-02"
  e2e_metric stated_controls "$STATED_CTRLS" count == 41 --gate GATE-GAUNT-02
  if [[ $BUILD_FREE == 0 ]]; then
    e2e_metric registered_controls "$REGISTERED" count == 41 --gate GATE-GAUNT-02
  fi
  e2e_metric measured_passes "$MEASURED" rows --observe
  e2e_metric pending_rows "$((ROWS_TOTAL - MEASURED))" rows --observe
  if [[ $BUILD_FREE == 0 && $MEASURED -lt $ROWS_TOTAL ]]; then
    e2e_skip "$((ROWS_TOTAL - MEASURED)) rows lack a pass at every site, chapter exit $CHAPTER_RC"
  fi
}
_report_rows

# ---------------------------------------------------------------------------
# Step 3: Inline negative-control verification on isolated scratch copies
# ---------------------------------------------------------------------------
e2e_step "planted_defects" "Verify deleted-row, edited-truth, and tag-past-due fail closed"
PLANTS_CAUGHT=0
PLANTS_FAILED=0
if [ "${DRY}" != "1" ]; then
  for _plant in deleted-row edited-truth tag-past-due; do
    _pdir="${E2E_WORK_DIR}/inline-plant-${_plant}"
    _stage_scratch_tree "${E2E_REPO_ROOT}" "${_pdir}"
    _apply_traction_plant "${_plant}" "${_pdir}"
    _pout="${E2E_WORK_DIR}/inline_plant_${_plant}.out"
    _prc=0
    _audit_traction_rows "${_pdir}" "1" >"${_pout}" 2>&1 || _prc=$?
    if [[ $_prc == 1 ]] && grep -Fq "FAIL: $_plant:" "$_pout"; then
      PLANTS_CAUGHT=$((PLANTS_CAUGHT + 1))
      _e2e_emit_assert "caught_${_plant}" negative-control pass \
        --caught true --gate "GATE-GAUNT-02" \
        --observed "exit=${_prc}:${_plant}" --expected "exit!=0:${_plant}"
    else
      cat "$_pout" >&2
      PLANTS_FAILED=$((PLANTS_FAILED + 1))
      _e2e_emit_assert "caught_${_plant}" negative-control fail \
        --caught false --gate "GATE-GAUNT-02" \
        --observed "exit=${_prc}" --expected "exit!=0:${_plant}"
    fi
  done
  e2e_metric "controls_caught" "${PLANTS_CAUGHT}" "count" "==" "3" --gate "GATE-GAUNT-02"
fi

# ---------------------------------------------------------------------------
# Step 4: Registry immutability
# ---------------------------------------------------------------------------
e2e_step "immutability" "Confirm known_answers.toml and allocations.toml are untouched"
if [ "${DRY}" != "1" ]; then
  e2e_assert_eq "known_answers_sha256_unchanged" "$(_file_sha256 "${KA_LIVE}")" "${KA_BEFORE}" --gate "GATE-GAUNT-02"
  e2e_assert_eq "allocations_sha256_unchanged" "$(_file_sha256 "${ALLOC_LIVE}")" "${ALLOC_BEFORE}" --gate "GATE-GAUNT-02"
fi

if [ "${DRY}" = "1" ]; then
  exit 77
fi
[[ $PLANTS_FAILED == 0 ]]
