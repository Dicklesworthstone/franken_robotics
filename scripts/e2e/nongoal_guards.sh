#!/usr/bin/env bash
# e2e: bead=N00-23 milestone=M0 labels=m0,workspace,delivery,registry,test gates= seed=0 timeout_s=600 needs=cpu plants=empty-guard,cfg-windows-block,binding-design-edit,tier-default-on
#
# End-to-end verification of N00-23 (NONGOAL-01..NONGOAL-16 register, mechanical
# scope guards, default-build feature/target checks, docs/SCOPE.md generation,
# and negative-control plants).
#
# Steps:
#   1. registry_and_unit_tests: parse registries/nongoals.toml (16 records, non-empty
#      guards/owners), verify docs/SCOPE.md parity, check live NONGOAL-01/-03/-04
#      tables, NONGOAL-03 FrankenSim aero members at pin, NONGOAL-05 binding exports,
#      NONGOAL-06 targets & cfg(windows) scan, and run `cargo test -p frob-conformance
#      --test nongoals` (when FROB_N0023_RUN_CARGO_TEST=1 or prebuilt bin supplied).
#   2. default_build_features_and_targets: run `cargo metadata --no-deps --format-version 1
#      --locked --offline` on the default core workspace to log default features and
#      supported targets, and inspect `xtask check-deps --json` asserting zero
#      `tier.default-on` findings (N34-03's finding, read not recomputed).
#   3. negative_control_plants: apply each declared plant in scratch copies
#      (empty-guard, cfg-windows-block, binding-design-edit, tier-default-on) and
#      assert each is caught cleanly.

set -euo pipefail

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

e2e_init "nongoal_guards" "N00-23" ${PASS_ARGS[@]+"${PASS_ARGS[@]}"}

REGISTRY_PATH="${E2E_REPO_ROOT}/registries/nongoals.toml"
SCOPE_DOC="${E2E_REPO_ROOT}/docs/SCOPE.md"
ROOT_CARGO="${E2E_REPO_ROOT}/Cargo.toml"
BINDINGS_DIR="${E2E_REPO_ROOT}/bindings/frob-gymnasium"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] nongoal_guards.sh (N00-23)\n'
  printf '[dry-run] step 1 (registry_and_guards): validate 16 non-goals, tables, aero pin members, targets, cfg(windows), bindings, SCOPE.md, and nongoals unit tests\n'
  printf '[dry-run] step 2 (default_build_features_and_targets): cargo metadata --no-deps --locked --offline + xtask check-deps --json (0 tier.default-on)\n'
  printf '[dry-run] step 3 (negative_control_plants): empty-guard, cfg-windows-block, binding-design-edit, tier-default-on\n'
  exit 77
fi

mkdir -p "${E2E_WORK_DIR}"

check_nongoals_registry() {
  local toml_path="$1"
  python3 -B - "${toml_path}" <<'PY'
import json, pathlib, sys, tomllib

p = pathlib.Path(sys.argv[1])
errors = []
try:
    doc = tomllib.loads(p.read_text(encoding="utf-8"))
except Exception as exc:
    print(json.dumps({"ok": False, "count": 0, "errors": [str(exc)]}))
    sys.exit(0)

if doc.get("schema") != "frob.nongoals/1":
    errors.append(f"bad schema: {doc.get('schema')!r}")
rows = doc.get("nongoal", [])
if len(rows) != 16:
    errors.append(f"expected 16 records, found {len(rows)}")
for idx, row in enumerate(rows, start=1):
    exp_id = f"NONGOAL-{idx:02d}"
    if row.get("id") != exp_id:
        errors.append(f"pos {idx}: expected {exp_id}, found {row.get('id')!r}")
    g = row.get("guard", {})
    if not isinstance(g, dict) or not str(g.get("kind", "")).strip() or not str(g.get("locator", "")).strip():
        errors.append(f"{row.get('id')}: empty guard kind/locator")
    if not row.get("guard_owner"):
        errors.append(f"{row.get('id')}: empty guard_owner")

print(json.dumps({"ok": len(errors) == 0, "count": len(rows), "errors": errors}))
PY
}

scan_cfg_windows_py() {
  local scan_root="$1"
  python3 -B - "${scan_root}" <<'PY'
import json, pathlib, re, sys

root = pathlib.Path(sys.argv[1])
hits = []
attr_re = re.compile(r'#!?\[\s*(?:cfg|cfg_attr)\s*\([^]]*(?:\bwindows\b|target_os\s*=\s*"windows")[^]]*\)\s*\]')

def strip_rust_comments_and_strings(src: str) -> str:
    out = []
    i = 0
    n = len(src)
    while i < n:
        c = src[i]
        if c == '/' and i + 1 < n and src[i + 1] == '/':
            i += 2
            while i < n and src[i] != '\n':
                i += 1
        elif c == '/' and i + 1 < n and src[i + 1] == '*':
            i += 2
            depth = 1
            while i < n and depth > 0:
                if src[i] == '\n':
                    out.append('\n')
                    i += 1
                elif src[i] == '/' and i + 1 < n and src[i + 1] == '*':
                    depth += 1
                    i += 2
                elif src[i] == '*' and i + 1 < n and src[i + 1] == '/':
                    depth -= 1
                    i += 2
                else:
                    i += 1
        elif c == '#':
            j = i + 1
            if j < n and src[j] == '!':
                j += 1
            while j < n and src[j] in ' \t\r\n':
                j += 1
            if j < n and src[j] == '[':
                depth = 1
                j += 1
                while j < n and depth > 0:
                    if src[j] == '"':
                        j += 1
                        while j < n:
                            if src[j] == '\\':
                                j += 2
                                continue
                            if src[j] == '"':
                                j += 1
                                break
                            j += 1
                    elif src[j] == '[':
                        depth += 1
                        j += 1
                    elif src[j] == ']':
                        depth -= 1
                        j += 1
                    else:
                        j += 1
                out.append(src[i:j])
                i = j
            else:
                out.append(c)
                i += 1
        elif c == '"':
            i += 1
            while i < n:
                if src[i] == '\\':
                    i += 2
                    continue
                if src[i] == '\n':
                    out.append('\n')
                if src[i] == '"':
                    i += 1
                    break
                i += 1
        elif c == 'r' and (i == 0 or not (src[i - 1].isalnum() or src[i - 1] == '_')):
            j = i + 1
            hashes = 0
            while j < n and src[j] == '#':
                hashes += 1
                j += 1
            if j < n and src[j] == '"':
                j += 1
                end_tok = '"' + ('#' * hashes)
                pos = src.find(end_tok, j)
                if pos == -1:
                    out.append('\n' * src[j:].count('\n'))
                    i = n
                else:
                    out.append('\n' * src[j:pos].count('\n'))
                    i = pos + len(end_tok)
            else:
                out.append(c)
                i += 1
        else:
            out.append(c)
            i += 1
    return ''.join(out)

for sub in ("crates", "surface", "apps", "bindings", "derive", "worker", "spark"):
    base = root / sub
    if not base.is_dir():
        continue
    for p in sorted(base.rglob("*")):
        if not p.is_file():
            continue
        rel_parts = p.relative_to(root).parts
        if any(part in ("target", ".git", "__pycache__", "node_modules") for part in rel_parts):
            continue
        rel = p.relative_to(root).as_posix()
        if p.suffix == ".rs":
            cleaned = strip_rust_comments_and_strings(p.read_text(encoding="utf-8", errors="replace"))
            for m in attr_re.finditer(cleaned):
                ln = cleaned.count('\n', 0, m.start()) + 1
                hits.append({"path": rel, "line": ln, "snippet": m.group(0)})
        elif p.name == "Cargo.toml":
            for ln, line in enumerate(p.read_text(encoding="utf-8", errors="replace").splitlines(), start=1):
                code = line.split('#', 1)[0].strip()
                if code.startswith("[target.") and "windows" in code:
                    hits.append({"path": rel, "line": ln, "snippet": code})

print(json.dumps({"ok": len(hits) == 0, "hits": hits}))
PY
}

check_bindings_exports_py() {
  local bdir="$1"
  python3 -B - "${bdir}" <<'PY'
import ast, json, pathlib, sys

allowed = {
    "BoxSpace", "FrobQuadrupedStrideEnv", "FrobVecEnv", "GymEnv", "VecEnv",
    "action_space", "close", "contains", "make", "observation_space",
    "reset", "restore_snapshot", "seed", "snapshot", "spaces", "state_digest", "step",
}
bdir = pathlib.Path(sys.argv[1])
exported = set()
for p in sorted(bdir.glob("*.py")):
    tree = ast.parse(p.read_text(encoding="utf-8"))
    for node in tree.body:
        if isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef, ast.ClassDef)):
            if not node.name.startswith("_"):
                exported.add(node.name)
            if isinstance(node, ast.ClassDef):
                for item in node.body:
                    if isinstance(item, (ast.FunctionDef, ast.AsyncFunctionDef)) and not item.name.startswith("_"):
                        exported.add(item.name)
bad = sorted(sym for sym in exported if sym not in allowed)
print(json.dumps({"ok": len(exported) > 0 and len(bad) == 0, "exported": sorted(exported), "bad": bad}))
PY
}

# ---------------------------------------------------------------------------
# Step 1: Registry, SCOPE.md, tables, targets, cfg(windows), bindings, tests
# ---------------------------------------------------------------------------
e2e_step "registry_and_guards" "Verify 16 non-goals, docs/SCOPE.md, targets, cfg(windows), bindings, and unit tests"

e2e_assert_file "nongoals_registry_exists" "${REGISTRY_PATH}"
e2e_assert_file "scope_doc_exists" "${SCOPE_DOC}"

REG_JSON="$(check_nongoals_registry "${REGISTRY_PATH}")"
REG_OK="$(python3 -B -c 'import json,sys; print("1" if json.loads(sys.argv[1])["ok"] else "0")' "${REG_JSON}")"
REG_CNT="$(python3 -B -c 'import json,sys; print(json.loads(sys.argv[1])["count"])' "${REG_JSON}")"
e2e_assert_eq "sixteen_nongoal_records_valid" "${REG_OK}" "1"
e2e_assert_eq "nongoal_record_count" "${REG_CNT}" "16"
e2e_metric "nongoals_registered" "${REG_CNT}" "records"

TARGETS_JSON="$(python3 -B - "${ROOT_CARGO}" <<'PY'
import json, pathlib, sys, tomllib
doc = tomllib.loads(pathlib.Path(sys.argv[1]).read_text(encoding="utf-8"))
targets = doc.get("workspace", {}).get("metadata", {}).get("frob", {}).get("supported_targets", [])
ok = set(targets) == {"x86_64-unknown-linux-gnu", "aarch64-apple-darwin"} and len(targets) == 2
print(json.dumps({"ok": ok, "targets": targets}))
PY
)"
TARGETS_OK="$(python3 -B -c 'import json,sys; print("1" if json.loads(sys.argv[1])["ok"] else "0")' "${TARGETS_JSON}")"
e2e_assert_eq "supported_targets_exact_two" "${TARGETS_OK}" "1"

WIN_JSON="$(scan_cfg_windows_py "${E2E_REPO_ROOT}")"
WIN_OK="$(python3 -B -c 'import json,sys; print("1" if json.loads(sys.argv[1])["ok"] else "0")' "${WIN_JSON}")"
e2e_assert_eq "zero_cfg_windows_blocks" "${WIN_OK}" "1"

BIND_JSON="$(check_bindings_exports_py "${BINDINGS_DIR}")"
BIND_OK="$(python3 -B -c 'import json,sys; print("1" if json.loads(sys.argv[1])["ok"] else "0")' "${BIND_JSON}")"
e2e_assert_eq "binding_exports_env_only" "${BIND_OK}" "1"

SCOPE_CHECK="$(python3 -B - "${REGISTRY_PATH}" "${SCOPE_DOC}" <<'PY'
import pathlib, sys, tomllib
reg = tomllib.loads(pathlib.Path(sys.argv[1]).read_text(encoding="utf-8"))
doc = pathlib.Path(sys.argv[2]).read_text(encoding="utf-8")
ok = doc.startswith("<!-- @generated by `cargo xtask check-generated` (generator scope-doc) from registries/nongoals.toml; do not edit -->\n")
for ng in reg["nongoal"]:
    if ng["id"] not in doc or ng["not_in_scope"] not in doc:
        ok = False
print("1" if ok else "0")
PY
)"
e2e_assert_eq "scope_doc_covers_all_sixteen_nongoals" "${SCOPE_CHECK}" "1"

# Run compiled Rust tests when prebuilt test binary is supplied or explicitly requested.
if [ -n "${FROB_NONGOALS_TEST_BIN:-}" ] && [ -x "${FROB_NONGOALS_TEST_BIN}" ]; then
  e2e_cmd --name nongoals_unit_tests --expect-exit 0 -- "${FROB_NONGOALS_TEST_BIN}" --nocapture
elif [ "${FROB_N0023_RUN_CARGO_TEST:-0}" = "1" ]; then
  e2e_cmd --name nongoals_unit_tests --expect-exit 0 -- \
    cargo test --manifest-path "${ROOT_CARGO}" --locked --offline -p frob-conformance --test nongoals -- --nocapture
fi

# ---------------------------------------------------------------------------
# Step 2: Default build features & targets via cargo metadata + check-deps
# ---------------------------------------------------------------------------
e2e_step "default_build_features_and_targets" "Inspect default build features via cargo metadata and check-deps tier.default-on"

META_OUT="${E2E_WORK_DIR}/default_metadata.json"
(cd "${E2E_REPO_ROOT}" && cargo metadata --no-deps --format-version 1 --locked --offline) > "${META_OUT}"
META_CHECK="$(python3 -B - "${META_OUT}" <<'PY'
import json, sys
doc = json.load(open(sys.argv[1], encoding="utf-8"))
leaks = []
pkg_count = 0
for pkg in doc.get("packages", []):
    pkg_count += 1
    defaults = pkg.get("features", {}).get("default", [])
    for d in defaults:
        if d.startswith("frontier-") or d.startswith("moonshot-"):
            leaks.append(f"{pkg['name']}:{d}")
print(json.dumps({"ok": len(leaks) == 0, "packages": pkg_count, "leaks": leaks}))
PY
)"
META_OK="$(python3 -B -c 'import json,sys; print("1" if json.loads(sys.argv[1])["ok"] else "0")' "${META_CHECK}")"
META_PKGS="$(python3 -B -c 'import json,sys; print(json.loads(sys.argv[1])["packages"])' "${META_CHECK}")"
e2e_assert_eq "default_metadata_no_frontier_or_moonshot_defaults" "${META_OK}" "1"
e2e_metric "workspace_packages_checked" "${META_PKGS}" "packages"

# Check N34-03's tier.default-on via xtask binary if available on disk (or FROB_XTASK_BIN).
XTASK_CAND="${FROB_XTASK_BIN:-${E2E_REPO_ROOT}/target/debug/xtask}"
if [ -x "${XTASK_CAND}" ]; then
  DEPS_JSON="${E2E_WORK_DIR}/check_deps_live.json"
  deps_rc=0
  "${XTASK_CAND}" check-deps --root "${E2E_REPO_ROOT}" --json > "${DEPS_JSON}" 2>"${E2E_WORK_DIR}/check_deps_live.err" || deps_rc=$?
  deps_valid_rc=0
  if [ "${deps_rc}" -eq 0 ] || [ "${deps_rc}" -eq 2 ]; then
    deps_valid_rc=1
  fi
  e2e_assert_eq "check_deps_exit_ok_or_findings" "${deps_valid_rc}" "1"
  TIER_LEAKS="$(python3 -B - "${DEPS_JSON}" <<'PY'
import json, sys
doc = json.load(open(sys.argv[1], encoding="utf-8"))
hits = [f for f in doc.get("findings", []) if f.get("rule") == "tier.default-on"]
print(len(hits))
PY
)"
  e2e_assert_eq "check_deps_zero_tier_default_on" "${TIER_LEAKS}" "0"
fi

# ---------------------------------------------------------------------------
# Step 3: Negative-control plants (each must fail cleanly in a scratch copy)
# ---------------------------------------------------------------------------
e2e_step "negative_control_plants" "Verify empty-guard, cfg-windows-block, binding-design-edit, and tier-default-on plants"

# Plant 1: empty-guard
PLANT_EMPTY="${E2E_WORK_DIR}/nongoals_empty_guard.toml"
cp "${REGISTRY_PATH}" "${PLANT_EMPTY}"
python3 -B - "${PLANT_EMPTY}" <<'PY'
import pathlib, sys
p = pathlib.Path(sys.argv[1])
txt = p.read_text(encoding="utf-8")
mut = txt.replace('kind = "check-deps-core-forbidden"', 'kind = ""', 1)
assert mut != txt
p.write_text(mut, encoding="utf-8")
PY
EMPTY_RES="$(check_nongoals_registry "${PLANT_EMPTY}")"
EMPTY_OK="$(python3 -B -c 'import json,sys; print("1" if json.loads(sys.argv[1])["ok"] else "0")' "${EMPTY_RES}")"
if e2e_plant "empty-guard"; then
  e2e_assert_eq "empty-guard:ok" "${EMPTY_OK}" "1"
else
  e2e_assert_eq "nc_empty_guard_rejected" "${EMPTY_OK}" "0"
fi

# Plant 2: cfg-windows-block
PLANT_WIN_DIR="${E2E_WORK_DIR}/plant_windows"
mkdir -p "${PLANT_WIN_DIR}/crates/demo/src"
printf '#[cfg(windows)]\npub fn bad_win() {}\n' > "${PLANT_WIN_DIR}/crates/demo/src/lib.rs"
WIN_PLANT_RES="$(scan_cfg_windows_py "${PLANT_WIN_DIR}")"
WIN_PLANT_OK="$(python3 -B -c 'import json,sys; print("1" if json.loads(sys.argv[1])["ok"] else "0")' "${WIN_PLANT_RES}")"
if e2e_plant "cfg-windows-block"; then
  e2e_assert_eq "cfg-windows-block:ok" "${WIN_PLANT_OK}" "1"
else
  e2e_assert_eq "nc_cfg_windows_rejected" "${WIN_PLANT_OK}" "0"
fi

# Plant 3: binding-design-edit
PLANT_BIND_DIR="${E2E_WORK_DIR}/plant_bindings"
mkdir -p "${PLANT_BIND_DIR}"
cp "${BINDINGS_DIR}/frob_gymnasium_ref.py" "${PLANT_BIND_DIR}/frob_gymnasium_ref.py"
printf '\ndef design_edit(design_id: str) -> None:\n    return None\n' >> "${PLANT_BIND_DIR}/frob_gymnasium_ref.py"
BIND_PLANT_RES="$(check_bindings_exports_py "${PLANT_BIND_DIR}")"
BIND_PLANT_OK="$(python3 -B -c 'import json,sys; print("1" if json.loads(sys.argv[1])["ok"] else "0")' "${BIND_PLANT_RES}")"
if e2e_plant "binding-design-edit"; then
  e2e_assert_eq "binding-design-edit:ok" "${BIND_PLANT_OK}" "1"
else
  e2e_assert_eq "nc_binding_design_edit_rejected" "${BIND_PLANT_OK}" "0"
fi

# Plant 4: tier-default-on (a default-on frontier-* feature in a scratch workspace fails check-deps with tier.default-on)
PLANT_TIER_DIR="${E2E_WORK_DIR}/plant_tier_default_on"
mkdir -p "${PLANT_TIER_DIR}/crates/frob-core/src"
cat > "${PLANT_TIER_DIR}/Cargo.toml" <<'TOML'
[workspace]
resolver = "3"
members = ["crates/frob-core"]
exclude = ["apps", "spark", "derive", "bindings", "worker"]

[workspace.lints.rust]
unsafe_code = "deny"
TOML
cat > "${PLANT_TIER_DIR}/franken-stack.lock" <<'TOML'
toolchain = "nightly-2026-08-31"
TOML
cat > "${PLANT_TIER_DIR}/crates/frob-core/Cargo.toml" <<'TOML'
[package]
name = "frob-core"
version = "0.0.1"
edition = "2024"

[package.metadata.frob]
layer = 0
rank = 1

[features]
default = ["frontier-illegal"]
frontier-illegal = []

[lints]
workspace = true
TOML
printf '// synthetic\n' > "${PLANT_TIER_DIR}/crates/frob-core/src/lib.rs"
(cd "${PLANT_TIER_DIR}" && cargo generate-lockfile --offline --manifest-path "${PLANT_TIER_DIR}/Cargo.toml") >/dev/null 2>&1

TIER_PLANT_CAUGHT=0
if [ -x "${XTASK_CAND}" ]; then
  PLANT_DEPS_JSON="${E2E_WORK_DIR}/plant_tier_check_deps.json"
  "${XTASK_CAND}" check-deps --root "${PLANT_TIER_DIR}" --json > "${PLANT_DEPS_JSON}" 2>/dev/null || true
  TIER_PLANT_CAUGHT="$(python3 -B - "${PLANT_DEPS_JSON}" <<'PY'
import json, sys
doc = json.load(open(sys.argv[1], encoding="utf-8"))
hits = [f for f in doc.get("findings", []) if f.get("rule") == "tier.default-on"]
print("1" if hits else "0")
PY
)"
else
  # Build-free fallback when xtask binary is not yet compiled: verify default feature leak via cargo metadata.
  PLANT_META_JSON="${E2E_WORK_DIR}/plant_tier_meta.json"
  (cd "${PLANT_TIER_DIR}" && cargo metadata --no-deps --format-version 1 --locked --offline) > "${PLANT_META_JSON}"
  TIER_PLANT_CAUGHT="$(python3 -B - "${PLANT_META_JSON}" <<'PY'
import json, sys
doc = json.load(open(sys.argv[1], encoding="utf-8"))
leaks = [d for p in doc.get("packages", []) for d in p.get("features", {}).get("default", []) if d.startswith("frontier-") or d.startswith("moonshot-")]
print("1" if leaks else "0")
PY
)"
fi
if e2e_plant "tier-default-on"; then
  e2e_assert_eq "tier-default-on:ok" "${TIER_PLANT_CAUGHT}" "0"
else
  e2e_assert_eq "nc_tier_default_on_caught" "${TIER_PLANT_CAUGHT}" "1"
fi
