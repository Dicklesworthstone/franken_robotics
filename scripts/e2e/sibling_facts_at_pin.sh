#!/usr/bin/env bash
# e2e: bead=RC2-04 milestone=M0 labels=m0,reality-check,stack,sibling-facts gates= seed=0 timeout_s=900 needs=cpu plants=fact-back-to-21
#
# Every sibling fact of crates/frob-conformance/registry/sibling_facts.toml reads at the revision
# franken-stack.lock pins as it is recorded (RC2-04). The probe reads each sibling's objects at the
# pin with `git show` / `git ls-tree` / `git log` (git-log-count facts need history, which an export
# does not carry). It reads private clones (`git clone --shared --no-checkout`: the sibling's objects
# are borrowed, nothing is copied or checked out) through a scratch lock that points at them, so
# agents committing in the shared sibling checkouts during the run change nothing that is read,
# and the last step checks that nothing under the clones changed.
#
# Logs, per fact: id, recorded value and revision, value read and the pin, and the verdict.
# Negative control: the same check on a scratch copy of the registry with SF-FSIM-007 set back to
# 21 must fail and name both values. Plant `fact-back-to-21` runs the main check on that copy.
#
# The probe is the `sibling_facts` example of frob-conformance: FROB_SIBLING_FACTS_BIN, or
# `cargo run` in the workspace. Never writes to a sibling; never deletes files or directories.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"
e2e_init sibling_facts_at_pin RC2-04 "$@"

LOCK="${E2E_REPO_ROOT}/franken-stack.lock"
REGISTRY="${E2E_REPO_ROOT}/crates/frob-conformance/registry/sibling_facts.toml"
STALE_REGISTRY="${E2E_WORK_DIR}/sibling_facts_back_to_21.toml"
mkdir -p "${E2E_WORK_DIR}"

probe() {
  if [ -n "${FROB_SIBLING_FACTS_BIN:-}" ]; then
    "${FROB_SIBLING_FACTS_BIN}" "$@"
  else
    (cd "${E2E_REPO_ROOT}" && cargo run -q -p frob-conformance --example sibling_facts -- "$@")
  fi
}

# The scratch registry for the negative control (and for the plant).
python3 -B - "${REGISTRY}" "${STALE_REGISTRY}" <<'PY'
import pathlib, re, sys
text = pathlib.Path(sys.argv[1]).read_text(encoding="utf-8")
block = re.search(r'\[\[fact\]\]\nid = "SF-FSIM-007"\n(?:.+\n)+?read = \{ value = "(\d+)"', text)
assert block and block.group(1) != "21", "SF-FSIM-007 is not recorded as a number other than 21"
start, end = block.span(1)
pathlib.Path(sys.argv[2]).write_text(text[:start] + "21" + text[end:], encoding="utf-8")
PY
FACT21_TAG=""
if e2e_plant fact-back-to-21; then
  REGISTRY="${STALE_REGISTRY}"
  FACT21_TAG="fact-back-to-21:"
fi

CLONES="${E2E_WORK_DIR}/siblings"
READ_LOCK="${E2E_WORK_DIR}/franken-stack.lock"

# HEAD of each live sibling checkout the registry reads (logged before and after, not asserted:
# other agents commit there).
live_heads() {
  python3 -B - "${LOCK}" "${REGISTRY}" <<'PY'
import pathlib, re, subprocess, sys, tomllib
lock, registry = map(pathlib.Path, sys.argv[1:3])
repos = sorted(set(re.findall(r'^repo = "([^"]+)"', registry.read_text(encoding="utf-8"), re.M)))
rows = {r["name"]: r for r in tomllib.loads(lock.read_text(encoding="utf-8")).get("foundation", [])}
for name in repos:
    d = (lock.parent / (rows[name].get("path") or f"../{name}")).resolve()
    head = subprocess.run(["git", "--no-optional-locks", "-C", str(d), "rev-parse", "HEAD"],
                          capture_output=True, text=True).stdout.strip() or "no-git-checkout"
    print(f"{name}={head[:12]}", end=" ")
print()
PY
}

# Every path under the clones with its size and mtime: any write by the probe changes it.
clone_state() {
  python3 -B - "${CLONES}" <<'PY'
import hashlib, os, sys
h, n = hashlib.sha256(), 0
for root, dirs, files in os.walk(sys.argv[1]):
    dirs.sort()
    for f in sorted(files):
        st = os.lstat(os.path.join(root, f))
        h.update(f"{os.path.relpath(os.path.join(root, f), sys.argv[1])}\t{st.st_size}\t{st.st_mtime_ns}\n".encode())
        n += 1
print(f"{n} files {h.hexdigest()}")
PY
}

e2e_step private_clones "Clone each sibling the registry reads, and point a scratch lock at the clones"
echo "live sibling HEADs before: $(live_heads)"
CLONE_RC=0
python3 -B - "${LOCK}" "${REGISTRY}" "${CLONES}" "${READ_LOCK}" >"${E2E_WORK_DIR}/clones.tsv" 2>"${E2E_WORK_DIR}/clones.err" <<'PY' || CLONE_RC=$?
import pathlib, re, subprocess, sys, tomllib
lock, registry, clones, out = map(pathlib.Path, sys.argv[1:5])
repos = sorted(set(re.findall(r'^repo = "([^"]+)"', registry.read_text(encoding="utf-8"), re.M)))
text = lock.read_text(encoding="utf-8")
rows = {r["name"]: r for r in tomllib.loads(text).get("foundation", [])}
clones.mkdir(parents=True, exist_ok=True)
for name in repos:
    row = rows[name]  # a fact naming a repo the lock does not pin fails here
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
got = {r["name"]: r.get("path") for r in tomllib.loads(out.read_text(encoding="utf-8"))["foundation"]}
assert all(got[n] == str(clones / n) for n in repos), got
PY
e2e_assert_eq clones_made "${CLONE_RC}" 0
e2e_assert_num clones "$(wc -l <"${E2E_WORK_DIR}/clones.tsv" | tr -d ' ')" ">=" 5
BEFORE="$(clone_state)"

e2e_step probe_at_pins "Read every fact at the pinned revision and compare it with the record"
REPORT="${E2E_WORK_DIR}/report.json"
REPORT_RC=0
probe report --lock "${READ_LOCK}" --registry "${REGISTRY}" >"${REPORT}" 2>"${E2E_WORK_DIR}/report.err" || REPORT_RC=$?
e2e_assert_eq report_exit "${REPORT_RC}" 0
if [ "${REPORT_RC}" -eq 0 ]; then
  ROWS="${E2E_WORK_DIR}/facts.tsv"
  python3 -B - "${REPORT}" >"${ROWS}" <<'PY'
import json, sys
for f in json.load(open(sys.argv[1]))["facts"]:
    pin = f["pin"][:12]
    print("\t".join([f["id"], f["kind"], f["status"], f["read_value"], f["read_rev"], f["observed"], pin]))
PY
  FACTS=0
  while IFS=$'\t' read -r id kind status recorded rev observed pin; do
    FACTS=$((FACTS + 1))
    assert_name="fact_${id}"
    if [ -n "${FACT21_TAG}" ] && [ "${id}" = "SF-FSIM-007" ]; then
      assert_name="${FACT21_TAG}${assert_name}"
    fi
    if [ "${kind}" = "behaviour" ]; then
      e2e_assert_eq "${assert_name}" "${status}: read \`${observed}\` at ${pin}" "${recorded}: read \`${recorded}\` at ${rev}"
    else
      e2e_assert_eq "${assert_name}" "${status}: read \`${observed}\` at ${pin}" "unchanged: read \`${recorded}\` at ${rev}"
    fi
  done <"${ROWS}"
  e2e_assert_num facts_read "${FACTS}" ">=" 30
fi

e2e_step check "The probe's check mode accepts the registry"
CHECK_RC=0
probe check --lock "${READ_LOCK}" --registry "${REGISTRY}" >"${E2E_WORK_DIR}/check.json" 2>"${E2E_WORK_DIR}/check.err" || CHECK_RC=$?
e2e_assert_eq "${FACT21_TAG}check_exit" "${CHECK_RC}" 0

e2e_step negative_control "SF-FSIM-007 set back to 21 fails the check and names both values"
NEG_RC=0
probe check --lock "${READ_LOCK}" --registry "${STALE_REGISTRY}" >/dev/null 2>"${E2E_WORK_DIR}/negative.err" || NEG_RC=$?
e2e_assert_eq negative_exit "${NEG_RC}" 1
NEG_LINE="$(grep -m1 '^SF-FSIM-007 ' "${E2E_WORK_DIR}/negative.err" || true)"
case "${NEG_LINE}" in
  *"recorded \`21\`"*"read \`256\`"*) NAMED=1 ;;
  *) NAMED=0 ;;
esac
e2e_assert_eq negative_names_both_values "${NAMED}" 1

e2e_step siblings_untouched "Nothing under the clones the probe read changed"
AFTER="$(clone_state)"
e2e_assert_eq clones_unchanged "${AFTER}" "${BEFORE}"
echo "live sibling HEADs after: $(live_heads)"
