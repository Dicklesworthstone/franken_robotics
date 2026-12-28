#!/usr/bin/env bash
# Sharded Central Verifier with Tropical (min,+) SRPT Scheduling (RCB-03, Levers M3 + M14).
#
# Partitions candidate crates into Surface-Fast vs Airlock-Full (`closure_partition.py`),
# orders verification shards with Homa-style SRPT + anti-starvation aging (`srpt_verify_sched.py`),
# allocates isolated `${RCH_TARGET_BASE}/verify-<lane>` target directories (Rule 2), runs disk
# preflight (Rule 3), invokes plain `cargo` via `rch` shim (Rule 1) inside E0 envelope (Rule 4),
# and retries transient `queue_timeout` failures with bounded jitter.
# Never deletes any file or directory (Rule 6). Bash 3.2 compatible.

set -euo pipefail

# Avoid macOS Homebrew bash 5.3.x pipe-heredoc deadlock when launched via bare `bash`.
if [ "$(uname -s)" = "Darwin" ] && [ "${BASH_VERSINFO[0]:-3}" -ge 5 ] && [ -x /bin/bash ] && [ -z "${FROB_REEXEC_BIN_BASH:-}" ]; then
  exec env FROB_REEXEC_BIN_BASH=1 /bin/bash "$0" "$@"
fi

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../.." && pwd -P)"
FROB_REPO_ROOT="${REPO_ROOT}"
export FROB_REPO_ROOT

# shellcheck source=scripts/lib/envelope.sh
source "${SCRIPT_DIR}/envelope.sh"

LANES="4"
CRATES_CSV=""
CRATES_GIVEN="0"
PLAN_ONLY="0"
JSON_OUT="0"
MAX_RETRIES="2"

usage() {
  cat <<'EOF'
Usage: scripts/lib/verify_shard.sh [--lanes N] [--crates c1,c2,...]
                                   [--max-retries N] [--plan-only] [--json]
EOF
}

while [ "$#" -gt 0 ]; do
  case "$1" in
    --lanes)
      [ "$#" -ge 2 ] || { usage >&2; exit 2; }
      LANES="$2"
      shift 2
      ;;
    --crates)
      [ "$#" -ge 2 ] || { usage >&2; exit 2; }
      CRATES_CSV="$2"
      CRATES_GIVEN="1"
      shift 2
      ;;
    --max-retries)
      [ "$#" -ge 2 ] || { usage >&2; exit 2; }
      MAX_RETRIES="$2"
      shift 2
      ;;
    --plan-only)
      PLAN_ONLY="1"
      shift
      ;;
    --json)
      JSON_OUT="1"
      shift
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      printf 'verify_shard.sh: unknown option: %s\n' "$1" >&2
      usage >&2
      exit 2
      ;;
  esac
done

case "${LANES}" in
  ''|0*|*[!0-9]*)
    printf 'verify_shard.sh: --lanes must be a positive integer, got: %s\n' "${LANES}" >&2
    exit 2
    ;;
esac
case "${MAX_RETRIES}" in
  ''|0[0-9]*|*[!0-9]*)
    printf 'verify_shard.sh: --max-retries must be a non-negative integer, got: %s\n' "${MAX_RETRIES}" >&2
    exit 2
    ;;
esac

SCRATCH_DIR="$(frob_scratch_dir "verify-shard-$$-$(date -u +%s)")"
mkdir -p "${SCRATCH_DIR}"
JOBS_JSON="${SCRATCH_DIR}/jobs.json"
PLAN_JSON="${SCRATCH_DIR}/plan.json"

python3 - "${REPO_ROOT}" "${SCRIPT_DIR}" "${CRATES_CSV}" "${CRATES_GIVEN}" "${JOBS_JSON}" <<'PY'
import json
import sys
from pathlib import Path

repo_root = Path(sys.argv[1])
lib_dir = Path(sys.argv[2])
crates_csv = sys.argv[3]
crates_given = sys.argv[4] == "1"
out_path = Path(sys.argv[5])

sys.path.insert(0, str(lib_dir))
from closure_partition import compute_partitions  # noqa: E402

part = compute_partitions(repo_root, mode="auto")
crates_map = part["crates"]
if crates_given:
    selected = [c.strip() for c in crates_csv.split(",") if c.strip()]
    if not selected:
        sys.stderr.write(f"verify_shard.sh: --crates specified no valid crate names: {crates_csv!r}\n")
        sys.exit(2)
else:
    selected = sorted(crates_map.keys())

jobs = []
for idx, c in enumerate(selected, 1):
    info = crates_map.get(c)
    if info is None:
        raise SystemExit(f"verify_shard.sh: unknown workspace crate: {c}")
    p = info["partition"]
    jobs.append(
        {
            "job_id": f"shard-{idx:02d}-{c}",
            "crate": c,
            "partition": p,
            "sync_s": 8.0 if p == "Surface-Fast" else 148.0,
            "compile_s": 5.0 if p == "Surface-Fast" else 45.0,
            "test_s": 2.0 if p == "Surface-Fast" else 60.0,
            "arrival_s": 0.0,
        }
    )

out_path.write_text(json.dumps({"jobs": jobs}, indent=2), encoding="utf-8")
PY

python3 "${SCRIPT_DIR}/srpt_verify_sched.py" \
  --jobs-json "${JOBS_JSON}" \
  --lanes "${LANES}" \
  --json > "${PLAN_JSON}"

if [ "${PLAN_ONLY}" = "1" ]; then
  if [ "${JSON_OUT}" = "1" ]; then
    cat "${PLAN_JSON}"
  else
    python3 - "${PLAN_JSON}" <<'PY'
import json, sys
with open(sys.argv[1], encoding="utf-8") as fh:
    d = json.load(fh)
print(
    f"Sharded Verify Plan ({d['scheduler_mode']}, lanes={d['num_lanes']}, "
    f"jobs={d['job_count']}, makespan={d['makespan_s']}s, "
    f"max_fast_turnaround={d['max_surface_fast_turnaround_s']}s)"
)
for row in d["schedule"]:
    print(
        f"  #{row['dispatch_order']:02d} lane={row['lane']} {row['crate']:20s} "
        f"[{row['partition']:12s}] target=verify-lane-{row['lane']}"
    )
PY
  fi
  exit 0
fi

# Execute scheduled shards with isolated target dirs + disk preflight + bounded retry on queue_timeout.
ORDER_LIST="${SCRATCH_DIR}/order.tsv"
python3 - "${PLAN_JSON}" > "${ORDER_LIST}" <<'PY'
import json, sys
with open(sys.argv[1], encoding="utf-8") as fh:
    d = json.load(fh)
for r in d["schedule"]:
    print(f"{r['lane']}\t{r['crate']}\t{r['partition']}")
PY

FAILED=0
while IFS="$(printf '\t')" read -r lane crate partition; do
  [ -n "${crate}" ] || continue
  target_dir="$(frob_target_dir "verify-lane-${lane}")"
  mkdir -p "${target_dir}"
  frob_disk_preflight "${target_dir}" "2"

  attempt=0
  rc=1
  while [ "${attempt}" -le "${MAX_RETRIES}" ]; do
    attempt=$((attempt + 1))
    log_file="${SCRATCH_DIR}/run_${crate}_a${attempt}.log"
    rc=0
    frob_envelope_run --class E0 -- \
      env "CARGO_TARGET_DIR=${target_dir}" \
      cargo test -p "${crate}" --no-fail-fast > "${log_file}" 2>&1 || rc=$?
    if [ "${rc}" -eq 0 ]; then
      break
    fi
    if grep -q "queue_timeout" "${log_file}" 2>/dev/null && [ "${attempt}" -le "${MAX_RETRIES}" ]; then
      sleep $((attempt * 2))
      continue
    fi
    break
  done
  if [ "${rc}" -ne 0 ]; then
    printf 'verify_shard: FAILED lane=%s crate=%s partition=%s exit=%s\n' "${lane}" "${crate}" "${partition}" "${rc}" >&2
    FAILED=$((FAILED + 1))
  else
    printf 'verify_shard: PASS lane=%s crate=%s partition=%s\n' "${lane}" "${crate}" "${partition}"
  fi
done < "${ORDER_LIST}"

if [ "${FAILED}" -ne 0 ]; then
  exit 1
fi
exit 0
