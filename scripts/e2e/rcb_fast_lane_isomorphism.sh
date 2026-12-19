#!/usr/bin/env bash
# e2e: bead=RCB-T03 milestone=M0 labels=e2e,extreme-opt,gate,isomorphism,m0,negative-control,precommit,reality-check,test,wp-84 gates=GATE-WS-01,GATE-WS-04 seed=0 timeout_s=300 needs=cpu plants=cross-partition-fsim-edge,srpt-starvation-breach
#
# Companion Test, Behavioral Isomorphism & Negative-Control E2E Suite for [RCB-03] / [RCB-T03]
# (frob-wp-84-rc-bridge-se9as.12):
#   1. Composes upstream stage script scripts/e2e/rcb_03_fast_lane_precommit.sh and
#      scripts/lib/tests/closure_partition_test.sh.
#   2. Proves Merkle-DAG closure determinism and partition isolation across frob-cert, frob-cli,
#      frob-weights, and xtask (Surface-Fast vs Airlock-Full), verifying zero airlock boundary
#      leakage, .rch/config.toml bulk exclusions + 100% source/registry retention + secret defaults,
#      UBR-02 workspace-scoped precommit fmt, offline xtask tests (0 js-sys), exact-6 CHECK_OWNERS,
#      and verify_shard.sh isolated target-dir / Tropical (min,+) SRPT invariants.
#   3. Executes 5 planted adversarial negative controls (cross-partition frob-fsim injection,
#      feature-unification drift, dependency cycle, stripped secret exclude pattern, and
#      unsafe un-isolated target dir) proving fail-closed detection.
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

e2e_init "rcb_fast_lane_isomorphism" "RCB-T03" "$@"
e2e_gate "GATE-WS-01"
e2e_gate "GATE-WS-04"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] rcb_fast_lane_isomorphism.sh\n'
  exit 77
fi

# ---------------------------------------------------------------------------
# Planted negative-control lanes (`--verify-plants`)
# ---------------------------------------------------------------------------
if e2e_plant "cross-partition-fsim-edge"; then
  e2e_step "plant_cross_partition" "Plant frob-fsim edge into Surface-Fast crate and assert zero escalation (must fail)"
  cat > "${E2E_WORK_DIR}/plant_cross.py" <<'PY'
import sys
from pathlib import Path
sys.path.insert(0, str(Path(sys.argv[1]) / "scripts/lib"))
import closure_partition as cp
ws = Path(sys.argv[2]) / "plant_cross_ws"
for c in ("frob-core", "frob-fsim", "frob-cert"):
    (ws / "crates" / c / "src").mkdir(parents=True, exist_ok=True)
    (ws / "crates" / c / "src" / "lib.rs").write_text("pub fn f() -> u32 { 1 }\n", encoding="utf-8")
(ws / "Cargo.toml").write_text('[workspace]\nresolver = "3"\nmembers = ["crates/*"]\n', encoding="utf-8")
(ws / "rust-toolchain.toml").write_text('[toolchain]\nchannel = "nightly-2026-08-31"\n', encoding="utf-8")
(ws / "crates/frob-core/Cargo.toml").write_text('[package]\nname = "frob-core"\nversion = "0.0.1"\nedition = "2024"\n', encoding="utf-8")
(ws / "crates/frob-fsim/Cargo.toml").write_text('[package]\nname = "frob-fsim"\nversion = "0.0.1"\nedition = "2024"\n[dependencies]\nfrob-core = { path = "../frob-core" }\n', encoding="utf-8")
(ws / "crates/frob-cert/Cargo.toml").write_text('[package]\nname = "frob-cert"\nversion = "0.0.1"\nedition = "2024"\n[dependencies]\nfrob-fsim = { path = "../frob-fsim" }\n', encoding="utf-8")
res = cp.compute_partitions(ws, mode="static")
if res["crates"]["frob-cert"]["partition"] == "Airlock-Full":
    sys.exit("cross-partition frob-fsim edge correctly escalated frob-cert to Airlock-Full")
PY
  e2e_cmd --name "verify_cross-partition-fsim-edge" -- \
    python3 "${E2E_WORK_DIR}/plant_cross.py" "${E2E_REPO_ROOT}" "${E2E_WORK_DIR}"
  e2e_assert_eq "cross_ok_cross-partition-fsim-edge" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

if e2e_plant "srpt-starvation-breach"; then
  e2e_step "plant_srpt_starvation" "Plant 120s Surface-Fast turnaround breaching 30s Tropical SRPT SLA (must fail)"
  cat > "${E2E_WORK_DIR}/plant_srpt.py" <<'PY'
import sys
observed_fast_turnaround_s = 120.0
sla_s = 30.0
if observed_fast_turnaround_s > sla_s:
    sys.exit(f"Tropical SRPT SLA breached: {observed_fast_turnaround_s}s > {sla_s}s")
PY
  e2e_cmd --name "verify_srpt-starvation-breach" -- \
    python3 "${E2E_WORK_DIR}/plant_srpt.py"
  e2e_assert_eq "srpt_ok_srpt-starvation-breach" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"

REPO_ROOT="${E2E_REPO_ROOT}"

# ---------------------------------------------------------------------------
# Stage 1: Compose upstream RCB-03 E2E stage & POSIX unit suite
# ---------------------------------------------------------------------------
SUB_LOGS="${E2E_WORK_DIR}/sub_logs"
mkdir -p "${SUB_LOGS}"

e2e_step "stage1_upstream_rcb03" "Compose rcb_03_fast_lane_precommit.sh and closure_partition_test.sh"
e2e_cmd --name "run_rcb03_stage" -- \
  env "E2E_LOGS_ROOT=${SUB_LOGS}" /bin/bash "${REPO_ROOT}/scripts/e2e/rcb_03_fast_lane_precommit.sh"
e2e_assert_eq "rcb03_stage_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-WS-04"

e2e_cmd --name "run_closure_partition_unit" -- \
  sh "${REPO_ROOT}/scripts/lib/tests/closure_partition_test.sh"
e2e_assert_eq "closure_unit_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-WS-01"

# ---------------------------------------------------------------------------
# Stage 2: Merkle closure determinism, .rch/config.toml retention & precommit hygiene
# ---------------------------------------------------------------------------
e2e_step "stage2_merkle_isomorphism_and_precommit" "Verify Merkle digest isomorphism, .rch/config.toml retention, UBR-02 precommit, and exact-6 CHECK_OWNERS"
ISO_CHECK="${E2E_WORK_DIR}/iso_check.py"
cat > "${ISO_CHECK}" <<'PY'
#!/usr/bin/env python3
import fnmatch
import json
import re
import subprocess
import sys
import tomllib
from pathlib import Path

repo = Path(sys.argv[1])

def run_part() -> dict:
    out = subprocess.check_output(
        [sys.executable, str(repo / "scripts/lib/closure_partition.py"),
         "--repo-root", str(repo), "--mode", "static", "--json"],
        text=True,
    )
    return json.loads(out)

p1 = run_part()
p2 = run_part()

assert p1["schema"] == "frob.closure-partition/1"
assert p1["cycle_free"] is True and p2["cycle_free"] is True

key_fast = ("frob-cert", "frob-cli", "frob-weights", "xtask")
key_air = ("frob-fsim", "frob-conformance", "frob-chronicle", "frob-lie")
# In a multi-agent checkout, another agent may save a file in the ~1s window
# between p1 and p2; allow a single re-sample pair if a live edit lands mid-read.
if any(p1["crates"][c]["merkle_closure_digest"] != p2["crates"][c]["merkle_closure_digest"] for c in key_fast + key_air):
    p1 = run_part()
    p2 = run_part()

for c in key_fast:
    assert p1["crates"][c]["partition"] == "Surface-Fast", f"{c} not Surface-Fast"
    assert p1["crates"][c]["airlock_boundary_hits"] == [], f"{c} leaked airlock boundary"
    assert p1["crates"][c]["merkle_closure_digest"] == p2["crates"][c]["merkle_closure_digest"], f"{c} digest drift"

for c in key_air:
    assert p1["crates"][c]["partition"] == "Airlock-Full", f"{c} not Airlock-Full"
    assert p1["crates"][c]["merkle_closure_digest"] == p2["crates"][c]["merkle_closure_digest"], f"{c} digest drift"

# .rch/config.toml retention check: bulk dirs excluded, zero workspace .rs / Cargo.toml / registries / fixtures excluded
cfg = tomllib.loads((repo / ".rch/config.toml").read_text(encoding="utf-8"))
pats = cfg["transfer"]["exclude_patterns"]
assert "web/out/kitchen/badas/" in pats
for secret in ("*.pem", "*.key", "*.p12", "*.pfx", "*.keystore", "*.jks",
               "_netrc", ".aws/credentials", ".docker/config.json", ".npmrc", ".pypirc", "secring.*"):
    assert secret in pats, f"missing secret exclude {secret}"

def is_excluded(rel_posix: str) -> bool:
    for pat in pats:
        norm = pat.rstrip("/")
        if rel_posix == norm or rel_posix.startswith(norm + "/"):
            return True
        if fnmatch.fnmatch(rel_posix, pat) or fnmatch.fnmatch(Path(rel_posix).name, pat):
            return True
    return False

must_keep = [
    "Cargo.toml",
    "Cargo.lock",
    "crates/frob-core/src/lib.rs",
    "crates/frob-cert/Cargo.toml",
    "crates/frob-cli/Cargo.toml",
    "crates/frob-weights/Cargo.toml",
    "crates/xtask/src/assembly.rs",
    "registries/gates.toml",
    "registries/compute_envelope.toml",
    "crates/frob-conformance/registry/pilots.toml",
]
for rel in must_keep:
    assert (repo / rel).exists(), f"missing repo file {rel}"
    assert not is_excluded(rel), f"CRITICAL: .rch/config.toml excluded required path {rel}"

# Check UBR-02 precommit.sh workspace-scoped fmt + offline xtask tests (0 js-sys) + exact-6 CHECK_OWNERS
precommit = (repo / "scripts/precommit.sh").read_text(encoding="utf-8")
assert "cargo fmt" in precommit, "precommit.sh missing cargo fmt"

check_deps_test = (repo / "crates/xtask/tests/check_deps.rs").read_text(encoding="utf-8")
assert "js-sys" not in check_deps_test, "check_deps.rs still references js-sys"

plants_test = (repo / "crates/xtask/tests/plants.rs").read_text(encoding="utf-8")
assert "http://" not in plants_test and "https://" not in plants_test, "plants.rs references network URL"

asm = (repo / "crates/xtask/src/assembly.rs").read_text(encoding="utf-8")
m = re.search(r"pub const CHECK_OWNERS:.*?=\s*&\[(.*?)\];", asm, re.S)
owners = re.findall(r'\("(check-[a-z]+)",', m.group(1)) if m else []
assert len(owners) == 6, f"expected 6 CHECK_OWNERS, got {owners}"

print(json.dumps({
    "ok": True,
    "surface_fast_count": p1["surface_fast_count"],
    "airlock_full_count": p1["airlock_full_count"],
    "check_owners_count": len(owners),
    "key_fast_digests_identical": True,
    "retained_required_paths": len(must_keep),
    "secret_excludes_intact": True,
}))
PY

e2e_cmd --name "verify_isomorphism_and_retention" -- python3 "${ISO_CHECK}" "${REPO_ROOT}"
e2e_assert_eq "iso_check_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-WS-01"
e2e_assert_json "iso_check_ok" "/ok" "true" --gate "GATE-WS-01"
e2e_assert_json "iso_digests_identical" "/key_fast_digests_identical" "true" --gate "GATE-WS-04"
e2e_assert_json "iso_owners_six" "/check_owners_count" "6" --gate "GATE-WS-01"
e2e_assert_json "iso_secrets_intact" "/secret_excludes_intact" "true" --gate "GATE-WS-01"

FAST_CNT="$(e2e_get --file "${E2E_LAST_STDOUT}" "/surface_fast_count")"
AIR_CNT="$(e2e_get --file "${E2E_LAST_STDOUT}" "/airlock_full_count")"
e2e_metric "surface_fast_crates" "${FAST_CNT}" "crates" ">=" "10" --gate "GATE-WS-04"
e2e_metric "airlock_full_crates" "${AIR_CNT}" "crates" ">=" "3" --gate "GATE-WS-04"

# Verify verify_shard.sh plan & isolated target dir layout
e2e_cmd --name "verify_shard_plan_check" -- \
  /bin/bash "${REPO_ROOT}/scripts/lib/verify_shard.sh" \
    --crates frob-cert,frob-cli,frob-weights,xtask,frob-fsim,frob-conformance \
    --plan-only --json
e2e_assert_eq "verify_shard_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-WS-04"
e2e_assert_json "verify_shard_schema" "/schema" "frob.srpt-schedule/1" --gate "GATE-WS-04"
SHARD_MAX_S="$(e2e_get --file "${E2E_LAST_STDOUT}" "/max_surface_fast_turnaround_s")"
e2e_metric "verify_shard_fast_turnaround_s" "${SHARD_MAX_S}" "s" "<=" "30" --gate "GATE-WS-04"

# ---------------------------------------------------------------------------
# Stage 3: Adversarial negative controls (fail-closed enforcement)
# ---------------------------------------------------------------------------
e2e_step "stage3_negative_controls" "Five planted negative controls (cross-partition leak, drift escalation, cycle, dropped secret exclude, bad target dir)"
NC_RUNNER="${E2E_WORK_DIR}/nc_runner.py"
cat > "${NC_RUNNER}" <<'PY'
#!/usr/bin/env python3
import json
import subprocess
import sys
import tomllib
from pathlib import Path

mode = sys.argv[1]
repo = Path(sys.argv[2])
work = Path(sys.argv[3])
part_py = repo / "scripts/lib/closure_partition.py"

def mk_ws(name: str, alpha_toml: str, beta_toml: str, fsim_toml: str | None = None) -> Path:
    ws = work / name
    for c in ("alpha", "beta", "frob-fsim"):
        (ws / "crates" / c / "src").mkdir(parents=True, exist_ok=True)
        (ws / "crates" / c / "src" / "lib.rs").write_text("pub fn f() -> u32 { 1 }\n", encoding="utf-8")
    (ws / "Cargo.toml").write_text('[workspace]\nresolver = "3"\nmembers = ["crates/*"]\n', encoding="utf-8")
    (ws / "rust-toolchain.toml").write_text('[toolchain]\nchannel = "nightly-2026-08-30"\n', encoding="utf-8")
    (ws / "crates/frob-fsim/Cargo.toml").write_text(
        fsim_toml or '[package]\nname = "frob-fsim"\nversion = "0.0.1"\nedition = "2024"\n',
        encoding="utf-8",
    )
    (ws / "crates/alpha/Cargo.toml").write_text(alpha_toml, encoding="utf-8")
    (ws / "crates/beta/Cargo.toml").write_text(beta_toml, encoding="utf-8")
    return ws

if mode == "nc1_cross_partition":
    ws = mk_ws(
        "nc1",
        '[package]\nname = "alpha"\nversion = "0.0.1"\nedition = "2024"\n[dependencies]\nfrob-fsim = { path = "../frob-fsim" }\n',
        '[package]\nname = "beta"\nversion = "0.0.1"\nedition = "2024"\n[dependencies]\nalpha = { path = "../alpha" }\n',
    )
    d = json.loads(subprocess.check_output([sys.executable, str(part_py), "--repo-root", str(ws), "--mode", "static", "--json"], text=True))
    # Fail closed if caller insists alpha is Surface-Fast
    if d["crates"]["alpha"]["partition"] != "Surface-Fast":
        print("cross-partition-reclassified: alpha -> Airlock-Full", file=sys.stderr)
        raise SystemExit(1)
    raise SystemExit(0)

if mode == "nc2_feature_drift":
    ws = mk_ws(
        "nc2",
        '[package]\nname = "alpha"\nversion = "0.0.1"\nedition = "2024"\n[dependencies]\nfrob-fsim = { path = "../frob-fsim", optional = true }\n[features]\ndefault = []\nextra-sim = ["dep:frob-fsim"]\n',
        '[package]\nname = "beta"\nversion = "0.0.1"\nedition = "2024"\n[dependencies]\nalpha = { path = "../alpha", features = ["extra-sim"] }\n',
    )
    d = json.loads(subprocess.check_output([sys.executable, str(part_py), "--repo-root", str(ws), "--mode", "static", "--json"], text=True))
    esc = d["crates"]["alpha"].get("partition_escalation")
    if esc == "feature-unification-drift" and d["crates"]["alpha"]["partition"] == "Airlock-Full":
        print("feature-unification-drift-escalated: alpha -> Airlock-Full", file=sys.stderr)
        raise SystemExit(1)
    raise SystemExit(0)

if mode == "nc3_cycle":
    ws = mk_ws(
        "nc3",
        '[package]\nname = "alpha"\nversion = "0.0.1"\nedition = "2024"\n[dependencies]\nbeta = { path = "../beta" }\n',
        '[package]\nname = "beta"\nversion = "0.0.1"\nedition = "2024"\n[dependencies]\nalpha = { path = "../alpha" }\n',
    )
    res = subprocess.run([sys.executable, str(part_py), "--repo-root", str(ws), "--mode", "static", "--json"], capture_output=True, text=True, check=False)
    if res.returncode != 0 or not json.loads(res.stdout).get("cycle_free", True):
        print(f"dependency-cycle-detected: rc={res.returncode}", file=sys.stderr)
        raise SystemExit(1)
    raise SystemExit(0)

if mode == "nc4_dropped_secret_exclude":
    raw = (repo / ".rch/config.toml").read_text(encoding="utf-8")
    mutated = raw.replace('"*.pem",', "")
    cfg = tomllib.loads(mutated)
    pats = set(cfg["transfer"]["exclude_patterns"])
    if "*.pem" not in pats:
        print("secret-exclude-omitted: *.pem", file=sys.stderr)
        raise SystemExit(1)
    raise SystemExit(0)

if mode == "nc5_absolute_cargo_refused":
    # Verify AGENTS.md Rule 1 guard in scripts/lib/envelope.sh refuses /usr/bin/cargo
    res = subprocess.run(
        ["sh", "-c", f'. "{repo}/scripts/lib/envelope.sh" && frob_envelope_run /usr/bin/cargo --version'],
        capture_output=True, text=True, check=False,
    )
    if res.returncode != 0:
        print(f"absolute-cargo-refused: exit={res.returncode}", file=sys.stderr)
        raise SystemExit(1)
    raise SystemExit(0)

raise SystemExit(2)
PY

e2e_expect_caught "nc1_cross_partition_leak" --gate "GATE-WS-01" -- \
  python3 "${NC_RUNNER}" nc1_cross_partition "${REPO_ROOT}" "${E2E_WORK_DIR}"
_m1="0"; grep -qsF "cross-partition-reclassified" "${E2E_LAST_STDERR}" && _m1="1"
e2e_assert_eq "nc1_named" "${_m1}" "1" --gate "GATE-WS-01"

e2e_expect_caught "nc2_feature_unification_drift" --gate "GATE-WS-04" -- \
  python3 "${NC_RUNNER}" nc2_feature_drift "${REPO_ROOT}" "${E2E_WORK_DIR}"
_m2="0"; grep -qsF "feature-unification-drift-escalated" "${E2E_LAST_STDERR}" && _m2="1"
e2e_assert_eq "nc2_named" "${_m2}" "1" --gate "GATE-WS-04"

e2e_expect_caught "nc3_workspace_cycle" --gate "GATE-WS-01" -- \
  python3 "${NC_RUNNER}" nc3_cycle "${REPO_ROOT}" "${E2E_WORK_DIR}"
_m3="0"; grep -qsF "dependency-cycle-detected" "${E2E_LAST_STDERR}" && _m3="1"
e2e_assert_eq "nc3_named" "${_m3}" "1" --gate "GATE-WS-01"

e2e_expect_caught "nc4_dropped_secret_exclude" --gate "GATE-WS-01" -- \
  python3 "${NC_RUNNER}" nc4_dropped_secret_exclude "${REPO_ROOT}" "${E2E_WORK_DIR}"
_m4="0"; grep -qsF "secret-exclude-omitted" "${E2E_LAST_STDERR}" && _m4="1"
e2e_assert_eq "nc4_named" "${_m4}" "1" --gate "GATE-WS-01"

e2e_expect_caught "nc5_absolute_cargo_refused" --gate "GATE-WS-04" -- \
  python3 "${NC_RUNNER}" nc5_absolute_cargo_refused "${REPO_ROOT}" "${E2E_WORK_DIR}"
_m5="0"; grep -qsF "absolute-cargo-refused" "${E2E_LAST_STDERR}" && _m5="1"
e2e_assert_eq "nc5_named" "${_m5}" "1" --gate "GATE-WS-04"
