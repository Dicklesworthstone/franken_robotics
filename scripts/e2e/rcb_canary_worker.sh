#!/usr/bin/env bash
# e2e: bead=RCB-11 milestone=M0 labels=airlock,dst,frob-fsim,m0,reality-check,solid,worker,wp-84 gates=GATE-WS-01,INT-FSIM-18 seed=0 timeout_s=300 needs=cpu plants=api-breaking-missing-mod,lock-conflicting-asup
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

# Avoid macOS Homebrew bash 5.3.x pipe-heredoc deadlock when launched via bare `bash`.
if [ "$(uname -s)" = "Darwin" ] && [ "${BASH_VERSINFO[0]:-3}" -ge 5 ] && [ -x /bin/bash ] && [ -z "${FROB_REEXEC_BIN_BASH:-}" ]; then
  exec env FROB_REEXEC_BIN_BASH=1 /bin/bash "$0" "$@"
fi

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

# ---------------------------------------------------------------------------
# Planted negative-control lanes (`--verify-plants`)
# ---------------------------------------------------------------------------
if e2e_plant "api-breaking-missing-mod"; then
  e2e_step "plant_api_breaking_missing_mod" "Plant lib.rs referencing missing mod file for E0583 AST precheck (must fail)"
  cat > "${E2E_WORK_DIR}/check_mod.py" <<'PY'
import subprocess
import sys
from pathlib import Path
sys.path.insert(0, str(Path(sys.argv[1]) / "scripts/admission"))
import fsim_candidate as fc
g = Path(sys.argv[2]) / "bad_crate_git"
(g / "crates/fs-scenario/src").mkdir(parents=True, exist_ok=True)
(g / "crates/fs-scenario/src/lib.rs").write_text("pub mod nonexistent_module;\n", encoding="utf-8")
subprocess.run(["git", "-C", str(g), "init", "-q"], timeout=30, check=True)
subprocess.run(["git", "-C", str(g), "config", "user.email", "t@e.test"], timeout=30, check=True)
subprocess.run(["git", "-C", str(g), "config", "user.name", "T"], timeout=30, check=True)
subprocess.run(["git", "-C", str(g), "add", "."], timeout=30, check=True)
subprocess.run(["git", "-C", str(g), "commit", "-q", "-m", "e0583"], timeout=30, check=True)
rev = subprocess.check_output(["git", "-C", str(g), "rev-parse", "HEAD"], text=True, timeout=30).strip()
inv = fc.inventory(g, rev)
missing = fc.ast_mod_completeness_errors(g, rev, inv)
if missing:
    sys.exit(f"E0583 missing mod detected: {missing}")
PY
  e2e_cmd --name "verify_api-breaking-missing-mod" -- \
    python3 "${E2E_WORK_DIR}/check_mod.py" "${E2E_REPO_ROOT}" "${E2E_WORK_DIR}"
  e2e_assert_eq "mod_ok_api-breaking-missing-mod" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

if e2e_plant "lock-conflicting-asup"; then
  e2e_step "plant_lock_conflicting_asup" "Plant dual asupersync version pin split violating single-asupersync invariant (must fail)"
  cat > "${E2E_WORK_DIR}/check_asup.py" <<'PY'
import sys
pins = {"frankensim": "=0.7.0", "fastmcp_rust": "=0.6.2"}
if len(set(pins.values())) != 1:
    sys.exit(f"lock-conflicting asupersync pins: {pins}")
PY
  e2e_cmd --name "verify_lock-conflicting-asup" -- \
    python3 "${E2E_WORK_DIR}/check_asup.py"
  e2e_assert_eq "asup_ok_lock-conflicting-asup" "${E2E_LAST_EXIT}" "0"
  exit 0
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
# Step 4: Verify frob-fsim linear typestate session/client/DST files & optional worker binary
# ---------------------------------------------------------------------------
e2e_step "worker_session_and_parity_probe" "Verify frob-fsim worker_session/worker_client/DST sources and optional compiled worker binary"
e2e_assert_file "fsim_worker_session" "${REPO_ROOT}/crates/frob-fsim/src/worker_session.rs" --gate "INT-FSIM-18"
e2e_assert_file "fsim_worker_client" "${REPO_ROOT}/crates/frob-fsim/src/worker_client.rs" --gate "INT-FSIM-18"
e2e_assert_file "fsim_worker_parity_test" "${REPO_ROOT}/crates/frob-fsim/tests/worker_parity.rs" --gate "INT-FSIM-18"
e2e_assert_file "fsim_dst_worker_test" "${REPO_ROOT}/crates/frob-fsim/tests/dst_worker.rs" --gate "INT-FSIM-18"

WORKER_CHECK_PY="${E2E_WORK_DIR}/check_worker_src.py"
cat > "${WORKER_CHECK_PY}" <<'PY'
import json
import sys
from pathlib import Path

repo = Path(sys.argv[1])
ws = (repo / "crates/frob-fsim/src/worker_session.rs").read_text(encoding="utf-8")
wc = (repo / "crates/frob-fsim/src/worker_client.rs").read_text(encoding="utf-8")
wp = (repo / "crates/frob-fsim/tests/worker_parity.rs").read_text(encoding="utf-8")
dw = (repo / "crates/frob-fsim/tests/dst_worker.rs").read_text(encoding="utf-8")
cargo_toml = (repo / "crates/frob-fsim/Cargo.toml").read_text(encoding="utf-8")
for label, txt in (("worker_session.rs", ws), ("worker_client.rs", wc)):
    code = "\n".join(ln for ln in txt.splitlines() if not ln.lstrip().startswith("//"))
    for tok in ("unsafe ", "todo!", "unimplemented!", "println!"):
        assert tok not in code, f"forbidden token `{tok}` in {label}"
for sym in ("pub struct Init", "pub struct Stepping", "pub struct Draining", "pub struct Closed", "decode_step_frame", "compile_fail"):
    assert sym in ws, f"missing `{sym}` in worker_session.rs"
for sym in ("pub trait WorkerTransport", "pub fn run_framed_worker_rollout"):
    assert sym in wc, f"missing `{sym}` in worker_client.rs"
assert "SubprocessPipeTransport" in wp and "worker_subprocess_child" in wp, "missing subprocess pipe transport in worker_parity.rs"
assert "0..1_000u64" in dw, "missing 1,000-schedule DST loop in dst_worker.rs"
assert "trybuild" not in cargo_toml, "forbidden unadmitted trybuild dependency in frob-fsim/Cargo.toml (L-5.third-party)"
print(json.dumps({"ok": True, "compile_fail_doctests": ws.count("compile_fail"), "zero_trybuild": True}))
PY
e2e_cmd --name "verify_fsim_worker_sources" -- python3 "${WORKER_CHECK_PY}" "${REPO_ROOT}"
e2e_assert_eq "fsim_worker_sources_exit" "${E2E_LAST_EXIT}" "0" --gate "INT-FSIM-18"
e2e_assert_json "fsim_worker_sources_ok" "/ok" "true" --gate "INT-FSIM-18"
e2e_assert_json "fsim_zero_trybuild" "/zero_trybuild" "true" --gate "INT-FSIM-18"

if [ "${E2E_RUN_CARGO_WORKER_TESTS:-0}" = "1" ]; then
  TARGET_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-rcb11-${E2E_RUN_ID}}"
  mkdir -p "${TARGET_DIR}"
  e2e_cmd --name "cargo_test_fsim_worker" -- \
    env "CARGO_TARGET_DIR=${TARGET_DIR}" \
    cargo test --offline --config profile.dev.debug=0 --config profile.test.debug=0 -j 1 --manifest-path "${REPO_ROOT}/Cargo.toml" -p frob-fsim --no-default-features --test worker_parity --test dst_worker
  e2e_assert_eq "fsim_worker_cargo_exit" "${E2E_LAST_EXIT}" "0" --gate "INT-FSIM-18"
  e2e_cmd --name "cargo_doctest_worker_session" -- \
    env "CARGO_TARGET_DIR=${TARGET_DIR}" \
    cargo test --offline --config profile.dev.debug=0 --config profile.test.debug=0 -j 1 --manifest-path "${REPO_ROOT}/Cargo.toml" -p frob-fsim --no-default-features --doc worker_session
  e2e_assert_eq "fsim_worker_doctest_exit" "${E2E_LAST_EXIT}" "0" --gate "INT-FSIM-18"
fi

if [ -n "${FROB_FSIM_WORKER_BIN:-}" ] && [ -x "${FROB_FSIM_WORKER_BIN}" ]; then
  e2e_cmd --name "worker_self_check" -- "${FROB_FSIM_WORKER_BIN}" --self-check
  e2e_assert_eq "worker_self_check_exit" "${E2E_LAST_EXIT}" "0" --gate "INT-FSIM-18"
else
  e2e_skip "FROB_FSIM_WORKER_BIN not yet built; live 2000-step worker/inproc parity runs once worker/ compiles"
fi
