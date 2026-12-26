#!/usr/bin/env bash
# Build-free self-test for scripts/e2e/exact_missions.sh (RC2-24).
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../../.." && pwd -P)"
TARGET="${REPO_ROOT}/scripts/e2e/exact_missions.sh"

PASS=0
FAIL=0

check() {
  local name="$1"
  shift
  if "$@"; then
    printf 'PASS: %s\n' "$name"
    PASS=$((PASS + 1))
  else
    printf 'FAIL: %s\n' "$name" >&2
    FAIL=$((FAIL + 1))
  fi
}

# Bash ignores errexit throughout a function used as an if condition. Run
# the multi-command suites as standalone subshells so an earlier failure
# cannot be hidden by a successful final lint.
check_suite() {
  local name="$1" rc
  set +e
  "$2"
  rc=$?
  set -e
  check "$name" test "$rc" -eq 0
}

# Only a clean "no match" passes. A syntax or read error is a test failure.
absent() {
  local rc=0
  grep "$@" "$TARGET" || rc=$?
  [[ "$rc" -eq 1 ]]
}

logs_plant_verifiers() {
  grep -q 'plant1_verify_losing_as_winning' "$TARGET" &&
    grep -q 'plant3_verify_float_dual' "$TARGET"
}

check "script_exists_and_executable" test -x "$TARGET"
check "bash_syntax" bash -n "$TARGET"
check "header_metadata" grep -q '^# e2e: bead=RC2-24 .*plants=losing-as-winning,merged-observations,float-rounded-dual' "$TARGET"
check "builds_nothing" absent -E '(^|[[:space:]])cargo[[:space:]]'
check "no_rm_outside_scratch" absent -E '(^|[[:space:]])(rm|rmdir|unlink)[[:space:]]'
check "logs_e2elog_schema" grep -q 'frob\.e2elog/1' "$TARGET"
check "supports_verify_plants" grep -q -- '--verify-plants' "$TARGET"
check "mentions_20_mutations" grep -q 'assert len(mutations) == 20' "$TARGET"
check "plants_log_verifier_cmds" logs_plant_verifiers

DRY_OUT="$(bash "$TARGET" --dry-run)"
check "dry_run_docking_cli" grep -Fq 'frob mission new --template docking' <<<"$DRY_OUT"
check "dry_run_stance_cli" grep -Fq 'frob mission new --template stance' <<<"$DRY_OUT"
check "dry_run_mcp" grep -Fq 'frob-mcp --stdio-once' <<<"$DRY_OUT"
check "dry_run_verify" grep -Fq 'frob-verify --json' <<<"$DRY_OUT"
check "no_braced_default_bug" absent -F "\${9:-{}}"
if command -v shellcheck >/dev/null 2>&1; then
  check "shellcheck_warning_clean" shellcheck -S warning "$TARGET"
fi

# Regression test: emitted frob.e2elog/1 lifecycle passes both structured-evidence checks AND
# real `frob-e2e lint` with 0 findings (when a pre-built frob-e2e binary is present).
test_e2elog_lifecycle_and_real_lint() (
  set -euo pipefail
  local tmpdir logfile helper_file
  tmpdir="$(mktemp -d "${TMPDIR:-/tmp}/frob-exact-missions-test-XXXXXX")"
  logfile="${tmpdir}/events.ndjson"
  helper_file="${tmpdir}/helpers.sh"
  : > "$logfile"
  # The extracted log helpers consume these values in this subshell.
  export LOG_FILE="$logfile" RUN_ID="selftest-1" E2E_SEED="0"
  export VERIFY_PLANTS="1" SCRIPT_T0_MS="1000" SUMMARY_WRITTEN="0"
  awk '/^_load_avg_1m\(\)/,/^trap _log_finish EXIT$/' "$TARGET" | sed '$d' > "$helper_file"
  # shellcheck disable=SC1090
  source "$helper_file"

  _log_start --verify-plants
  _log_step "cli_docking" "CLI docking selftest"
  local fake_out="${tmpdir}/cmd1.stdout"
  local fake_err="${tmpdir}/cmd1.stderr"
  printf '{"ok":true}\n' > "$fake_out"
  : > "$fake_err"
  local out_sha
  out_sha="$(python3 -c 'import hashlib,sys; print(hashlib.sha256(open(sys.argv[1],"rb").read()).hexdigest())' "$fake_out")"
  _log_cmd_event "cli_docking" "k1" 0 0 "in1" "$out_sha" 12 "$fake_out" "$fake_err" '{"ok":true,"cells":{"included":1}}' frob mission check demo.fmission
  _log_cmd_event "cli_docking" "k2" 0 0 "in2" "$out_sha" 5 "$fake_out" "$fake_err" "" frob mission show answer.json
  _log_assert "cli_docking" "check_nonempty_detail" "check" "pass" "ok" "ok"
  _log_assert "cli_docking" "plant1_losing_cell" "negative-control" "pass" "reject" "reject" "true"
  _log_finish

  python3 - "$logfile" <<'PY' || exit 1
import hashlib, json, re, sys
raw = open(sys.argv[1], "rb").read()
lines = [ln for ln in raw.decode("utf-8").splitlines() if ln.strip()]
assert len(lines) == 8, f"expected 8 lines (start, step, 2 cmd, 2 assert, end, summary), got {len(lines)}"
ts_re = re.compile(r"^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}\.[0-9]{3}Z$")
objs = [json.loads(ln) for ln in lines]
for i, o in enumerate(objs):
    assert o["schema"] == "frob.e2elog/1"
    assert o["seq"] == i, f"seq gap at {i}: {o}"
    assert ts_re.match(o["ts"]), f"bad ts: {o['ts']}"
    assert o["script"] == "exact_missions"
    assert o["bead"] == "RC2-24"
    assert o["seed"] == "0"
assert objs[2]["evidence"]["ok"] is True
assert objs[2]["evidence"]["cells"] == {"included": 1}
assert "raw" not in objs[2]["evidence"], f"corrupted detail JSON: {objs[2]}"
assert objs[3]["evidence"]["key"] == "k2"
# Verify body_sha256 matches all bytes before summary line.
last_nl = raw.rfind(b"\n", 0, len(raw) - 1)
assert last_nl > 0
expected_sha = hashlib.sha256(raw[: last_nl + 1]).hexdigest()
assert objs[-1]["event"] == "summary"
assert objs[-1]["body_sha256"] == expected_sha
assert objs[-1]["asserts_passed"] == 2
assert objs[-1]["controls_caught"] == 1
# An incomplete run cannot claim a gate just because one control already passed.
assert objs[-1]["gates_claimable"] is False
PY

  local linter="${FROB_E2E_BIN:-}"
  if [ -z "$linter" ]; then
    for cand in \
      "${REPO_ROOT}/target/debug/frob-e2e" \
      "${REPO_ROOT}/target/release/frob-e2e" \
      "${RCH_TARGET_BASE:-/tmp}/frob-e2e/debug/frob-e2e" \
      "/Users/jemanuel/.local/share/frob-rescue/scratch/vlab-rt/n25a08/debug/frob-e2e"; do
      if [ -x "$cand" ]; then
        linter="$cand"
        break
      fi
    done
  fi
  if [ -n "$linter" ] && [ -x "$linter" ]; then
    "$linter" lint --json "$logfile" | python3 -c 'import json,sys; d=json.load(sys.stdin); assert d.get("ok") is True and d.get("findings")==[], f"frob-e2e lint failed: {d}"' || exit 1
  fi
)
check_suite "e2elog_lifecycle_and_real_lint" test_e2elog_lifecycle_and_real_lint

# Format fixtures only. No synthesis or proof audit is tested here.
# Regression test (#55745): exercise the frob-verify --json response shape
# (top-level `overall` + per-report `reports[0].rule`, NO top-level `verdict`/`rule`)
# across both accepting and rejecting verdicts, plus E2E_PLANT_FAILURE for all 3 plants.
test_real_auditor_format_and_plants() (
  set -euo pipefail
  local tmpdir bindir logsdir workdir
  tmpdir="$(mktemp -d "${TMPDIR:-/tmp}/frob-exact-missions-auditor-XXXXXX")"
  bindir="${tmpdir}/bin"
  logsdir="${tmpdir}/logs"
  workdir="${tmpdir}/work"
  mkdir -p "$bindir" "$logsdir" "$workdir"
  export E2E_SMALL=1 FROB_TEST_HASH_DIR="$REPO_ROOT/tools/oracle/design_canon"

  cat > "${bindir}/frob" <<'PY'
#!/usr/bin/env python3
import json, os, sys
from pathlib import Path
sys.dont_write_bytecode = True
sys.path.insert(0, os.environ["FROB_TEST_HASH_DIR"])
from blake3_ref import hash_hex

def encode(doc):
    return json.dumps(doc, sort_keys=True, ensure_ascii=False, separators=(",", ":")).encode()

def st_width(spec):
    return spec["sets"]["half_width"].split("..")[-1]

def refuse(code, status, reason):
    print(json.dumps({"ok": False, "refusal": {"code": code, "observed": reason}}))
    sys.exit(status)

def emit(result, replay):
    # Wire-format fixture only. The real solver and verifier run in the live lane.
    print(json.dumps({
        "ok": True, "idempotent_replay": replay,
        "result": dict(result, replayed_idempotent=replay),
        "cost": {"cpu_core_s": 0, "gpu_s": 0, "wall_ms": 0},
        "evidence": {"class": "Certified" if result["certificates"] else "Estimated",
                     "model_id": result["model"]},
    }))

args = sys.argv[1:]
sub = args[1] if len(args) > 1 else ""

def opt(name, default=""):
    for i, a in enumerate(args):
        if a == name and i + 1 < len(args):
            return args[i + 1]
    return default

def sets():
    out = {}
    for i, a in enumerate(args):
        if a == "--set" and i + 1 < len(args) and "=" in args[i + 1]:
            k, v = args[i + 1].split("=", 1)
            out[k] = v
    return out

if sub == "new":
    out_p = Path(opt("--out"))
    out_p.parent.mkdir(parents=True, exist_ok=True)
    spec = {"template": opt("--template"), "sets": sets()}
    out_p.write_text(json.dumps(spec), encoding="utf-8")
    print(json.dumps({"ok": True, "result": {"mission_path": str(out_p)}}))
elif sub == "check":
    print(json.dumps({"ok": True, "result": {"valid": True}}))
elif sub == "synthesize":
    mpath = Path(args[2])
    spec = json.loads(mpath.read_text(encoding="utf-8"))
    store = Path(opt("--out-dir"))
    key = opt("--key", "k")
    cdir = store / key
    cdir.mkdir(parents=True, exist_ok=True)
    ans = cdir / "answer.json"
    receipt = store / "keys" / (key + ".json")
    request = [str(mpath), spec, opt("--budget-steps")]
    if receipt.exists():
        record = json.loads(receipt.read_bytes())
        if record["request"] != request:
            refuse("FROB-REF-803", 7, "different request")
        if record["answer_digest"] != hash_hex(ans.read_bytes()):
            refuse("FROB-REF-819", 3, "changed answer")
        saved = json.loads(ans.read_bytes())
        for cert in saved["certificates"]:
            for part in ("bundle", "query"):
                if hash_hex(Path(cert[part + "_path"]).read_bytes()) != cert[part + "_digest"]:
                    refuse("FROB-REF-819", 3, "changed " + part)
            if cert["cell_id"].endswith("-lp-primal-hi"):
                query = json.loads(Path(cert["query_path"]).read_bytes())
                if query["half_width"] != st_width(spec):
                    refuse("FROB-REF-819", 3, "audited proof does not cover the recorded mission cell")
        if spec["template"] == "stance" and spec["sets"].get("quantifiers") == "forall-loads-exists-stance":
            cell = saved["included"][0]
            ws = cell["per_load_witnesses"]
            steps = saved.get("steps_used", 0)
            if (cell.get("id") != "stance-per-load-included"
                    or not (4 <= steps <= 2048)
                    or len(ws) != 4
                    or ws[0]["chosen_half_width_m"] == ws[1]["chosen_half_width_m"]):
                refuse("FROB-REF-819", 3, "inconsistent cells or certificate references")
        emit(saved, True)
        sys.exit(0)
    tmpl = spec["template"]
    st = spec["sets"]
    certs = []
    if opt("--budget-steps") == "0":
        res = {"included": [], "excluded": [], "undecided": ["remaining"], "certificates": [],
               "steps_used": 0, "budget_exhausted": True}
    elif tmpl == "docking":
        if st.get("reading_error") == "1/4":
            bp = cdir / "fg.frobcert"
            qp = cdir / "fg.query.json"
            bp.write_text(json.dumps({
                "schema": "frob.cert/1", "kind": "finite-game", "class": "Certified",
                "execution_authorized": False, "command_bound": "3/4", "reading_error": "1/4",
                "probe": "5/8", "threshold": "15/16",
            }, separators=(",", ":")), encoding="utf-8")
            qp.write_text(json.dumps({"reading_error": "1/4"}, separators=(",", ":")), encoding="utf-8")
            certs.append({"cell_id": "c1", "kind": "finite-game", "bundle_path": str(bp), "query_path": str(qp), "bundle_digest": "a"*64, "verdict": "include"})
            res = {"included": ["c1"], "excluded": [], "undecided": [], "quantifier_echo": "exists-policy-forall-worlds", "certificates": certs}
        elif st.get("quantifiers") == "forall-worlds-exists-policy":
            bp = cdir / "fg_rev.frobcert"
            qp = cdir / "fg_rev.query.json"
            bp.write_text(json.dumps({"schema": "frob.cert/1", "kind": "finite-game", "class": "Certified", "execution_authorized": False}, separators=(",", ":")), encoding="utf-8")
            qp.write_text(json.dumps({"q": "rev"}, separators=(",", ":")), encoding="utf-8")
            certs.append({"cell_id": "c_rev", "kind": "finite-game", "bundle_path": str(bp), "query_path": str(qp), "bundle_digest": "b"*64, "verdict": "include"})
            res = {"included": ["c_rev"], "excluded": [], "undecided": [], "quantifier_echo": "forall-worlds-exists-policy", "certificates": certs}
        else:
            bp = cdir / "ap.frobcert"
            qp = cdir / "ap.query.json"
            bp.write_text(json.dumps({
                "schema": "frob.cert/1", "kind": "alias-pair", "class": "Certified",
                "claim": {"kind": "family-exclusion"}, "gain_a": "1", "probe": "5/8",
                "shared_reading": "15/16", "reason": "observation-overlap",
            }, separators=(",", ":")), encoding="utf-8")
            qp.write_text(json.dumps({"reading_error": st.get("reading_error", "5/16")}, separators=(",", ":")), encoding="utf-8")
            certs.append({"cell_id": "c_ex", "kind": "alias-pair", "bundle_path": str(bp), "query_path": str(qp), "bundle_digest": "c"*64, "verdict": "exclude"})
            res = {"included": [], "excluded": ["c_ex"], "undecided": [], "quantifier_echo": "exists-policy-forall-worlds", "certificates": certs}
    elif st.get("quantifiers") == "forall-loads-exists-stance":
        witnesses = [
            {"first_moment": ["10", "45"], "support_torque": ["45", "-10", "0"], "chosen_half_width_m": "3/20", "chosen_center_shift_x_m": "0", "forces_newton": ["190", "25", "160", "25"]},
            {"first_moment": ["10", "15"], "support_torque": ["15", "-10", "0"], "chosen_half_width_m": "1/16", "chosen_center_shift_x_m": "0", "forces_newton": ["175", "40", "145", "40"]},
            {"first_moment": ["-10", "45"], "support_torque": ["45", "10", "0"], "chosen_half_width_m": "3/20", "chosen_center_shift_x_m": "0", "forces_newton": ["160", "25", "190", "25"]},
            {"first_moment": ["-10", "15"], "support_torque": ["15", "10", "0"], "chosen_half_width_m": "1/16", "chosen_center_shift_x_m": "0", "forces_newton": ["145", "40", "175", "40"]},
        ]
        res = {
            "quantifiers": "forall-loads-exists-stance",
            "quantifier_echo": "REVERSED quantifiers (per-payload stance): for every allowed payload in the load box separately, there exists some stance in the design family that carries that single payload (not one stance carrying every payload).",
            "included": [{"id": "stance-per-load-included", "parameter": "half_width_m", "per_load_witnesses": witnesses, "certificate_ids": []}],
            "excluded": [], "undecided": [], "exact_boundary_m": None, "boundary_included": None,
            "certificates": [], "steps_used": 12, "budget_exhausted": False,
        }
    else:
        bp1 = cdir / "pr.frobcert"
        qp1 = cdir / "pr.query.json"
        bp1.write_text(json.dumps({
            "schema": "frob.cert/1", "kind": "lp-primal", "class": "Certified",
            "hardware_safety_signoff": False, "weight_newton": "400",
            "capacities_newton": ["160", "160", "160", "160"],
        }, separators=(",", ":")), encoding="utf-8")
        qp1.write_text(json.dumps({"half_width": "3/14"}, separators=(",", ":")), encoding="utf-8")
        upper = cdir / "upper.frobcert"
        upper_query = cdir / "upper.query.json"
        upper.write_bytes(encode(dict(json.loads(bp1.read_bytes()), half_width=st_width(spec))))
        upper_query.write_bytes(encode({"half_width": st_width(spec)}))
        bp2 = cdir / "fk.frobcert"
        qp2 = cdir / "fk.query.json"
        bp2.write_text(json.dumps({
            "schema": "frob.cert/1", "kind": "lp-farkas", "class": "Certified",
            "sim_to_real_certified": False, "closed": [False, True],
            "multipliers": ["0", "1/2", "1/2"],
        }, separators=(",", ":")), encoding="utf-8")
        qp2.write_text(json.dumps({"half_width": "1/6"}, separators=(",", ":")), encoding="utf-8")
        certs = [
            {"cell_id": "st_in-lp-primal-lo", "kind": "lp-primal", "bundle_path": str(bp1), "query_path": str(qp1), "verdict": "include"},
            {"cell_id": "st_in-lp-primal-hi", "kind": "lp-primal", "bundle_path": str(upper), "query_path": str(upper_query), "verdict": "include"},
            {"cell_id": "st_ex", "kind": "lp-farkas", "bundle_path": str(bp2), "query_path": str(qp2), "bundle_digest": "e"*64, "verdict": "exclude"},
        ]
        res = {"included": ["st_in"], "excluded": ["st_ex"], "undecided": [], "exact_boundary_m": "3/14", "boundary_included": True, "certificates": certs}
    for cert in res["certificates"]:
        for part in ("bundle", "query"):
            cert[part + "_digest"] = hash_hex(Path(cert[part + "_path"]).read_bytes())
        cert.update(merkle_root=cert["bundle_digest"], recomputed={})
    res.update(answer_path=str(ans), model=tmpl, all_certificates_verified=bool(res["certificates"]))
    ans.write_bytes(encode(res))
    receipt.parent.mkdir(exist_ok=True)
    receipt.write_bytes(encode({"request": request, "answer_digest": hash_hex(ans.read_bytes())}))
    emit(res, False)
elif sub == "show":
    saved = json.loads(Path(args[2]).read_bytes())
    print(json.dumps({"ok": True, "result": saved}))
elif sub == "separate":
    saved = json.loads(Path(args[2]).read_bytes())
    inc = saved.get("included", [])
    if inc and isinstance(inc[0], dict) and "per_load_witnesses" in inc[0]:
        cells = [{"id": inc[0]["id"], "per_load_witnesses": inc[0]["per_load_witnesses"]}]
        print(json.dumps({"ok": True, "result": {
            "quantifiers": saved.get("quantifiers"),
            "quantifier_echo": saved.get("quantifier_echo"),
            "separable_cells": cells,
        }}))
    else:
        print(json.dumps({"ok": True, "result": {"sub": sub}}))
else:
    print(json.dumps({"ok": True, "result": {"sub": sub}}))
PY

  cat > "${bindir}/frob-mcp" <<'PY'
#!/usr/bin/env python3
import json, subprocess, sys
req = json.loads(sys.argv[-1])
a = req["params"]["arguments"]
frob_bin = sys.argv[0].rsplit("/", 1)[0] + "/frob"
out = subprocess.check_output([
    frob_bin, "mission", "synthesize", a["mission"],
    "--out-dir", a["out_dir"], "--key", a["idempotency_key"], "--json", "--no-daemon"
], text=True)
doc = json.loads(out)
print(json.dumps({"jsonrpc": "2.0", "id": req["id"], "result": {"structuredContent": doc}}))
PY

  # Real frob-verify --json schema: top-level `overall` + `reports[0].{verdict,rule}` (NO top-level `verdict`/`rule`).
  cat > "${bindir}/frob-verify" <<'PY'
#!/usr/bin/env python3
import json, os, sys
from pathlib import Path

bpath = Path(sys.argv[-1])
raw = bpath.read_text(encoding="utf-8")
force = os.environ.get("STUB_VERIFY_FORCE", "")
# Altered certificates go directly under mutants/. Replay controls also
# keep isolated stores there whose original certificate pairs are valid.
is_mut = bpath.parent.name == "mutants"

if force == "reject" or (force != "accept" and is_mut):
    rule = "lp-farkas.separation" if "lp-farkas" in raw or "float_dual" in str(bpath) else "finite-game.check-failed"
    doc = {
        "limits": {"max_bytes": 1048576},
        "overall": "reject",
        "reports": [{
            "blake3_hex": "0" * 64,
            "label": str(bpath),
            "message": "planted mutation rejected",
            "path": "$",
            "rule": rule,
            "verdict": "reject",
        }],
        "trusted_base": "frob-verify stub",
    }
    print(json.dumps(doc, sort_keys=True, separators=(",", ":")))
    sys.exit(1)

doc = {
    "limits": {"max_bytes": 1048576},
    "overall": "accept",
    "reports": [{
        "blake3_hex": "1" * 64,
        "label": str(bpath),
        "verdict": "accept",
    }],
    "trusted_base": "frob-verify stub",
}
print(json.dumps(doc, sort_keys=True, separators=(",", ":")))
sys.exit(0)
PY
  chmod +x "${bindir}/frob" "${bindir}/frob-mcp" "${bindir}/frob-verify"

  # 1. Exercise the report format, including replay controls and --verify-plants.
  FROB_BIN="${bindir}/frob" \
  FROB_VERIFY_BIN="${bindir}/frob-verify" \
  FROB_MCP_BIN="${bindir}/frob-mcp" \
  E2E_LOGS_ROOT="${logsdir}" \
    bash "$TARGET" --verify-plants --work-dir "${workdir}/full" >"${tmpdir}/full.out" || exit 1

  local latest_stem full_log
  latest_stem="$(cat "${logsdir}/exact_missions/LATEST")" || exit 1
  full_log="${logsdir}/exact_missions/${latest_stem}.ndjson"
  python3 - "$full_log" <<'PY' || exit 1
import json, sys
objs = [json.loads(ln) for ln in open(sys.argv[1], encoding="utf-8") if ln.strip()]
mut_cmds = [o for o in objs if o.get("event") == "cmd" and o.get("step", "").startswith("mutant_")]
assert len(mut_cmds) == 20, len(mut_cmds)
for o in mut_cmds:
    ev = o["evidence"]
    assert ev["auditor_verdict"] == "reject", o
    assert ev["rule"] in ("finite-game.check-failed", "lp-farkas.separation"), o
acc_cmds = [o for o in objs if o.get("event") == "cmd" and o.get("step", "").startswith("verify_")]
assert acc_cmds and all(o["evidence"].get("auditor_verdict") == "accept" for o in acc_cmds)
summ = objs[-1]
assert summ["event"] == "summary"
assert summ["asserts_failed"] == 0, summ
passed = {o["name"] for o in objs if o.get("event") == "assert" and o["status"] == "pass"}
assert {"retry_dock", "retry_stance", "retry_empty", "retry_cli_to_mcp", "retry_mcp_to_cli",
        "retry_per_load", "retry_per_load_cli_to_mcp", "per_load_four_witnesses",
        "per_load_show_separate_parity", "tampered_per_load", "tampered_per_load_reason",
        "changed_request", "changed_proof", "wrong_endpoint", "wrong_endpoint_reason"} <= passed
assert summ["controls_caught"] == 27, summ  # 20 mutations + 3 plants + 4 replay refusals
assert objs[0]["scale"] == "small"
assert not summ["gates_claimable"] and not any(g["measured_ok"] for g in summ["gates"])
PY

  # 2. Negative check: rejecting real-format answer on positive certificate -> must fail (exit != 0)
  local rej_rc=0
  STUB_VERIFY_FORCE="reject" \
  FROB_BIN="${bindir}/frob" \
  FROB_VERIFY_BIN="${bindir}/frob-verify" \
  FROB_MCP_BIN="${bindir}/frob-mcp" \
    bash "$TARGET" --work-dir "${workdir}/neg_reject" --log "${tmpdir}/neg_reject.ndjson" >"${tmpdir}/neg_reject.out" 2>"${tmpdir}/neg_reject.err" || rej_rc=$?
  test "$rej_rc" -ne 0 || exit 1
  python3 - "${tmpdir}/neg_reject.ndjson" <<'PY' || exit 1
import json, sys
log = [json.loads(line) for line in open(sys.argv[1], encoding="utf-8")]
assert any(r.get("step", "").startswith("verify_dock_inc_") and r.get("status") == "fail" for r in log)
assert log[-1]["event"] == "summary" and not log[-1]["gates_claimable"]
PY

  # 3. E2E_PLANT_FAILURE for all 3 declared plants -> exit 1 with plant-named failed assert & 0 unrelated fails
  local p
  for p in losing-as-winning merged-observations float-rounded-dual; do
    local plogs="${tmpdir}/plogs_${p}" prc=0 pstem plog
    mkdir -p "$plogs"
    E2E_PLANT_FAILURE="$p" \
    E2E_LOGS_ROOT="$plogs" \
    FROB_BIN="${bindir}/frob" \
    FROB_VERIFY_BIN="${bindir}/frob-verify" \
    FROB_MCP_BIN="${bindir}/frob-mcp" \
      bash "$TARGET" --work-dir "${workdir}/plant_${p}" >"${tmpdir}/plant_${p}.out" 2>"${tmpdir}/plant_${p}.err" || prc=$?
    test "$prc" -eq 1 || exit 1
    pstem="$(cat "${plogs}/exact_missions/LATEST")" || exit 1
    plog="${plogs}/exact_missions/${pstem}.ndjson"
    python3 - "$plog" "$p" <<'PY' || exit 1
import json, sys
objs = [json.loads(ln) for ln in open(sys.argv[1], encoding="utf-8") if ln.strip()]
plant = sys.argv[2]
failed = [o for o in objs if o.get("event") == "assert" and o.get("status") == "fail"]
unrelated = [o for o in failed if plant not in (o.get("name") or "")]
assert len(failed) >= 1, f"{plant}: expected >=1 failed assert"
assert len(unrelated) == 0, f"{plant}: unrelated failed asserts: {unrelated}"
PY
  done

  # 4. Run real frob-e2e lint on the full log if binary exists
  local linter="${FROB_E2E_BIN:-}"
  if [ -z "$linter" ]; then
    for cand in \
      "${REPO_ROOT}/target/debug/frob-e2e" \
      "${REPO_ROOT}/target/release/frob-e2e" \
      "${RCH_TARGET_BASE:-/tmp}/frob-e2e/debug/frob-e2e"; do
      if [ -x "$cand" ]; then
        linter="$cand"
        break
      fi
    done
  fi
  if [ -n "$linter" ] && [ -x "$linter" ]; then
    "$linter" lint --json "$full_log" | python3 -c 'import json,sys; d=json.load(sys.stdin); assert d.get("ok") is True and d.get("findings")==[], f"frob-e2e lint failed: {d}"' || exit 1
  fi
)
check_suite "real_auditor_format_and_plants" test_real_auditor_format_and_plants

# Negative control for harness failure propagation: an inner Python failure must
# exit non-zero even if the enclosing function is evaluated under an `if` condition.
test_harness_propagates_inner_python_failure() (
  set -euo pipefail
  local inner_rc=0
  probe() (
    set -euo pipefail
    python3 -c 'import sys; sys.exit(1)' || exit 1
    true
  )
  if probe; then
    inner_rc=0
  else
    inner_rc=$?
  fi
  test "$inner_rc" -ne 0 || exit 1
)
check_suite "harness_propagates_inner_python_failure" test_harness_propagates_inner_python_failure

printf 'exact_missions_test.sh: %d passed, %d failed\n' "$PASS" "$FAIL"
[ "$FAIL" -eq 0 ]
