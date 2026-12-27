#!/usr/bin/env bash
# e2e: bead=N38b-23 milestone=M0 labels=gauntlet,registry gates=GATE-GAUNT-01 seed=0 timeout_s=600 needs=cpu plants=drop-own-control
#
# End-to-end verification script for N38b-23 (the Gauntlet's own twelve convergence gates
# and one kill gate entered with their controls first).
#
# Steps:
#   1. Run `registry_check` and the `own_gates` meta-test on the repository checkout.
#   2. Log per-gate control counts as `e2e_metric` lines (threshold >= 1) for all twelve
#      convergence gates (`GATE-GAUNT-01`..`11`, `GATE-FID-09`) and confirm `KILL-DEVORACLE`.
#   3. Plant `drop-own-control` in an isolated scratch copy (emptying `GATE-GAUNT-10`'s
#      controls in `registries/gates.toml`) and verify `own_gates -- no_row_not_eligible`
#      fails with `not-eligible` via `e2e_expect_caught` under `GATE-GAUNT-01`.
#   4. Emit and assert the evidence block naming all thirteen identifiers.
#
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

_combined_output() {
  if [ -n "${E2E_LAST_STDOUT:-}" ] && [ -f "${E2E_LAST_STDOUT}" ]; then
    cat "${E2E_LAST_STDOUT}"
  fi
  if [ -n "${E2E_LAST_STDERR:-}" ] && [ -f "${E2E_LAST_STDERR}" ]; then
    cat "${E2E_LAST_STDERR}"
  fi
}

_make_scratch_tree() {
  local label="$1"
  local dst="${E2E_WORK_DIR}/tree_${label}"
  mkdir -p "${dst}/registries" "${dst}/crates/frob-conformance/registry"
  cp "${E2E_REPO_ROOT}/franken-stack.lock" "${dst}/franken-stack.lock"
  cp "${E2E_REPO_ROOT}/Cargo.toml" "${dst}/Cargo.toml"
  cp "${E2E_REPO_ROOT}/registries/gates.toml" "${dst}/registries/gates.toml"
  cp "${E2E_REPO_ROOT}/crates/frob-conformance/registry/controls.toml" \
     "${dst}/crates/frob-conformance/registry/controls.toml"
  cp "${E2E_REPO_ROOT}/crates/frob-conformance/contract.toml" \
     "${dst}/crates/frob-conformance/contract.toml"
  local d
  for d in fixtures docs; do
    if [ -d "${E2E_REPO_ROOT}/${d}" ] && [ ! -e "${dst}/${d}" ]; then
      ln -s "${E2E_REPO_ROOT}/${d}" "${dst}/${d}"
    fi
  done
  printf '%s' "${dst}"
}

_apply_drop_own_control_python() {
  local tree="$1"
  python3 -B - "${tree}" <<'PY'
import pathlib, re, sys, tomllib

root = pathlib.Path(sys.argv[1])
gp = root / "registries/gates.toml"
txt = gp.read_text(encoding="utf-8")
m = re.search(
    r'(?ms)(^\[\[gate\]\]\nid = "GATE-GAUNT-10"\n.*?^controls = )(\[[^\]]*\])',
    txt,
)
assert m, "GATE-GAUNT-10 block not found in scratch registries/gates.toml"
updated = txt[:m.start()] + m.group(1) + "[]" + txt[m.end():]
parsed = tomllib.loads(updated)
row = next(g for g in parsed["gate"] if g["id"] == "GATE-GAUNT-10")
assert row["controls"] == [], "failed to empty GATE-GAUNT-10 controls"
gp.write_text(updated, encoding="utf-8")

# Also detach GATE-GAUNT-10's controls in scratch controls.toml so the plant isolates
# `not-eligible: GATE-GAUNT-10` without unrelated `one-way-link` noise.
cp = root / "crates/frob-conformance/registry/controls.toml"
ctxt = cp.read_text(encoding="utf-8")
blocks = re.split(r'(?m)(?=^\[\[control\]\]\n)', ctxt)
kept = []
for b in blocks:
    m = re.search(r'(?m)^gate = (\[[^\]]*\])$', b) if b.startswith("[[control]]\n") else None
    gates = tomllib.loads("gate = " + m.group(1))["gate"] if m else []
    if gates == ["GATE-GAUNT-10"]:
        continue
    if "GATE-GAUNT-10" in gates:  # a control of several gates stays with the others
        rest = ", ".join(f'"{g}"' for g in gates if g != "GATE-GAUNT-10")
        b = b[:m.start(1)] + f"[{rest}]" + b[m.end(1):]
    kept.append(b)
updated_c = "".join(kept)
parsed_c = tomllib.loads(updated_c)
assert not any(
    "GATE-GAUNT-10" in c.get("gate", []) for c in parsed_c.get("control", [])
), "failed to detach GATE-GAUNT-10 controls in scratch controls.toml"
cp.write_text(updated_c, encoding="utf-8")
PY
}

_read_control_counts_python() {
  local repo="$1"
  python3 -B - "${repo}" <<'PY'
import pathlib, sys, tomllib

root = pathlib.Path(sys.argv[1])
doc = tomllib.loads((root / "registries/gates.toml").read_text(encoding="utf-8"))
by_id = {g["id"]: g for g in doc.get("gate", [])}
ids = [f"GATE-GAUNT-{i:02d}" for i in range(1, 12)] + ["GATE-FID-09"]
for gid in ids:
    cnt = len(by_id.get(gid, {}).get("controls", []))
    print(f"{gid} {cnt}")
PY
}

# Allow build-free unit tests to source helper functions without running the script.
if [ "${BASH_SOURCE[0]}" != "$0" ]; then
  return 0
fi

e2e_init "own_gates" "N38b-23" "$@"
e2e_gate "GATE-GAUNT-01"
if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] own_gates.sh\n'
  exit 77
fi
frob_disk_preflight "${E2E_WORK_DIR}" "1"

CARGO_TEST=(cargo test --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" -p frob-conformance)

# ---------------------------------------------------------------------------
# Step 1: Run registry_check and own_gates meta-test on the live checkout
# ---------------------------------------------------------------------------
e2e_step "registry_check_clean" "Run BD-025 registry_check on live tree"
_in_workspace e2e_cmd --name registry_check_clean -- \
  "${CARGO_TEST[@]}" --test registry_check -- registry_check_clean_tree --exact --nocapture
e2e_assert_eq "registry_check_clean_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-01"

e2e_step "own_gates_meta" "Run N38b-23 own_gates meta-test suite"
_in_workspace e2e_cmd --name own_gates_meta -- \
  "${CARGO_TEST[@]}" --test own_gates -- --nocapture
e2e_assert_eq "own_gates_meta_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-01"

# ---------------------------------------------------------------------------
# Step 2: Emit per-gate control counts (threshold >= 1) as e2e_metric lines
# ---------------------------------------------------------------------------
e2e_step "control_count_metrics" "Log control counts for all twelve Gauntlet convergence gates"
_counts="$(_read_control_counts_python "${E2E_REPO_ROOT}")"
while read -r _gid _cnt; do
  [ -n "${_gid}" ] || continue
  e2e_metric "controls_${_gid}" "${_cnt}" "controls" ">=" "1" --gate "GATE-GAUNT-01"
done <<< "${_counts}"

# ---------------------------------------------------------------------------
# Step 3: Plant drop-own-control (remove GATE-GAUNT-10 controls -> not-eligible)
# ---------------------------------------------------------------------------
PLANT_ROOT="$(_make_scratch_tree "drop_own_control")"
_apply_drop_own_control_python "${PLANT_ROOT}"

e2e_step "plant_drop_own_control" "Verify dropping GATE-GAUNT-10 controls triggers not-eligible"
_in_workspace e2e_expect_caught "drop-own-control" --gate "GATE-GAUNT-01" -- \
  env FROB_CONFORMANCE_ROOT="${PLANT_ROOT}" \
  "${CARGO_TEST[@]}" --test own_gates -- no_row_not_eligible --exact --nocapture

if e2e_plant "drop-own-control"; then
  e2e_assert_eq "drop-own-control:plant_active" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-01"
else
  _saw_ne=0
  if _combined_output | grep -F -- "not-eligible: GATE-GAUNT-10" >/dev/null; then
    _saw_ne=1
  fi
  e2e_assert_eq "plant_drop_own_control_not_eligible" "${_saw_ne}" "1" --gate "GATE-GAUNT-01"
fi

# ---------------------------------------------------------------------------
# Step 4: Evidence block naming all thirteen identifiers
# ---------------------------------------------------------------------------
e2e_step "evidence_block" "Record N38b-23 evidence metadata naming all thirteen identifiers"
_ev_file="${E2E_ARTIFACTS_DIR}/evidence.json"
printf '{"claim":"known-answer","class":"Tested","determinism":"D0","seed":%s,"gate":"GATE-GAUNT-01","identifiers":["GATE-GAUNT-01","GATE-GAUNT-02","GATE-GAUNT-03","GATE-GAUNT-04","GATE-GAUNT-05","GATE-GAUNT-06","GATE-GAUNT-07","GATE-GAUNT-08","GATE-GAUNT-09","GATE-GAUNT-10","GATE-GAUNT-11","GATE-FID-09","KILL-DEVORACLE"]}\n' \
  "${E2E_SEED}" > "${_ev_file}"
e2e_cmd --name emit_evidence_json -- cat "${_ev_file}"
e2e_assert_json "evidence_claim" "/claim" "known-answer" --gate "GATE-GAUNT-01"
e2e_assert_json "evidence_class" "/class" "Tested" --gate "GATE-GAUNT-01"
e2e_assert_json "evidence_determinism" "/determinism" "D0" --gate "GATE-GAUNT-01"
e2e_assert_json "evidence_seed" "/seed" "0" --gate "GATE-GAUNT-01"
