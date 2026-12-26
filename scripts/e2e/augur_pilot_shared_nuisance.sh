#!/usr/bin/env bash
# e2e: bead=N25e-40 milestone=M4 labels=augur,frob-conformance,frontier,m4,pilot,test gates=GATE-AUGUR-34 seed=0 timeout_s=1200 needs=cpu plants=d-as-p,tau-shared-q-indep
# PILOT-NUISANCE-01 measures a synthetic fixture. A completed measurement
# carries its own verdict (Convention 15). The two plants must be caught.

set -euo pipefail
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"
e2e_init "augur_pilot_shared_nuisance" "N25e-40" "$@"
GATE="GATE-AUGUR-34"
e2e_gate "${GATE}"
if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] augur_pilot_shared_nuisance.sh\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" 1
PILOTS="${FROB_PILOTS_BIN:-}"
PILOT="${FROB_PILOT_NUISANCE_BIN:-}"
export FROB_PILOTS_ROOT="${E2E_REPO_ROOT}"
PROTOCOL="${E2E_REPO_ROOT}/docs/pilots/PILOT-NUISANCE-01.md"
WORK="${E2E_WORK_DIR}/shared_nuisance"
mkdir -p "${WORK}"
e2e_step registration "Check PILOT-NUISANCE-01 and its frozen protocol before measurement"
if [ -z "${PILOTS}" ] && [ -z "${PILOT}" ]; then
  target="${FROB_E2E_CARGO_TARGET_DIR:-${CARGO_TARGET_DIR:-$(frob_target_dir "n25e-40-${E2E_RUN_ID}")}}"
  frob_disk_preflight "${target}" 4
  e2e_cmd --name build_nuisance -- env "CARGO_TARGET_DIR=${target}" "CARGO_BUILD_BUILD_DIR=${target}" \
    cargo build --locked --offline --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" -j 2 \
    -p frob-conformance --example pilots --example pilot_shared_nuisance
  e2e_assert_eq build_nuisance_exit "${E2E_LAST_EXIT}" 0 --gate "${GATE}"
  PILOTS="${target}/debug/examples/pilots"
  PILOT="${target}/debug/examples/pilot_shared_nuisance"
fi
e2e_assert_file pilot_register_cli "${PILOTS}" --gate "${GATE}"
e2e_assert_file pilot_binary "${PILOT}" --gate "${GATE}"
e2e_cmd --name pilots_check -- "${PILOTS}" check --json
e2e_assert_eq pilots_check_exit "${E2E_LAST_EXIT}" 0 --gate "${GATE}"
if [ "${E2E_LAST_EXIT}" != 0 ]; then exit 1; fi
e2e_cmd --name pilots_complete --expect-exit 0,101 -- "${PILOTS}" complete --json
complete="${E2E_LAST_STDOUT}"
e2e_cmd --name hash_protocol -- "${PILOTS}" hash "${PROTOCOL}"
protocol_hash="blake3:$(tr -d '\r\n' < "${E2E_LAST_STDOUT}")"

# Read this exact row even when a future pilot follows it in the register.
e2e_cmd --name verify_registration -- python3 -B -c '
import json, sys, tomllib
from pathlib import Path

register, complete, pin = sys.argv[1:]
pilots = tomllib.loads(Path(register).read_text(encoding="utf-8"))["pilot"]
row, = [p for p in pilots if p["id"] == "PILOT-NUISANCE-01"]
if row["protocol"]["blake3"] != pin or row["protocol"]["ledger_seq"] != "0001":
    raise SystemExit("protocol or registration sequence changed")
if row["gated_beads"] != ["N25e-38", "N25e-39", "N25e-41"]:
    raise SystemExit("wrong gated_beads for PILOT-NUISANCE-01")
warnings = json.loads(Path(complete).read_bytes())["warnings"]
if any(w["pilot_id"] == row["id"] for w in warnings):
    raise SystemExit("PILOT-NUISANCE-01 has a gated_beads warning")
print(json.dumps({"status": row["status"], "pin": pin}))
' "${E2E_REPO_ROOT}/crates/frob-conformance/registry/pilots.toml" "${complete}" "${protocol_hash}"
e2e_assert_eq registration_exit "${E2E_LAST_EXIT}" 0 --gate "${GATE}"
if [ "${E2E_LAST_EXIT}" != 0 ]; then exit 1; fi
status="$(e2e_get /status)"

plant=none
for defect in d-as-p tau-shared-q-indep; do
  if e2e_plant "${defect}"; then plant="${defect}"; fi
done

e2e_step measure "Evaluate the grid, interval bounds, 36 probes and 900 cases per schedule"
if [ "${plant}" != none ]; then
  e2e_cmd --name planted_measurement --expect-exit 0,3 -- \
    "${PILOT}" --mutant "${plant}" --assert-reproduced
  e2e_assert_eq "first_difference_${plant}" "$(e2e_get /first_diff)" "" --gate "${GATE}"
  e2e_assert_eq "reproduced_${plant}" "${E2E_LAST_EXIT}" 0 --gate "${GATE}"
  exit 0
fi

for run in first second; do
  e2e_cmd --name "measure_${run}" -- "${PILOT}" --out-dir "${WORK}/${run}"
  e2e_assert_eq "measure_${run}_exit" "${E2E_LAST_EXIT}" 0 --gate "${GATE}"
  e2e_assert_json "protocol_${run}" /protocol_blake3 "${protocol_hash}" --gate "${GATE}"
  e2e_assert_json "controls_${run}" /all_controls_caught true --gate "${GATE}"
  cp "${E2E_LAST_STDOUT}" "${WORK}/${run}/receipt.json"
done
first="${WORK}/first"
report="${first}/receipt.json"
for file in truth.json truth.sha256 shared_nuisance.md receipt.json; do
  a="$("${FROB_E2E_TOOL}" cmp sha256 "${first}/${file}")"
  b="$("${FROB_E2E_TOOL}" cmp sha256 "${WORK}/second/${file}")"
  e2e_assert_digest_eq "repeat_${file}" "${a}" "${b}" --gate "${GATE}"
done
e2e_cmd --name hash_receipt -- "${PILOTS}" hash "${report}"
receipt="$(tr -d '\r\n' < "${E2E_LAST_STDOUT}")"
e2e_cmd --name hash_truth -- "${PILOTS}" hash "${first}/truth.json"
truth="blake3:$(tr -d '\r\n' < "${E2E_LAST_STDOUT}")"
e2e_assert_eq receipt_binds_truth "$(e2e_get --file "${report}" /truth_blake3)" "${truth}" --gate "${GATE}"

first_diff="$(e2e_get --file "${report}" /first_diff)"
e2e_step results "Record the measured verdict and preserve the registered protocol${first_diff:+. First difference: ${first_diff}}"
# The generic append-result command is for the plan-time ledger. Exercise
# the Frontier append against a scratch register using the real receipt.
# Keep adjacent records byte-for-byte, even if this pilot is no longer last.
cat > "${WORK}/record.py" <<'PY'
import datetime
import hashlib
import json
import platform
import sys
import tomllib
from decimal import Decimal
from pathlib import Path

root, work = map(Path, sys.argv[1:3])
digest, status, binary = sys.argv[3:]
first = work / "first"
receipt = (first / "receipt.json").read_bytes()
report = json.loads(receipt)
doc = json.loads((first / "truth.json").read_bytes())
if receipt != (first / (digest + ".json")).read_bytes():
    raise SystemExit("stdout differs from the content-addressed receipt")
if any(doc.get(k) != report[k] for k in report.keys() - {"schema", "site", "truth_blake3"}):
    raise SystemExit("receipt and truth differ")
sha = hashlib.sha256((first / "truth.json").read_bytes()).hexdigest()
if (first / "truth.sha256").read_text() != "sha256:" + sha + "\n":
    raise SystemExit("wrong truth digest")
if doc["pilot_id"] != "PILOT-NUISANCE-01" or doc["mutant"] != "none":
    raise SystemExit("unexpected pilot identity or planted measurement")

reg = Path("crates/frob-conformance/registry/pilots.toml")
text = (root / reg).read_text(encoding="utf-8")
prefix, marker, body = text.partition('[[pilot]]\nid = "PILOT-NUISANCE-01"')
if not marker:
    raise SystemExit("registration absent")
block, separator, tail = body.partition("\n[[pilot]]\n")
suffix = separator + tail
pilot, = tomllib.loads(marker + block)["pilot"]
verdict = report["verdict"]
if verdict not in ("reproduced", "differs", "falsifier-holds"):
    raise SystemExit("invalid verdict")
if pilot["status"] != status or report["protocol_blake3"] != pilot["protocol"]["blake3"]:
    raise SystemExit("pilot changed during the run")
if status == "registered":
    if pilot.get("result"):
        raise SystemExit("unexpected prior result")
else:
    result, = pilot["result"]
    if status != verdict or result["verdict"] != verdict or result["receipt"] != "blake3:" + digest:
        raise SystemExit("recorded result differs from this run. " + report["first_diff"])
    for file in ("truth.json", "truth.sha256", "shared_nuisance.md"):
        folder = "docs/pilots" if file.endswith(".md") else "fixtures/augur/pad-relaxation"
        if (first / file).read_bytes() != (root / folder / file).read_bytes():
            raise SystemExit("pinned artifact differs: " + file)
    block = block.partition("\n[[pilot.result]]")[0]
    block = block.replace('status = "' + status + '"', 'status = "registered"', 1)

# Derive all metric observations and the appended values from this run.
values = []
def observe(name, value, unit, target=None, tolerance=None):
    print(name, value, unit, sep="\t")
    if target is None:
        return
    kind = "exact" if tolerance is None else "abs"
    values.append(dict(name=name, observed=str(value), expected=str(target), kind=kind))
    if tolerance is not None:
        error = abs(Decimal(str(value)) - Decimal(str(target)))
        print(name + "_error", format(error, "f"), unit, "<=", tolerance, sep="\t")
    else:
        print(name + "_match", value, unit, "==", target, sep="\t")

expected = {"V": ("4.4994", "0.2836"), "P": ("-13.0598", "-15.0751"),
            "C": ("4.4994", "0.2836"), "D": ("4.7240", "-0.0776")}
if len(doc["margins"]) != 4 or {m["law"] for m in doc["margins"]} != set(expected):
    raise SystemExit("incomplete margin table")
for row in doc["margins"]:
    law = row["law"]
    for column, target in zip(("shared", "independent"), expected[law]):
        for field in ("grid_min_n", "enclosure_lo_n"):
            key = column + "_" + field
            observe(law + "_" + key, row[key], "N", target, "0.001")
    if law == "P":
        for key in ("shared_grid_max_n", "shared_enclosure_hi_n"):
            observe("P_" + key, row[key], "N", "-10.0162", "0.001")

probes = {"3/2": ("0.8206", "0.7677", "0.0129"), "2": ("0.8937", "0.7874", "0.0662"),
          "3": ("0.9509", "0.8019", "0.1090")}
if len(doc["probes"]) != 36:
    raise SystemExit("incomplete probe table")
for radius, targets in probes.items():
    row, = [p for p in doc["probes"] if p["r"] == radius and p["t_s"] == "1/2"]
    name = "probe_" + radius.replace("/", "_") + "_"
    for key, target in zip(("p_min", "vcd_max", "gap_after_errors"), targets):
        observe(name + key, row[key], "ratio", target, "0.0001")
    observe(name + "cost", row["cost_s"], "s", "0.75", "0")
observe("short_dwell_separating_count", doc["short_dwell_separating_count"], "count", 0)
for row in doc["tallies"]:
    if row["label"] == "three_law_r2_t125ms":
        observe("three_law_in_class", sum(row[k] for k in ("v_correct", "p_correct", "c_correct")), "cases", 675)
        observe("three_law_D", row["d_correct"], "cases", 0)
        observe("three_law_D_wrong", row["d_wrong"], "cases", 225)
    else:
        observe(row["label"], row["correct_total"], "cases", 900)

# Check the committed measurements before exercising a fresh scratch append.
if status != "registered":
    recorded = result["values"]
    for old, new in zip(recorded, values):
        if old != new:
            raise SystemExit(f"recorded measurement differs for {new['name']}: {old} != {new}")
    if len(recorded) != len(values):
        raise SystemExit(f"recorded measurement count differs: {len(recorded)} != {len(values)}")

quote = json.dumps
result = [
    "[[pilot.result]]",
    "date = " + quote(datetime.datetime.now(datetime.timezone.utc).date().isoformat()),
    'ledger_seq = "0002"',
    "protocol_blake3 = " + quote(report["protocol_blake3"]),
    'site = "host"',
    "environment = " + quote(platform.system() + " " + platform.machine() + " scratch replay"),
    "commands = " + quote([binary + " --out-dir " + str(first)]),
    "values = [" + ", ".join("{ " + ", ".join(k + " = " + quote(v) for k, v in item.items())
                              + " }" for item in values) + "]",
    "verdict = " + quote(verdict),
    'limits = ["Synthetic scalar fixture. See shared_nuisance.md in the run directory."]',
    "receipt = " + quote("blake3:" + digest),
    "synthetic = true",
]
scratch = work / "register"
(scratch / reg).parent.mkdir(parents=True)
(scratch / "docs").symlink_to(root / "docs", target_is_directory=True)
rcpts = scratch / "receipts/pilots"
rcpts.mkdir(parents=True)
for file in (root / "receipts/pilots").glob("*.json"):
    if file.name != digest + ".json":
        (rcpts / file.name).symlink_to(file)
(rcpts / (digest + ".json")).write_bytes(receipt)
before = prefix + marker + block + suffix
after = prefix + marker + block.replace('status = "registered"', 'status = "' + verdict + '"', 1)
after = after.rstrip() + "\n\n" + "\n".join(result) + "\n" + suffix
(work / "before.toml").write_text(before, encoding="utf-8")
(scratch / reg).write_text(after, encoding="utf-8")
PY

e2e_cmd --name append_measured_result -- python3 -B "${WORK}/record.py" \
  "${E2E_REPO_ROOT}" "${WORK}" "${receipt}" "${status}" "${PILOT}"
# Keep the first difference in the transcript as well as the stderr artifact.
append_exit="${E2E_LAST_EXIT}"
if [ "${append_exit}" != 0 ]; then
  append_exit="${append_exit} $(head -c 512 < "${E2E_LAST_STDERR}")"
fi
e2e_assert_eq append_result_exit "${append_exit}" 0 --gate "${GATE}"
if [ "${E2E_LAST_EXIT}" != 0 ]; then exit 1; fi
while IFS=$'\t' read -r name value unit op threshold; do
  if [ -n "${op}" ]; then
    e2e_metric "${name}" "${value}" "${unit}" "${op}" "${threshold}" --observe --gate "${GATE}"
  else
    # The adjacent threshold check carries the gate for this observation.
    e2e_metric "${name}" "${value}" "${unit}" --observe
  fi
done < "${E2E_LAST_STDOUT}"
e2e_cmd --name validate_append -- "${PILOTS}" check --json --prev "${WORK}/before.toml" --root "${WORK}/register"
e2e_assert_eq validate_append_exit "${E2E_LAST_EXIT}" 0 --gate "${GATE}"
printf 'PILOT-NUISANCE-01 verdict=%s first_diff=%s receipt=blake3:%s\n' \
  "$(e2e_get --file "${report}" /verdict)" "$(e2e_get --file "${report}" /first_diff)" "${receipt}"

e2e_step controls "Check both planted defects independently"
for defect in d-as-p tau-shared-q-indep; do
  e2e_expect_caught "${defect}" --gate "${GATE}" -- \
    "${PILOT}" --mutant "${defect}" --assert-reproduced
  e2e_assert_eq "caught_${defect}" "${E2E_LAST_EXIT}" 3 --gate "${GATE}"
  e2e_assert_json "falsified_${defect}" /falsifier_holds true --gate "${GATE}"
done
