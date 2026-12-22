#!/usr/bin/env bash
# e2e: bead=BD-043 milestone=M0 labels=pilot,gauntlet,augur gates=GATE-GAUNT-08 seed=0 timeout_s=3000 needs=cpu plants=flipped-archive-byte,altered-expectation,cx-283
#
# End-to-end re-run of the Augur plan-time pilots (bead BD-043, §25.22, §38.5,
# GATE-GAUNT-08): nine groups, ten ledger records (PILOT-PT-03, -04, -05, -08, -09,
# -10, -11, -12, -16 and the admission fixtures' PILOT-PT-S3).
#   1. Size and SHA-256 of the working-tree archive and of the cited revision a635b91
#      (`git show`, or FROB_PILOT_CITED_ZIP when the checkout has no history; its digest
#      is asserted against the recorded pair either way).
#   2. Extract each into `<scratch>/target/pilots/<first-16-hex>/`, checking SHA256SUMS.
#   3-7. `tools/pilots/augur_rerun.py run`: verify.py, verify.py --all, verify_negative.py
#      and every row's drivers on both revisions; each expected value compared (counts and
#      rationals exactly, printed decimals to their digits, the pusher ratios against the
#      receipt band); the four pusher medians, residual and ceiling logged as metrics.
#   8. Result documents appended through `pilots append-result` to a scratch copy of the
#      ledger (cited revision first) and read back with `rerun-status`; the live ledger
#      is read, never written (a second run appends nothing to it: `unchanged`).
#   9. `cargo test -p frob-conformance --test pilots_rerun` against the recorded results.
#  10. The sill receipt and the state of CX-195, CX-263 and CX-283; the sill row through
#      `pilots augur-sill`.
# Plants: flipped-archive-byte (digest step), altered-expectation (an expected count
# raised by one), cx-283 (the sill comparison built with the plant BD-043:cx-283).
# Plant runs use the recorded result documents instead of re-running the drivers.
#
# Checkout files are never modified; nothing is deleted (AGENTS.md rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

e2e_init "pilots_rerun_augur" "BD-043" "$@"
e2e_gate "GATE-GAUNT-08"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] pilots_rerun_augur.sh\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "2"

MANIFEST="${E2E_REPO_ROOT}/Cargo.toml"
TARGET_BASE="${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-pilots-rerun-augur-${E2E_RUN_ID}"
CARGO_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${CARGO_TARGET_DIR:-${TARGET_BASE}/cargo}}"
mkdir -p "${CARGO_DIR}"

SCRATCH="${E2E_WORK_DIR}/scratch_pilots_rerun_augur"
HELPERS="${SCRATCH}/helpers"
mkdir -p "${SCRATCH}/archives" "${HELPERS}"
LEDGER="${E2E_REPO_ROOT}/crates/frob-conformance/registry/pilots.toml"
TOOL="${E2E_REPO_ROOT}/tools/pilots/augur_rerun.py"
RECORDS="PILOT-PT-03 PILOT-PT-04 PILOT-PT-05 PILOT-PT-08 PILOT-PT-09 PILOT-PT-10 PILOT-PT-11 PILOT-PT-12 PILOT-PT-16 PILOT-PT-S3"

CITED_REV="a635b91"
CITED_BYTES="241568"
CITED_SHA="0326e89d76b88a2aa7d198d53556f80ab131fe5a902113dd37f7f32e93b09a4f"
WORK_REV="47e8e89"
WORK_BYTES="275178"
WORK_SHA="9620da42ec82c175209bbcea21ec71d376da31b687f4f2729e36c20476cd7980"

RUN_COMMIT="$(git -C "${E2E_REPO_ROOT}" rev-parse --short HEAD 2>/dev/null || printf 'unknown')"
HOST_FP="$(uname -s)-$(uname -m)"
PLANTED="${E2E_PLANT_FAILURE:-}"

cat > "${HELPERS}/archive.py" <<'PY'
"""size|sha256 <path>; flip <path>; extract <zip> <dir> (checks the archive's SHA256SUMS)."""
import hashlib, os, sys, zipfile

op, path = sys.argv[1], sys.argv[2]
if op == "size":
    print(os.path.getsize(path))
elif op == "sha256":
    print(hashlib.sha256(open(path, "rb").read()).hexdigest())
elif op == "flip":
    data = bytearray(open(path, "rb").read())
    data[len(data) // 2] ^= 0x01
    open(path, "wb").write(data)
elif op == "extract":
    dst = sys.argv[3]
    with zipfile.ZipFile(path) as zf:
        zf.extractall(dst)
    checked = 0
    for line in open(os.path.join(dst, "SHA256SUMS"), encoding="utf-8"):
        if line.strip():
            want, rel = line.split(None, 1)
            got = hashlib.sha256(open(os.path.join(dst, rel.strip().lstrip("*")), "rb").read()).hexdigest()
            if got != want:
                raise SystemExit(f"SHA256SUMS mismatch on {rel.strip()}")
            checked += 1
    print(f"ok {checked}")
PY

cat > "${HELPERS}/ledger.py" <<'PY'
"""receipt <ledger> <record> <digest>: the BD-043 result's receipt path on that archive digest.
values <ledger> <record> <digest>: its observed values, one `name<TAB>value` per line.
alter <ledger>: raise PILOT-PT-03's expected in_class_correct from 675 to 676 (plant)."""
import sys, tomllib

op, ledger = sys.argv[1], sys.argv[2]
if op == "alter":
    text = open(ledger, encoding="utf-8").read()
    old = '{ name = "in_class_correct", value = "675"'
    assert text.count(old) == 1, "PILOT-PT-03's in_class_correct expectation not found once"
    open(ledger, "w", encoding="utf-8").write(text.replace(old, old.replace('"675"', '"676"')))
    raise SystemExit(0)
record, digest = sys.argv[3], sys.argv[4]
recs = {p["id"]: p for p in tomllib.load(open(ledger, "rb"))["pilot"]}
mine = [r for r in recs[record].get("result", []) if r.get("bead") == "BD-043" and r.get("archive_digest") == digest]
if not mine:
    raise SystemExit(f"no BD-043 result on {record} for {digest}")
if op == "receipt":
    print("receipts/pilots/" + mine[-1]["receipt"].removeprefix("blake3:") + ".json")
else:
    for v in mine[-1]["values"]:
        print(f"{v['name']}\t{v['observed']}")
PY

# ---------------------------------------------------------------------------
# Step 1: digests of both revisions.
# ---------------------------------------------------------------------------
e2e_step "step1_archive_digests" "Size and SHA-256 of the working-tree archive and the cited revision a635b91"

WORK_ZIP="${SCRATCH}/archives/working_${WORK_REV}.zip"
cp "${E2E_REPO_ROOT}/planning/astra-10x-reproduction.zip" "${WORK_ZIP}"
TAG=""
if e2e_plant "flipped-archive-byte"; then
  TAG="flipped-archive-byte:"
  python3 -B -I "${HELPERS}/archive.py" flip "${WORK_ZIP}"
fi
e2e_assert_eq "${TAG}working_archive_size" "$(python3 -B -I "${HELPERS}/archive.py" size "${WORK_ZIP}")" "${WORK_BYTES}" --gate "GATE-GAUNT-08"
ACTUAL_WORK_SHA="$(python3 -B -I "${HELPERS}/archive.py" sha256 "${WORK_ZIP}")"
e2e_assert_digest_eq "${TAG}working_archive_sha256" "${ACTUAL_WORK_SHA}" "${WORK_SHA}" --gate "GATE-GAUNT-08"
if [ "${ACTUAL_WORK_SHA}" != "${WORK_SHA}" ]; then
  # A corrupt archive is caught before any of its code runs.
  exit 0
fi

CITED_ZIP="${SCRATCH}/archives/cited_${CITED_REV}.zip"
HAS_CITED="0"
if git -C "${E2E_REPO_ROOT}" cat-file -e "${CITED_REV}:planning/astra-10x-reproduction.zip" 2>/dev/null; then
  git -C "${E2E_REPO_ROOT}" show "${CITED_REV}:planning/astra-10x-reproduction.zip" > "${CITED_ZIP}"
  HAS_CITED="1"
elif [ -n "${FROB_PILOT_CITED_ZIP:-}" ] && [ -f "${FROB_PILOT_CITED_ZIP}" ]; then
  cp "${FROB_PILOT_CITED_ZIP}" "${CITED_ZIP}"
  HAS_CITED="1"
fi
if [ "${HAS_CITED}" = "1" ]; then
  e2e_assert_eq "cited_archive_size" "$(python3 -B -I "${HELPERS}/archive.py" size "${CITED_ZIP}")" "${CITED_BYTES}" --gate "GATE-GAUNT-08"
  e2e_assert_digest_eq "cited_archive_sha256" "$(python3 -B -I "${HELPERS}/archive.py" sha256 "${CITED_ZIP}")" "${CITED_SHA}" --gate "GATE-GAUNT-08"
else
  e2e_skip "cited revision ${CITED_REV}: no git history and no FROB_PILOT_CITED_ZIP; the cited result is not-run and the working tree alone reproduces no record"
fi

# ---------------------------------------------------------------------------
# Step 2: extraction into new directories.
# ---------------------------------------------------------------------------
e2e_step "step2_extract" "Extract each revision into target/pilots/<first-16-hex>/ and check SHA256SUMS"

WORK_DIR="${SCRATCH}/target/pilots/${WORK_SHA:0:16}"
mkdir -p "${WORK_DIR}"
e2e_cmd --name "extract_working" -- python3 -B -I "${HELPERS}/archive.py" extract "${WORK_ZIP}" "${WORK_DIR}"
e2e_assert_eq "extract_working_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-08"
CITED_ARGS=()
if [ "${HAS_CITED}" = "1" ]; then
  CITED_DIR="${SCRATCH}/target/pilots/${CITED_SHA:0:16}"
  mkdir -p "${CITED_DIR}"
  e2e_cmd --name "extract_cited" -- python3 -B -I "${HELPERS}/archive.py" extract "${CITED_ZIP}" "${CITED_DIR}"
  e2e_assert_eq "extract_cited_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-08"
  CITED_ARGS=(--cited-root "${CITED_DIR}")
fi

REVS=""
[ "${HAS_CITED}" = "1" ] && REVS="a635b91:${CITED_SHA}:${CITED_REV}"
REVS="${REVS} wt:${WORK_SHA}:${WORK_REV}"

RUN_OUT="${SCRATCH}/run"
if [ -z "${PLANTED}" ]; then
  # -------------------------------------------------------------------------
  # Steps 3-7: environment, verifiers, drivers, comparisons, ceiling, band.
  # -------------------------------------------------------------------------
  e2e_step "step3_environment" "Interpreter and library versions"
  e2e_cmd --name "environment" -- python3 -B -c 'import platform, numpy, scipy, subprocess; print(platform.python_version(), numpy.__version__, scipy.__version__, subprocess.run(["z3", "--version"], capture_output=True, text=True).stdout.strip())'
  e2e_assert_eq "environment_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-08"

  e2e_step "step4_run_drivers" "verify.py, verify.py --all, verify_negative.py and every row's drivers on both revisions"
  e2e_cmd --name "augur_rerun_run" -- python3 -B "${TOOL}" run ${CITED_ARGS[@]+"${CITED_ARGS[@]}"} --wt-root "${WORK_DIR}" --out "${RUN_OUT}"
  e2e_assert_eq "augur_rerun_run_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-08"
  # One line per driver: its command, exit code and wall time, as the tool ran it.
  for spec in ${REVS}; do
    label="${spec%%:*}"
    python3 -B -I -c 'import json,sys
for r in json.load(open(sys.argv[1]))["runs"]:
    print(r["name"], r["exit_code"], r["wall_s"], "(cd " + r["cwd"] + " && " + r["command"] + ")", sep="\t")' \
      "${RUN_OUT}/${label}/observed.json" > "${SCRATCH}/runs_${label}.tsv"
    while IFS=$'\t' read -r dname dexit dwall dcmd; do
      e2e_assert_eq "${label}_driver_${dname}_exit" "${dexit}" "0" --gate "GATE-GAUNT-08"
      e2e_metric "${label}_driver_${dname}_wall" "${dwall}" "s" --observe
      printf '%s\t%s\n' "${label}_driver_${dname}" "${dcmd}" >> "${SCRATCH}/driver_commands.tsv"
    done < "${SCRATCH}/runs_${label}.tsv"
  done
  e2e_cmd --name "driver_commands" -- cat "${SCRATCH}/driver_commands.tsv"

  e2e_step "step5_compare" "Each expected value against its observed value, per revision"
  for spec in ${REVS}; do
    label="${spec%%:*}"
    obs_json="${RUN_OUT}/${label}/observed.json"
    for key in verify_exit verify_all_exit verify_negative_exit; do
      val="$(python3 -B -I -c 'import json,sys; print(json.load(open(sys.argv[1]))["suite"][sys.argv[2]])' "${obs_json}" "${key}")"
      e2e_assert_eq "${label}_${key}" "${val}" "0" --gate "GATE-GAUNT-08"
    done
    rejected="$(python3 -B -I -c 'import json,sys; print(json.load(open(sys.argv[1]))["suite"]["verify_negative_rejected_lines"])' "${obs_json}")"
    e2e_metric "${label}_verify_negative_rejected_lines" "${rejected}" "lines" --observe
    python3 -B "${TOOL}" compare --observed "${obs_json}" --registry "${LEDGER}" > "${SCRATCH}/compare_${label}.tsv"
    while IFS=$'\t' read -r rec name kind obs exp lo hi shown; do
      aname="${label}_${rec}_${name}"
      case "${kind}" in
        band)
          # Step 7: the band is min..max of the receipt's nine per-trial ratios.
          e2e_metric "${aname}" "${obs}" "ratio" --interval "${lo}" "${hi}" --observe
          ;;
        printed-digits)
          if [ "${rec}" = "PILOT-PT-09" ]; then
            # Step 6: host timings and the ceiling recomputed from them. A difference
            # from the recorded medians is recorded in review round 16.
            e2e_metric "${aname}" "${shown}" "us_or_ratio" --observe
          else
            e2e_assert_eq "${aname}" "${shown}" "${exp}" --gate "GATE-GAUNT-08"
          fi
          ;;
        *)
          case "${exp}" in
            */*) e2e_assert_rational "${aname}" "${obs}" "${exp}" --gate "GATE-GAUNT-08" ;;
            *) e2e_assert_eq "${aname}" "${obs}" "${exp}" --gate "GATE-GAUNT-08" ;;
          esac
          ;;
      esac
    done < "${SCRATCH}/compare_${label}.tsv"
  done
  recorded="$(grep -c 'PILOT-PT-09 differs on both revisions' "${E2E_REPO_ROOT}/docs/provenance/review_log.toml" || true)"
  e2e_assert_eq "pt09_timing_difference_recorded_in_review_log" "${recorded}" "1" --gate "GATE-GAUNT-08"

  # Determinism lane: the counts of this run equal the recorded run's, value for value.
  # (PILOT-PT-S3 compares the two revisions' printed output, so it needs both.)
  DET_RECORDS="PILOT-PT-03 PILOT-PT-04 PILOT-PT-05 PILOT-PT-10 PILOT-PT-11 PILOT-PT-12 PILOT-PT-16"
  [ "${HAS_CITED}" = "1" ] && DET_RECORDS="${DET_RECORDS} PILOT-PT-S3"
  for spec in ${REVS}; do
    label="${spec%%:*}"; digest="${spec#*:}"; digest="${digest%%:*}"
    for rec in ${DET_RECORDS}; do
      python3 -B -I "${HELPERS}/ledger.py" values "${LEDGER}" "${rec}" "${digest}" > "${SCRATCH}/recorded.tsv"
      while IFS=$'\t' read -r name value; do
        now="$(python3 -B -I -c 'import json,sys; print(json.load(open(sys.argv[1]))["records"][sys.argv[2]].get(sys.argv[3], "<missing>"))' "${RUN_OUT}/${label}/observed.json" "${rec}" "${name}")"
        e2e_assert_eq "determinism_${label}_${rec}_${name}" "${now}" "${value}" --gate "GATE-GAUNT-08"
      done < "${SCRATCH}/recorded.tsv"
    done
  done
fi

# ---------------------------------------------------------------------------
# Step 8: append to a scratch ledger, read the statuses back; read the live ledger.
# ---------------------------------------------------------------------------
e2e_step "step8_ledger" "append-result to a scratch ledger (cited first) and rerun-status; live ledger unchanged"

e2e_cmd --name "cargo_build_pilots" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" cargo build --manifest-path "${MANIFEST}" -j 2 -p frob-conformance --example pilots
e2e_assert_eq "cargo_build_pilots_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-08"
PILOTS="${CARGO_DIR}/debug/examples/pilots"

SCRATCH_LEDGER_DIR="${SCRATCH}/ledger"
mkdir -p "${SCRATCH_LEDGER_DIR}"
SCRATCH_LEDGER="${SCRATCH_LEDGER_DIR}/pilots.toml"
cp "${LEDGER}" "${SCRATCH_LEDGER}"
TAG=""
if e2e_plant "altered-expectation"; then
  TAG="altered-expectation:"
  python3 -B -I "${HELPERS}/ledger.py" alter "${SCRATCH_LEDGER}"
fi

for spec in ${REVS}; do
  label="${spec%%:*}"; digest="${spec#*:}"; rev="${digest#*:}"; digest="${digest%%:*}"
  docs="${SCRATCH}/results/${label}"
  mkdir -p "${docs}"
  if [ -z "${PLANTED}" ]; then
    cited_flag=()
    [ "${label}" = "a635b91" ] && cited_flag=(--cited)
    e2e_cmd --name "result_documents_${label}" -- python3 -B "${TOOL}" results \
      --observed "${RUN_OUT}/${label}/observed.json" --registry "${LEDGER}" --revision "${rev}" \
      --digest "${digest}" ${cited_flag[@]+"${cited_flag[@]}"} --commit "${RUN_COMMIT}" \
      --date "$(date -u +%Y-%m-%d)" --fingerprint "${HOST_FP}" \
      --load "$(uptime | sed 's/.*load average[s]*: //')" --out "${docs}"
    e2e_assert_eq "result_documents_${label}_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-08"
  fi
  for rec in ${RECORDS}; do
    if [ -z "${PLANTED}" ]; then
      doc="${docs}/${rec}.json"
    else
      doc="${E2E_REPO_ROOT}/$(python3 -B -I "${HELPERS}/ledger.py" receipt "${LEDGER}" "${rec}" "${digest}")"
    fi
    e2e_cmd --name "append_${label}_${rec}" -- "${PILOTS}" append-result "${rec}" --result "${doc}" \
      --registry "${SCRATCH_LEDGER}" --root "${E2E_REPO_ROOT}"
    e2e_assert_eq "append_${label}_${rec}_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-08"
  done
done

for rec in ${RECORDS}; do
  e2e_cmd --name "scratch_rerun_status_${rec}" -- "${PILOTS}" rerun-status "${rec}" --json --registry "${SCRATCH_LEDGER}" --root "${E2E_REPO_ROOT}"
  status="$(python3 -B -I -c 'import json,sys; print(json.load(open(sys.argv[1]))["status"])' "${E2E_LAST_STDOUT}")"
  case "${rec}" in
    PILOT-PT-08|PILOT-PT-09)
      # Timing rows: a fresh run's medians depend on the host and its load.
      [ -n "${PLANTED}" ] || e2e_metric "scratch_status_${rec}_reproduced" "$([ "${status}" = reproduced ] && echo 1 || echo 0)" "flag" --observe
      ;;
    PILOT-PT-03)
      e2e_assert_eq "${TAG}scratch_status_${rec}" "${status}" "reproduced" --gate "GATE-GAUNT-08"
      ;;
    *)
      e2e_assert_eq "scratch_status_${rec}" "${status}" "reproduced" --gate "GATE-GAUNT-08"
      ;;
  esac
done

for rec in ${RECORDS}; do
  e2e_cmd --name "live_rerun_status_${rec}" -- "${PILOTS}" rerun-status "${rec}" --json --root "${E2E_REPO_ROOT}"
  status="$(python3 -B -I -c 'import json,sys; d=json.load(open(sys.argv[1])); print(d["status"], d["cited_revision_run"], d["results"])' "${E2E_LAST_STDOUT}")"
  want="reproduced True 2"
  [ "${rec}" = "PILOT-PT-09" ] && want="differs True 2"
  # Two BD-043 results per record, one per digest: a second run appended nothing (unchanged).
  e2e_assert_eq "live_status_${rec}_unchanged" "${status}" "${want}" --gate "GATE-GAUNT-08"
done

if [ -z "${PLANTED}" ]; then
  # The harness counts any nonzero exit as caught. The checks therefore exit 3 only for the
  # defect itself, with a `caught:` line naming it, and 2 for anything else (an unreadable
  # archive, a missing or failing appender, unexpected output). Exit 2 stops this run as a
  # harness error; only exit 3 with the exact line is recorded as caught.
  _control_verdict() {
    local name="$1" marker="$2"
    case "${E2E_LAST_EXIT}" in
      0 | 3) ;;
      *) _e2e_harness_error "${name}: check exited ${E2E_LAST_EXIT}: $(tail -n 1 "${E2E_LAST_STDOUT}" 2>/dev/null)" ;;
    esac
    CONTROL_VERDICT="missed"
    if [ "${E2E_LAST_EXIT}" = "3" ] && grep -qF "${marker}" "${E2E_LAST_STDOUT}"; then
      CONTROL_VERDICT="caught"
    fi
  }

  # Inline control 1: one flipped byte in a scratch copy of the archive fails the digest step.
  FLIPPED_ZIP="${SCRATCH}/archives/flipped_${WORK_REV}.zip"
  cp "${WORK_ZIP}" "${FLIPPED_ZIP}"
  python3 -B -I "${HELPERS}/archive.py" flip "${FLIPPED_ZIP}"
  e2e_expect_caught "plant_flipped_archive_byte" --gate "GATE-GAUNT-08" -- \
    python3 -B "${TOOL}" digest-check "${FLIPPED_ZIP}" "${WORK_SHA}"
  _control_verdict "plant_flipped_archive_byte" "caught: digest "
  e2e_assert_eq "plant_flipped_archive_byte_verdict" "${CONTROL_VERDICT}" "caught" --gate "GATE-GAUNT-08"

  # Inline control 2: PILOT-PT-03's expected in_class_correct raised to 676 makes the
  # appended result differ on exactly that field.
  ALTERED_DIR="${SCRATCH}/ledger_altered"
  mkdir -p "${ALTERED_DIR}"
  cp "${LEDGER}" "${ALTERED_DIR}/pilots.toml"
  python3 -B -I "${HELPERS}/ledger.py" alter "${ALTERED_DIR}/pilots.toml"
  ALTERED_DOC="${SCRATCH}/results/$(printf '%s' "${REVS}" | awk '{print $1}' | cut -d: -f1)/PILOT-PT-03.json"
  e2e_expect_caught "plant_altered_expectation" --gate "GATE-GAUNT-08" -- \
    python3 -B "${TOOL}" append-check --pilots "${PILOTS}" --registry "${ALTERED_DIR}/pilots.toml" \
    --root "${E2E_REPO_ROOT}" --record PILOT-PT-03 --result "${ALTERED_DOC}" --field in_class_correct
  _control_verdict "plant_altered_expectation" "caught: PILOT-PT-03 differs (in_class_correct (exact): expected \`676\`, observed \`675\`"
  e2e_assert_eq "plant_altered_expectation_verdict" "${CONTROL_VERDICT}" "caught" --gate "GATE-GAUNT-08"
fi

# ---------------------------------------------------------------------------
# Step 9: the Rust suite against the recorded results.
# ---------------------------------------------------------------------------
e2e_step "step9_rust_suite" "cargo test -p frob-conformance --test pilots_rerun"
# The control checks themselves: caught, clean, and unavailable cases (build-free).
e2e_cmd --name "control_check_unit_tests" -- python3 -B "${E2E_REPO_ROOT}/tools/pilots/test_augur_rerun.py"
e2e_assert_eq "control_check_unit_tests_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-08"
if [ -z "${PLANTED}" ]; then
  e2e_cmd --name "cargo_test_pilots_rerun" -- \
    env "CARGO_TARGET_DIR=${CARGO_DIR}" cargo test --manifest-path "${MANIFEST}" -j 2 -p frob-conformance --test pilots_rerun
  e2e_assert_eq "cargo_test_pilots_rerun_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-08"
fi

# ---------------------------------------------------------------------------
# Step 10: sill receipt, CX-195/263/283, and the sill row (plant BD-043:cx-283).
# ---------------------------------------------------------------------------
e2e_step "step10_sill_receipt" "Sill receipt, the three catalogue entries it licenses, and the sill row"

SILL_DOC="${E2E_REPO_ROOT}/$(python3 -B -I "${HELPERS}/ledger.py" receipt "${LEDGER}" PILOT-PT-16 "${CITED_SHA}")"
SILL_RECEIPT="blake3:$(basename "${SILL_DOC}" .json)"
e2e_cmd --name "sill_receipt" -- printf '%s\n' "${SILL_RECEIPT}"
CATALOGUE="${E2E_REPO_ROOT}/crates/frob-conformance/registry/counterexamples.toml"
for pair in CX-195:N19-CX CX-263:N24-CX CX-283:N25-CX; do
  id="${pair%%:*}"; writer="${pair#*:}"
  if grep -q "^id = \"${id}\"$" "${CATALOGUE}"; then
    state="$(python3 -B -I -c 'import sys, tomllib
rows = {r["id"]: r for r in tomllib.load(open(sys.argv[1], "rb"))["cx"]}
r = rows[sys.argv[2]]
print("set" if r.get("rerun") and r.get("rerun_receipt") == sys.argv[3] else "not set")' "${CATALOGUE}" "${id}" "${SILL_RECEIPT}")"
    e2e_assert_eq "catalogue_${id}" "${state}" "set" --gate "GATE-GAUNT-08"
  else
    e2e_cmd --name "catalogue_${id}" -- printf 'absent: written later by %s\n' "${writer}"
  fi
done

SILL_PILOTS="${PILOTS}"
SILL_ENV=()
TAG=""
if e2e_plant "cx-283"; then
  TAG="cx-283:"
  e2e_cmd --name "cargo_build_pilots_cx283" -- \
    env "CARGO_TARGET_DIR=${CARGO_DIR}/cx-283" cargo build --manifest-path "${MANIFEST}" -j 2 -p frob-conformance \
    --features planted --example pilots
  e2e_assert_eq "cargo_build_pilots_cx283_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-08"
  SILL_PILOTS="${CARGO_DIR}/cx-283/debug/examples/pilots"
  SILL_ENV=("FROB_PLANTED=frob-conformance/cx-283")
fi
e2e_cmd --name "augur_sill" -- env ${SILL_ENV[@]+"${SILL_ENV[@]}"} "${SILL_PILOTS}" augur-sill --result "${SILL_DOC}" --root "${E2E_REPO_ROOT}"
e2e_assert_eq "${TAG}sill_row_status" "$(tail -n 1 "${E2E_LAST_STDOUT}")" "reproduced" --gate "GATE-GAUNT-08"

exit 0
