#!/usr/bin/env bash
# e2e: bead=N00-13 milestone=M0 labels=frob-conformance,gauntlet,m0,registry,solid,tenfold gates=GATE-TENFOLD-01 seed=0 timeout_s=600 needs=cpu plants=unregistered-figure,reproduced-without-record
#
# End-to-end verification of the incumbent capability register and prior-art
# list (`N00-13`, §1 preamble, §1.1, §1.4, `GATE-TENFOLD-01`):
#   1. Runs `cargo test --offline -j 1 -p frob-conformance --test incumbent_audit`
#      on the live tree (or against planted scratch trees under
#      `E2E_PLANT_FAILURE=unregistered-figure|reproduced-without-record`).
#   2. Parses `crates/frob-conformance/registry/incumbent_audit.toml` to emit
#      STD-E2E metrics/assertions for every row (`IA-01`..`IA-21`): status,
#      figure counts with units and source keys, M0 record reference, and
#      summary counts by status (`documented`, `reproduced-at-M0`,
#      `contradicted-at-M0`, `not-executable`) bound to `GATE-TENFOLD-01`.
#   3. Exercises both negative-control plants (`unregistered-figure` and
#      `reproduced-without-record`) via `e2e_expect_caught`.
#
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (AGENTS.md Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

e2e_init "incumbent_audit" "N00-13" "$@"
e2e_gate "GATE-TENFOLD-01"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] incumbent_audit.sh\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"

MANIFEST="${E2E_REPO_ROOT}/Cargo.toml"
TARGET_BASE="${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-n00-13-${E2E_RUN_ID}"
CARGO_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${TARGET_BASE}/conformance}"
mkdir -p "${CARGO_DIR}"

_make_scratch_root() {
  local label="$1"
  local dst="${E2E_WORK_DIR}/ws_${label}"
  mkdir -p "${dst}/crates/frob-conformance/registry" "${dst}/registries"
  cp "${E2E_REPO_ROOT}/crates/frob-conformance/registry/incumbent_audit.toml" \
    "${dst}/crates/frob-conformance/registry/incumbent_audit.toml"
  cp "${E2E_REPO_ROOT}/registries/sources.toml" "${dst}/registries/sources.toml"
  printf '%s' "${dst}"
}

_plant_reproduced_without_record() {
  local toml_path="$1"
  python3 - "${toml_path}" <<'PY'
import sys
p = sys.argv[1]
txt = open(p, "r", encoding="utf-8").read()
mutated = txt.replace('status = "documented"', 'status = "reproduced-at-M0"', 1)
assert mutated != txt, "failed to mutate first status line"
open(p, "w", encoding="utf-8").write(mutated)
PY
}

# ---------------------------------------------------------------------------
# Step 1: Run `frob-conformance --test incumbent_audit` on live or planted tree
# ---------------------------------------------------------------------------
e2e_step "load_and_verify_register" "Load incumbent_audit.toml and run all N00-13 conformance tests"

ACTIVE_PLANT=""
if e2e_plant "unregistered-figure"; then
  ACTIVE_PLANT="unregistered-figure"
  e2e_cmd --name incumbent_audit_planted_unreg_fig --expect-exit "0,101" -- \
    env "CARGO_TARGET_DIR=${CARGO_DIR}" \
    "FROB_INCUMBENT_EXTRA_FIGURE_CITATION=FIG-PLANTED-UNREGISTERED-999" \
    cargo test --offline -j 1 --manifest-path "${MANIFEST}" -p frob-conformance --test incumbent_audit -- twenty_one_rows
  e2e_assert_eq "incumbent_audit_exit:${ACTIVE_PLANT}" "${E2E_LAST_EXIT}" "0" --gate "GATE-TENFOLD-01"
elif e2e_plant "reproduced-without-record"; then
  ACTIVE_PLANT="reproduced-without-record"
  WS_PLANTED="$(_make_scratch_root "env_plant_repro")"
  _plant_reproduced_without_record "${WS_PLANTED}/crates/frob-conformance/registry/incumbent_audit.toml"
  e2e_cmd --name incumbent_audit_planted_repro --expect-exit "0,101" -- \
    env "CARGO_TARGET_DIR=${CARGO_DIR}" \
    "FROB_INCUMBENT_AUDIT_ROOT=${WS_PLANTED}" \
    cargo test --offline -j 1 --manifest-path "${MANIFEST}" -p frob-conformance --test incumbent_audit -- twenty_one_rows
  e2e_assert_eq "incumbent_audit_exit:${ACTIVE_PLANT}" "${E2E_LAST_EXIT}" "0" --gate "GATE-TENFOLD-01"
else
  e2e_cmd --name incumbent_audit_unit_tests -- \
    env "CARGO_TARGET_DIR=${CARGO_DIR}" \
    cargo test --offline -j 1 --manifest-path "${MANIFEST}" -p frob-conformance --test incumbent_audit
  e2e_assert_eq "incumbent_audit_unit_tests_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-TENFOLD-01"
fi

# ---------------------------------------------------------------------------
# Step 2: Emit table rows, figures, M0 record join, and status summary counts
# ---------------------------------------------------------------------------
e2e_step "report_rows_and_status_summary" "Log IA-01..IA-21 rows, typed figures, M0 record references, and status counts"

REPORT_TSV="${E2E_WORK_DIR}/incumbent_audit_rows.tsv"
TABLE_TXT="${E2E_ARTIFACTS_DIR}/incumbent_audit_table.txt"
python3 - "${E2E_REPO_ROOT}/crates/frob-conformance/registry/incumbent_audit.toml" "${REPORT_TSV}" "${TABLE_TXT}" <<'PY'
import sys, tomllib

toml_path, out_path, table_path = sys.argv[1], sys.argv[2], sys.argv[3]
doc = tomllib.load(open(toml_path, "rb"))
caps = doc.get("incumbent_capability", [])
pa = doc.get("prior_art", [])

valid_statuses = {"documented", "reproduced-at-M0", "contradicted-at-M0", "not-executable"}
counts = {s: 0 for s in valid_statuses}
lines = []
table_lines = [
    "ID\tCapability\tStatus\tM0Record\tSources\tFigures",
]
total_figures = 0
for c in caps:
    st = c["status"]
    assert st in valid_statuses, f"invalid status {st}"
    counts[st] += 1
    figs = c.get("figures", [])
    total_figures += len(figs)
    fig_summary = "; ".join(f"{f['id']}={f['value']} {f['unit']} [{f['source']}]" for f in figs) or "none"
    m0 = c.get("m0_record", "") or "none"
    srcs = ",".join(c["sources"])
    lines.append(f"ROW\t{c['id']}\t{st}\t{len(figs)}\t{m0}\t{srcs}\t{fig_summary}")
    table_lines.append(f"{c['id']}\t{c['capability']}\t{st}\t{m0}\t{srcs}\t{fig_summary}")

lines.append(
    f"SUMMARY\t{len(caps)}\t{counts['documented']}\t{counts['reproduced-at-M0']}\t"
    f"{counts['contradicted-at-M0']}\t{counts['not-executable']}\t{total_figures}\t{len(pa)}"
)
open(out_path, "w", encoding="utf-8").write("\n".join(lines) + "\n")
table_text = "\n".join(table_lines) + "\n"
open(table_path, "w", encoding="utf-8").write(table_text)
sys.stdout.write(table_text)
PY

e2e_assert_file "incumbent_audit_table_artifact" "${TABLE_TXT}" --gate "GATE-TENFOLD-01"

while IFS=$'\t' read -r _kind _a _b _c _d _e _f _g; do
  case "${_kind}" in
    ROW)
      e2e_metric "row_${_a}_figures" "${_c}" "figures" --observe
      if [ "${_b}" = "documented" ]; then
        e2e_assert_eq "row_${_a}_m0_record_documented" "${_d}" "none" --gate "GATE-TENFOLD-01"
      else
        e2e_assert_eq "row_${_a}_has_m0_record" "$([ "${_d}" != "none" ] && echo 1 || echo 0)" "1" --gate "GATE-TENFOLD-01"
      fi
      ;;
    SUMMARY)
      e2e_metric "capabilities_total" "${_a}" "rows" "==" "21" --gate "GATE-TENFOLD-01"
      e2e_metric "status_documented" "${_b}" "rows" "==" "21" --gate "GATE-TENFOLD-01"
      e2e_metric "status_reproduced_at_m0" "${_c}" "rows" --observe
      e2e_metric "status_contradicted_at_m0" "${_d}" "rows" --observe
      e2e_metric "status_not_executable" "${_e}" "rows" --observe
      e2e_metric "figures_total" "${_f}" "figures" ">=" "15" --gate "GATE-TENFOLD-01"
      e2e_metric "prior_art_records" "${_g}" "records" ">=" "12" --gate "GATE-TENFOLD-01"
      ;;
  esac
done < "${REPORT_TSV}"

# ---------------------------------------------------------------------------
# Step 3: Negative controls (`unregistered-figure`, `reproduced-without-record`)
# ---------------------------------------------------------------------------
e2e_step "negative_controls" "Verify unregistered figure citation and reproduced-at-M0 without m0_record are caught"

e2e_expect_caught "unregistered-figure" --gate "GATE-TENFOLD-01" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" \
  "FROB_INCUMBENT_EXTRA_FIGURE_CITATION=FIG-PLANTED-UNREGISTERED-999" \
  cargo test --offline -j 1 --manifest-path "${MANIFEST}" -p frob-conformance --test incumbent_audit -- twenty_one_rows

WS_REPRO="$(_make_scratch_root "neg_repro_without_record")"
_plant_reproduced_without_record "${WS_REPRO}/crates/frob-conformance/registry/incumbent_audit.toml"

e2e_expect_caught "reproduced-without-record" --gate "GATE-TENFOLD-01" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" \
  "FROB_INCUMBENT_AUDIT_ROOT=${WS_REPRO}" \
  cargo test --offline -j 1 --manifest-path "${MANIFEST}" -p frob-conformance --test incumbent_audit -- twenty_one_rows
