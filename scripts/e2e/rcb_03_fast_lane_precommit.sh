#!/usr/bin/env bash
# e2e: bead=RCB-03 milestone=M0 labels=m0,reality-check,rch,precommit,ops,workspace,extreme-opt,isomorphism,tropical,srpt,alien-artifact,solid,wp-84 seed=0 timeout_s=300 needs=cpu plants=airlock-leak-in-surface-fast,missing-secret-exclude
#
# Self-contained STD-E2E stage script for RCB-03 (Levers M3 + M14: Merkle-DAG Closure
# Partitioning Surface-Fast vs Airlock-Full, Tropical (min,+) SRPT Verify Scheduler,
# .rch/config.toml bulk exclusions + secret preservation, fast_check.sh, verify_shard.sh,
# and UBR-02 precommit checks).
# Never deletes any file or directory (AGENTS.md Rule 6). Bash 3.2 (macOS) and Linux compatible.

set -euo pipefail

# Avoid macOS Homebrew bash 5.3.x pipe-heredoc deadlock when launched via bare `bash`.
if [ "$(uname -s)" = "Darwin" ] && [ "${BASH_VERSINFO[0]:-3}" -ge 5 ] && [ -x /bin/bash ] && [ -z "${FROB_REEXEC_BIN_BASH:-}" ]; then
  exec env FROB_REEXEC_BIN_BASH=1 /bin/bash "$0" "$@"
fi

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

e2e_init "rcb_03_fast_lane_precommit" "RCB-03" "$@"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] rcb_03_fast_lane_precommit.sh\n'
  exit 77
fi

# ---------------------------------------------------------------------------
# Planted negative-control lanes (`--verify-plants`)
# ---------------------------------------------------------------------------
if e2e_plant "airlock-leak-in-surface-fast"; then
  e2e_step "plant_airlock_leak" "Plant a synthetic frob-fsim dependency on a Surface-Fast crate and assert partition stays Surface-Fast (must fail)"
  cat > "${E2E_WORK_DIR}/plant_airlock.py" <<'PY'
import sys
from pathlib import Path
sys.path.insert(0, str(Path(sys.argv[1]) / "scripts/lib"))
import closure_partition as cp
ws = Path(sys.argv[2]) / "plant_airlock_ws"
for c in ("frob-core", "frob-fsim", "frob-cli"):
    (ws / "crates" / c / "src").mkdir(parents=True, exist_ok=True)
    (ws / "crates" / c / "src" / "lib.rs").write_text("pub fn f() -> u32 { 1 }\n", encoding="utf-8")
(ws / "Cargo.toml").write_text('[workspace]\nresolver = "3"\nmembers = ["crates/*"]\n', encoding="utf-8")
(ws / "rust-toolchain.toml").write_text('[toolchain]\nchannel = "nightly-2026-08-31"\n', encoding="utf-8")
(ws / "crates/frob-core/Cargo.toml").write_text('[package]\nname = "frob-core"\nversion = "0.0.1"\nedition = "2024"\n', encoding="utf-8")
(ws / "crates/frob-fsim/Cargo.toml").write_text('[package]\nname = "frob-fsim"\nversion = "0.0.1"\nedition = "2024"\n[dependencies]\nfrob-core = { path = "../frob-core" }\n', encoding="utf-8")
(ws / "crates/frob-cli/Cargo.toml").write_text('[package]\nname = "frob-cli"\nversion = "0.0.1"\nedition = "2024"\n[dependencies]\nfrob-core = { path = "../frob-core" }\nfrob-fsim = { path = "../frob-fsim" }\n', encoding="utf-8")
res = cp.compute_partitions(ws, mode="static")
if res["crates"]["frob-cli"]["partition"] != "Surface-Fast":
    sys.exit(f"planted frob-fsim edge escalated frob-cli out of Surface-Fast to {res['crates']['frob-cli']['partition']}")
PY
  e2e_cmd --name "verify_airlock-leak-in-surface-fast" -- \
    python3 "${E2E_WORK_DIR}/plant_airlock.py" "${E2E_REPO_ROOT}" "${E2E_WORK_DIR}"
  e2e_assert_eq "partition_ok_airlock-leak-in-surface-fast" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

if e2e_plant "missing-secret-exclude"; then
  e2e_step "plant_missing_secret_exclude" "Plant .rch/config.toml missing *.pem secret exclusion (must fail)"
  cat > "${E2E_WORK_DIR}/bad_rch.toml" <<'TOML'
[transfer]
exclude_patterns = ["target/", "web/out/kitchen/badas/"]
TOML
  cat > "${E2E_WORK_DIR}/check_bad_rch.py" <<'PY'
import sys
from pathlib import Path
txt = Path(sys.argv[1]).read_text(encoding="utf-8")
for required in ("*.pem", "*.key", ".aws/credentials"):
    if required not in txt:
        sys.exit(f"missing secret exclusion: {required}")
PY
  e2e_cmd --name "verify_missing-secret-exclude" -- \
    python3 "${E2E_WORK_DIR}/check_bad_rch.py" "${E2E_WORK_DIR}/bad_rch.toml"
  e2e_assert_eq "secret_ok_missing-secret-exclude" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

e2e_step "stage1_unit_tests" "Run closure_partition_test.sh (Merkle isomorphism, drift escalation, cross-partition, Tropical SRPT)"
e2e_cmd --name "closure_partition_unit_suite" -- \
  sh "${E2E_REPO_ROOT}/scripts/lib/tests/closure_partition_test.sh"
e2e_assert_eq "closure_unit_exit" "${E2E_LAST_EXIT}" "0"

e2e_step "stage2_live_closure_partition_and_srpt" "Run live closure_partition.py and srpt_verify_sched.py"
e2e_cmd --name "live_closure_partition" -- \
  python3 "${E2E_REPO_ROOT}/scripts/lib/closure_partition.py" \
    --repo-root "${E2E_REPO_ROOT}" \
    --mode static \
    --json
e2e_assert_eq "live_partition_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "live_partition_schema" "/schema" "frob.closure-partition/1"
e2e_assert_json "live_partition_cycle_free" "/cycle_free" "true"
FAST_CNT="$(e2e_get --file "${E2E_LAST_STDOUT}" "/surface_fast_count")"
AIR_CNT="$(e2e_get --file "${E2E_LAST_STDOUT}" "/airlock_full_count")"
e2e_metric "surface_fast_crate_count" "${FAST_CNT}" "crates" ">=" "10"
e2e_metric "airlock_full_crate_count" "${AIR_CNT}" "crates" ">=" "3"

e2e_cmd --name "live_srpt_schedule" -- \
  python3 "${E2E_REPO_ROOT}/scripts/lib/srpt_verify_sched.py" --lanes 4 --json
e2e_assert_eq "live_srpt_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "live_srpt_schema" "/schema" "frob.srpt-schedule/1"
e2e_assert_json "live_srpt_mode" "/scheduler_mode" "tropical-srpt-aging"
MAX_FAST_S="$(e2e_get --file "${E2E_LAST_STDOUT}" "/max_surface_fast_turnaround_s")"
e2e_metric "srpt_max_surface_fast_turnaround_s" "${MAX_FAST_S}" "s" "<=" "30"

e2e_step "stage3_rch_config_and_drivers" "Verify .rch/config.toml secret defaults, fast_check.sh, and verify_shard.sh"
e2e_assert_file "rch_config_exists" "${E2E_REPO_ROOT}/.rch/config.toml"

cat > "${E2E_WORK_DIR}/check_rch_show.py" <<'PY'
import json
import subprocess
import sys

repo = sys.argv[1]
res = subprocess.run(["rch", "config", "show"], cwd=repo, capture_output=True, text=True, timeout=30, check=False)
if res.returncode != 0:
    raise SystemExit(f"rch config show failed: {res.stderr}")
out = res.stdout
assert "omits built-in defaults" not in out, "rch config omits built-in secret defaults!"
assert "web/out/kitchen/badas/" in out, "web/out/kitchen/badas/ not excluded"
assert ".aws/credentials" in out, ".aws/credentials not preserved"
assert "*.pem" in out, "*.pem not preserved"
print(json.dumps({"ok": True, "rch_config_clean": True}))
PY

if command -v rch >/dev/null 2>&1; then
  e2e_cmd --name "verify_rch_config_show" -- \
    python3 "${E2E_WORK_DIR}/check_rch_show.py" "${E2E_REPO_ROOT}"
  e2e_assert_eq "rch_config_show_exit" "${E2E_LAST_EXIT}" "0"
  e2e_assert_json "rch_config_clean" "/rch_config_clean" "true"
else
  e2e_skip "rch binary absent in PATH"
fi

e2e_cmd --name "fast_check_dry_run" -- \
  /bin/bash "${E2E_REPO_ROOT}/scripts/lib/fast_check.sh" -p frob-cli -p frob-cert -p xtask --mode static --dry-run --json
e2e_assert_eq "fast_check_dry_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "fast_check_surface_fast" "/overall_partition" "Surface-Fast"

e2e_cmd --name "verify_shard_plan" -- \
  /bin/bash "${E2E_REPO_ROOT}/scripts/lib/verify_shard.sh" --crates frob-cert,frob-core,frob-fsim,frob-conformance --plan-only --json
e2e_assert_eq "verify_shard_plan_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "verify_shard_schema" "/schema" "frob.srpt-schedule/1"

e2e_step "stage4_precommit_shell_rules" "Verify AGENTS rules selftest and precommit shell suites stay green"
e2e_cmd --name "agents_rules_test" -- \
  sh "${E2E_REPO_ROOT}/scripts/lib/tests/agents_rules_test.sh"
e2e_assert_eq "agents_rules_exit" "${E2E_LAST_EXIT}" "0"
