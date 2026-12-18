#!/usr/bin/env bash
# e2e: bead=BD-024 milestone=M0 labels=chronicle,referee,verb:sim.run seed=1 timeout_s=300 needs=cpu
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"
e2e_init sim_run_referee_g1 BD-024 "$@"

if [ "${E2E_DRY_RUN:-0}" = "1" ] || [ ! -x "${FROB_BIN}" ]; then
  e2e_skip "A built frob is required for the G1 referee rollout"
  exit 77
fi
bin="$(cd "$(dirname "${FROB_BIN}")" && pwd)/$(basename "${FROB_BIN}")"
expected_receipt="sr:$(tr -d '[:space:]' < "${E2E_REPO_ROOT}/receipts/HEAD")"
store="${E2E_SCRATCH_DIR}/ledger.db"

log_call_record() {
  local label="$1" build_class="$2" mode="$3" file="$4" code="$5"
  e2e_cmd --name "record_${label}" -- python3 -c '
import json, pathlib, sys
label, build_class, mode, path, code = sys.argv[1:]
doc = json.loads(pathlib.Path(path).read_text(encoding="utf-8"))
ev = doc.get("evidence") or {}
res = doc.get("result") or {}
ref = doc.get("refusal") or {}
findings = res.get("findings") or []
first_chunk = next((f.get("chunk") for f in findings if isinstance(f, dict) and f.get("code") == "digest-mismatch"), None)
print(json.dumps({
    "label": label,
    "build_class": build_class,
    "mode": mode,
    "exit": int(code),
    "stack_receipt": ev.get("stack_receipt"),
    "stack_dev": bool(ev.get("stack_dev", False)),
    "run": res.get("run"),
    "trace": res.get("trace"),
    "reproduced": res.get("reproduced"),
    "idempotent_replay": bool(doc.get("idempotent_replay", False)),
    "refusal_code": ref.get("code"),
    "first_differing_chunk": first_chunk,
}, sort_keys=True))
' "${label}" "${build_class}" "${mode}" "${file}" "${code}"
}

check_ledger_counts() {
  local name="$1" db_path="$2" exp_runs="$3" exp_episodes="$4" exp_execs="$5" exp_metas="$6"
  shift 6
  e2e_cmd --name "${name}" -- python3 -c '
import json, pathlib, sqlite3, sys
store, *specs = sys.argv[1:]
def key(table, value):
    return f"frob/v0/{table}/{value.encode().hex()}"
with sqlite3.connect(pathlib.Path(store).absolute().as_uri() + "?mode=ro", uri=True) as db:
    def count(table, kind):
        return db.execute(f"select count(*) from {table} where name like ?", (f"frob/v0/{kind}/%",)).fetchone()[0]
    def has(table, name):
        return db.execute(f"select count(*) from {table} where name = ?", (name,)).fetchone()[0] == 1
    checks = []
    for spec in specs:
        kind, value = spec.split(":", 1)
        tbl = {"run": "scenarios", "execution": "scenarios", "episode": "constraints"}[kind]
        checks.append(has(tbl, key(kind, value)))
    print(json.dumps({
        "run": count("scenarios", "run"),
        "episode": count("constraints", "episode"),
        "execution": count("scenarios", "execution"),
        "meta": count("requirements", "meta"),
        "keyed_rows": all(checks),
    }, sort_keys=True))
' "${db_path}" "$@"
  e2e_assert_json "${name}_run_rows" /run "${exp_runs}"
  e2e_assert_json "${name}_episode_rows" /episode "${exp_episodes}"
  e2e_assert_json "${name}_execution_rows" /execution "${exp_execs}"
  e2e_assert_json "${name}_meta_rows" /meta "${exp_metas}"
  e2e_assert_json "${name}_expected_keys" /keyed_rows true
}

e2e_step original "Run the built-in G1 for two seconds and check the pinned oracle"
e2e_cmd --name original --expect-exit 0,2 -- env -i "FROB_STORE=${store}" \
  "${bin}" sim run g1 --tier referee --seconds 2 --key run-m0 --json
first="${E2E_LAST_STDOUT}"
first_exit="${E2E_LAST_EXIT}"
e2e_assert_eq envelope_count "$(jq -rs length "${first}")" 1
e2e_assert_json clean_receipt /evidence/stack_receipt "${expected_receipt}"
e2e_assert_eq clean_stack_dev "$(jq -r '.evidence.stack_dev // "absent"' "${first}")" absent
e2e_assert_json fd_oracle /result/oracle_match equal
e2e_assert_json rollout_oracle /result/rollout_match equal
e2e_assert_json steps /result/steps 960
e2e_assert_json seed /evidence/seed 0
e2e_assert_json first_not_reproduced /result/reproduced false
e2e_assert_eq first_not_replay "$(jq -r '.idempotent_replay // "absent"' "${first}")" absent
for flag in execution_authorized hardware_safety_signoff sim_to_real_certified; do
  e2e_assert_json "${flag}" "/result/${flag}" false
done
e2e_assert_digest_eq forward_digest "$(e2e_get /result/t0/forward_dynamics_digest)" \
  "$(e2e_get /result/oracle_fd_digest)"
e2e_assert_digest_eq rollout_digest "$(e2e_get /result/final_state_digest)" \
  "$(e2e_get /result/oracle_rollout_digest)"
e2e_assert_num com_drop "$(e2e_get /result/t0/com_drop_m)" lt 0 m
e2e_assert_num vertical_momentum "$(e2e_get /result/t0/vertical_momentum_kg_m_s)" lt 0 kg-m/s
e2e_assert_num wall_per_sim_second "$(e2e_get /result/wall_s_per_sim_s)" ge 0 s/s
run="$(e2e_get /result/run)"
trace="$(e2e_get /result/trace)"
log_call_record original clean original "${first}" "${first_exit}"

e2e_step idempotent_replay "Repeat the same key on the same clean binary and confirm original receipt"
e2e_cmd --name idempotent_replay --expect-exit 0,2 -- env -i "FROB_STORE=${store}" \
  "${bin}" sim run g1 --tier referee --seconds 2 --key run-m0 --json
replay_out="${E2E_LAST_STDOUT}"
replay_exit="${E2E_LAST_EXIT}"
e2e_assert_json replay_flag /idempotent_replay true
e2e_assert_json replay_run /result/run "${run}"
e2e_assert_json replay_trace /result/trace "${trace}"
e2e_assert_json replay_reproduced /result/reproduced false
e2e_assert_eq replay_stack_dev "$(jq -r '.evidence.stack_dev // "absent"' "${replay_out}")" absent
log_call_record idempotent_replay clean idempotent-replay "${replay_out}" "${replay_exit}"

e2e_step reproduce "Replay the recorded argv in a fresh clean process under env -i with a fresh key"
argv=()
while IFS= read -r -d '' arg; do argv+=("${arg}"); done \
  < <(jq -j '.result.recorded_command[] | . + "\u0000"' "${first}")
e2e_assert_eq executable "${argv[0]}" frob
e2e_cmd --name reproduce --expect-exit 0,2 -- env -i "FROB_STORE=${store}" \
  "${bin}" "${argv[@]:1}" --key run-m0-reexec
reprod_out="${E2E_LAST_STDOUT}"
reprod_exit="${E2E_LAST_EXIT}"
e2e_assert_json original_run /result/run "${run}"
e2e_assert_json reproduced /result/reproduced true
e2e_assert_eq reproduced_stack_dev "$(jq -r '.evidence.stack_dev // "absent"' "${reprod_out}")" absent
e2e_assert_eq reproduced_not_replay "$(jq -r '.idempotent_replay // "absent"' "${reprod_out}")" absent
e2e_assert_digest_eq identical_final "$(e2e_get /result/final_state_digest)" \
  "$(e2e_get --file "${first}" /result/final_state_digest)"
e2e_assert_eq identical_chunks "$(jq -cS '.result.chunks' "${reprod_out}")" \
  "$(jq -cS '.result.chunks' "${first}")"
reproduced_trace="$(e2e_get /result/trace)"
e2e_assert_eq fresh_trace "$([ "${reproduced_trace}" != "${trace}" ] && printf true || printf false)" true
log_call_record reproduce clean fresh-reexec "${reprod_out}" "${reprod_exit}"

e2e_step refusals "Check typed admission, conflict, and default-build refusals before writes"
e2e_expect_refusal FROB-REF-724 5 -- env -i "FROB_STORE=${store}" \
  "${bin}" sim run g1 --tier batch-cpu --key run-m0-tier --json
e2e_expect_refusal FROB-REF-802 3 -- env -i "FROB_STORE=${store}" \
  "${bin}" sim run g1 --tier refere --key run-m0-typo --json
e2e_assert_json typo_pointer /refusal/pointer /tier
e2e_expect_refusal FROB-REF-802 3 -- env -i "FROB_STORE=${store}" \
  "${bin}" sim run g1 --tier referee --seconds 0.01 --key run-m0-seconds --json
e2e_assert_json seconds_pointer /refusal/pointer /seconds
e2e_expect_refusal FROB-REF-803 7 -- env -i "FROB_STORE=${store}" \
  "${bin}" sim run g1 --tier referee --seconds 1 --key run-m0 --json
e2e_assert_json conflict_pointer /refusal/pointer /idempotency_key
log_call_record key_conflict clean key-conflict "${E2E_LAST_STDOUT}" "${E2E_LAST_EXIT}"

if [ -n "${FROB_DEFAULT_BIN:-}" ] && [ -x "${FROB_DEFAULT_BIN}" ]; then
  default_bin="$(cd "$(dirname "${FROB_DEFAULT_BIN}")" && pwd)/$(basename "${FROB_DEFAULT_BIN}")"
  default_store="${E2E_SCRATCH_DIR}/default_refused.db"
  e2e_expect_refusal FROB-REF-790 5 -- env -i "FROB_STORE=${default_store}" \
    "${default_bin}" sim run g1 --tier referee --seconds 2 --key run-m0-default --json
  e2e_assert_json default_ref_pointer /refusal/pointer foundation/referee/compiled
  e2e_assert_eq default_no_store "$([ ! -e "${default_store}" ] && printf true || printf false)" true
  log_call_record default_refusal default default-refusal "${E2E_LAST_STDOUT}" "${E2E_LAST_EXIT}"
else
  e2e_skip "Set FROB_DEFAULT_BIN to verify the default-build FROB-REF-790 refusal alongside the referee run"
fi

e2e_step ledger "Count the committed run, episode, execution, and meta rows"
check_ledger_counts ledger_rows "${store}" 1 1 2 2 \
  "run:${run}" "episode:${run}/0/0" "execution:${trace}" "execution:${reproduced_trace}"

e2e_step stack_dev_matrix "Run clean and dev referee binaries at the same receipt in both writer orders"
if [ -n "${FROB_DEV_BIN:-}" ] && [ -x "${FROB_DEV_BIN}" ]; then
  dev_bin="$(cd "$(dirname "${FROB_DEV_BIN}")" && pwd)/$(basename "${FROB_DEV_BIN}")"

  # Order A: clean writes first, then dev repeats same key (890), writes fresh key (distinct run),
  # repeats dev->dev (890 on same key and fresh key), then clean re-opens store unpoisoned.
  store_c2d="${E2E_SCRATCH_DIR}/ledger_clean_to_dev.db"
  e2e_cmd --name order_a_clean_first --expect-exit 0,2 -- env -i "FROB_STORE=${store_c2d}" \
    "${bin}" sim run g1 --tier referee --seconds 2 --key order-a-k1 --json
  oa_clean1="${E2E_LAST_STDOUT}"
  oa_clean1_exit="${E2E_LAST_EXIT}"
  e2e_assert_json oa_clean1_receipt /evidence/stack_receipt "${expected_receipt}"
  e2e_assert_eq oa_clean1_dev "$(jq -r '.evidence.stack_dev // "absent"' "${oa_clean1}")" absent
  e2e_assert_json oa_clean1_oracle /result/oracle_match equal
  e2e_assert_json oa_clean1_rollout /result/rollout_match equal
  e2e_assert_json oa_clean1_steps /result/steps 960
  e2e_assert_json oa_clean1_reproduced /result/reproduced false
  oa_run_clean="$(e2e_get /result/run)"
  oa_trace_clean1="$(e2e_get /result/trace)"
  log_call_record oa_clean1 clean original "${oa_clean1}" "${oa_clean1_exit}"

  e2e_expect_refusal FROB-REF-890 3 -- env -i "FROB_STORE=${store_c2d}" \
    "${dev_bin}" sim run g1 --tier referee --seconds 2 --key order-a-k1 --json
  e2e_assert_json oa_c2d_pointer /refusal/pointer /evidence/stack_receipt
  e2e_assert_json oa_c2d_observed /refusal/observed "${expected_receipt}"
  e2e_assert_json oa_c2d_required /refusal/required "${expected_receipt}"
  e2e_assert_json oa_c2d_dev_flag /evidence/stack_dev true
  e2e_assert_repairs_order oa_c2d_repairs "result.revalidate,rerun,present-separately"
  log_call_record oa_c2d_same_key dev cross-stack-replay "${E2E_LAST_STDOUT}" "${E2E_LAST_EXIT}"

  e2e_cmd --name order_a_dev_fresh --expect-exit 0,2 -- env -i "FROB_STORE=${store_c2d}" \
    "${dev_bin}" sim run g1 --tier referee --seconds 2 --key order-a-k2 --json
  oa_dev1="${E2E_LAST_STDOUT}"
  oa_dev1_exit="${E2E_LAST_EXIT}"
  e2e_assert_json oa_dev1_receipt /evidence/stack_receipt "${expected_receipt}"
  e2e_assert_json oa_dev1_dev_flag /evidence/stack_dev true
  e2e_assert_json oa_dev1_oracle /result/oracle_match equal
  e2e_assert_json oa_dev1_rollout /result/rollout_match equal
  e2e_assert_json oa_dev1_steps /result/steps 960
  e2e_assert_json oa_dev1_reproduced /result/reproduced false
  oa_run_dev="$(e2e_get /result/run)"
  oa_trace_dev1="$(e2e_get /result/trace)"
  e2e_assert_eq oa_distinct_runs "$([ "${oa_run_dev}" != "${oa_run_clean}" ] && printf true || printf false)" true
  log_call_record oa_dev1 dev original "${oa_dev1}" "${oa_dev1_exit}"

  e2e_expect_refusal FROB-REF-890 3 -- env -i "FROB_STORE=${store_c2d}" \
    "${dev_bin}" sim run g1 --tier referee --seconds 2 --key order-a-k2 --json
  e2e_assert_json oa_d2d_key_dev /evidence/stack_dev true
  e2e_assert_repairs_order oa_d2d_key_repairs "result.revalidate,rerun,present-separately"
  log_call_record oa_d2d_same_key dev cross-stack-replay "${E2E_LAST_STDOUT}" "${E2E_LAST_EXIT}"

  e2e_expect_refusal FROB-REF-890 3 -- env -i "FROB_STORE=${store_c2d}" \
    "${dev_bin}" sim run g1 --tier referee --seconds 2 --key order-a-k3 --json
  e2e_assert_json oa_d2d_fresh_dev /evidence/stack_dev true
  e2e_assert_repairs_order oa_d2d_fresh_repairs "result.revalidate,rerun,present-separately"
  log_call_record oa_d2d_fresh dev dev-to-dev-fresh "${E2E_LAST_STDOUT}" "${E2E_LAST_EXIT}"

  e2e_cmd --name order_a_clean_reopen_replay --expect-exit 0,2 -- env -i "FROB_STORE=${store_c2d}" \
    "${bin}" sim run g1 --tier referee --seconds 2 --key order-a-k1 --json
  oa_clean_replay="${E2E_LAST_STDOUT}"
  e2e_assert_json oa_clean_replay_flag /idempotent_replay true
  e2e_assert_json oa_clean_replay_run /result/run "${oa_run_clean}"
  e2e_assert_json oa_clean_replay_trace /result/trace "${oa_trace_clean1}"
  e2e_assert_eq oa_clean_replay_dev "$(jq -r '.evidence.stack_dev // "absent"' "${oa_clean_replay}")" absent
  log_call_record oa_clean_reopen_replay clean idempotent-replay "${oa_clean_replay}" "${E2E_LAST_EXIT}"

  e2e_cmd --name order_a_clean_reexec --expect-exit 0,2 -- env -i "FROB_STORE=${store_c2d}" \
    "${bin}" sim run g1 --tier referee --seconds 2 --key order-a-k4 --json
  oa_clean2="${E2E_LAST_STDOUT}"
  e2e_assert_json oa_clean2_run /result/run "${oa_run_clean}"
  e2e_assert_json oa_clean2_reproduced /result/reproduced true
  e2e_assert_eq oa_clean2_dev "$(jq -r '.evidence.stack_dev // "absent"' "${oa_clean2}")" absent
  oa_trace_clean2="$(e2e_get /result/trace)"
  e2e_assert_eq oa_clean2_fresh_trace "$([ "${oa_trace_clean2}" != "${oa_trace_clean1}" ] && printf true || printf false)" true
  log_call_record oa_clean2 clean fresh-reexec "${oa_clean2}" "${E2E_LAST_EXIT}"

  check_ledger_counts ledger_clean_to_dev "${store_c2d}" 2 2 3 3 \
    "run:${oa_run_clean}" "run:${oa_run_dev}" \
    "episode:${oa_run_clean}/0/0" "episode:${oa_run_dev}/0/0" \
    "execution:${oa_trace_clean1}" "execution:${oa_trace_dev1}" "execution:${oa_trace_clean2}"

  # Order B: dev writes first, clean repeats same key (890), dev repeats same key (890),
  # then two clean processes under env -i run with distinct keys and reproduce cleanly.
  store_d2c="${E2E_SCRATCH_DIR}/ledger_dev_to_clean.db"
  e2e_cmd --name order_b_dev_first --expect-exit 0,2 -- env -i "FROB_STORE=${store_d2c}" \
    "${dev_bin}" sim run g1 --tier referee --seconds 2 --key order-b-k1 --json
  ob_dev1="${E2E_LAST_STDOUT}"
  ob_dev1_exit="${E2E_LAST_EXIT}"
  e2e_assert_json ob_dev1_receipt /evidence/stack_receipt "${expected_receipt}"
  e2e_assert_json ob_dev1_dev_flag /evidence/stack_dev true
  e2e_assert_json ob_dev1_oracle /result/oracle_match equal
  e2e_assert_json ob_dev1_rollout /result/rollout_match equal
  e2e_assert_json ob_dev1_steps /result/steps 960
  e2e_assert_json ob_dev1_reproduced /result/reproduced false
  ob_run_dev="$(e2e_get /result/run)"
  ob_trace_dev1="$(e2e_get /result/trace)"
  log_call_record ob_dev1 dev original "${ob_dev1}" "${ob_dev1_exit}"

  e2e_expect_refusal FROB-REF-890 3 -- env -i "FROB_STORE=${store_d2c}" \
    "${bin}" sim run g1 --tier referee --seconds 2 --key order-b-k1 --json
  e2e_assert_json ob_d2c_pointer /refusal/pointer /evidence/stack_receipt
  e2e_assert_json ob_d2c_observed /refusal/observed "${expected_receipt}"
  e2e_assert_json ob_d2c_required /refusal/required "${expected_receipt}"
  e2e_assert_eq ob_d2c_dev "$(jq -r '.evidence.stack_dev // "absent"' "${E2E_LAST_STDOUT}")" absent
  e2e_assert_repairs_order ob_d2c_repairs "result.revalidate,rerun,present-separately"
  log_call_record ob_d2c_same_key clean cross-stack-replay "${E2E_LAST_STDOUT}" "${E2E_LAST_EXIT}"

  e2e_expect_refusal FROB-REF-890 3 -- env -i "FROB_STORE=${store_d2c}" \
    "${dev_bin}" sim run g1 --tier referee --seconds 2 --key order-b-k1 --json
  e2e_assert_json ob_d2d_key_dev /evidence/stack_dev true
  log_call_record ob_d2d_same_key dev cross-stack-replay "${E2E_LAST_STDOUT}" "${E2E_LAST_EXIT}"

  e2e_cmd --name order_b_clean_first --expect-exit 0,2 -- env -i "FROB_STORE=${store_d2c}" \
    "${bin}" sim run g1 --tier referee --seconds 2 --key order-b-k2 --json
  ob_clean1="${E2E_LAST_STDOUT}"
  ob_clean1_exit="${E2E_LAST_EXIT}"
  e2e_assert_json ob_clean1_receipt /evidence/stack_receipt "${expected_receipt}"
  e2e_assert_eq ob_clean1_dev "$(jq -r '.evidence.stack_dev // "absent"' "${ob_clean1}")" absent
  e2e_assert_json ob_clean1_reproduced /result/reproduced false
  ob_run_clean="$(e2e_get /result/run)"
  ob_trace_clean1="$(e2e_get /result/trace)"
  e2e_assert_eq ob_distinct_runs "$([ "${ob_run_clean}" != "${ob_run_dev}" ] && printf true || printf false)" true
  log_call_record ob_clean1 clean original "${ob_clean1}" "${ob_clean1_exit}"

  e2e_cmd --name order_b_clean_second --expect-exit 0,2 -- env -i "FROB_STORE=${store_d2c}" \
    "${bin}" sim run g1 --tier referee --seconds 2 --key order-b-k3 --json
  ob_clean2="${E2E_LAST_STDOUT}"
  e2e_assert_json ob_clean2_run /result/run "${ob_run_clean}"
  e2e_assert_json ob_clean2_reproduced /result/reproduced true
  e2e_assert_eq ob_clean2_dev "$(jq -r '.evidence.stack_dev // "absent"' "${ob_clean2}")" absent
  ob_trace_clean2="$(e2e_get /result/trace)"
  e2e_assert_eq ob_clean2_fresh_trace "$([ "${ob_trace_clean2}" != "${ob_trace_clean1}" ] && printf true || printf false)" true
  log_call_record ob_clean2 clean fresh-reexec "${ob_clean2}" "${E2E_LAST_EXIT}"

  e2e_cmd --name order_b_clean_replay --expect-exit 0,2 -- env -i "FROB_STORE=${store_d2c}" \
    "${bin}" sim run g1 --tier referee --seconds 2 --key order-b-k2 --json
  ob_clean_replay="${E2E_LAST_STDOUT}"
  e2e_assert_json ob_clean_replay_flag /idempotent_replay true
  e2e_assert_json ob_clean_replay_trace /result/trace "${ob_trace_clean1}"
  e2e_assert_eq ob_clean_replay_dev "$(jq -r '.evidence.stack_dev // "absent"' "${ob_clean_replay}")" absent
  log_call_record ob_clean_replay clean idempotent-replay "${ob_clean_replay}" "${E2E_LAST_EXIT}"

  check_ledger_counts ledger_dev_to_clean "${store_d2c}" 2 2 3 3 \
    "run:${ob_run_dev}" "run:${ob_run_clean}" \
    "episode:${ob_run_dev}/0/0" "episode:${ob_run_clean}/0/0" \
    "execution:${ob_trace_dev1}" "execution:${ob_trace_clean1}" "execution:${ob_trace_clean2}"
else
  e2e_skip "Set FROB_DEV_BIN to the RCH-built FROB_STACK_DEV=1 referee binary to verify the clean/dev stack matrix"
fi

e2e_step perturb "Run the conformance-only one-ULP control"
if [ -n "${FROB_BIN_CONFORMANCE:-}" ] && [ -x "${FROB_BIN_CONFORMANCE}" ]; then
  e2e_cmd --name perturb --expect-exit 2 -- env -i "FROB_STORE=${store}" \
    "${FROB_BIN_CONFORMANCE}" sim run g1 --tier referee --seconds 2 --key run-m0-perturb --perturb-ulp q0 --json
  e2e_assert_json perturbed_fd /result/oracle_match different
  e2e_assert_json perturbed_rollout /result/rollout_match different
  e2e_assert_eq distinct_perturbed_run "$([ "$(e2e_get /result/run)" != "${run}" ] && printf true || printf false)" true
  e2e_assert_eq distinct_perturbed_digest "$([ "$(e2e_get /result/final_state_digest)" != "$(e2e_get --file "${first}" /result/final_state_digest)" ] && printf true || printf false)" true
  log_call_record perturb clean perturb "${E2E_LAST_STDOUT}" "${E2E_LAST_EXIT}"
else
  e2e_skip "Set FROB_BIN_CONFORMANCE to the centrally built one-ULP control binary"
fi
e2e_skip "BD-023 supplies the MCP stdio parity call and the third execution row"
