#!/usr/bin/env bash
# e2e: bead=N38b-09 milestone=M0 labels=gauntlet,gate,exit gates=GATE-GAUNT-01 seed=0 timeout_s=3300 needs=cpu plants=detach-control,noop-control
#
# All-controls measurement for GATE-GAUNT-01 at any milestone exit M0..M8
# (N38b-09, §38.15, §38.11, §38.14, §40.1, §43.2, §47.1):
#
# Usage:
#   scripts/e2e/gauntlet_controls.sh [M0..M8] [--dry-run] [--max-groups N] [--checkpoint PATH]
#
# Steps:
#   1. list             Select every pass gate and every gate with a part due <= <milestone>;
#                       emit gates_selected, gates_with_zero_controls, pass_gates_with_zero_controls.
#   2. structural       Run `registry_check` (expect exit 0: no pass gate without controls, no
#                       dangling or one-way links).
#   3. run-all-controls Group selected gates by crate and tier target; execute each bound gate via
#                       `e2e_tier <tier> <gate> --mutations` with `FROB_MILESTONE=<milestone>`
#                       (never passing milestone as a second word after `--`). Supports crate-group
#                       checkpoint/resume so runs exceeding the E0 envelope resume cleanly and
#                       interrupted runs print reduced coverage `k/n`, never rounded up.
#   4. matrix           Build `target/gauntlet/controls/<milestone>.json` from step-3 receipts and
#                       emit per-pair outcome metrics + triple `(caught, total, pass_without)`.
#   5. suspects         Run `FROB_MILESTONE=<milestone> cargo test -p frob-conformance --test control_review`
#                       (milestone via env var only) and assert `suspects_undisposed == 0`.
#   6. plants           In isolated scratch copies:
#                       (a) `detach-control`: detach the only control of one passing gate -> step 2
#                           fails with `no-control`.
#                       (b) `noop-control`: replace a control mutation with a no-op -> pair reads
#                           `missed` and triple falls below threshold.
#   7. gate-entry       Finalize matrix with observed suspect + plant statuses and run
#                       `e2e_tier g1_known_answers GATE-GAUNT-01 --mutations` so the receipt carries
#                       `GATE-GAUNT-01` and both of its own controls (`NC-0001`, `NC-0543`) caught.
#   8. end              Print triple, missed pairs, not-yet-due pairs, obligations, coverage, and
#                       step-7 receipt BLAKE3 hash; emit evidence JSON block.
#
# Never invokes record_gate or writes registries/gates.toml (STD-E2E self-recording rule).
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

_validate_milestone() {
  case "$1" in
    M0|M1|M2|M3|M4|M5|M6|M7|M8) return 0 ;;
    *) return 1 ;;
  esac
}

_make_registry_scratch_tree() {
  local repo="$1"
  local dst="$2"
  mkdir -p "${dst}/registries" "${dst}/crates/frob-conformance/registry"
  local f
  for f in \
    franken-stack.lock \
    Cargo.toml \
    registries/gates.toml \
    crates/frob-conformance/registry/controls.toml \
    crates/frob-conformance/registry/control_history.ndjson \
    crates/frob-conformance/registry/control_reviews.toml; do
    if [ -f "${repo}/${f}" ]; then
      mkdir -p "$(dirname "${dst}/${f}")"
      cp "${repo}/${f}" "${dst}/${f}"
    fi
  done
  if [ -d "${repo}/fixtures" ] && [ ! -e "${dst}/fixtures" ]; then
    ln -s "${repo}/fixtures" "${dst}/fixtures"
  fi
  local crate_toml rel_crate planted_src rel_planted
  for crate_toml in "${repo}"/crates/*/Cargo.toml; do
    [ -f "${crate_toml}" ] || continue
    rel_crate="${crate_toml#"${repo}"/}"
    mkdir -p "$(dirname "${dst}/${rel_crate}")"
    cp "${crate_toml}" "${dst}/${rel_crate}"
    planted_src="${crate_toml%/*}/src/planted.rs"
    if [ -f "${planted_src}" ]; then
      rel_planted="${planted_src#"${repo}"/}"
      mkdir -p "$(dirname "${dst}/${rel_planted}")"
      cp "${planted_src}" "${dst}/${rel_planted}"
    fi
  done
  local _fx_dir
  for _fx_dir in crates/frob-conformance/fixtures crates/frob-conformance/tests/fixtures; do
    if [ -d "${repo}/${_fx_dir}" ] && [ ! -e "${dst}/${_fx_dir}" ]; then
      mkdir -p "$(dirname "${dst}/${_fx_dir}")"
      ln -s "${repo}/${_fx_dir}" "${dst}/${_fx_dir}"
    fi
  done
}

# Plant 6(a): detach the only control of one passing gate in a scratch copy of gates.toml.
_apply_detach_control_plant() {
  local tree="$1"
  local milestone="${2:-M0}"
  # Bash 5.1+ writes small here-documents into a pipe before exec. Darwin
  # can reduce pipe capacity below this program's size under load. Use Bash's
  # file-backed here-document handling for this function only.
  if [[ "$OSTYPE" == darwin* ]] && (( BASH_VERSINFO[0] >= 5 )); then
    local BASH_COMPAT=5.0
  fi
  python3 -B - "${tree}/registries/gates.toml" "${milestone}" <<'PY'
import pathlib, re, sys

gates_path = pathlib.Path(sys.argv[1])
milestone = sys.argv[2]
text = gates_path.read_text(encoding="utf-8")

# Find the first [[gate]] block that has a non-empty controls list and a status = "pass" part;
# if no pass gate exists yet (e.g. M0 pre-exit), promote GATE-GAUNT-01 in the scratch copy to
# status = "pass" and detach its controls list so step 2 (registry_check) must reject with no-control.
blocks = re.split(r"(?m)(?=^\[\[gate\]\]\s*$)", text)
patched = False
for i, blk in enumerate(blocks):
    if not blk.startswith("[[gate]]"):
        continue
    if 'status = "pass"' in blk and re.search(r'(?m)^controls\s*=\s*\[[^\]]+\]', blk):
        blocks[i] = re.sub(r'(?m)^controls\s*=\s*\[[^\]]*\]', 'controls = []', blk, count=1)
        patched = True
        break

if not patched:
    for i, blk in enumerate(blocks):
        if 'id = "GATE-GAUNT-01"' in blk:
            blk = re.sub(r'(?m)^controls\s*=\s*\[[^\]]*\]', 'controls = []', blk, count=1)
            if 'status = "not-run"' in blk:
                blk = blk.replace('status = "not-run"', 'status = "pass"', 1)
                blk = blk.replace('measured = ""', 'measured = "planted-detached"', 1)
                blk = blk.replace(
                    'recorded = { date = "", session = "", implemented_by = "" }',
                    'recorded = { date = "2026-11-25", session = "plant-detach-control", implemented_by = "" }',
                    1,
                )
            else:
                blk += (
                    f'\n[[gate.part]]\n'
                    f'milestone = "{milestone}"\n'
                    f'status = "pass"\n'
                    f'measured = "planted-detached"\n'
                    f'evidence = []\n'
                    f'recorded = {{ date = "2026-11-25", session = "plant-detach-control", implemented_by = "" }}\n'
                )
            blocks[i] = blk
            patched = True
            break

if not patched:
    raise SystemExit("failed to plant detach-control in scratch gates.toml")

gates_path.write_text("".join(blocks), encoding="utf-8")
PY
}

_parse_kv_stdout() {
  local file="$1"
  local key="$2"
  python3 -B - "${file}" "${key}" <<'PY'
import pathlib, sys
txt = pathlib.Path(sys.argv[1]).read_text(encoding="utf-8", errors="replace")
prefix = sys.argv[2] + "="
for line in txt.splitlines():
    s = line.strip()
    if s.startswith(prefix):
        print(s[len(prefix):])
        sys.exit(0)
print("")
PY
}

_parse_suspects_undisposed() {
  local file="$1" milestone="$2"
  python3 -B -c '
import pathlib, re, sys
txt = pathlib.Path(sys.argv[1]).read_text(encoding="utf-8", errors="replace")
# With a single libtest thread the first line follows "test <name> ... ".
reports = re.findall(
    r"\bcontrol_review milestone=(M[0-8]) due_gates=\d+ due_controls=\d+ "
    r"suspects=\d+ undisposed=([0-9]+)$", txt, re.MULTILINE
)
if len(reports) != 1 or reports[0][0] != sys.argv[2]:
    sys.exit(f"expected one control_review report for {sys.argv[2]} in {sys.argv[1]}")
print(reports[0][1])
' "${file}" "${milestone}"
}

_extract_receipt_hash() {
  local receipt_path="$1"
  local base
  base="$(basename "${receipt_path}")"
  printf '%s\n' "${base%.json}"
}

_matrix_measurement() {
  # An empty libtest selection can exit zero. Only the builder can supply the
  # triple and its actual (possibly interrupted) coverage.
  awk -F '\t' -v ratio="$2" '
    $1 == "TRIPLE" {
      if (++triples != 1 || NF != 4 || $2 !~ /^[0-9]+$/ || $3 !~ /^[0-9]+$/ || $4 !~ /^[0-9]+$/) exit 1
      measured = $2 " " $3 " " $4
    }
    $1 == "COVERAGE" {
      if (++reports != 1 || NF != 2 || $2 != ratio) exit 1
      coverage = $2
    }
    END {
      if (triples != 1 || reports != 1 || !length(measured) || !length(coverage)) exit 1
      print measured, coverage
    }' "$1"
}

# A DONE row is only meaningful for the same selection and execution plan.
_checkpoint_open() {
  # Pass the program as an argument. On a busy Mac, Bash 5 can block writing
  # a here-document into a small pipe before it starts the Python reader.
  python3 -B -c '
import hashlib, pathlib, sys
path, milestone, seed, total, group_path, plan_path = sys.argv[1:]
groups = pathlib.Path(group_path).read_bytes()
names = set(groups.decode().splitlines())
if not names or "" in names or len(names) != int(total):
    sys.exit(f"invalid group selection: expected {total} groups, got {len(names)}")
digest = hashlib.sha256(groups + b"\0" + pathlib.Path(plan_path).read_bytes()).hexdigest()
header = f"RUN\t{milestone}\t{seed}\t{digest}\n"
with open(path, "a+", encoding="utf-8") as checkpoint:
    checkpoint.seek(0)
    first = checkpoint.readline()
    if not first:
        checkpoint.write(header)
    elif first != header:
        sys.exit(f"{path}: checkpoint milestone, seed or group plan mismatch; use a new checkpoint")
    else:
        for row in checkpoint:
            kind, _, value = row.rstrip("\n").partition("\t")
            if not row.endswith("\n") or not (
                (kind == "DONE" and value in names) or (kind == "RECEIPT" and value)
            ):
                sys.exit(f"{path}: incomplete or unknown checkpoint record {row!r}")
' "$@"
}

_checkpoint_has_group() {
  local cp_file="$1"
  local group="$2"
  [ -f "${cp_file}" ] || return 1
  grep -Fx "DONE	${group}" "${cp_file}" >/dev/null 2>&1
}

_checkpoint_record_group() {
  local cp_file="$1"
  local group="$2"
  printf 'DONE\t%s\n' "${group}" >> "${cp_file}"
}

_checkpoint_record_receipt() {
  local cp_file="$1"
  local rpath="$2"
  printf 'RECEIPT\t%s\n' "${rpath}" >> "${cp_file}"
}

_checkpoint_count_done() {
  local cp_file="$1"
  if [ ! -f "${cp_file}" ]; then
    printf '0\n'
    return 0
  fi
  awk -F '\t' '$1 == "DONE" { seen[$2] = 1 } END { n = 0; for (k in seen) n++; print n }' "${cp_file}"
}

_checkpoint_extract_receipts() {
  local cp_file="$1"
  local out_file="$2"
  : > "${out_file}"
  if [ -f "${cp_file}" ]; then
    awk -F '\t' '$1 == "RECEIPT" && $2 != "" && !seen[$2]++ { print $2 }' "${cp_file}" > "${out_file}"
  fi
}

_host_identities() {
  local repo="$1"
  python3 -B -c '
import hashlib, os, pathlib, platform, subprocess, sys

repo = pathlib.Path(sys.argv[1])
try:
    commit = subprocess.check_output(
        ["git", "--no-optional-locks", "-C", str(repo), "rev-parse", "HEAD"],
        stderr=subprocess.DEVNULL,
        text=True,
    ).strip()
except Exception:
    commit = "0" * 40

toolchain = "unknown"
tc = repo / "rust-toolchain.toml"
if tc.is_file():
    for line in tc.read_text(encoding="utf-8", errors="replace").splitlines():
        if "channel" in line and "=" in line:
            toolchain = line.split("=", 1)[1].strip().strip("\"").strip("\x27")
            break

fp_raw = f"frob.host.fp/1|os={platform.system().lower()}|arch={platform.machine().lower()}|cpus={os.cpu_count() or 1}"
fp = hashlib.sha256(fp_raw.encode("utf-8")).hexdigest()
print(f"{commit}\t{toolchain}\t{fp}")
' "${repo}"
}

if [ "${BASH_SOURCE[0]}" != "$0" ]; then
  return 0
fi

# ---------------------------------------------------------------------------
# Parse CLI arguments: [<milestone>] [--milestone <M>] [--dry-run]
#                      [--max-groups <N>] [--checkpoint <path>]
# ---------------------------------------------------------------------------
MILESTONE="${FROB_MILESTONE:-M0}"
MAX_GROUPS="${FROB_CONTROL_MATRIX_MAX_GROUPS:-}"
CHECKPOINT_OVERRIDE="${FROB_CONTROL_MATRIX_CHECKPOINT:-}"
INIT_ARGS=()

while [ "$#" -gt 0 ]; do
  case "$1" in
    --dry-run)
      export E2E_DRY_RUN=1
      shift
      ;;
    --milestone)
      [ "$#" -ge 2 ] || { printf 'gauntlet_controls.sh: --milestone requires M0..M8\n' >&2; exit 2; }
      MILESTONE="$2"
      shift 2
      ;;
    --max-groups)
      [ "$#" -ge 2 ] || { printf 'gauntlet_controls.sh: --max-groups requires a positive integer\n' >&2; exit 2; }
      MAX_GROUPS="$2"
      shift 2
      ;;
    --checkpoint)
      [ "$#" -ge 2 ] || { printf 'gauntlet_controls.sh: --checkpoint requires a path\n' >&2; exit 2; }
      CHECKPOINT_OVERRIDE="$2"
      shift 2
      ;;
    M0|M1|M2|M3|M4|M5|M6|M7|M8)
      MILESTONE="$1"
      shift
      ;;
    --*)
      INIT_ARGS=("${INIT_ARGS[@]}" "$1")
      shift
      ;;
    *)
      printf "gauntlet_controls.sh: invalid milestone or argument '%s' (expected M0..M8)\n" "$1" >&2
      exit 2
      ;;
  esac
done

if ! _validate_milestone "${MILESTONE}"; then
  printf "gauntlet_controls.sh: invalid milestone '%s' (expected M0..M8)\n" "${MILESTONE}" >&2
  exit 2
fi

if [ -n "${MAX_GROUPS}" ]; then
  case "${MAX_GROUPS}" in
    ''|*[!0-9]*|0)
      printf "gauntlet_controls.sh: --max-groups must be a positive integer, got '%s'\n" "${MAX_GROUPS}" >&2
      exit 2
      ;;
  esac
fi

export FROB_MILESTONE="${MILESTONE}"

e2e_init "gauntlet_controls" "N38b-09" ${INIT_ARGS[@]+"${INIT_ARGS[@]}"}
e2e_gate "GATE-GAUNT-01"
export FROB_TEST_SEED="${E2E_SEED}"

CARGO_CONF=(cargo test --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" --offline -j 1 --config profile.dev.debug=0 --config profile.test.debug=0 -p frob-conformance)
# Match the entries that e2e_tier --mutations actually links in step 3.
SELECT_GATES=("${CARGO_CONF[@]}" --features gauntlet-mutations --test control_matrix -- --ignored --exact --nocapture e2e_select_gates)

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] milestone=%s seed=%s gate=GATE-GAUNT-01\n' "${MILESTONE}" "${E2E_SEED}"
  printf '[dry-run] step 1 (list): FROB_MILESTONE=%s %s\n' "${MILESTONE}" "${SELECT_GATES[*]}"
  printf '[dry-run] step 2 (structural): %s --test registry_check\n' "${CARGO_CONF[*]}"
  printf '[dry-run] step 3 (run-all-controls): FROB_TEST_SEED=%s FROB_MILESTONE=%s e2e_tier <tier> <gate> --mutations (grouped by crate with checkpoint/resume)\n' "${E2E_SEED}" "${MILESTONE}"
  printf '[dry-run] step 4 (matrix): write target/gauntlet/controls/%s.json and emit pair/triple metrics\n' "${MILESTONE}"
  printf '[dry-run] step 5 (suspects): FROB_MILESTONE=%s %s --test control_review\n' "${MILESTONE}" "${CARGO_CONF[*]}"
  printf '[dry-run] step 6 (plants): detach-control, noop-control (in isolated scratch copies)\n'
  printf '[dry-run] step 7 (gate-entry): FROB_TEST_SEED=%s FROB_MILESTONE=%s FROB_CONTROL_MATRIX_REQUIRE=1 e2e_tier g1_known_answers GATE-GAUNT-01 --mutations\n' "${E2E_SEED}" "${MILESTONE}"
  printf '[dry-run] step 8 (end): print triple, missed, not-yet-due, obligations, step-7 receipt hash, and evidence block\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$(frob_target_dir gauntlet-controls)}"

export FROB_GAUNTLET_RECEIPTS_DIR="${FROB_GAUNTLET_RECEIPTS_DIR:-${E2E_REPO_ROOT}/target/gauntlet/receipts}"
mkdir -p "${FROB_GAUNTLET_RECEIPTS_DIR}" "${E2E_REPO_ROOT}/target/gauntlet/controls"

CHECKPOINT_FILE="${CHECKPOINT_OVERRIDE:-${E2E_WORK_DIR}/checkpoint_${MILESTONE}.tsv}"
MATRIX_PATH="${E2E_REPO_ROOT}/target/gauntlet/controls/${MILESTONE}.json"

# ---------------------------------------------------------------------------
# Step 1: list — select pass gates and gates with a part due <= <milestone>
# ---------------------------------------------------------------------------
e2e_step "list" "Select pass gates and gates with a part due <= ${MILESTONE}"
_in_workspace e2e_cmd --name "select_gates" -- \
  env FROB_TEST_SEED="${E2E_SEED}" FROB_MILESTONE="${MILESTONE}" "${SELECT_GATES[@]}"
e2e_assert_eq "select_gates_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-01"

_select_out="${E2E_WORK_DIR}/select_gates.out"
cp "${E2E_LAST_STDOUT}" "${_select_out}"

_gates_selected="$(_parse_kv_stdout "${_select_out}" "GATES_SELECTED")"
_gates_zero="$(_parse_kv_stdout "${_select_out}" "GATES_ZERO_CONTROLS")"
_pass_zero="$(_parse_kv_stdout "${_select_out}" "PASS_GATES_ZERO_CONTROLS")"
_groups_total="$(_parse_kv_stdout "${_select_out}" "GROUPS_TOTAL")"
_gates_selected="${_gates_selected:-0}"
_gates_zero="${_gates_zero:-0}"
_pass_zero="${_pass_zero:-0}"
_groups_total="${_groups_total:-0}"

e2e_metric "gates_selected" "${_gates_selected}" "gates" ">=" "1" --gate "GATE-GAUNT-01"
e2e_metric "gates_with_zero_controls" "${_gates_zero}" "gates" ">=" "0" --gate "GATE-GAUNT-01"
e2e_metric "pass_gates_with_zero_controls" "${_pass_zero}" "gates" "==" "0" --gate "GATE-GAUNT-01"

# ---------------------------------------------------------------------------
# Step 2: structural — registry_check (no pass row without control; no bad links)
# ---------------------------------------------------------------------------
e2e_step "structural" "Verify registry_check: every pass gate has controls and bidirectional links"
_in_workspace e2e_cmd --name "registry_check" -- \
  env FROB_TEST_SEED="${E2E_SEED}" FROB_MILESTONE="${MILESTONE}" \
  "${CARGO_CONF[@]}" --test registry_check -- --nocapture
e2e_assert_eq "structural_registry_check_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-01"

# ---------------------------------------------------------------------------
# Step 3: run-all-controls — grouped by crate & tier target with checkpoint/resume
# ---------------------------------------------------------------------------
e2e_step "run-all-controls" "Run all due controls grouped by crate and tier target for ${MILESTONE}"

_groups_list="${E2E_WORK_DIR}/groups.txt"
_plan_tsv="${E2E_WORK_DIR}/plan.tsv"
awk -F '\t' '$1 == "GROUP" { print $2 }' "${_select_out}" > "${_groups_list}"
awk -F '\t' '$1 == "PLAN" { print $2 "\t" $3 "\t" $4 "\t" $5 "\t" $6 }' "${_select_out}" > "${_plan_tsv}"
_checkpoint_open "${CHECKPOINT_FILE}" "${MILESTONE}" "${E2E_SEED}" "${_groups_total}" "${_groups_list}" "${_plan_tsv}" ||
  _e2e_harness_error "cannot resume ${CHECKPOINT_FILE} for ${MILESTONE} seed=${E2E_SEED}"

_groups_run_this_inv=0
_interrupted=0
while IFS= read -r _grp; do
  [ -n "${_grp}" ] || continue
  if _checkpoint_has_group "${CHECKPOINT_FILE}" "${_grp}"; then
    continue
  fi
  if [ -n "${MAX_GROUPS}" ] && [ "${_groups_run_this_inv}" -ge "${MAX_GROUPS}" ]; then
    _interrupted=1
    break
  fi
  _group_receipts=()
  while IFS=$'\t' read -r _p_grp _p_tier _p_gate _p_pass _p_bound; do
    [ "${_p_grp}" = "${_grp}" ] || continue
    if [ "${_p_bound}" != "1" ] && [ "${_p_pass}" != "1" ]; then
      continue
    fi
    E2E_LAST_RECEIPT=""
    if [ "${_p_pass}" = "1" ]; then
      # Passing gates must exit 0 cleanly and emit a valid canonical receipt.
      FROB_MILESTONE="${MILESTONE}" _in_workspace e2e_tier "${_p_tier}" "${_p_gate}" --mutations
    else
      # Non-pass gates (e.g. GATE-GAUNT-02 with unbound non-host KA sites) may exit 101
      # from their own capability entries while still executing and catching every
      # negative control; Step 4 enforces the strict (caught == total, pass_without == 0)
      # matrix threshold across every step-3 receipt.
      FROB_MILESTONE="${MILESTONE}" _in_workspace e2e_tier "${_p_tier}" "${_p_gate}" --mutations --expect-exit "0,101"
    fi
    if [ -z "${E2E_LAST_RECEIPT:-}" ]; then
      _e2e_harness_error "missing receipt for ${_p_tier} ${_p_gate}; group ${_grp} not complete"
    fi
    _group_receipts+=("${E2E_LAST_RECEIPT}")
  done < "${_plan_tsv}"
  for _receipt in ${_group_receipts[@]+"${_group_receipts[@]}"}; do
    _checkpoint_record_receipt "${CHECKPOINT_FILE}" "${_receipt}"
  done
  _checkpoint_record_group "${CHECKPOINT_FILE}" "${_grp}"
  _groups_run_this_inv=$((_groups_run_this_inv + 1))
done < "${_groups_list}"

_groups_completed="$(_checkpoint_count_done "${CHECKPOINT_FILE}")"
_receipts_list="${E2E_WORK_DIR}/step3_receipts.txt"
_checkpoint_extract_receipts "${CHECKPOINT_FILE}" "${_receipts_list}"

# ---------------------------------------------------------------------------
# Step 4: matrix — build control x gate matrix & emit pair/triple metrics
# ---------------------------------------------------------------------------
e2e_step "matrix" "Build control x gate matrix and check triple for ${MILESTONE}"
_in_workspace e2e_cmd --name "build_matrix_step4" -- \
  env FROB_TEST_SEED="${E2E_SEED}" \
      FROB_MILESTONE="${MILESTONE}" \
      FROB_MATRIX_RECEIPTS_FILE="${_receipts_list}" \
      FROB_MATRIX_GROUPS_COMPLETED="${_groups_completed}" \
      FROB_MATRIX_GROUPS_TOTAL="${_groups_total}" \
      FROB_MATRIX_SUSPECTS_UNDISPOSED="0" \
      FROB_MATRIX_PLANT_DETACH="pending" \
      FROB_MATRIX_PLANT_NOOP="pending" \
      FROB_MATRIX_OUT="${MATRIX_PATH}" \
      FROB_MATRIX_ALLOW_FAIL="1" \
  "${CARGO_CONF[@]}" --test control_matrix -- --ignored --exact --nocapture e2e_build_matrix
e2e_assert_eq "build_matrix_step4_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-01"

_matrix_step4_out="${E2E_WORK_DIR}/matrix_step4.out"
sed 's/^test e2e_build_matrix \.\.\. //' "${E2E_LAST_STDOUT}" > "${_matrix_step4_out}"
_measurement="$(_matrix_measurement "${_matrix_step4_out}" "${_groups_completed}/${_groups_total}")" ||
  _e2e_harness_error "missing or inconsistent matrix measurements in ${_matrix_step4_out}"
read -r _pairs_caught _pairs_total _pass_without _coverage_ratio <<EOF
${_measurement}
EOF
_obligations_count="$(awk -F '\t' '$1 == "OBLIGATION" { n++ } END { print n + 0 }' "${_matrix_step4_out}")"
_nyd_count="$(awk -F '\t' '$1 == "NOT_YET_DUE" { n++ } END { print n + 0 }' "${_matrix_step4_out}")"
_first_missed="$(awk -F '\t' '$1 == "PAIR" && ($4 == "missed" || $4 == "stale") { print $2 ":" $3 ":" $4; exit }' "${_matrix_step4_out}")"

# Emit one metric event per (control, gate) pair with outcome value (1=caught, 0=missed/stale).
while IFS=$'\t' read -r _tag _cid _gid _out; do
  [ "${_tag}" = "PAIR" ] || continue
  _val=0
  if [ "${_out}" = "caught" ]; then
    _val=1
  fi
  e2e_metric "pair_${_cid}_${_gid}" "${_val}" "${_out}" "==" "1" --gate "GATE-GAUNT-01"
done < "${_matrix_step4_out}"

e2e_metric "pairs_caught" "${_pairs_caught}" "pairs" "==" "${_pairs_total}" --gate "GATE-GAUNT-01"
e2e_metric "pairs_total" "${_pairs_total}" "pairs" ">=" "0" --gate "GATE-GAUNT-01"
e2e_metric "pass_rows_without_caught_control" "${_pass_without}" "gates" "==" "0" --gate "GATE-GAUNT-01"
e2e_metric "obligations" "${_obligations_count}" "controls" ">=" "0" --gate "GATE-GAUNT-01"

if [ "${_interrupted}" = "1" ] || [ "${_groups_completed}" -lt "${_groups_total}" ]; then
  printf 'interrupted run: pairs_total=%s coverage: %s (resumable from %s)\n' \
    "${_pairs_total}" "${_coverage_ratio}" "${CHECKPOINT_FILE}"
  e2e_assert_eq "coverage_complete" "${_coverage_ratio}" "${_groups_total}/${_groups_total}" --gate "GATE-GAUNT-01"
  exit 1
fi

if [ -n "${_first_missed}" ]; then
  printf 'first missed/stale pair: %s (build/run log: %s)\n' "${_first_missed}" "${E2E_LOG_FILE}" >&2
fi
e2e_assert_eq "matrix_triple_at_threshold" \
  "${_pairs_caught}/${_pairs_total}/${_pass_without}" \
  "${_pairs_total}/${_pairs_total}/0" \
  --gate "GATE-GAUNT-01"

# ---------------------------------------------------------------------------
# Step 5: suspects — milestone-exit suspect-control review (env var ONLY)
# ---------------------------------------------------------------------------
e2e_step "suspects" "Verify control_review at ${MILESTONE} (every suspect has a typed disposition)"
_in_workspace e2e_cmd --name "control_review" -- \
  env FROB_TEST_SEED="${E2E_SEED}" FROB_MILESTONE="${MILESTONE}" \
  "${CARGO_CONF[@]}" --test control_review -- --nocapture
_suspects_exit="${E2E_LAST_EXIT}"
_suspects_undisposed="$(_parse_suspects_undisposed "${E2E_LAST_STDOUT}" "${MILESTONE}")" ||
  _e2e_harness_error "missing or ambiguous control_review evidence for ${MILESTONE}"
e2e_metric "suspects_undisposed" "${_suspects_undisposed}" "controls" "==" "0" --gate "GATE-GAUNT-01"
e2e_assert_eq "suspects_control_review_exit" "${_suspects_exit}" "0" --gate "GATE-GAUNT-01"

# ---------------------------------------------------------------------------
# Step 6: plants — (a) detach-control and (b) noop-control in scratch copies
# ---------------------------------------------------------------------------
e2e_step "plants" "Verify both self-check plants (detach-control, noop-control) in scratch copies"

# 6(a): detach-control
_detach_tree="${E2E_WORK_DIR}/scratch_detach_control"
_make_registry_scratch_tree "${E2E_REPO_ROOT}" "${_detach_tree}"
_apply_detach_control_plant "${_detach_tree}" "${MILESTONE}"

_in_workspace e2e_expect_caught "detach-control" --gate "GATE-GAUNT-01" --nc "NC-0001" -- \
  env FROB_TEST_SEED="${E2E_SEED}" FROB_MILESTONE="${MILESTONE}" FROB_CONFORMANCE_ROOT="${_detach_tree}" \
  "${CARGO_CONF[@]}" --test registry_check -- --exact --nocapture registry_check_clean_tree

_detach_caught=0
if [ "${E2E_LAST_EXIT}" -eq 101 ] && grep -qi "no-control" "${E2E_LAST_STDOUT}" "${E2E_LAST_STDERR}"; then
  _detach_caught=1
fi
if e2e_plant "detach-control"; then
  e2e_assert_eq "detach-control:plant_active" "${_detach_caught}" "0" --gate "GATE-GAUNT-01"
  exit 1
else
  e2e_assert_eq "plant_detach_control_caught" "${_detach_caught}" "1" --gate "GATE-GAUNT-01"
fi

# 6(b): noop-control
_in_workspace e2e_expect_caught "noop-control" --gate "GATE-GAUNT-01" --nc "NC-0543" -- \
  env FROB_TEST_SEED="${E2E_SEED}" FROB_MILESTONE="${MILESTONE}" FROB_PLANT_NOOP_EXPECT_FAIL="1" \
  "${CARGO_CONF[@]}" --test control_matrix -- --ignored --exact --nocapture e2e_plant_noop_control

_noop_caught=0
if [ "${E2E_LAST_EXIT}" -eq 101 ] && grep -Fq "PLANT_NOOP_MISSED=1" "${E2E_LAST_STDOUT}"; then
  _noop_caught=1
fi
if e2e_plant "noop-control"; then
  e2e_assert_eq "noop-control:plant_active" "${_noop_caught}" "0" --gate "GATE-GAUNT-01"
  exit 1
else
  e2e_assert_eq "plant_noop_control_caught" "${_noop_caught}" "1" --gate "GATE-GAUNT-01"
fi

_plant_detach_str="uncaught"
_plant_noop_str="uncaught"
if [ "${_detach_caught}" = "1" ]; then _plant_detach_str="caught"; fi
if [ "${_noop_caught}" = "1" ]; then _plant_noop_str="caught"; fi

# ---------------------------------------------------------------------------
# Step 7: gate-entry — finalize matrix & run g1_known_answers -- GATE-GAUNT-01
# ---------------------------------------------------------------------------
e2e_step "gate-entry" "Finalize matrix and run GATE-GAUNT-01 G1 entry with same-run controls"
_in_workspace e2e_cmd --name "finalize_matrix" -- \
  env FROB_TEST_SEED="${E2E_SEED}" \
      FROB_MILESTONE="${MILESTONE}" \
      FROB_MATRIX_RECEIPTS_FILE="${_receipts_list}" \
      FROB_MATRIX_GROUPS_COMPLETED="${_groups_completed}" \
      FROB_MATRIX_GROUPS_TOTAL="${_groups_total}" \
      FROB_MATRIX_SUSPECTS_UNDISPOSED="${_suspects_undisposed}" \
      FROB_MATRIX_PLANT_DETACH="${_plant_detach_str}" \
      FROB_MATRIX_PLANT_NOOP="${_plant_noop_str}" \
      FROB_MATRIX_OUT="${MATRIX_PATH}" \
  "${CARGO_CONF[@]}" --test control_matrix -- --ignored --exact --nocapture e2e_build_matrix
e2e_assert_eq "finalize_matrix_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-01"

_matrix_blake3="$(awk -F '\t' '$1 == "MATRIX_BLAKE3" { print $2; exit }' "${E2E_LAST_STDOUT}")"
if [ -z "${_matrix_blake3}" ] || ! grep -Fxq $'VERDICT_OK\t1' "${E2E_LAST_STDOUT}"; then
  _e2e_harness_error "finalized matrix lacks a verified passing verdict: ${E2E_LAST_STDOUT}"
fi

export FROB_MILESTONE="${MILESTONE}"
export FROB_CONTROL_MATRIX_REQUIRE="1"
_in_workspace e2e_tier "g1_known_answers" "GATE-GAUNT-01" --mutations
unset FROB_CONTROL_MATRIX_REQUIRE
e2e_assert_eq "gate_entry_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-01"

STEP7_RECEIPT="${E2E_LAST_RECEIPT:-}"
e2e_assert_file "step7_receipt_exists" "${STEP7_RECEIPT}" --gate "GATE-GAUNT-01"
STEP7_RECEIPT_HASH="$(_extract_receipt_hash "${STEP7_RECEIPT}")"

# ---------------------------------------------------------------------------
# Step 8: end — print summary lists, step-7 receipt hash, and evidence block
# ---------------------------------------------------------------------------
e2e_step "end" "Print triple, missed/not-yet-due/obligations lists, step-7 receipt hash, and evidence block"
printf 'GATE-GAUNT-01 milestone=%s triple=(%s, %s, %s) coverage=%s suspects_undisposed=%s\n' \
  "${MILESTONE}" "${_pairs_caught}" "${_pairs_total}" "${_pass_without}" "${_coverage_ratio}" "${_suspects_undisposed}"
printf 'missed_pairs:\n'
awk -F '\t' '$1 == "PAIR" && ($4 == "missed" || $4 == "stale") { print "  " $2 " " $3 " " $4 }' "${_matrix_step4_out}"
printf 'not_yet_due_pairs (%s):\n' "${_nyd_count}"
awk -F '\t' '$1 == "NOT_YET_DUE" { print "  " $2 " " $3 " due=" $4 }' "${_matrix_step4_out}"
printf 'obligations (%s):\n' "${_obligations_count}"
awk -F '\t' '$1 == "OBLIGATION" { print "  " $2 " " $3 }' "${_matrix_step4_out}"
printf 'step7_receipt_blake3=%s\n' "${STEP7_RECEIPT_HASH}"
printf 'matrix_path=%s matrix_blake3=%s\n' "${MATRIX_PATH}" "${_matrix_blake3}"

_id_line="$(_host_identities "${E2E_REPO_ROOT}")"
_commit=""
_toolchain=""
_fingerprint=""
IFS=$'\t' read -r _commit _toolchain _fingerprint <<EOF
${_id_line}
EOF

_ev_file="${E2E_ARTIFACTS_DIR}/evidence.json"
printf '{"claim":"known-answer","class":"Tested","determinism":"per-row","seed":%s,"gate":"GATE-GAUNT-01","milestone":"%s","triple":{"pairs_caught":%s,"pairs_total":%s,"pass_rows_without_caught_control":%s},"coverage":"%s","obligations":%s,"not_yet_due":%s,"suspects_undisposed":%s,"matrix_blake3":"%s","step7_receipt_blake3":"%s","identities":{"commit":"%s","toolchain":"%s","fingerprint":"%s"}}\n' \
  "${E2E_SEED}" "${MILESTONE}" "${_pairs_caught}" "${_pairs_total}" "${_pass_without}" \
  "${_coverage_ratio}" "${_obligations_count}" "${_nyd_count}" "${_suspects_undisposed}" \
  "${_matrix_blake3}" "${STEP7_RECEIPT_HASH}" "${_commit}" "${_toolchain}" "${_fingerprint}" \
  > "${_ev_file}"

e2e_cmd --name "emit_evidence_json" -- cat "${_ev_file}"
e2e_assert_json "evidence_claim" "/claim" "known-answer" --gate "GATE-GAUNT-01"
e2e_assert_json "evidence_class" "/class" "Tested" --gate "GATE-GAUNT-01"
e2e_assert_json "evidence_gate" "/gate" "GATE-GAUNT-01" --gate "GATE-GAUNT-01"
e2e_assert_json "evidence_milestone" "/milestone" "${MILESTONE}" --gate "GATE-GAUNT-01"
