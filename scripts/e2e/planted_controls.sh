#!/usr/bin/env bash
# e2e: bead=RC2-43 milestone=M0 labels=honesty,m0,reality-check,solid,test gates=GATE-GAUNT-01 seed=0 timeout_s=1800 needs=cpu plants=misspelled-id,noop-defect,broken-baseline,product-planted
#
# End-to-end verification of RC2-43 (runtime FROB_PLANTED=<crate>/<id> defect selection):
#   1. Product-binary hygiene: `cargo tree -e features` shows neither `planted` nor
#      `conformance` in any product binary (frob, frobd, frob-mcp, frob-verify), and if
#      FROB_BIN is provided, `strings` finds no planted `nc-`/`cx-` defect id in it.
#   2. One-build crate table (`frob-lie`, `--test laws_c01`): compiles the test binary ONCE
#      with `--features planted`, then runs baseline + every C-01 defect process concurrently
#      (up to 8 jobs) and emits the caught/missed/stale/baseline-failed table + wall time.
#   3. Outcome & negative-control matrix (`planted_defects`): proves caught, missed (no-op),
#      stale (unregistered), baseline-failed (broken test), misspelled-id (error exit 97,
#      never an outcome), evidence/receipt tagging, and release-build refusal.
#
# Compatible with Bash 3.2 (macOS) and Linux. Never deletes files or directories (Rule 6).
# Builds no product binaries; accepts FROB_BIN when provided.

set -euo pipefail

# ---------------------------------------------------------------------------
# Pure build-free helpers (sourceable with FROB_E2E_LIB_ONLY=1 for self-test)
# ---------------------------------------------------------------------------

# Both the trial runner and the product check must see the same ids and aliases.
_planted_catalog() {
  python3 -B - "$@" <<'PY'
import os, pathlib, re, subprocess, sys

crates = pathlib.Path(sys.argv[1]) / "crates"

def catalog(path):
    text = re.sub(r"//.*", "", path.read_text(encoding="utf-8"))
    # Covers both Catalog::new(...) and frob-cert's Catalog { ... }.
    declaration = re.search(r"pub\s+const\s+CATALOG\s*:\s*Catalog\s*=(.*?);", text, re.S)
    if not declaration:
        raise SystemExit(f"CATALOG not found in {path}")
    body = declaration.group(1)
    ids = re.search(r"&\[(.*?)\]", body, re.S)
    if not ids:
        raise SystemExit(f"missing ids in {path}")
    aliases = re.findall(r'\(\s*"([^"]+)"\s*,\s*"([^"]+)"\s*\)', body)
    return re.findall(r'"([^"]+)"', ids.group(1)), aliases

if sys.argv[2] == "--scan-binary":
    binary = pathlib.Path(sys.argv[3]).resolve()
    if not binary.is_file() or not os.access(binary, os.X_OK):
        raise SystemExit(f"expected an executable product binary: {binary}")
    names = set()
    for path in crates.glob("*/src/planted.rs"):
        ids, aliases = catalog(path)
        names.update(name.encode() for name in ids + [a for a, _ in aliases]
                     if name.startswith(("nc-", "cx-")))
    if not names:
        raise SystemExit("no planted defect names to check")
    # A Rust binary may store adjacent literals without delimiters. Look up
    # complete catalog ids even in the middle of a longer strings record.
    data = subprocess.check_output(["strings", "-a", str(binary)])
    if not data.strip():
        raise SystemExit(f"no strings read from {binary}")
    hits = {name for name in names if name in data}
    # Keep rejecting standalone numeric ids from older catalogs too.
    hits.update(re.findall(rb"(?<![A-Za-z0-9_-])(?:nc|cx)-[0-9]{3,4}(?![A-Za-z0-9_-])", data))
    for hit in sorted(hits):
        print(hit.decode())
    sys.exit(int(bool(hits)))

ids, aliases = catalog(crates / sys.argv[2] / "src" / "planted.rs")
for i in ids:
    print(f"id\t{i}\t{i}")
for a, b in aliases:
    print(f"alias\t{a}\t{b}")
PY
}

# Emit <kind>\t<id>\t<target> for one converted crate.
_enumerate_planted_crate_catalog() {
  _planted_catalog "$1" "$2"
}

# Classify one baseline+mutant process pair into RC2-43's outcome vocabulary:
#   error:invalid-exit-97 | baseline-failed | caught | missed | stale
_classify_planted_outcome() {
  local base_rc="$1" base_zero="$2" mut_rc="$3" mut_zero="$4"
  if [ "${base_rc}" = "97" ] || [ "${mut_rc}" = "97" ]; then
    printf 'error:invalid-exit-97\n'
  elif [ "${base_rc}" != "0" ]; then
    printf 'baseline-failed\n'
  elif [ "${base_zero}" = "1" ] || [ "${mut_zero}" = "1" ]; then
    printf 'stale\n'
  elif [ "${mut_rc}" != "0" ]; then
    printf 'caught\n'
  else
    printf 'missed\n'
  fi
}

# A failed strings command must never be counted as a clean binary.
_check_binary_strings_clean() {
  _planted_catalog "$2" --scan-binary "$1"
}

# Inspect `cargo tree -e features` text for forbidden `planted` or `conformance` features.
_tree_has_forbidden_features() {
  local tree_file="$1"
  grep -Eq '\bfeature "(planted|conformance)"' "${tree_file}"
}

# Read 1-minute load average portably on macOS and Linux.
_read_load_avg_1m() {
  if [ -r /proc/loadavg ]; then
    awk '{print $1}' /proc/loadavg
  else
    uptime | awk -F'load averages?: ' '{print $2}' | awk -F'[, ]+' '{print $1}'
  fi
}

# Current monotonic-ish milliseconds via python3 (portable Bash 3.2 + Linux).
_now_ms() {
  python3 -B -c 'import time; print(int(time.time() * 1000))'
}

if [ "${FROB_E2E_LIB_ONLY:-0}" = "1" ]; then
  return 0 2>/dev/null || exit 0
fi

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

# Parse optional CLI flags before e2e_init.
while [ "$#" -gt 0 ]; do
  case "$1" in
    --dry-run)
      export E2E_DRY_RUN=1
      shift
      ;;
    --verify-plants)
      export E2E_VERIFY_PLANTS=1
      shift
      ;;
    *)
      break
      ;;
  esac
done

e2e_init "planted_controls" "RC2-43" "$@"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] step 1 (product_hygiene): cargo tree -e features on frob, frobd, frob-mcp, frob-verify + optional FROB_BIN strings scan\n'
  printf '[dry-run] step 2 (one_build_crate_table): single cargo test --no-run on frob-lie --features planted --test laws_c01, then concurrent baseline+mutant table\n'
  printf '[dry-run] step 3 (outcome_matrix): caught, missed, stale, baseline-failed, misspelled-id (exit 97), evidence tagging, release refusal\n'
  exit 77
fi

# Self-contained --verify-plants loop when invoked directly on the script.
if [ "${E2E_VERIFY_PLANTS:-0}" = "1" ] && [ -z "${E2E_PLANT_FAILURE:-}" ]; then
  e2e_step "verify_plants" "Run every RC2-43 negative-control plant and require each to be caught"
  for _plant in misspelled-id noop-defect broken-baseline product-planted; do
    e2e_expect_caught "plant_${_plant}" --gate "GATE-GAUNT-01" -- \
      env "E2E_PLANT_FAILURE=${_plant}" "E2E_VERIFY_PLANTS=0" \
      bash "${SCRIPT_DIR}/planted_controls.sh"
  done
  exit 0
fi

frob_disk_preflight "${E2E_WORK_DIR}" "2"
e2e_gate "GATE-GAUNT-01"

MANIFEST="${E2E_REPO_ROOT}/Cargo.toml"
CARGO_DIR="$(frob_target_dir "frob-rc2-43-e2e-${E2E_RUN_ID}")"
mkdir -p "${CARGO_DIR}"
frob_disk_preflight "${CARGO_DIR}" "6"
export CARGO_TARGET_DIR="${CARGO_DIR}"
export CARGO_BUILD_BUILD_DIR="${CARGO_DIR}"
export FROB_TEST_SEED="${E2E_SEED:-0}"

WALL_START_MS="$(_now_ms)"
BUILDS_COUNT=0
PROCESSES_COUNT=0
CAUGHT_COUNT=0
MISSED_COUNT=0
STALE_COUNT=0
BASELINE_FAILED_COUNT=0

# ---------------------------------------------------------------------------
# Planted negative-control hooks (for --verify-plants)
# ---------------------------------------------------------------------------
if e2e_plant "misspelled-id"; then
  e2e_step "plant_misspelled-id" "Verify misspelled FROB_PLANTED id is reported as error (exit 97), never an outcome"
  e2e_cmd --name "plant_misspelled-id_check" --expect-exit "0,97,101" -- \
    env "FROB_PLANTED=frob-lie/nc-0464-typo" \
    cargo test --manifest-path "${MANIFEST}" --offline --locked -j 1 \
      -p frob-lie --features planted --test laws_c01 -- s2_closure_and_class --exact
  # Confirm exit 97 / frob-planted diagnostic fired (not a compile error) before failing on the plant assertion.
  _saw_97=0
  if [ "${E2E_LAST_EXIT}" = "97" ] \
    || grep -Eq 'frob-planted:|\(exit status: 97\)' "${E2E_LAST_STDOUT}" "${E2E_LAST_STDERR}" 2>/dev/null; then
    _saw_97=1
  fi
  e2e_assert_eq "plant_misspelled-id_exit_97_diagnostic" "${_saw_97}" "1" --gate "GATE-GAUNT-01"
  # Plant expects pass (0); exit 97/101 proves misspelled id is caught!
  e2e_assert_eq "plant_misspelled-id_ignored" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-01"
  exit 0
fi

if e2e_plant "noop-defect"; then
  e2e_step "plant_noop-defect" "Verify no-op planted defect produces missed outcome"
  e2e_cmd --name "plant_noop-defect_check" --expect-exit "0,101" -- \
    cargo test --manifest-path "${MANIFEST}" --offline --locked -j 1 \
      -p frob-conformance --test planted_defects -- negative_control_noop_and_baseline_failed_force_gate_failure --exact
  # Confirm the real test actually executed (never a 0-test false catch) before inverted check.
  _ran_one=0
  if grep -q '1 passed' "${E2E_LAST_STDOUT}"; then
    _ran_one=1
  fi
  e2e_assert_eq "plant_noop-defect_ran_real_test" "${_ran_one}" "1" --gate "GATE-GAUNT-01"
  e2e_assert_eq "plant_noop-defect_bypassed" "${E2E_LAST_EXIT}" "101" --gate "GATE-GAUNT-01"
  exit 0
fi

if e2e_plant "broken-baseline"; then
  e2e_step "plant_broken-baseline" "Verify broken baseline test produces baseline-failed outcome"
  e2e_cmd --name "plant_broken-baseline_check" --expect-exit "0,101" -- \
    cargo test --manifest-path "${MANIFEST}" --offline --locked -j 1 \
      -p frob-conformance --test planted_defects -- negative_control_noop_and_baseline_failed_force_gate_failure --exact
  _ran_one=0
  if grep -q '1 passed' "${E2E_LAST_STDOUT}"; then
    _ran_one=1
  fi
  e2e_assert_eq "plant_broken-baseline_ran_real_test" "${_ran_one}" "1" --gate "GATE-GAUNT-01"
  e2e_assert_eq "plant_broken-baseline_bypassed" "${E2E_LAST_EXIT}" "101" --gate "GATE-GAUNT-01"
  exit 0
fi

if e2e_plant "product-planted"; then
  e2e_step "plant_product-planted" "Verify enabling planted in a product binary is refused by mutation guard"
  e2e_cmd --name "plant_product-planted_check" --expect-exit "0,101" -- \
    cargo test --manifest-path "${MANIFEST}" --offline --locked -j 1 \
      -p frob-conformance --test planted_defects -- negative_control_product_binary_with_planted_rejected_by_guard --exact
  _ran_one=0
  if grep -q '1 passed' "${E2E_LAST_STDOUT}"; then
    _ran_one=1
  fi
  e2e_assert_eq "plant_product-planted_ran_real_test" "${_ran_one}" "1" --gate "GATE-GAUNT-01"
  e2e_assert_eq "plant_product-planted_bypassed" "${E2E_LAST_EXIT}" "101" --gate "GATE-GAUNT-01"
  exit 0
fi

# ---------------------------------------------------------------------------
# Step 1: Product-binary hygiene (`cargo tree -e features` + optional FROB_BIN strings)
# ---------------------------------------------------------------------------
e2e_step "product_hygiene" "Verify product binaries omit planted/conformance features and defect strings"

for _spec in \
  "frob-cli:crates/frob-cli/Cargo.toml" \
  "frob-daemon:crates/frob-daemon/Cargo.toml" \
  "frobd:crates/frobd/Cargo.toml" \
  "frob-mcp:surface/frob-mcp/Cargo.toml" \
  "frob-cert:crates/frob-cert/Cargo.toml"; do
  _pkg="${_spec%%:*}"
  _rel="${_spec#*:}"
  if [ ! -f "${E2E_REPO_ROOT}/${_rel}" ]; then
    continue
  fi
  e2e_cmd --name "cargo_tree_${_pkg}" --expect-exit "0,101" -- \
    cargo tree --manifest-path "${MANIFEST}" --offline --locked -p "${_pkg}" -e features,no-dev
  if [ "${E2E_LAST_EXIT}" = "0" ]; then
    _forbidden=0
    if _tree_has_forbidden_features "${E2E_LAST_STDOUT}"; then
      _forbidden=1
    fi
    e2e_assert_eq "cargo_tree_${_pkg}_no_planted_or_conformance" "${_forbidden}" "0" --gate "GATE-GAUNT-01"
  else
    # When a sibling repo moved ahead of Cargo.lock, verify the exact workspace non-dev feature closure.
    _lock_drift=0
    if grep -q 'cannot update the lock file' "${E2E_LAST_STDERR}"; then
      _lock_drift=1
    fi
    e2e_assert_eq "cargo_tree_${_pkg}_failure_is_lock_drift_only" "${_lock_drift}" "1" --gate "GATE-GAUNT-01"
    _closure_py="${E2E_WORK_DIR}/check_metadata_closure.py"
    cat > "${_closure_py}" <<'PY'
import json, subprocess, sys
raw = subprocess.check_output(
    ["cargo", "metadata", "--manifest-path", sys.argv[1], "--offline", "--locked", "--no-deps", "--format-version", "1"],
    text=True,
)
by_name = {p["name"]: p for p in json.loads(raw)["packages"]}
seen, stack, bad = set(), [(sys.argv[2], "default")], []
while stack:
    pkg, feat = stack.pop()
    if (pkg, feat) in seen or pkg not in by_name:
        continue
    seen.add((pkg, feat))
    if feat in ("planted", "conformance", "gauntlet-mutations"):
        bad.append(f"{pkg}/{feat}")
    p = by_name[pkg]
    for sub in p["features"].get(feat, []):
        if "/" in sub:
            dp, df = sub.split("/", 1)
            stack.append((dp.removeprefix("dep:").rstrip("?"), df))
        elif not sub.startswith("dep:"):
            stack.append((pkg, sub))
    for d in p["dependencies"]:
        if d.get("kind") is None and not d.get("optional"):
            if d.get("uses_default_features", True):
                stack.append((d["name"], "default"))
            for df in d.get("features", []):
                stack.append((d["name"], df))
if bad:
    raise SystemExit(f"forbidden features in {sys.argv[2]}: {bad}")
print(f"clean closure: {sys.argv[2]} ({len(seen)} feature nodes)")
PY
    e2e_cmd --name "metadata_closure_${_pkg}" -- \
      python3 -B "${_closure_py}" "${MANIFEST}" "${_pkg}"
    e2e_assert_eq "metadata_closure_${_pkg}_clean" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-01"
  fi
done

if [ -n "${FROB_BIN:-}" ]; then
  _str_clean=1
  if ! _check_binary_strings_clean "${FROB_BIN}" "${E2E_REPO_ROOT}" > "${E2E_WORK_DIR}/frob_bin_strings.hits"; then
    _str_clean=0
  fi
  e2e_assert_eq "frob_bin_strings_no_planted_ids" "${_str_clean}" "1" --gate "GATE-GAUNT-01"
else
  e2e_skip "frob_bin_strings" "FROB_BIN not provided; skipped binary strings scan"
fi

# ---------------------------------------------------------------------------
# Step 2: One-build crate table (`frob-lie`, `--test laws_c01`)
# ---------------------------------------------------------------------------
e2e_step "one_build_crate_table" "Build frob-lie laws_c01 once with --features planted and run C-01 controls concurrently"

e2e_cmd --name "build_frob_lie_laws_c01_once" -- \
  cargo test --manifest-path "${MANIFEST}" --offline --locked -j 1 \
    --config profile.dev.debug=0 --config profile.test.debug=0 \
    -p frob-lie --features planted --test laws_c01 --no-run --message-format=json
e2e_assert_eq "build_frob_lie_laws_c01_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-01"
BUILDS_COUNT=$((BUILDS_COUNT + 1))

LIE_BIN="$(python3 -B - "${E2E_LAST_STDOUT}" <<'PY'
import json, sys
exe = ""
with open(sys.argv[1], encoding="utf-8") as fh:
    for line in fh:
        line = line.strip()
        if not line.startswith("{"):
            continue
        obj = json.loads(line)
        if obj.get("reason") == "compiler-artifact":
            target = obj.get("target", {})
            if target.get("name") == "laws_c01" and obj.get("executable"):
                exe = obj["executable"]
print(exe)
PY
)"
e2e_assert_file "frob_lie_laws_c01_binary" "${LIE_BIN}"

# Run baseline (no FROB_PLANTED) once, then all C-01 defects concurrently (up to 8 jobs).
TABLE_TSV="${E2E_WORK_DIR}/frob_lie_c01_table.tsv"
python3 -B - "${LIE_BIN}" "${E2E_REPO_ROOT}/crates/frob-lie" "${TABLE_TSV}" <<'PY'
import concurrent.futures, os, subprocess, sys

exe, crate_dir, out_tsv = sys.argv[1:4]
cases = [
    ("NC-0464", "frob-lie/nc-0464", "s2_closure_and_class"),
    ("NC-0465", "frob-lie/nc-0465", "s1_bracket_identities"),
    ("NC-0466", "frob-lie/nc-0466", "s7_lower_pairs"),
    ("NC-0467", "frob-lie/nc-0467", "s6_bennett"),
    ("NC-0468", "frob-lie/nc-0468", "s4_universal_is_product"),
    ("NC-0469", "frob-lie/nc-0469", "s3_subgroup_composition"),
]

def run_one(item):
    nc, spec, fn = item
    base_env = dict(os.environ)
    base_env.pop("FROB_PLANTED", None)
    base_env["CARGO_MANIFEST_DIR"] = crate_dir
    base_env["RUST_TEST_THREADS"] = "1"
    b = subprocess.run([exe, "--exact", fn], cwd=crate_dir, env=base_env, capture_output=True, text=True)
    b_zero = "running 0 tests" in b.stdout

    mut_env = dict(base_env)
    mut_env["FROB_PLANTED"] = spec
    m = subprocess.run([exe, "--exact", fn], cwd=crate_dir, env=mut_env, capture_output=True, text=True)
    m_zero = "running 0 tests" in m.stdout

    if b.returncode == 97 or m.returncode == 97:
        outcome = "error:invalid-exit-97"
    elif b.returncode != 0:
        outcome = "baseline-failed"
    elif b_zero or m_zero:
        outcome = "stale"
    elif m.returncode == 101 and f"test {fn} ... FAILED" in m.stdout:
        outcome = "caught"
    elif m.returncode != 0:
        outcome = f"error:exit-{m.returncode}"
    else:
        outcome = "missed"
    return (nc, spec, fn, b.returncode, m.returncode, outcome)

with concurrent.futures.ThreadPoolExecutor(max_workers=8) as pool:
    rows = list(pool.map(run_one, cases))

with open(out_tsv, "w", encoding="utf-8") as fh:
    for r in rows:
        fh.write("\t".join(map(str, r)) + "\n")
PY

while IFS=$'\t' read -r _nc _spec _fn _brc _mrc _outcome; do
  [ -n "${_nc}" ] || continue
  PROCESSES_COUNT=$((PROCESSES_COUNT + 2))
  case "${_outcome}" in
    caught) CAUGHT_COUNT=$((CAUGHT_COUNT + 1)) ;;
    missed) MISSED_COUNT=$((MISSED_COUNT + 1)) ;;
    stale) STALE_COUNT=$((STALE_COUNT + 1)) ;;
    baseline-failed) BASELINE_FAILED_COUNT=$((BASELINE_FAILED_COUNT + 1)) ;;
  esac
  e2e_assert_eq "control_${_nc}_outcome" "${_outcome}" "caught" --nc "${_nc}" --gate "GATE-GAUNT-01"
done < "${TABLE_TSV}"

# ---------------------------------------------------------------------------
# Step 3: Outcome matrix & negative controls (`planted_defects`)
# ---------------------------------------------------------------------------
e2e_step "outcome_matrix" "Verify caught, missed, stale, baseline-failed, exit-97 error, evidence tagging, and release guard"

e2e_cmd --name "planted_defects_suite" -- \
  cargo test --manifest-path "${MANIFEST}" --offline --locked -j 1 \
    --config profile.dev.debug=0 --config profile.test.debug=0 \
    -p frob-conformance --test planted_defects -- --test-threads=1
e2e_assert_eq "planted_defects_suite_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-01"
BUILDS_COUNT=$((BUILDS_COUNT + 1))

WALL_END_MS="$(_now_ms)"
WALL_MS=$((WALL_END_MS - WALL_START_MS))
LOAD_1M="$(_read_load_avg_1m)"

e2e_metric "builds" "${BUILDS_COUNT}" "builds" "<=" "2" --gate "GATE-GAUNT-01"
e2e_metric "processes" "${PROCESSES_COUNT}" "processes" ">=" "12" --gate "GATE-GAUNT-01"
e2e_metric "controls_caught" "${CAUGHT_COUNT}" "controls" "==" "6" --gate "GATE-GAUNT-01"
e2e_metric "controls_missed" "${MISSED_COUNT}" "controls" "==" "0" --gate "GATE-GAUNT-01"
e2e_metric "controls_stale" "${STALE_COUNT}" "controls" "==" "0" --gate "GATE-GAUNT-01"
e2e_metric "controls_baseline_failed" "${BASELINE_FAILED_COUNT}" "controls" "==" "0" --gate "GATE-GAUNT-01"
e2e_metric "wall_ms" "${WALL_MS}" "ms" "<=" "3600000" --gate "GATE-GAUNT-01"
e2e_metric "load_avg_1m" "${LOAD_1M}" "load" --observe

exit 0
