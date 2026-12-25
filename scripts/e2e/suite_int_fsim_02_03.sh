#!/usr/bin/env bash
# e2e: bead=BD-032 milestone=M0 labels=suite,marrow,kinesis gates=INT-FSIM-02,INT-FSIM-03 plants=reversed-adjoint,twist-map-on-wrench,dropped-coriolis,missing-inertia,dropped-centripetal seed=0 timeout_s=3500 needs=cpu
#
# Admission of FrankenSim's frame maps (fs-ga, INT-FSIM-02) and articulated dynamics (fs-mbd, INT-FSIM-03):
# the tests in debug and release, the same numbers twice with one seed, then each gate's tier row with
# its planted defects. It records nothing; another session enters the rows from the receipts printed here.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"
e2e_init "suite_int_fsim_02_03" "BD-032" "$@"
if [ "${E2E_DRY_RUN:-0}" = 1 ]; then exit 77; fi

# Cargo reads the FrankenSim build identity from the repository's .cargo/config.toml.
cd "${E2E_REPO_ROOT}"
export CARGO_TARGET_DIR="${FROB_E2E_CARGO_TARGET_DIR:-$(frob_target_dir "suite-int-fsim-02-03-${E2E_RUN_ID}")}"
mkdir -p "${CARGO_TARGET_DIR}"
frob_disk_preflight "${CARGO_TARGET_DIR}" 10
export FROB_TEST_SEED="${E2E_SEED}"

# Run the tests of one gate's module; the arguments after the module select the build.
lane() {
  local name="$1" module="$2"
  shift 2
  e2e_cmd --name "${name}" --expect-exit "0,101" -- \
    cargo test --offline -j 2 -p frob-fsim --test admission "$@" -- "${module}::" --show-output
  e2e_assert_eq "${name}_exit" "${E2E_LAST_EXIT}" 0
}

# The one line `<gate> <JSON>` that the gate's report test printed.
report() {
  python3 -B - "$1" "$2" <<'PY'
import sys

lines = [line for line in open(sys.argv[1], encoding="utf-8") if line.startswith(sys.argv[2] + " {")]
if len(lines) != 1:
    sys.exit(f"{sys.argv[2]}: {len(lines)} report lines, expected 1")
print(lines[0].partition(" ")[2].strip())
PY
}

# Every measured value of a report against its own threshold.
metrics() {
  local gate="$1" prefix="$2" json="$3" name value unit relation threshold
  while IFS=$'\t' read -r name value unit relation threshold; do
    e2e_metric "${prefix}${name}" "${value}" "${unit}" "${relation}" "${threshold}" --gate "${gate}"
  done < <(printf '%s' "${json}" | python3 -B -c '
import json, sys
for m in json.load(sys.stdin)["measured"]:
    print(m["name"], m["value"], m["unit"], m["relation"], m["threshold"], sep="\t")')
}

planted=""
if e2e_plant "reversed-adjoint"; then planted=nc-2808; fi
if e2e_plant "twist-map-on-wrench"; then planted=nc-2809; fi
if e2e_plant "dropped-coriolis"; then planted=nc-2810; fi
if e2e_plant "missing-inertia"; then planted=nc-2811; fi
if e2e_plant "dropped-centripetal"; then planted=nc-2812; fi
if [ -n "${planted}" ]; then
  e2e_step "planted" "The tests with ${E2E_PLANT_FAILURE} built in"
  export FROB_PLANTED="frob-fsim/${planted}"
  case "${planted}" in
    nc-2808 | nc-2809) lane planted int_fsim_02 --features planted ;;
    *) lane planted int_fsim_03 --features planted ;;
  esac
  exit 0
fi

for gate in INT-FSIM-02 INT-FSIM-03; do
  lower="$(printf '%s' "${gate}" | tr '[:upper:]' '[:lower:]')"
  module="$(printf '%s' "${lower}" | tr - _)"
  e2e_step "${lower}" "The tests of ${gate}, twice in debug and once in release"
  e2e_gate "${gate}"
  lane "${module}_debug" "${module}"
  debug="$(report "${E2E_LAST_STDOUT}" "${lower}")"
  lane "${module}_again" "${module}"
  # The report names the worst case of every fixture, so this compares the numbers and the cases.
  e2e_assert_eq "${module}_same_numbers_twice" "$(report "${E2E_LAST_STDOUT}" "${lower}")" "${debug}"
  metrics "${gate}" "" "${debug}"
  lane "${module}_release" "${module}" --release
  metrics "${gate}" "release_" "$(report "${E2E_LAST_STDOUT}" "${lower}")"
done

e2e_step "artifact" "The built test program that the tier rows run"
e2e_cmd --name admission_program -- \
  cargo test --offline -j 2 -p frob-fsim --test admission --no-run --message-format=json
FROB_ADMISSION_TEST_BIN="$(python3 -B - "${E2E_LAST_STDOUT}" <<'PY'
import json, sys

found = set()
for line in open(sys.argv[1], encoding="utf-8"):
    if line.startswith("{"):
        message = json.loads(line)
        if message.get("reason") == "compiler-artifact" and message["target"]["name"] == "admission" and message.get("executable"):
            found.add(message["executable"])
if len(found) != 1:
    sys.exit(f"{len(found)} admission programs, expected 1")
print(found.pop())
PY
)"
export FROB_ADMISSION_TEST_BIN
e2e_assert_file admission_program "${FROB_ADMISSION_TEST_BIN}"

for gate in INT-FSIM-02 INT-FSIM-03; do
  case "${gate}" in
    INT-FSIM-02) controls=(NC-2808 NC-2809) ;;
    *) controls=(NC-2810 NC-2811 NC-2812) ;;
  esac
  e2e_step "${gate}-tier" "The tier row of ${gate} with its planted defects"
  E2E_LAST_RECEIPT=""
  e2e_tier g1_known_answers "${gate}" --mutations
  e2e_assert_eq "${gate}_tier_exit" "${E2E_LAST_EXIT}" 0
  e2e_assert_file "${gate}_receipt" "${E2E_LAST_RECEIPT}" --gate "${gate}"
  if [ ! -f "${E2E_LAST_RECEIPT}" ]; then continue; fi
  printf '%s receipt %s\n' "${gate}" "$(basename "${E2E_LAST_RECEIPT}" .json)"
  for control in "${controls[@]}"; do
    outcome="$(python3 -B - "${E2E_LAST_RECEIPT}" "${gate}" "${control}" <<'PY'
import json, sys

receipt = json.load(open(sys.argv[1], encoding="utf-8"))
found = [c["outcome"] for c in receipt["controls"] if c["gate"] == sys.argv[2] and c["id"] == sys.argv[3]]
print(found[0] if len(found) == 1 else f"{len(found)} results")
PY
)"
    e2e_assert_eq "${control}_outcome" "${outcome}" caught --gate "${gate}"
    if [ "${outcome}" = caught ]; then
      _e2e_emit_assert "${control}" negative-control pass --caught true --gate "${gate}" --nc "${control}" \
        --observed "${gate} caught ${control}" --expected "${gate} caught ${control}"
    fi
  done
done
