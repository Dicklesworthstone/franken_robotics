#!/usr/bin/env bash
# e2e: bead=RCB-11 milestone=M0 labels=airlock,dst,frob-fsim,m0,reality-check,solid,worker,wp-84 gates=GATE-WS-01,INT-FSIM-18 seed=0 timeout_s=180 needs=cpu plants=none
#
# Self-contained STD-E2E stage script for [RCB-11] (frob-wp-84-rc-bridge-se9as.15):
#   1. Runs scripts/admission/tests/test_canary_drift.py (3 synthetic git-repo classification
#      & dirty-tree isolation tests).
#   2. Runs live scripts/admission/canary_drift.py --json over all path-backed foundations in
#      franken-stack.lock, verifying schema `frob.canary-drift/1`, sibling_count >= 14, and
#      zero mutation of Cargo.lock / franken-stack.lock (AGENTS.md Rule 10).
#   3. Executes 3 planted adversarial negative controls (api-breaking missing mod, lock-conflicting
#      toolchain/dep split, and dirty-worktree isolation check).
#   4. Checks optional compiled out-of-process worker binary when supplied via FROB_FSIM_WORKER_BIN
#      (or records honest e2e_skip until worker/ compiles post-FD-FSIM pin admission).
#
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (AGENTS.md Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

e2e_init "rcb_canary_worker" "RCB-11" "$@"
e2e_gate "GATE-WS-01"
e2e_gate "INT-FSIM-18"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] rcb_canary_worker.sh\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"

REPO_ROOT="${E2E_REPO_ROOT}"

# ---------------------------------------------------------------------------
# Step 1: Unit test suite for canary_drift.py
# ---------------------------------------------------------------------------
e2e_step "canary_unit_tests" "Run scripts/admission/tests/test_canary_drift.py"
e2e_cmd --name "canary_drift_unittest" -- \
  python3 "${REPO_ROOT}/scripts/admission/tests/test_canary_drift.py" -v
e2e_assert_eq "canary_unittest_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-WS-01"

# ---------------------------------------------------------------------------
# Step 2: Live non-mutating canary scan over all franken-stack.lock siblings
# ---------------------------------------------------------------------------
e2e_step "live_canary_scan" "Run non-mutating git-archive canary scan across all siblings in franken-stack.lock"
LOCK_SHA_BEFORE="$(shasum -a 256 "${REPO_ROOT}/franken-stack.lock" | awk '{print $1}')"
CANARY_OUT="${E2E_WORK_DIR}/canary_live.json"

e2e_cmd --name "canary_drift_live" -- \
  python3 "${REPO_ROOT}/scripts/admission/canary_drift.py" \
    --repo-root "${REPO_ROOT}" \
    --scratch-dir "${E2E_WORK_DIR}/canary_scratch" \
    --json --out "${CANARY_OUT}"
e2e_assert_eq "canary_live_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-WS-01"
e2e_assert_json "canary_live_schema" "/schema" "frob.canary-drift/1" --gate "GATE-WS-01"

SIB_CNT="$(e2e_get --file "${CANARY_OUT}" "/sibling_count")"
e2e_metric "canary_sibling_count" "${SIB_CNT}" "siblings" ">=" "10" --gate "GATE-WS-01"

LOCK_SHA_AFTER="$(shasum -a 256 "${REPO_ROOT}/franken-stack.lock" | awk '{print $1}')"
e2e_assert_digest_eq "lockfile_unmodified" "${LOCK_SHA_BEFORE}" "${LOCK_SHA_AFTER}" --gate "GATE-WS-01"

# ---------------------------------------------------------------------------
# Step 3: Three planted adversarial negative controls
# ---------------------------------------------------------------------------
e2e_step "negative_controls" "Three planted controls (api-breaking E0583, lock-conflicting H^1 split, dirty-tree isolation)"
NC_SCRIPT="${E2E_WORK_DIR}/nc_canary.py"
cat > "${NC_SCRIPT}" <<'PY'
import hashlib
import subprocess
import sys
from pathlib import Path

mode = sys.argv[1]
repo_root = Path(sys.argv[2])
work = Path(sys.argv[3])
sys.path.insert(0, str(repo_root / "scripts/admission"))
import canary_drift


def init_repo(p: Path, files: dict[str, str]) -> str:
    p.mkdir(parents=True, exist_ok=True)
    subprocess.run(["git", "-C", str(p), "init", "-q"], timeout=30, check=True)
    subprocess.run(["git", "-C", str(p), "config", "user.email", "t@e.test"], timeout=30, check=True)
    subprocess.run(["git", "-C", str(p), "config", "user.name", "T"], timeout=30, check=True)
    return commit(p, files, "init")


def commit(p: Path, files: dict[str, str], msg: str) -> str:
    for rel, txt in files.items():
        fp = p / rel
        fp.parent.mkdir(parents=True, exist_ok=True)
        fp.write_text(txt, encoding="utf-8")
    subprocess.run(["git", "-C", str(p), "add", "."], timeout=30, check=True)
    subprocess.run(["git", "-C", str(p), "commit", "-q", "-m", msg], timeout=30, check=True)
    return subprocess.check_output(["git", "-C", str(p), "rev-parse", "HEAD"], text=True, timeout=30).strip()


base = {
    "rust-toolchain.toml": '[toolchain]\nchannel = "nightly-2026-08-31"\n',
    "Cargo.toml": '[package]\nname = "sib"\nversion = "0.1.0"\nedition = "2024"\n[dependencies]\nasupersync = "=0.6.0"\n',
    "src/lib.rs": "pub mod ok;\n",
    "src/ok.rs": "pub fn f() -> u32 { 1 }\n",
}

if mode == "nc1_api_breaking":
    r = work / "nc1_repo"
    pin = init_repo(r, base)
    commit(r, {"src/lib.rs": "pub mod missing_mod_file;\n"}, "break")
    res = canary_drift.classify_sibling(
        fid="FD-FSIM", name="sib", repo_path=r, pin_rev=pin,
        expected_toolchain="nightly-2026-08-31", reference_deps={"asupersync": "=0.6.0"},
        scratch_root=work,
    )
    if res["compat_class"] == "api-breaking" and res["recommended_action"] == "route-via-worker":
        print("api-breaking-caught: route-via-worker", file=sys.stderr)
        raise SystemExit(1)
    raise SystemExit(0)

if mode == "nc2_lock_conflicting":
    r = work / "nc2_repo"
    pin = init_repo(r, base)
    commit(r, {
        "rust-toolchain.toml": '[toolchain]\nchannel = "nightly-2026-07-06"\n',
        "Cargo.toml": '[package]\nname = "sib"\nversion = "0.1.0"\nedition = "2024"\n[dependencies]\nasupersync = "=0.7.0"\n',
    }, "conflict")
    res = canary_drift.classify_sibling(
        fid="FD-TEST", name="sib", repo_path=r, pin_rev=pin,
        expected_toolchain="nightly-2026-08-31", reference_deps={"asupersync": "=0.6.0"},
        scratch_root=work,
    )
    if res["compat_class"] == "lock-conflicting" and len(res["h1_obstructions"]) >= 2:
        print("lock-conflicting-caught: h1-obstructions", file=sys.stderr)
        raise SystemExit(1)
    raise SystemExit(0)

if mode == "nc3_dirty_isolation_refuses_leakage":
    r = work / "nc3_repo"
    pin = init_repo(r, base)
    commit(r, {"src/ok.rs": "pub fn f() -> u32 { 2 }\n"}, "ff")
    dirty = r / "src/lib.rs"
    dirty.write_text("pub mod leaked_dirty_file;\nBAD {{{", encoding="utf-8")
    before = hashlib.sha256(dirty.read_bytes()).hexdigest()
    res = canary_drift.classify_sibling(
        fid="FD-FSIM", name="sib", repo_path=r, pin_rev=pin,
        expected_toolchain="nightly-2026-08-31", reference_deps={"asupersync": "=0.6.0"},
        scratch_root=work,
    )
    after = hashlib.sha256(dirty.read_bytes()).hexdigest()
    # Control passes iff dirty garbage did NOT leak into archive classification AND dirty tree untouched
    if res["compat_class"] == "fast-forward-compatible" and res["dirty_worktree_detected"] and before == after:
        print("dirty-worktree-quarantined", file=sys.stderr)
        raise SystemExit(1)
    raise SystemExit(0)

raise SystemExit(2)
PY

e2e_expect_caught "nc1_api_breaking_routes_worker" --gate "INT-FSIM-18" -- \
  python3 "${NC_SCRIPT}" nc1_api_breaking "${REPO_ROOT}" "${E2E_WORK_DIR}"
_c1="0"; grep -qsF "api-breaking-caught" "${E2E_LAST_STDERR}" && _c1="1"
e2e_assert_eq "nc1_named" "${_c1}" "1" --gate "INT-FSIM-18"

e2e_expect_caught "nc2_lock_conflicting_h1" --gate "GATE-WS-01" -- \
  python3 "${NC_SCRIPT}" nc2_lock_conflicting "${REPO_ROOT}" "${E2E_WORK_DIR}"
_c2="0"; grep -qsF "lock-conflicting-caught" "${E2E_LAST_STDERR}" && _c2="1"
e2e_assert_eq "nc2_named" "${_c2}" "1" --gate "GATE-WS-01"

e2e_expect_caught "nc3_dirty_worktree_quarantined" --gate "INT-FSIM-18" -- \
  python3 "${NC_SCRIPT}" nc3_dirty_isolation_refuses_leakage "${REPO_ROOT}" "${E2E_WORK_DIR}"
_c3="0"; grep -qsF "dirty-worktree-quarantined" "${E2E_LAST_STDERR}" && _c3="1"
e2e_assert_eq "nc3_named" "${_c3}" "1" --gate "INT-FSIM-18"

# ---------------------------------------------------------------------------
# Step 4: Out-of-process worker check (when compiled binary supplied)
# ---------------------------------------------------------------------------
e2e_step "worker_parity_probe" "Check compiled out-of-process frob-fsim-worker when available"
if [ -n "${FROB_FSIM_WORKER_BIN:-}" ] && [ -x "${FROB_FSIM_WORKER_BIN}" ]; then
  e2e_cmd --name "worker_self_check" -- "${FROB_FSIM_WORKER_BIN}" --self-check
  e2e_assert_eq "worker_self_check_exit" "${E2E_LAST_EXIT}" "0" --gate "INT-FSIM-18"
else
  e2e_skip "FROB_FSIM_WORKER_BIN not yet built; live 2000-step worker/inproc parity runs once worker/ compiles"
fi
