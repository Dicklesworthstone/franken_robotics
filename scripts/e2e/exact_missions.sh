#!/usr/bin/env bash
# e2e: bead=RC2-24 milestone=M1 labels=mission,exact,docking,stance,solid gates=GATE-AUGUR-07 seed=0 timeout_s=600 needs=cpu
# End-to-end driver for exact docking (NS-22) and rectangular stance (NS-13) missions
# through both CLI (`FROB_BIN`) and MCP (`FROB_MCP_BIN`), with independent offline
# verification (`FROB_VERIFY_BIN`) in a clean process, 20 single-field certificate
# mutations, and `--verify-plants` for all three negative controls.
# Builds nothing. Never deletes files or directories (AGENTS.md rule 6).

set -euo pipefail

DRY_RUN=0
VERIFY_PLANTS=0
LOG_FILE=""
WORK_DIR=""

usage() {
  cat <<'EOF'
usage: scripts/e2e/exact_missions.sh [--dry-run] [--verify-plants] [--log FILE] [--work-dir DIR]
Environment:
  FROB_BIN         Path to pre-built `frob` CLI binary (required unless --dry-run)
  FROB_VERIFY_BIN  Path to pre-built `frob-verify` auditor binary (required unless --dry-run)
  FROB_MCP_BIN     Path to pre-built `frob-mcp` binary (optional; auto-sibling of FROB_BIN)
EOF
}

while [ "$#" -gt 0 ]; do
  case "$1" in
    --dry-run) DRY_RUN=1; shift ;;
    --verify-plants) VERIFY_PLANTS=1; shift ;;
    --log) LOG_FILE="${2:-}"; shift 2 ;;
    --work-dir) WORK_DIR="${2:-}"; shift 2 ;;
    -h|--help) usage; exit 0 ;;
    *) printf 'exact_missions.sh: unknown option: %s\n' "$1" >&2; exit 2 ;;
  esac
done

if [ "$DRY_RUN" = "1" ]; then
  cat <<'EOF'
frob mission new --template docking --set command_bound=3/4 --set reading_error=1/4 --out <work>/dock_inc.fmission --json --no-daemon
frob mission check <work>/dock_inc.fmission --json --no-daemon
frob mission synthesize <work>/dock_inc.fmission --out-dir <work>/store --key rc24-dock-inc --json --no-daemon
frob mission show <answer_path> --json --no-daemon
frob mission separate <answer_path> --json --no-daemon
frob mission new --template docking --set gains=1,33/32,2 --set reading_error=1/64 --out <work>/dock_ka026.fmission --json --no-daemon
frob mission synthesize <work>/dock_ka026.fmission --out-dir <work>/store --key rc24-dock-ka026 --json --no-daemon
frob mission refute <answer_path> --json --no-daemon
frob mission new --template docking --set command_bound=3/4 --set reading_error=5/16 --out <work>/dock_ka099.fmission --json --no-daemon
frob mission synthesize <work>/dock_ka099.fmission --out-dir <work>/store --key rc24-dock-ka099 --json --no-daemon
frob mission new --template docking --set packet_arrival=3 --out <work>/dock_ka025.fmission --json --no-daemon
frob mission synthesize <work>/dock_ka025.fmission --out-dir <work>/store --key rc24-dock-ka025 --json --no-daemon
frob mission new --template docking --set packet_arrival=3 --set quantifiers=forall-worlds-exists-policy --out <work>/dock_ka098_rev.fmission --json --no-daemon
frob mission synthesize <work>/dock_ka098_rev.fmission --out-dir <work>/store --key rc24-dock-ka098-rev --json --no-daemon
frob mission new --template stance --set half_width=1/6..3/10 --out <work>/stance_ns13.fmission --json --no-daemon
frob mission check <work>/stance_ns13.fmission --json --no-daemon
frob mission synthesize <work>/stance_ns13.fmission --out-dir <work>/store --key rc24-stance-ns13 --json --no-daemon
frob mission show <answer_path> --json --no-daemon
frob mission refute <answer_path> --json --no-daemon
frob mission separate <answer_path> --json --no-daemon
frob-mcp --stdio-once <mission_new/mission_synthesize/mission_show/mission_refute JSON-RPC>
frob-verify --json --query <query.json> <bundle.frobcert> (all emitted certificates + 20 altered mutations)
--verify-plants: (1) losing cell claimed winning rejected, (2) merged observations flips docking to impossible, (3) float-rounded dual rejected
EOF
  exit 0
fi

# Resolve pre-built binaries (builds nothing!).
: "${FROB_BIN:?FROB_BIN must point to a pre-built frob CLI binary (this script builds nothing)}"
if [ ! -x "$FROB_BIN" ]; then
  printf 'exact_missions.sh: FROB_BIN is not executable: %s\n' "$FROB_BIN" >&2
  exit 2
fi
BIN_DIR="$(cd "$(dirname "$FROB_BIN")" && pwd -P)"
FROB_VERIFY_BIN="${FROB_VERIFY_BIN:-${BIN_DIR}/frob-verify}"
FROB_MCP_BIN="${FROB_MCP_BIN:-${BIN_DIR}/frob-mcp}"
if [ ! -x "$FROB_VERIFY_BIN" ]; then
  printf 'exact_missions.sh: FROB_VERIFY_BIN is not executable: %s\n' "$FROB_VERIFY_BIN" >&2
  exit 2
fi
if [ ! -x "$FROB_MCP_BIN" ]; then
  printf 'exact_missions.sh: FROB_MCP_BIN is not executable: %s\n' "$FROB_MCP_BIN" >&2
  exit 2
fi

RUN_ID="$(date -u +%Y%m%dT%H%M%SZ)-$$"
if [ -z "$WORK_DIR" ]; then
  WORK_DIR="${BIG_SCRATCH:-${TMPDIR:-/tmp}}/frob-exact-missions-${RUN_ID}"
fi
mkdir -p "${WORK_DIR}/store" "${WORK_DIR}/out" "${WORK_DIR}/mutants"
if [ -z "$LOG_FILE" ]; then
  LOG_FILE="${WORK_DIR}/exact_missions.e2elog.jsonl"
fi
mkdir -p "$(dirname "$LOG_FILE")"
: > "$LOG_FILE"

export FROB_MISSION_STORE="${WORK_DIR}/store"
CMD_SEQ=0
FAILURES=0

_sha256_file() {
  local f="$1"
  if [ ! -f "$f" ]; then
    printf 'none'
    return 0
  fi
  if command -v shasum >/dev/null 2>&1; then
    shasum -a 256 "$f" | awk '{print $1}'
  elif command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$f" | awk '{print $1}'
  else
    printf 'unavailable'
  fi
}

_load_avg_1m() {
  uptime | awk -F'load average[s]*:' '{gsub(/^[[:space:]]+/,"",$2); split($2,a,"[ ,]+"); print a[1]}'
}

_log_event() {
  local step="$1" key="$2" cmd_str="$3" exit_code="$4" in_dig="$5" out_dig="$6" wall_ms="$7" verdict="$8"
  local detail_json="${9:-}"
  [ -n "$detail_json" ] || detail_json='{}'
  local load_avg
  load_avg="$(_load_avg_1m)"
  python3 - "$LOG_FILE" "$RUN_ID" "$step" "$key" "$cmd_str" "$exit_code" "$in_dig" "$out_dig" "$wall_ms" "$load_avg" "$verdict" "$detail_json" <<'PY'
import json, sys, time
log_path, run_id, step, key, cmd_str, exit_code, in_dig, out_dig, wall_ms, load_avg, verdict, detail_raw = sys.argv[1:13]
try:
    detail = json.loads(detail_raw)
except Exception:
    detail = {"raw": detail_raw}
rec = {
    "schema": "frob.e2elog/1",
    "bead": "RC2-24",
    "run_id": run_id,
    "ts_utc": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
    "step": step,
    "key": key,
    "command": cmd_str,
    "exit_code": int(exit_code),
    "input_digest": in_dig,
    "output_digest": out_dig,
    "wall_ms": int(wall_ms),
    "load_avg": load_avg,
    "verdict": verdict,
    "detail": detail,
}
with open(log_path, "a", encoding="utf-8") as fh:
    fh.write(json.dumps(rec, sort_keys=True, separators=(",", ":")) + "\n")
PY
}

# Run a command, capture stdout/stderr, measure wall ms, and emit a frob.e2elog/1 record.
run_logged() {
  local step="$1" key="$2" in_file="$3" expected_exit="$4"
  shift 4
  CMD_SEQ=$((CMD_SEQ + 1))
  local out_file="${WORK_DIR}/out/${CMD_SEQ}_${step}.stdout"
  local err_file="${WORK_DIR}/out/${CMD_SEQ}_${step}.stderr"
  local t0 t1 wall_ms rc=0
  t0="$(python3 -c 'import time; print(int(time.time()*1000))')"
  "$@" >"$out_file" 2>"$err_file" || rc=$?
  t1="$(python3 -c 'import time; print(int(time.time()*1000))')"
  wall_ms=$((t1 - t0))
  local in_dig out_dig verdict="pass"
  in_dig="$(_sha256_file "$in_file")"
  out_dig="$(_sha256_file "$out_file")"
  if [ "$expected_exit" != "any" ] && [ "$rc" -ne "$expected_exit" ]; then
    verdict="fail"
    FAILURES=$((FAILURES + 1))
  fi
  local detail="{}"
  if [ -s "$out_file" ]; then
    detail="$(python3 - "$out_file" <<'PY'
import json, sys
try:
    doc = json.load(open(sys.argv[1], encoding="utf-8"))
except Exception:
    print("{}")
    raise SystemExit(0)
out = {}
if isinstance(doc, dict):
    if "ok" in doc:
        out["ok"] = doc["ok"]
    res = doc.get("result") if isinstance(doc.get("result"), dict) else {}
    if "structuredContent" in res and isinstance(res["structuredContent"], dict):
        res = res["structuredContent"].get("result", {})
    if isinstance(res, dict):
        if "included" in res and "excluded" in res and "undecided" in res:
            out["cells"] = {
                "included": len(res.get("included", [])),
                "excluded": len(res.get("excluded", [])),
                "undecided": len(res.get("undecided", [])),
            }
        if "exact_boundary_m" in res and res["exact_boundary_m"] is not None:
            out["exact_boundary_m"] = res["exact_boundary_m"]
        if "certificates" in res and isinstance(res["certificates"], list):
            out["certificate_digests"] = [
                {
                    "cell_id": c.get("cell_id"),
                    "kind": c.get("kind"),
                    "bundle_digest": c.get("bundle_digest"),
                    "verdict": c.get("verdict"),
                }
                for c in res["certificates"]
            ]
    if "verdict" in doc:
        out["auditor_verdict"] = doc["verdict"]
print(json.dumps(out, sort_keys=True, separators=(",", ":")))
PY
)"
  fi
  _log_event "$step" "$key" "$*" "$rc" "$in_dig" "$out_dig" "$wall_ms" "$verdict" "$detail"
  LAST_OUT="$out_file"
  if [ "$verdict" = "fail" ]; then
    printf 'FAIL [%s]: expected exit %s, got %s (stderr: %s)\n' "$step" "$expected_exit" "$rc" "$(head -n 3 "$err_file" | tr '\n' ' ')" >&2
    return 1
  fi
  return 0
}

verify_certs_from_envelope() {
  local env_file="$1" tag="$2"
  local rows
  rows="$(python3 - "$env_file" <<'PY'
import json, sys
doc = json.load(open(sys.argv[1], encoding="utf-8"))
res = doc.get("result", {})
if "structuredContent" in res:
    res = res["structuredContent"].get("result", {})
certs = res.get("certificates", [])
if not certs:
    raise SystemExit("no certificates found in envelope")
for c in certs:
    print(f"{c['cell_id']}\t{c['kind']}\t{c['bundle_path']}\t{c['query_path']}")
PY
)"
  while IFS=$'\t' read -r cid kind bpath qpath; do
    [ -n "$cid" ] || continue
    run_logged "verify_${tag}_${cid}" "verify-${cid}" "$bpath" 0 \
      "$FROB_VERIFY_BIN" --json --query "$qpath" "$bpath"
    python3 - "$LAST_OUT" "$cid" <<'PY'
import json, sys
doc = json.load(open(sys.argv[1], encoding="utf-8"))
if doc.get("verdict") != "accept":
    raise SystemExit(f"frob-verify rejected {sys.argv[2]}: {doc}")
PY
    printf '%s\t%s\t%s\t%s\n' "$cid" "$kind" "$bpath" "$qpath" >> "${WORK_DIR}/emitted_certs.tsv"
  done <<< "$rows"
}

: > "${WORK_DIR}/emitted_certs.tsv"

# ============================================================================
# 1. CLI: Docking template (KA-023/103 included, KA-025 late, KA-026 33/32, KA-099 strict, KA-098 reversed)
# ============================================================================
run_logged "cli_dock_inc_new" "none" "/dev/null" 0 \
  "$FROB_BIN" mission new --template docking --set command_bound=3/4 --set reading_error=1/4 --out "${WORK_DIR}/dock_inc.fmission" --json --no-daemon
run_logged "cli_dock_inc_check" "none" "${WORK_DIR}/dock_inc.fmission" 0 \
  "$FROB_BIN" mission check "${WORK_DIR}/dock_inc.fmission" --json --no-daemon
run_logged "cli_dock_inc_synth" "rc24-dock-inc" "${WORK_DIR}/dock_inc.fmission" 0 \
  "$FROB_BIN" mission synthesize "${WORK_DIR}/dock_inc.fmission" --out-dir "${WORK_DIR}/store" --key rc24-dock-inc --json --no-daemon
DOCK_INC_ENV="$LAST_OUT"
verify_certs_from_envelope "$DOCK_INC_ENV" "dock_inc"
DOCK_INC_ANS="$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))["result"]["answer_path"])' "$DOCK_INC_ENV")"
run_logged "cli_dock_inc_show" "none" "$DOCK_INC_ANS" 0 \
  "$FROB_BIN" mission show "$DOCK_INC_ANS" --json --no-daemon
run_logged "cli_dock_inc_separate" "none" "$DOCK_INC_ANS" 0 \
  "$FROB_BIN" mission separate "$DOCK_INC_ANS" --json --no-daemon

# KA-099 strict boundary eps=5/16 -> excluded
run_logged "cli_dock_ka099_new" "none" "/dev/null" 0 \
  "$FROB_BIN" mission new --template docking --set command_bound=3/4 --set reading_error=5/16 --out "${WORK_DIR}/dock_ka099.fmission" --json --no-daemon
run_logged "cli_dock_ka099_synth" "rc24-dock-ka099" "${WORK_DIR}/dock_ka099.fmission" 0 \
  "$FROB_BIN" mission synthesize "${WORK_DIR}/dock_ka099.fmission" --out-dir "${WORK_DIR}/store" --key rc24-dock-ka099 --json --no-daemon
DOCK_99_ENV="$LAST_OUT"
verify_certs_from_envelope "$DOCK_99_ENV" "dock_ka099"
DOCK_99_ANS="$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))["result"]["answer_path"])' "$DOCK_99_ENV")"
run_logged "cli_dock_ka099_refute" "none" "$DOCK_99_ANS" 0 \
  "$FROB_BIN" mission refute "$DOCK_99_ANS" --json --no-daemon

# KA-026 third gain 33/32 -> excluded with 1/65 m lower bound
run_logged "cli_dock_ka026_new" "none" "/dev/null" 0 \
  "$FROB_BIN" mission new --template docking --set gains=1,33/32,2 --set reading_error=1/64 --out "${WORK_DIR}/dock_ka026.fmission" --json --no-daemon
run_logged "cli_dock_ka026_synth" "rc24-dock-ka026" "${WORK_DIR}/dock_ka026.fmission" 0 \
  "$FROB_BIN" mission synthesize "${WORK_DIR}/dock_ka026.fmission" --out-dir "${WORK_DIR}/store" --key rc24-dock-ka026 --json --no-daemon
verify_certs_from_envelope "$LAST_OUT" "dock_ka026"

# KA-025 late packet vs KA-098 reversed quantifiers
run_logged "cli_dock_ka025_new" "none" "/dev/null" 0 \
  "$FROB_BIN" mission new --template docking --set packet_arrival=3 --out "${WORK_DIR}/dock_ka025.fmission" --json --no-daemon
run_logged "cli_dock_ka025_synth" "rc24-dock-ka025" "${WORK_DIR}/dock_ka025.fmission" 0 \
  "$FROB_BIN" mission synthesize "${WORK_DIR}/dock_ka025.fmission" --out-dir "${WORK_DIR}/store" --key rc24-dock-ka025 --json --no-daemon
DOCK_25_ENV="$LAST_OUT"
verify_certs_from_envelope "$DOCK_25_ENV" "dock_ka025"

run_logged "cli_dock_ka098_rev_new" "none" "/dev/null" 0 \
  "$FROB_BIN" mission new --template docking --set packet_arrival=3 --set quantifiers=forall-worlds-exists-policy --out "${WORK_DIR}/dock_ka098_rev.fmission" --json --no-daemon
run_logged "cli_dock_ka098_rev_synth" "rc24-dock-ka098-rev" "${WORK_DIR}/dock_ka098_rev.fmission" 0 \
  "$FROB_BIN" mission synthesize "${WORK_DIR}/dock_ka098_rev.fmission" --out-dir "${WORK_DIR}/store" --key rc24-dock-ka098-rev --json --no-daemon
DOCK_98_ENV="$LAST_OUT"
python3 - "$DOCK_25_ENV" "$DOCK_98_ENV" <<'PY'
import json, sys
j = json.load(open(sys.argv[1]))["result"]
r = json.load(open(sys.argv[2]))["result"]
assert len(j["included"]) == 0 and len(j["excluded"]) == 1, f"expected late-packet joint excluded: {j}"
assert len(r["included"]) == 1 and len(r["excluded"]) == 0, f"expected late-packet reversed included: {r}"
assert j["quantifier_echo"] != r["quantifier_echo"], "quantifier echo must differ when reversed"
PY

# ============================================================================
# 2. CLI: Stance template (NS-13 exact boundary 3/14 m)
# ============================================================================
run_logged "cli_stance_new" "none" "/dev/null" 0 \
  "$FROB_BIN" mission new --template stance --set half_width=1/6..3/10 --out "${WORK_DIR}/stance_ns13.fmission" --json --no-daemon
run_logged "cli_stance_check" "none" "${WORK_DIR}/stance_ns13.fmission" 0 \
  "$FROB_BIN" mission check "${WORK_DIR}/stance_ns13.fmission" --json --no-daemon
run_logged "cli_stance_synth" "rc24-stance-ns13" "${WORK_DIR}/stance_ns13.fmission" 0 \
  "$FROB_BIN" mission synthesize "${WORK_DIR}/stance_ns13.fmission" --out-dir "${WORK_DIR}/store" --key rc24-stance-ns13 --json --no-daemon
STANCE_ENV="$LAST_OUT"
verify_certs_from_envelope "$STANCE_ENV" "stance_ns13"
python3 - "$STANCE_ENV" <<'PY'
import json, sys
r = json.load(open(sys.argv[1]))["result"]
assert r["exact_boundary_m"] == "3/14", f"expected 3/14, got {r['exact_boundary_m']}"
assert r["boundary_included"] is True, "3/14 boundary must be closed on included side"
PY
STANCE_ANS="$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))["result"]["answer_path"])' "$STANCE_ENV")"
run_logged "cli_stance_show" "none" "$STANCE_ANS" 0 \
  "$FROB_BIN" mission show "$STANCE_ANS" --json --no-daemon
run_logged "cli_stance_refute" "none" "$STANCE_ANS" 0 \
  "$FROB_BIN" mission refute "$STANCE_ANS" --json --no-daemon
run_logged "cli_stance_separate" "none" "$STANCE_ANS" 0 \
  "$FROB_BIN" mission separate "$STANCE_ANS" --json --no-daemon

# ============================================================================
# 3. MCP: Both templates through frob-mcp --stdio-once
# ============================================================================
MCP_DOCK_REQ="$(printf '{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"mission_synthesize","arguments":{"mission":"%s","out_dir":"%s","idempotency_key":"rc24-mcp-dock"}}}' "${WORK_DIR}/dock_inc.fmission" "${WORK_DIR}/store")"
run_logged "mcp_dock_synth" "rc24-mcp-dock" "${WORK_DIR}/dock_inc.fmission" 0 \
  "$FROB_MCP_BIN" --clusters all --stdio-once "$MCP_DOCK_REQ"
verify_certs_from_envelope "$LAST_OUT" "mcp_dock"

MCP_STANCE_REQ="$(printf '{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"mission_synthesize","arguments":{"mission":"%s","out_dir":"%s","idempotency_key":"rc24-mcp-stance"}}}' "${WORK_DIR}/stance_ns13.fmission" "${WORK_DIR}/store")"
run_logged "mcp_stance_synth" "rc24-mcp-stance" "${WORK_DIR}/stance_ns13.fmission" 0 \
  "$FROB_MCP_BIN" --clusters all --stdio-once "$MCP_STANCE_REQ"
verify_certs_from_envelope "$LAST_OUT" "mcp_stance"

# ============================================================================
# 4. 20 single-field altered certificates -> frob-verify MUST reject all 20
# ============================================================================
python3 - "${WORK_DIR}/emitted_certs.tsv" "${WORK_DIR}/mutants" "$FROB_VERIFY_BIN" "$LOG_FILE" "$RUN_ID" <<'PY'
import hashlib, json, os, subprocess, sys, time

tsv_path, mut_dir, verify_bin, log_path, run_id = sys.argv[1:6]
by_kind = {}
with open(tsv_path, encoding="utf-8") as fh:
    for line in fh:
        cid, kind, bp, qp = line.rstrip("\n").split("\t")
        if kind not in by_kind:
            by_kind[kind] = (bp, qp)

for req in ("finite-game", "alias-pair", "lp-primal", "lp-farkas"):
    if req not in by_kind:
        raise SystemExit(f"missing emitted certificate kind `{req}` for mutation suite")

mutations = [
    ("fg_probe", "finite-game", '"probe":"5/8"', '"probe":"1/2"'),
    ("fg_threshold", "finite-game", '"threshold":"15/16"', '"threshold":"0"'),
    ("fg_bound", "finite-game", '"command_bound":"3/4"', '"command_bound":"1/2"'),
    ("fg_auth", "finite-game", '"execution_authorized":false', '"execution_authorized":true'),
    ("fg_class", "finite-game", '"class":"Certified"', '"class":"Proved"'),
    ("ap_gain_a", "alias-pair", '"gain_a":"1"', '"gain_a":"3/2"'),
    ("ap_probe", "alias-pair", '"probe":"5/8"', '"probe":"1/2"'),
    ("ap_reading", "alias-pair", '"shared_reading":"15/16"', '"shared_reading":"0"'),
    ("ap_reason", "alias-pair", '"reason":"observation-overlap"', '"reason":"late-packet"'),
    ("ap_claim", "alias-pair", '"kind":"family-exclusion"', '"kind":"family-inclusion"'),
    ("pr_weight", "lp-primal", '"weight_newton":"400"', '"weight_newton":"401"'),
    ("pr_cap", "lp-primal", '"capacities_newton":["160"', '"capacities_newton":["100"'),
    ("pr_auth", "lp-primal", '"hardware_safety_signoff":false', '"hardware_safety_signoff":true'),
    ("pr_class", "lp-primal", '"class":"Certified"', '"class":"Proved"'),
    ("pr_schema", "lp-primal", '"frob.cert/1"', '"frob.cert/2"'),
    ("fk_float_dual", "lp-farkas", '"multipliers":["0","1/2","1/2"]', '"multipliers":["0",0.5,"1/2"]'),
    ("fk_closed_boundary", "lp-farkas", '"closed":[false,true]', '"closed":[true,true]'),
    ("fk_bad_dual", "lp-farkas", '"multipliers":["0","1/2","1/2"]', '"multipliers":["0","1/2","1/3"]'),
    ("fk_auth", "lp-farkas", '"sim_to_real_certified":false', '"sim_to_real_certified":true'),
    ("fk_class", "lp-farkas", '"class":"Certified"', '"class":"Proved"'),
]
assert len(mutations) == 20

for idx, (name, kind, before, after) in enumerate(mutations, 1):
    bp, qp = by_kind[kind]
    raw = open(bp, encoding="utf-8").read()
    if before not in raw:
        raise SystemExit(f"mutation `{name}` needle `{before}` not found in {bp}")
    mut_path = os.path.join(mut_dir, f"{idx:02d}_{name}.frobcert")
    mut_text = raw.replace(before, after, 1)
    with open(mut_path, "w", encoding="utf-8") as out:
        out.write(mut_text)
    t0 = int(time.time() * 1000)
    proc = subprocess.run(
        [verify_bin, "--json", "--query", qp, mut_path],
        capture_output=True,
        text=True,
    )
    wall_ms = int(time.time() * 1000) - t0
    try:
        rep = json.loads(proc.stdout)
    except Exception:
        rep = {"raw": proc.stdout}
    verdict_ok = proc.returncode != 0 and rep.get("verdict") == "reject"
    rec = {
        "schema": "frob.e2elog/1",
        "bead": "RC2-24",
        "run_id": run_id,
        "ts_utc": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
        "step": f"mutant_{idx:02d}_{name}",
        "key": f"mut-{idx:02d}",
        "command": f"{verify_bin} --json --query {qp} {mut_path}",
        "exit_code": proc.returncode,
        "input_digest": hashlib.sha256(mut_text.encode("utf-8")).hexdigest(),
        "output_digest": hashlib.sha256(proc.stdout.encode("utf-8")).hexdigest(),
        "wall_ms": wall_ms,
        "load_avg": "0",
        "verdict": "pass" if verdict_ok else "fail",
        "detail": {"kind": kind, "auditor_verdict": rep.get("verdict"), "rule": rep.get("rule")},
    }
    with open(log_path, "a", encoding="utf-8") as fh:
        fh.write(json.dumps(rec, sort_keys=True, separators=(",", ":")) + "\n")
    if not verdict_ok:
        raise SystemExit(f"mutant `{name}` was NOT rejected: exit={proc.returncode} out={proc.stdout}")
PY

# ============================================================================
# 5. --verify-plants: all three negative controls MUST be caught
# ============================================================================
if [ "$VERIFY_PLANTS" = "1" ]; then
  # Plant 1: Claim losing cell (KA-099 eps=5/16) as winning -> frob-verify rejects!
  python3 - "${WORK_DIR}/emitted_certs.tsv" "${WORK_DIR}/mutants" "$FROB_VERIFY_BIN" "$LOG_FILE" "$RUN_ID" <<'PY'
import json, os, subprocess, sys, time
tsv_path, mut_dir, verify_bin, log_path, run_id = sys.argv[1:6]
fg_bp, fg_qp = None, None
for line in open(tsv_path, encoding="utf-8"):
    cid, kind, bp, qp = line.rstrip("\n").split("\t")
    if kind == "finite-game":
        fg_bp, fg_qp = bp, qp
        break
raw_b = open(fg_bp, encoding="utf-8").read().replace('"reading_error":"1/4"', '"reading_error":"5/16"')
raw_q = open(fg_qp, encoding="utf-8").read().replace('"reading_error":"1/4"', '"reading_error":"5/16"')
pb = os.path.join(mut_dir, "plant1_losing_as_winning.frobcert")
pq = os.path.join(mut_dir, "plant1_losing_as_winning.query.json")
open(pb, "w", encoding="utf-8").write(raw_b)
open(pq, "w", encoding="utf-8").write(raw_q)
proc = subprocess.run([verify_bin, "--json", "--query", pq, pb], capture_output=True, text=True)
rep = json.loads(proc.stdout)
if proc.returncode == 0 or rep.get("verdict") != "reject":
    raise SystemExit(f"plant 1 escaped detection: {rep}")
PY

  # Plant 2: Merge separating observations -> docking becomes impossible!
  run_logged "plant2_merged_obs_new" "none" "/dev/null" 0 \
    "$FROB_BIN" mission new --template docking --set command_bound=3/4 --set reading_error=0 --set merge_observations=true --out "${WORK_DIR}/plant2_merged.fmission" --json --no-daemon
  run_logged "plant2_merged_obs_synth" "rc24-plant2-merged" "${WORK_DIR}/plant2_merged.fmission" 0 \
    "$FROB_BIN" mission synthesize "${WORK_DIR}/plant2_merged.fmission" --out-dir "${WORK_DIR}/store" --key rc24-plant2-merged --json --no-daemon
  python3 - "$LAST_OUT" <<'PY'
import json, sys
r = json.load(open(sys.argv[1]))["result"]
if len(r["included"]) != 0 or len(r["excluded"]) != 1:
    raise SystemExit(f"plant 2 escaped: merged observations did not make docking impossible: {r}")
PY
  verify_certs_from_envelope "$LAST_OUT" "plant2_merged"

  # Plant 3: Round one Farkas dual multiplier to a float -> frob-verify rejects!
  python3 - "${WORK_DIR}/emitted_certs.tsv" "${WORK_DIR}/mutants" "$FROB_VERIFY_BIN" <<'PY'
import json, os, subprocess, sys
tsv_path, mut_dir, verify_bin = sys.argv[1:4]
fk_bp, fk_qp = None, None
for line in open(tsv_path, encoding="utf-8"):
    cid, kind, bp, qp = line.rstrip("\n").split("\t")
    if kind == "lp-farkas":
        fk_bp, fk_qp = bp, qp
        break
raw = open(fk_bp, encoding="utf-8").read().replace('"multipliers":["0","1/2","1/2"]', '"multipliers":["0",0.5,"1/2"]', 1)
pb = os.path.join(mut_dir, "plant3_float_dual.frobcert")
open(pb, "w", encoding="utf-8").write(raw)
proc = subprocess.run([verify_bin, "--json", "--query", fk_qp, pb], capture_output=True, text=True)
rep = json.loads(proc.stdout)
if proc.returncode == 0 or rep.get("verdict") != "reject":
    raise SystemExit(f"plant 3 (float-rounded dual) escaped detection: {rep}")
PY
fi

if [ "$FAILURES" -ne 0 ]; then
  printf 'exact_missions.sh: %d failure(s); log: %s\n' "$FAILURES" "$LOG_FILE" >&2
  exit 1
fi
printf 'exact_missions.sh: PASS (log=%s)\n' "$LOG_FILE"
