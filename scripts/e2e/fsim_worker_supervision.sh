#!/usr/bin/env bash
# e2e: bead=N33c-13 milestone=M0 labels=suite,frob-fsim,tether plants=warn-on-mismatch,no-close-on-drop,unbounded-restart seed=0 timeout_s=3500 needs=cpu
#
# The supervisor of the referee worker, in a build of mode `remote`: every case of FROB-REF-791, deaths, stalls
# and stops with real processes, and jobs on the real worker of scripts/build/worker.sh and on one of another
# stack (the control of KA-780). After each scenario no worker may be left. BD-038 runs all of it through `frob`.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"
e2e_init "fsim_worker_supervision" "N33c-13" "$@"
if [ "${E2E_DRY_RUN:-0}" = 1 ]; then exit 77; fi

work="$(pwd -P)"
# Cargo reads the FrankenSim build identity from the repository's .cargo/config.toml.
cd "${E2E_REPO_ROOT}"
target="${FROB_E2E_CARGO_TARGET_DIR:-$(frob_target_dir "fsim-supervision-${E2E_RUN_ID}")}"
export CARGO_TARGET_DIR="${target}"
export FROB_WORKER_TARGET_DIR="${target}/worker"
mkdir -p "${FROB_WORKER_TARGET_DIR}"
frob_disk_preflight "${target}" 15
unset FROB_STACK_RECEIPT FROB_STACK_DEV FRANKENSIM_DEPGRAPH_SALT FRANKENSIM_DEPGRAPH_RECEIPT
unset FROB_FSIM_WORKER FROB_FSIM_OTHER_WORKER

# NAME FEATURES ARGUMENTS...: run the supervisor's tests; the arguments go to the test program.
supervisor_tests() {
  local name="$1" features="$2"
  shift 2
  e2e_cmd --name "${name}" --expect-exit "0,101" -- \
    cargo test --offline -j 4 -p frob-fsim --no-default-features --features "${features}" --lib -- \
    --nocapture --test-threads=2 "$@"
  e2e_assert_eq "${name}_exit" "${E2E_LAST_EXIT}" 0
}

# NAME: no process runs one of this script's workers.
assert_no_worker() {
  local found left=0
  # pgrep exits with 1 if there is none. Any other failure ends the script.
  found="$(pgrep -f "^${work}/frob-fsim-worker" || [ "$?" -eq 1 ])"
  if [ -n "${found}" ]; then left="$(wc -l <<< "${found}" | tr -d ' ')"; fi
  e2e_metric "workers_left_after_$1" "${left}" processes "==" 0
}

# NAME TEXT PATTERN: the text matches the extended regular expression.
assert_matches() {
  local observed="$2"
  if [[ "$2" =~ $3 ]]; then observed="$3"; fi
  e2e_assert_eq "$1" "${observed}" "$3"
}

# CASE OBSERVED REQUIRED: the tests of the last command met this case of FROB-REF-791, with these patterns.
assert_refusal() {
  assert_matches "refusal_$1" "$(grep "refusal referee/worker/$1: " "${E2E_LAST_STDOUT}" | head -n 1 || true)" \
    "observed $2, required $3 \\(FROB-REF-791\\)"
}

plant=""
if e2e_plant "warn-on-mismatch"; then plant=warn-on-mismatch; fi
if e2e_plant "no-close-on-drop"; then plant=no-close-on-drop; fi
if e2e_plant "unbounded-restart"; then plant=unbounded-restart; fi
if [ -n "${plant}" ]; then
  e2e_step "planted" "The tests against a supervisor with ${plant} built in"
  export FROB_PLANTED="frob-fsim/${plant}"
  supervisor_tests planted mode-remote,planted remote::supervisor::
  exit 0
fi

receipt='[0-9a-f]{64}'
e2e_step "refusals" "Every case of FROB-REF-791, deaths, stalls and stops, with small programs as workers"
supervisor_tests refusals mode-remote remote::supervisor::
assert_refusal absent '/nonexistent/worker: .*' 'an executable referee worker'
assert_refusal no-handshake 'no frame within 0\.3 s' 'a hello frame'
assert_refusal protocol 'frob\.fsim-job/2' 'frob\.fsim-job/1'
assert_refusal receipt "${receipt}" "${receipt}"
assert_refusal development-build development gate
assert_refusal lost '3 deaths, the last one: .*; last chunk received: none' 'a worker that finishes the job'

e2e_step "workers" "The real worker, and one built under an earlier receipt"
e2e_cmd --name build_worker --expect-exit "0,3" -- scripts/build/worker.sh
if [ "${E2E_LAST_EXIT}" = 3 ]; then
  e2e_cmd --name build_worker_development -- scripts/build/worker.sh --development
fi
built="$(tail -n 1 "${E2E_LAST_STDOUT}")"
e2e_assert_file "worker_binary" "${built}"
# The next build writes to the same place.
cp "${built}" "${work}/frob-fsim-worker"
head="$(cat receipts/HEAD)"
other=""
for file in receipts/*.json; do
  hash="$(basename "${file}" .json)"
  if [ "${hash}" != "${head}" ]; then other="${hash}"; fi
done
cd worker
e2e_cmd --name build_other -- env CARGO_TARGET_DIR="${FROB_WORKER_TARGET_DIR}" FROB_STACK_RECEIPT="${other}" \
  FROB_STACK_DEV=1 cargo build --offline --release --locked -j 4
cd "${E2E_REPO_ROOT}"
cp "${built}" "${work}/frob-fsim-worker-other"
export FROB_FSIM_WORKER="${work}/frob-fsim-worker"
export FROB_FSIM_OTHER_WORKER="${work}/frob-fsim-worker-other"

tests=remote::supervisor::tests
e2e_step "other_stack" "The worker of another stack is refused before it is given a job"
supervisor_tests other_stack mode-remote --ignored --exact "${tests}::a_real_worker_of_another_stack_is_refused"
assert_refusal receipt "${other}" "${head}"
assert_no_worker other_stack

e2e_step "one_kill" "A worker killed in the middle of a job is replaced, and the chunks are the same"
supervisor_tests one_kill mode-remote --ignored --exact "${tests}::a_killed_real_worker_is_replaced"
events="$(sed -n 's/.*event WorkerEvent {.* kind: \([A-Z][a-z]*\).*/\1/p' "${E2E_LAST_STDOUT}" | tail -n 6 | paste -s -d , -)"
e2e_assert_eq "events_of_the_killed_run" "${events}" "Started,Accepted,Died,Started,Accepted,Stopped"
assert_no_worker one_kill

e2e_step "socket" "The same over a local socket"
supervisor_tests socket mode-remote --ignored --exact "${tests}::a_killed_real_worker_on_a_socket_is_replaced"
assert_no_worker socket

e2e_step "three_kills" "Three kills end the job with the last chunk named"
supervisor_tests three_kills mode-remote --ignored --exact "${tests}::three_kills_of_the_real_worker_name_the_last_chunk"
assert_refusal lost '3 deaths, .*; last chunk received: [0-9]+' 'a worker that finishes the job'
assert_no_worker three_kills

e2e_step "orphans" "Neither a dropped supervisor nor a killed parent leaves a worker"
supervisor_tests orphans mode-remote --ignored --exact "${tests}::no_orphan_of_the_real_worker"
assert_no_worker orphans

e2e_step "cancel" "A cancelled job leaves the worker free for the next one"
supervisor_tests cancel mode-remote --ignored --exact "${tests}::the_real_worker_goes_on_after_a_cancelled_job"
assert_no_worker cancel
