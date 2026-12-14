#!/usr/bin/env bash
# e2e: bead=UBR-03 milestone=M0 labels=m0,bridge,frob-verbs,frob-cli,solid seed=0 timeout_s=1800 needs=cpu
#
# Verifies that default builds of frob-verbs and frob-cli link no FrankenSim airlock crate
# (`frob-fsim`, `frob-chronicle`, the referee group's `fs-mbd`), that `referee` stays an opt-in
# feature that does link them, that `sim.run` in a default build answers one FROB-REF-790
# envelope with exit 5, and that the KILL-FSIM ledger parses with monotone dates. The planted
# controls (a `default = ["referee"]` on frob-verbs, an out-of-order ledger date) run inside the
# xtask tests of stage 2.
# Never deletes any file or directory (AGENTS.md Rule 6). Bash 3.2 (macOS) and Linux compatible.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

e2e_init "bridge_fsim_decouple" "UBR-03" "$@"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] bridge_fsim_decouple.sh\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"

MANIFEST="${E2E_REPO_ROOT}/Cargo.toml"
TARGET_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-ubr03-${E2E_RUN_ID}}"
mkdir -p "${TARGET_DIR}"

e2e_step "stage1_manifest_check" "Default features exclude referee; referee alone links frob-fsim and frob-chronicle"
# e2e_cmd runs its command with a null stdin, so the program is written to a file first.
_py_manifest_decouple_check="${E2E_WORK_DIR}/manifest_decouple_check.py"
cat >"${_py_manifest_decouple_check}" <<'PY'
import sys, tomllib
from pathlib import Path

root = Path(sys.argv[1])
verbs = tomllib.loads((root / "crates/frob-verbs/Cargo.toml").read_text())
cli = tomllib.loads((root / "crates/frob-cli/Cargo.toml").read_text())
vf = verbs["features"]
assert vf["default"] == ["handlers"], vf["default"]
for dep in ("dep:frob-fsim", "dep:frob-chronicle"):
    assert dep not in vf["handlers"], (dep, vf["handlers"])
    assert dep in vf["referee"], (dep, vf["referee"])
assert "frob-fsim/referee" in vf["referee"], vf["referee"]
assert verbs["dependencies"]["frob-fsim"].get("default-features") is False
assert "referee" not in cli["features"]["default"], cli["features"]["default"]
assert cli["features"]["referee"] == ["frob-verbs/referee"], cli["features"]["referee"]
assert cli["dependencies"]["frob-verbs"].get("default-features") is False
print("UBR-03 manifest check OK")
PY
e2e_cmd --name "manifest_decouple_check" -- python3 "${_py_manifest_decouple_check}" "${E2E_REPO_ROOT}"
e2e_assert_eq "manifest_decouple_check_exit" "${E2E_LAST_EXIT}" "0"

e2e_step "stage2_xtask_tests" "Feature walk over declared metadata and the KILL-FSIM ledger test, with their planted controls"
e2e_cmd --name "xtask_fsim_decouple_tests" -- \
  env "CARGO_TARGET_DIR=${TARGET_DIR}" "CARGO_BUILD_BUILD_DIR=${TARGET_DIR}" \
  cargo test --offline -j 1 --manifest-path "${MANIFEST}" -p xtask --test fsim_decouple
e2e_assert_eq "xtask_fsim_decouple_tests_exit" "${E2E_LAST_EXIT}" "0"

e2e_step "stage3_cargo_tree" "cargo tree of frob-verbs and frob-cli (default features) has no frob-fsim, frob-chronicle or fs-mbd"
for pkg in frob-verbs frob-cli; do
  # `cargo tree --output-file` is unstable; e2e_cmd keeps the command's stdout as an artifact.
  e2e_cmd --name "cargo_tree_${pkg}" -- \
    env "CARGO_TARGET_DIR=${TARGET_DIR}" \
    cargo tree --offline --manifest-path "${MANIFEST}" -p "${pkg}" -e normal,build \
    --prefix none --format "{p}" --charset ascii
  e2e_assert_eq "cargo_tree_${pkg}_exit" "${E2E_LAST_EXIT}" "0"
  tree_out="${E2E_LAST_STDOUT}"
  hits=0
  root_lines=0
  if [ -f "${tree_out}" ]; then
    hits="$(grep -cE '^(frob-fsim|frob-chronicle|fs-mbd|fs-mbd-material|fs-contact) ' "${tree_out}" || true)"
    root_lines="$(head -n 1 "${tree_out}" | grep -c "^${pkg} v" || true)"
  fi
  # The tree must be real (its first line is the package itself) before zero hits means anything.
  e2e_assert_eq "cargo_tree_${pkg}_root_listed" "${root_lines}" "1"
  e2e_assert_eq "cargo_tree_${pkg}_airlock_edges" "${hits}" "0"
done

e2e_step "stage4_sim_run_790" "sim.run in a default build answers one FROB-REF-790 envelope with exit 5"
_py_verify_libtest="${E2E_WORK_DIR}/verify_libtest_exact.py"
cat >"${_py_verify_libtest}" <<'PY'
import json, re, sys
from pathlib import Path

label, target_desc, features_desc, expected_test, list_path, run_path, exit_code = sys.argv[1:8]
rc = int(exit_code)
list_text = Path(list_path).read_text(encoding="utf-8", errors="replace")
run_text = Path(run_path).read_text(encoding="utf-8", errors="replace")

registered = [
    ln[:-6].strip()
    for ln in list_text.splitlines()
    if ln.strip().endswith(": test")
]
m_run = re.search(r"running (\d+) tests?", run_text)
m_res = re.search(
    r"test result: (\w+)\. (\d+) passed; (\d+) failed; (\d+) ignored; (\d+) measured; (\d+) filtered out",
    run_text,
)
exact_ok_line = f"test {expected_test} ... ok"
summary = {
    "label": label,
    "target": target_desc,
    "features": features_desc,
    "expected_test": expected_test,
    "cargo_exit": rc,
    "registered_matches": registered,
    "running_count": int(m_run.group(1)) if m_run else None,
    "result_status": m_res.group(1) if m_res else None,
    "passed": int(m_res.group(2)) if m_res else None,
    "failed": int(m_res.group(3)) if m_res else None,
    "ignored": int(m_res.group(4)) if m_res else None,
    "exact_ok_present": exact_ok_line in run_text,
}
print(json.dumps(summary, sort_keys=True))

errors = []
if rc != 0:
    errors.append(f"cargo test exited {rc}, expected 0")
if registered != [expected_test]:
    errors.append(f"--list selected {registered!r}, expected [{expected_test!r}]")
if summary["running_count"] != 1:
    errors.append(f"running count was {summary['running_count']!r}, expected 1")
if summary["result_status"] != "ok" or summary["passed"] != 1 or summary["failed"] != 0 or summary["ignored"] != 0:
    errors.append(
        f"test summary was status={summary['result_status']!r} passed={summary['passed']!r} "
        f"failed={summary['failed']!r} ignored={summary['ignored']!r}, expected ok/1/0/0"
    )
if not summary["exact_ok_present"]:
    errors.append(f"missing exact pass line: {exact_ok_line!r}")

if errors:
    sys.stderr.write(f"verify_libtest_exact({label}) FAILED: " + "; ".join(errors) + "\n")
    sys.exit(1)
PY

_py_verify_790_cli="${E2E_WORK_DIR}/verify_790_cli.py"
cat >"${_py_verify_790_cli}" <<'PY'
import json, sys
from pathlib import Path

bin_path, stdout_path, stderr_path, exit_code = sys.argv[1:5]
rc = int(exit_code)
raw_out = Path(stdout_path).read_text(encoding="utf-8", errors="replace").strip()
raw_err = Path(stderr_path).read_text(encoding="utf-8", errors="replace")
decoder = json.JSONDecoder()
docs = []
idx = 0
while idx < len(raw_out):
    obj, end = decoder.raw_decode(raw_out, idx)
    docs.append(obj)
    idx = end
    while idx < len(raw_out) and raw_out[idx].isspace():
        idx += 1

assert rc == 5, f"expected exit 5, observed {rc}; stderr={raw_err!r}"
assert len(docs) == 1, f"expected exactly 1 JSON envelope, observed {len(docs)}"
env = docs[0]
assert env.get("schema") == "frob.envelope/1", env.get("schema")
assert env.get("ok") is False, env.get("ok")
assert env.get("exit") == 5, env.get("exit")
assert env.get("verb") == "sim.run", env.get("verb")
ref = env.get("refusal") or {}
assert ref.get("code") == "FROB-REF-790", ref
assert ref.get("pointer") == "foundation/referee/compiled", ref
assert ref.get("observed") == "none", ref
assert ref.get("required") == "referee", ref
print(json.dumps({
    "binary": bin_path,
    "features": "default (no referee)",
    "exit": rc,
    "envelope_count": len(docs),
    "refusal_code": ref.get("code"),
    "refusal_pointer": ref.get("pointer"),
    "stderr_bytes": len(raw_err.encode("utf-8")),
}, sort_keys=True))
PY

VERBS_790_FULL="handlers::sim_run::without_referee_tests::sim_run_without_referee_feature_returns_790"
e2e_cmd --name "frob_verbs_790_unit_list" -- \
  env "CARGO_TARGET_DIR=${TARGET_DIR}" "CARGO_BUILD_BUILD_DIR=${TARGET_DIR}" \
  cargo test --offline -j 1 --manifest-path "${MANIFEST}" -p frob-verbs --lib \
  -- "${VERBS_790_FULL}" --exact --list
e2e_assert_eq "frob_verbs_790_unit_list_exit" "${E2E_LAST_EXIT}" "0"
VERBS_790_LIST_OUT="${E2E_LAST_STDOUT}"

e2e_cmd --name "frob_verbs_790_unit" -- \
  env "CARGO_TARGET_DIR=${TARGET_DIR}" "CARGO_BUILD_BUILD_DIR=${TARGET_DIR}" \
  cargo test --offline -j 1 --manifest-path "${MANIFEST}" -p frob-verbs --lib \
  -- "${VERBS_790_FULL}" --exact --nocapture
e2e_assert_eq "frob_verbs_790_unit_exit" "${E2E_LAST_EXIT}" "0"
VERBS_790_RUN_OUT="${E2E_LAST_STDOUT}"
VERBS_790_RUN_RC="${E2E_LAST_EXIT}"

e2e_cmd --name "frob_verbs_790_unit_verify" -- \
  python3 "${_py_verify_libtest}" "frob-verbs::lib" "frob-verbs --lib" "default (handlers; no referee)" \
  "${VERBS_790_FULL}" "${VERBS_790_LIST_OUT}" "${VERBS_790_RUN_OUT}" "${VERBS_790_RUN_RC}"
e2e_assert_eq "frob_verbs_790_unit_exact_count" "${E2E_LAST_EXIT}" "0"

CLI_790_FULL="missing_referee_group_790"
e2e_cmd --name "frob_cli_790_envelope_list" -- \
  env "CARGO_TARGET_DIR=${TARGET_DIR}" "CARGO_BUILD_BUILD_DIR=${TARGET_DIR}" \
  cargo test --offline -j 1 --manifest-path "${MANIFEST}" -p frob-cli --test cli \
  -- "${CLI_790_FULL}" --exact --list
e2e_assert_eq "frob_cli_790_envelope_list_exit" "${E2E_LAST_EXIT}" "0"
CLI_790_LIST_OUT="${E2E_LAST_STDOUT}"

e2e_cmd --name "frob_cli_790_envelope" -- \
  env "CARGO_TARGET_DIR=${TARGET_DIR}" "CARGO_BUILD_BUILD_DIR=${TARGET_DIR}" \
  cargo test --offline -j 1 --manifest-path "${MANIFEST}" -p frob-cli --test cli \
  -- "${CLI_790_FULL}" --exact --nocapture
e2e_assert_eq "frob_cli_790_envelope_exit" "${E2E_LAST_EXIT}" "0"
CLI_790_RUN_OUT="${E2E_LAST_STDOUT}"
CLI_790_RUN_RC="${E2E_LAST_EXIT}"

e2e_cmd --name "frob_cli_790_envelope_verify" -- \
  python3 "${_py_verify_libtest}" "frob-cli::cli" "frob-cli --test cli" "default (no referee)" \
  "${CLI_790_FULL}" "${CLI_790_LIST_OUT}" "${CLI_790_RUN_OUT}" "${CLI_790_RUN_RC}"
e2e_assert_eq "frob_cli_790_envelope_exact_count" "${E2E_LAST_EXIT}" "0"

FROB_DEFAULT_BIN="${TARGET_DIR}/debug/frob"
if [ ! -x "${FROB_DEFAULT_BIN}" ]; then
  e2e_cmd --name "build_frob_default" -- \
    env "CARGO_TARGET_DIR=${TARGET_DIR}" "CARGO_BUILD_BUILD_DIR=${TARGET_DIR}" \
    cargo build --offline -j 1 --manifest-path "${MANIFEST}" -p frob-cli --bin frob
  e2e_assert_eq "build_frob_default_exit" "${E2E_LAST_EXIT}" "0"
fi
e2e_expect_refusal "FROB-REF-790" "5" -- \
  env -i "FROB_STORE=${E2E_WORK_DIR}/default_790_unused.db" \
  "${FROB_DEFAULT_BIN}" sim run g1 --tier referee --seconds 2 --key ubr03-default-790 --json
e2e_assert_eq "frob_cli_default_790_exit" "${E2E_LAST_EXIT}" "5"
CLI_LIVE_OUT="${E2E_LAST_STDOUT}"
CLI_LIVE_ERR="${E2E_LAST_STDERR}"
CLI_LIVE_RC="${E2E_LAST_EXIT}"
e2e_cmd --name "frob_cli_default_790_check" -- \
  python3 "${_py_verify_790_cli}" "${FROB_DEFAULT_BIN}" "${CLI_LIVE_OUT}" "${CLI_LIVE_ERR}" "${CLI_LIVE_RC}"
e2e_assert_eq "frob_cli_default_790_verified" "${E2E_LAST_EXIT}" "0"

# Negative control: a misspelled / short --exact filter makes cargo test exit 0 with 0 tests;
# the harness MUST reject that zero-test summary.
MISSPELLED_FILTER="sim_run_without_referee_feature_returns_790"
e2e_cmd --name "misspelled_filter_list" -- \
  env "CARGO_TARGET_DIR=${TARGET_DIR}" "CARGO_BUILD_BUILD_DIR=${TARGET_DIR}" \
  cargo test --offline -j 1 --manifest-path "${MANIFEST}" -p frob-verbs --lib \
  -- "${MISSPELLED_FILTER}" --exact --list
MISSPELLED_LIST_OUT="${E2E_LAST_STDOUT}"
e2e_cmd --name "misspelled_filter_run" -- \
  env "CARGO_TARGET_DIR=${TARGET_DIR}" "CARGO_BUILD_BUILD_DIR=${TARGET_DIR}" \
  cargo test --offline -j 1 --manifest-path "${MANIFEST}" -p frob-verbs --lib \
  -- "${MISSPELLED_FILTER}" --exact
e2e_assert_eq "misspelled_filter_cargo_exit_zero" "${E2E_LAST_EXIT}" "0"
MISSPELLED_RUN_OUT="${E2E_LAST_STDOUT}"
MISSPELLED_RUN_RC="${E2E_LAST_EXIT}"
e2e_expect_caught "misspelled-filter-zero-run" -- \
  python3 "${_py_verify_libtest}" "misspelled-control" "frob-verbs --lib" "default (handlers; no referee)" \
  "${VERBS_790_FULL}" "${MISSPELLED_LIST_OUT}" "${MISSPELLED_RUN_OUT}" "${MISSPELLED_RUN_RC}"
e2e_assert_eq "misspelled_filter_zero_run_caught" "${E2E_LAST_EXIT}" "1"

e2e_step "stage5_referee_opt_in" "frob-verbs and frob-cli compile and execute the real M0 G1 free-fall under --features referee"
REFEREE_TARGET_DIR="${TARGET_DIR}/referee"
mkdir -p "${REFEREE_TARGET_DIR}"
e2e_cmd --name "cargo_check_referee" -- \
  env "CARGO_TARGET_DIR=${REFEREE_TARGET_DIR}" "CARGO_BUILD_BUILD_DIR=${REFEREE_TARGET_DIR}" \
  cargo check --offline -j 1 --manifest-path "${MANIFEST}" -p frob-verbs -p frob-cli --features referee
e2e_assert_eq "cargo_check_referee_exit" "${E2E_LAST_EXIT}" "0"

VERBS_REF_SANITY="handlers::sim_run::referee::tests::sanity_metrics_recorded"
e2e_cmd --name "frob_verbs_referee_sanity_list" -- \
  env "CARGO_TARGET_DIR=${REFEREE_TARGET_DIR}" "CARGO_BUILD_BUILD_DIR=${REFEREE_TARGET_DIR}" \
  cargo test --offline -j 1 --manifest-path "${MANIFEST}" -p frob-verbs --lib --features referee \
  -- "${VERBS_REF_SANITY}" --exact --list
e2e_assert_eq "frob_verbs_referee_sanity_list_exit" "${E2E_LAST_EXIT}" "0"
VERBS_REF_SANITY_LIST="${E2E_LAST_STDOUT}"

e2e_cmd --name "frob_verbs_referee_sanity_run" -- \
  env "CARGO_TARGET_DIR=${REFEREE_TARGET_DIR}" "CARGO_BUILD_BUILD_DIR=${REFEREE_TARGET_DIR}" \
  cargo test --offline -j 1 --manifest-path "${MANIFEST}" -p frob-verbs --lib --features referee \
  -- "${VERBS_REF_SANITY}" --exact --nocapture
e2e_assert_eq "frob_verbs_referee_sanity_run_exit" "${E2E_LAST_EXIT}" "0"
VERBS_REF_SANITY_OUT="${E2E_LAST_STDOUT}"
VERBS_REF_SANITY_RC="${E2E_LAST_EXIT}"

e2e_cmd --name "frob_verbs_referee_sanity_verify" -- \
  python3 "${_py_verify_libtest}" "frob-verbs::referee-sanity" "frob-verbs --lib" "referee" \
  "${VERBS_REF_SANITY}" "${VERBS_REF_SANITY_LIST}" "${VERBS_REF_SANITY_OUT}" "${VERBS_REF_SANITY_RC}"
e2e_assert_eq "frob_verbs_referee_sanity_exact_count" "${E2E_LAST_EXIT}" "0"

VERBS_REF_REEXEC="handlers::sim_run::referee::tests::reexecution_same_run_id_new_trace"
e2e_cmd --name "frob_verbs_referee_reexec_list" -- \
  env "CARGO_TARGET_DIR=${REFEREE_TARGET_DIR}" "CARGO_BUILD_BUILD_DIR=${REFEREE_TARGET_DIR}" \
  cargo test --offline -j 1 --manifest-path "${MANIFEST}" -p frob-verbs --lib --features referee \
  -- "${VERBS_REF_REEXEC}" --exact --list
e2e_assert_eq "frob_verbs_referee_reexec_list_exit" "${E2E_LAST_EXIT}" "0"
VERBS_REF_REEXEC_LIST="${E2E_LAST_STDOUT}"

e2e_cmd --name "frob_verbs_referee_reexec_run" -- \
  env "CARGO_TARGET_DIR=${REFEREE_TARGET_DIR}" "CARGO_BUILD_BUILD_DIR=${REFEREE_TARGET_DIR}" \
  cargo test --offline -j 1 --manifest-path "${MANIFEST}" -p frob-verbs --lib --features referee \
  -- "${VERBS_REF_REEXEC}" --exact --nocapture
e2e_assert_eq "frob_verbs_referee_reexec_run_exit" "${E2E_LAST_EXIT}" "0"
VERBS_REF_REEXEC_OUT="${E2E_LAST_STDOUT}"
VERBS_REF_REEXEC_RC="${E2E_LAST_EXIT}"

e2e_cmd --name "frob_verbs_referee_reexec_verify" -- \
  python3 "${_py_verify_libtest}" "frob-verbs::referee-reexec" "frob-verbs --lib" "referee" \
  "${VERBS_REF_REEXEC}" "${VERBS_REF_REEXEC_LIST}" "${VERBS_REF_REEXEC_OUT}" "${VERBS_REF_REEXEC_RC}"
e2e_assert_eq "frob_verbs_referee_reexec_exact_count" "${E2E_LAST_EXIT}" "0"

FROB_REFEREE_BIN="${REFEREE_TARGET_DIR}/debug/frob"
e2e_cmd --name "build_frob_referee" -- \
  env "CARGO_TARGET_DIR=${REFEREE_TARGET_DIR}" "CARGO_BUILD_BUILD_DIR=${REFEREE_TARGET_DIR}" \
  cargo build --offline -j 1 --manifest-path "${MANIFEST}" -p frob-cli --bin frob --features referee
e2e_assert_eq "build_frob_referee_exit" "${E2E_LAST_EXIT}" "0"

_py_verify_referee_g1="${E2E_WORK_DIR}/verify_referee_g1_cli.py"
cat >"${_py_verify_referee_g1}" <<'PY'
import json, re, sys
from pathlib import Path

bin_path, out_a, err_a, rc_a, out_b, err_b, rc_b = sys.argv[1:8]
HEX64 = re.compile(r"^[0-9a-f]{64}$")

def parse_one(stdout_path: str, stderr_path: str, exit_code: str):
    rc = int(exit_code)
    raw_out = Path(stdout_path).read_text(encoding="utf-8", errors="replace").strip()
    raw_err = Path(stderr_path).read_text(encoding="utf-8", errors="replace")
    decoder = json.JSONDecoder()
    docs = []
    idx = 0
    while idx < len(raw_out):
        obj, end = decoder.raw_decode(raw_out, idx)
        docs.append(obj)
        idx = end
        while idx < len(raw_out) and raw_out[idx].isspace():
            idx += 1
    assert rc in (0, 2), f"expected exit 0 or 2, observed {rc}; stderr={raw_err!r}"
    assert len(docs) == 1, f"expected 1 JSON envelope, observed {len(docs)}"
    env = docs[0]
    assert env.get("schema") == "frob.envelope/1", env.get("schema")
    assert env.get("ok") is True, env
    assert env.get("exit") == rc, (env.get("exit"), rc)
    assert env.get("verb") == "sim.run", env.get("verb")
    res = env.get("result") or {}
    assert res.get("outcome") == "completed", res.get("outcome")
    assert res.get("steps") == 960, res.get("steps")
    assert res.get("sim_seconds") == [2, 1], res.get("sim_seconds")
    chunks = res.get("chunks") or []
    assert [c.get("tick_range") for c in chunks] == [[0, 256], [256, 512], [512, 768], [768, 960]], chunks
    assert HEX64.match(str(res.get("final_state_digest", ""))), res.get("final_state_digest")
    t0 = res.get("t0") or {}
    assert HEX64.match(str(t0.get("forward_dynamics_digest", ""))), t0.get("forward_dynamics_digest")
    assert t0.get("links", 0) > 0 and t0.get("nq", 0) > 0 and t0.get("nv", 0) > 0, t0
    g = float(t0["gravity_m_s2"])
    mass = float(t0["mass_kg"])
    drop = float(t0["com_drop_m"])
    mom = float(t0["vertical_momentum_kg_m_s"])
    assert mass > 0 and g > 9.0, (mass, g)
    assert abs(drop + 2.0 * g) <= 2.0 * g / 480.0, (drop, g)
    assert abs(mom + 2.0 * g * mass) < 0.01, (mom, g, mass)
    findings = res.get("findings") or []
    if rc == 0:
        assert not findings, findings
    else:
        assert findings and all(f.get("code") in ("oracle-match", "rollout-match") for f in findings), findings
    return rc, res

rc1, res1 = parse_one(out_a, err_a, rc_a)
rc2, res2 = parse_one(out_b, err_b, rc_b)
assert rc1 == rc2, (rc1, rc2)
assert res1["run"] == res2["run"], (res1["run"], res2["run"])
assert res1["trace"] != res2["trace"], "reexecution must allocate a distinct trace"
assert res1["chunks"] == res2["chunks"], "reexecution chunks diverged"
assert res1["final_state_digest"] == res2["final_state_digest"], "reexecution digest diverged"
assert res2.get("reproduced") is True, res2.get("reproduced")
print(json.dumps({
    "binary": bin_path,
    "features": "referee",
    "exit": rc1,
    "run": res1["run"],
    "steps": res1["steps"],
    "oracle_match": res1.get("oracle_match"),
    "rollout_match": res1.get("rollout_match"),
    "com_drop_m": res1["t0"]["com_drop_m"],
    "vertical_momentum_kg_m_s": res1["t0"]["vertical_momentum_kg_m_s"],
    "final_state_digest": res1["final_state_digest"],
    "reproduced": res2["reproduced"],
}, sort_keys=True))
PY

REFEREE_STORE="${E2E_WORK_DIR}/referee_g1_m0.db"
e2e_cmd --name "frob_cli_referee_g1_run_a" --expect-exit "0,2" -- \
  env -i "FROB_STORE=${REFEREE_STORE}" \
  "${FROB_REFEREE_BIN}" sim run g1 --tier referee --seconds 2 --seed 0 --worlds 1 --key ubr03-referee-m0-a --json
REF_A_OUT="${E2E_LAST_STDOUT}"
REF_A_ERR="${E2E_LAST_STDERR}"
REF_A_RC="${E2E_LAST_EXIT}"

e2e_cmd --name "frob_cli_referee_g1_run_b" --expect-exit "0,2" -- \
  env -i "FROB_STORE=${REFEREE_STORE}" \
  "${FROB_REFEREE_BIN}" sim run g1 --tier referee --seconds 2 --seed 0 --worlds 1 --key ubr03-referee-m0-b --json
REF_B_OUT="${E2E_LAST_STDOUT}"
REF_B_ERR="${E2E_LAST_STDERR}"
REF_B_RC="${E2E_LAST_EXIT}"

e2e_cmd --name "frob_cli_referee_g1_verify" -- \
  python3 "${_py_verify_referee_g1}" "${FROB_REFEREE_BIN}" \
  "${REF_A_OUT}" "${REF_A_ERR}" "${REF_A_RC}" \
  "${REF_B_OUT}" "${REF_B_ERR}" "${REF_B_RC}"
e2e_assert_eq "frob_cli_referee_g1_verified" "${E2E_LAST_EXIT}" "0"

e2e_step "stage6_ledger" "The KILL-FSIM ledger records the 2026-11-26..29 sibling breakage"
ledger_hits="$(grep -c 'UBR-03: 2026-11-26..29 sibling churn' "${E2E_REPO_ROOT}/docs/delivery/kill-fsim/ledger.toml" || true)"
e2e_assert_eq "kill_fsim_ledger_ubr03_entry" "${ledger_hits}" "1"
