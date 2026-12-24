#!/usr/bin/env bash
# e2e: bead=N33c-10 milestone=M0 labels=suite,frob-fsim plants=sender-tick-range,digest-without-index seed=0 timeout_s=3500 needs=cpu
#
# The job protocol of the referee worker (frob_fsim::job): its tests in both build modes and in release,
# the fixture frames whose hashes are pinned, the chunk partition of the known answers, and the crates
# that a remote build links. The protocol between two processes is BD-038's script.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"
e2e_init "fsim_job_protocol" "N33c-10" "$@"
if [ "${E2E_DRY_RUN:-0}" = 1 ]; then exit 77; fi

# Cargo reads the FrankenSim build identity from the repository's .cargo/config.toml.
cd "${E2E_REPO_ROOT}"
export CARGO_TARGET_DIR="${FROB_E2E_CARGO_TARGET_DIR:-$(frob_target_dir "fsim-job-protocol-${E2E_RUN_ID}")}"
mkdir -p "${CARGO_TARGET_DIR}"
frob_disk_preflight "${CARGO_TARGET_DIR}" 10

REMOTE=(--no-default-features --features mode-remote)

# Run the protocol's tests; the arguments after the name select the build.
job_tests() {
  local name="$1"
  shift
  e2e_cmd --name "${name}" --expect-exit "0,101" -- \
    cargo test --offline -j 2 -p frob-fsim --lib "$@" -- job:: --nocapture --test-threads=1
  e2e_assert_eq "${name}_exit" "${E2E_LAST_EXIT}" 0
}

plant=""
if e2e_plant "sender-tick-range"; then plant=sender-tick-range; fi
if e2e_plant "digest-without-index"; then plant=digest-without-index; fi
if [ -n "${plant}" ]; then
  e2e_step "planted" "The tests with ${plant} built in"
  export FROB_PLANTED="frob-fsim/${plant}"
  job_tests planted --features planted
  exit 0
fi

e2e_step "inproc" "The tests in the default build mode"
job_tests inproc
inproc="${E2E_LAST_STDOUT}"

e2e_step "remote" "The tests in the remote build mode, debug and release"
job_tests remote_debug "${REMOTE[@]}"
remote_debug="${E2E_LAST_STDOUT}"
job_tests remote_release "${REMOTE[@]}" --release
remote_release="${E2E_LAST_STDOUT}"

e2e_step "bytes" "The fixture job, its digest and its six frames have one hash in every build"
# The hash that the test program printed for one fixture.
fixture_hash() { sed -n "s/.*fixture $2 .*blake3=\([0-9a-f]\{64\}\)\$/\1/p" "$1"; }
for item in job digest frame-1 frame-2 frame-3 frame-4 frame-5 frame-6; do
  hash="$(fixture_hash "${inproc}" "${item}")"
  e2e_assert_digest_eq "${item}_remote_debug" "$(fixture_hash "${remote_debug}" "${item}")" "${hash}"
  e2e_assert_digest_eq "${item}_remote_release" "$(fixture_hash "${remote_release}" "${item}")" "${hash}"
done

e2e_step "partition" "The chunks of 2,000, 2,001 and 0 steps"
chunks=0
while read -r horizon index first last; do
  chunks=$((chunks + 1))
  chunk="h${horizon}_chunk${index}"
  e2e_metric "${chunk}_first_step" "${first}" steps "==" "$((index * 250))"
  if [ "${horizon}" = 0 ]; then
    e2e_assert_eq "${chunk}_last_step" "${last}" none
    continue
  fi
  end=$((index * 250 + 249))
  if [ "${end}" -ge "${horizon}" ]; then end=$((horizon - 1)); fi
  e2e_metric "${chunk}_last_step" "${last}" steps "==" "${end}"
done < <(sed -n 's/.*partition horizon=\([0-9]*\) index=\([0-9]*\) first_step=\([0-9]*\) last_step=\([0-9a-z]*\)$/\1 \2 \3 \4/p' "${inproc}")
e2e_metric "chunks" "${chunks}" chunks "==" 18

e2e_step "closure" "A remote build links no volatile FrankenSim crate"
e2e_cmd --name remote_tree -- \
  cargo tree --offline -p frob-fsim "${REMOTE[@]}" -e normal,build --prefix none
e2e_assert_eq "remote_tree_exit" "${E2E_LAST_EXIT}" 0
direct="$(sed -n '/^\[bedrock_direct\]$/,/^crates = /s/^crates = //p' crates/frob-fsim/contract.toml | tr -d '[]",')"
linked=0
volatile=""
while read -r crate; do
  linked=$((linked + 1))
  case " ${direct} " in *" ${crate} "*) ;; *) volatile="${volatile}${crate} " ;; esac
done < <(awk '$1 ~ /^fs-/ { print $1 }' "${E2E_LAST_STDOUT}" | sort -u)
# frob-core always links fs-blake3, so zero would mean that the tree was not read.
e2e_metric "bedrock_crates_linked" "${linked}" crates ">=" 1
e2e_assert_eq "volatile_crates" "${volatile}" ""
