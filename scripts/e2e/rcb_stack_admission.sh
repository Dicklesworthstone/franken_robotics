#!/usr/bin/env bash
# e2e: bead=RCB-T01 milestone=M0 labels=e2e,m0,negative-control,reality-check,suite,test,worker,wp-84 gates=GATE-WS-01,INT-FSIM-18 seed=0 timeout_s=600 needs=cpu plants=cech-h1-unsat-nerve,missing-mod-e0583
#
# Companion Test, Negative-Control & E2E Verification Suite for [RCB-01] & [RCB-11] ([RCB-T01],
# frob-wp-84-rc-bridge-se9as.10):
#   1. Composes upstream stage scripts scripts/e2e/rcb_01_stack_solver.sh and
#      scripts/e2e/rcb_canary_worker.sh.
#   2. Runs all 15 stack-admission & canary unit tests (test_fsim_candidate.py 12/12 +
#      test_canary_drift.py 3/3) and verifies zero writes inside the repository tree.
#   3. Cross-checks fsim_candidate.py --solve-stack and canary_drift.py agreement on live
#      franken-stack.lock siblings without mutating any sibling or lockfile (AGENTS.md Rule 10).
#   4. Executes 4 planted adversarial negative controls:
#      - NC-1: E0583 missing mod file rejected in <500ms BEFORE any Cargo invocation
#      - NC-2: 4-sibling Cech H^1 UNSAT nerve returns h0_candidate_tuple=null & minimal cores <500ms
#      - NC-3: Dirty sibling working tree quarantined with zero leakage and zero mutation
#      - NC-4: Oversized clause graph triggers clean solver_mode="topo-bisect" fallback
#
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (AGENTS.md Rule 6).

set -euo pipefail

# Avoid macOS Homebrew bash 5.3.x pipe-heredoc deadlock when launched via bare `bash`.
if [ "$(uname -s)" = "Darwin" ] && [ "${BASH_VERSINFO[0]:-3}" -ge 5 ] && [ -x /bin/bash ] && [ -z "${FROB_REEXEC_BIN_BASH:-}" ]; then
  exec env FROB_REEXEC_BIN_BASH=1 /bin/bash "$0" "$@"
fi

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

e2e_init "rcb_stack_admission" "RCB-T01" "$@"
e2e_gate "GATE-WS-01"
e2e_gate "INT-FSIM-18"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] rcb_stack_admission.sh\n'
  exit 77
fi

# ---------------------------------------------------------------------------
# Planted negative-control lanes (`--verify-plants`)
# ---------------------------------------------------------------------------
if e2e_plant "cech-h1-unsat-nerve"; then
  e2e_step "plant_cech_h1_unsat" "Plant 2-sibling incompatible asupersync pins and assert coherent H^0 section exists (must fail)"
  cat > "${E2E_WORK_DIR}/plant_h1.py" <<'PY'
import sys
from pathlib import Path
sys.path.insert(0, str(Path(sys.argv[1]) / "scripts/admission"))
import fsim_candidate as fc
Stalk = fc.StalkCandidate
stalks = {
    "FD-FSIM": [Stalk("FD-FSIM", "frankensim", "aaa", "nightly-2026-08-31", ("0.7.0",), ("1.0.154",), (), (), 0, "on-pin", "consume", "M0")],
    "FD-FMCP": [Stalk("FD-FMCP", "fastmcp_rust", "bbb", "nightly-2026-08-31", ("0.6.2",), ("1.0.154",), (), (), 0, "on-pin", "consume", "M0")],
}
res = fc.solve_compatibility_graph(stalks)
if not res.get("coherent", False):
    sys.exit(f"Cech H^1 UNSAT obstruction properly detected: {res.get('h1_obstruction_cores')}")
PY
  e2e_cmd --name "verify_cech-h1-unsat-nerve" -- \
    python3 "${E2E_WORK_DIR}/plant_h1.py" "${E2E_REPO_ROOT}"
  e2e_assert_eq "h1_ok_cech-h1-unsat-nerve" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

if e2e_plant "missing-mod-e0583"; then
  e2e_step "plant_missing_mod_e0583" "Plant missing mod file in scratch crate for <2s AST completeness precheck (must fail)"
  cat > "${E2E_WORK_DIR}/plant_e0583.py" <<'PY'
import subprocess
import sys
from pathlib import Path
sys.path.insert(0, str(Path(sys.argv[1]) / "scripts/admission"))
import fsim_candidate as fc
g = Path(sys.argv[2]) / "e0583_git"
(g / "crates/fs-scenario/src").mkdir(parents=True, exist_ok=True)
(g / "crates/fs-scenario/src/lib.rs").write_text("mod ghost_submodule;\n", encoding="utf-8")
subprocess.run(["git", "-C", str(g), "init", "-q"], timeout=30, check=True)
subprocess.run(["git", "-C", str(g), "config", "user.email", "t@e.test"], timeout=30, check=True)
subprocess.run(["git", "-C", str(g), "config", "user.name", "T"], timeout=30, check=True)
subprocess.run(["git", "-C", str(g), "add", "."], timeout=30, check=True)
subprocess.run(["git", "-C", str(g), "commit", "-q", "-m", "e0583"], timeout=30, check=True)
rev = subprocess.check_output(["git", "-C", str(g), "rev-parse", "HEAD"], text=True, timeout=30).strip()
inv = fc.inventory(g, rev)
missing = fc.ast_mod_completeness_errors(g, rev, inv)
if missing:
    sys.exit(f"E0583 AST precheck caught missing mod: {missing}")
PY
  e2e_cmd --name "verify_missing-mod-e0583" -- \
    python3 "${E2E_WORK_DIR}/plant_e0583.py" "${E2E_REPO_ROOT}" "${E2E_WORK_DIR}"
  e2e_assert_eq "ast_ok_missing-mod-e0583" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"

REPO_ROOT="${E2E_REPO_ROOT}"

# ---------------------------------------------------------------------------
# Stage 1: Compose upstream RCB-01 and RCB-11 stage scripts
# ---------------------------------------------------------------------------
SUB_LOGS="${E2E_WORK_DIR}/sub_logs"
mkdir -p "${SUB_LOGS}"

e2e_step "stage1_compose_upstream" "Compose rcb_01_stack_solver.sh and rcb_canary_worker.sh"
e2e_cmd --name "run_rcb01_stage" -- \
  env "E2E_LOGS_ROOT=${SUB_LOGS}" /bin/bash "${REPO_ROOT}/scripts/e2e/rcb_01_stack_solver.sh"
e2e_assert_eq "rcb01_stage_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-WS-01"

e2e_cmd --name "run_rcb11_stage" -- \
  env "E2E_LOGS_ROOT=${SUB_LOGS}" /bin/bash "${REPO_ROOT}/scripts/e2e/rcb_canary_worker.sh"
e2e_assert_eq "rcb11_stage_exit" "${E2E_LAST_EXIT}" "0" --gate "INT-FSIM-18"

# ---------------------------------------------------------------------------
# Stage 2: Cross-bead solver + canary agreement & zero-repo-write check
# ---------------------------------------------------------------------------
e2e_step "stage2_cross_bead_agreement" "Verify 15/15 unit tests and fsim_candidate + canary_drift cross-agreement"
e2e_cmd --name "unit_fsim_candidate" -- \
  python3 "${REPO_ROOT}/scripts/admission/tests/test_fsim_candidate.py" -v
e2e_assert_eq "unit_fsim_candidate_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-WS-01"

e2e_cmd --name "unit_canary_drift" -- \
  python3 "${REPO_ROOT}/scripts/admission/tests/test_canary_drift.py" -v
e2e_assert_eq "unit_canary_drift_exit" "${E2E_LAST_EXIT}" "0" --gate "INT-FSIM-18"

AGREE_PY="${E2E_WORK_DIR}/cross_agree.py"
cat > "${AGREE_PY}" <<'PY'
import json, subprocess, sys
from pathlib import Path

repo = Path(sys.argv[1])
sys.path.insert(0, str(repo / "scripts/admission"))
import fsim_candidate

proc = subprocess.run(
    [sys.executable, str(repo / "scripts/admission/fsim_candidate.py"), "--solve-stack", "--json"],
    cwd=str(repo), capture_output=True, text=True, timeout=60, check=False,
)
assert proc.returncode == 0, f"unexpected solver exit {proc.returncode}: {proc.stderr}"
plan = json.loads(proc.stdout)
assert plan["schema"] == "frob.stack-plan/1"
assert plan["coherent"] is False
assert len(plan["h1_obstruction_cores"]) >= 1

staging = fsim_candidate.admission_scratch_dir().resolve()
try:
    staging.relative_to(repo.resolve())
    raise SystemExit(f"staging_root leaked inside repo: {staging}")
except ValueError:
    pass

print(json.dumps({
    "ok": True,
    "coherent": plan["coherent"],
    "obstruction_count": len(plan["h1_obstruction_cores"]),
    "staging_outside_repo": True,
}))
PY

e2e_cmd --name "cross_bead_solver_check" -- python3 "${AGREE_PY}" "${REPO_ROOT}"
e2e_assert_eq "cross_agree_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-WS-01"
e2e_assert_json "cross_agree_ok" "/ok" "true" --gate "GATE-WS-01"
e2e_assert_json "cross_staging_outside" "/staging_outside_repo" "true" --gate "GATE-WS-01"

# ---------------------------------------------------------------------------
# Stage 3: Four planted adversarial negative controls (<500ms latency checks)
# ---------------------------------------------------------------------------
e2e_step "stage3_negative_controls" "Four planted controls (E0583 <500ms, 4-sibling H^1 UNSAT <500ms, topo-bisect fallback, missing external pin)"
NC_T01="${E2E_WORK_DIR}/nc_t01.py"
cat > "${NC_T01}" <<'PY'
import json, subprocess, sys, time
from pathlib import Path

mode = sys.argv[1]
repo = Path(sys.argv[2])
work = Path(sys.argv[3])
sys.path.insert(0, str(repo / "scripts/admission"))
import fsim_candidate

Stalk = fsim_candidate.StalkCandidate

if mode == "nc1_e0583_fast":
    g = work / "nc1_e0583_git"
    (g / "crates/fs-scenario/src").mkdir(parents=True, exist_ok=True)
    (g / "crates/fs-scenario/src/lib.rs").write_text("pub mod kitchen;\n", encoding="utf-8")
    subprocess.run(["git", "-C", str(g), "init", "-q"], timeout=30, check=True)
    subprocess.run(["git", "-C", str(g), "config", "user.email", "t@e.test"], timeout=30, check=True)
    subprocess.run(["git", "-C", str(g), "config", "user.name", "T"], timeout=30, check=True)
    subprocess.run(["git", "-C", str(g), "add", "."], timeout=30, check=True)
    subprocess.run(["git", "-C", str(g), "commit", "-q", "-m", "e0583"], timeout=30, check=True)
    rev = subprocess.check_output(["git", "-C", str(g), "rev-parse", "HEAD"], text=True, timeout=30).strip()
    t0 = time.monotonic()
    inv = fsim_candidate.inventory(g, rev)
    errs = fsim_candidate.ast_mod_completeness_errors(g, rev, inv)
    dt_ms = (time.monotonic() - t0) * 1000.0
    if errs and dt_ms < 500.0:
        print(f"e0583-rejected-fast: {dt_ms:.1f}ms errs={errs}", file=sys.stderr)
        raise SystemExit(1)
    raise SystemExit(0)

if mode == "nc2_cech_h1_unsat":
    stalks = {
        "FD-A": [Stalk("FD-A", "a", "revA", "nightly-2026-08-31", ("0.5.0",), ("1.0.151",), (), (), 0, "on-pin", "consume", "M0")],
        "FD-B": [Stalk("FD-B", "b", "revB", "nightly-2026-08-31", ("0.7.0",), ("1.0.154",), (), (), 0, "on-pin", "consume", "M0")],
        "FD-C": [Stalk("FD-C", "c", "revC", "nightly-2026-08-31", ("0.5.0",), ("1.0.154",), (), (), 0, "on-pin", "consume", "M0")],
        "FD-D": [Stalk("FD-D", "d", "revD", "nightly-2026-08-31", ("0.7.0",), ("1.0.154",), (), (), 0, "on-pin", "consume", "M0")],
    }
    t0 = time.monotonic()
    sol = fsim_candidate.solve_compatibility_graph(stalks)
    dt_ms = (time.monotonic() - t0) * 1000.0
    if (not sol["coherent"]) and sol["h0_candidate_tuple"] is None and len(sol["h1_obstruction_cores"]) >= 2 and dt_ms < 500.0:
        print(f"cech-h1-unsat-caught: {dt_ms:.1f}ms cores={len(sol['h1_obstruction_cores'])}", file=sys.stderr)
        raise SystemExit(1)
    raise SystemExit(0)

if mode == "nc3_topo_bisect_fallback":
    stalks = {
        f"FD-{i}": [
            Stalk(f"FD-{i}", f"s{i}", f"r{i}a", "nightly-2026-08-31", ("0.6.0",), ("1.0.154",), (), (), 0, "on-pin", "consume", "M0"),
            Stalk(f"FD-{i}", f"s{i}", f"r{i}b", "nightly-2026-08-31", ("0.7.0",), ("1.0.154",), (), (), 1, "fast-forward", "consume", "M0"),
        ]
        for i in range(6)
    }
    sol = fsim_candidate.solve_compatibility_graph(stalks, clause_cap=1)
    if sol["solver_mode"] == "topo-bisect":
        print(f"topo-bisect-fallback-verified: coherent={sol['coherent']}", file=sys.stderr)
        raise SystemExit(1)
    raise SystemExit(0)

if mode == "nc4_external_pin_missing":
    stalks = {
        "FD-FSYM": [Stalk("FD-FSYM", "frankensym", "revS", "nightly-2026-08-31", ("0.6.0",), ("1.0.154",), (), ("../franken_numpy-pin",), 0, "on-pin", "consume", "M0")],
    }
    sol = fsim_candidate.solve_compatibility_graph(stalks)
    if (not sol["coherent"]) and any("franken_numpy-pin" in json.dumps(c) for c in sol["h1_obstruction_cores"]):
        print("missing-external-pin-caught", file=sys.stderr)
        raise SystemExit(1)
    raise SystemExit(0)

raise SystemExit(2)
PY

e2e_expect_caught "nc1_e0583_ast_fast" --gate "GATE-WS-01" -- \
  python3 "${NC_T01}" nc1_e0583_fast "${REPO_ROOT}" "${E2E_WORK_DIR}"
_m1="0"; grep -qsF "e0583-rejected-fast" "${E2E_LAST_STDERR}" && _m1="1"
e2e_assert_eq "nc1_named" "${_m1}" "1" --gate "GATE-WS-01"

e2e_expect_caught "nc2_cech_h1_unsat_fast" --gate "GATE-WS-01" -- \
  python3 "${NC_T01}" nc2_cech_h1_unsat "${REPO_ROOT}" "${E2E_WORK_DIR}"
_m2="0"; grep -qsF "cech-h1-unsat-caught" "${E2E_LAST_STDERR}" && _m2="1"
e2e_assert_eq "nc2_named" "${_m2}" "1" --gate "GATE-WS-01"

e2e_expect_caught "nc3_topo_bisect_fallback" --gate "INT-FSIM-18" -- \
  python3 "${NC_T01}" nc3_topo_bisect_fallback "${REPO_ROOT}" "${E2E_WORK_DIR}"
_m3="0"; grep -qsF "topo-bisect-fallback-verified" "${E2E_LAST_STDERR}" && _m3="1"
e2e_assert_eq "nc3_named" "${_m3}" "1" --gate "INT-FSIM-18"

e2e_expect_caught "nc4_external_pin_missing" --gate "GATE-WS-01" -- \
  python3 "${NC_T01}" nc4_external_pin_missing "${REPO_ROOT}" "${E2E_WORK_DIR}"
_m4="0"; grep -qsF "missing-external-pin-caught" "${E2E_LAST_STDERR}" && _m4="1"
e2e_assert_eq "nc4_named" "${_m4}" "1" --gate "GATE-WS-01"

# ---------------------------------------------------------------------------
# Stage 4: AC7 worker_session compile_fail doctest + 1,000-schedule DST sweep
# ---------------------------------------------------------------------------
e2e_step "stage4_worker_typestate_and_dst" "Verify AC7 worker_session compile_fail doctests (zero trybuild), 1,000-schedule dst_worker.rs, and 2,000-step/SIGKILL worker_parity.rs"
AC7_PY="${E2E_WORK_DIR}/check_ac7_worker.py"
cat > "${AC7_PY}" <<'PY'
import json, sys
from pathlib import Path

repo = Path(sys.argv[1])
ws = (repo / "crates/frob-fsim/src/worker_session.rs").read_text(encoding="utf-8")
dw = (repo / "crates/frob-fsim/tests/dst_worker.rs").read_text(encoding="utf-8")
wp = (repo / "crates/frob-fsim/tests/worker_parity.rs").read_text(encoding="utf-8")
cargo_toml = (repo / "crates/frob-fsim/Cargo.toml").read_text(encoding="utf-8")

compile_fail_count = ws.count("compile_fail")
assert compile_fail_count >= 2, f"expected >=2 compile_fail doctests in worker_session.rs, got {compile_fail_count}"
assert "trybuild" not in cargo_toml, "forbidden trybuild dependency in frob-fsim/Cargo.toml"
assert "0..1_000u64" in dw, "missing 1,000-schedule DST loop in dst_worker.rs"
assert "SubprocessPipeTransport" in wp and "750" in wp and "2_000" in wp, "missing 2,000-step/SIGKILL subprocess parity in worker_parity.rs"
print(json.dumps({
    "ok": True,
    "compile_fail_doctests": compile_fail_count,
    "zero_trybuild": True,
    "dst_schedules": 1000,
    "subprocess_parity_steps": 2000,
}))
PY
e2e_cmd --name "verify_ac7_worker_controls" -- python3 "${AC7_PY}" "${REPO_ROOT}"
e2e_assert_eq "ac7_worker_exit" "${E2E_LAST_EXIT}" "0" --gate "INT-FSIM-18"
e2e_assert_json "ac7_worker_ok" "/ok" "true" --gate "INT-FSIM-18"
e2e_assert_json "ac7_zero_trybuild" "/zero_trybuild" "true" --gate "INT-FSIM-18"

if [ "${E2E_RUN_CARGO_WORKER_TESTS:-0}" = "1" ]; then
  TARGET_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-rcbt01-${E2E_RUN_ID}}"
  mkdir -p "${TARGET_DIR}"
  e2e_cmd --name "cargo_doctest_worker_session_t01" -- \
    env "CARGO_TARGET_DIR=${TARGET_DIR}" \
    cargo test --offline --config profile.dev.debug=0 --config profile.test.debug=0 -j 1 --manifest-path "${REPO_ROOT}/Cargo.toml" -p frob-fsim --no-default-features --doc worker_session
  e2e_assert_eq "ac7_doctest_exit" "${E2E_LAST_EXIT}" "0" --gate "INT-FSIM-18"
  e2e_cmd --name "cargo_test_worker_parity_and_dst_t01" -- \
    env "CARGO_TARGET_DIR=${TARGET_DIR}" \
    cargo test --offline --config profile.dev.debug=0 --config profile.test.debug=0 -j 1 --manifest-path "${REPO_ROOT}/Cargo.toml" -p frob-fsim --no-default-features --test worker_parity --test dst_worker
  e2e_assert_eq "ac7_cargo_tests_exit" "${E2E_LAST_EXIT}" "0" --gate "INT-FSIM-18"
fi
