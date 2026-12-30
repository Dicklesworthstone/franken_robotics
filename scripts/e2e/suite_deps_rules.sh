#!/usr/bin/env bash
# e2e: bead=N33c-09 milestone=M0 labels=suite,xtask,workspace seed=1 timeout_s=3300 needs=cpu
#
# End-to-end verification of `xtask check-deps` suite deny rules (bead N33c-09):
#   - Plant 1 (`asup.v0_5_0`): path dependency resolving `asupersync 0.5.0`
#   - Plant 2 (`ftui.executor-feature`): `frob-tui` enabling `ftui-runtime/asupersync-executor`
#   - Plant 3 (`suite.forbidden-package`): `frob-design` depending on `fnx-algorithms`
#   - Plant 4 (`L-4.foundation-confined`): `frob-core` normal dep on `franken-kernel` (FD-FKER)
#   - Plant 5 (`suite.forbidden-package`): `derive/` depending on `fj-egraph`
#   - Plant 6 (`suite.forbidden-package`): optional feature `cloth-oracle` adding `ftx-drape`
#   - Plant 7 (`asup.v0_5_0`): unlinked `asupersync 0.5.0` entry in `Cargo.lock`
#   - Plant 8 (`suite.egg`): `frob-kir` depending on `egg`
#   - Clean tree: `cargo xtask check-deps` on the clean repository with all optional features
#   - Plant 9 (`json.exact-pin-conflict`, N33c-38): dummy crate pinning `serde_json = "=1.0.151"` on `frob-io`
#   - Plants A to F (N33c-29) on a copy of the real tree: a volatile FrankenSim edge outside the airlock, a
#     re-export through it, a second asupersync by version and by source, an unlisted airlock group, and an
#     edge into a standalone probe workspace; per-binary `asupersync_packages_per_binary` metrics
#   - Per-binary `serde_json_versions` metrics + offline `pin_conflict_probe_test.sh` (N33c-38)
#
# Owned by N33c-09; N33c-29 and N33c-38 extend this script with their own plants.
# Claims no gates (INT-ASUP-01 of BD-008 cites the clean-tree result).
# Bash 3.2 compatible; never deletes files or directories (COMMON.md 9b).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

e2e_init "suite_deps_rules" "N33c-09" "$@"

XTASK_TARGET_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/suite_deps_rules_xtask}"
mkdir -p "${XTASK_TARGET_DIR}"

PLANTS_TOTAL=0
PLANTS_CAUGHT=0
LOCK_SEQ=0

# Compute BLAKE3 digest of a file (falls back to frob-e2e sha256 if b3sum is absent).
_hash_manifest() {
  local fpath="$1"
  if command -v b3sum >/dev/null 2>&1; then
    b3sum --no-names "${fpath}"
  else
    "${FROB_E2E_TOOL}" cmp sha256 "${fpath}"
  fi
}

# Build an offline synthetic scratch workspace copying `franken-stack.lock` and
# `registries/siblings.toml` from the repository (never writes into any sibling repo).
_init_plant_env() {
  local label="$1"
  local base="${E2E_WORK_DIR}/plant_${label}"
  local repo="${base}/repo"
  local reg="${base}/local-reg"
  mkdir -p "${repo}/crates/frob-fsim" "${repo}/registries" "${reg}" "${base}/.cargo"
  cp "${E2E_REPO_ROOT}/franken-stack.lock" "${repo}/franken-stack.lock"
  cp "${E2E_REPO_ROOT}/registries/siblings.toml" "${repo}/registries/siblings.toml"
  # The copied stack lock names FD-FSIM, so check-deps needs the airlock's table of direct crates (N33a-12).
  sed -n '/^\[bedrock_direct\]/,$p' "${E2E_REPO_ROOT}/crates/frob-fsim/contract.toml" \
    > "${repo}/crates/frob-fsim/contract.toml"
  cat > "${base}/.cargo/config.toml" <<EOF
[source.crates-io]
replace-with = "local-reg"

[source.local-reg]
directory = "${reg}"
EOF
  printf '%s' "${base}"
}

_write_reg_crate() {
  local reg="$1" name="$2" ver="$3" extra_toml="$4"
  local dir="${reg}/${name}-${ver}"
  mkdir -p "${dir}/src"
  cat > "${dir}/Cargo.toml" <<EOF
[package]
name = "${name}"
version = "${ver}"
edition = "2021"

${extra_toml}
EOF
  printf '// synthetic registry crate\n' > "${dir}/src/lib.rs"
  printf '{"files":{}}\n' > "${dir}/.cargo-checksum.json"
}

_write_sib_crate() {
  local base="$1" rel="$2" name="$3" ver="$4" extra_toml="$5"
  local dir="${base}/${rel}"
  mkdir -p "${dir}/src"
  cat > "${dir}/Cargo.toml" <<EOF
[package]
name = "${name}"
version = "${ver}"
edition = "2021"

${extra_toml}
EOF
  printf '// synthetic sibling crate\n' > "${dir}/src/lib.rs"
}

_write_ws_crate() {
  local repo="$1" rel="$2" name="$3" layer_toml="$4" rank="$5" extra_toml="$6"
  local dir="${repo}/${rel}"
  mkdir -p "${dir}/src"
  {
    printf '[package]\nname = "%s"\nversion = "0.0.1"\nedition = "2024"\n\n' "${name}"
    if [ -n "${layer_toml}" ]; then
      printf '[package.metadata.frob]\nlayer = %s\nrank = %s\n\n' "${layer_toml}" "${rank}"
    fi
    printf '%s\n' "${extra_toml}"
  } > "${dir}/Cargo.toml"
  printf '// synthetic workspace crate\n' > "${dir}/src/lib.rs"
}

_write_root_workspace() {
  local repo="$1" excluded="$2"
  # `crates/frob-fsim` holds only the copied table and no manifest, so it is never a member.
  printf '[workspace]\nresolver = "3"\nmembers = ["crates/*"]\nexclude = ["crates/frob-fsim"%s]\n' \
    "${excluded:+, ${excluded}}" > "${repo}/Cargo.toml"
}

_gen_lock() {
  local ws_dir="$1"
  local prev_dir="${PWD}"
  LOCK_SEQ=$((LOCK_SEQ + 1))
  local lock_name="gen_lock_${LOCK_SEQ}"
  cd "${ws_dir}" || return 1
  e2e_cmd --name "${lock_name}" -- \
    cargo generate-lockfile --offline --manifest-path "${ws_dir}/Cargo.toml"
  cd "${prev_dir}" || return 1
  e2e_assert_eq "${lock_name}_exit_0" "${E2E_LAST_EXIT}" "0"
}

# Run `cargo xtask check-deps --root <repo> --json`, assert exit 2 and expected rule,
# and log expected/reported rule, exit code, dependency path, and manifest BLAKE3.
_run_plant_check() {
  local label="$1"
  local expected_rule="$2"
  local repo_dir="$3"
  local manifest_path="$4"
  local diff_note="$5"
  local exact_only="${6:-0}"

  PLANTS_TOTAL=$((PLANTS_TOTAL + 1))

  local manifest_b3
  manifest_b3="$(_hash_manifest "${manifest_path}")"

  local out_copy="${E2E_WORK_DIR}/out_${label}.json"
  local prev_dir="${PWD}"
  cd "${E2E_REPO_ROOT}" || return 1
  e2e_cmd --name "check_deps_${label}" --expect-exit 2 -- \
    env "CARGO_TARGET_DIR=${XTASK_TARGET_DIR}" "CARGO_BUILD_BUILD_DIR=${XTASK_TARGET_DIR}" \
    cargo xtask check-deps --root "${repo_dir}" --json
  cd "${prev_dir}" || return 1

  cp "${E2E_LAST_STDOUT}" "${out_copy}" 2>/dev/null || : > "${out_copy}"

  local parsed
  parsed="$(python3 - "${out_copy}" "${expected_rule}" "${exact_only}" <<'PY'
import json, sys
path, expected, exact_only = sys.argv[1], sys.argv[2], sys.argv[3] == "1"
try:
    doc = json.load(open(path, "r", encoding="utf-8"))
except Exception as exc:
    print(f"PARSE_ERR:{exc}\tNONE\tNONE")
    sys.exit(0)
findings = doc.get("findings", [])
rules = [f.get("rule", "") for f in findings]
matched = [f for f in findings if f.get("rule") == expected]
dep_path = matched[0].get("subject", "") if matched else (findings[0].get("subject", "") if findings else "NONE")
rules_csv = ",".join(rules) if rules else "NONE"
ok = (rules == [expected]) if exact_only else (expected in rules)
print(f"{'CAUGHT' if ok else 'MISSED'}\t{rules_csv}\t{dep_path}")
PY
)"
  local verdict reported_rules dep_path
  IFS="$(printf '\t')" read -r verdict reported_rules dep_path <<EOF
${parsed}
EOF

  local obs_summary="rule=${reported_rules} exit=${E2E_LAST_EXIT} dep_path=${dep_path} manifest_blake3=${manifest_b3}"
  local exp_summary="rule=${expected_rule} exit=2 dep_path=${dep_path} manifest_blake3=${manifest_b3}"

  if [ "${E2E_LAST_EXIT}" -eq 2 ] && [ "${verdict}" = "CAUGHT" ]; then
    PLANTS_CAUGHT=$((PLANTS_CAUGHT + 1))
    e2e_assert_eq "plant_${label}" "caught(${expected_rule}) ${obs_summary}" "caught(${expected_rule}) ${obs_summary}" \
      --nc "NC-N33c-09-${label}"
  else
    local miss_detail="MISSED scratch=${repo_dir} diff=${diff_note} output=${out_copy} observed=(${obs_summary}) expected=(${exp_summary})"
    e2e_assert_eq "plant_${label}" "${miss_detail}" "${exp_summary}" \
      --nc "NC-N33c-09-${label}"
  fi
}

# ---------------------------------------------------------------------------
# Step 1: Plant 1 — path dependency resolving asupersync 0.5.0 (`asup.v0_5_0`)
# ---------------------------------------------------------------------------
e2e_step "plant_asup_0_5_0" "Path dependency resolving asupersync 0.5.0 must fail with asup.v0_5_0"
B1="$(_init_plant_env "asup_0_5_0")"
_write_root_workspace "${B1}/repo" ""
_write_reg_crate "${B1}/local-reg" "asupersync" "0.5.0" ""
_write_sib_crate "${B1}" "frankensim/crates/fs-ga" "fs-ga" "0.1.0" '[dependencies]
asupersync = "=0.5.0"'
_write_ws_crate "${B1}/repo" "crates/frob-lie" "frob-lie" "1" "1" '[dependencies]
fs-ga = { path = "../../../frankensim/crates/fs-ga", default-features = false }'
_gen_lock "${B1}/repo"
_run_plant_check "asup_0_5_0" "asup.v0_5_0" "${B1}/repo" "${B1}/repo/crates/frob-lie/Cargo.toml" \
  "frob-lie -> fs-ga -> asupersync =0.5.0" "0"

# ---------------------------------------------------------------------------
# Step 2: Plant 2 — frob-tui enabling ftui-runtime/asupersync-executor (`ftui.executor-feature`)
# ---------------------------------------------------------------------------
e2e_step "plant_ftui_executor" "frob-tui enabling ftui-runtime/asupersync-executor must fail with ftui.executor-feature"
B2="$(_init_plant_env "ftui_executor")"
_write_root_workspace "${B2}/repo" ""
_write_reg_crate "${B2}/local-reg" "ftui-runtime" "0.11.0" '[features]
default = []
runtime = []
native-backend = []
asupersync-executor = []'
_write_ws_crate "${B2}/repo" "crates/frob-tui" "frob-tui" "7" "2" '[dependencies]
ftui-runtime = { version = "=0.11.0", default-features = false, features = ["runtime", "native-backend", "asupersync-executor"] }'
_gen_lock "${B2}/repo"
_run_plant_check "ftui_executor" "ftui.executor-feature" "${B2}/repo" "${B2}/repo/crates/frob-tui/Cargo.toml" \
  "frob-tui enables ftui-runtime/asupersync-executor" "1"

# ---------------------------------------------------------------------------
# Step 3: Plant 3 — frob-design depending on fnx-algorithms (`suite.forbidden-package`)
# ---------------------------------------------------------------------------
e2e_step "plant_fnx_algorithms" "frob-design depending on fnx-algorithms must fail with suite.forbidden-package"
B3="$(_init_plant_env "fnx_algorithms")"
_write_root_workspace "${B3}/repo" ""
_write_sib_crate "${B3}" "franken_networkx/crates/fnx-algorithms" "fnx-algorithms" "0.1.0" ""
_write_ws_crate "${B3}/repo" "crates/frob-design" "frob-design" "6" "3" '[dependencies]
fnx-algorithms = { path = "../../../franken_networkx/crates/fnx-algorithms" }'
_gen_lock "${B3}/repo"
_run_plant_check "fnx_algorithms" "suite.forbidden-package" "${B3}/repo" "${B3}/repo/crates/frob-design/Cargo.toml" \
  "frob-design -> ../franken_networkx/crates/fnx-algorithms" "1"

# ---------------------------------------------------------------------------
# Step 4: Plant 4 — frob-core normal dep on franken-kernel (`L-4.foundation-confined`)
# ---------------------------------------------------------------------------
e2e_step "plant_franken_kernel" "Normal dep of frob-core on franken-kernel must fail as L-4.foundation-confined only"
B4="$(_init_plant_env "franken_kernel")"
_write_root_workspace "${B4}/repo" ""
_write_sib_crate "${B4}" "asupersync/franken_kernel" "franken-kernel" "0.6.0" ""
_write_ws_crate "${B4}/repo" "crates/frob-core" "frob-core" "0" "1" '[dependencies]
franken-kernel = { path = "../../../asupersync/franken_kernel" }'
_gen_lock "${B4}/repo"
_run_plant_check "franken_kernel_normal" "L-4.foundation-confined" "${B4}/repo" "${B4}/repo/crates/frob-core/Cargo.toml" \
  "frob-core normal dep on ../asupersync/franken_kernel" "1"

# ---------------------------------------------------------------------------
# Step 5: Plant 5 — derive/ dependency on fj-egraph (`suite.forbidden-package`)
# ---------------------------------------------------------------------------
e2e_step "plant_derive_fj_egraph" "derive/ dependency on fj-egraph must fail with suite.forbidden-package"
B5="$(_init_plant_env "derive_fj_egraph")"
_write_root_workspace "${B5}/repo" '"derive"'
_write_ws_crate "${B5}/repo" "crates/frob-core" "frob-core" "0" "1" ""
_write_sib_crate "${B5}" "frankenjax/crates/fj-egraph" "fj-egraph" "0.1.0" ""
_write_ws_crate "${B5}/repo" "derive/frob-derive" "frob-derive" '"annex"' "1" '[workspace]

[dependencies]
fj-egraph = { path = "../../../frankenjax/crates/fj-egraph" }'
_gen_lock "${B5}/repo"
_gen_lock "${B5}/repo/derive/frob-derive"
_run_plant_check "derive_fj_egraph" "suite.forbidden-package" "${B5}/repo" "${B5}/repo/derive/frob-derive/Cargo.toml" \
  "derive/frob-derive -> ../frankenjax/crates/fj-egraph" "1"

# ---------------------------------------------------------------------------
# Step 6: Plant 6 — optional feature cloth-oracle adding ftx-drape (`suite.forbidden-package`)
# ---------------------------------------------------------------------------
e2e_step "plant_optional_cloth_oracle" "Optional feature cloth-oracle adding ftx-drape must fail with suite.forbidden-package"
B6="$(_init_plant_env "cloth_oracle")"
_write_root_workspace "${B6}/repo" ""
_write_sib_crate "${B6}" "franken_textiles/crates/ftx-drape" "ftx-drape" "0.1.0" ""
_write_ws_crate "${B6}/repo" "crates/frob-dyn" "frob-dyn" "3" "3" '[features]
default = []
cloth-oracle = ["dep:ftx-drape"]

[dependencies]
ftx-drape = { path = "../../../franken_textiles/crates/ftx-drape", optional = true }'
_gen_lock "${B6}/repo"
_run_plant_check "optional_cloth_oracle" "suite.forbidden-package" "${B6}/repo" "${B6}/repo/crates/frob-dyn/Cargo.toml" \
  "frob-dyn optional feature cloth-oracle -> ../franken_textiles/crates/ftx-drape" "1"

# ---------------------------------------------------------------------------
# Step 7: Plant 7 — unlinked asupersync 0.5.0 in Cargo.lock (`asup.v0_5_0`)
# ---------------------------------------------------------------------------
e2e_step "plant_unlinked_lockfile" "Unlinked asupersync 0.5.0 entry in Cargo.lock must fail with asup.v0_5_0"
B7="$(_init_plant_env "unlinked_lock")"
_write_root_workspace "${B7}/repo" ""
_write_ws_crate "${B7}/repo" "crates/frob-core" "frob-core" "0" "1" ""
_gen_lock "${B7}/repo"
cat >> "${B7}/repo/Cargo.lock" <<'EOF'

[[patch.unused]]
name = "asupersync"
version = "0.5.0"
EOF
_run_plant_check "unlinked_asup_lock" "asup.v0_5_0" "${B7}/repo" "${B7}/repo/Cargo.lock" \
  "Cargo.lock [[patch.unused]] asupersync 0.5.0" "1"

# ---------------------------------------------------------------------------
# Step 8: Plant 8 — third-party egg crate (`suite.egg`)
# ---------------------------------------------------------------------------
e2e_step "plant_egg" "Third-party egg crate must fail with suite.egg"
B8="$(_init_plant_env "egg")"
_write_root_workspace "${B8}/repo" ""
_write_reg_crate "${B8}/local-reg" "egg" "0.9.5" ""
_write_ws_crate "${B8}/repo" "crates/frob-kir" "frob-kir" "2" "1" '[dependencies]
egg = "=0.9.5"'
_gen_lock "${B8}/repo"
_run_plant_check "egg_crate" "suite.egg" "${B8}/repo" "${B8}/repo/crates/frob-kir/Cargo.toml" \
  "frob-kir -> egg =0.9.5" "1"

# ---------------------------------------------------------------------------
# Step 9: Clean repository tree passes check-deps with all optional features
# ---------------------------------------------------------------------------
e2e_step "clean_tree_all_features" "Clean tree passes cargo xtask check-deps with all optional features enabled"
_prev_dir="${PWD}"
cd "${E2E_REPO_ROOT}" || exit 1
e2e_cmd --name clean_tree_check_deps -- \
  env "CARGO_TARGET_DIR=${XTASK_TARGET_DIR}" "CARGO_BUILD_BUILD_DIR=${XTASK_TARGET_DIR}" \
  cargo xtask check-deps --root "${E2E_REPO_ROOT}" --json
cd "${_prev_dir}" || exit 1
CLEAN_OUT="${E2E_WORK_DIR}/out_clean_tree.json"
cp "${E2E_LAST_STDOUT}" "${CLEAN_OUT}" 2>/dev/null || : > "${CLEAN_OUT}"
e2e_assert_eq "clean_tree_exit_0" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "clean_tree_ok_true" "/ok" "true"

# ---------------------------------------------------------------------------
# Step 10 (N33c-38): Plant 9 — second exact serde_json pin (=1.0.151 vs =1.0.154)
# ---------------------------------------------------------------------------
e2e_step "plant_second_exact_pin_serde_json" "Dummy crate pinning serde_json =1.0.151 on a boundary crate fails with json.exact-pin-conflict"
B9="$(_init_plant_env "second_exact_pin_serde_json")"
_write_root_workspace "${B9}/repo" ""
_write_reg_crate "${B9}/local-reg" "serde_json" "1.0.154" '[features]
default = ["std"]
std = []'
_write_reg_crate "${B9}/local-reg" "serde_json" "1.0.151" '[features]
default = ["std"]
std = []'
_write_sib_crate "${B9}" "dummy-old-json" "dummy-old-json" "0.1.0" '[dependencies]
serde_json = "=1.0.151"'
_write_ws_crate "${B9}/repo" "crates/frob-io" "frob-io" "2" "1" '[dependencies]
serde_json = "=1.0.154"
dummy-old-json = { path = "../../../dummy-old-json" }'
_run_plant_check "second_exact_pin_serde_json" "json.exact-pin-conflict" "${B9}/repo" "${B9}/repo/crates/frob-io/Cargo.toml" \
  "frob-io (=1.0.154) -> dummy-old-json (=1.0.151)" "0"

# ---------------------------------------------------------------------------
# Step 11 (N33c-38): Clean-tree per-binary serde_json metrics + offline pin-conflict probe
# ---------------------------------------------------------------------------
e2e_step "serde_json_per_binary_and_probe" "Log per-binary serde_json_versions metrics and verify pin_conflict_probe.sh offline"
_bin_rows="$(python3 - "${CLEAN_OUT}" <<'PY'
import json, sys
try:
    doc = json.load(open(sys.argv[1], encoding="utf-8"))
except Exception:
    sys.exit(0)
jl = doc.get("facts", {}).get("json_library", {})
for b in jl.get("binaries", []):
    print(b.get("binary", ""), b.get("count", -1), b.get("all_features_count", -1), b.get("version", "none"))
PY
)"
_n_bins=0
while read -r _bname _bcnt _ball _bver; do
  [ -n "${_bname}" ] || continue
  if [ "${_bname}" = "frob-verify" ]; then
    e2e_metric "serde_json_versions_${_bname}" "${_bcnt}" "versions" "==" "0"
    e2e_metric "serde_json_all_features_versions_${_bname}" "${_ball}" "versions" "==" "0"
    e2e_assert_eq "auditor_serde_json_count_zero" "${_bcnt}" "0"
    e2e_assert_eq "auditor_serde_json_all_features_zero" "${_ball}" "0"
  else
    e2e_metric "serde_json_versions_${_bname}" "${_bcnt}" "versions" "<=" "1"
    e2e_metric "serde_json_all_features_versions_${_bname}" "${_ball}" "versions" "<=" "1"
    if [ "${_bcnt}" = "1" ]; then
      e2e_assert_eq "serde_json_version_matches_lock_${_bname}" "${_bver}" "1.0.154"
    fi
  fi
  _n_bins=$((_n_bins + 1))
done <<EOF
${_bin_rows}
EOF
# Twelve binaries of the main workspace, and frob-fsim-worker once more from its own workspace in worker/.
e2e_assert_eq "clean_tree_binaries_reported" "${_n_bins}" "13"

e2e_cmd --name "pin_conflict_probe_offline_test" -- \
  bash "${E2E_REPO_ROOT}/scripts/admission/tests/pin_conflict_probe_test.sh"
e2e_assert_eq "pin_conflict_probe_offline_test_exit_0" "${E2E_LAST_EXIT}" "0"

# ---------------------------------------------------------------------------
# Step 12 (N33c-27): franken-kernel artifact-graph identifier round-trip oracle
# ---------------------------------------------------------------------------
e2e_step "franken_kernel_ids_oracle" "Run frob-conformance ids_oracle (10^4 round trips per kind) and verify frob-core has no franken-kernel or serde normal dep"
e2e_cmd --name "cargo_tree_frob_core_normal" -- \
  env "CARGO_TARGET_DIR=${XTASK_TARGET_DIR}" "CARGO_BUILD_BUILD_DIR=${XTASK_TARGET_DIR}" \
  cargo tree --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" --offline -e normal -p frob-core
e2e_assert_eq "cargo_tree_frob_core_normal_exit_0" "${E2E_LAST_EXIT}" "0"
if grep -Eq '(^|[[:space:]])(franken-kernel|serde)[[:space:]]' "${E2E_LAST_STDOUT}"; then
  e2e_assert_eq "frob_core_free_of_kernel_and_serde" "leaked" "clean"
else
  e2e_assert_eq "frob_core_free_of_kernel_and_serde" "clean" "clean"
fi

e2e_cmd --name "cargo_test_ids_oracle" -- \
  env "CARGO_TARGET_DIR=${XTASK_TARGET_DIR}" "CARGO_BUILD_BUILD_DIR=${XTASK_TARGET_DIR}" \
  cargo test --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" --locked --offline -j 1 -p frob-conformance --test ids_oracle -- \
    --show-output --format pretty --color never
e2e_assert_eq "cargo_test_ids_oracle_exit_0" "${E2E_LAST_EXIT}" "0"
if [[ ${E2E_DRY_RUN:-0} != 1 ]]; then
  [[ ${E2E_LAST_EXIT} == 0 ]] || exit 1
  e2e_cmd --name "read_ids_oracle" -- python3 -IB \
    "${E2E_REPO_ROOT}/scripts/admission/ids_oracle_metrics.py" "${E2E_LAST_STDOUT}"
  e2e_assert_eq "ids_oracle_observations" "${E2E_LAST_EXIT}" "0"
  [[ ${E2E_LAST_EXIT} == 0 ]] || exit 1
  read -r _trace _decision _policy _bad_trace _bad_decision _extra _differences _first < "${E2E_LAST_STDOUT}"
  e2e_metric "roundtrips_ok_trace_id" "${_trace}" count "==" 10000
  e2e_metric "roundtrips_ok_decision_id" "${_decision}" count "==" 10000
  e2e_metric "roundtrips_ok_decision_policy_id" "${_policy}" count "==" 10000
  e2e_metric "malformed_trace_id" "${_bad_trace}" count ">=" 250
  e2e_metric "malformed_decision_id" "${_bad_decision}" count ">=" 250
  e2e_metric "noncanonical_hex_checks" "${_extra}" count "==" 8
  e2e_metric "parser_disagreements" "${_differences}" count "==" 0
  e2e_assert_eq "first_noncanonical_disagreement" "${_first}" "-"
fi

# ---------------------------------------------------------------------------
# Steps 13-20 (N33c-29): plants A to F of INV-SUITE-01 and INV-SUITE-02 on a copy of the real tree,
# with the real siblings linked beside it. On each planted copy `check-deps` (for plant B the
# public-API test of the airlock) must name the invariant, and the other five checks must report
# exactly what they report on the clean copy. One line is left out of that comparison: check-stack's
# `stack.lockfile` says that the lockfile is not the one of the newest receipt, which any edit of a
# dependency causes until a new receipt is written.
# ---------------------------------------------------------------------------
INV_BASE="${E2E_WORK_DIR}/inv_suite"
INV_REPO="${INV_BASE}/franken_robotics"
INV_XTASK="${XTASK_TARGET_DIR}/debug/xtask"
INV_API_TARGET="${XTASK_TARGET_DIR}/public-api"
INV_OTHER_CHECKS="check-layers check-unsafe check-generated check-contracts check-stack"
INV_EDITED="Cargo.toml Cargo.lock .cargo/config.toml crates/frob-analyze/Cargo.toml crates/frob-verbs/Cargo.toml crates/frob-fsim/src/lib.rs"

_inv_copy_tree() {
  local sibling name objects
  mkdir -p "${INV_REPO}"
  # `frob-core` embeds one file of `planning/`, so the copy needs that one to compile.
  (cd "${E2E_REPO_ROOT}" && {
    git ls-files -z -- . ':!planning' ':!.beads' ':!web' ':!artifacts' ':!COMPREHENSIVE_PLAN_FOR_FRANKEN_ROBOTICS.md'
    git ls-files -z -- planning/fable/blend/APPENDIX_O_REFUSALS.md
  } | tar -cf - --null -T -) | tar -xf - -C "${INV_REPO}"
  for sibling in "${E2E_REPO_ROOT}"/../*/; do
    sibling="$(cd "${sibling}" && pwd -P)"
    name="$(basename "${sibling}")"
    if [ "${sibling}" != "${E2E_REPO_ROOT}" ] && [ ! -e "${INV_BASE}/${name}" ]; then
      ln -s "${sibling}" "${INV_BASE}/${name}"
    fi
  done
  # Admission records cite commits, so the copy reads the real repository's objects.
  objects="$(git -C "${E2E_REPO_ROOT}" rev-parse --path-format=absolute --git-path objects)"
  git -C "${INV_REPO}" init -q
  printf '%s\n' "${objects}" > "${INV_REPO}/.git/objects/info/alternates"
  git -C "${INV_REPO}" add .
  git -C "${INV_REPO}" -c user.name=e2e -c user.email=e2e@example.invalid commit -q -m "copy of the real tree"
}

_inv_reset() {
  local f
  for f in ${INV_EDITED}; do
    cp "${E2E_REPO_ROOT}/${f}" "${INV_REPO}/${f}"
  done
}

_inv_package() {
  local dir="${INV_BASE}/planted_crates/$1" name="$2" version="$3" rest="$4"
  mkdir -p "${dir}/src"
  printf '[package]\nname = "%s"\nversion = "%s"\nedition = "2021"\n\n%s\n' "${name}" "${version}" "${rest}" > "${dir}/Cargo.toml"
  printf '// planted package\n' > "${dir}/src/lib.rs"
}

# Add one line below `[dependencies]` of a manifest, then bring the copy's lockfile up to date.
_inv_add_dep() {
  python3 - "${INV_REPO}/$1" "$2" <<'PY'
import pathlib, sys
path, line = pathlib.Path(sys.argv[1]), sys.argv[2]
text = path.read_text(encoding="utf-8")
head = "\n[dependencies]\n"
if text.count(head) != 1:
    sys.exit(f"{path}: expected exactly one [dependencies] table")
path.write_text(text.replace(head, head + line + "\n"), encoding="utf-8")
PY
}

_inv_lock() {
  local prev_dir="${PWD}"
  cd "${INV_REPO}" || return 1
  e2e_cmd --name "inv_lock_$1" -- cargo update --workspace --offline
  cd "${prev_dir}" || return 1
}

# Reports of the five checks that own none of the plants. Exit 0 or 2 is a report, anything else an error.
_inv_other_checks() {
  local label="$1" check rc
  for check in ${INV_OTHER_CHECKS}; do
    rc=0
    "${INV_XTASK}" "${check}" --root "${INV_REPO}" --json \
      > "${INV_BASE}/${label}.${check}.json" 2> "${INV_BASE}/${label}.${check}.err" || rc=$?
    if [ "${rc}" -ne 0 ] && [ "${rc}" -ne 2 ]; then
      e2e_assert_eq "inv_${label}_${check}_reports" "exit ${rc}, see ${INV_BASE}/${label}.${check}.err" "exit 0 or 2"
    fi
  done
}

# Names of the checks whose findings differ between a planted copy and the clean one.
_inv_changed_checks() {
  # shellcheck disable=SC2086 # one argument per check
  python3 - "${INV_BASE}" "$1" ${INV_OTHER_CHECKS} <<'PY'
import json, pathlib, sys
base, label, checks = pathlib.Path(sys.argv[1]), sys.argv[2], sys.argv[3:]

def report(which, check):
    try:
        found = json.loads((base / f"{which}.{check}.json").read_text(encoding="utf-8"))["findings"]
    except (ValueError, KeyError):
        return f"no report for {which}"
    return [f for f in found if f["rule"] != "stack.lockfile"]

changed = [c for c in checks if report(label, c) != report("clean", c)]
print(",".join(changed) or "none")
PY
}

# The registered control of each plant.
_inv_control() {
  case "$1" in
    A) printf 'NC-2888' ;;
    B) printf 'NC-2889' ;;
    C) printf 'NC-2890' ;;
    D) printf 'NC-2805' ;;
    E) printf 'NC-2891' ;;
    F) printf 'NC-2892' ;;
  esac
}

# _inv_check_deps <letter> <expected rule> <text that one finding of that rule must contain>...
_inv_check_deps() {
  local letter="$1" rule="$2"
  shift 2
  PLANTS_TOTAL=$((PLANTS_TOTAL + 1))
  e2e_cmd --name "inv_check_deps_${letter}" --expect-exit 2 -- \
    "${INV_XTASK}" check-deps --root "${INV_REPO}" --json
  local out="${INV_BASE}/${letter}.check-deps.json" exit_code="${E2E_LAST_EXIT}" verdict changed
  cp "${E2E_LAST_STDOUT}" "${out}"
  verdict="$(python3 - "${out}" "${rule}" "$@" <<'PY'
import json, sys
path, rule, texts = sys.argv[1], sys.argv[2], sys.argv[3:]
findings = json.load(open(path, encoding="utf-8"))["findings"]
lines = [f"{f['subject']} | {f['message']}" for f in findings if f["rule"] == rule]
if any(all(t in line for t in texts) for line in lines):
    print("caught")
else:
    print("missed: rules " + (",".join(sorted({f["rule"] for f in findings})) or "none"))
PY
)"
  _inv_other_checks "${letter}"
  changed="$(_inv_changed_checks "${letter}")"
  if [ "${exit_code}" -eq 2 ] && [ "${verdict}" = "caught" ]; then
    PLANTS_CAUGHT=$((PLANTS_CAUGHT + 1))
  fi
  e2e_assert_eq "plant_${letter}" "exit ${exit_code} ${rule} ${verdict}" "exit 2 ${rule} caught" \
    --nc "$(_inv_control "${letter}")"
  e2e_assert_eq "plant_${letter}_changes_no_other_check" "${changed}" "none"
}

# The public-API test of the airlock on the copy; prints nothing, sets E2E_LAST_*.
_inv_public_api() {
  local prev_dir="${PWD}"
  cd "${E2E_REPO_ROOT}" || return 1
  e2e_cmd --name "inv_public_api_$1" --expect-exit "$2" -- \
    env "CARGO_TARGET_DIR=${XTASK_TARGET_DIR}" "CARGO_BUILD_BUILD_DIR=${XTASK_TARGET_DIR}" \
    "FROB_PUBLIC_API_ROOT=${INV_REPO}" "FROB_PUBLIC_API_TARGET=${INV_API_TARGET}" \
    cargo test --locked --offline -p frob-fsim --test public_api -- \
    --ignored --exact airlock_public_api_names_no_volatile_crate
  cd "${prev_dir}" || return 1
}

e2e_step "inv_suite_clean_copy" "The unedited copy passes, and its binaries, default groups and skipped workspaces are as registered"
_inv_copy_tree
e2e_cmd --name "inv_check_deps_clean" -- "${INV_XTASK}" check-deps --root "${INV_REPO}" --json
cp "${E2E_LAST_STDOUT}" "${INV_BASE}/clean.check-deps.json"
e2e_assert_eq "inv_clean_copy_exit_0" "${E2E_LAST_EXIT}" "0"
_inv_other_checks "clean"
_inv_rows="$(python3 - "${INV_BASE}/clean.check-deps.json" <<'PY'
import json, sys
facts = json.load(open(sys.argv[1], encoding="utf-8"))["facts"]
for row in facts["binaries"].values():
    print("binary", row["binary"], len(row["packages"]), row["asupersync"])
for path, reason in facts["workspaces_skipped"].items():
    print("skipped", path, reason.replace(" ", "-"), "-")
PY
)"
_inv_binaries=0
_inv_skipped=0
while read -r _kind _name _value _version; do
  case "${_kind}" in
    binary)
      _inv_binaries=$((_inv_binaries + 1))
      if [ "${_version}" = "none" ]; then
        e2e_metric "asupersync_packages_per_binary_${_name}" "${_value}" "packages" "==" "0"
      else
        e2e_metric "asupersync_packages_per_binary_${_name}" "${_value}" "packages" "==" "1"
      fi
      if [ "${_name}" = "frob-verify" ]; then
        e2e_assert_eq "auditor_links_no_asupersync" "${_value}" "0"
      fi
      ;;
    skipped)
      _inv_skipped=$((_inv_skipped + 1))
      ;;
  esac
done <<EOF
${_inv_rows}
EOF
e2e_assert_eq "inv_binaries_reported" "${_inv_binaries}" "12"
e2e_metric "standalone_workspaces_skipped" "${_inv_skipped}" "count" ">=" "1"
if grep -q '^skipped tools/pilots/docking_exact standalone ' <<< "${_inv_rows}"; then
  e2e_assert_eq "standalone_pilot_listed" "listed" "listed"
else
  e2e_assert_eq "standalone_pilot_listed" "missing" "listed"
fi

_prev_dir="${PWD}"
cd "${E2E_REPO_ROOT}" || exit 1
e2e_cmd --name "inv_suite_rust_tests" -- \
  env "CARGO_TARGET_DIR=${XTASK_TARGET_DIR}" "CARGO_BUILD_BUILD_DIR=${XTASK_TARGET_DIR}" \
  cargo test --locked --offline -p xtask --test check_deps_inv_suite --test deps_suite -- \
  check_deps_inv_suite airlock_fixture_frob_dyn_structure_refused
cd "${_prev_dir}" || exit 1
for _test in airlock_fixture_frob_dyn_structure_refused check_deps_inv_suite::real_default_groups_are_three; do
  if grep -q "^test ${_test} \.\.\. ok$" "${E2E_LAST_STDOUT}"; then
    e2e_assert_eq "${_test##*::}" "ok" "ok"
  else
    e2e_assert_eq "${_test##*::}" "not ok" "ok"
  fi
done

e2e_step "plant_a_volatile_edge" "Plant A: frob-analyze depends on fs-mbd"
_inv_reset
_inv_add_dep crates/frob-analyze/Cargo.toml 'fs-mbd = { path = "../../../frankensim/crates/fs-mbd", default-features = false }'
_inv_lock A
_inv_check_deps A "fsim.volatile-edge" "INV-SUITE-01" "frob-analyze -> fs-mbd"

e2e_step "plant_b_reexport" "Plant B: frob-fsim re-exports a type of fs-mbd"
_inv_reset
_inv_public_api clean 0
e2e_assert_eq "airlock_public_api_clean" "${E2E_LAST_EXIT}" "0"
PLANTS_TOTAL=$((PLANTS_TOTAL + 1))
printf '\n/// Planted by scripts/e2e/suite_deps_rules.sh.\npub use fs_mbd::articulated::ArticulatedModel;\n' \
  >> "${INV_REPO}/crates/frob-fsim/src/lib.rs"
_inv_public_api B 101
_inv_verdict="missed"
# shellcheck disable=SC2016 # the backticks belong to the message
if grep -q '^frob_fsim::ArticulatedModel: names `fs_mbd::articulated::ArticulatedModel` (fs_mbd)$' \
  "${E2E_LAST_STDOUT}" "${E2E_LAST_STDERR}"; then
  _inv_verdict="caught"
fi
if [ "${E2E_LAST_EXIT}" -eq 101 ] && [ "${_inv_verdict}" = "caught" ]; then
  PLANTS_CAUGHT=$((PLANTS_CAUGHT + 1))
fi
e2e_assert_eq "plant_B" "exit ${E2E_LAST_EXIT} public_api ${_inv_verdict}" "exit 101 public_api caught" --nc "$(_inv_control B)"
_inv_other_checks B
e2e_assert_eq "plant_B_changes_no_other_check" "$(_inv_changed_checks B)" "none"

e2e_step "plant_c_second_runtime" "Plant C: a dummy dependency of frob-verbs brings asupersync 0.5.0"
_inv_reset
_inv_package asupersync-0.5.0 asupersync 0.5.0 '[workspace]'
_inv_package dummy-old-runtime dummy-old-runtime 0.1.0 '[workspace]

[dependencies]
asupersync = { path = "../asupersync-0.5.0" }'
_inv_add_dep crates/frob-verbs/Cargo.toml 'dummy-old-runtime = { path = "../../../planted_crates/dummy-old-runtime" }'
_inv_lock C
_inv_asup="$(python3 - "${E2E_REPO_ROOT}/franken-stack.lock" <<'PY'
import re, sys
row = re.search(r'id = "FD-ASUP"\n.*?\nversion = "=([^"]+)"', open(sys.argv[1], encoding="utf-8").read(), re.S)
print(row.group(1))
PY
)"
_inv_check_deps C "asup.duplicate" "INV-SUITE-02" "core:frob (frob-cli)" "asupersync 0.5.0" "asupersync ${_inv_asup}" \
  "frob-verbs -> dummy-old-runtime -> asupersync"
if grep -q '"asup.v0_5_0"' "${INV_BASE}/C.check-deps.json"; then
  e2e_assert_eq "plant_C_also_fires_the_deny_row" "asup.v0_5_0" "asup.v0_5_0"
else
  e2e_assert_eq "plant_C_also_fires_the_deny_row" "missing" "asup.v0_5_0"
fi

e2e_step "plant_d_two_sources" "Plant D: the pinned asupersync version from a second source"
_inv_reset
_inv_package "registry/asupersync-${_inv_asup}" asupersync "${_inv_asup}" ''
printf '{"files":{}}\n' > "${INV_BASE}/planted_crates/registry/asupersync-${_inv_asup}/.cargo-checksum.json"
_inv_package dummy-registry-runtime dummy-registry-runtime 0.1.0 "[workspace]

[dependencies]
asupersync = { version = \"=${_inv_asup}\", registry = \"planted\" }"
cat >> "${INV_REPO}/.cargo/config.toml" <<EOF

[registries.planted]
index = "sparse+https://planted.invalid/index/"

[source.planted]
registry = "sparse+https://planted.invalid/index/"
replace-with = "planted-directory"

[source.planted-directory]
directory = "${INV_BASE}/planted_crates/registry"
EOF
_inv_add_dep crates/frob-verbs/Cargo.toml 'dummy-registry-runtime = { path = "../../../planted_crates/dummy-registry-runtime" }'
_inv_lock D
_inv_check_deps D "asup.duplicate" "INV-SUITE-02" "core:frob (frob-cli)" "registry \`planted\`" \
  "frob-verbs -> dummy-registry-runtime -> asupersync"

e2e_step "plant_e_group" "Plant E: frob-verbs enables the multiphysics group it is not listed for"
_inv_reset
python3 - "${INV_REPO}/crates/frob-verbs/Cargo.toml" <<'PY'
import pathlib, sys
path = pathlib.Path(sys.argv[1])
text = path.read_text(encoding="utf-8")
old = 'frob-fsim = { path = "../frob-fsim", default-features = false, optional = true }'
if text.count(old) != 1:
    sys.exit(f"{path}: the frob-fsim line changed")
path.write_text(text.replace(old, old.replace("optional", 'features = ["multiphysics"], optional')), encoding="utf-8")
PY
_inv_lock E
_inv_check_deps E "fsim.group-not-allowed" "INV-SUITE-01" "frob-verbs" "multiphysics"

e2e_step "plant_f_standalone_edge" "Plant F: frob-verbs depends on an fs-la admission probe"
_inv_reset
mkdir -p "${INV_REPO}/tests/admission/fs_la/src"
cat > "${INV_REPO}/tests/admission/fs_la/Cargo.toml" <<'EOF'
[package]
name = "frob-probe-fs-la"
version = "0.0.1"
edition = "2024"

[workspace]

[dependencies]
fs-la = { path = "../../../../frankensim/crates/fs-la", default-features = false }
EOF
printf '// planted probe\n' > "${INV_REPO}/tests/admission/fs_la/src/lib.rs"
_inv_add_dep crates/frob-verbs/Cargo.toml 'frob-probe-fs-la = { path = "../../tests/admission/fs_la" }'
_inv_lock F
_inv_check_deps F "fsim.standalone-edge" "INV-SUITE-01" "frob-verbs -> frob-probe-fs-la" "tests/admission/fs_la"

e2e_metric "plants_planted" "${PLANTS_TOTAL}" "count"
e2e_metric "plants_caught" "${PLANTS_CAUGHT}" "count"
e2e_assert_eq "all_plants_caught" "${PLANTS_CAUGHT}" "${PLANTS_TOTAL}"
