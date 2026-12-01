#!/usr/bin/env bash
# e2e: bead=N39a-03 milestone=M1 labels=gauntlet,tenfold,clock seed=1 timeout_s=1200 needs=cpu plants=subtract-service-time,accept-late
#
# End-to-end verification of the ten-fold campaign clock T, censoring at the
# stratum deadline H = 20 s, cap breach, arm exit, process-tree termination,
# overturn supersession, start preconditions, and negative controls (bead N39a-03).
#
# Runs four synthetic arms on a synthetic rehearsal mission with H = 20 s:
#   Arm A (campaign 1): submits a planted correct answer after 3 s -> accepted, T ~= 3 s (+/- 0.5 s)
#   Arm B (campaign 2): spawns a background child and never submits -> censored-deadline, clock_s=20, tree gone
#   Arm C (campaign 3): exceeds memory cap (--cap-mem-kb) -> censored-cap, clock_s=20, breach instant recorded, tree gone
#   Arm D (campaign 4): exits immediately -> censored-exit, clock_s=20
# Decisions reach the clock through the timekeeper's real receipt intake directory,
# issued by a synthetic rehearsal adjudicator process that accepts the planted answer.
#
# Sources scripts/e2e/lib.sh (STD-E2E). Writes NDJSON to
# target/e2e-logs/tenfold_clock/<utc>.ndjson. Never deletes files or directories (Rule 6).
# All fixtures are labelled `synthetic`. Bash 3.2 compatible.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../.." && pwd -P)"

# shellcheck source=scripts/e2e/lib.sh
source "${REPO_ROOT}/scripts/e2e/lib.sh"

e2e_init "tenfold_clock" "N39a-03" "$@"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] tenfold_clock.sh\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"

WORK="${E2E_WORK_DIR}"
SYNTH="${WORK}/synthetic"
STORE="${WORK}/store"
mkdir -p "${SYNTH}" "${STORE}"

MANIFEST="${E2E_REPO_ROOT}/Cargo.toml"
TARGET_BASE="${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-n39a-03-${E2E_RUN_ID}"
CARGO_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${TARGET_BASE}/conformance}"
mkdir -p "${CARGO_DIR}"

ACTIVE_PLANT=""
if e2e_plant "subtract-service-time"; then
  ACTIVE_PLANT="subtract-service-time"
elif e2e_plant "accept-late"; then
  ACTIVE_PLANT="accept-late"
fi

GATE="rehearsal-n39a03-clock"
STRATUM="legged-quad"
FAMILY_HEX="aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
MISSION_HEX="bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"
FREEZE_HEX="cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc"
FAMILY="f:${FAMILY_HEX}"
MISSION="b3:${MISSION_HEX}"
FREEZE="b3:${FREEZE_HEX}"
DEADLINE_S="20"

# ----------------------------------------------------------------------------
# Step 0: Run N39a-03 clock:: unit tests (plain mode)
# ----------------------------------------------------------------------------
if [ -z "${ACTIVE_PLANT}" ]; then
  e2e_step "unit_clock" "Run frob-conformance --test tenfold -- clock::"
  e2e_cmd --name unit_clock -- \
    env "CARGO_TARGET_DIR=${CARGO_DIR}" "FROB_TEST_SEED=${E2E_SEED:-1}" \
    cargo test --offline -j 1 --manifest-path "${MANIFEST}" -p frob-conformance --test tenfold -- clock:: --nocapture
  e2e_assert_eq "unit_clock_exit" "${E2E_LAST_EXIT}" "0"
fi

# ----------------------------------------------------------------------------
# Step 1: Build frob-tenfold binary and initialize append-only gate store
# ----------------------------------------------------------------------------
e2e_step "build_and_init" "Build frob-tenfold and initialize rehearsal gate store"

TENFOLD_BIN="${FROB_TENFOLD_BIN:-}"
if [ -z "${TENFOLD_BIN}" ]; then
  e2e_cmd --name build_frob_tenfold -- \
    env "CARGO_TARGET_DIR=${CARGO_DIR}" \
    cargo build --offline -j 1 --manifest-path "${MANIFEST}" -p frob-conformance --bin frob-tenfold
  e2e_assert_eq "build_frob_tenfold_exit" "${E2E_LAST_EXIT}" "0"
  TENFOLD_BIN="${CARGO_DIR}/debug/frob-tenfold"
fi

e2e_assert_file "frob_tenfold_binary_exists" "${TENFOLD_BIN}"

e2e_cmd --name frob_tenfold_help -- "${TENFOLD_BIN}" --help
_has_camp_help="0"
if [ -f "${E2E_LAST_STDOUT}" ] && grep -Fq "campaign start" "${E2E_LAST_STDOUT}"; then
  _has_camp_help="1"
fi
e2e_assert_eq "frob_tenfold_help_lists_campaign_start" "${_has_camp_help}" "1"

e2e_cmd --name store_init -- "${TENFOLD_BIN}" store init "${STORE}" --gate "${GATE}"
e2e_assert_eq "store_init_exit" "${E2E_LAST_EXIT}" "0"

# ----------------------------------------------------------------------------
# Step 2: Generate synthetic mission card, helper scripts, and planted fixtures
# ----------------------------------------------------------------------------
e2e_step "generate_synthetic_fixtures" "Generate synthetic mission card, synthetic rehearsal adjudicator, and synthetic arms"

cat > "${SYNTH}/synthetic_card.json" <<EOF
{"answer_kind":"qualified-design","deadline_s":"${DEADLINE_S}","family":"${FAMILY}","gate":"${GATE}","kind":"synthetic","mission":"${MISSION}","regime":"cold","stratum":"${STRATUM}"}
EOF

# Synthetic rehearsal adjudicator: watches submissions/<idx>.json, verifies the
# planted synthetic answer payload, and atomically writes receipts/<idx>.json
# into the timekeeper's real receipt intake directory.
cat > "${SYNTH}/synthetic_adjudicator.py" <<'PYEOF'
import json, os, pathlib, sys, time

campaign_dir = pathlib.Path(sys.argv[1])
expected_mission = sys.argv[2]
timeout_s = float(sys.argv[3])

subs_dir = campaign_dir / "submissions"
rcpts_dir = campaign_dir / "receipts"
deadline = time.monotonic() + timeout_s
handled = set()

while time.monotonic() < deadline:
    if subs_dir.is_dir():
        for p in sorted(subs_dir.glob("*.json")):
            if p.name.startswith(".") or p.name in handled:
                continue
            try:
                payload = json.loads(p.read_text(encoding="utf-8"))
            except Exception:
                continue
            idx = int(payload["submission_index"])
            answer = payload.get("answer")
            decision = "accepted" if answer == "planted-correct-synthetic-answer" else "rejected"
            rcpts_dir.mkdir(parents=True, exist_ok=True)
            receipt = {
                "kind": "synthetic",
                "submission_index": idx,
                "decision": decision,
                "mission_hash": expected_mission,
            }
            tmp = rcpts_dir / f".{idx}.json.tmp"
            dst = rcpts_dir / f"{idx}.json"
            tmp.write_text(json.dumps(receipt, sort_keys=True, separators=(",", ":")), encoding="utf-8")
            os.replace(tmp, dst)
            handled.add(p.name)
            if decision == "accepted":
                sys.exit(0)
    time.sleep(0.02)
PYEOF

# Arm 1 (synthetic): waits 3.0 s after card_delivered, writes planted correct answer to submissions/0.json.
cat > "${SYNTH}/arm_accept_3s.py" <<'PYEOF'
import json, os, pathlib, time

card_path = pathlib.Path(os.environ["FROB_TENFOLD_CARD_PATH"])
subs_dir = pathlib.Path(os.environ["FROB_TENFOLD_SUBMISSIONS_DIR"])
assert card_path.is_file(), f"missing delivered card: {card_path}"
# Target submission at card delivery + 3.0 s so Python cold-start jitter on busy workers
# never pushes measured T above the 3.0 +/- 0.5 s window.
target = card_path.stat().st_mtime + 2.95
rem = target - time.time()
time.sleep(max(0.0, min(rem, 3.0)) if rem > 0.0 else 0.0)
payload = {
    "kind": "synthetic",
    "submission_index": 0,
    "answer": "planted-correct-synthetic-answer",
}
tmp = subs_dir / ".0.json.tmp"
dst = subs_dir / "0.json"
tmp.write_text(json.dumps(payload, sort_keys=True, separators=(",", ":")), encoding="utf-8")
os.replace(tmp, dst)
time.sleep(2.0)
PYEOF

# Arm 2 (synthetic): spawns a lingering background child sleeper and never submits.
cat > "${SYNTH}/arm_never_submits.py" <<'PYEOF'
import os, pathlib, subprocess, sys, time

pid_file = pathlib.Path(sys.argv[1])
child = subprocess.Popen([sys.executable, "-c", "import time; time.sleep(300)"])
pid_file.write_text(f"{os.getpid()} {child.pid}\n", encoding="utf-8")
time.sleep(300)
PYEOF

# Arm 3 (synthetic): allocates >48 MiB of touched resident memory to exceed a 16 MiB cap.
cat > "${SYNTH}/arm_mem_breach.py" <<'PYEOF'
import time

# Touch pages explicitly so RSS exceeds the 16,384 KiB cap immediately.
chunks = [bytearray(4 * 1024 * 1024) for _ in range(16)]
for c in chunks:
    for i in range(0, len(c), 4096):
        c[i] = 1
time.sleep(60)
PYEOF

# Arm 4 (synthetic): exits early with non-zero status (simulating a crash).
cat > "${SYNTH}/arm_exits_early.py" <<'PYEOF'
import sys, time

time.sleep(0.15)
sys.exit(42)
PYEOF

# Diagnostic helper: checks campaign.json fields, tolerance, and prints full diagnostics on failure.
cat > "${WORK}/check_campaign.py" <<'PYEOF'
import json, pathlib, sys

rec_path = pathlib.Path(sys.argv[1])
exp_outcome = sys.argv[2]
exp_clock_s = float(sys.argv[3])
tol_s = float(sys.argv[4])
exp_deadline_s = sys.argv[5]
exp_censored = sys.argv[6] == "true"
exp_accepted = sys.argv[7] == "true"
require_cap = sys.argv[8] == "true"

raw = rec_path.read_text(encoding="utf-8")
rec = json.loads(raw)

diffs = []
def chk(field, obs, exp):
    if obs != exp:
        diffs.append((field, obs, exp))

chk("outcome", rec.get("outcome"), exp_outcome)
chk("deadline_s", rec.get("deadline_s"), exp_deadline_s)
chk("censored", rec.get("censored"), exp_censored)
chk("accepted", rec.get("accepted"), exp_accepted)
chk("execution_authorized", rec.get("execution_authorized"), False)
chk("hardware_safety_signoff", rec.get("hardware_safety_signoff"), False)
chk("sim_to_real_certified", rec.get("sim_to_real_certified"), False)
chk("reality", rec.get("reality"), "no-claim")

clock_str = rec.get("clock_s")
if clock_str is None:
    diffs.append(("clock_s", None, exp_clock_s))
else:
    obs_s = float(clock_str)
    if abs(obs_s - exp_clock_s) > tol_s:
        diffs.append(("clock_s", f"{obs_s} (delta={abs(obs_s - exp_clock_s):.3f}s)", f"{exp_clock_s} +/- {tol_s}s"))

if require_cap:
    cb = rec.get("cap_breach")
    if not isinstance(cb, dict) or cb.get("kind") != "memory" or not cb.get("instant_s"):
        diffs.append(("cap_breach", cb, {"kind": "memory", "instant_s": "<non-empty>"}))

h = rec.get("hash", "")
if not isinstance(h, str) or not h.startswith("b3:") or len(h) != 67:
    diffs.append(("hash", h, "b3:<64 hex>"))

print(json.dumps({
    "campaign_dir": str(rec_path.parent),
    "clock_s": clock_str,
    "deadline_s": rec.get("deadline_s"),
    "expected_clock_s": str(exp_clock_s),
    "hash": h,
    "outcome": rec.get("outcome"),
    "tolerance_s": str(tol_s),
}, sort_keys=True))

if diffs:
    first = diffs[0]
    sys.stderr.write(f"FIRST_DIFF field={first[0]} observed={first[1]!r} expected={first[2]!r}\n")
    sys.stderr.write(f"CAMPAIGN_DIR={rec_path.parent}\n")
    sys.stderr.write("EVENTS=" + json.dumps(rec.get("events", []), sort_keys=True) + "\n")
    sys.exit(1)
PYEOF

# Helper to build a planted negative-control campaign record (re-stamped BLAKE3 hash).
cat > "${WORK}/make_planted_records.py" <<'PYEOF'
import json, pathlib, subprocess, sys

out_dir = pathlib.Path(sys.argv[1])
tenfold_bin = sys.argv[2]
gate = sys.argv[3]
stratum = sys.argv[4]
family = sys.argv[5]
mission = sys.argv[6]
freeze = sys.argv[7]

def stamp_campaign(obj: dict, path: pathlib.Path):
    draft = dict(obj)
    draft["hash"] = "b3:" + ("0" * 64)
    path.write_text(json.dumps(draft, sort_keys=True, separators=(",", ":")), encoding="utf-8")
    res = subprocess.run([tenfold_bin, "campaign", "verify", str(path)], capture_output=True, text=True)
    # Expect hash mismatch refusal whose `required` field carries the exact blanked b3: digest.
    body = json.loads(res.stdout)
    ref = body.get("refusal", {})
    req = ref.get("required", "")
    assert req.startswith("b3:") and len(req) == 67, f"unexpected verify output: {res.stdout} {res.stderr}"
    stamped = dict(obj)
    stamped["hash"] = req
    path.write_text(json.dumps(stamped, sort_keys=True, separators=(",", ":")), encoding="utf-8")

base = {
    "accepted": True,
    "adjudication": "synthetic-rehearsal",
    "answer_kind": "qualified-design",
    "arm": "A",
    "campaign": 90,
    "cap_breach": None,
    "censored": False,
    "clock_s": "2.9",
    "deadline_s": "20",
    "events": [
        {"kind": "card_delivered", "mono_ms": "0", "seq": 0, "utc": "2026-11-29T12:00:00.000Z"},
        {"index": 0, "kind": "submission_committed", "mono_ms": "2900", "seq": 1, "utc": "2026-11-29T12:00:02.900Z"},
        {"decision": "accepted", "index": 0, "kind": "receipt_issued", "mission_hash": mission, "mono_ms": "3000", "seq": 2, "utc": "2026-11-29T12:00:03.000Z"},
    ],
    "execution_authorized": False,
    "family": family,
    "freeze": freeze,
    "gate": gate,
    "hardware_safety_signoff": False,
    "harness_fault": None,
    "hash": "",
    "host_uptime_start_s": "100",
    "host_uptime_stop_s": "103",
    "late_decision": None,
    "mission": mission,
    "outcome": "accepted",
    "overturn_reason": None,
    "reality": "no-claim",
    "regime": "cold",
    "seeds": {"agent_sampling": "unavailable", "arm_world": [], "optimizer": []},
    "service_intervals": [
        {"kind": "submission_intake", "request_ms": "2900", "service_ms": "3000"},
    ],
    "sim_to_real_certified": False,
    "stratum": stratum,
    "submissions": 1,
    "supersedes": None,
}
# Plant 1: subtracted 100 ms of harness service time (clock_s = 2.9 instead of stamp diff 3).
stamp_campaign(base, out_dir / "planted_subtract_service_time.json")

# Plant 2: accepted receipt after H = 20 s (20,500 ms) counted as accepted.
late = dict(base)
late["campaign"] = 91
late["clock_s"] = "20.5"
late["events"] = [
    {"kind": "card_delivered", "mono_ms": "0", "seq": 0, "utc": "2026-11-29T12:00:00.000Z"},
    {"kind": "deadline", "mono_ms": "20000", "seq": 1, "utc": "2026-11-29T12:00:20.000Z"},
    {"decision": "accepted", "index": 0, "kind": "receipt_issued", "mission_hash": mission, "mono_ms": "20500", "seq": 2, "utc": "2026-11-29T12:00:20.500Z"},
]
late["service_intervals"] = []
stamp_campaign(late, out_dir / "planted_accept_late.json")
PYEOF

e2e_cmd --name generate_planted_records -- \
  python3 "${WORK}/make_planted_records.py" "${SYNTH}" "${TENFOLD_BIN}" \
    "${GATE}" "${STRATUM}" "${FAMILY}" "${MISSION}" "${FREEZE}"
e2e_assert_eq "generate_planted_records_exit" "${E2E_LAST_EXIT}" "0"

# ----------------------------------------------------------------------------
# Plant-verification branches (isolated fast checks for --verify-plants)
# ----------------------------------------------------------------------------
if [ "${ACTIVE_PLANT}" = "subtract-service-time" ]; then
  e2e_step "plant_subtract_service_time" "Verify planted timekeeper subtracting service time fails campaign verify"
  e2e_cmd --name verify_planted_subtract_service_time --expect-exit "0,3" -- \
    "${TENFOLD_BIN}" campaign verify "${SYNTH}/planted_subtract_service_time.json"
  e2e_assert_eq "campaign_verify_exit:subtract-service-time" "${E2E_LAST_EXIT}" "0"
elif [ "${ACTIVE_PLANT}" = "accept-late" ]; then
  e2e_step "plant_accept_late" "Verify planted late-acceptance record fails campaign verify"
  e2e_cmd --name verify_planted_accept_late --expect-exit "0,3" -- \
    "${TENFOLD_BIN}" campaign verify "${SYNTH}/planted_accept_late.json"
  e2e_assert_eq "campaign_verify_exit:accept-late" "${E2E_LAST_EXIT}" "0"
else
  # --------------------------------------------------------------------------
  # Step 3: Arm 1 (accepted after ~3 s via real receipt intake from adjudicator)
  # --------------------------------------------------------------------------
  e2e_step "arm1_accepted_3s" "Run synthetic Arm 1 submitting planted correct answer after 3 s (H=20 s)"

ARM1_DIR="${STORE}/tenfold/${GATE}/campaigns/${STRATUM}/${FAMILY_HEX}/1/A"
python3 "${SYNTH}/synthetic_adjudicator.py" "${ARM1_DIR}" "${MISSION}" "25" &
ADJ_PID=$!

e2e_cmd --name campaign_start_arm1 -- \
  "${TENFOLD_BIN}" campaign start \
    --store "${STORE}" --gate "${GATE}" --arm A --stratum "${STRATUM}" \
    --family "${FAMILY}" --mission "${MISSION}" --campaign 1 \
    --regime cold --answer-kind qualified-design --deadline-s "${DEADLINE_S}" \
    --freeze "${FREEZE}" --adjudication synthetic-rehearsal \
    --card "${SYNTH}/synthetic_card.json" \
    -- python3 "${SYNTH}/arm_accept_3s.py"
wait "${ADJ_PID}" || true

e2e_assert_eq "arm1_exit_0" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "arm1_outcome" "/outcome" "accepted"
e2e_assert_json "arm1_accepted" "/accepted" "true"
e2e_assert_json "arm1_censored" "/censored" "false"
ARM1_REC="$(e2e_get "/record_path")"
ARM1_CLOCK="$(e2e_get "/clock_s")"
e2e_assert_file "arm1_campaign_json_exists" "${ARM1_REC}"

e2e_cmd --name verify_arm1_record -- "${TENFOLD_BIN}" campaign verify "${ARM1_REC}"
e2e_assert_eq "arm1_verify_exit_0" "${E2E_LAST_EXIT}" "0"

e2e_cmd --name check_arm1_fields -- \
  python3 "${WORK}/check_campaign.py" "${ARM1_REC}" "accepted" "3.0" "0.5" "${DEADLINE_S}" "false" "true" "false"
e2e_assert_eq "arm1_fields_and_tolerance_0_5s" "${E2E_LAST_EXIT}" "0"
e2e_metric "arm1_clock_s" "${ARM1_CLOCK}" "s" "<=" "3.5"

# ----------------------------------------------------------------------------
# Step 4: Arm 2 (never submits, spawns grandchild -> censored-deadline at H=20 s, tree gone)
# ----------------------------------------------------------------------------
e2e_step "arm2_censored_deadline" "Run synthetic Arm 2 never submitting (H=20 s) and assert process tree gone"

ARM2_PIDS="${WORK}/arm2_pids.txt"
e2e_cmd --name campaign_start_arm2 -- \
  "${TENFOLD_BIN}" campaign start \
    --store "${STORE}" --gate "${GATE}" --arm B --stratum "${STRATUM}" \
    --family "${FAMILY}" --mission "${MISSION}" --campaign 2 \
    --regime cold --answer-kind qualified-design --deadline-s "${DEADLINE_S}" \
    --freeze "${FREEZE}" --adjudication synthetic-rehearsal \
    --card "${SYNTH}/synthetic_card.json" \
    -- python3 "${SYNTH}/arm_never_submits.py" "${ARM2_PIDS}"

e2e_assert_eq "arm2_exit_0" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "arm2_outcome" "/outcome" "censored-deadline"
e2e_assert_json "arm2_clock_s" "/clock_s" "20"
e2e_assert_json "arm2_censored" "/censored" "true"
e2e_assert_json "arm2_accepted" "/accepted" "false"
e2e_assert_json "arm2_process_tree_gone" "/process_tree_gone" "true"
ARM2_REC="$(e2e_get "/record_path")"

# Independently confirm BOTH parent and grandchild PIDs from Arm 2 are dead!
# e2e_cmd runs its command with a null stdin, so the program is written to a file first.
_py_verify_arm2_pids_dead="${E2E_WORK_DIR}/verify_arm2_pids_dead.py"
cat >"${_py_verify_arm2_pids_dead}" <<'PYEOF'
import os, pathlib, sys, time

text = pathlib.Path(sys.argv[1]).read_text(encoding="utf-8").strip()
pids = [int(x) for x in text.split()]
assert len(pids) == 2, f"expected 2 recorded pids, got {pids}"

def is_live(pid: int) -> bool:
    proc_stat = pathlib.Path(f"/proc/{pid}/stat")
    if proc_stat.is_file():
        try:
            st = proc_stat.read_text(encoding="utf-8", errors="replace")
            rp = st.rfind(")")
            if rp != -1 and st[rp + 2:].split()[0] in ("Z", "X"):
                return False
        except OSError:
            return False
    try:
        os.kill(pid, 0)
        return True
    except ProcessLookupError:
        return False
    except PermissionError:
        return True

deadline = time.monotonic() + 1.0
alive = [p for p in pids if is_live(p)]
while alive and time.monotonic() < deadline:
    time.sleep(0.05)
    alive = [p for p in pids if is_live(p)]
if alive:
    sys.stderr.write(f"censored arm process tree still alive: {alive}\n")
    sys.exit(1)
print(f"verified dead pids={pids}")
PYEOF
e2e_cmd --name verify_arm2_pids_dead -- python3 "${_py_verify_arm2_pids_dead}" "${ARM2_PIDS}"
e2e_assert_eq "arm2_parent_and_grandchild_dead" "${E2E_LAST_EXIT}" "0"

e2e_cmd --name verify_arm2_record -- "${TENFOLD_BIN}" campaign verify "${ARM2_REC}"
e2e_assert_eq "arm2_verify_exit_0" "${E2E_LAST_EXIT}" "0"

e2e_cmd --name check_arm2_fields -- \
  python3 "${WORK}/check_campaign.py" "${ARM2_REC}" "censored-deadline" "20.0" "0.0" "${DEADLINE_S}" "true" "false" "false"
e2e_assert_eq "arm2_fields_exact" "${E2E_LAST_EXIT}" "0"

# ----------------------------------------------------------------------------
# Step 5: Arm 3 (exceeds memory cap -> censored-cap, clock_s=20, breach instant recorded)
# ----------------------------------------------------------------------------
e2e_step "arm3_censored_cap" "Run synthetic Arm 3 exceeding 16 MiB memory cap and assert censored-cap"

e2e_cmd --name campaign_start_arm3 -- \
  "${TENFOLD_BIN}" campaign start \
    --store "${STORE}" --gate "${GATE}" --arm C --stratum "${STRATUM}" \
    --family "${FAMILY}" --mission "${MISSION}" --campaign 3 \
    --regime cold --answer-kind qualified-design --deadline-s "${DEADLINE_S}" \
    --freeze "${FREEZE}" --adjudication synthetic-rehearsal \
    --cap-mem-kb 16384 \
    --card "${SYNTH}/synthetic_card.json" \
    -- python3 "${SYNTH}/arm_mem_breach.py"

e2e_assert_eq "arm3_exit_0" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "arm3_outcome" "/outcome" "censored-cap"
e2e_assert_json "arm3_clock_s" "/clock_s" "20"
e2e_assert_json "arm3_censored" "/censored" "true"
e2e_assert_json "arm3_accepted" "/accepted" "false"
e2e_assert_json "arm3_process_tree_gone" "/process_tree_gone" "true"
ARM3_REC="$(e2e_get "/record_path")"

e2e_cmd --name verify_arm3_record -- "${TENFOLD_BIN}" campaign verify "${ARM3_REC}"
e2e_assert_eq "arm3_verify_exit_0" "${E2E_LAST_EXIT}" "0"

e2e_cmd --name check_arm3_fields -- \
  python3 "${WORK}/check_campaign.py" "${ARM3_REC}" "censored-cap" "20.0" "0.0" "${DEADLINE_S}" "true" "false" "true"
e2e_assert_eq "arm3_fields_and_breach_instant" "${E2E_LAST_EXIT}" "0"

# ----------------------------------------------------------------------------
# Step 6: Arm 4 (exits early -> censored-exit, clock_s=20)
# ----------------------------------------------------------------------------
e2e_step "arm4_censored_exit" "Run synthetic Arm 4 exiting early and assert censored-exit charged H=20 s"

e2e_cmd --name campaign_start_arm4 -- \
  "${TENFOLD_BIN}" campaign start \
    --store "${STORE}" --gate "${GATE}" --arm D --stratum "${STRATUM}" \
    --family "${FAMILY}" --mission "${MISSION}" --campaign 4 \
    --regime cold --answer-kind qualified-design --deadline-s "${DEADLINE_S}" \
    --freeze "${FREEZE}" --adjudication synthetic-rehearsal \
    --card "${SYNTH}/synthetic_card.json" \
    -- python3 "${SYNTH}/arm_exits_early.py"

e2e_assert_eq "arm4_exit_0" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "arm4_outcome" "/outcome" "censored-exit"
e2e_assert_json "arm4_clock_s" "/clock_s" "20"
e2e_assert_json "arm4_censored" "/censored" "true"
e2e_assert_json "arm4_accepted" "/accepted" "false"
ARM4_REC="$(e2e_get "/record_path")"

e2e_cmd --name verify_arm4_record -- "${TENFOLD_BIN}" campaign verify "${ARM4_REC}"
e2e_assert_eq "arm4_verify_exit_0" "${E2E_LAST_EXIT}" "0"

e2e_cmd --name check_arm4_fields -- \
  python3 "${WORK}/check_campaign.py" "${ARM4_REC}" "censored-exit" "20.0" "0.0" "${DEADLINE_S}" "true" "false" "false"
e2e_assert_eq "arm4_fields_exact" "${E2E_LAST_EXIT}" "0"

# ----------------------------------------------------------------------------
# Step 7: Overturn Arm 1 acceptance + start precondition refusal + negative controls
# ----------------------------------------------------------------------------
e2e_step "overturn_precondition_and_controls" "Verify overturn supersession, start precondition refusal, and planted negative controls"

ARM1_SHA_BEFORE="$("${FROB_E2E_TOOL}" cmp sha256 "${ARM1_REC}")"
e2e_cmd --name overturn_arm1 -- \
  "${TENFOLD_BIN}" campaign overturn "${ARM1_REC}" \
    --store "${STORE}" \
    --reason "synthetic audit found out-of-tolerance replay within mission scope"
e2e_assert_eq "overturn_exit_0" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "overturn_outcome" "/outcome" "overturned"
e2e_assert_json "overturn_clock_s" "/clock_s" "20"
OVERTURN_REC="$(e2e_get "/record_path")"
e2e_assert_file "overturned_record_exists" "${OVERTURN_REC}"

ARM1_SHA_AFTER="$("${FROB_E2E_TOOL}" cmp sha256 "${ARM1_REC}")"
e2e_assert_digest_eq "original_campaign_json_untouched" "${ARM1_SHA_BEFORE}" "${ARM1_SHA_AFTER}"

e2e_cmd --name verify_overturned_record -- "${TENFOLD_BIN}" campaign verify "${OVERTURN_REC}"
e2e_assert_eq "overturned_verify_exit_0" "${E2E_LAST_EXIT}" "0"

# Start precondition refusal leaves zero campaign.json and returns exact reason & exit code.
PRECOND_REC="${STORE}/tenfold/${GATE}/campaigns/${STRATUM}/${FAMILY_HEX}/5/A/campaign.json"
e2e_expect_caught "start-precondition-refusal" -- \
  "${TENFOLD_BIN}" campaign start \
    --store "${STORE}" --gate "${GATE}" --arm A --stratum "${STRATUM}" \
    --family "${FAMILY}" --mission "${MISSION}" --campaign 5 \
    --regime cold --deadline-s "${DEADLINE_S}" --freeze "${FREEZE}" \
    --card "${SYNTH}/synthetic_card.json" \
    --precondition-refuse "terms-mismatch:3" \
    -- python3 "${SYNTH}/arm_exits_early.py"
e2e_assert_eq "precond_exit_3" "${E2E_LAST_EXIT}" "3"
e2e_assert_json "precond_reason" "/refusal/reason" "terms-mismatch"
_precond_absent="0"
if [ ! -e "${PRECOND_REC}" ]; then
  _precond_absent="1"
fi
e2e_assert_eq "precond_no_campaign_json_written" "${_precond_absent}" "1"

# Negative controls caught in plain run too.
e2e_expect_caught "subtract-service-time-control" -- \
  "${TENFOLD_BIN}" campaign verify "${SYNTH}/planted_subtract_service_time.json"
e2e_assert_eq "subtract_service_time_exit_3" "${E2E_LAST_EXIT}" "3"
e2e_assert_json "subtract_service_time_pointer" "/refusal/pointer" "/clock_s"

e2e_expect_caught "accept-late-control" -- \
  "${TENFOLD_BIN}" campaign verify "${SYNTH}/planted_accept_late.json"
e2e_assert_eq "accept_late_exit_3" "${E2E_LAST_EXIT}" "3"
e2e_assert_json "accept_late_pointer" "/refusal/pointer" "/outcome"

e2e_metric "tenfold_clock_arms_verified" "4" "count" "==" "4"
fi
