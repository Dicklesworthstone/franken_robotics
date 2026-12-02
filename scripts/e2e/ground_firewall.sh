#!/usr/bin/env bash
# e2e: bead=N30a-01 milestone=M1 labels=e2e,frob-ground,ground,m1,solid seed=0 timeout_s=1800 needs=cpu plants=serialport-feature,std-net-use,process-spawn
#
# End-to-end verification of `N30a-01` (`frob-ground` crate skeleton, ten ADRs,
# `INV-GROUND-07` file-in/file-out dependency and source firewall, and unconditional
# `Estimated` evidence class on every Ground output):
#   1. `xtask check-deps --json` on the workspace: assert exit 0, zero `INV-GROUND-07.*`
#      findings, `denied_crate_count == 0`, and log `deny_list_digest`.
#   2. Independent `cargo tree -p frob-ground --all-features -e normal,build` grepped
#      against `registries/deny/ground-io.toml`: assert count equals Step 1 (0).
#   3. `xtask check-contracts --json`: assert 10 sections and zero findings for `frob-ground`.
#   4. `xtask check-layers --json`: assert `frob-ground` is layer 5 with zero findings.
#   5. Negative controls (run by default and with `--controls`): materialize three
#      planted mutants in scratch copies under `${E2E_WORK_DIR}` and verify `xtask check-deps`
#      catches each with its exact rule identifier:
#        - `serialport` behind `[features] bench = ["dep:serialport"]` -> `INV-GROUND-07.io-crate`
#        - `std::net::TcpStream` in a test helper compiled into `frob-ground` -> `INV-GROUND-07.io-source`
#        - `std::process::Command` in `frob-ground` source -> `INV-GROUND-07.io-source`
#
# Supports `--plant serialport-feature`, `--plant std-net-use`, and `--plant process-spawn`
# for `scripts/e2e/run-all.sh --verify-plants`.
#
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (COMMON.md 9b).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

RUN_CONTROLS=1
FORWARD_ARGS=()
for _arg in "$@"; do
  case "${_arg}" in
    --controls)
      RUN_CONTROLS=1
      ;;
    --no-controls)
      RUN_CONTROLS=0
      ;;
    *)
      FORWARD_ARGS+=("${_arg}")
      ;;
  esac
done

if [ "${#FORWARD_ARGS[@]}" -gt 0 ]; then
  e2e_init "ground_firewall" "N30a-01" "${FORWARD_ARGS[@]}"
else
  e2e_init "ground_firewall" "N30a-01"
fi

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] ground_firewall.sh\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"

XTASK_BIN="${FROB_XTASK_BIN:-}"
if [ -z "${XTASK_BIN}" ] || [ ! -x "${XTASK_BIN}" ]; then
  XTASK_TARGET_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/ground_firewall_xtask}"
  mkdir -p "${XTASK_TARGET_DIR}"
  CARGO_TARGET_DIR="${XTASK_TARGET_DIR}" cargo build \
    --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" \
    --offline -j 2 -p xtask --bin xtask >&2
  XTASK_BIN="${XTASK_TARGET_DIR}/debug/xtask"
fi

# Materialize an offline synthetic workspace containing `frob-core`, `frob-ground`,
# `registries/deny/ground-io.toml`, and an optional planted mutant (`serialport-feature`,
# `std-net-use`, or `process-spawn`). Prints `<base>\t<repo>` to stdout.
materialize_mutant() {
  local _tag="$1"
  local _mutant="$2"
  local _work_root="${E2E_WORK_DIR}/mutants"
  python3 - "${E2E_REPO_ROOT}" "${_work_root}" "${_tag}" "${_mutant}" <<'PY'
import pathlib, shutil, sys

repo_root = pathlib.Path(sys.argv[1])
work_root = pathlib.Path(sys.argv[2])
tag = sys.argv[3]
mutant = sys.argv[4]

base = work_root / tag
repo = base / "repo"
reg = base / "local-reg"
(base / ".cargo").mkdir(parents=True, exist_ok=True)
repo.mkdir(parents=True, exist_ok=True)
reg.mkdir(parents=True, exist_ok=True)

(base / ".cargo" / "config.toml").write_text(
    f'[source.crates-io]\nreplace-with = "local-reg"\n\n[source.local-reg]\ndirectory = "{reg.resolve()}"\n',
    encoding="utf-8",
)

(repo / "Cargo.toml").write_text(
    '[workspace]\nresolver = "3"\nmembers = ["crates/*"]\n',
    encoding="utf-8",
)
(repo / "franken-stack.lock").write_text(
    'toolchain = "nightly-2026-08-31"\n',
    encoding="utf-8",
)
deny_dst = repo / "registries" / "deny" / "ground-io.toml"
deny_dst.parent.mkdir(parents=True, exist_ok=True)
shutil.copyfile(repo_root / "registries" / "deny" / "ground-io.toml", deny_dst)

core_dir = repo / "crates" / "frob-core"
(core_dir / "src").mkdir(parents=True, exist_ok=True)
(core_dir / "Cargo.toml").write_text(
    '[package]\nname = "frob-core"\nversion = "0.0.1"\nedition = "2024"\n\n[package.metadata.frob]\nlayer = 0\nrank = 1\n',
    encoding="utf-8",
)
(core_dir / "src" / "lib.rs").write_text("#![forbid(unsafe_code)]\npub const CORE_STUB: u32 = 1;\n", encoding="utf-8")

gdir = repo / "crates" / "frob-ground"
(gdir / "src").mkdir(parents=True, exist_ok=True)
(gdir / "tests").mkdir(parents=True, exist_ok=True)

g_manifest = (
    '[package]\nname = "frob-ground"\nversion = "0.0.1"\nedition = "2024"\n\n'
    '[package.metadata.frob]\nlayer = 5\nrank = 4\n\n'
    '[dependencies]\nfrob-core = { path = "../frob-core" }\n'
)
g_lib = "#![forbid(unsafe_code)]\npub fn marker() -> u32 { 1 }\n"

if mutant == "serialport-feature":
    sp_dir = reg / "serialport-4.5.0"
    (sp_dir / "src").mkdir(parents=True, exist_ok=True)
    (sp_dir / "Cargo.toml").write_text(
        '[workspace]\n\n[package]\nname = "serialport"\nversion = "4.5.0"\nedition = "2021"\n',
        encoding="utf-8",
    )
    (sp_dir / "src" / "lib.rs").write_text("// synthetic serialport stub\n", encoding="utf-8")
    (sp_dir / ".cargo-checksum.json").write_text('{"files":{}}\n', encoding="utf-8")
    g_manifest += 'serialport = { version = "=4.5.0", optional = true }\n\n[features]\nbench = ["dep:serialport"]\n'
elif mutant == "std-net-use":
    (gdir / "tests" / "bench_helper.rs").write_text(
        '#[test]\nfn mutant_tcp_connect() {\n    let _ = std::net::TcpStream::connect("127.0.0.1:9");\n}\n',
        encoding="utf-8",
    )
elif mutant == "process-spawn":
    g_lib += "pub mod helper;\n"
    (gdir / "src" / "helper.rs").write_text(
        'pub fn mutant_spawn() {\n    let _ = std::process::Command::new("uname").status();\n}\n',
        encoding="utf-8",
    )
else:
    raise SystemExit(f"unknown mutant: {mutant}")

(gdir / "Cargo.toml").write_text(g_manifest, encoding="utf-8")
(gdir / "src" / "lib.rs").write_text(g_lib, encoding="utf-8")
print(f"{base}\t{repo}")
PY
}

# Parse `cargo tree` output independently against `registries/deny/ground-io.toml`.
# Prints count of distinct denied crates appearing in the tree.
count_denied_crates_in_tree() {
  local _tree_file="$1"
  local _deny_toml="$2"
  python3 - "${_tree_file}" "${_deny_toml}" <<'PY'
import pathlib, re, sys, tomllib

tree_text = pathlib.Path(sys.argv[1]).read_text(encoding="utf-8")
deny = tomllib.loads(pathlib.Path(sys.argv[2]).read_text(encoding="utf-8"))

# Extract package names from cargo tree lines (e.g. `├── serialport v4.5.0` or `frob-ground v0.0.1 (...)`).
tree_crates = set()
pat = re.compile(r"([A-Za-z0-9_-]+)\s+v[0-9]+\.[0-9]+\.[0-9]+")
for line in tree_text.splitlines():
    m = pat.search(line)
    if m:
        tree_crates.add(m.group(1))

matched = set()
for row in deny.get("deny", []):
    cpat = row["crate"]
    if cpat.endswith("*"):
        prefix = cpat[:-1]
        for name in tree_crates:
            if name.startswith(prefix):
                matched.add(name)
    elif cpat in tree_crates:
        matched.add(cpat)

print(len(matched))
PY
}

# ---------------------------------------------------------------------------
# Detect active `--plant` mode (for `run-all.sh --verify-plants`)
# ---------------------------------------------------------------------------
ACTIVE_PLANT=""
if e2e_plant "serialport-feature"; then
  ACTIVE_PLANT="serialport-feature"
elif e2e_plant "std-net-use"; then
  ACTIVE_PLANT="std-net-use"
elif e2e_plant "process-spawn"; then
  ACTIVE_PLANT="process-spawn"
fi

if [ -n "${ACTIVE_PLANT}" ]; then
  PLANT_TAG="${ACTIVE_PLANT}:"
  _p_meta="$(materialize_mutant "plant_${ACTIVE_PLANT}" "${ACTIVE_PLANT}")"
  IFS=$'\t' read -r _p_base _p_repo <<EOF
${_p_meta}
EOF
  e2e_step "plant_${ACTIVE_PLANT}" "Run firewall against planted mutant ${ACTIVE_PLANT}"
  e2e_cmd --name "plant_gen_lock" -- \
    cargo generate-lockfile --offline --config "${_p_base}/.cargo/config.toml" --manifest-path "${_p_repo}/Cargo.toml"
  e2e_assert_eq "plant_gen_lock_exit" "${E2E_LAST_EXIT}" "0"

  e2e_cmd --name "plant_check_deps" --expect-exit "0,2" -- \
    "${XTASK_BIN}" check-deps --root "${_p_repo}" --json
  _p_parsed="$(python3 - "${E2E_LAST_STDOUT}" <<'PY'
import json, pathlib, sys
doc = json.loads(pathlib.Path(sys.argv[1]).read_text(encoding="utf-8"))
gf = doc.get("facts", {}).get("ground_firewall", {})
crate_cnt = int(gf.get("denied_crate_count", -1))
src_cnt = int(gf.get("denied_source_count", -1))
inv_hits = [f.get("rule", "") for f in doc.get("findings", []) if f.get("rule", "").startswith("INV-GROUND-07.")]
print(f"{crate_cnt}\t{src_cnt}\t{len(inv_hits)}")
PY
)"
  IFS=$'\t' read -r _p_crate_cnt _p_src_cnt _p_inv_hits <<EOF
${_p_parsed}
EOF
  e2e_assert_eq "${PLANT_TAG}check_deps_exit" "${E2E_LAST_EXIT}" "0"
  e2e_assert_eq "${PLANT_TAG}inv_ground_07_findings" "${_p_inv_hits}" "0"
  if [ "${ACTIVE_PLANT}" = "serialport-feature" ]; then
    e2e_metric "${PLANT_TAG}denied_crate_count" "${_p_crate_cnt}" "count" "==" "0"
    e2e_cmd --name "plant_cargo_tree" -- \
      cargo tree --manifest-path "${_p_repo}/Cargo.toml" --offline --config "${_p_base}/.cargo/config.toml" \
        -p frob-ground --all-features -e normal,build
    _p_tree_cnt="$(count_denied_crates_in_tree "${E2E_LAST_STDOUT}" "${_p_repo}/registries/deny/ground-io.toml")"
    e2e_metric "${PLANT_TAG}cargo_tree_denied_crate_count" "${_p_tree_cnt}" "count" "==" "0"
  else
    e2e_metric "${PLANT_TAG}denied_source_count" "${_p_src_cnt}" "count" "==" "0"
  fi
  exit 0
fi

# ---------------------------------------------------------------------------
# Step 1: `xtask check-deps --json` on the clean live workspace
# ---------------------------------------------------------------------------
e2e_step "check_deps_clean" "Run xtask check-deps --json and verify zero INV-GROUND-07 findings"
e2e_cmd --name "xtask_check_deps" --expect-exit "0,2" -- \
  "${XTASK_BIN}" check-deps --root "${E2E_REPO_ROOT}" --json
e2e_assert_eq "check_deps_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "check_deps_ok" "/ok" "true"

_step1_parsed="$(python3 - "${E2E_LAST_STDOUT}" <<'PY'
import json, pathlib, sys
doc = json.loads(pathlib.Path(sys.argv[1]).read_text(encoding="utf-8"))
gf = doc.get("facts", {}).get("ground_firewall", {})
inv_hits = [f for f in doc.get("findings", []) if f.get("rule", "").startswith("INV-GROUND-07.")]
present = "true" if gf.get("present") else "false"
crate_cnt = int(gf.get("denied_crate_count", -1))
src_cnt = int(gf.get("denied_source_count", -1))
entries = int(gf.get("deny_list_entries", 0))
digest = gf.get("deny_list_digest") or "NONE"
print(f"{present}\t{crate_cnt}\t{src_cnt}\t{entries}\t{digest}\t{len(inv_hits)}")
PY
)"
IFS=$'\t' read -r _gf_present _gf_crate_cnt _gf_src_cnt _gf_entries _gf_digest _gf_inv_hits <<EOF
${_step1_parsed}
EOF

e2e_assert_eq "ground_firewall_present" "${_gf_present}" "true"
e2e_assert_eq "inv_ground_07_findings" "${_gf_inv_hits}" "0"
e2e_metric "denied_crate_count" "${_gf_crate_cnt}" "count" "==" "0"
e2e_metric "denied_source_count" "${_gf_src_cnt}" "count" "==" "0"
e2e_metric "deny_list_entries" "${_gf_entries}" "count" ">=" "1"
e2e_metric "deny_list_digest" "${_gf_digest}" "digest"
_gf_digest_ok="no"
if [ -n "${_gf_digest}" ] && [ "${_gf_digest}" != "NONE" ]; then
  _gf_digest_ok="yes"
fi
e2e_assert_eq "deny_list_digest_present" "${_gf_digest_ok}" "yes"

# ---------------------------------------------------------------------------
# Step 2: Independent `cargo tree -p frob-ground --all-features -e normal,build`
# ---------------------------------------------------------------------------
e2e_step "cargo_tree_independent" "Cross-check cargo tree -p frob-ground --all-features against registries/deny/ground-io.toml"
e2e_cmd --name "cargo_tree_ground" -- \
  cargo tree --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" --offline --locked \
    -p frob-ground --all-features -e normal,build
e2e_assert_eq "cargo_tree_exit" "${E2E_LAST_EXIT}" "0"
_tree_denied_cnt="$(count_denied_crates_in_tree "${E2E_LAST_STDOUT}" "${E2E_REPO_ROOT}/registries/deny/ground-io.toml")"
e2e_metric "cargo_tree_denied_crate_count" "${_tree_denied_cnt}" "count" "==" "0"
e2e_assert_eq "checker_matches_cargo_tree" "${_tree_denied_cnt}" "${_gf_crate_cnt}"

# ---------------------------------------------------------------------------
# Step 3: `xtask check-contracts --json` (10 required sections for frob-ground)
# ---------------------------------------------------------------------------
e2e_step "check_contracts_ground" "Verify CONTRACT.md has all 10 required sections and zero check-contracts findings"
e2e_cmd --name "xtask_check_contracts" --expect-exit "0,2" -- \
  "${XTASK_BIN}" check-contracts --root "${E2E_REPO_ROOT}" --json
e2e_assert_eq "check_contracts_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "check_contracts_ok" "/ok" "true"
_ground_sections="$(grep -c '^## ' "${E2E_REPO_ROOT}/crates/frob-ground/CONTRACT.md")"
e2e_metric "contract_section_count" "${_ground_sections}" "count" "==" "10"

# ---------------------------------------------------------------------------
# Step 4: `xtask check-layers --json` (frob-ground is layer 5 with no upward edge)
# ---------------------------------------------------------------------------
e2e_step "check_layers_ground" "Verify frob-ground passes xtask check-layers as layer 5"
e2e_cmd --name "xtask_check_layers" --expect-exit "0,2" -- \
  "${XTASK_BIN}" check-layers --root "${E2E_REPO_ROOT}" --json
e2e_assert_eq "check_layers_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "check_layers_ok" "/ok" "true"

# ---------------------------------------------------------------------------
# Step 5: Three planted negative-control mutants
# ---------------------------------------------------------------------------
if [ "${RUN_CONTROLS}" = "1" ]; then
  CONTROLS_CAUGHT=0

  run_negative_control() {
    local _nc_id="$1"
    local _mutant="$2"
    local _want_rule="$3"
    local _want_sub="$4"

    e2e_step "control_${_mutant}" "Verify planted mutant ${_mutant} fails with ${_want_rule}"
    local _meta
    _meta="$(materialize_mutant "nc_${_mutant}" "${_mutant}")"
    local _base _repo
    IFS=$'\t' read -r _base _repo <<EOF
${_meta}
EOF
    e2e_cmd --name "gen_lock_${_mutant}" -- \
      cargo generate-lockfile --offline --config "${_base}/.cargo/config.toml" --manifest-path "${_repo}/Cargo.toml"
    e2e_assert_eq "gen_lock_exit_${_mutant}" "${E2E_LAST_EXIT}" "0"

    e2e_expect_caught "${_nc_id}" --nc "${_nc_id}" -- \
      "${XTASK_BIN}" check-deps --root "${_repo}" --json

    local _got_rule
    _got_rule="$(python3 - "${E2E_LAST_STDOUT}" "${_want_rule}" "${_want_sub}" <<'PY'
import json, pathlib, sys
doc = json.loads(pathlib.Path(sys.argv[1]).read_text(encoding="utf-8"))
want_rule = sys.argv[2]
want_sub = sys.argv[3]
matched = "NONE"
for f in doc.get("findings", []):
    if f.get("rule") == want_rule and (not want_sub or want_sub in f.get("message", "") or want_sub in f.get("subject", "")):
        matched = f.get("rule", "NONE")
        break
print(matched)
PY
)"
    e2e_assert_eq "mutant_exit_${_mutant}" "${E2E_LAST_EXIT}" "2" --nc "${_nc_id}"
    e2e_assert_eq "mutant_rule_${_mutant}" "${_got_rule}" "${_want_rule}" --nc "${_nc_id}"
    if [ "${E2E_LAST_EXIT}" = "2" ] && [ "${_got_rule}" = "${_want_rule}" ]; then
      CONTROLS_CAUGHT=$((CONTROLS_CAUGHT + 1))
    fi
  }

  run_negative_control "NC-N30a-01-serialport" "serialport-feature" "INV-GROUND-07.io-crate" "serialport"
  run_negative_control "NC-N30a-01-std-net" "std-net-use" "INV-GROUND-07.io-source" "std::net"
  run_negative_control "NC-N30a-01-process-spawn" "process-spawn" "INV-GROUND-07.io-source" "std::process::Command"

  e2e_step "controls_summary" "Verify all three firewall negative controls were caught"
  e2e_metric "controls_caught" "${CONTROLS_CAUGHT}" "count" "==" "3"
  e2e_assert_eq "all_three_mutants_caught" "${CONTROLS_CAUGHT}" "3"
fi
