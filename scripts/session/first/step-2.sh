#!/usr/bin/env bash
# e2e: bead=N41-19 milestone=M0 labels=delivery,suite,fsim gates=INT-FSIM-01 seed=0 timeout_s=3600 needs=cpu plants=tampered-record,unequal-digests
#
# First session, step 2 (`N41-19`, §46): FrankenSim consumed once by path from outside its tree.
#
# The step is four runs, because no run may take longer than an hour. FROB_STEP2_PART names the one to
# do, in this order; each leaves its result in FROB_STEP2_OUT, pass or fail, and is not done again
# while that result is there:
#   checks     cold, warm and touched-file check of frob-fsim, peak memory and package counts (BD-006)
#   necessity  the same check without the build identity (it must fail), the patch and the profiles
#   digests    FrankenSim's own digests, captured inside an export of its pinned tree (BD-007), and
#              ours: forward dynamics, the one-ulp perturbation, and two seconds of free motion twice
#   record     the INT-FSIM-01 admission record of this run (receipts/), then step-2/record.json,
#              which cites it by hash and is checked against it
# Without FROB_STEP2_PART the script checks the record's rules on a synthetic run and builds nothing
# heavy; that is what its two plants break.
#
# FROB_STEP2_LOCAL=1 measures on this machine instead of an rch worker. FROB_VALIDATE_SESSION_BIN and
# FROB_ADMISSION_BIN name built examples of frob-conformance. The part `record` needs FROB_SESSION and
# FROB_IMPLEMENTED_BY. Bash 3.2 compatible; never deletes anything; writes to no sibling.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/../../e2e/lib.sh"

e2e_init "step-2" "N41-19" "$@"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] scripts/session/first/step-2.sh (parts: checks necessity digests record)\n'
  exit 77
fi

PART="${FROB_STEP2_PART:-}"
OUT="${FROB_STEP2_OUT:-${E2E_WORK_DIR}/step-2}"
FIXTURE="${E2E_REPO_ROOT}/tests/fixtures/oracle/fsim/g1_fd_digest.toml"
mkdir -p "${OUT}"

# A built example of frob-conformance: example_bin NAME VALUE-OF-ITS-VARIABLE
example_bin() {
  if [ -n "$2" ] && [ -x "$2" ]; then
    printf '%s' "$2"
    return 0
  fi
  local dir="${FROB_E2E_CARGO_TARGET_DIR:-${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-session-first}"
  CARGO_TARGET_DIR="${dir}" cargo build --offline --locked -j 1 --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" \
    -p frob-conformance --example "$1" >/dev/null
  printf '%s' "${dir}/debug/examples/$1"
}

# HEAD of every sibling in the lock file and, where files changed, the hash of its tree.
snapshot_siblings() {
  python3 -B - "${E2E_REPO_ROOT}" "$1" <<'PY'
import json, os, subprocess, sys, tomllib

root, out = sys.argv[1:3]
rows = []
for row in tomllib.load(open(os.path.join(root, "franken-stack.lock"), "rb"))["foundation"]:
    path = os.path.normpath(os.path.join(root, row.get("path") or "."))
    if path == root or not os.path.exists(os.path.join(path, ".git")):
        continue
    git = ["git", "--no-optional-locks", "-C", path]
    rev = subprocess.check_output([*git, "rev-parse", "HEAD"], text=True).strip()
    tree = None
    if subprocess.check_output([*git, "status", "--porcelain"]).strip():
        receipt = os.path.join(root, "scripts/bootstrap/first_receipt.sh")
        tree = subprocess.check_output([receipt, "--tree-hash", path], text=True).strip()
    rows.append({"fd": row["id"], "rev": rev, "tree_hash": tree})
json.dump(sorted(rows, key=lambda r: r["fd"]), open(out, "w"), indent=1)
PY
}

clock_ms() {
  python3 -B -c 'import time; print(time.time_ns() // 1000000)'
}

# Run one command of a part and note it for the record: noted NAME COMMAND...
noted() {
  local name="$1" began wall_ms
  shift
  began="$(clock_ms)"
  # Whatever it ends with is recorded; the assertions of the part judge it.
  e2e_cmd --name "${name}" --expect-exit "0,1,2,3,4,101,102,103,120,124,130,137,143,255" -- "$@"
  wall_ms="$(($(clock_ms) - began))"
  python3 -B - "${OUT}/${PART}.commands.json" "${name}" "$*" "${E2E_LAST_EXIT}" "${wall_ms}" \
    "$(b3sum --no-names "${E2E_LAST_STDOUT}")" "$(b3sum --no-names "${E2E_LAST_STDERR}")" <<'PY'
import json, os, sys

path, name, cmdline, code, wall_ms, out, err = sys.argv[1:]
rows = json.load(open(path)) if os.path.exists(path) else []
rows.append({"name": name, "cmdline": cmdline, "exit": int(code), "wall_ms": int(wall_ms),
             "stdout_digest": out, "stderr_digest": err})
json.dump(rows, open(path, "w"), indent=1)
PY
}

# The measured document that int_fsim_01.py prints last. Without one the result is an empty object.
keep_measured() {
  python3 -B - "${E2E_LAST_STDOUT}" "$1" <<'PY'
import json, sys

lines = open(sys.argv[1], encoding="utf-8", errors="replace").read().splitlines()
starts = [i for i, line in enumerate(lines) if line == "{"]
try:
    found = json.loads("\n".join(lines[starts[-1]:])) if starts else {}
except ValueError:
    found = {}
json.dump(found, open(sys.argv[2], "w"), indent=1, sort_keys=True)
PY
}

# One value of a JSON file, or `none`: value FILE KEY...
value() {
  python3 -B - "$@" <<'PY'
import json, sys

v = json.load(open(sys.argv[1], encoding="utf-8"))
for key in sys.argv[2:]:
    v = v.get(key) if isinstance(v, dict) else None
print("none" if v is None else json.dumps(v) if not isinstance(v, str) else v)
PY
}

# Compose step-2/record.json from the parts in DIR: compose DIR ADMISSION-HASH-OR-none
compose() {
  python3 -B - "${E2E_REPO_ROOT}" "$1" "$2" "$(b3sum --no-names "${E2E_REPO_ROOT}/franken-stack.lock")" <<'PY'
import datetime, json, os, socket, subprocess, sys, tomllib

root, out, admission, lock_digest = sys.argv[1:5]


def load(name, empty):
    path = os.path.join(out, name)
    return json.load(open(path, encoding="utf-8")) if os.path.exists(path) else empty


checks, necessity, digests = (load(p + ".json", {}) for p in ("checks", "necessity", "digests"))
cold, warm = checks.get("cold", {}), checks.get("warm", {})
gib = lambda n: None if n is None else n / 2**30
passed = lambda step, key: step.get(key) if step.get("exit") == 0 else None
a, b = digests.get("frankensim"), digests.get("here")
ra, rb = digests.get("rollout_frankensim"), digests.get("rollout_here")
salt = necessity.get("necessity_salt_unset", {}).get("exit")
observation = {
    "admission_record": None if admission == "none" else admission,
    "cold_check_seconds": passed(cold, "wall_s"),
    "warm_check_seconds": passed(warm, "wall_s"),
    "peak_memory_gib": gib(passed(cold, "peak_tree_rss_bytes")),
    "peak_process_gib": gib(passed(cold, "max_process_rss_bytes")),
    "packages": checks.get("counts", {}).get("lock_packages"),
    "fail_closed_without_setting": None if salt is None else salt != 0 and bool(necessity.get("salt_panic")),
    "digest_frankensim": a,
    "digest_here": b,
    "digests_equal": a is not None and a == b,
    "first_difference": digests.get("first_difference"),
    "perturbed_digest_differs": digests.get("perturbed_differs"),
    "rollout_digest": rb,
    "rollout_digest_frankensim": ra,
    "rollout_matches_frankensim": ra is not None and ra == rb,
    "rollout_repeat_equal": digests.get("rollout_repeat_equal"),
    "rollout_steps": digests.get("rollout_steps"),
    # The two parts before `digests` compare their own snapshots; this one reads FrankenSim's tree last.
    "siblings_before": load("digests.before.json", []),
    "siblings_after": load("digests.after.json", []),
}
o = observation
within = lambda v, limit: v is not None and v <= limit
holds = bool(
    o["digests_equal"] and o["perturbed_digest_differs"] is True
    and o["fail_closed_without_setting"] is True
    and o["rollout_repeat_equal"] is True and o["rollout_steps"] == 960
    and o["rollout_digest"] is not None and o["rollout_digest_frankensim"] is not None
    and o["peak_process_gib"] is not None and o["packages"] is not None
    and o["admission_record"] is not None
    and within(o["cold_check_seconds"], 3600) and within(o["warm_check_seconds"], 3600)
    and within(o["peak_memory_gib"], 16)
)
record = {
    "schema": "frob.sessionstep/1",
    "step": 2,
    "commit": subprocess.check_output(["git", "-C", root, "rev-parse", "HEAD"], text=True).strip(),
    "host": socket.gethostname().split(".")[0],
    "date": datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
    "toolchain": tomllib.load(open(os.path.join(root, "rust-toolchain.toml"), "rb"))["toolchain"]["channel"],
    "stack_lock_digest": lock_digest,
    "commands": [c for p in ("checks", "necessity", "digests", "record") for c in load(p + ".commands.json", [])],
    "observation": observation,
    "decides": [
        "INT-FSIM-01",
        "BET-04's measurement",
        "whether KILL-FSIM's worker process is needed at once",
        "the hypothesis of step 1, second half",
    ],
    "verdict": "pass" if holds else "fail",
}
json.dump(record, open(os.path.join(out, "record.json"), "w"), indent=1, sort_keys=True)
PY
}

# ---------------------------------------------------------------------------
# The rules of the record, on a synthetic run
# ---------------------------------------------------------------------------
synthetic_run() {
  local dir="$1" here="$2"
  mkdir -p "${dir}"
  python3 -B - "${dir}" "${FIXTURE}" "${here}" <<'PY'
import json, os, sys, tomllib

out, fixture, here = sys.argv[1:4]
oracle = tomllib.load(open(fixture, "rb"))["payload"]
step = {"exit": 0, "wall_s": 1.5, "peak_tree_rss_bytes": 2**30, "max_process_rss_bytes": 2**29}
sibling = [{"fd": "FD-SYNTHETIC", "rev": "0" * 40, "tree_hash": None}]
command = {"name": "synthetic", "cmdline": "synthetic run of the script's own test", "exit": 0,
           "wall_ms": 1, "stdout_digest": "0" * 64, "stderr_digest": "0" * 64}
parts = {
    "checks": {"cold": step, "warm": step, "counts": {"lock_packages": 1}},
    "necessity": {"necessity_salt_unset": {"exit": 101}, "salt_panic": ["synthetic"]},
    "digests": {
        "frankensim": oracle["fd_digest"],
        "here": oracle["fd_digest"] if here == "equal" else "f" * 64,
        "first_difference": None if here == "equal" else "link 0, synthetic",
        "perturbed_differs": True,
        "rollout_frankensim": oracle["rollout_2s_digest"],
        "rollout_here": oracle["rollout_2s_digest"],
        "rollout_repeat_equal": True,
        "rollout_steps": 960,
    },
    "checks.commands": [command],
    "digests.before": sibling,
    "digests.after": sibling,
}
for name, body in parts.items():
    json.dump(body, open(os.path.join(out, name + ".json"), "w"))
PY
}

check_rules() {
  e2e_gate "INT-FSIM-01"
  local validate good bad
  validate="$(example_bin validate_session_record "${FROB_VALIDATE_SESSION_BIN:-}")"

  if e2e_plant "unequal-digests"; then
    e2e_step "plant" "A run whose digest is not FrankenSim's, taken for a pass (must fail)"
    synthetic_run "${E2E_WORK_DIR}/unequal" "different"
    compose "${E2E_WORK_DIR}/unequal" "$(printf '0%.0s' $(seq 64))"
    e2e_assert_eq "verdict:unequal-digests" "$(value "${E2E_WORK_DIR}/unequal/record.json" verdict)" "pass"
    return 0
  fi

  e2e_step "synthetic_pass" "A synthetic run in which everything holds composes to a valid record"
  good="${E2E_WORK_DIR}/good"
  synthetic_run "${good}" "equal"
  compose "${good}" "$(printf '0%.0s' $(seq 64))"
  e2e_assert_eq "verdict_good" "$(value "${good}/record.json" verdict)" "pass"
  e2e_cmd --name "validate_good" -- "${validate}" --file "${good}/record.json" --json

  bad="${E2E_WORK_DIR}/tampered.json"
  python3 -B - "${good}/record.json" "${bad}" <<'PY'
import json, sys

record = json.load(open(sys.argv[1], encoding="utf-8"))
record["observation"]["digest_here"] = None
json.dump(record, open(sys.argv[2], "w"))
PY
  if e2e_plant "tampered-record"; then
    e2e_step "plant" "A record that claims equal digests and holds only one (must fail)"
    e2e_cmd --name "validate:tampered-record" -- "${validate}" --file "${bad}" --json
    return 0
  fi

  e2e_step "controls" "The record's rules refuse what is not so"
  e2e_expect_caught "tampered-record" --gate INT-FSIM-01 -- "${validate}" --file "${bad}" --json
  e2e_assert_json "tampered_reason" "/reason" "session-record-invalid"
  # A cited admission record that does not exist is refused as soon as the repository is asked.
  e2e_expect_caught "uncited-admission" --gate INT-FSIM-01 -- \
    "${validate}" --file "${good}/record.json" --repo-root "${E2E_REPO_ROOT}" --json
  e2e_assert_json "uncited_reason" "/reason" "session-record-invalid"

  e2e_step "synthetic_fail" "A run with other digests composes to a valid record that fails"
  synthetic_run "${E2E_WORK_DIR}/unequal" "different"
  compose "${E2E_WORK_DIR}/unequal" "none"
  e2e_assert_eq "verdict_unequal" "$(value "${E2E_WORK_DIR}/unequal/record.json" verdict)" "fail"
  e2e_cmd --name "validate_unequal" -- "${validate}" --file "${E2E_WORK_DIR}/unequal/record.json" --json

  local committed="${E2E_REPO_ROOT}/docs/delivery/sessions/first/step-2/record.json"
  if [ -f "${committed}" ]; then
    e2e_step "committed" "The committed record holds against the repository"
    e2e_cmd --name "validate_committed" -- "${validate}" --file "${committed}" --repo-root "${E2E_REPO_ROOT}" --json
  fi
}

# ---------------------------------------------------------------------------
# The four runs
# ---------------------------------------------------------------------------
admission_script() {
  if [ "${FROB_STEP2_LOCAL:-0}" = "1" ]; then
    noted "int_fsim_01_$1" env RCH_SHIM_LOCAL_IDE=1 python3 -B "${E2E_REPO_ROOT}/scripts/admission/int_fsim_01.py" "$1" --local
  else
    noted "int_fsim_01_$1" python3 -B "${E2E_REPO_ROOT}/scripts/admission/int_fsim_01.py" "$1"
  fi
  keep_measured "${OUT}/$1.json"
}

part_checks() {
  e2e_step "checks" "Cold, warm and touched-file check of frob-fsim"
  admission_script checks
  local file="${OUT}/checks.json"
  e2e_assert_eq "cold_exit" "$(value "${file}" cold exit)" "0"
  e2e_assert_eq "warm_exit" "$(value "${file}" warm exit)" "0"
  e2e_metric "cold_check_seconds" "$(value "${file}" cold wall_s)" s "<=" 3600
  e2e_metric "warm_check_seconds" "$(value "${file}" warm wall_s)" s "<=" 3600
  e2e_metric "peak_memory_bytes" "$(value "${file}" cold peak_tree_rss_bytes)" bytes "<=" 17179869184
  e2e_metric "peak_process_bytes" "$(value "${file}" cold max_process_rss_bytes)" bytes --observe
  e2e_metric "packages" "$(value "${file}" counts lock_packages)" packages --observe
}

part_necessity() {
  e2e_step "necessity" "The check without the build identity, the patch and the profile overrides"
  admission_script necessity
  local file="${OUT}/necessity.json"
  e2e_assert_num "fails_closed_without_build_identity" "$(value "${file}" necessity_salt_unset exit)" ">=" 1
  e2e_assert_eq "names_the_missing_setting" \
    "$(value "${file}" salt_panic | grep -c FRANKENSIM_DEPGRAPH || true)" "1"
}

part_digests() {
  e2e_step "frankensim" "Digests printed by the probe inside an export of FrankenSim's pinned tree"
  local capture="${OUT}/capture/g1_fd_digest.toml"
  noted "capture_inside_frankensim" "${E2E_REPO_ROOT}/tools/oracle/fsim_g1_digest.sh" --out "${capture}"

  e2e_step "here" "The same digests through the airlock, the perturbed input, and the rollout twice"
  noted "referee_tests" cargo test --locked -j 1 --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" \
    --config "env.FROB_REFEREE_DIAG='1'" -p frob-fsim --features referee --test referee -- --show-output
  python3 -B - "${E2E_LAST_STDOUT}" "${E2E_LAST_STDERR}" "${capture}" "${E2E_REPO_ROOT}/crates/frob-fsim/tests/referee.rs" \
    "${OUT}/digests.json" <<'PY'
import json, os, re, sys, tomllib

stdout, stderr, capture, source, out = sys.argv[1:]
text = "".join(open(p, encoding="utf-8", errors="replace").read() for p in (stdout, stderr))
oracle = tomllib.load(open(capture, "rb"))["payload"] if os.path.exists(capture) else {}


def digest(name):
    found = re.search(rf"{name}=([0-9a-f]{{64}})\b", text)
    return found.group(1) if found else None


def passed(test):
    found = re.search(rf"^test {test} \.\.\. (ok|FAILED)$", text, re.M)
    return found.group(1) == "ok" if found else None


here, own = digest("candidate_fd_digest"), oracle.get("fd_digest")
steps = re.search(r"const ROLLOUT_STEPS_2S: \w+ = ([0-9_]+);", open(source, encoding="utf-8").read())
twice = passed("step_free_two_seconds_repeatable")
different = None
if here and own and here != own:
    # The tests print every acceleration of ours; FrankenSim's probe prints its digest only.
    different = "acceleration of link 0 onward: see candidate.qdd in the referee_tests output"
json.dump({
    "frankensim": own,
    "here": here,
    "first_difference": different,
    "perturbed_differs": passed("g1_fd_digest_changes_on_ulp_perturbation"),
    "rollout_frankensim": oracle.get("rollout_2s_digest"),
    "rollout_here": digest("candidate_rollout_2s_digest"),
    "rollout_repeat_equal": twice,
    "rollout_steps": int(steps.group(1)) if steps and twice else None,
}, open(out, "w"), indent=1)
PY
  local file="${OUT}/digests.json"
  e2e_assert_eq "digest_equals_frankensim" "$(value "${file}" here)" "$(value "${file}" frankensim)"
  e2e_assert_eq "digest_was_printed" "$([ "$(value "${file}" here)" != none ] && printf yes || printf no)" "yes"
  e2e_assert_eq "one_ulp_changes_the_digest" "$(value "${file}" perturbed_differs)" "true"
  e2e_assert_eq "two_rollouts_agree" "$(value "${file}" rollout_repeat_equal)" "true"
  e2e_assert_eq "rollout_steps" "$(value "${file}" rollout_steps)" "960"
  e2e_assert_eq "rollout_equals_frankensim" "$(value "${file}" rollout_here)" "$(value "${file}" rollout_frankensim)"
  e2e_assert_eq "capture_equals_the_fixture" "$(value "${file}" frankensim)" \
    "$(python3 -B -c 'import sys, tomllib; print(tomllib.load(open(sys.argv[1], "rb"))["payload"]["fd_digest"])' "${FIXTURE}")"
}

part_record() {
  : "${FROB_SESSION:?the part record needs FROB_SESSION, the session that records}"
  : "${FROB_IMPLEMENTED_BY:?the part record needs FROB_IMPLEMENTED_BY, the sessions that wrote the crate}"
  local admission validate input hash
  admission="$(example_bin admission "${FROB_ADMISSION_BIN:-}")"
  validate="$(example_bin validate_session_record "${FROB_VALIDATE_SESSION_BIN:-}")"

  e2e_step "admission_record" "The INT-FSIM-01 record of this run; the recorder runs the referee tests itself"
  input="${OUT}/admission_input.json"
  python3 -B - "${E2E_REPO_ROOT}/tests/admission/int_fsim_01_bd007_input.json" "${OUT}" "${input}" <<'PY'
import json, os, sys

base, out, target = sys.argv[1:]
doc = json.load(open(base, encoding="utf-8"))
checks, necessity, digests = (
    json.load(open(os.path.join(out, name + ".json"), encoding="utf-8")) for name in ("checks", "necessity", "digests")
)
counts = checks["counts"]
taken = {
    "cold_check_s": checks["cold"]["wall_s"],
    "warm_check_s": checks["warm"]["wall_s"],
    "warm_touch_s": checks["touch"]["wall_s"],
    "peak_rss_bytes": checks["cold"]["peak_tree_rss_bytes"],
    "max_single_process_rss_bytes": checks["cold"]["max_process_rss_bytes"],
    "jobs": checks["host"]["jobs"],
    "fsim_crates_compiled": counts["admitted_closure_crates"],
    "fsim_lib_lines_compiled": counts["admitted_closure_lines"],
    "fsim_crates_compiled_default": counts["default_closure_crates"],
    "fsim_lib_lines_compiled_default": counts["default_closure_lines"],
    "lockfile_packages_total": counts["lock_packages"],
    "lockfile_packages_registry": counts["lock_registry"],
    "asupersync_packages": counts["asupersync_packages"],
    "necessity_patch_removed_exit": necessity["necessity_patch_removed"]["exit"],
    "necessity_patch_removed_asupersync": necessity["patch_removed_asupersync"],
    "necessity_profiles_removed_exit": necessity["necessity_profiles_removed"]["exit"],
    "necessity_salt_cleared_exit": necessity["necessity_salt_unset"]["exit"],
    "g1_fd_digest": int(digests["here"] is not None and digests["here"] == digests["frankensim"]),
    "g1_rollout_2s_digest": int(
        digests["rollout_here"] is not None and digests["rollout_here"] == digests["rollout_frankensim"]
    ),
}
names = [row["name"] for row in doc["measured"]]
if sorted(names) != sorted(taken):
    sys.exit("the recorder's input measures %s" % sorted(set(names) ^ set(taken)))
for row in doc["measured"]:
    row["value"] = taken[row["name"]]
doc["recorded"] = {**doc["recorded"], "session": os.environ["FROB_SESSION"], "implemented_by": os.environ["FROB_IMPLEMENTED_BY"]}
json.dump(doc, open(target, "w"), indent=1)
PY
  noted "admission_record" "${admission}" record --gate INT-FSIM-01 --input "${input}" --root "${E2E_REPO_ROOT}"
  e2e_assert_eq "admission_recorded" "${E2E_LAST_EXIT}" "0"
  hash="$(cat "${E2E_LAST_STDOUT}" "${E2E_LAST_STDERR}" |
    sed -n -E 's#.*receipts/admissions/INT-FSIM-01/([0-9a-f]{64})\.json.*#\1#p' | tail -n 1)"

  e2e_step "step_record" "step-2/record.json, checked against the oracle fixture and the record it cites"
  compose "${OUT}" "${hash:-none}"
  noted "validate_record" "${validate}" --file "${OUT}/record.json" --repo-root "${E2E_REPO_ROOT}" --json
  e2e_assert_eq "record_is_valid" "${E2E_LAST_EXIT}" "0"
  e2e_assert_eq "verdict" "$(value "${OUT}/record.json" verdict)" "pass"
  printf 'step 2 record: %s\n' "${OUT}/record.json" >&2
}

case "${PART}" in
  "") check_rules ;;
  checks | necessity | digests | record)
    if [ -z "${FROB_STEP2_OUT:-}" ]; then
      printf 'step-2.sh: a part needs FROB_STEP2_OUT, the folder that holds the results of all four\n' >&2
      exit 2
    fi
    if [ -e "${OUT}/${PART}.commands.json" ]; then
      printf 'step-2.sh: %s holds a result of the part %s, and a failing step is not repeated\n' "${OUT}" "${PART}" >&2
      exit 2
    fi
    frob_disk_preflight "${E2E_WORK_DIR}" "12"
    snapshot_siblings "${OUT}/${PART}.before.json"
    "part_${PART}"
    snapshot_siblings "${OUT}/${PART}.after.json"
    e2e_step "siblings" "No sibling checkout changed during this part"
    e2e_assert_eq "siblings_unchanged" "$(cat "${OUT}/${PART}.after.json")" "$(cat "${OUT}/${PART}.before.json")"
    ;;
  *)
    printf 'step-2.sh: FROB_STEP2_PART is checks, necessity, digests or record\n' >&2
    exit 2
    ;;
esac
