#!/usr/bin/env bash
# e2e: bead=N21c-24 milestone=M0 labels=spark,xtask,workspace seed=0 needs=cpu
#
# End-to-end verification of `N21c-24` (Spark routes considered and not taken,
# INV-SPARK-01 core deny rules, GPU `links` heuristic, and CUDA/Metal annex policies):
#   1. Clean repository `xtask check-deps --json` passes (exit 0, ok=true).
#   2. Generated ADR `docs/adr/spark-routes-not-taken.md` is current under
#      `xtask check-generated --generator spark-routes-not-taken --json` and linked in README.md.
#   3. Every fixture workspace under `tests/fixtures/deps/*/fixture.toml` is materialized
#      offline into scratch (local directory registry, zero network), lockfile-generated,
#      and checked with `xtask check-deps --json`:
#        - core_wgpu              -> exit 2, rule=core.forbidden-package (ROUTE-SPARK-WGPU)
#        - core_transitive_cudarc -> exit 2, rule=core.forbidden-package (frob-core -> helper -> cudarc)
#        - core_pyo3              -> exit 2, rule=L-5.python-outside-bindings
#        - core_gpu_links         -> exit 2, rule=spark.gpu-links (mystery-accel, links="cuda")
#        - metal_direct_binding   -> exit 2, rule=spark.metal-direct-binding (ROUTE-SPARK-DIRECT-METAL)
#        - cuda_caret_pin         -> exit 2, rule=spark.cuda-pin-not-exact (=0.19.9)
#        - cuda_exact_pin_ok      -> exit 0, ok=true (positive control)
#
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (COMMON.md 9b).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

e2e_init "spark_deps_policy" "N21c-24" "$@"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] spark_deps_policy.sh\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"

XTASK_BIN="${FROB_XTASK_BIN:-}"
if [ -z "${XTASK_BIN}" ] || [ ! -x "${XTASK_BIN}" ]; then
  XTASK_TARGET_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/spark_deps_policy_xtask}"
  mkdir -p "${XTASK_TARGET_DIR}"
  CARGO_TARGET_DIR="${XTASK_TARGET_DIR}" cargo build \
    --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" \
    --offline -j 2 -p xtask --bin xtask >&2
  XTASK_BIN="${XTASK_TARGET_DIR}/debug/xtask"
fi

FIXTURES_ROOT="${E2E_REPO_ROOT}/tests/fixtures/deps"

# ---------------------------------------------------------------------------
# Step 1: Clean repository check-deps (expect exit 0, ok=true)
# ---------------------------------------------------------------------------
e2e_step "clean_repo" "Verify xtask check-deps passes on the clean live repository"
e2e_cmd --name "xtask_check_deps_repo" --expect-exit "0,2" -- \
  "${XTASK_BIN}" check-deps --root "${E2E_REPO_ROOT}" --json
e2e_assert_eq "repo_check_deps_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "repo_check_deps_ok" "/ok" "true"

# ---------------------------------------------------------------------------
# Step 2: Generated routes record current & linked from README.md
# ---------------------------------------------------------------------------
e2e_step "routes_record" "Verify docs/adr/spark-routes-not-taken.md is current and linked from README.md"
e2e_cmd --name "xtask_check_generated_routes" --expect-exit "0,2" -- \
  "${XTASK_BIN}" check-generated --root "${E2E_REPO_ROOT}" --generator spark-routes-not-taken --json
e2e_assert_eq "routes_generated_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "routes_generated_ok" "/ok" "true"
e2e_assert_file "routes_doc_exists" "${E2E_REPO_ROOT}/docs/adr/spark-routes-not-taken.md"
_linked="no"
if grep -Fq "docs/adr/spark-routes-not-taken.md" "${E2E_REPO_ROOT}/README.md"; then
  _linked="yes"
fi
e2e_assert_eq "readme_links_routes_doc" "${_linked}" "yes"

# ---------------------------------------------------------------------------
# Steps 3..N: Materialize and check every fixture under tests/fixtures/deps/
# ---------------------------------------------------------------------------
FIXTURES_TOTAL=0
VIOLATIONS_CAUGHT=0

_fixture_list="$(find "${FIXTURES_ROOT}" -mindepth 2 -maxdepth 2 -name 'fixture.toml' | LC_ALL=C sort)"

while IFS= read -r _ftoml; do
  [ -n "${_ftoml}" ] || continue
  FIXTURES_TOTAL=$((FIXTURES_TOTAL + 1))

  _meta="$(python3 - "${_ftoml}" "${E2E_WORK_DIR}/fixtures" <<'PY'
import pathlib, sys, tomllib

ftoml = pathlib.Path(sys.argv[1])
work_root = pathlib.Path(sys.argv[2])
cfg = tomllib.loads(ftoml.read_text(encoding="utf-8"))

cid = cfg["case_id"]
ws_kind = cfg["workspace_kind"]
base = work_root / cid
repo = base / "repo"
reg = base / "local-reg"
(base / ".cargo").mkdir(parents=True, exist_ok=True)
repo.mkdir(parents=True, exist_ok=True)
reg.mkdir(parents=True, exist_ok=True)

(base / ".cargo" / "config.toml").write_text(
    f'[source.crates-io]\nreplace-with = "local-reg"\n\n[source.local-reg]\ndirectory = "{reg.resolve()}"\n',
    encoding="utf-8",
)

# Registry stub crate
reg_name = cfg["reg_crate_name"]
reg_ver = cfg["reg_crate_version"]
reg_links = cfg.get("reg_crate_links", "")
rdir = reg / f"{reg_name}-{reg_ver}"
(rdir / "src").mkdir(parents=True, exist_ok=True)
reg_manifest = (
    f'[workspace]\n\n[package]\nname = "{reg_name}"\nversion = "{reg_ver}"\nedition = "2021"\n'
)
if reg_links:
    reg_manifest += f'links = "{reg_links}"\n'
    (rdir / "build.rs").write_text("fn main() {}\n", encoding="utf-8")
(rdir / "Cargo.toml").write_text(reg_manifest, encoding="utf-8")
(rdir / "src" / "lib.rs").write_text("// synthetic fixture registry crate\n", encoding="utf-8")
(rdir / ".cargo-checksum.json").write_text('{"files":{}}\n', encoding="utf-8")

# Root core workspace
if ws_kind in ("spark-cuda", "spark-metal"):
    (repo / "Cargo.toml").write_text(
        '[workspace]\nresolver = "3"\nmembers = ["crates/*"]\nexclude = ["spark"]\n',
        encoding="utf-8",
    )
    core_dir = repo / "crates" / "frob-core"
    (core_dir / "src").mkdir(parents=True, exist_ok=True)
    (core_dir / "Cargo.toml").write_text(
        '[package]\nname = "frob-core"\nversion = "0.0.1"\nedition = "2024"\n\n[package.metadata.frob]\nlayer = 0\nrank = 1\n',
        encoding="utf-8",
    )
    (core_dir / "src" / "lib.rs").write_text("// core stub\n", encoding="utf-8")
else:
    (repo / "Cargo.toml").write_text(
        '[workspace]\nresolver = "3"\nmembers = ["crates/*"]\n',
        encoding="utf-8",
    )

# Optional transitive sibling helper
if ws_kind == "core-transitive":
    hdir = base / "helper"
    (hdir / "src").mkdir(parents=True, exist_ok=True)
    (hdir / "Cargo.toml").write_text(
        f'[workspace]\n\n[package]\nname = "helper"\nversion = "0.1.0"\nedition = "2021"\n\n[dependencies]\n{reg_name} = "={reg_ver}"\n',
        encoding="utf-8",
    )
    (hdir / "src" / "lib.rs").write_text("// synthetic helper crate\n", encoding="utf-8")

# Target member crate (core or spark annex)
mdir = repo / cfg["member_dir"]
(mdir / "src").mkdir(parents=True, exist_ok=True)
ws_prefix = "[workspace]\n\n" if ws_kind in ("spark-cuda", "spark-metal") else ""
m_toml = (
    f'{ws_prefix}[package]\nname = "{cfg["member_name"]}"\nversion = "0.0.1"\nedition = "2024"\n\n'
    f'[package.metadata.frob]\nlayer = {cfg["member_layer"]}\nrank = 1\n\n'
    f'[dependencies]\n{cfg["member_dep_toml"]}\n'
)
(mdir / "Cargo.toml").write_text(m_toml, encoding="utf-8")
(mdir / "src" / "lib.rs").write_text("// synthetic target crate\n", encoding="utf-8")

# Stack lock
lock_text = 'toolchain = "nightly-2026-08-31"\n\n' + cfg.get("stack_lock_extra", "")
(repo / "franken-stack.lock").write_text(lock_text, encoding="utf-8")

lock_ws = mdir if ws_kind in ("spark-cuda", "spark-metal") else repo
print(
    "\t".join(
        [
            cid,
            str(base),
            str(repo),
            str(lock_ws),
            str(cfg["expected_exit"]),
            cfg["expected_rule"] or "-",
            cfg["expected_substring"] or "-",
        ]
    )
)
PY
)"

  IFS=$'\t' read -r _cid _base _repo _lock_ws _exp_exit _exp_rule _exp_sub <<EOF
${_meta}
EOF
  [ "${_exp_rule}" = "-" ] && _exp_rule=""
  [ "${_exp_sub}" = "-" ] && _exp_sub=""

  e2e_step "fixture_${_cid}" "Check fixture workspace ${_cid} (expected exit=${_exp_exit}, rule=${_exp_rule:-none})"

  e2e_cmd --name "gen_lock_core_${_cid}" -- \
    cargo generate-lockfile --offline --config "${_base}/.cargo/config.toml" --manifest-path "${_repo}/Cargo.toml"
  e2e_assert_eq "gen_lock_core_exit_${_cid}" "${E2E_LAST_EXIT}" "0"

  if [ "${_lock_ws}" != "${_repo}" ]; then
    e2e_cmd --name "gen_lock_annex_${_cid}" -- \
      cargo generate-lockfile --offline --config "${_base}/.cargo/config.toml" --manifest-path "${_lock_ws}/Cargo.toml"
    e2e_assert_eq "gen_lock_annex_exit_${_cid}" "${E2E_LAST_EXIT}" "0"
  fi

  if [ "${_exp_exit}" = "0" ]; then
    e2e_cmd --name "check_deps_${_cid}" --expect-exit "0,2" -- \
      "${XTASK_BIN}" check-deps --root "${_repo}" --json
    e2e_assert_eq "fixture_exit_${_cid}" "${E2E_LAST_EXIT}" "0"
    e2e_assert_json "fixture_ok_${_cid}" "/ok" "true"
  else
    e2e_expect_caught "NC-N21c-24-${_cid}" --nc "NC-N21c-24-${_cid}" -- \
      "${XTASK_BIN}" check-deps --root "${_repo}" --json
    _parsed="$(python3 - "${E2E_LAST_STDOUT}" "${_exp_rule}" "${_exp_sub}" <<'PY'
import json, pathlib, sys

doc = json.loads(pathlib.Path(sys.argv[1]).read_text(encoding="utf-8"))
want_rule = sys.argv[2]
want_sub = sys.argv[3]
matched_rule = "NONE"
matched_path = "NONE"
for f in doc.get("findings", []):
    if f.get("rule") == want_rule and (not want_sub or want_sub in f.get("message", "") or want_sub in f.get("subject", "")):
        matched_rule = f.get("rule") or "NONE"
        matched_path = f.get("subject") or "NONE"
        break
print(f"{matched_rule}\t{matched_path}")
PY
)"
    IFS=$'\t' read -r _got_rule _got_path <<EOF
${_parsed}
EOF
    e2e_metric "rule_${_cid}" "${_got_rule}" "rule"
    e2e_metric "dep_path_${_cid}" "${_got_path}" "path"
    e2e_assert_eq "exit_${_cid}" "${E2E_LAST_EXIT}" "${_exp_exit}" --nc "NC-N21c-24-${_cid}"
    e2e_assert_eq "rule_match_${_cid}" "${_got_rule}" "${_exp_rule}" --nc "NC-N21c-24-${_cid}"
    if [ "${E2E_LAST_EXIT}" = "${_exp_exit}" ] && [ "${_got_rule}" = "${_exp_rule}" ]; then
      VIOLATIONS_CAUGHT=$((VIOLATIONS_CAUGHT + 1))
    fi
  fi
done <<EOF
${_fixture_list}
EOF

# ---------------------------------------------------------------------------
# Final summary metrics
# ---------------------------------------------------------------------------
e2e_step "summary_metrics" "Verify all six planted violations were caught and positive control passed"
e2e_metric "fixtures_checked" "${FIXTURES_TOTAL}" "count" "==" "7"
e2e_metric "violations_caught" "${VIOLATIONS_CAUGHT}" "count" "==" "6"
e2e_assert_eq "all_violations_caught" "${VIOLATIONS_CAUGHT}" "6"
