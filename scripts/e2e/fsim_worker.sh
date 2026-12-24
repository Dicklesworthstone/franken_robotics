#!/usr/bin/env bash
# e2e: bead=N33c-12 milestone=M0 labels=suite,frob-fsim plants=ignore-resume,digest-without-events seed=0 timeout_s=3500 needs=cpu
#
# The referee worker, frob-fsim-worker: its build under a verified stack receipt and the two builds that have
# to fail, its answers to a client that speaks the job protocol, and the refusal of a job by a worker of
# another stack (the control of KA-780). BD-038 compares worker and in-process runs under admission.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"
e2e_init "fsim_worker" "N33c-12" "$@"
if [ "${E2E_DRY_RUN:-0}" = 1 ]; then exit 77; fi

work="$(pwd -P)"
# Cargo reads the FrankenSim build identity from the repository's .cargo/config.toml.
cd "${E2E_REPO_ROOT}"
target="${FROB_E2E_CARGO_TARGET_DIR:-$(frob_target_dir "fsim-worker-${E2E_RUN_ID}")}"
export CARGO_TARGET_DIR="${target}"
export FROB_WORKER_TARGET_DIR="${target}/worker"
mkdir -p "${FROB_WORKER_TARGET_DIR}"
frob_disk_preflight "${target}" 15
unset FROB_STACK_RECEIPT FROB_STACK_DEV FRANKENSIM_DEPGRAPH_SALT FRANKENSIM_DEPGRAPH_RECEIPT

# Run tests of the worker's test program; the arguments after the name go to cargo.
worker_tests() {
  local name="$1"
  shift
  e2e_cmd --name "${name}" --expect-exit "0,101" -- cargo test --offline -j 4 -p frob-fsim --test worker "$@"
  e2e_assert_eq "${name}_exit" "${E2E_LAST_EXIT}" 0
}

# NAME TEXT PATTERN: the text matches the extended regular expression.
assert_matches() {
  local observed="$2"
  if [[ "$2" =~ $3 ]]; then observed="$3"; fi
  e2e_assert_eq "$1" "${observed}" "$3"
}

plant=""
if e2e_plant "ignore-resume"; then plant=ignore-resume; fi
if e2e_plant "digest-without-events"; then plant=digest-without-events; fi
if [ -n "${plant}" ]; then
  e2e_step "planted" "The tests against a worker with ${plant} built in"
  export FROB_PLANTED="frob-fsim/${plant}"
  worker_tests planted --features planted
  exit 0
fi

e2e_step "harness" "Every scenario against the real process, built in the core workspace"
worker_tests harness -- --nocapture --test-threads=2
harness="${E2E_LAST_STDOUT}"
assert_matches "hello" "$(grep -m 1 'hello protocol=' "${harness}" || true)" \
  'hello protocol=frob\.fsim-job/1 receipt=[0-9a-f]{64} class=Development groups=.*"referee".* capacities=.*sustained_contact_capacity'
exits=0
while read -r state ms; do
  exits=$((exits + 1))
  e2e_metric "exit_after_close_${state}" "${ms}" ms "<" 1000
done < <(sed -n 's/.*measured exit_after_close_ms \([a-z]*\) \([0-9]*\)$/\1 \2/p' "${harness}")
e2e_metric "closed_workers" "${exits}" workers "==" 3
e2e_metric "chunks_of_2000_steps" "$(grep -c '^.*chunk [0-7] [0-9a-f]\{64\}$' "${harness}" || true)" chunks "==" 8
e2e_cmd --name rollout_tests --expect-exit "0,101" -- \
  cargo test --offline -j 4 -p frob-fsim --lib -- rollout:: worker:: --nocapture
e2e_assert_eq "rollout_tests_exit" "${E2E_LAST_EXIT}" 0

e2e_step "manifest" "worker/ holds one package and no source"
e2e_assert_eq "sources_in_worker" "$(git ls-files 'worker/*.rs' | wc -l | tr -d ' ')" 0
e2e_cmd --name metadata -- cargo metadata --offline --locked --format-version 1 --manifest-path worker/Cargo.toml
packages="$(python3 -c '
import json, os, sys
root = os.getcwd() + os.sep
packages = json.load(open(sys.argv[1]))["packages"]
print(",".join(sorted(p["name"] for p in packages if os.path.realpath(p["manifest_path"]).startswith(root))))
' "${E2E_LAST_STDOUT}")"
# frob-core comes with frob-fsim.
e2e_assert_eq "packages_of_this_repository" "${packages}" "frob-core,frob-fsim,frob-fsim-worker"

e2e_step "build" "The worker under the verified stack receipt"
class=Gate
e2e_cmd --name build_worker --expect-exit "0,3" -- scripts/build/worker.sh
if [ "${E2E_LAST_EXIT}" = 3 ]; then
  class=Development
  e2e_cmd --name build_worker_development -- scripts/build/worker.sh --development
fi
built="$(tail -n 1 "${E2E_LAST_STDOUT}")"
e2e_assert_file "worker_binary" "${built}"
# The next build writes to the same place.
cp "${built}" "${work}/frob-fsim-worker"
export FROB_FSIM_WORKER="${work}/frob-fsim-worker"
worker_tests this_stack -- --ignored --nocapture --exact the_worker_of_this_stack_agrees_with_this_process
assert_matches "receipt_class" "$(grep -m 1 'hello class=' "${E2E_LAST_STDOUT}" || true)" "hello class=${class}\$"

e2e_step "unset" "Without a receipt there is no worker"
worker_build() {
  local name="$1"
  shift
  cd worker
  e2e_cmd --name "${name}" --expect-exit "0,101" -- \
    env CARGO_TARGET_DIR="${FROB_WORKER_TARGET_DIR}" "$@" cargo build --offline --release --locked -j 4
  cd "${E2E_REPO_ROOT}"
}
worker_build build_without_receipt
e2e_assert_eq "build_without_receipt_exit" "${E2E_LAST_EXIT}" 101
assert_matches "build_without_receipt_reason" "$(grep -m 1 'FROB_STACK_RECEIPT is not set' "${E2E_LAST_STDERR}" || true)" \
  'scripts/build/worker\.sh'

e2e_step "salt" "Without the build identity FrankenSim refuses to compile"
# Cargo looks for its configuration above the current directory, and rustup for the toolchain. The target
# directory is outside the repository, so neither finds this one's.
channel="$(sed -n 's/^channel = "\(.*\)"$/\1/p' rust-toolchain.toml)"
cd "${target}"
e2e_cmd --name build_without_salt --expect-exit "0,101" -- \
  env CARGO_TARGET_DIR="${FROB_WORKER_TARGET_DIR}" RUSTUP_TOOLCHAIN="${channel}" \
  cargo build --offline --locked -j 4 --manifest-path "${E2E_REPO_ROOT}/worker/Cargo.toml" -p fs-la
cd "${E2E_REPO_ROOT}"
e2e_assert_eq "build_without_salt_exit" "${E2E_LAST_EXIT}" 101
assert_matches "build_without_salt_reason" \
  "$(grep -m 1 'GEMM build identity' "${E2E_LAST_STDERR}" || true)" 'requires dependency-graph evidence'

e2e_step "other_stack" "A worker built under an earlier receipt refuses the job"
head="$(cat receipts/HEAD)"
other=""
for file in receipts/*.json; do
  hash="$(basename "${file}" .json)"
  if [ "${hash}" != "${head}" ]; then other="${hash}"; fi
done
worker_build build_other FROB_STACK_RECEIPT="${other}" FROB_STACK_DEV=1
e2e_assert_eq "build_other_exit" "${E2E_LAST_EXIT}" 0
export FROB_FSIM_OTHER_WORKER="${built}"
worker_tests other_stack -- --ignored --nocapture --exact a_worker_of_another_stack_refuses
assert_matches "other_stack_refusal" "$(grep -m 1 'refusal FROB-REF-791' "${E2E_LAST_STDOUT}" || true)" "${other}"

e2e_step "receipt" "The stack receipt lists the worker's lockfile"
row="$(python3 -c '
import json, sys
rows = json.load(open(sys.argv[1]))["lockfiles"]
print(next(("{hash} {packages}".format(**r) for r in rows if r["workspace"] == "worker"), "none"))
' "receipts/${head}.json")"
packages="$(grep -c '^\[\[package\]\]' worker/Cargo.lock)"
assert_matches "worker_lockfile_row" "${row}" "^[0-9a-f]{64} ${packages}\$"
