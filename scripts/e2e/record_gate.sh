#!/usr/bin/env bash
# e2e: bead=N38b-19 milestone=M0 labels=gauntlet,gate gates=GATE-GAUNT-10 plants=self-certify,missed-control,tampered-receipt,unknown-mode seed=0 timeout_s=600 needs=cpu
#
# End-to-end verification of the gate recorder (bead N38b-19, GATE-GAUNT-10).
# Operates strictly inside an isolated scratch repository under ${E2E_WORK_DIR}
# and never writes the checkout's registries/gates.toml (whose digest is asserted
# unchanged before and after).
#
# Logs through STD-E2E (scripts/e2e/lib.sh) to target/e2e-logs/record_gate/<utc>.ndjson.
# Never deletes any file or directory (COMMON.md 9b).
# Bash 3.2 (macOS) and Linux compatible.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

e2e_init "record_gate" "N38b-19" "$@"

TARGET_BASE="${RCH_TARGET_BASE:-${TMPDIR:-/tmp}}/frob-record-gate-${E2E_RUN_ID}"
mkdir -p "${TARGET_BASE}"

CHECKOUT_GATES="${E2E_REPO_ROOT}/registries/gates.toml"
B3SUM_BIN="$(command -v b3sum 2>/dev/null || true)"
hash_file() {
  "${B3SUM_BIN}" --no-names "$1"
}

recorded_scratch_digests() {
  local artifact
  for artifact in "${recorded_paths[@]}"; do
    hash_file "${SCRATCH}/${artifact}" || return
  done
}

e2e_step "b3sum_required" "Verify b3sum is available for BLAKE3 receipt digests"
if [ "${E2E_DRY_RUN:-0}" != "1" ]; then
  if [ -z "${B3SUM_BIN}" ]; then
    e2e_assert_eq "b3sum_required" "missing" "present"
    printf 'record_gate: b3sum required to compute BLAKE3 receipt digests (not found on PATH)\n' >&2
    exit 1
  fi
  e2e_assert_eq "b3sum_required" "present" "present"
fi

e2e_step "checkout_digest_before" "Record digest of checkout registries/gates.toml before running recorder"
e2e_assert_file "checkout_gates_exists" "${CHECKOUT_GATES}"
BEFORE_CHECKOUT_DIGEST=""
if [ "${E2E_DRY_RUN:-0}" != "1" ]; then
  BEFORE_CHECKOUT_DIGEST="$(hash_file "${CHECKOUT_GATES}")"
fi

e2e_step "recorder_unit_suite" "Run the full N38b-19 recorder test suite in isolated scratch Git repos"
e2e_cmd --name "cargo_test_recorder" -- \
  env "CARGO_TARGET_DIR=${TARGET_BASE}/conformance" \
  cargo test --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" --offline -j 1 -p frob-conformance --test recorder
e2e_assert_eq "cargo_test_recorder_exit" "${E2E_LAST_EXIT}" "0"

e2e_step "scratch_cli_recording_and_plants" "Exercise both record modes and the refusal plants in a scratch Git repo"
if [ "${E2E_DRY_RUN:-0}" != "1" ]; then
  SCRATCH="${E2E_WORK_DIR}/scratch-repo"
  mkdir -p "${SCRATCH}/registries" \
           "${SCRATCH}/crates/frob-conformance/registry" \
           "${SCRATCH}/target/gauntlet/receipts" \
           "${SCRATCH}/receipts/gates" \
           "${SCRATCH}/docs/delivery/logs"

  git -C "${SCRATCH}" init -q
  git -C "${SCRATCH}" config user.email "e2e@franken.invalid"
  git -C "${SCRATCH}" config user.name "Franken E2E"
  git -C "${SCRATCH}" config commit.gpgsign false

  printf 'impl\n' > "${SCRATCH}/capability.txt"
  git -C "${SCRATCH}" add capability.txt
  git -C "${SCRATCH}" commit -q -m "implement capability" -m "Frob-Session: session:impl-e2e"
  SCRATCH_HEAD="$(git -C "${SCRATCH}" rev-parse HEAD)"

  cat > "${SCRATCH}/registries/gates.toml" <<'EOF'
schema = "frob.gates/1"

[[gate]]
id = "GATE-GAUNT-10"
kind = "convergence"
claim = "known-answer"
claim_id = "clm:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
section = "38.15"
threshold = "spectral radius <= 0.95"
milestone = "M0"
recurring = true
tier = ["G1:host"]
controls = ["NC-0001"]

[[gate.part]]
milestone = "M0"
status = "not-run"
measured = ""
evidence = []
recorded = { date = "", session = "", implemented_by = "" }
EOF

  cat > "${SCRATCH}/crates/frob-conformance/registry/controls.toml" <<'EOF'
schema = "frob.gauntlet.controls/1"

[[control]]
id = "NC-0001"
seed = "GATE-GAUNT-10"
gate = ["GATE-GAUNT-10"]
kind = "planted-input"
target = "frob-conformance::test::e2e"
defect = "planted self-certification defect"
expect = "fails with self-certified"
fixture = "fixtures/e2e.toml"
due = "M0"
state = "runnable"
EOF

  STACK_HEAD="$(tr -d '[:space:]' < "${E2E_REPO_ROOT}/receipts/HEAD")"
  GOOD_BODY="{\"build_identity\":\"depgraph-receipt\",\"commit\":\"${SCRATCH_HEAD}\",\"controls\":[{\"gate\":\"GATE-GAUNT-10\",\"id\":\"NC-0001\",\"outcome\":\"caught\"}],\"counts\":{\"fail\":0,\"obligations\":0,\"pass\":1,\"refused\":0,\"skipped\":0},\"dirty\":false,\"entries\":[{\"determinism\":\"D0\",\"id\":\"ka:e2e\",\"measured\":{\"name\":\"rho\",\"threshold\":\"<= 0.95\",\"unit\":\"1\",\"value\":\"0.9207\"},\"outcome\":\"pass\",\"site\":\"host\",\"synthetic\":false}],\"filter\":\"gate:GATE-GAUNT-10\",\"fingerprint\":\"host-e2e\",\"gates\":[{\"id\":\"GATE-GAUNT-10\",\"line\":\"pass\"}],\"profile\":\"dev\",\"schema\":\"frob.gauntlet.receipt/1\",\"seed\":42,\"session\":\"session:runner\",\"stack_dev\":false,\"stack_receipt\":\"sr:${STACK_HEAD}\",\"started\":\"2026-11-25T12:00:00Z\",\"tier\":\"G1\",\"toolchain\":\"rustc-nightly-2026-07-06\",\"wall_ms\":5}"
  GOOD_TMP="${E2E_WORK_DIR}/good_receipt.json"
  printf '%s' "${GOOD_BODY}" > "${GOOD_TMP}"
  GOOD_HASH="$(hash_file "${GOOD_TMP}")"
  cp "${GOOD_TMP}" "${SCRATCH}/target/gauntlet/receipts/${GOOD_HASH}.json"
  recorded_paths=(
    registries/gates.toml
    crates/frob-conformance/registry/controls.toml
    crates/frob-conformance/registry/control_history.ndjson
    "receipts/gates/${GOOD_HASH}.json"
    docs/delivery/logs/N38b-19.ndjson
    README.md
  )
  # This second implementer never made a commit. --bead must find the event
  # without needing --bead-log, and the successful reviewer must preserve it.
  bead_log="${SCRATCH}/docs/delivery/logs/N38b-19.ndjson"
  implement='{"schema":"frob.beadlog/1","bead":"N38b-19","event":"implement","recorded_by":"session:log-e2e"}'
  printf '%s\n' "${implement}" > "${bead_log}"

  MISSED_BODY="{\"build_identity\":\"depgraph-receipt\",\"commit\":\"${SCRATCH_HEAD}\",\"controls\":[{\"gate\":\"GATE-GAUNT-10\",\"id\":\"NC-0001\",\"outcome\":\"missed\"}],\"counts\":{\"fail\":0,\"obligations\":0,\"pass\":1,\"refused\":0,\"skipped\":0},\"dirty\":false,\"entries\":[{\"determinism\":\"D0\",\"id\":\"ka:e2e\",\"measured\":{\"name\":\"rho\",\"threshold\":\"<= 0.95\",\"unit\":\"1\",\"value\":\"0.9207\"},\"outcome\":\"pass\",\"site\":\"host\",\"synthetic\":false}],\"filter\":\"gate:GATE-GAUNT-10\",\"fingerprint\":\"host-e2e\",\"gates\":[{\"id\":\"GATE-GAUNT-10\",\"line\":\"pass\"}],\"profile\":\"dev\",\"schema\":\"frob.gauntlet.receipt/1\",\"seed\":42,\"session\":\"session:runner\",\"stack_dev\":false,\"stack_receipt\":\"sr:${STACK_HEAD}\",\"started\":\"2026-11-25T12:00:00Z\",\"tier\":\"G1\",\"toolchain\":\"rustc-nightly-2026-07-06\",\"wall_ms\":5}"
  MISSED_TMP="${E2E_WORK_DIR}/missed_receipt.json"
  printf '%s' "${MISSED_BODY}" > "${MISSED_TMP}"
  MISSED_HASH="$(hash_file "${MISSED_TMP}")"
  cp "${MISSED_TMP}" "${SCRATCH}/target/gauntlet/receipts/${MISSED_HASH}.json"

  TAMPER_HASH="1111111111111111111111111111111111111111111111111111111111111111"
  cp "${GOOD_TMP}" "${SCRATCH}/target/gauntlet/receipts/${TAMPER_HASH}.json"

  # Plant 1: self-certify (recorder session matches implementer session:impl-e2e)
  e2e_cmd --name "plant_self_certify" --expect-exit 3 -- \
    env "CARGO_TARGET_DIR=${TARGET_BASE}/conformance" "FROB_SESSION=session:impl-e2e" \
    cargo run --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" --offline -j 1 -p frob-conformance --example record_gate -- \
      --repo-root "${SCRATCH}" --gate GATE-GAUNT-10 --receipt "${GOOD_HASH}" --bead N38b-19 --date 2026-11-25
  e2e_assert_eq "plant_self_certify_exit" "${E2E_LAST_EXIT}" "3"
  if [ "${E2E_LAST_EXIT}" = 3 ] && grep -Eq '^reason=self-certified( |$)' "${E2E_LAST_STDERR}"; then got="ok"; else got="missing"; fi
  e2e_assert_eq "plant_self_certify_reason" "${got}" "ok"
  expected="ok"
  if e2e_plant "self-certify"; then expected="missing"; fi
  e2e_assert_eq "self-certify" "${got}" "${expected}"

  # Plant 2: missed-control
  e2e_cmd --name "plant_missed_control" --expect-exit 3 -- \
    env "CARGO_TARGET_DIR=${TARGET_BASE}/conformance" "FROB_SESSION=session:reviewer-e2e" \
    cargo run --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" --offline -j 1 -p frob-conformance --example record_gate -- \
      --repo-root "${SCRATCH}" --gate GATE-GAUNT-10 --receipt "${MISSED_HASH}" --bead N38b-19 --date 2026-11-25
  e2e_assert_eq "plant_missed_control_exit" "${E2E_LAST_EXIT}" "3"
  if [ "${E2E_LAST_EXIT}" = 3 ] && grep -Eq '^reason=control-not-caught( |$)' "${E2E_LAST_STDERR}"; then got="ok"; else got="missing"; fi
  e2e_assert_eq "plant_missed_control_reason" "${got}" "ok"
  expected="ok"
  if e2e_plant "missed-control"; then expected="missing"; fi
  e2e_assert_eq "missed-control" "${got}" "${expected}"

  # Plant 3: tampered-receipt
  e2e_cmd --name "plant_tampered_receipt" --expect-exit 3 -- \
    env "CARGO_TARGET_DIR=${TARGET_BASE}/conformance" "FROB_SESSION=session:reviewer-e2e" \
    cargo run --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" --offline -j 1 -p frob-conformance --example record_gate -- \
      --repo-root "${SCRATCH}" --gate GATE-GAUNT-10 --receipt "${TAMPER_HASH}" --bead N38b-19 --date 2026-11-25
  e2e_assert_eq "plant_tampered_receipt_exit" "${E2E_LAST_EXIT}" "3"
  if [ "${E2E_LAST_EXIT}" = 3 ] && grep -Eq '^reason=receipt-hash-mismatch( |$)' "${E2E_LAST_STDERR}"; then got="ok"; else got="missing"; fi
  e2e_assert_eq "plant_tampered_receipt_reason" "${got}" "ok"
  expected="ok"
  if e2e_plant "tampered-receipt"; then expected="missing"; fi
  e2e_assert_eq "tampered-receipt" "${got}" "${expected}"

  # Happy path: distinct reviewer session records pass and commits byte-identical receipt.
  cat > "${SCRATCH}/README.md" <<'EOF'
# Scratch gate status

<!-- status:begin -->
<!-- status:end -->
EOF
  e2e_cmd --name "record_happy_path" -- \
    env "CARGO_TARGET_DIR=${TARGET_BASE}/conformance" "FROB_SESSION=session:reviewer-e2e" \
    cargo run --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" --offline -j 1 -p frob-conformance --example record_gate -- \
      record --repo-root "${SCRATCH}" --gate GATE-GAUNT-10 --receipt "${GOOD_HASH}" --bead N38b-19 --date 2026-11-25 \
      --readme "${SCRATCH}/README.md"
  e2e_assert_eq "record_happy_path_exit" "${E2E_LAST_EXIT}" "0"
  e2e_assert_eq "implement_event_preserved" "$(head -n 1 "${bead_log}")" "${implement}"
  e2e_assert_eq "gate_record_appended_once" "$(awk 'END {print NR}' "${bead_log}")" "2"
  e2e_assert_eq "gate_record_cites_receipt" "$(grep -Fc "\"receipt\":\"${GOOD_HASH}\"" "${bead_log}")" "1"
  e2e_assert_eq "trailer_and_log_implementers" \
    "$(grep -Fc 'implemented_by = "session:impl-e2e, session:log-e2e"' "${SCRATCH}/registries/gates.toml")" "1"
  e2e_assert_file "committed_receipt_exists" "${SCRATCH}/receipts/gates/${GOOD_HASH}.json"
  e2e_assert_digest_eq "committed_receipt_matches" \
    "$(hash_file "${SCRATCH}/receipts/gates/${GOOD_HASH}.json")" "${GOOD_HASH}"
  e2e_cmd --name "recorded_readme_matches_honest_status_table" -- \
    env "CARGO_TARGET_DIR=${TARGET_BASE}/conformance" \
    cargo run --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" --offline --locked -j 1 -p xtask -- \
      check-generated --root "${SCRATCH}" --generator honest-status-table
  e2e_assert_eq "recorded_readme_checker_exit" "${E2E_LAST_EXIT}" "0"
  # Resolve the headings so an inserted column cannot stand in for the reviewer.
  status_cells="$(awk -F '|' '/^\|/ {
    for (i = 2; i < NF; i++) gsub(/^ +| +$/, "", $i)
    if ($2 == "Gate") {
      for (i = 2; i < NF; i++) {
        column[$i] = i
        count[$i]++
      }
    }
    if ($2 == "GATE-GAUNT-10" && count["Measured"] == 1 &&
        count["Controls"] == 1 && count["Recorded"] == 1) {
      print $(column["Measured"]) " / " $(column["Controls"]) " / " $(column["Recorded"])
    }
  }' "${SCRATCH}/README.md")"
  # The Recorded cell ends with the cited receipt's short prefix (register/print.rs short_receipt_prefix).
  e2e_assert_eq "recorded_readme_measured_and_recorded" "${status_cells}" \
    "0.9207 (1) / 1 of 1 caught / 2026-11-25 (session:reviewer-e2e) [b3:${GOOD_HASH:0:8}]"

  scratch_recording="$(recorded_scratch_digests)"
  # The caller commits all outputs together. A loose receipt on disk alone
  # does not establish that the next checkout can resolve the recorded row.
  git -C "${SCRATCH}" add -- "${recorded_paths[@]}"
  e2e_cmd --name "commit_scratch_recording" -- \
    git -C "${SCRATCH}" commit -q -m "Record GATE-GAUNT-10" -m "Frob-Session: session:reviewer-e2e" -- "${recorded_paths[@]}"
  e2e_assert_eq "recording_parent" "$(git -C "${SCRATCH}" rev-parse HEAD^)" "${SCRATCH_HEAD}"
  e2e_assert_eq "recording_files" "$(git -C "${SCRATCH}" diff --name-only HEAD^ HEAD | LC_ALL=C sort)" \
    "$(printf '%s\n' "${recorded_paths[@]}" | LC_ALL=C sort)"
  e2e_assert_digest_eq "receipt_in_recording_commit" \
    "$(git -C "${SCRATCH}" show "HEAD:receipts/gates/${GOOD_HASH}.json" | "${B3SUM_BIN}" --no-names)" "${GOOD_HASH}"
  e2e_cmd --name "implicit_record_mode_is_idempotent" -- \
    env "CARGO_TARGET_DIR=${TARGET_BASE}/conformance" "FROB_SESSION=session:reviewer-e2e" \
    cargo run --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" --offline -j 1 -p frob-conformance --example record_gate -- \
      --repo-root "${SCRATCH}" --gate GATE-GAUNT-10 --receipt "${GOOD_HASH}" --bead N38b-19 --date 2026-11-25 \
      --readme "${SCRATCH}/README.md"
  e2e_assert_eq "implicit_record_mode_exit" "${E2E_LAST_EXIT}" "0"
  if grep -Eq '^recorded .* idempotent=true$' "${E2E_LAST_STDOUT}"; then got="ok"; else got="missing"; fi
  e2e_assert_eq "implicit_record_mode_noop" "${got}" "ok"
  e2e_assert_eq "implicit_record_mode_unchanged" "$(recorded_scratch_digests)" "${scratch_recording}"

  # Unknown mode refuses before changing any recorded artifact.
  e2e_cmd --name "unknown_mode_word" --expect-exit 3 -- \
    env "CARGO_TARGET_DIR=${TARGET_BASE}/conformance" \
    cargo run --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" --offline -j 1 -p frob-conformance --example record_gate -- \
      frobnicate --repo-root "${SCRATCH}" --gate GATE-GAUNT-10 --receipt "${GOOD_HASH}"
  e2e_assert_eq "unknown_mode_word_exit" "${E2E_LAST_EXIT}" "3"
  if grep -Fxq "record_gate: unknown mode \`frobnicate\`" "${E2E_LAST_STDERR}"; then
    got="ok"
  else
    got="missing"
  fi
  e2e_assert_eq "unknown_mode_word_reason" "${got}" "ok"
  e2e_assert_eq "unknown_mode_word_unchanged" "$(recorded_scratch_digests)" "${scratch_recording}"
  expected="ok"
  if e2e_plant "unknown-mode"; then expected="missing"; fi
  e2e_assert_eq "unknown-mode" "${got}" "${expected}"
fi

e2e_step "checkout_digest_after" "Verify checkout registries/gates.toml is byte-identical"
if [ "${E2E_DRY_RUN:-0}" != "1" ]; then
  AFTER_CHECKOUT_DIGEST="$(hash_file "${CHECKOUT_GATES}")"
  e2e_assert_digest_eq "checkout_gates_unchanged" "${BEFORE_CHECKOUT_DIGEST}" "${AFTER_CHECKOUT_DIGEST}"
fi
