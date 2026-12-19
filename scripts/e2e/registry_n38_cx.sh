#!/usr/bin/env bash
# e2e: bead=N38-CX milestone=M0 labels=gauntlet,registry gates=GATE-GAUNT-01,GATE-FID-09,GATE-GAUNT-11 seed=0 timeout_s=1200 needs=cpu plants=drop-plant,unknown-gate,digit-changed,second-control
#
# End-to-end registry verification for the Gauntlet chapter counterexamples CX-385..CX-400
# (N38-CX, §38.17, §38.18, §38.11 rule 3, §38.6 rule 3, GATE-GAUNT-01, GATE-FID-09, GATE-GAUNT-11):
#   1. Run `cargo test -p frob-conformance --test catalogue_gauntlet`.
#   2. Copy `registry/` into an isolated scratch tree; run `seed_controls -- --ignored seed`
#      twice and assert by SHA-256 digest that the second seeding run is a byte-for-byte no-op,
#      then run `seed_join` on that scratch tree and assert KA-836..KA-849 list their CX NCs.
#   3. Run `gauntlet_cx_e2e_check` on the live registry and log entries, controls_seeded,
#      controls_reused, obligations, and per-gate control metrics.
#   4. Plant four registry defects on isolated scratch copies (`drop-plant`, `unknown-gate`,
#      `digit-changed`, `second-control`) and assert each is caught.
#   5. Emit D0 evidence JSON under `target/e2e-logs/registry_n38_cx/<utc>.ndjson`.
#
# Calls no `frob` verb. Never invokes record_gate (STD-E2E self-recording rule).
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (AGENTS.md Rule 6).

set -euo pipefail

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

_make_gauntlet_scratch_tree() {
  local repo="$1"
  local dst="$2"
  mkdir -p \
    "${dst}/crates/frob-conformance/registry" \
    "${dst}/registries"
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
    crates/frob-conformance/registry/safety.toml; do
    if [ -f "${repo}/${f}" ]; then
      mkdir -p "$(dirname "${dst}/${f}")"
      cp "${repo}/${f}" "${dst}/${f}"
    fi
  done
  local d
  for d in docs receipts fixtures; do
    if [ -d "${repo}/${d}" ] && [ ! -e "${dst}/${d}" ]; then
      ln -s "${repo}/${d}" "${dst}/${d}"
    fi
  done
}

_apply_gauntlet_plant() {
  local tree="$1"
  local plant="$2"
  python3 -B - "${tree}" "${plant}" <<'PY'
import pathlib, re, sys

tree = pathlib.Path(sys.argv[1])
plant = sys.argv[2]
cx_path = tree / "crates/frob-conformance/registry/counterexamples.toml"
ctrl_path = tree / "crates/frob-conformance/registry/controls.toml"

if plant == "drop-plant":
    txt = cx_path.read_text(encoding="utf-8")
    idx = txt.find('id = "CX-385"')
    if idx < 0:
        sys.exit("CX-385 not found in counterexamples.toml")
    nxt = txt.find("\n[[cx]]", idx + 1)
    if nxt < 0:
        nxt = len(txt)
    head, block, tail = txt[:idx], txt[idx:nxt], txt[nxt:]
    new_block = re.sub(r"plant = \[\n.*?\n\]", "plant = []", block, count=1, flags=re.S)
    if new_block == block:
        sys.exit("plant drop-plant did not mutate CX-385")
    cx_path.write_text(head + new_block + tail, encoding="utf-8")
elif plant == "unknown-gate":
    txt = cx_path.read_text(encoding="utf-8")
    idx = txt.find('id = "CX-394"')
    if idx < 0:
        sys.exit("CX-394 not found in counterexamples.toml")
    nxt = txt.find("\n[[cx]]", idx + 1)
    if nxt < 0:
        nxt = len(txt)
    head, block, tail = txt[:idx], txt[idx:nxt], txt[nxt:]
    new_block = block.replace("GATE-GAUNT-11", "GATE-GAUNT-99")
    if new_block == block:
        sys.exit("plant unknown-gate did not mutate CX-394")
    cx_path.write_text(head + new_block + tail, encoding="utf-8")
elif plant == "digit-changed":
    txt = cx_path.read_text(encoding="utf-8")
    idx = txt.find('id = "CX-386"')
    if idx < 0:
        sys.exit("CX-386 not found in counterexamples.toml")
    nxt = txt.find("\n[[cx]]", idx + 1)
    if nxt < 0:
        nxt = len(txt)
    head, block, tail = txt[:idx], txt[idx:nxt], txt[nxt:]
    new_block = block.replace("9.16", "9.17")
    if new_block == block:
        sys.exit("plant digit-changed did not mutate CX-386 literal 9.16 -> 9.17")
    cx_path.write_text(head + new_block + tail, encoding="utf-8")
elif plant == "second-control":
    ctrl_txt = ctrl_path.read_text(encoding="utf-8")
    dup_block = """
[[control]]
id = "NC-9840"
seed = "KA-840"
gate = ["GATE-FID-09"]
kind = "planted-design"
target = "N38b-40:cx-389"
defect = "planted duplicate KA-840 control sharing CX-389 plant"
expect = "KA-840 must reuse CX-389 control rather than minting a second control"
fixture = "cx-389"
due = "M1"
state = "runnable"
"""
    ctrl_path.write_text(ctrl_txt.rstrip() + "\n" + dup_block, encoding="utf-8")
else:
    sys.exit(f"unknown plant: {plant}")
PY
}

_verify_ka_reuse_in_scratch() {
  local tree="$1"
  python3 -B - "${tree}" <<'PY'
import pathlib, sys, tomllib

tree = pathlib.Path(sys.argv[1])
ka_rows = tomllib.loads(
    (tree / "crates/frob-conformance/registry/known_answers.toml").read_text(encoding="utf-8")
)["ka"]
ka_by_id = {r["id"]: r for r in ka_rows}
seed_entries = tomllib.loads(
    (tree / "crates/frob-conformance/registry/seed_map.toml").read_text(encoding="utf-8")
).get("entry", [])
controls = tomllib.loads(
    (tree / "crates/frob-conformance/registry/controls.toml").read_text(encoding="utf-8")
)["control"]

pairs = [
    ("KA-836", "CX-385", "N38b-40:cx-385"),
    ("KA-837", "CX-386", "N38b-43:cx-386"),
    ("KA-838", "CX-387", "N38b-40:cx-387"),
    ("KA-839", "CX-388", "N38b-45:cx-388"),
    ("KA-840", "CX-389", "N38b-40:cx-389"),
    ("KA-841", "CX-390", "N38b-41:cx-390"),
    ("KA-842", "CX-391", "N38b-40:cx-391"),
    ("KA-843", "CX-392", "N38b-41:cx-392"),
    ("KA-844", "CX-393", "N38b-45:cx-393"),
    ("KA-845", "CX-394", "N38b-39:cx-394"),
    ("KA-846", "CX-395", "N38b-45:cx-395"),
    ("KA-847", "CX-396", "N38b-43:cx-396"),
    ("KA-848", "CX-397", "N38b-44:cx-397"),
    ("KA-849", "CX-398", "N38b-42:cx-398"),
]

sm = {(e["seed"], e["plant"]): e["nc"] for e in seed_entries}
reused = 0
for ka_id, cx_id, plant in pairs:
    cx_nc = sm.get((cx_id, plant))
    ka_nc = sm.get((ka_id, plant))
    if not cx_nc or ka_nc != cx_nc:
        print(f"FAIL {ka_id} expected {cx_id} NC {cx_nc}, got {ka_nc}")
        sys.exit(1)
    if cx_nc not in ka_by_id[ka_id]["control"]["nc"]:
        print(f"FAIL {ka_id} control.nc missing {cx_nc}")
        sys.exit(1)
    dups = [c["id"] for c in controls if c["seed"] == ka_id and c["target"] == plant]
    if dups:
        print(f"FAIL {ka_id} has duplicate KA-seeded controls {dups} on {plant}")
        sys.exit(1)
    reused += 1
print(f"OK {reused}")
PY
}

_parse_gauntlet_summary() {
  python3 -B - "$1" <<'PY'
import pathlib, re, sys

txt = pathlib.Path(sys.argv[1]).read_text(encoding="utf-8", errors="replace")
m = re.search(
    r"GAUNTLET_CX_SUMMARY entries=(\d+) controls_seeded=(\d+) controls_reused=(\d+) obligations=(\d+) gates_covered=(\d+)",
    txt,
)
if not m:
    print("FAIL 0 0 0 0 0")
else:
    print("OK", m.group(1), m.group(2), m.group(3), m.group(4), m.group(5))
PY
}

_extract_gauntlet_gates() {
  python3 -B - "$1" <<'PY'
import pathlib, re, sys

txt = pathlib.Path(sys.argv[1]).read_text(encoding="utf-8", errors="replace")
for line in txt.splitlines():
    m = re.search(r"GAUNTLET_CX_GATE gate=(GATE-[A-Z0-9-]+) controls=(\d+)", line)
    if m:
        print(f"{m.group(1)}\t{m.group(2)}")
PY
}

if [ "${FROB_E2E_LIB_ONLY:-0}" = "1" ] || [ "${BASH_SOURCE[0]}" != "$0" ]; then
  # shellcheck disable=SC2317
  return 0 2>/dev/null || exit 0
fi

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

PASS_ARGS=()
while [ "$#" -gt 0 ]; do
  case "$1" in
    --dry-run)
      export E2E_DRY_RUN=1
      shift
      ;;
    *)
      PASS_ARGS=("${PASS_ARGS[@]}" "$1")
      shift
      ;;
  esac
done

e2e_init "registry_n38_cx" "N38-CX" ${PASS_ARGS[@]+"${PASS_ARGS[@]}"}
e2e_gate "GATE-GAUNT-01"
e2e_gate "GATE-FID-09"
e2e_gate "GATE-GAUNT-11"

TARGET_BASE="${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-registry-n38-cx-${E2E_RUN_ID}"
CARGO_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${CARGO_TARGET_DIR:-${TARGET_BASE}/cargo}}"
CARGO_CONF=(
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}"
  cargo test --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" --offline -j 1
  --config profile.dev.debug=0 --config profile.test.debug=0 -p frob-conformance
)

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] registry_n38_cx.sh (N38-CX)\n'
  printf '[dry-run] step 1: FROB_TEST_SEED=0 %s --test catalogue_gauntlet\n' "${CARGO_CONF[*]}"
  printf '[dry-run] step 2: FROB_TEST_SEED=0 FROB_SEED_ROOT=<scratch> %s --test seed_controls -- --ignored seed (x2 idempotence) + seed_join + KA-836..KA-849 reuse check\n' "${CARGO_CONF[*]}"
  printf '[dry-run] step 3: FROB_TEST_SEED=0 %s --test catalogue_gauntlet -- --ignored --exact --nocapture gauntlet_cx_e2e_check\n' "${CARGO_CONF[*]}"
  printf '[dry-run] step 4: plants drop-plant, unknown-gate, digit-changed, second-control (GATE-GAUNT-01, GATE-FID-09, GATE-GAUNT-11)\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"
mkdir -p "${CARGO_DIR}"

_run_gauntlet_plant() {
  local plant="$1"
  local gate="$2"
  local tree="${E2E_WORK_DIR}/scratch_${plant}"
  _make_gauntlet_scratch_tree "${E2E_REPO_ROOT}" "${tree}"
  _apply_gauntlet_plant "${tree}" "${plant}"

  e2e_step "plant_${plant}" "Verify planted registry defect rejected: ${plant} (scratch=${tree})"
  _in_workspace e2e_expect_caught "${plant}" --gate "${gate}" -- \
    env FROB_TEST_SEED="${E2E_SEED}" FROB_GAUNTLET_CX_ROOT="${tree}" \
    "${CARGO_CONF[@]}" --test catalogue_gauntlet -- --ignored --exact --nocapture gauntlet_cx_e2e_check
}

# ---------------------------------------------------------------------------
# Planted-defect verification mode (`--verify-plants`): run only the requested
# plant arm early and assert clean pass (which must fail non-zero).
# ---------------------------------------------------------------------------
if [ -n "${E2E_PLANT_FAILURE:-}" ]; then
  if e2e_plant "drop-plant"; then
    _run_gauntlet_plant "drop-plant" "GATE-GAUNT-01"
    e2e_assert_eq "drop-plant:plant_active" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-01"
    exit 0
  fi
  if e2e_plant "unknown-gate"; then
    _run_gauntlet_plant "unknown-gate" "GATE-GAUNT-11"
    e2e_assert_eq "unknown-gate:plant_active" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-11"
    exit 0
  fi
  if e2e_plant "digit-changed"; then
    _run_gauntlet_plant "digit-changed" "GATE-FID-09"
    e2e_assert_eq "digit-changed:plant_active" "${E2E_LAST_EXIT}" "0" --gate "GATE-FID-09"
    exit 0
  fi
  if e2e_plant "second-control"; then
    _run_gauntlet_plant "second-control" "GATE-FID-09"
    e2e_assert_eq "second-control:plant_active" "${E2E_LAST_EXIT}" "0" --gate "GATE-FID-09"
    exit 0
  fi
fi

# ---------------------------------------------------------------------------
# Step 1: Run catalogue_gauntlet unit test suite
# ---------------------------------------------------------------------------
e2e_step "catalogue_gauntlet" "Run all N38-CX unit tests (cx_385..cx_398, cx_399_boundary_rejected, cx_400_safe_side_flagged, seeding, reuse, widths, radii, counts)"
_in_workspace e2e_cmd --name catalogue_gauntlet -- \
  env FROB_TEST_SEED="${E2E_SEED}" \
  "${CARGO_CONF[@]}" --test catalogue_gauntlet -- --nocapture
e2e_assert_eq "catalogue_gauntlet_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-01"

# ---------------------------------------------------------------------------
# Step 2: Re-run seeding tool twice + PO-GAUNT-03 join on a scratch copy
# ---------------------------------------------------------------------------
e2e_step "scratch_seed_and_join" "Run seed_controls twice (digest no-op), seed_join, and verify KA-836..KA-849 control reuse on scratch"
_seed_tree="${E2E_WORK_DIR}/scratch_seed"
_make_gauntlet_scratch_tree "${E2E_REPO_ROOT}" "${_seed_tree}"
_cx_digest_before="$(_file_digest "${_seed_tree}/crates/frob-conformance/registry/counterexamples.toml")"

_in_workspace e2e_cmd --name seed_pass_1 -- \
  env FROB_TEST_SEED="${E2E_SEED}" FROB_SEED_ROOT="${_seed_tree}" \
  "${CARGO_CONF[@]}" --test seed_controls -- --ignored --exact --nocapture seed
e2e_assert_eq "seed_pass_1_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-01"

_ctrl_digest_1="$(_file_digest "${_seed_tree}/crates/frob-conformance/registry/controls.toml")"
_map_digest_1="$(_file_digest "${_seed_tree}/crates/frob-conformance/registry/seed_map.toml")"
_ka_digest_1="$(_file_digest "${_seed_tree}/crates/frob-conformance/registry/known_answers.toml")"

_in_workspace e2e_cmd --name seed_pass_2 -- \
  env FROB_TEST_SEED="${E2E_SEED}" FROB_SEED_ROOT="${_seed_tree}" \
  "${CARGO_CONF[@]}" --test seed_controls -- --ignored --exact --nocapture seed
e2e_assert_eq "seed_pass_2_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-01"

_ctrl_digest_2="$(_file_digest "${_seed_tree}/crates/frob-conformance/registry/controls.toml")"
_map_digest_2="$(_file_digest "${_seed_tree}/crates/frob-conformance/registry/seed_map.toml")"
_ka_digest_2="$(_file_digest "${_seed_tree}/crates/frob-conformance/registry/known_answers.toml")"
_cx_digest_after="$(_file_digest "${_seed_tree}/crates/frob-conformance/registry/counterexamples.toml")"

e2e_assert_eq "seed_idempotent_controls_digest" "${_ctrl_digest_2}" "${_ctrl_digest_1}" --gate "GATE-GAUNT-01"
e2e_assert_eq "seed_idempotent_seed_map_digest" "${_map_digest_2}" "${_map_digest_1}" --gate "GATE-GAUNT-01"
e2e_assert_eq "seed_idempotent_known_answers_digest" "${_ka_digest_2}" "${_ka_digest_1}" --gate "GATE-GAUNT-01"
e2e_assert_eq "seed_catalogue_digest_unchanged" "${_cx_digest_after}" "${_cx_digest_before}" --gate "GATE-GAUNT-01"

_in_workspace e2e_cmd --name seed_join -- \
  env FROB_TEST_SEED="${E2E_SEED}" FROB_SEED_ROOT="${_seed_tree}" \
  "${CARGO_CONF[@]}" --test seed_join -- --nocapture
e2e_assert_eq "seed_join_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-01"

_reuse_res="$(_verify_ka_reuse_in_scratch "${_seed_tree}")"
e2e_assert_eq "ka_836_849_reuse_cx_controls" "${_reuse_res}" "OK 14" --gate "GATE-FID-09"

# ---------------------------------------------------------------------------
# Step 3: Live Gauntlet CX metrics (entries, seeded, reused, obligations, gates)
# ---------------------------------------------------------------------------
e2e_step "gauntlet_cx_live_metrics" "Verify 16 entries, 16 seeded controls, 14 reused across KA-836..KA-849, 2 FACT obligations"
_in_workspace e2e_cmd --name gauntlet_cx_e2e_check -- \
  env FROB_TEST_SEED="${E2E_SEED}" \
  "${CARGO_CONF[@]}" --test catalogue_gauntlet -- --ignored --exact --nocapture gauntlet_cx_e2e_check
e2e_assert_eq "gauntlet_cx_e2e_check_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-11"

_summary_line="$(_parse_gauntlet_summary "${E2E_LAST_STDOUT}")"
_st=""
_entries=0
_seeded=0
_reused=0
_obligations=0
_gates_cov=0
read -r _st _entries _seeded _reused _obligations _gates_cov <<EOF
${_summary_line}
EOF
e2e_assert_eq "gauntlet_summary_parsed" "${_st}" "OK" --gate "GATE-GAUNT-01"
e2e_metric "gauntlet_cx_entries" "${_entries}" "entries" "==" "16" --gate "GATE-GAUNT-01"
e2e_metric "gauntlet_cx_controls_seeded" "${_seeded}" "controls" "==" "16" --gate "GATE-GAUNT-01"
e2e_metric "gauntlet_cx_controls_reused" "${_reused}" "controls" "==" "14" --gate "GATE-FID-09"
e2e_metric "gauntlet_cx_obligations" "${_obligations}" "obligations" "==" "2" --gate "GATE-GAUNT-11"
e2e_metric "gauntlet_cx_gates_covered" "${_gates_cov}" "gates" "==" "3" --gate "GATE-GAUNT-01"

_gates_tsv="${E2E_WORK_DIR}/gauntlet_gates.tsv"
_extract_gauntlet_gates "${E2E_LAST_STDOUT}" > "${_gates_tsv}"
_gate_rows=0
while IFS=$'\t' read -r _gid _gcnt; do
  [ -n "${_gid}" ] || continue
  _gate_rows=$((_gate_rows + 1))
  e2e_metric "controls_${_gid}" "${_gcnt}" "controls" ">=" "1" --gate "${_gid}"
done < "${_gates_tsv}"
e2e_assert_eq "gauntlet_gate_metric_rows" "${_gate_rows}" "3" --gate "GATE-GAUNT-01"

# ---------------------------------------------------------------------------
# Step 4: Planted registry defects on isolated scratch copies
# ---------------------------------------------------------------------------
_run_gauntlet_plant "drop-plant" "GATE-GAUNT-01"
_nz=0
if [ "${E2E_LAST_EXIT}" -ne 0 ]; then _nz=1; fi
e2e_assert_eq "plant_drop_plant_rejected" "${_nz}" "1" --gate "GATE-GAUNT-01"

_run_gauntlet_plant "unknown-gate" "GATE-GAUNT-11"
_nz=0
if [ "${E2E_LAST_EXIT}" -ne 0 ]; then _nz=1; fi
e2e_assert_eq "plant_unknown_gate_rejected" "${_nz}" "1" --gate "GATE-GAUNT-11"

_run_gauntlet_plant "digit-changed" "GATE-FID-09"
_nz=0
if [ "${E2E_LAST_EXIT}" -ne 0 ]; then _nz=1; fi
e2e_assert_eq "plant_digit_changed_rejected" "${_nz}" "1" --gate "GATE-FID-09"

_run_gauntlet_plant "second-control" "GATE-FID-09"
_nz=0
if [ "${E2E_LAST_EXIT}" -ne 0 ]; then _nz=1; fi
e2e_assert_eq "plant_second_control_rejected" "${_nz}" "1" --gate "GATE-FID-09"

# ---------------------------------------------------------------------------
# Step 5: Emit D0 evidence artifact naming GATE-GAUNT-01, GATE-FID-09, GATE-GAUNT-11
# ---------------------------------------------------------------------------
e2e_step "evidence_block" "Emit D0 evidence block for N38-CX (GATE-GAUNT-01, GATE-FID-09, GATE-GAUNT-11)"
_ev_file="${E2E_ARTIFACTS_DIR}/evidence.json"
printf '{"claim":"known-answer","class":"Tested","determinism":"D0","seed":%s,"gates":["GATE-GAUNT-01","GATE-FID-09","GATE-GAUNT-11"],"entries":16,"controls_seeded":%s,"controls_reused":%s,"obligations":%s,"catalogue_sha256_before":"%s","catalogue_sha256_after":"%s","controls_sha256_pass1":"%s","controls_sha256_pass2":"%s"}\n' \
  "${E2E_SEED}" "${_seeded}" "${_reused}" "${_obligations}" \
  "${_cx_digest_before}" "${_cx_digest_after}" "${_ctrl_digest_1}" "${_ctrl_digest_2}" > "${_ev_file}"
e2e_cmd --name emit_evidence_json -- cat "${_ev_file}"
e2e_assert_json "evidence_claim" "/claim" "known-answer" --gate "GATE-GAUNT-01"
e2e_assert_json "evidence_class" "/class" "Tested" --gate "GATE-GAUNT-01"
e2e_assert_json "evidence_determinism" "/determinism" "D0" --gate "GATE-GAUNT-01"
e2e_assert_json "evidence_entries" "/entries" "16" --gate "GATE-FID-09"
e2e_assert_json "evidence_reused" "/controls_reused" "14" --gate "GATE-GAUNT-11"
