#!/usr/bin/env bash
# e2e: bead=FD-FMCP-01 milestone=M0 labels=m0,suite,tether,upstream gates=INT-FMCP-01 seed=0 timeout_s=3600 needs=cpu plants=raised-msrv,registry-package
# Run by the batch verifier with the pinned sibling's Git objects and a native RCH worker.
# Without --phase, run-all.sh uses the pin's recorded failure or the post-adoption checks.
set -euo pipefail

cd "$(dirname "${BASH_SOURCE[0]}")/../.." || exit 2
# shellcheck source=scripts/e2e/lib.sh
source scripts/e2e/lib.sh
phase=""
while [ "$#" -gt 0 ]; do
  case "$1" in
    --phase)
      if [ "$#" -lt 2 ] || [ -n "$phase" ] || { [ "$2" != pre ] && [ "$2" != post ]; }; then
        printf 'supply --phase pre or --phase post once\n' >&2
        exit 2
      fi
      phase="$2"
      shift 2 ;;
    --dry-run) E2E_DRY_RUN=1; shift ;;
    *) printf 'usage: %s [--phase pre|post] [--dry-run]\n' "$0" >&2; exit 2 ;;
  esac
done
if [ "${E2E_DRY_RUN:-0}" = 1 ]; then
  printf '[dry-run] upstream_fd_fmcp_01.sh\n'
  exit 77
fi
case "${E2E_PLANT_FAILURE:-}" in
  ""|raised-msrv|registry-package) ;;
  *) printf 'unknown FD-FMCP-01 plant\n' >&2; exit 2 ;;
esac

export RCH_REQUIRE_REMOTE=1 PYTHONDONTWRITEBYTECODE=1 CARGO_BUILD_JOBS=2
export RCH_ENV_ALLOWLIST=RUSTUP_TOOLCHAIN,CARGO_BUILD_JOBS,RUST_TEST_THREADS
export E2E_SCRATCH_ROOT="${E2E_SCRATCH_ROOT:-$(frob_scratch_dir frob-fmcp-e2e)}"
targets=$(frob_target_dir "frob-fmcp-${phase:-auto}-$$")
exports="$PWD/target/upstream-scratch"
mkdir -p "$exports"
frob_disk_preflight "$targets" 12
frob_disk_preflight "$exports" 2
frob_disk_preflight "$E2E_SCRATCH_ROOT" 1
export CARGO_TARGET_DIR="$targets"
e2e_init upstream_fd_fmcp_01 FD-FMCP-01 --phase "${phase:-auto}"
# The harness starts in its scratch directory. Cargo and the native test
# binary both need the primary workspace as their working directory.
cd "$E2E_REPO_ROOT" || exit 2
probe=(python3 -B "$PWD/tests/upstream/FD-FMCP-01/probe.py")
envelope=(sh "$PWD/scripts/lib/envelope.sh" run --class E0 --cores 2 --mem-gib 12 --wall-s 1800 --)

# A failed preparation must not leave the next step reading a stale artifact.
require_success() {
  e2e_assert_eq "${1}_exit" "$E2E_LAST_EXIT" 0
  [ "$E2E_LAST_EXIT" = 0 ]
}

checked() {
  local label="$1"
  shift
  e2e_cmd --name "$label" -- "$@"
  require_success "$label"
}

registry_control() {
  e2e_step registry "Require the asupersync 0.5.0 finding on the published 0.13.0 graph"
  checked registry_package "${probe[@]}" registry --dest "$work/registry"
  e2e_cmd --name registry_metadata -- cargo metadata --offline --format-version 1 --manifest-path "$work/registry/Cargo.toml"
  require_success registry_metadata
  e2e_cmd --name check_deps --expect-exit 2 -- "${envelope[@]}" "$xtask" check-deps \
    --root "$work/registry" --json
  local code="$E2E_LAST_EXIT"
  e2e_assert_eq dependency_refusal_exit "$code" 2
  checked registry_package_is_refused "${probe[@]}" refusal --report "$E2E_LAST_STDOUT"
  if e2e_plant registry-package; then
    # Only a validated, specific dependency refusal can trip the planted assertion.
    e2e_assert_eq registry-package_accepted "$code" 0
  fi
}

e2e_step pin "Read the FastMCP pin and compare both toolchains"
checked pinned_facts "${probe[@]}" inspect
if [ -z "$phase" ]; then
  phase=$(e2e_get /phase)
fi
e2e_assert_eq fixture_phase "$phase" "$(e2e_get /phase)"
rev=$(e2e_get /revision)
toolchain=$(e2e_get /toolchain)
receipt=$(e2e_get /receipt)
e2e_assert_digest_eq stack_receipt "$receipt" "$(cat receipts/HEAD)"
export RUSTUP_TOOLCHAIN="$toolchain"
work="$exports/fmcp-${E2E_RUN_ID}@$rev"
checked compiler rustc -V
checked no_msrv_bypass "${probe[@]}" no-bypass
if [ "$phase" = pre ]; then
  checked recorded_limit "${probe[@]}" baseline
  fixture_exit=101
else
  checked adopted_pin "${probe[@]}" adoption
  e2e_assert_digest_eq adopted_receipt "$(e2e_get /receipt)" "$receipt"
  fixture_exit=0
fi

# The shared runner injects one defect per invocation. Keep these checks independent
# of the full workspace suite and of the other control.
if ! e2e_plant registry-package; then
  checked stage "${envelope[@]}" "${probe[@]}" stage --dest "$work"
  e2e_assert_eq staged_pin "$(e2e_get /revision)" "$rev"
  sibling="$work/fastmcp_rust"
fi
if e2e_plant raised-msrv; then
  e2e_step minimum "Check the compiler against the raised minimum inherited by the facade"
  checked raise_msrv "${envelope[@]}" "${probe[@]}" msrv --dest "$work/raised"
  e2e_assert_eq original_supported "$(e2e_get /supports_original)" true
  e2e_assert_eq planted_minimum "$(e2e_get /raised_msrv)" 1.200
  e2e_assert_eq raised-msrv_supported "$(e2e_get /supports_raised)" true
  exit 0
fi

e2e_step stack "Run the existing stack and upstream checks"
if e2e_plant registry-package && [ -x "${FROB_XTASK_BIN:-}" ]; then
  xtask="$FROB_XTASK_BIN"
else
  e2e_cmd --name build_xtask -- cargo build --locked -j 2 -p xtask
  require_success build_xtask
  xtask="$targets/debug/xtask"
fi
if e2e_plant registry-package; then
  mkdir "$work"
  registry_control
  exit 0
fi
e2e_cmd --name check_stack --expect-exit 0,2 -- "${envelope[@]}" "$xtask" check-stack --root "$E2E_REPO_ROOT" --json
e2e_metric stack_exit "$E2E_LAST_EXIT" code --observe
e2e_assert_eq stack_report "$(e2e_get /check)" check-stack
if [ "$phase" = post ]; then
  e2e_assert_eq clean_stack "$E2E_LAST_EXIT" 0
fi
if [ -x "$FROB_BIN" ]; then
  e2e_cmd --name doctor_upstream -- "$FROB_BIN" doctor --section upstream --json
  e2e_assert_eq upstream_section_exit "$E2E_LAST_EXIT" 0
  if [ "$E2E_LAST_EXIT" = 0 ]; then
    checked doctor_status "${probe[@]}" doctor --report "$E2E_LAST_STDOUT"
  fi
else
  e2e_skip "BD-022 frob binary unavailable for doctor --section upstream"
fi

e2e_step probe "Build the real consumer and check the channel at the same pin"
# Run the worker-built test in the checkout where the read-only Git objects live.
e2e_cmd --name build_fixture -- cargo test -j 2 --locked -p frob-conformance --test upstream_fd_fmcp_01 \
  --no-run --message-format=json
require_success build_fixture
test_bin=$(python3 -B -c '
import json, pathlib, sys
artifacts = (json.loads(s) for s in pathlib.Path(sys.argv[1]).read_text().splitlines())
binary, = (x["executable"] for x in artifacts if x.get("reason") == "compiler-artifact"
           and x["target"]["name"] == "upstream_fd_fmcp_01" and x.get("executable"))
print(pathlib.Path(sys.argv[2]) / "debug/deps" / pathlib.Path(binary).name)
' "$E2E_LAST_STDOUT" "$targets")
e2e_cmd --name upstream_fd_fmcp_01 --expect-exit "$fixture_exit" -- \
  "${envelope[@]}" "$test_bin" --ignored --show-output --format pretty --test-threads 1
e2e_assert_eq fixture_exit "$E2E_LAST_EXIT" "$fixture_exit"
checked fixture_result "${probe[@]}" libtest --phase "$phase" --report "$E2E_LAST_STDOUT"
e2e_assert_eq fixture_revision "$(e2e_get /revision)" "$rev"

registry_control

e2e_step upstream "Build all targets and run the pinned FastMCP workspace suite on T"
export CARGO_TARGET_DIR="$targets/upstream"
cd "$sibling" || exit 2
e2e_cmd --name all_targets -- cargo build --workspace --all-targets --locked -j 2
require_success all_targets
e2e_cmd --name suite -- cargo test --workspace --locked -j 2 -- --test-threads 2
require_success suite
passed=$(awk '/^test result: ok\. [0-9]+ passed;/ {n+=$4} END {print n+0}' "$E2E_LAST_STDOUT")
e2e_metric upstream_tests_passed "$passed" tests ">" 0
e2e_cmd --name adapter -- cargo build --locked -j 2 -p fastmcp-rust --features tasks --bin conformance_server
require_success adapter
checked server_suite "${envelope[@]}" bash scripts/run_official_conformance.sh \
  --mode server --suite all --bin "$CARGO_TARGET_DIR/debug/conformance_server" --out "$E2E_WORK_DIR/server"
checked server_counts "${probe[@]}" counts --report "$E2E_WORK_DIR/server"
e2e_metric scenarios "$(e2e_get /scenarios)" scenarios ">=" 40
e2e_metric named_checks "$(e2e_get /total)" checks ">=" 115
e2e_metric successes "$(e2e_get /SUCCESS)" checks ">=" 112
e2e_metric failures "$(e2e_get /FAILURE)" checks "==" 0
e2e_metric warnings "$(e2e_get /WARNING)" checks --observe
e2e_metric info "$(e2e_get /INFO)" checks --observe

e2e_step minimum "A raised workspace minimum must prevent the same build"
checked raise_msrv "${envelope[@]}" "${probe[@]}" msrv --dest "$work/raised"
cd "$work/raised" || exit 2
e2e_cmd --name reject_raised_msrv --expect-exit 101 -- cargo build --locked -j 2 -p fastmcp-rust
e2e_assert_eq raised_minimum_exit "$E2E_LAST_EXIT" 101
checked raised_minimum_diagnostic grep -E 'fastmcp-rust.*requires rustc 1[.]200' "$E2E_LAST_STDERR"

cd "$E2E_REPO_ROOT" || exit 2
export CARGO_TARGET_DIR="$targets"
if [ "$phase" = pre ]; then
  e2e_step interim "Exercise the CLI before the switch"
  e2e_cmd --name cli -- cargo test --locked -j 2 -p frob-cli --test cli -- --test-threads 2
  require_success cli
  checked live_cli_test grep -F 'test help_json_matches_derived_input_and_refusals ... ok' "$E2E_LAST_STDOUT"
elif [ -f scripts/e2e/int_fmcp_01.sh ]; then
  e2e_step admission "Re-run the BD-023 protocol and parity gate"
  e2e_cmd --name duplicate_versions -- cargo tree --locked -d
  require_success duplicate_versions
  e2e_cmd --name duplicate_runtime --expect-exit 1 -- grep -E '^asupersync v' "$E2E_LAST_STDOUT"
  e2e_assert_eq no_duplicate_asupersync "$E2E_LAST_EXIT" 1
  checked int_fmcp_01 "${envelope[@]}" bash scripts/e2e/int_fmcp_01.sh
  e2e_gate INT-FMCP-01
else
  e2e_skip "BD-023 INT-FMCP-01 has not yet been implemented"
fi
