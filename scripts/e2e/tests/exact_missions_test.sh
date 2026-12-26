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

# Helper: find pre-built frob-e2e linter (never builds anything) and run it if present.
find_frob_e2e() {
  local linter="${FROB_E2E_BIN:-}"
  if [ -n "$linter" ] && [ -x "$linter" ]; then
    printf '%s' "$linter"
    return 0
  fi
  local cand
  for cand in \
    "${REPO_ROOT}/target/debug/frob-e2e" \
    "${REPO_ROOT}/target/release/frob-e2e" \
    "${RCH_TARGET_BASE:-/tmp}/frob-e2e/debug/frob-e2e" \
    "/Users/jemanuel/.local/share/frob-rescue/scratch/vlab-rt/n25a08/debug/frob-e2e"; do
    if [ -x "$cand" ]; then
      printf '%s' "$cand"
      return 0
    fi
  done
  return 0
}

lint_e2e_log_if_available() {
  local log_path="$1" linter
  linter="$(find_frob_e2e)"
  if [ -n "$linter" ] && [ -x "$linter" ]; then
    "$linter" lint --json "$log_path" | python3 -c 'import json,sys; d=json.load(sys.stdin); assert d.get("ok") is True and d.get("findings")==[], f"frob-e2e lint failed: {d}"' || return 1
  fi
}

# Regression test: emitted frob.e2elog/1 lifecycle passes structured-evidence checks (including
# summary exit, gate claimability, failure/signal exits, and lint.rs:607 / report.rs:321 rules)
# AND real `frob-e2e lint` with 0 findings across complete, incomplete, failed, and signal paths.
test_e2elog_lifecycle_and_real_lint() (
  set -euo pipefail
  local tmpdir helper_file
  tmpdir="$(mktemp -d "${TMPDIR:-/tmp}/frob-exact-missions-test-XXXXXX")"
  helper_file="${tmpdir}/helpers.sh"
  awk '/^_load_avg_1m\(\)/,/^trap _log_on_exit EXIT$/' "$TARGET" > "$helper_file"
  grep -q '^trap .*HUP INT TERM$' "$helper_file" || exit 1
  grep -q '^trap _log_on_exit EXIT$' "$helper_file" || exit 1

  local fake_out="${tmpdir}/cmd1.stdout"
  local fake_err="${tmpdir}/cmd1.stderr"
  printf '{"ok":true}\n' > "$fake_out"
  : > "$fake_err"
  local out_sha
  out_sha="$(python3 -c 'import hashlib,sys; print(hashlib.sha256(open(sys.argv[1],"rb").read()).hexdigest())' "$fake_out")"

  local action expected_rc expected_claimable expected_lines logfile rc
  for spec in \
    "complete:0:true:8" \
    "complete_fail:1:false:9" \
    "incomplete_exit0:2:false:8" \
    "failed:1:false:8" \
    "timeout:2:false:8" \
    "guard_term:2:false:8" \
    "TERM:2:false:8" \
    "INT:2:false:8" \
    "HUP:2:false:8"; do
    IFS=':' read -r action expected_rc expected_claimable expected_lines <<< "$spec"
    logfile="${tmpdir}/${action}.ndjson"
    : > "$logfile"
    rc=0
    bash -c '
      set -euo pipefail
      helper_file="$1"
      logfile="$2"
      action="$3"
      fake_out="$4"
      fake_err="$5"
      out_sha="$6"
      unset E2E_SMALL E2E_QUICK E2E_PLANT_FAILURE
      export LOG_FILE="$logfile" RUN_ID="selftest-${action}" E2E_SEED="0"
      export VERIFY_PLANTS="1" SCRIPT_T0_MS="1000" SUMMARY_WRITTEN="0" SUMMARY_EXIT="0" FAILURES="0"
      # shellcheck disable=SC1090
      source "$helper_file"

      _log_start --verify-plants
      _log_step "cli_docking" "CLI docking selftest"
      _log_cmd_event "cli_docking" "k1" 0 0 "in1" "$out_sha" 12 "$fake_out" "$fake_err" "{\"ok\":true,\"cells\":{\"included\":1}}" frob mission check demo.fmission
      _log_cmd_event "cli_docking" "k2" 0 0 "in2" "$out_sha" 5 "$fake_out" "$fake_err" "" frob mission show answer.json
      _log_assert "cli_docking" "check_nonempty_detail" "check" "pass" "ok" "ok"
      _log_assert "cli_docking" "plant1_losing_cell" "negative-control" "pass" "reject" "reject" "true"
      case "$action" in
        complete)
          _log_finish complete 0
          exit "${SUMMARY_EXIT}"
          ;;
        complete_fail)
          _log_assert "cli_docking" "late_failure" "eq" "fail" "bad" "good"
          FAILURES=1
          _log_finish complete
          exit "${SUMMARY_EXIT}"
          ;;
        incomplete_exit0)
          exit 0
          ;;
        failed)
          exit 1
          ;;
        timeout)
          exit 124
          ;;
        guard_term)
          exit 143
          ;;
        TERM|INT|HUP)
          kill -s "$action" "$$"
          ;;
      esac
    ' _ "$helper_file" "$logfile" "$action" "$fake_out" "$fake_err" "$out_sha" || rc=$?
    test "$rc" -eq "$expected_rc" || {
      printf 'FAIL lifecycle[%s]: expected rc=%s got rc=%s\n' "$action" "$expected_rc" "$rc" >&2
      exit 1
    }

    python3 - "$logfile" "$action" "$expected_rc" "$expected_claimable" "$expected_lines" <<'PY' || exit 1
import hashlib, json, re, sys
log_path, action, exp_rc, exp_claimable, exp_lines = sys.argv[1:6]
exp_rc = int(exp_rc)
exp_claim = exp_claimable == "true"
exp_lines = int(exp_lines)
raw = open(log_path, "rb").read()
lines = [ln for ln in raw.decode("utf-8").splitlines() if ln.strip()]
assert len(lines) == exp_lines, f"{action}: expected {exp_lines} lines, got {len(lines)}"
ts_re = re.compile(r"^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}\.[0-9]{3}Z$")
objs = [json.loads(ln) for ln in lines]
for i, o in enumerate(objs):
    assert o["schema"] == "frob.e2elog/1"
    assert o["seq"] == i, f"{action}: seq gap at {i}: {o}"
    assert ts_re.match(o["ts"]), f"{action}: bad ts: {o['ts']}"
    assert o["script"] == "exact_missions"
    assert o["bead"] == "RC2-24"
    assert o["seed"] == "0"
assert objs[0]["scale"] == "full", objs[0]
assert objs[2]["evidence"]["ok"] is True
assert objs[2]["evidence"]["cells"] == {"included": 1}
assert "raw" not in objs[2]["evidence"], f"corrupted detail JSON: {objs[2]}"
assert objs[3]["evidence"]["key"] == "k2"
last_nl = raw.rfind(b"\n", 0, len(raw) - 1)
assert last_nl > 0
expected_sha = hashlib.sha256(raw[: last_nl + 1]).hexdigest()
summ = objs[-1]
assert summ["event"] == "summary"
assert summ["body_sha256"] == expected_sha
assert type(summ.get("exit")) is int and summ["exit"] == exp_rc, f"{action}: bad summary exit: {summ}"
assert summ["asserts_passed"] == 2, summ
assert summ["asserts_failed"] == (1 if action == "complete_fail" else 0), summ
assert summ["controls_caught"] == 1, summ
assert summ["gates_claimable"] is exp_claim, f"{action}: {summ}"
assert summ["gates"] == [{"id": "GATE-AUGUR-07", "measured_ok": exp_claim, "controls_caught": 1}], f"{action}: {summ}"
# Enforce lint.rs:607 rule directly even if a pre-built frob-e2e binary predates it.
successful = (
    summ["exit"] == 0
    and summ["asserts_passed"] > 0
    and summ["asserts_failed"] == 0
    and summ["controls_missed"] == 0
    and summ["refusals_unexpected"] == 0
)
if not successful:
    assert not summ["gates_claimable"] and not any(g["measured_ok"] for g in summ["gates"]), summ
PY
    lint_e2e_log_if_available "$logfile" || exit 1
  done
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
import json, os, signal, sys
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
    sig_name = os.environ.get("STUB_SIGNAL_ON_PER_LOAD", "")
    if sig_name and opt("--out").endswith("stance_per_load.fmission"):
        # Deliver signal to the parent exact_missions.sh process and exit 0 so the
        # test exercises Bash's signal trap overriding a zero foreground command exit.
        os.kill(os.getppid(), getattr(signal, f"SIG{sig_name}"))
        sys.exit(0)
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
        if spec["template"] == "docking" and spec["sets"].get("reading_error") == "5/16":
            if saved["excluded"][0]["refutation"]["worst_case_position_error_lb_m"] != "0":
                refuse("FROB-REF-819", 3, "audited proof does not cover the recorded mission cell")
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
            # Different wire values for the independently checked exclusion cases.
            lb = "1/3" if "packet_arrival" in st or st.get("merge_observations") == "true" else ("1/65" if "gains" in st else "0")
            reason = "merged-observations" if st.get("merge_observations") == "true" else ("late-packet" if "packet_arrival" in st else "observation-overlap")
            bp.write_text(json.dumps({
                "schema": "frob.cert/1", "kind": "alias-pair", "class": "Certified",
                "test_bound": lb,
                "claim": {"kind": "family-exclusion"}, "gain_a": "1", "probe": "5/8",
                "shared_reading": "15/16", "reason": reason,
            }, separators=(",", ":")), encoding="utf-8")
            qp.write_text(json.dumps({"reading_error": st.get("reading_error", "5/16")}, separators=(",", ":")), encoding="utf-8")
            certs.append({"cell_id": "c_ex", "kind": "alias-pair", "bundle_path": str(bp), "query_path": str(qp), "bundle_digest": "c"*64, "verdict": "exclude"})
            exclusion = {"id": "c_ex", "refutation": {"reason": reason, "worst_case_position_error_lb_m": lb}}
            res = {"included": [], "excluded": [exclusion], "undecided": [], "quantifier_echo": "exists-policy-forall-worlds", "certificates": certs}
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
        rec = {}
        if cert["kind"] == "alias-pair":
            bdoc = json.loads(Path(cert["bundle_path"]).read_bytes())
            rec = {"reason": bdoc["reason"], "worst_case_position_error_lb": bdoc["test_bound"]}
        cert.update(merkle_root=cert["bundle_digest"], recomputed=rec)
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
proc = subprocess.run([
    frob_bin, "mission", "synthesize", a["mission"],
    "--out-dir", a["out_dir"], "--key", a["idempotency_key"], "--json", "--no-daemon"
], capture_output=True, text=True)
doc = json.loads(proc.stdout)
is_err = proc.returncode not in (0, 2, 8)
print(json.dumps({"jsonrpc": "2.0", "id": req["id"], "result": {"isError": is_err, "structuredContent": doc}}))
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

if force == "reject" or (
    force != "accept"
    and is_mut
    and not (
        os.environ.get("STUB_VERIFY_PLANT3_ACCEPT") == "1"
        and bpath.name == "plant3_float_dual.frobcert"
    )
):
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
if not is_mut and bpath.name == "ap.frobcert":
    bdoc = json.loads(raw)
    doc["reports"][0]["recomputed_values"] = {
        "reason": bdoc["reason"],
        "worst_case_position_error_lb": bdoc["test_bound"],
    }
print(json.dumps(doc, sort_keys=True, separators=(",", ":")))
sys.exit(0)
PY
  chmod +x "${bindir}/frob" "${bindir}/frob-mcp" "${bindir}/frob-verify"

  # 1a. Normal passing small-scale run, including replay controls and --verify-plants.
  FROB_BIN="${bindir}/frob" \
  FROB_VERIFY_BIN="${bindir}/frob-verify" \
  FROB_MCP_BIN="${bindir}/frob-mcp" \
  E2E_LOGS_ROOT="${logsdir}" \
    bash "$TARGET" --verify-plants --work-dir "${workdir}/small" >"${tmpdir}/small.out" || exit 1

  local latest_stem small_log
  latest_stem="$(cat "${logsdir}/exact_missions/LATEST")" || exit 1
  small_log="${logsdir}/exact_missions/${latest_stem}.ndjson"
  python3 - "$small_log" <<'PY' || exit 1
import hashlib, json, sys
raw = open(sys.argv[1], "rb").read()
objs = [json.loads(ln) for ln in raw.decode("utf-8").splitlines() if ln.strip()]
mut_cmds = [o for o in objs if o.get("event") == "cmd" and o.get("step", "").startswith("mutant_")]
assert len(mut_cmds) == 20, len(mut_cmds)
for o in mut_cmds:
    ev = o["evidence"]
    assert ev["auditor_verdict"] == "reject", o
    assert ev["rule"] in ("finite-game.check-failed", "lp-farkas.separation"), o
acc_cmds = [o for o in objs if o.get("event") == "cmd" and o.get("step", "").startswith("verify_")]
assert acc_cmds and all(o["evidence"].get("auditor_verdict") == "accept" for o in acc_cmds)
summ = objs[-1]
last_nl = raw.rfind(b"\n", 0, len(raw) - 1)
assert summ["event"] == "summary"
assert summ["body_sha256"] == hashlib.sha256(raw[: last_nl + 1]).hexdigest()
assert type(summ.get("exit")) is int and summ["exit"] == 0, summ
assert summ["asserts_failed"] == 0, summ
passed = {o["name"] for o in objs if o.get("event") == "assert" and o["status"] == "pass"}
assert {"retry_dock", "retry_stance", "retry_empty", "retry_cli_to_mcp", "retry_mcp_to_cli",
        "retry_ka099", "retry_ka026", "retry_ka025", "retry_strict_bound",
        "strict_bound_changed", "strict_bound_reason",
        "retry_mcp_strict_bound", "mcp_strict_bound_changed", "mcp_strict_bound_reason",
        "retry_per_load", "retry_per_load_cli_to_mcp", "per_load_four_witnesses",
        "per_load_show_separate_parity", "tampered_per_load", "tampered_per_load_reason",
        "changed_request", "changed_proof", "wrong_endpoint", "wrong_endpoint_reason"} <= passed
assert {o["step"]: o["observed"] for o in objs if o.get("name") == "error_lower_bound_m"} == {
    "dock_ka099": "0", "dock_ka026": "1/65", "dock_ka025": "1/3",
    "dock_merged": "1/3", "mcp_strict_bound": "0", "plant2_merged": "1/3"
}
assert summ["controls_caught"] == 29, summ  # 20 mutations + 3 plants + 6 replay refusals
assert objs[0]["scale"] == "small"
assert not summ["gates_claimable"] and not any(g["measured_ok"] for g in summ["gates"])
PY
  lint_e2e_log_if_available "$small_log" || exit 1

  # 1b. Normal passing full-scale run: summary exit=0 and GATE-AUGUR-07 measured & claimable.
  local full_logs="${tmpdir}/logs_full" full_stem full_log
  mkdir -p "$full_logs"
  E2E_SMALL=0 E2E_QUICK=0 \
  FROB_BIN="${bindir}/frob" \
  FROB_VERIFY_BIN="${bindir}/frob-verify" \
  FROB_MCP_BIN="${bindir}/frob-mcp" \
  E2E_LOGS_ROOT="$full_logs" \
    bash "$TARGET" --verify-plants --work-dir "${workdir}/full" >"${tmpdir}/full.out" || exit 1
  full_stem="$(cat "${full_logs}/exact_missions/LATEST")" || exit 1
  full_log="${full_logs}/exact_missions/${full_stem}.ndjson"
  python3 - "$full_log" <<'PY' || exit 1
import hashlib, json, sys
raw = open(sys.argv[1], "rb").read()
objs = [json.loads(ln) for ln in raw.decode("utf-8").splitlines() if ln.strip()]
last_nl = raw.rfind(b"\n", 0, len(raw) - 1)
summ = objs[-1]
assert objs[0]["scale"] == "full", objs[0]
assert summ["event"] == "summary"
assert summ["body_sha256"] == hashlib.sha256(raw[: last_nl + 1]).hexdigest()
assert type(summ.get("exit")) is int and summ["exit"] == 0, summ
assert summ["asserts_passed"] > 0 and summ["asserts_failed"] == 0, summ
assert summ["controls_caught"] == 29 and summ["controls_missed"] == 0, summ
assert summ["refusals_unexpected"] == 0, summ
assert summ["gates"] == [{"id": "GATE-AUGUR-07", "measured_ok": True, "controls_caught": 29}], summ
assert summ["gates_claimable"] is True, summ
PY
  lint_e2e_log_if_available "$full_log" || exit 1

  # 2a. Early failing run on full scale: rejecting a positive cert -> process exit 1, summary exit 1, no gate claim.
  local rej_rc=0
  E2E_SMALL=0 E2E_QUICK=0 \
  STUB_VERIFY_FORCE="reject" \
  FROB_BIN="${bindir}/frob" \
  FROB_VERIFY_BIN="${bindir}/frob-verify" \
  FROB_MCP_BIN="${bindir}/frob-mcp" \
    bash "$TARGET" --work-dir "${workdir}/neg_reject" --log "${tmpdir}/neg_reject.ndjson" >"${tmpdir}/neg_reject.out" 2>"${tmpdir}/neg_reject.err" || rej_rc=$?
  test "$rej_rc" -eq 1 || exit 1
  python3 - "${tmpdir}/neg_reject.ndjson" <<'PY' || exit 1
import hashlib, json, sys
raw = open(sys.argv[1], "rb").read()
log = [json.loads(line) for line in raw.decode("utf-8").splitlines() if line.strip()]
last_nl = raw.rfind(b"\n", 0, len(raw) - 1)
assert any(r.get("step", "").startswith("verify_dock_inc_") and r.get("status") == "fail" for r in log)
summ = log[-1]
assert summ["event"] == "summary"
assert summ["body_sha256"] == hashlib.sha256(raw[: last_nl + 1]).hexdigest()
assert type(summ.get("exit")) is int and summ["exit"] == 1, summ
assert not summ["gates_claimable"] and not any(g["measured_ok"] for g in summ["gates"]), summ
PY
  lint_e2e_log_if_available "${tmpdir}/neg_reject.ndjson" || exit 1

  # 2b. Late failing run on full scale AFTER 26 earlier negative controls passed:
  #     missing Plant 3 at the end must emit summary exit=1 and measured_ok=false / gates_claimable=false.
  local late_rc=0
  E2E_SMALL=0 E2E_QUICK=0 \
  STUB_VERIFY_PLANT3_ACCEPT=1 \
  FROB_BIN="${bindir}/frob" \
  FROB_VERIFY_BIN="${bindir}/frob-verify" \
  FROB_MCP_BIN="${bindir}/frob-mcp" \
    bash "$TARGET" --verify-plants --work-dir "${workdir}/late_fail" --log "${tmpdir}/late_fail.ndjson" >"${tmpdir}/late_fail.out" 2>"${tmpdir}/late_fail.err" || late_rc=$?
  test "$late_rc" -eq 1 || exit 1
  python3 - "${tmpdir}/late_fail.ndjson" <<'PY' || exit 1
import hashlib, json, sys
raw = open(sys.argv[1], "rb").read()
log = [json.loads(line) for line in raw.decode("utf-8").splitlines() if line.strip()]
last_nl = raw.rfind(b"\n", 0, len(raw) - 1)
summ = log[-1]
assert log[0]["scale"] == "full"
assert summ["event"] == "summary"
assert summ["body_sha256"] == hashlib.sha256(raw[: last_nl + 1]).hexdigest()
assert type(summ.get("exit")) is int and summ["exit"] == 1, summ
assert summ["controls_caught"] == 28 and summ["controls_missed"] == 1 and summ["asserts_failed"] == 1, summ
assert summ["gates"] == [{"id": "GATE-AUGUR-07", "measured_ok": False, "controls_caught": 28}], summ
assert summ["gates_claimable"] is False, summ
PY
  lint_e2e_log_if_available "${tmpdir}/late_fail.ndjson" || exit 1

  # 3a. E2E_PLANT_FAILURE for all 3 declared plants on full scale -> exit 1, summary exit 1,
  #     plant-named failed assert, 0 unrelated fails, and no gate claim.
  local p
  for p in losing-as-winning merged-observations float-rounded-dual; do
    local plogs="${tmpdir}/plogs_${p}" prc=0 pstem plog
    mkdir -p "$plogs"
    E2E_SMALL=0 E2E_QUICK=0 \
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
import hashlib, json, sys
raw = open(sys.argv[1], "rb").read()
objs = [json.loads(ln) for ln in raw.decode("utf-8").splitlines() if ln.strip()]
plant = sys.argv[2]
failed = [o for o in objs if o.get("event") == "assert" and o.get("status") == "fail"]
unrelated = [o for o in failed if plant not in (o.get("name") or "")]
assert len(failed) >= 1, f"{plant}: expected >=1 failed assert"
assert len(unrelated) == 0, f"{plant}: unrelated failed asserts: {unrelated}"
last_nl = raw.rfind(b"\n", 0, len(raw) - 1)
summ = objs[-1]
assert summ["event"] == "summary"
assert summ["body_sha256"] == hashlib.sha256(raw[: last_nl + 1]).hexdigest()
assert type(summ.get("exit")) is int and summ["exit"] == 1, f"{plant}: {summ}"
assert not summ["gates_claimable"] and not any(g["measured_ok"] for g in summ["gates"]), f"{plant}: {summ}"
PY
    lint_e2e_log_if_available "$plog" || exit 1
  done

  # 3b. Unknown E2E_PLANT_FAILURE -> harness exit 2, summary exit 2, no gate claim.
  local unk_rc=0
  E2E_SMALL=0 E2E_QUICK=0 \
  E2E_PLANT_FAILURE="unknown-plant" \
  FROB_BIN="${bindir}/frob" \
  FROB_VERIFY_BIN="${bindir}/frob-verify" \
  FROB_MCP_BIN="${bindir}/frob-mcp" \
    bash "$TARGET" --work-dir "${workdir}/plant_unknown" --log "${tmpdir}/plant_unknown.ndjson" >"${tmpdir}/plant_unknown.out" 2>"${tmpdir}/plant_unknown.err" || unk_rc=$?
  test "$unk_rc" -eq 2 || exit 1
  python3 - "${tmpdir}/plant_unknown.ndjson" <<'PY' || exit 1
import hashlib, json, sys
raw = open(sys.argv[1], "rb").read()
objs = [json.loads(ln) for ln in raw.decode("utf-8").splitlines() if ln.strip()]
last_nl = raw.rfind(b"\n", 0, len(raw) - 1)
summ = objs[-1]
assert summ["event"] == "summary"
assert summ["body_sha256"] == hashlib.sha256(raw[: last_nl + 1]).hexdigest()
assert type(summ.get("exit")) is int and summ["exit"] == 2, summ
assert summ["gates"] == [] and summ["gates_claimable"] is False, summ
PY
  lint_e2e_log_if_available "${tmpdir}/plant_unknown.ndjson" || exit 1

  # 4. Signal interrupts (TERM, INT, HUP) mid-run on full scale AFTER replay negative controls
  #    already passed (controls_caught == 4) -> process exit 2, summary exit 2, measured_ok=false,
  #    gates_claimable=false, even when the interrupted foreground command itself exited 0.
  local sig
  for sig in TERM INT HUP; do
    local slogs="${tmpdir}/slogs_${sig}" src=0 sstem slog
    mkdir -p "$slogs"
    E2E_SMALL=0 E2E_QUICK=0 \
    STUB_SIGNAL_ON_PER_LOAD="$sig" \
    E2E_LOGS_ROOT="$slogs" \
    FROB_BIN="${bindir}/frob" \
    FROB_VERIFY_BIN="${bindir}/frob-verify" \
    FROB_MCP_BIN="${bindir}/frob-mcp" \
      bash "$TARGET" --work-dir "${workdir}/sig_${sig}" >"${tmpdir}/sig_${sig}.out" 2>"${tmpdir}/sig_${sig}.err" || src=$?
    test "$src" -eq 2 || {
      printf 'FAIL signal[%s]: expected rc=2 got rc=%s\n' "$sig" "$src" >&2
      exit 1
    }
    sstem="$(cat "${slogs}/exact_missions/LATEST")" || exit 1
    slog="${slogs}/exact_missions/${sstem}.ndjson"
    python3 - "$slog" "$sig" <<'PY' || exit 1
import hashlib, json, sys
raw = open(sys.argv[1], "rb").read()
sig = sys.argv[2]
objs = [json.loads(ln) for ln in raw.decode("utf-8").splitlines() if ln.strip()]
last_nl = raw.rfind(b"\n", 0, len(raw) - 1)
summ = objs[-1]
assert objs[0]["scale"] == "full", f"{sig}: {objs[0]}"
assert summ["event"] == "summary", f"{sig}: {summ}"
assert summ["body_sha256"] == hashlib.sha256(raw[: last_nl + 1]).hexdigest()
assert type(summ.get("exit")) is int and summ["exit"] == 2, f"{sig}: {summ}"
assert summ["controls_caught"] == 4, f"{sig}: {summ}"
assert summ["gates"] == [{"id": "GATE-AUGUR-07", "measured_ok": False, "controls_caught": 4}], f"{sig}: {summ}"
assert summ["gates_claimable"] is False, f"{sig}: {summ}"
PY
    lint_e2e_log_if_available "$slog" || exit 1
  done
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
