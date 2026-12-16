#!/usr/bin/env bash
# e2e: bead=N39-CX milestone=M0 labels=tenfold,registry gates=GATE-TENFOLD-03 seed=0 timeout_s=600 needs=cpu plants=drop-plant,unknown-gate,expect-is-truth,stale-tag
#
# End-to-end registry verification for the ten-fold harness counterexamples CX-401..CX-427
# (N39-CX, §39.9, §39.14, §39.16, §39.17, §39.20, §39.21, §39.22, GATE-TENFOLD-01..13):
#   1. Run `cargo test -p frob-conformance --test registry_cx_tenfold`.
#   2. Copy `registry/` into an isolated scratch tree; run `seed_controls -- --ignored seed`
#      twice and assert by SHA-256 digest that the second seeding run is a byte-for-byte no-op,
#      then run `seed_join` on that scratch tree and assert exit 0.
#   3. Run `tenfold_cx_e2e_check` on the live registry and log entries, controls_seeded, stale,
#      and per-gate control metrics for GATE-TENFOLD-01..13.
#   4. Plant four registry defects on isolated scratch copies (`drop-plant`, `unknown-gate`,
#      `expect-is-truth`, `stale-tag`) and assert each is caught under `GATE-TENFOLD-03`.
#   5. Emit D0 evidence JSON under `target/e2e-logs/registry_n39_cx/<utc>.ndjson`.
#
# Never invokes record_gate (STD-E2E self-recording rule).
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (AGENTS.md Rule 6).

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

_file_digest() {
  python3 -B - "$1" <<'PY'
import hashlib, pathlib, sys
print(hashlib.sha256(pathlib.Path(sys.argv[1]).read_bytes()).hexdigest())
PY
}

_make_tenfold_scratch_tree() {
  local repo="$1"
  local dst="$2"
  mkdir -p \
    "${dst}/crates/frob-conformance/registry" \
    "${dst}/registries" \
    "${dst}/docs/derivations/tenfold" \
    "${dst}/planning/fable/beads/integration/load_state/main"
  local f
  for f in \
    franken-stack.lock \
    Cargo.toml \
    registries/gates.toml \
    registries/risks.toml \
    registries/decisions.toml \
    registries/refusals.toml \
    registries/invariants.toml \
    crates/frob-conformance/registry/counterexamples.toml \
    crates/frob-conformance/registry/known_answers.toml \
    crates/frob-conformance/registry/controls.toml \
    crates/frob-conformance/registry/allocations.toml \
    crates/frob-conformance/registry/relations.toml \
    crates/frob-conformance/registry/pilots.toml \
    crates/frob-conformance/registry/constructions.toml \
    crates/frob-conformance/registry/bets.toml \
    crates/frob-conformance/registry/obligations.toml \
    crates/frob-conformance/registry/rule_gates.toml \
    crates/frob-conformance/registry/seed_map.toml \
    crates/frob-conformance/registry/seed_findings.toml \
    docs/derivations/tenfold/tf-cx.md \
    planning/fable/beads/integration/load_state/main/idmap.json; do
    if [ -f "${repo}/${f}" ]; then
      mkdir -p "$(dirname "${dst}/${f}")"
      cp "${repo}/${f}" "${dst}/${f}"
    fi
  done
  if [ -d "${repo}/docs/pilots" ]; then
    mkdir -p "${dst}/docs/pilots"
    cp -R "${repo}/docs/pilots/." "${dst}/docs/pilots/"
  fi
  if [ -d "${repo}/receipts/pilots" ]; then
    mkdir -p "${dst}/receipts/pilots"
    cp -R "${repo}/receipts/pilots/." "${dst}/receipts/pilots/"
  fi
  if [ -d "${repo}/fixtures" ] && [ ! -e "${dst}/fixtures" ]; then
    ln -s "${repo}/fixtures" "${dst}/fixtures"
  fi
}

_apply_tenfold_plant() {
  local tree="$1"
  local plant="$2"
  python3 -B - "${tree}/crates/frob-conformance/registry/counterexamples.toml" "${plant}" <<'PY'
import pathlib, re, sys

p = pathlib.Path(sys.argv[1])
plant = sys.argv[2]
txt = p.read_text(encoding="utf-8")

idx = txt.find('id = "CX-401"')
if idx < 0:
    sys.exit("CX-401 not found in counterexamples.toml")
nxt = txt.find("\n[[cx]]", idx + 1)
if nxt < 0:
    nxt = len(txt)
head, block, tail = txt[:idx], txt[idx:nxt], txt[nxt:]

if plant == "drop-plant":
    new_block = re.sub(r"plant = \[\n.*?\n\]", "plant = []", block, count=1, flags=re.S)
elif plant == "unknown-gate":
    new_block = block.replace("GATE-TENFOLD-03", "GATE-TENFOLD-99")
elif plant == "expect-is-truth":
    new_block = re.sub(r'expect = "[^"]*"', 'expect = "2.647"', block, count=1)
elif plant == "stale-tag":
    new_block = block.replace('id = "CX-401"', 'id = "TF-CX-01"', 1)
else:
    sys.exit(f"unknown plant: {plant}")

if new_block == block:
    sys.exit(f"plant {plant} did not mutate CX-401")
p.write_text(head + new_block + tail, encoding="utf-8")
PY
}

_parse_tenfold_summary() {
  python3 -B - "$1" <<'PY'
import pathlib, re, sys

txt = pathlib.Path(sys.argv[1]).read_text(encoding="utf-8", errors="replace")
m = re.search(
    r"TENFOLD_SUMMARY entries=(\d+) controls_seeded=(\d+) stale=(\d+) gates_covered=(\d+)",
    txt,
)
if not m:
    print("FAIL 0 0 0 0")
else:
    print("OK", m.group(1), m.group(2), m.group(3), m.group(4))
PY
}

_extract_tenfold_gates() {
  python3 -B - "$1" <<'PY'
import pathlib, re, sys

txt = pathlib.Path(sys.argv[1]).read_text(encoding="utf-8", errors="replace")
for line in txt.splitlines():
    m = re.search(r"TENFOLD_GATE gate=(GATE-TENFOLD-\d+) controls=(\d+)", line)
    if m:
        print(f"{m.group(1)}\t{m.group(2)}")
PY
}

if [ "${BASH_SOURCE[0]}" != "$0" ]; then
  return 0
fi

if [ "${1:-}" = "--dry-run" ]; then
  export E2E_DRY_RUN=1
  shift
fi

e2e_init "registry_n39_cx" "N39-CX" "$@"
e2e_gate "GATE-TENFOLD-03"

CARGO_CONF=(cargo test --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" --offline -j 1 --config profile.dev.debug=0 --config profile.test.debug=0 -p frob-conformance)

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] FROB_TEST_SEED=0 %s --test registry_cx_tenfold\n' "${CARGO_CONF[*]}"
  printf '[dry-run] FROB_TEST_SEED=0 FROB_SEED_ROOT=<scratch> %s --test seed_controls -- --ignored seed (x2 idempotence)\n' "${CARGO_CONF[*]}"
  printf '[dry-run] FROB_TEST_SEED=0 FROB_SEED_ROOT=<scratch> %s --test seed_join\n' "${CARGO_CONF[*]}"
  printf '[dry-run] FROB_TEST_SEED=0 %s --test registry_cx_tenfold -- --ignored --exact --nocapture tenfold_cx_e2e_check\n' "${CARGO_CONF[*]}"
  printf '[dry-run] plants: drop-plant, unknown-gate, expect-is-truth, stale-tag (--gate GATE-TENFOLD-03)\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"

# ---------------------------------------------------------------------------
# Step 1: Run registry_cx_tenfold unit test suite
# ---------------------------------------------------------------------------
e2e_step "registry_cx_tenfold" "Run all 9 N39-CX ten-fold registry, arithmetic, and provisional-tag unit tests"
_in_workspace e2e_cmd --name registry_cx_tenfold -- \
  env FROB_TEST_SEED="${E2E_SEED}" \
  "${CARGO_CONF[@]}" --test registry_cx_tenfold -- --nocapture
e2e_assert_eq "registry_cx_tenfold_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-TENFOLD-03"

# ---------------------------------------------------------------------------
# Step 2: Re-run seeding tool twice + PO-GAUNT-03 join on a scratch copy
# ---------------------------------------------------------------------------
e2e_step "scratch_seed_and_join" "Run seed_controls twice (digest no-op) and seed_join on isolated scratch registry"
_seed_tree="${E2E_WORK_DIR}/scratch_seed"
_make_tenfold_scratch_tree "${E2E_REPO_ROOT}" "${_seed_tree}"
_cx_digest_before="$(_file_digest "${_seed_tree}/crates/frob-conformance/registry/counterexamples.toml")"

_in_workspace e2e_cmd --name seed_pass_1 -- \
  env FROB_TEST_SEED="${E2E_SEED}" FROB_SEED_ROOT="${_seed_tree}" \
  "${CARGO_CONF[@]}" --test seed_controls -- --ignored --exact --nocapture seed
e2e_assert_eq "seed_pass_1_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-TENFOLD-03"

_ctrl_digest_1="$(_file_digest "${_seed_tree}/crates/frob-conformance/registry/controls.toml")"
_map_digest_1="$(_file_digest "${_seed_tree}/crates/frob-conformance/registry/seed_map.toml")"

_in_workspace e2e_cmd --name seed_pass_2 -- \
  env FROB_TEST_SEED="${E2E_SEED}" FROB_SEED_ROOT="${_seed_tree}" \
  "${CARGO_CONF[@]}" --test seed_controls -- --ignored --exact --nocapture seed
e2e_assert_eq "seed_pass_2_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-TENFOLD-03"

_ctrl_digest_2="$(_file_digest "${_seed_tree}/crates/frob-conformance/registry/controls.toml")"
_map_digest_2="$(_file_digest "${_seed_tree}/crates/frob-conformance/registry/seed_map.toml")"
_cx_digest_after="$(_file_digest "${_seed_tree}/crates/frob-conformance/registry/counterexamples.toml")"

e2e_assert_eq "seed_idempotent_controls_digest" "${_ctrl_digest_2}" "${_ctrl_digest_1}" --gate "GATE-TENFOLD-03"
e2e_assert_eq "seed_idempotent_seed_map_digest" "${_map_digest_2}" "${_map_digest_1}" --gate "GATE-TENFOLD-03"
e2e_assert_eq "seed_catalogue_digest_unchanged" "${_cx_digest_after}" "${_cx_digest_before}" --gate "GATE-TENFOLD-03"

_in_workspace e2e_cmd --name seed_join -- \
  env FROB_TEST_SEED="${E2E_SEED}" FROB_SEED_ROOT="${_seed_tree}" \
  "${CARGO_CONF[@]}" --test seed_join -- --nocapture
e2e_assert_eq "seed_join_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-TENFOLD-03"

# ---------------------------------------------------------------------------
# Step 3: Live ten-fold registry check + per-gate metrics (GATE-TENFOLD-01..13)
# ---------------------------------------------------------------------------
e2e_step "tenfold_live_metrics" "Verify 27 entries, seeded controls, stale count, and GATE-TENFOLD-01..13 coverage"
_in_workspace e2e_cmd --name tenfold_cx_e2e_check -- \
  env FROB_TEST_SEED="${E2E_SEED}" \
  "${CARGO_CONF[@]}" --test registry_cx_tenfold -- --ignored --exact --nocapture tenfold_cx_e2e_check
e2e_assert_eq "tenfold_cx_e2e_check_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-TENFOLD-03"

_summary_line="$(_parse_tenfold_summary "${E2E_LAST_STDOUT}")"
_st=""
_entries=0
_seeded=0
_stale=0
_gates_cov=0
read -r _st _entries _seeded _stale _gates_cov <<EOF
${_summary_line}
EOF
e2e_assert_eq "tenfold_summary_parsed" "${_st}" "OK" --gate "GATE-TENFOLD-03"
e2e_metric "tenfold_entries" "${_entries}" "entries" "==" "27" --gate "GATE-TENFOLD-03"
e2e_metric "tenfold_controls_seeded" "${_seeded}" "controls" "==" "27" --gate "GATE-TENFOLD-03"
e2e_metric "tenfold_controls_stale" "${_stale}" "controls" ">=" "0" --gate "GATE-TENFOLD-03"
e2e_metric "tenfold_gates_covered" "${_gates_cov}" "gates" "==" "13" --gate "GATE-TENFOLD-03"

_gates_tsv="${E2E_WORK_DIR}/tenfold_gates.tsv"
_extract_tenfold_gates "${E2E_LAST_STDOUT}" > "${_gates_tsv}"
_gate_rows=0
while IFS=$'\t' read -r _gid _gcnt; do
  [ -n "${_gid}" ] || continue
  _gate_rows=$((_gate_rows + 1))
  e2e_metric "controls_${_gid}" "${_gcnt}" "controls" ">=" "1" --gate "GATE-TENFOLD-03"
done < "${_gates_tsv}"
e2e_assert_eq "tenfold_gate_metric_rows" "${_gate_rows}" "13" --gate "GATE-TENFOLD-03"

# ---------------------------------------------------------------------------
# Step 4: Planted registry defects on isolated scratch copies
# ---------------------------------------------------------------------------
_run_tenfold_plant() {
  local plant="$1"
  local tree="${E2E_WORK_DIR}/scratch_${plant}"
  _make_tenfold_scratch_tree "${E2E_REPO_ROOT}" "${tree}"
  _apply_tenfold_plant "${tree}" "${plant}"

  e2e_step "plant_${plant}" "Verify planted registry defect rejected: ${plant} (scratch=${tree})"
  _in_workspace e2e_expect_caught "${plant}" --gate "GATE-TENFOLD-03" -- \
    env FROB_TEST_SEED="${E2E_SEED}" FROB_TENFOLD_CX_ROOT="${tree}" \
    "${CARGO_CONF[@]}" --test registry_cx_tenfold -- --ignored --exact --nocapture tenfold_cx_e2e_check
}

_run_tenfold_plant "drop-plant"
if e2e_plant "drop-plant"; then
  e2e_assert_eq "drop-plant:plant_active" "${E2E_LAST_EXIT}" "0" --gate "GATE-TENFOLD-03"
else
  _nz=0
  if [ "${E2E_LAST_EXIT}" -ne 0 ]; then _nz=1; fi
  e2e_assert_eq "plant_drop_plant_rejected" "${_nz}" "1" --gate "GATE-TENFOLD-03"
fi

_run_tenfold_plant "unknown-gate"
if e2e_plant "unknown-gate"; then
  e2e_assert_eq "unknown-gate:plant_active" "${E2E_LAST_EXIT}" "0" --gate "GATE-TENFOLD-03"
else
  _nz=0
  if [ "${E2E_LAST_EXIT}" -ne 0 ]; then _nz=1; fi
  e2e_assert_eq "plant_unknown_gate_rejected" "${_nz}" "1" --gate "GATE-TENFOLD-03"
fi

_run_tenfold_plant "expect-is-truth"
if e2e_plant "expect-is-truth"; then
  e2e_assert_eq "expect-is-truth:plant_active" "${E2E_LAST_EXIT}" "0" --gate "GATE-TENFOLD-03"
else
  _nz=0
  if [ "${E2E_LAST_EXIT}" -ne 0 ]; then _nz=1; fi
  e2e_assert_eq "plant_expect_is_truth_rejected" "${_nz}" "1" --gate "GATE-TENFOLD-03"
fi

_run_tenfold_plant "stale-tag"
if e2e_plant "stale-tag"; then
  e2e_assert_eq "stale-tag:plant_active" "${E2E_LAST_EXIT}" "0" --gate "GATE-TENFOLD-03"
else
  _nz=0
  if [ "${E2E_LAST_EXIT}" -ne 0 ]; then _nz=1; fi
  e2e_assert_eq "plant_stale_tag_rejected" "${_nz}" "1" --gate "GATE-TENFOLD-03"
fi

# ---------------------------------------------------------------------------
# Step 5: Emit D0 evidence artifact naming GATE-TENFOLD-03
# ---------------------------------------------------------------------------
e2e_step "evidence_block" "Emit D0 evidence block for N39-CX (GATE-TENFOLD-03)"
_ev_file="${E2E_ARTIFACTS_DIR}/evidence.json"
printf '{"claim":"known-answer","class":"Tested","determinism":"D0","seed":%s,"gate":"GATE-TENFOLD-03","entries":27,"controls_seeded":%s,"stale":%s,"gates_covered":13,"catalogue_sha256":"%s","controls_sha256":"%s"}\n' \
  "${E2E_SEED}" "${_seeded}" "${_stale}" "${_cx_digest_after}" "${_ctrl_digest_2}" > "${_ev_file}"
e2e_cmd --name emit_evidence_json -- cat "${_ev_file}"
e2e_assert_json "evidence_claim" "/claim" "known-answer" --gate "GATE-TENFOLD-03"
e2e_assert_json "evidence_determinism" "/determinism" "D0" --gate "GATE-TENFOLD-03"
e2e_assert_json "evidence_gate" "/gate" "GATE-TENFOLD-03" --gate "GATE-TENFOLD-03"
e2e_assert_json "evidence_entries" "/entries" "27" --gate "GATE-TENFOLD-03"
