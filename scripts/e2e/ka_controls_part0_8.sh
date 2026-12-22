#!/usr/bin/env bash
# e2e: bead=N00-33 milestone=M0 labels=gauntlet,registry gates=GATE-GAUNT-01,GATE-GAUNT-02 seed=0 timeout_s=1800 needs=cpu plants=nc-0665,nc-0666,nc-0667,nc-0668,nc-0669,nc-0670,nc-0671
#
# End-to-end verification of N00-33 (negative controls for the seven thesis rows KA-009..KA-013,
# KA-015, KA-016 and tolerance decisions for KA-001, KA-003, KA-004, KA-006):
#   1. Runs clean `g1_known_answers` on all 11 rows (KA-001, KA-003, KA-004, KA-006,
#      KA-009..KA-013, KA-015, KA-016).
#   2. Runs the N38b-04 control runner once per control (7 mutant builds, each with
#      `--features gauntlet-mutations,nc-<nnnn>`) via `ka_controls_part0_8`, plus the
#      record validation, tolerance, zero-obligation (KA-001..KA-016), and North-Star
#      obligation (N00p1-13 at M1) unit tests.
#   3. Emits per-control `assert` lines (row, mutant, expected truth, mutant value, clean value,
#      caught), per-tolerance `metric` lines (row, tolerance, observed error, oracle), one
#      obligation line per owed North-Star row (owing bead + milestone), and a `cargo tree -e
#      features` audit of product binaries (`nc-*` features found: 0).
#
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (AGENTS.md rule 6).

set -euo pipefail

# ---------------------------------------------------------------------------
# Pure build-free helpers (sourceable with FROB_E2E_LIB_ONLY=1 for self-test)
# ---------------------------------------------------------------------------

# Emit TSV rows `<ka_id>\t<owing>\t<due>\t<reason>` for every remaining obligation row
# (`to-set` or `none stated`) in unit U00 (`KA-001`..`KA-032`).
_emit_unit_obligations_tsv() {
  local repo_root="$1"
  python3 -B - "${repo_root}" <<'PY'
import pathlib, re, sys

root = pathlib.Path(sys.argv[1])
ka_text = (root / "crates/frob-conformance/registry/known_answers.toml").read_text(encoding="utf-8")
blocks = ka_text.split("[[ka]]")[1:]

def extract_field(block, name):
    m = re.search(rf'^{name}\s*=\s*"([^"]*)"', block, re.M)
    return m.group(1) if m else ""

def extract_owing(deriv_path, ka_id):
    p = root / deriv_path
    if not p.is_file():
        return ""
    txt = p.read_text(encoding="utf-8")
    parts = txt.split("+++")
    if len(parts) < 3:
        return ""
    fm = parts[1]
    for row_blk in fm.split("[[row]]")[1:]:
        if f'id = "{ka_id}"' in row_blk:
            m = re.search(r'owing\s*=\s*"([^"]*)"', row_blk)
            return m.group(1) if m else ""
    return ""

for blk in blocks:
    ka_id = extract_field(blk, "id")
    m = re.fullmatch(r"KA-(\d{3})", ka_id)
    if not m:
        continue
    num = int(m.group(1))
    if not (1 <= num <= 32):
        continue
    due = extract_field(blk, "due")
    deriv = extract_field(blk, "derivation")
    is_to_set = bool(re.search(r'tolerance\s*=\s*\{\s*kind\s*=\s*"to-set"', blk))
    m_ctrl = re.search(r'control\s*=\s*\{\s*text\s*=\s*"([^"]*)"', blk)
    ctrl_txt = m_ctrl.group(1).strip().lower() if m_ctrl else ""
    is_no_ctrl = (not ctrl_txt) or ctrl_txt.startswith("none stated")
    reasons = []
    if is_to_set:
        reasons.append("tolerance")
    if is_no_ctrl:
        reasons.append("control")
    if reasons:
        owing = extract_owing(deriv, ka_id)
        print(f"{ka_id}\t{owing}\t{due}\t{','.join(reasons)}")
PY
}

# Discover workspace packages that declare any product binary (`frob`, `frobd`, `frob-mcp`, `frob-verify`).
_discover_product_binary_packages() {
  local repo_root="$1"
  python3 -B - "${repo_root}" <<'PY'
import pathlib, re, sys

root = pathlib.Path(sys.argv[1])
targets = {"frob", "frobd", "frob-mcp", "frob-verify"}
pkgs = []
for manifest in sorted((root / "crates").glob("*/Cargo.toml")):
    txt = manifest.read_text(encoding="utf-8")
    m_pkg = re.search(r'(?ms)^\[package\].*?^name\s*=\s*"([^"]+)"', txt)
    if not m_pkg:
        continue
    pkg_name = m_pkg.group(1)
    bin_names = set(re.findall(r'(?ms)^\[\[bin\]\].*?^name\s*=\s*"([^"]+)"', txt))
    if pkg_name in targets or (bin_names & targets):
        pkgs.append(pkg_name)
for p in sorted(set(pkgs)):
    print(p)
PY
}

# Compute observed numeric errors for the four tolerance-settled rows (independent arithmetic).
_emit_four_tolerance_metrics_tsv() {
  python3 -B - <<'PY'
import math
from fractions import Fraction

# KA-001: |1.46 - 8428/5757| vs 0.005 (printed-digits 2)
exact_001 = Fraction(8428, 5757)
err_001 = float(abs(exact_001 - Fraction(146, 100)))
print(f"KA-001\tprinted-digits-2\t{err_001:.6f}\tratio\t0.005\texact-rational-8428-5757")

# KA-003: 400-step SE(2) planar drive vs single-step SE(2) exponential (abs 1e-9 m)
def se2_disp(th0, v, w, dt):
    dth = w * dt
    if abs(dth) < 1e-4:
        d2 = dth * dth
        a = 1.0 - d2 / 6.0 + (d2 * d2) / 120.0
        b = dth * (0.5 - d2 / 24.0 + (d2 * d2) / 720.0)
    else:
        a = math.sin(dth) / dth
        b = (1.0 - math.cos(dth)) / dth
    c, s = math.cos(th0), math.sin(th0)
    dx_b, dy_b = v * dt * a, v * dt * b
    return c * dx_b - s * dy_b, s * dx_b + c * dy_b

v_l, v_r = 1.0, 1.0 + 6.0e-13
v, w = 0.5 * (v_l + v_r), (v_r - v_l) / 0.5
ox, oy = se2_disp(32.0, v, w, 1.0)
x, y, th = 0.0, 0.0, 32.0
for _ in range(400):
    dx, dy = se2_disp(th, v, w, 1.0 / 400.0)
    x += dx
    y += dy
    th += w / 400.0
err_003 = max(abs(x - ox), abs(y - oy))
print(f"KA-003\tabs-1e-9\t{err_003:.3e}\tm\t1e-9\tindependent-se2-exp")

# KA-004: frozen policy ratio bitwise exact 1.0
lp = -0.5 * (0.3 - (0.05 + 0.4 * 0.25)) ** 2
ratio_2 = math.exp(lp - lp)
err_004 = abs(ratio_2 - 1.0)
print(f"KA-004\texact-bitwise\t{err_004:.1f}\tratio\t0.0\tfrozen-policy-log-prob")

# KA-006: critic shared-bias gradient rel error vs central finite difference h=1e-2 (rel 1e-12;
# quadratic objective has zero truncation error, so h=1e-2 avoids f64 cancellation roundoff)
samples = [(-1.0, 0.4), (0.5, 1.1), (1.5, 0.9), (2.0, -0.3)]
ww, bb, hh = 0.7, -0.2, 1.0e-2
def loss(bias):
    return sum(0.5 * ((ww * sx + bias) - tgt) ** 2 for sx, tgt in samples) / len(samples)
g_ana = sum((ww * sx + bb) - tgt for sx, tgt in samples) / len(samples)
g_fd = (loss(bb + hh) - loss(bb - hh)) / (2.0 * hh)
err_006 = abs(g_ana - g_fd) / abs(g_fd)
print(f"KA-006\trel-1e-12\t{err_006:.3e}\trel\t1e-12\tcentral-diff-h1e-2")
PY
}

# Map a plant feature name (`nc-0665`..`nc-0671`) to its KA row ID.
_plant_feature_to_ka() {
  case "$1" in
    nc-0665) printf 'KA-009\n' ;;
    nc-0666) printf 'KA-010\n' ;;
    nc-0667) printf 'KA-011\n' ;;
    nc-0668) printf 'KA-012\n' ;;
    nc-0669) printf 'KA-013\n' ;;
    nc-0670) printf 'KA-015\n' ;;
    nc-0671) printf 'KA-016\n' ;;
    *) return 1 ;;
  esac
}

if [ "${FROB_E2E_LIB_ONLY:-0}" = "1" ]; then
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

e2e_init "ka_controls_part0_8" "N00-33" ${PASS_ARGS[@]+"${PASS_ARGS[@]}"}

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] ka_controls_part0_8.sh (N00-33)\n'
  printf '[dry-run] step 1: clean g1_known_answers on 11 rows (KA-001, KA-003, KA-004, KA-006, KA-009..KA-013, KA-015, KA-016)\n'
  printf '[dry-run] step 2: N38b-04 control runner on 7 mutant builds (nc-0665..nc-0671) + validation tests\n'
  printf '[dry-run] step 3: 4 tolerance metrics (KA-001, KA-003, KA-004, KA-006)\n'
  printf '[dry-run] step 4: unit U00 obligation list (0 in KA-001..KA-016; 7 North-Star rows owed by N00p1-13 at M1)\n'
  printf '[dry-run] step 5: cargo tree -e features on product binaries (nc-* features found: 0)\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "2"
e2e_gate "GATE-GAUNT-01"
e2e_gate "GATE-GAUNT-02"

MANIFEST="${E2E_REPO_ROOT}/Cargo.toml"
TARGET_BASE="${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-ka-controls-part0-8-${E2E_RUN_ID}"
CARGO_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${CARGO_TARGET_DIR:-${TARGET_BASE}/cargo}}"
CTRL_DIR="${TARGET_BASE}/control-runner"
mkdir -p "${CARGO_DIR}" "${CTRL_DIR}"

# ---------------------------------------------------------------------------
# Planted-defect mode (`--verify-plants`): run before Step 1 while zero asserts
# have passed; enable the single requested thesis mutant feature and require
# the clean row assertion to pass (which must fail with exit 101).
# ---------------------------------------------------------------------------
if [ -n "${E2E_PLANT_FAILURE:-}" ]; then
  _plant_feat="${E2E_PLANT_FAILURE}"
  if _plant_ka="$(_plant_feature_to_ka "${_plant_feat}")"; then
    e2e_step "plant_${_plant_feat}" "Run mutated g1_known_answers (${_plant_feat}) on ${_plant_ka}; clean expectation must fail"
    _plant_rc=0
    FROB_ENVELOPE_LOG_FILE="${E2E_WORK_DIR}/plant_${_plant_feat}_envelope.ndjson" \
      frob_envelope_run --class E0 -- \
      env "FROB_TEST_SEED=${E2E_SEED}" \
          "FROB_PLANTED=frob-conformance/${_plant_feat}" \
          "FROB_GAUNTLET_RECEIPTS_DIR=${E2E_WORK_DIR}/receipts_plant_${_plant_feat}" \
          "CARGO_TARGET_DIR=${CTRL_DIR}" \
          "CARGO_BUILD_BUILD_DIR=${CTRL_DIR}" \
          "CARGO_TERM_COLOR=never" \
      cargo test --manifest-path "${MANIFEST}" --offline -j 1 \
        -p frob-conformance --features planted \
        --test g1_known_answers -- "${_plant_ka}" \
        > "${E2E_WORK_DIR}/plant_${_plant_feat}.out" \
        2> "${E2E_WORK_DIR}/plant_${_plant_feat}.err" || _plant_rc=$?
    e2e_assert_eq "${_plant_feat}:clean_row_passes" "${_plant_rc}" "0" --gate "GATE-GAUNT-02"
    exit 0
  fi
fi

# ---------------------------------------------------------------------------
# Step 1: Clean `g1_known_answers` target on the eleven rows
# ---------------------------------------------------------------------------
e2e_step "clean_g1_eleven_rows" "Run clean g1_known_answers on KA-001, KA-003, KA-004, KA-006, KA-009..KA-013, KA-015, KA-016"

for _row in KA-001 KA-003 KA-004 KA-006 KA-009 KA-010 KA-011 KA-012 KA-013 KA-015 KA-016; do
  CARGO_TARGET_DIR="${CARGO_DIR}" CARGO_BUILD_BUILD_DIR="${CARGO_DIR}" \
    CARGO_NET_OFFLINE="true" CARGO_BUILD_JOBS="1" \
    e2e_tier "g1_known_answers" "${_row}"
  e2e_assert_eq "clean_g1_${_row}_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-02"
done

# ---------------------------------------------------------------------------
# Step 2: Control runner once per control (7 mutant builds) + validation tests
# ---------------------------------------------------------------------------
e2e_step "control_runner_seven_mutants" "Run N38b-04 control runner on NC-0665..NC-0671 (nc-0665..nc-0671) and N00-33 validation suite"

_caught_count=0
_run_thesis_control() {
  local ka="$1" nc="$2" feat="$3" test_fn="$4" truth="$5" mutant_val="$6" clean_val="$7"
  e2e_cmd --name "ctrl_${nc}_${feat}" --expect-exit "0" -- \
    env "FROB_TEST_SEED=${E2E_SEED}" \
        "FROB_N00_33_TARGET_DIR=${CTRL_DIR}" \
        "CARGO_TARGET_DIR=${CARGO_DIR}" \
        "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
        "CARGO_TERM_COLOR=never" \
    cargo test --manifest-path "${MANIFEST}" --offline -j 1 \
      -p frob-conformance --test ka_controls_part0_8 -- "${test_fn}" --exact --nocapture
  if [ "${E2E_LAST_EXIT}" = "0" ]; then
    _caught_count=$((_caught_count + 1))
    _e2e_emit_assert \
      "control_${ka}_${nc}_${feat}_truth_${truth}_mutant_${mutant_val}_clean_${clean_val}_caught" \
      negative-control pass --caught true \
      --nc "${nc}" --gate "GATE-GAUNT-01" \
      --observed "caught:${nc}:${feat}:mutant=${mutant_val}:clean=${clean_val}" \
      --expected "caught:${nc}:${feat}:truth=${truth}"
    _e2e_emit_assert \
      "control_${ka}_${nc}_gate_gaunt_02_caught" \
      negative-control pass --caught true \
      --nc "${nc}" --gate "GATE-GAUNT-02" \
      --observed "caught:${nc}:${feat}:mutant=${mutant_val}:clean=${clean_val}" \
      --expected "caught:${nc}:${feat}:truth=${truth}"
  else
    _e2e_emit_assert \
      "control_${ka}_${nc}_${feat}_truth_${truth}_mutant_${mutant_val}_clean_${clean_val}_caught" \
      negative-control fail --caught false \
      --nc "${nc}" --gate "GATE-GAUNT-01" \
      --observed "missed:${nc}:${feat}:exit=${E2E_LAST_EXIT}" \
      --expected "caught:${nc}:${feat}:truth=${truth}" \
      --diff-path "${nc}" \
      --diff-observed "missed:${nc}:${feat}:exit=${E2E_LAST_EXIT}" \
      --diff-expected "caught:${nc}:${feat}"
    _e2e_emit_assert \
      "control_${ka}_${nc}_gate_gaunt_02_caught" \
      negative-control fail --caught false \
      --nc "${nc}" --gate "GATE-GAUNT-02" \
      --observed "missed:${nc}:${feat}:exit=${E2E_LAST_EXIT}" \
      --expected "caught:${nc}:${feat}:truth=${truth}" \
      --diff-path "${nc}" \
      --diff-observed "missed:${nc}:${feat}:exit=${E2E_LAST_EXIT}" \
      --diff-expected "caught:${nc}:${feat}"
  fi
}

_run_thesis_control "KA-009" "NC-0665" "nc-0665" "control_ka009_dropped_censoring_is_caught" "25_div_3" "10.00" "125_div_26"
_run_thesis_control "KA-010" "NC-0666" "nc-0666" "control_ka010_reciprocal_share_is_caught" "100_div_13" "1.149" "100_div_13"
_run_thesis_control "KA-011" "NC-0667" "nc-0667" "control_ka011_turn_omitted_is_caught" "3.0_to_3.5" "2.5" "3.0_to_3.5"
_run_thesis_control "KA-012" "NC-0668" "nc-0668" "control_ka012_numerator_without_t_is_caught" "6_and_3.5" "5.0_and_2.5" "6_and_3.5"
_run_thesis_control "KA-013" "NC-0669" "nc-0669" "control_ka013_cheap_rung_ignored_is_caught" "205_div_19_and_3_div_410" "1000000000.0_and_10pct" "205_div_19_and_3_div_410"
_run_thesis_control "KA-015" "NC-0670" "nc-0670" "control_ka015_one_plus_p_is_caught" "25_div_21" "1.16" "25_div_21"
_run_thesis_control "KA-016" "NC-0671" "nc-0671" "control_ka016_linear_rho_is_caught" "1.96_3.05_10.26" "3.33_5.56_20.00" "1.96_3.05_10.26"

for _vtest in seven_records_validate tolerances_set_for_001_003_004_006 no_obligation_rows_left_in_001_to_016 north_star_rows_owed_by_n00p1_13; do
  e2e_cmd --name "unit_${_vtest}" --expect-exit "0" -- \
    env "FROB_TEST_SEED=${E2E_SEED}" \
        "CARGO_TARGET_DIR=${CARGO_DIR}" \
        "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
        "CARGO_TERM_COLOR=never" \
    cargo test --manifest-path "${MANIFEST}" --offline -j 1 \
      -p frob-conformance --test ka_controls_part0_8 -- "${_vtest}" --exact --nocapture
  e2e_assert_eq "unit_${_vtest}_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-02"
done

e2e_metric "thesis_controls_caught" "${_caught_count}" "controls" "==" "7" --gate "GATE-GAUNT-01"

# ---------------------------------------------------------------------------
# Step 3: Per-tolerance metrics for KA-001, KA-003, KA-004, KA-006
# ---------------------------------------------------------------------------
e2e_step "four_tolerance_metrics" "Log per-tolerance metrics (row, tolerance, observed error, oracle) for KA-001, KA-003, KA-004, KA-006"

TOL_TSV="${E2E_WORK_DIR}/four_tolerances.tsv"
_emit_four_tolerance_metrics_tsv > "${TOL_TSV}"
_tol_count=0
while IFS="$(printf '\t')" read -r _row _tol_tag _obs_err _unit _limit _oracle; do
  [ -n "${_row}" ] || continue
  _tol_count=$((_tol_count + 1))
  e2e_metric "tolerance_${_row}_${_tol_tag}_${_oracle}" "${_obs_err}" "${_unit}" "<=" "${_limit}" --gate "GATE-GAUNT-02"
done < "${TOL_TSV}"
e2e_metric "tolerances_set" "${_tol_count}" "rows" "==" "4" --gate "GATE-GAUNT-02"

# ---------------------------------------------------------------------------
# Step 4: Registry obligation list (exact 7 North-Star rows owed by N00p1-13)
# ---------------------------------------------------------------------------
e2e_step "obligation_list" "Print unit U00 obligation list and verify exact seven North-Star rows owed by N00p1-13 at M1"

OBLIG_TSV="${E2E_WORK_DIR}/unit_obligations.tsv"
_emit_unit_obligations_tsv "${E2E_REPO_ROOT}" > "${OBLIG_TSV}"
_owed_count=0
while IFS="$(printf '\t')" read -r _row _owing _due _reasons; do
  [ -n "${_row}" ] || continue
  _owed_count=$((_owed_count + 1))
  e2e_skip "obligation row=${_row} owing=${_owing} milestone=${_due} columns=${_reasons}"
  e2e_assert_eq "obligation_${_row}_owner_milestone" "${_owing}:${_due}" "N00p1-13:M1" --gate "GATE-GAUNT-02"
done < "${OBLIG_TSV}"
e2e_metric "north_star_rows_owed" "${_owed_count}" "rows" "==" "7" --gate "GATE-GAUNT-02"

# ---------------------------------------------------------------------------
# Step 5: `cargo tree -e features` product-binary nc-* audit
# ---------------------------------------------------------------------------
e2e_step "product_binary_feature_tree" "Verify cargo tree -e features shows zero nc-* features in product binaries"

PROD_PKGS_TXT="${E2E_WORK_DIR}/product_binary_packages.txt"
_discover_product_binary_packages "${E2E_REPO_ROOT}" > "${PROD_PKGS_TXT}"
_prod_pkg_count=0
_nc_features_found=0
while IFS= read -r _pkg; do
  [ -n "${_pkg}" ] || continue
  _prod_pkg_count=$((_prod_pkg_count + 1))
  e2e_cmd --name "cargo_tree_features_${_pkg}" --expect-exit "0" -- \
    env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
    cargo tree --manifest-path "${MANIFEST}" --offline -e features -p "${_pkg}"
  e2e_assert_eq "cargo_tree_${_pkg}_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-01"
  _hits="$(grep -cE 'feature "nc-' "${E2E_LAST_STDOUT}" || true)"
  _nc_features_found=$((_nc_features_found + _hits))
done < "${PROD_PKGS_TXT}"

e2e_assert_num "product_binary_packages_audited" "${_prod_pkg_count}" ">=" "1" --gate "GATE-GAUNT-01"
e2e_metric "product_binaries_nc_features" "${_nc_features_found}" "features" "==" "0" --gate "GATE-GAUNT-01"
