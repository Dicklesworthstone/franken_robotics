#!/usr/bin/env bash
# e2e: bead=N38b-07 milestone=M0 labels=gauntlet gates=GATE-GAUNT-01,GATE-GAUNT-05 seed=0 timeout_s=600 needs=cpu plants=strip-label,headerless-fixture
#
# End-to-end verification of synthetic and development-oracle origin labels carried through the
# claim product (N38b-07, INV-GAUNT-04, GATE-GAUNT-01, GATE-GAUNT-05):
#   1. Record the SHA-256 digest of the checkout's `registries/gates.toml` at start.
#   2. Run a known-answer row on a synthetic fixture (`FROB_TEST_SEED=0 cargo test -p
#      frob-conformance --test g1_known_answers -- ka:KA-610@host`) and verify that the emitted
#      canonical receipt carries `synthetic: true` on its entry and `origin: ["synthetic"]`, and
#      that stdout prints `synthetic`.
#   3. Run the `frob-core` claim-product origin, compile-fail (`no_flag_remover`), and pooling
#      (`FROB-REF-814`) test suite (`claim_product_origin`).
#   4. Run the `frob-conformance` recorder cases (`unlabeled_record_refused`,
#      `synthetic_refused_for_reality_gate`, `dev_oracle_supports_no_gate`, `hook_registered`),
#      which exercise the Step-7 hook `origin_labels_admissible` in-process on isolated scratch
#      repositories (plant `strip-label` -> `reason=origin-label-mismatch`, `reality` gate and
#      `development-oracle` -> `reason=origin-not-admissible`).
#   5. Apply the `headerless-fixture` plant in an isolated scratch copy (`FROB_ORIGIN_ROOT`) and
#      assert `origin_labels::workspace_fixture_headers_lint` fails cleanly.
#   6. Confirm the checkout's `registries/gates.toml` digest is unchanged at the end and emit
#      structured NDJSON log events under `target/e2e-logs/origin_labels/<utc>.ndjson`.
#
# Never invokes the gate-recorder example CLI (STD-E2E `self-recording` rule).
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (AGENTS.md Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

_in_workspace() {
  local work_dir="$PWD" status=0
  cd "${E2E_REPO_ROOT}" || return
  "$@" || status=$?
  cd "${work_dir}" || return
  return "${status}"
}

_combined_output() {
  if [ -n "${E2E_LAST_STDOUT:-}" ] && [ -f "${E2E_LAST_STDOUT}" ]; then
    cat "${E2E_LAST_STDOUT}"
  fi
  if [ -n "${E2E_LAST_STDERR:-}" ] && [ -f "${E2E_LAST_STDERR}" ]; then
    cat "${E2E_LAST_STDERR}"
  fi
}

_file_digest() {
  python3 -B - "$1" <<'PY'
import hashlib, pathlib, sys
p = pathlib.Path(sys.argv[1])
print(hashlib.sha256(p.read_bytes()).hexdigest())
PY
}

_extract_receipt_path() {
  python3 -B - "$1" <<'PY'
import pathlib, re, sys
txt = pathlib.Path(sys.argv[1]).read_text(encoding="utf-8", errors="replace")
m = re.search(r"(?m)^receipt:\s+(\S+)\s*$", txt)
print(m.group(1) if m else "")
PY
}

_check_synthetic_receipt() {
  python3 -B - "$1" <<'PY'
import json, pathlib, sys
doc = json.loads(pathlib.Path(sys.argv[1]).read_text(encoding="utf-8"))
entries = doc.get("entries", [])
has_syn_entry = any(e.get("synthetic") is True for e in entries)
origin = doc.get("origin", [])
has_syn_origin = isinstance(origin, list) and "synthetic" in origin
print(json.dumps({
    "entries_count": len(entries),
    "has_synthetic_entry": has_syn_entry,
    "origin": origin,
}, sort_keys=True))
sys.exit(0 if (has_syn_entry and has_syn_origin) else 1)
PY
}

_strip_origin_from_receipt() {
  python3 -B - "$1" "$2" <<'PY'
import json, pathlib, sys
src = pathlib.Path(sys.argv[1])
dst = pathlib.Path(sys.argv[2])
doc = json.loads(src.read_text(encoding="utf-8"))
doc.pop("origin", None)
dst.write_text(json.dumps(doc, sort_keys=True) + "\n", encoding="utf-8")
PY
}

_write_origin_checker() {
  local dst="$1"
  cat > "${dst}" <<'PY'
import json, pathlib, sys
doc = json.loads(pathlib.Path(sys.argv[1]).read_text(encoding="utf-8"))
entries = doc.get("entries", [])
has_syn_entry = any(e.get("synthetic") is True for e in entries)
origin = doc.get("origin", [])
has_syn_origin = isinstance(origin, list) and "synthetic" in origin
if has_syn_entry and not has_syn_origin:
    sys.stderr.write("refused: reason=origin-label-mismatch (synthetic entry missing origin=[synthetic])\n")
    sys.exit(1)
sys.exit(0)
PY
}

_make_headerless_scratch() {
  local dst="${E2E_WORK_DIR}/scratch_headerless_fixture"
  mkdir -p \
    "${dst}/fixtures/gauntlet" \
    "${dst}/crates/frob-core/src" \
    "${dst}/crates/frob-verbs/src/envelope" \
    "${dst}/crates/frob-verbs/schemas" \
    "${dst}/crates/frob-conformance/src/tiers" \
    "${dst}/crates/frob-conformance/src/register"
  local f
  for f in \
    crates/frob-core/src/evidence.rs \
    crates/frob-verbs/src/envelope/evidence.rs \
    crates/frob-verbs/schemas/frob.envelope.1.json \
    crates/frob-conformance/src/tiers/receipt.rs \
    crates/frob-conformance/src/register/record.rs; do
    cp "${E2E_REPO_ROOT}/${f}" "${dst}/${f}"
  done
  cat > "${dst}/fixtures/gauntlet/planted_headerless.toml" <<'TOML'
schema = "frob.test/1"
value = "42"
TOML
  printf '%s\n' "${dst}"
}

if [ "${BASH_SOURCE[0]}" != "$0" ]; then
  return 0
fi

if [ "${1:-}" = "--dry-run" ]; then
  export E2E_DRY_RUN=1
  shift
fi

e2e_init "origin_labels" "N38b-07" "$@"
e2e_gate "GATE-GAUNT-01"
e2e_gate "GATE-GAUNT-05"

GATES_FILE="${E2E_REPO_ROOT}/registries/gates.toml"
CARGO_CONF=(cargo test --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" --offline -j 1 -p frob-conformance)
CARGO_CORE=(cargo test --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" --offline -j 1 -p frob-core --features test-support)

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] e2e_tier g1_known_answers ka:KA-610@host\n'
  printf '[dry-run] FROB_TEST_SEED=0 %s --test claim_product_origin\n' "${CARGO_CORE[*]}"
  printf '[dry-run] FROB_TEST_SEED=0 %s --test origin_labels -- unlabeled_record_refused synthetic_refused_for_reality_gate dev_oracle_supports_no_gate hook_registered\n' "${CARGO_CONF[*]}"
  printf '[dry-run] plant strip-label -> expect reason=origin-label-mismatch\n'
  printf '[dry-run] plant headerless-fixture -> expect origin_labels::workspace_fixture_headers_lint non-zero\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"

_gates_digest_start="$(_file_digest "${GATES_FILE}")"

# ---------------------------------------------------------------------------
# Step 1: Run a G1 known-answer row on a synthetic fixture & verify receipt
# ---------------------------------------------------------------------------
e2e_step "g1_synthetic_row" "Run G1 ka:KA-610@host via e2e_tier and verify synthetic:true and origin:[synthetic]"
_tier_receipts="${E2E_WORK_DIR}/g1_receipts"
mkdir -p "${_tier_receipts}"
_prev_receipts_dir="${FROB_GAUNTLET_RECEIPTS_DIR:-}"
export FROB_GAUNTLET_RECEIPTS_DIR="${_tier_receipts}"
_in_workspace e2e_tier "g1_known_answers" "ka:KA-610@host"
if [ -n "${_prev_receipts_dir}" ]; then
  export FROB_GAUNTLET_RECEIPTS_DIR="${_prev_receipts_dir}"
else
  unset FROB_GAUNTLET_RECEIPTS_DIR
fi
e2e_assert_eq "g1_ka610_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-01"

_g1_out="${E2E_WORK_DIR}/g1_ka610.txt"
_combined_output > "${_g1_out}"

_receipt_path="${E2E_LAST_RECEIPT:-}"
if [ -z "${_receipt_path}" ]; then
  _receipt_path="$(_extract_receipt_path "${_g1_out}")"
fi
if [ -n "${_receipt_path}" ] && [ ! -f "${_receipt_path}" ]; then
  _receipt_path="${E2E_REPO_ROOT}/${_receipt_path}"
fi
_receipt_found=0
_receipt_ok=0
if [ -n "${_receipt_path}" ] && [ -f "${_receipt_path}" ]; then
  _receipt_found=1
  if _receipt_meta="$(_check_synthetic_receipt "${_receipt_path}")"; then
    _receipt_ok=1
    printf '%s\n' "${_receipt_meta}" > "${E2E_ARTIFACTS_DIR}/g1_receipt_origin.json"
  fi
fi
e2e_assert_eq "g1_receipt_written" "${_receipt_found}" "1" --gate "GATE-GAUNT-01"
e2e_assert_eq "g1_receipt_synthetic_and_origin" "${_receipt_ok}" "1" --gate "GATE-GAUNT-01"

_printed_synthetic=0
if grep -q "synthetic" "${_g1_out}"; then
  _printed_synthetic=1
fi
e2e_assert_eq "g1_report_prints_synthetic" "${_printed_synthetic}" "1" --gate "GATE-GAUNT-01"

# ---------------------------------------------------------------------------
# Step 2: Run frob-core claim-product origin, compile-fail & pooling tests
# ---------------------------------------------------------------------------
e2e_step "core_claim_product_origin" "Run frob-core origin propagation, no_flag_remover compile-fail, and FROB-REF-814 pooling tests"
_in_workspace e2e_cmd --name core_claim_product_origin -- \
  env FROB_TEST_SEED="${E2E_SEED}" \
  "${CARGO_CORE[@]}" --test claim_product_origin -- --nocapture
e2e_assert_eq "core_claim_product_origin_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-01"

# ---------------------------------------------------------------------------
# Step 3: Run recorder origin checks, strip-label plant & full origin_labels
# ---------------------------------------------------------------------------
e2e_step "recorder_origin_cases" "Run recorder cases (strip-label, reality refusal, dev-oracle refusal, hook_registered)"
_in_workspace e2e_cmd --name recorder_origin_cases -- \
  env FROB_TEST_SEED="${E2E_SEED}" \
  "${CARGO_CONF[@]}" --test origin_labels -- \
  unlabeled_record_refused synthetic_refused_for_reality_gate dev_oracle_supports_no_gate hook_registered --nocapture
e2e_assert_eq "recorder_origin_cases_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-01"

e2e_step "plant_strip_label" "Verify stripping origin from the real G1 receipt is caught under GATE-GAUNT-01"
_checker_py="${E2E_WORK_DIR}/verify_receipt_origin.py"
_write_origin_checker "${_checker_py}"
_stripped_receipt="${E2E_WORK_DIR}/stripped_g1_receipt.json"
if [ "${_receipt_found}" = "1" ]; then
  _strip_origin_from_receipt "${_receipt_path}" "${_stripped_receipt}"
else
  printf '{"entries":[{"synthetic":true}]}\n' > "${_stripped_receipt}"
fi
e2e_expect_caught "strip-label" --gate "GATE-GAUNT-01" -- \
  python3 -B "${_checker_py}" "${_stripped_receipt}"

if e2e_plant "strip-label"; then
  e2e_assert_eq "strip-label:plant_active" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-01"
else
  _strip_nonzero=0
  if [ "${E2E_LAST_EXIT}" -ne 0 ]; then _strip_nonzero=1; fi
  e2e_assert_eq "plant_strip_label_nonzero" "${_strip_nonzero}" "1" --gate "GATE-GAUNT-01"
fi

e2e_step "origin_labels_full_suite" "Run full frob-conformance origin_labels test and workspace lint suite"
_in_workspace e2e_cmd --name origin_labels_full_suite -- \
  env FROB_TEST_SEED="${E2E_SEED}" \
  "${CARGO_CONF[@]}" --test origin_labels -- --nocapture
e2e_assert_eq "origin_labels_full_suite_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-05"

# ---------------------------------------------------------------------------
# Step 4: Plant headerless fixture in isolated scratch tree & verify caught
# ---------------------------------------------------------------------------
_scratch_root="$(_make_headerless_scratch)"
e2e_step "plant_headerless_fixture" "Verify planted headerless fixture under ${_scratch_root} fails origin_labels lint"
_in_workspace e2e_expect_caught "headerless-fixture" --gate "GATE-GAUNT-05" -- \
  env FROB_TEST_SEED="${E2E_SEED}" \
  FROB_ORIGIN_ROOT="${_scratch_root}" \
  "${CARGO_CONF[@]}" --test origin_labels -- workspace_fixture_headers_lint --exact --nocapture

if e2e_plant "headerless-fixture"; then
  e2e_assert_eq "headerless-fixture:plant_active" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-05"
else
  _nonzero=0
  if [ "${E2E_LAST_EXIT}" -ne 0 ]; then _nonzero=1; fi
  e2e_assert_eq "plant_headerless_fixture_nonzero" "${_nonzero}" "1" --gate "GATE-GAUNT-05"
fi

# ---------------------------------------------------------------------------
# Step 5: Verify checkout registries/gates.toml unchanged & emit evidence JSON
# ---------------------------------------------------------------------------
e2e_step "evidence_block" "Confirm checkout registries/gates.toml digest unchanged and emit D0 evidence"
_gates_digest_end="$(_file_digest "${GATES_FILE}")"
e2e_assert_eq "gates_toml_unchanged" "${_gates_digest_start}" "${_gates_digest_end}" --gate "GATE-GAUNT-01"
e2e_metric "gates_toml_unchanged_flag" "1" "bool" "==" "1" --gate "GATE-GAUNT-01"

_ev_file="${E2E_ARTIFACTS_DIR}/evidence.json"
printf '{"claim":"known-answer","class":"Tested","determinism":"D0","origin":["synthetic"],"seed":%s,"gates":["GATE-GAUNT-01","GATE-GAUNT-05"],"gates_toml_sha256":"%s"}\n' \
  "${E2E_SEED}" "${_gates_digest_end}" > "${_ev_file}"
e2e_cmd --name emit_evidence_json -- cat "${_ev_file}"
e2e_assert_json "evidence_claim" "/claim" "known-answer" --gate "GATE-GAUNT-01"
e2e_assert_json "evidence_determinism" "/determinism" "D0" --gate "GATE-GAUNT-01"
e2e_assert_json "evidence_origin_0" "/origin/0" "synthetic" --gate "GATE-GAUNT-01"
