#!/usr/bin/env bash
# e2e: bead=N00-16 milestone=M0 labels=m0,foundation,sibling-facts,oracle gates= seed=0 timeout_s=600 needs=cpu plants=constant-change-64,empty-consequence,off-pin-checkout
#
# End-to-end verification of the N00-16 foundation fact sheet (§1.7, §0.1 rule 2, §0.6):
#   1. Clone each sibling read by the foundation sheet privately (`git clone --shared --no-checkout`)
#      and run `tools/oracle/recheck_foundation_facts.sh --lock <scratch-lock> --out <report>`
#      to verify all foundation rows at the pinned commits and the 11 behaviour admission links.
#   2. Negative control `constant-change-64`: synthetic FrankenSim checkout whose pinned commit has
#      `MAX_CONTACTS = 64` is reported as `changed` naming both `N33a-14` and `BET-34`.
#   3. Negative control `empty-consequence`: scratch registry with an empty `consequence` is refused.
#   4. Negative control `off-pin-checkout`: synthetic FrankenTorch repo whose HEAD moved to
#      `MAX_ARGUMENTS = 64` while pinned at `31` exits 0 and reads `31` via `git-pin`.
#
# Never edits any sibling repository; never deletes files or directories (COMMON.md 9b).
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

e2e_init "foundation_facts" "N00-16" ${PASS_ARGS[@]+"${PASS_ARGS[@]}"}

WRAPPER="${E2E_REPO_ROOT}/tools/oracle/recheck_foundation_facts.sh"
LOCK="${E2E_REPO_ROOT}/franken-stack.lock"
REGISTRY="${E2E_REPO_ROOT}/crates/frob-conformance/registry/sibling_facts.toml"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] foundation_facts.sh (N00-16)\n'
  printf '[dry-run] step 1 (live_foundation_sheet): private shared clones + %s --sheet foundation --lock franken-stack.lock\n' "${WRAPPER}"
  printf '[dry-run] step 2 (constant-change-64): scratch frankensim MAX_CONTACTS=64 -> changed naming N33a-14 and BET-34\n'
  printf '[dry-run] step 3 (empty-consequence): scratch registry with empty consequence -> non-zero refusal\n'
  printf '[dry-run] step 4 (off-pin-checkout): scratch frankentorch HEAD=64 pinned=31 -> exit 0, reads 31 via git-pin\n'
  exit 77
fi

mkdir -p "${E2E_WORK_DIR}"

run_wrapper() {
  bash "${WRAPPER}" "$@"
}

make_mini_repo() {
  local dir="$1" rel="$2" content="$3" msg="$4"
  mkdir -p "${dir}/$(dirname "${rel}")"
  if [ ! -d "${dir}/.git" ]; then
    git -c maintenance.auto=false -C "${dir}" init -q
  fi
  printf '%s' "${content}" > "${dir}/${rel}"
  git -c maintenance.auto=false -C "${dir}" add -A
  git -c maintenance.auto=false -C "${dir}" \
    -c user.name=Test -c user.email=test@example.com -c commit.gpgsign=false \
    commit -q --allow-empty -m "${msg}"
  git -c maintenance.auto=false -C "${dir}" rev-parse HEAD
}

# ---------------------------------------------------------------------------
# Planted-defect mode (`--verify-plants`): run only the requested plant so
# every failing assertion carries the exact declared hyphenated plant name.
# ---------------------------------------------------------------------------
if e2e_plant "constant-change-64"; then
  e2e_step "plant_constant-change-64" "Verify MAX_CONTACTS=64 plant fails clean unchanged expectation"
  PLANT_REPO="${E2E_WORK_DIR}/plant_fsim_64"
  PLANT_REV="$(make_mini_repo "${PLANT_REPO}" "crates/fs-contact/src/sustained/solve.rs" "pub const MAX_CONTACTS: usize = 64;\n" "plant 64")"
  PLANT_LOCK="${E2E_WORK_DIR}/plant_64.lock"
  PLANT_REG="${E2E_WORK_DIR}/plant_64.toml"
  PLANT_OUT="${E2E_WORK_DIR}/plant_64.json"
  cat > "${PLANT_LOCK}" <<EOF
toolchain = "nightly-2026-08-31"

[[foundation]]
id = "FD-FSIM"
name = "frankensim"
path = "${PLANT_REPO}"
git_rev = "${PLANT_REV}"
EOF
  python3 -B - "${REGISTRY}" "${PLANT_REG}" <<'PY'
import pathlib, re, sys
txt = pathlib.Path(sys.argv[1]).read_text(encoding="utf-8")
m = re.search(r'(?ms)^\[\[fact\]\]\nid = "SF-FSIM-007"\n.*?(?=^\[\[fact\]\]|\Z)', txt)
assert m, "SF-FSIM-007 missing"
pathlib.Path(sys.argv[2]).write_text('schema = "frob.sibling-facts/1"\n\n' + m.group(0), encoding="utf-8")
PY
  _rc=0
  run_wrapper --lock "${PLANT_LOCK}" --registry "${PLANT_REG}" --out "${PLANT_OUT}" --json-only >/dev/null 2>"${E2E_WORK_DIR}/plant_64.err" || _rc=$?
  _st="$(python3 -B - "${PLANT_OUT}" <<'PY'
import json, sys
doc = json.load(open(sys.argv[1], encoding="utf-8"))
print(doc["facts"][0]["status"])
PY
)"
  e2e_assert_eq "constant-change-64:status" "${_st}" "unchanged"
  exit 0
fi

if e2e_plant "empty-consequence"; then
  e2e_step "plant_empty-consequence" "Verify empty consequence plant fails clean exit-0 expectation"
  PLANT_REPO="${E2E_WORK_DIR}/plant_empty_cons"
  PLANT_REV="$(make_mini_repo "${PLANT_REPO}" "Cargo.toml" "[package]\nname = \"demo\"\n" "seed")"
  PLANT_LOCK="${E2E_WORK_DIR}/plant_empty_cons.lock"
  PLANT_REG="${E2E_WORK_DIR}/plant_empty_cons.toml"
  cat > "${PLANT_LOCK}" <<EOF
toolchain = "nightly-2026-08-31"

[[foundation]]
id = "FD-FSIM"
name = "frankensim"
path = "${PLANT_REPO}"
git_rev = "${PLANT_REV}"
EOF
  cat > "${PLANT_REG}" <<EOF
schema = "frob.sibling-facts/1"

[[fact]]
id = "SF-FSIM-999"
repo = "frankensim"
kind = "file-exists"
path = "Cargo.toml"
read = { value = "exists", date = "2026-12-22", rev = "${PLANT_REV:0:12}" }
cited_by = ["INT-FSIM-01"]
sheet = "foundation"
label = "FACT"
consequence = ""
EOF
  _rc=0
  run_wrapper --lock "${PLANT_LOCK}" --registry "${PLANT_REG}" --out "${E2E_WORK_DIR}/plant_empty.json" --json-only >/dev/null 2>"${E2E_WORK_DIR}/plant_empty.err" || _rc=$?
  e2e_assert_eq "empty-consequence:exit" "${_rc}" "0"
  exit 0
fi

if e2e_plant "off-pin-checkout"; then
  e2e_step "plant_off-pin-checkout" "Verify off-pin checkout reads pinned commit (31), failing checkout-value (64) expectation"
  PLANT_REPO="${E2E_WORK_DIR}/plant_off_pin"
  PIN_REV="$(make_mini_repo "${PLANT_REPO}" "crates/ft-kernel-metal/src/compute.rs" "pub const MAX_ARGUMENTS: usize = 31;\n" "pin 31")"
  _HEAD_REV="$(make_mini_repo "${PLANT_REPO}" "crates/ft-kernel-metal/src/compute.rs" "pub const MAX_ARGUMENTS: usize = 64;\n" "head 64")"
  PLANT_LOCK="${E2E_WORK_DIR}/plant_off_pin.lock"
  PLANT_REG="${E2E_WORK_DIR}/plant_off_pin.toml"
  PLANT_OUT="${E2E_WORK_DIR}/plant_off_pin.json"
  cat > "${PLANT_LOCK}" <<EOF
toolchain = "nightly-2026-08-31"

[[foundation]]
id = "FD-FT"
name = "frankentorch"
path = "${PLANT_REPO}"
git_rev = "${PIN_REV}"
EOF
  python3 -B - "${REGISTRY}" "${PLANT_REG}" <<'PY'
import pathlib, re, sys
txt = pathlib.Path(sys.argv[1]).read_text(encoding="utf-8")
m = re.search(r'(?ms)^\[\[fact\]\]\nid = "SF-FT-002"\n.*?(?=^\[\[fact\]\]|\Z)', txt)
assert m, "SF-FT-002 missing"
pathlib.Path(sys.argv[2]).write_text('schema = "frob.sibling-facts/1"\n\n' + m.group(0), encoding="utf-8")
PY
  run_wrapper --lock "${PLANT_LOCK}" --registry "${PLANT_REG}" --out "${PLANT_OUT}" --json-only >/dev/null 2>"${E2E_WORK_DIR}/plant_off_pin.err"
  _obs="$(python3 -B - "${PLANT_OUT}" <<'PY'
import json, sys
doc = json.load(open(sys.argv[1], encoding="utf-8"))
print(doc["facts"][0]["observed"])
PY
)"
  e2e_assert_eq "off-pin-checkout:observed" "${_obs}" "64"
  exit 0
fi

# ---------------------------------------------------------------------------
# Step 1: Real sibling checkouts at franken-stack.lock pins (via private shared clones)
# ---------------------------------------------------------------------------
e2e_step "live_foundation_sheet" "Run recheck_foundation_facts.sh at pinned sibling commits"

CLONES="${E2E_WORK_DIR}/siblings"
READ_LOCK="${E2E_WORK_DIR}/franken-stack.lock"
CLONE_RC=0
python3 -B - "${LOCK}" "${REGISTRY}" "${CLONES}" "${READ_LOCK}" >"${E2E_WORK_DIR}/clones.tsv" 2>"${E2E_WORK_DIR}/clones.err" <<'PY' || CLONE_RC=$?
import pathlib, re, subprocess, sys, tomllib
lock, registry, clones, out = map(pathlib.Path, sys.argv[1:5])
reg_doc = tomllib.loads(registry.read_text(encoding="utf-8"))
repos = sorted({
    f["repo"] for f in reg_doc["fact"]
    if "foundation" in ([f["sheet"]] + list(f.get("extra_sheets", []))) and f["kind"] != "behaviour"
})
text = lock.read_text(encoding="utf-8")
rows = {r["name"]: r for r in tomllib.loads(text).get("foundation", [])}
clones.mkdir(parents=True, exist_ok=True)
for name in repos:
    row = rows[name]
    src = (lock.parent / (row.get("path") or f"../{name}")).resolve()
    dst = clones / name
    if not dst.exists():
        subprocess.run(["git", "clone", "--quiet", "--shared", "--no-checkout", str(src), str(dst)], check=True)
    subprocess.run(["git", "-C", str(dst), "cat-file", "-e", row["git_rev"] + "^{commit}"], check=True)
    print(f"{name}\t{row['git_rev'][:12]}\t{src}")
blocks = re.split(r"(?m)^(?=\[\[foundation\]\])", text)
for i, block in enumerate(blocks):
    m = re.search(r'(?m)^name = "([^"]+)"', block)
    if not (block.startswith("[[foundation]]") and m and m.group(1) in repos):
        continue
    line = f'path = "{clones / m.group(1)}"'
    new, n = re.subn(r'(?m)^path = "[^"]*"$', line, block)
    blocks[i] = new if n else block.replace("[[foundation]]\n", f"[[foundation]]\n{line}\n", 1)
out.write_text("".join(blocks), encoding="utf-8")
PY
e2e_assert_eq "private_clones_ok" "${CLONE_RC}" "0"

REPORT="${E2E_WORK_DIR}/foundation_report.json"
TABLE_OUT="${E2E_WORK_DIR}/foundation_table.txt"
WRAP_RC=0
run_wrapper --lock "${READ_LOCK}" --registry "${REGISTRY}" --out "${REPORT}" >"${TABLE_OUT}" 2>"${E2E_WORK_DIR}/wrapper.err" || WRAP_RC=$?
e2e_assert_eq "wrapper_exit" "${WRAP_RC}" "0"

SUMMARY_LINE="$(python3 -B - "${REPORT}" <<'PY'
import json, sys
doc = json.load(open(sys.argv[1], encoding="utf-8"))
s = doc["summary"]
beh_linked = sum(1 for f in doc["facts"] if f["kind"] == "behaviour" and (f.get("admission") or "").startswith("INT-"))
print("\t".join(map(str, [
    doc["schema"],
    doc.get("sheet_filter") or "-",
    s["total"],
    s["unchanged"],
    s["changed"],
    s["moved"],
    s["unreadable"],
    s["behaviour_not_run"],
    s["behaviour_defect_present"],
    s["behaviour_defect_fixed"],
    beh_linked,
])))
PY
)"
IFS=$'\t' read -r R_SCHEMA R_SHEET R_TOTAL R_UNCHANGED R_CHANGED R_MOVED R_UNREAD R_B_NR R_B_DP R_B_DF R_B_LINKED <<< "${SUMMARY_LINE}"
e2e_assert_eq "report_schema" "${R_SCHEMA}" "frob.sibling-facts.report/1"
e2e_assert_eq "report_sheet_filter" "${R_SHEET}" "foundation"
e2e_assert_num "foundation_total_rows" "${R_TOTAL}" ">=" "40"
e2e_assert_eq "foundation_changed_zero" "${R_CHANGED}" "0"
e2e_assert_eq "foundation_moved_zero" "${R_MOVED}" "0"
e2e_assert_eq "foundation_unreadable_zero" "${R_UNREAD}" "0"
e2e_assert_eq "eleven_behaviour_linked" "${R_B_LINKED}" "11"
e2e_metric "unchanged" "${R_UNCHANGED}" "facts" --observe
e2e_metric "moved" "${R_MOVED}" "facts" --observe
e2e_metric "changed" "${R_CHANGED}" "facts" --observe
e2e_metric "unreadable" "${R_UNREAD}" "facts" --observe
e2e_metric "behaviour_not_run" "${R_B_NR}" "facts" --observe
e2e_metric "behaviour_defect_present" "${R_B_DP}" "facts" --observe
e2e_metric "behaviour_defect_fixed" "${R_B_DF}" "facts" --observe

ROWS_TSV="${E2E_WORK_DIR}/foundation_facts.tsv"
python3 -B - "${REPORT}" >"${ROWS_TSV}" <<'PY'
import json, sys
for f in json.load(open(sys.argv[1], encoding="utf-8"))["facts"]:
    pin = (f.get("pin") or "")[:12] or "-"
    print("\t".join([
        f["id"],
        f["repo"],
        pin,
        f["kind"],
        f["read_value"],
        f["read_rev"],
        f["observed"],
        f["status"],
    ]))
PY
while IFS=$'\t' read -r _fid _frepo _fpin _fkind _frec _frev _fobs _fst; do
  [ -n "${_fid}" ] || continue
  if [ "${_fkind}" = "behaviour" ]; then
    e2e_assert_eq "fact_${_fid}" "${_frepo}:${_fkind}:${_fst}:read=${_fobs}@${_fpin}" "${_frepo}:${_fkind}:${_frec}:read=${_frec}@${_frev}"
  else
    e2e_assert_eq "fact_${_fid}" "${_frepo}:${_fkind}:${_fst}:read=${_fobs}@${_fpin}" "${_frepo}:${_fkind}:unchanged:read=${_frec}@${_frev}"
  fi
done <"${ROWS_TSV}"

# ---------------------------------------------------------------------------
# Step 2: Planted constant change (MAX_CONTACTS 256 -> 64) names N33a-14 and BET-34
# ---------------------------------------------------------------------------
e2e_step "nc_constant_change_64" "Verify MAX_CONTACTS=64 reports changed naming N33a-14 and BET-34"

C64_REPO="${E2E_WORK_DIR}/nc_fsim_64"
C64_REV="$(make_mini_repo "${C64_REPO}" "crates/fs-contact/src/sustained/solve.rs" "pub const MAX_CONTACTS: usize = 64;\n" "plant 64")"
C64_LOCK="${E2E_WORK_DIR}/nc_64.lock"
C64_REG="${E2E_WORK_DIR}/nc_64.toml"
C64_OUT="${E2E_WORK_DIR}/nc_64.json"
cat > "${C64_LOCK}" <<EOF
toolchain = "nightly-2026-08-31"

[[foundation]]
id = "FD-FSIM"
name = "frankensim"
path = "${C64_REPO}"
git_rev = "${C64_REV}"
EOF
python3 -B - "${REGISTRY}" "${C64_REG}" <<'PY'
import pathlib, re, sys
txt = pathlib.Path(sys.argv[1]).read_text(encoding="utf-8")
m = re.search(r'(?ms)^\[\[fact\]\]\nid = "SF-FSIM-007"\n.*?(?=^\[\[fact\]\]|\Z)', txt)
assert m, "SF-FSIM-007 missing"
pathlib.Path(sys.argv[2]).write_text('schema = "frob.sibling-facts/1"\n\n' + m.group(0), encoding="utf-8")
PY
run_wrapper --lock "${C64_LOCK}" --registry "${C64_REG}" --out "${C64_OUT}" --json-only >/dev/null
C64_LINE="$(python3 -B - "${C64_OUT}" <<'PY'
import json, sys
f = json.load(open(sys.argv[1], encoding="utf-8"))["facts"][0]
cons = f["consequence"]
print("\t".join([f["status"], f["observed"], "1" if "N33a-14" in cons else "0", "1" if "BET-34" in cons else "0"]))
PY
)"
IFS=$'\t' read -r C64_ST C64_OBS C64_HAS_N33 C64_HAS_BET <<< "${C64_LINE}"
e2e_assert_eq "nc_64_status" "${C64_ST}" "changed"
e2e_assert_eq "nc_64_observed" "${C64_OBS}" "64"
e2e_assert_eq "nc_64_names_N33a_14" "${C64_HAS_N33}" "1"
e2e_assert_eq "nc_64_names_BET_34" "${C64_HAS_BET}" "1"

# ---------------------------------------------------------------------------
# Step 3: Negative control — empty consequence refused
# ---------------------------------------------------------------------------
e2e_step "nc_empty_consequence" "Verify empty consequence is refused"

EC_REG="${E2E_WORK_DIR}/nc_empty_cons.toml"
cat > "${EC_REG}" <<EOF
schema = "frob.sibling-facts/1"

[[fact]]
id = "SF-FSIM-999"
repo = "frankensim"
kind = "file-exists"
path = "Cargo.toml"
read = { value = "exists", date = "2026-12-22", rev = "${C64_REV:0:12}" }
cited_by = ["INT-FSIM-01"]
sheet = "foundation"
label = "FACT"
consequence = ""
EOF
EC_RC=0
run_wrapper --lock "${C64_LOCK}" --registry "${EC_REG}" --out "${E2E_WORK_DIR}/nc_empty.json" --json-only >/dev/null 2>"${E2E_WORK_DIR}/nc_empty.err" || EC_RC=$?
e2e_assert_num "nc_empty_consequence_refused" "${EC_RC}" ">" "0"
EC_MENTIONS=0
if grep -qi "consequence" "${E2E_WORK_DIR}/nc_empty.err"; then EC_MENTIONS=1; fi
e2e_assert_eq "nc_empty_consequence_diag" "${EC_MENTIONS}" "1"

# ---------------------------------------------------------------------------
# Step 4: Negative control — off-pin checkout reads pinned commit via git, exit 0
# ---------------------------------------------------------------------------
e2e_step "nc_off_pin_checkout" "Verify off-pin checkout reads pinned commit without refusing"

OP_REPO="${E2E_WORK_DIR}/nc_off_pin"
OP_PIN="$(make_mini_repo "${OP_REPO}" "crates/ft-kernel-metal/src/compute.rs" "pub const MAX_ARGUMENTS: usize = 31;\n" "pin 31")"
OP_HEAD="$(make_mini_repo "${OP_REPO}" "crates/ft-kernel-metal/src/compute.rs" "pub const MAX_ARGUMENTS: usize = 64;\n" "head 64")"
OP_LOCK="${E2E_WORK_DIR}/nc_off_pin.lock"
OP_REG="${E2E_WORK_DIR}/nc_off_pin.toml"
OP_OUT="${E2E_WORK_DIR}/nc_off_pin.json"
cat > "${OP_LOCK}" <<EOF
toolchain = "nightly-2026-08-31"

[[foundation]]
id = "FD-FT"
name = "frankentorch"
path = "${OP_REPO}"
git_rev = "${OP_PIN}"
EOF
python3 -B - "${REGISTRY}" "${OP_REG}" <<'PY'
import pathlib, re, sys
txt = pathlib.Path(sys.argv[1]).read_text(encoding="utf-8")
m = re.search(r'(?ms)^\[\[fact\]\]\nid = "SF-FT-002"\n.*?(?=^\[\[fact\]\]|\Z)', txt)
assert m, "SF-FT-002 missing"
pathlib.Path(sys.argv[2]).write_text('schema = "frob.sibling-facts/1"\n\n' + m.group(0), encoding="utf-8")
PY
OP_RC=0
run_wrapper --lock "${OP_LOCK}" --registry "${OP_REG}" --out "${OP_OUT}" --json-only >/dev/null 2>"${E2E_WORK_DIR}/nc_off_pin.err" || OP_RC=$?
e2e_assert_eq "nc_off_pin_exit" "${OP_RC}" "0"
OP_LINE="$(python3 -B - "${OP_OUT}" <<'PY'
import json, sys
doc = json.load(open(sys.argv[1], encoding="utf-8"))
f = doc["facts"][0]
r = doc["repos"][0]
print("\t".join([f["status"], f["observed"], f.get("read_source") or "-", f["pin"], r["head"]]))
PY
)"
IFS=$'\t' read -r OP_ST OP_OBS OP_SRC OP_GOT_PIN OP_GOT_HEAD <<< "${OP_LINE}"
e2e_assert_eq "nc_off_pin_status" "${OP_ST}" "unchanged"
e2e_assert_eq "nc_off_pin_observed" "${OP_OBS}" "31"
e2e_assert_eq "nc_off_pin_read_source" "${OP_SRC}" "git-pin"
e2e_assert_eq "nc_off_pin_matches_lock" "${OP_GOT_PIN}" "${OP_PIN}"
e2e_assert_eq "nc_off_pin_records_head" "${OP_GOT_HEAD}" "${OP_HEAD}"
