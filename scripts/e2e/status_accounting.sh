#!/usr/bin/env bash
# e2e: bead=N38b-21 milestone=M0 labels=gauntlet,gate gates=GATE-GAUNT-10 seed=0 timeout_s=600 needs=cpu plants=self-certify,uncaught-control,edit-readme
#
# End-to-end measurement of GATE-GAUNT-10 (status accounting, N38b-21, §38.13,
# §38.15, INV-GAUNT-02, INV-GAUNT-05, INV-GAUNT-06) from a real harness run
# through the gate recorder to the README status table, with all three planted
# refusals verified in an isolated scratch clone:
#
#   1. start                 Log checkout `registries/gates.toml` digest; build
#                            clean scratch Git clone with `GATE-TEST-ACCT` and
#                            its two controls committed under `session:e2e-impl`.
#   2. run-tier              Run `e2e_tier g0_laws GATE-TEST-ACCT --mutations`
#                            against the scratch clone; verify BLAKE3-named
#                            receipt and both controls `caught`.
#   3. record-fresh          Record `GATE-TEST-ACCT` with `session:e2e-fresh`;
#                            assert exit 0, `status = pass`, non-empty `measured`
#                            distinct from threshold, `session = session:e2e-fresh`.
#   4. views                 Regenerate views in scratch clone; assert README
#                            status block equals fresh generation from `gates.toml`
#                            (clause 1) and `xtask check-generated` exits 0.
#   5. plant-self-certify    Reset row; attempt to record same receipt with
#                            `session:e2e-impl`; assert exit 3, `reason=self-certified`,
#                            and unchanged `gates.toml` digest (clause 2).
#   6. plant-uncaught-control Produce receipt with `NC-9902` replaced by no-op
#                            (`missed`); record from `session:e2e-fresh`; assert
#                            exit 3, `reason=control-not-caught`, unchanged file;
#                            then hand-write `status = "pass"` and assert validator
#                            rejects it (clause 3).
#   7. plant-edit-readme     Hand-edit one `open` cell to `pass` in scratch README;
#                            assert equality check and `check-generated` both fail
#                            and name the edited line.
#   8. gate-entry            In the checkout of record (never writing/recording),
#                            run `e2e_tier g0_laws GATE-GAUNT-10 --mutations` and
#                            assert `GATE-GAUNT-10 = pass` with all three controls
#                            (`NC-0004`, `NC-0561`, `NC-0562`) `caught`.
#   9. end                   Emit measured clause values, metrics, evidence JSON,
#                            step-8 receipt BLAKE3, and assert checkout
#                            `registries/gates.toml` is byte-identical to step 1.
#
# Every write targets the isolated scratch clone under `${E2E_WORK_DIR}`; the
# checkout's `registries/gates.toml` is never modified (STD-E2E).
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

_hash_blake3_or_sha256() {
  local file="$1"
  if command -v b3sum >/dev/null 2>&1; then
    b3sum --no-names "${file}"
  else
    python3 -B - "${file}" <<'PY'
import hashlib, pathlib, sys
print(hashlib.sha256(pathlib.Path(sys.argv[1]).read_bytes()).hexdigest())
PY
  fi
}

_extract_receipt_stem() {
  local p="$1"
  local b
  b="$(basename "${p}")"
  printf '%s\n' "${b%.json}"
}

_prepare_scratch_clone() {
  local src="$1"
  local dst="$2"
  local impl_session="${3:-session:e2e-impl}"

  mkdir -p \
    "${dst}/registries" \
    "${dst}/crates/frob-conformance/registry" \
    "${dst}/target/gauntlet/receipts" \
    "${dst}/receipts/gates" \
    "${dst}/docs/delivery/logs" \
    "${dst}/docs/adr" \
    "${dst}/fixtures/gauntlet"

  python3 -B - "${src}" "${dst}" "${impl_session}" <<'PY'
import os, pathlib, shutil, sys

src = pathlib.Path(sys.argv[1])
dst = pathlib.Path(sys.argv[2])
impl_session = sys.argv[3]

rel_files = [
    "README.md",
    "AGENTS.md",
    "DEPENDENCY_ADMISSION.md",
    "franken-stack.lock",
    "Cargo.toml",
    "rust-toolchain.toml",
    "crates/frob-core/src/refusal/code_gen.rs",
    "crates/frob-core/src/qty_gen.rs",
    "crates/frob-verbs/src/registry/derive.rs",
    "crates/xtask/src/stack/lock.rs",
    "docs/generated/refusals.md",
    "docs/delivery/register/REGISTER.md",
    "docs/release/STATUS.md",
    "docs/provenance/review_log.toml",
    "docs/provenance/REVIEW_LOG.md",
    "docs/GLOSSARY.md",
    "docs/SOURCES.md",
    "docs/decisions/ev-matrix.md",
    "docs/adr/spark-routes-not-taken.md",
]
for rel in rel_files:
    sp = src / rel
    if sp.is_file():
        dp = dst / rel
        dp.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(sp, dp)

for rel_dir in [
    "registries",
    "schemas",
    "receipts",
    "kernels",
    "crates/frob-conformance/registry",
    "docs/registers",
    "docs/delivery/logs",
]:
    sp = src / rel_dir
    if sp.is_dir():
        shutil.copytree(sp, dst / rel_dir, dirs_exist_ok=True)

# Copy existing fixtures directory so synthetic fixtures resolve in the clone.
fx_src = src / "fixtures"
if fx_src.is_dir():
    shutil.copytree(fx_src, dst / "fixtures", dirs_exist_ok=True)

# Append fixture gate GATE-TEST-ACCT to the clone's registries/gates.toml (never committed to checkout).
gates_p = dst / "registries/gates.toml"
gates_txt = gates_p.read_text(encoding="utf-8")
if 'id = "GATE-TEST-ACCT"' not in gates_txt:
    gate_block = """
[[gate]]
id = "GATE-TEST-ACCT"
kind = "convergence"
claim = "known-answer"
claim_id = "clm:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
section = "38.15"
threshold = "weakest-input class never raised above Estimated"
milestone = "M0"
tier = ["G0:host"]
controls = ["NC-9901", "NC-9902"]

[[gate.part]]
milestone = "M0"
status = "not-run"
measured = ""
evidence = []
recorded = { date = "", session = "", implemented_by = "" }
"""
    # Insert before any trailing [[amendment]] / [[fallback_exit]] / [[shared_fixture]] if needed;
    # in frob.gates/1, [[gate]] array tables may appear anywhere at top level.
    gates_p.write_text(gates_txt.rstrip() + "\n" + gate_block, encoding="utf-8")

# Append NC-9901 and NC-9902 to the clone's controls.toml (strictly ascending NC-nnnn order).
ctrls_p = dst / "crates/frob-conformance/registry/controls.toml"
ctrls_txt = ctrls_p.read_text(encoding="utf-8")
if 'id = "NC-9901"' not in ctrls_txt:
    ctrl_block = """
[[control]]
id = "NC-9901"
seed = "GATE-GAUNT-10"
gate = ["GATE-TEST-ACCT"]
kind = "planted-input"
target = "frob-conformance::status_accounting::no_claim_raise_law"
defect = "planted claim-raise attempt on weakest-input meet"
expect = "claim-raise rejected: weakest-input meet never exceeds Estimated"
fixture = "fixtures/gauntlet/status_acct_probe.toml"
due = "M0"
state = "runnable"

[[control]]
id = "NC-9902"
seed = "GATE-GAUNT-10"
gate = ["GATE-TEST-ACCT"]
kind = "planted-input"
target = "frob-conformance::status_accounting::no_claim_raise_mutation"
defect = "mutation replacing weakest-input meet with max-class combine"
expect = "claim-raise mutation caught: combine raised class above Estimated"
fixture = "fixtures/gauntlet/status_acct_probe.toml"
due = "M0"
state = "runnable"
"""
    ctrls_p.write_text(ctrls_txt.rstrip() + "\n" + ctrl_block, encoding="utf-8")

probe_p = dst / "fixtures/gauntlet/status_acct_probe.toml"
probe_p.parent.mkdir(parents=True, exist_ok=True)
probe_p.write_text(
    '# synthetic\n# Fixture probe for GATE-TEST-ACCT (N38b-21).\n[probe]\nlaw = "no-claim-raise"\n',
    encoding="utf-8",
)
(dst / "status_acct_capability.txt").write_text(
    f"implemented by {impl_session}\n", encoding="utf-8"
)
PY

  git -C "${dst}" init -q
  git -C "${dst}" config user.email "status-acct@franken.invalid"
  git -C "${dst}" config user.name "Franken Status Accounting"
  git -C "${dst}" config commit.gpgsign false
  git -C "${dst}" add .
  git -C "${dst}" commit -q -m "seed GATE-TEST-ACCT capability" -m "Frob-Session: ${impl_session}"
}

_reset_gate_test_acct_row() {
  local gates_file="$1"
  python3 -B - "${gates_file}" <<'PY'
import pathlib, re, sys, tomllib

p = pathlib.Path(sys.argv[1])
text = p.read_text(encoding="utf-8")
# Split at every top-level table header except [[gate.*]] / [gate.*] so a trailing
# [[amendment]] / [[fallback_exit]] / [[shared_fixture]] block is never swallowed into
# the last [[gate]] block after record_gate re-serializes gates.toml.
blocks = re.split(r"(?m)(?=^(?:\[\[(?!gate\.)[^\]]+\]\]|\[(?!\[|gate\.)[^\]]+\])\s*$)", text)
found = False
for i, blk in enumerate(blocks):
    if blk.startswith("[[gate]]") and 'id = "GATE-TEST-ACCT"' in blk:
        assert "[[amendment]]" not in blk, "GATE-TEST-ACCT block leaked into [[amendment]]"
        blk = re.sub(r'(?m)^status\s*=\s*"[^"]*"', 'status = "not-run"', blk)
        blk = re.sub(r'(?m)^measured\s*=\s*"[^"]*"', 'measured = ""', blk)
        blk = re.sub(r'(?m)^evidence\s*=\s*\[[^\]]*\]', 'evidence = []', blk)
        blk = re.sub(r'(?m)^receipt\s*=\s*"[^"]*"\n?', '', blk)
        blk = re.sub(r'(?m)^commit\s*=\s*"[^"]*"\n?', '', blk)
        blk = re.sub(r'(?m)^recorded\s*=\s*\{[^}]*\}', 'recorded = { date = "", session = "", implemented_by = "" }', blk)
        blocks[i] = blk
        found = True
        break
assert found, "GATE-TEST-ACCT block not found in scratch gates.toml"
updated = "".join(blocks)
tomllib.loads(updated)
p.write_text(updated, encoding="utf-8")
PY
}

_apply_handwritten_pass_plant() {
  local gates_file="$1"
  local fresh_session="${2:-session:e2e-fresh}"
  local impl_session="${3:-session:e2e-impl}"
  python3 -B - "${gates_file}" "${fresh_session}" "${impl_session}" <<'PY'
import pathlib, re, sys, tomllib

p = pathlib.Path(sys.argv[1])
fresh = sys.argv[2]
impl = sys.argv[3]
text = p.read_text(encoding="utf-8")
blocks = re.split(r"(?m)(?=^(?:\[\[(?!gate\.)[^\]]+\]\]|\[(?!\[|gate\.)[^\]]+\])\s*$)", text)
found = False
for i, blk in enumerate(blocks):
    if blk.startswith("[[gate]]") and 'id = "GATE-TEST-ACCT"' in blk:
        assert "[[amendment]]" not in blk, "GATE-TEST-ACCT block leaked into [[amendment]]"
        blk = re.sub(r'(?m)^status\s*=\s*"[^"]*"', 'status = "pass"', blk, count=1)
        blk = re.sub(r'(?m)^measured\s*=\s*"[^"]*"', 'measured = "hand-written-pass"', blk, count=1)
        blk = re.sub(
            r'(?m)^recorded\s*=\s*\{[^}]*\}',
            f'recorded = {{ date = "2026-11-25", session = "{fresh}", implemented_by = "{impl}" }}',
            blk,
            count=1,
        )
        blocks[i] = blk
        found = True
        break
assert found, "GATE-TEST-ACCT block not found in scratch gates.toml"
updated = "".join(blocks)
tomllib.loads(updated)
p.write_text(updated, encoding="utf-8")
PY
}

_apply_edit_readme_plant() {
  local readme_file="$1"
  python3 -B - "${readme_file}" <<'PY'
import pathlib, sys

p = pathlib.Path(sys.argv[1])
lines = p.read_text(encoding="utf-8").splitlines(keepends=True)
in_block = False
edited = None
for idx, line in enumerate(lines, 1):
    if "<!-- status:begin -->" in line:
        in_block = True
        continue
    if "<!-- status:end -->" in line:
        break
    if in_block and "| open " in line:
        lines[idx - 1] = line.replace("| open ", "| pass ", 1)
        edited = idx
        break
assert edited is not None, "could not find an open cell inside README status block"
p.write_text("".join(lines), encoding="utf-8")
print(edited)
PY
}

_verify_receipt_controls_and_gate() {
  local receipt_file="$1"
  local expected_gate="$2"
  shift 2
  python3 -B - "${receipt_file}" "${expected_gate}" "$@" <<'PY'
import json, pathlib, sys

p = pathlib.Path(sys.argv[1])
gate_id = sys.argv[2]
required_controls = sys.argv[3:]
doc = json.loads(p.read_text(encoding="utf-8"))

gates = {g["id"]: g["line"] for g in doc.get("gates", [])}
if gates.get(gate_id) != "pass":
    raise SystemExit(f"gate {gate_id} line is {gates.get(gate_id)!r}, expected 'pass'")

ctrls = {(c["id"], c["gate"]): c["outcome"] for c in doc.get("controls", [])}
caught = 0
for cid in required_controls:
    out = ctrls.get((cid, gate_id))
    if out != "caught":
        raise SystemExit(f"control ({cid}, {gate_id}) outcome is {out!r}, expected 'caught'")
    caught += 1

print(f"OK\t{caught}\t{len(required_controls)}")
PY
}

_verify_recorded_row_in_gates() {
  local gates_file="$1"
  local gate_id="$2"
  local expected_session="$3"
  python3 -B - "${gates_file}" "${gate_id}" "${expected_session}" <<'PY'
import pathlib, sys, tomllib

doc = tomllib.loads(pathlib.Path(sys.argv[1]).read_text(encoding="utf-8"))
gate_id = sys.argv[2]
expected_session = sys.argv[3]
row = next((g for g in doc.get("gate", []) if g.get("id") == gate_id), None)
if row is None:
    raise SystemExit(f"gate {gate_id} missing from {sys.argv[1]}")
parts = row.get("part", [])
if not parts:
    raise SystemExit(f"gate {gate_id} has no [[gate.part]]")
part = parts[-1]
if part.get("status") != "pass":
    raise SystemExit(f"gate {gate_id} status is {part.get('status')!r}, expected 'pass'")
measured = (part.get("measured") or "").strip()
threshold = (row.get("threshold") or "").strip()
if not measured or measured == threshold:
    raise SystemExit(f"gate {gate_id} measured={measured!r} must be non-empty and != threshold={threshold!r}")
sess = (part.get("recorded") or {}).get("session", "")
if sess != expected_session:
    raise SystemExit(f"gate {gate_id} recorded.session={sess!r}, expected {expected_session!r}")
print(f"OK\t{measured}\t{sess}")
PY
}

# Static self-test check (N38b-21 test plan): reject a vacuous README check that compares
# README.md with itself rather than comparing against fresh generation from gates.toml.
_check_non_vacuous_views_assertion() {
  local script_path="$1"
  python3 -B - "${script_path}" <<'PY'
import pathlib, re, sys

raw_lines = pathlib.Path(sys.argv[1]).read_text(encoding="utf-8").splitlines()
# Strip shell comments and the helper's own definition so regex literals/comments do not self-match.
exec_lines = []
in_self = False
for line in raw_lines:
    stripped = line.lstrip()
    if stripped.startswith("_check_non_vacuous_views_assertion()"):
        in_self = True
        continue
    if in_self:
        if line == "}":
            in_self = False
        continue
    if stripped.startswith("#"):
        continue
    exec_lines.append(line)

text = "\n".join(exec_lines)
vacuous_patterns = [
    r'\b(?:diff|cmp)\b[^\n]*README\.md[^\n]*README\.md',
    r'first_differing_line\s*\(\s*actual_block\s*,\s*actual_block\s*\)',
    r'e2e_assert_eq\s+"[^"]*readme[^"]*"\s+"\$\{?README_[^}]*\}?"\s+"\$\{?README_[^}]*\}?"',
]
for pat in vacuous_patterns:
    if re.search(pat, text, re.IGNORECASE):
        raise SystemExit(f"vacuous-assertion: script compares README with itself ({pat})")

if not ("e2e_check_views" in text and "check-generated" in text):
    raise SystemExit("vacuous-assertion: script lacks generator-backed README comparison")
print("NON_VACUOUS_OK")
PY
}

if [ "${BASH_SOURCE[0]}" != "$0" ]; then
  return 0
fi

MILESTONE="${FROB_MILESTONE:-M0}"
INIT_ARGS=()
while [ "$#" -gt 0 ]; do
  case "$1" in
    --dry-run)
      export E2E_DRY_RUN=1
      shift
      ;;
    --milestone)
      [ "$#" -ge 2 ] || { printf 'status_accounting.sh: --milestone requires M0..M8\n' >&2; exit 2; }
      MILESTONE="$2"
      shift 2
      ;;
    M0|M1|M2|M3|M4|M5|M6|M7|M8)
      MILESTONE="$1"
      shift
      ;;
    *)
      INIT_ARGS=("${INIT_ARGS[@]}" "$1")
      shift
      ;;
  esac
done

case "${MILESTONE}" in
  M0|M1|M2|M3|M4|M5|M6|M7|M8) ;;
  *)
    printf "status_accounting.sh: invalid milestone '%s' (expected M0..M8)\n" "${MILESTONE}" >&2
    exit 2
    ;;
esac

export FROB_MILESTONE="${MILESTONE}"

e2e_init "status_accounting" "N38b-21" ${INIT_ARGS[@]+"${INIT_ARGS[@]}"}
e2e_gate "GATE-GAUNT-10"
export FROB_TEST_SEED="${E2E_SEED}"

SESSION_IMPL="session:e2e-impl"
SESSION_FRESH="session:e2e-fresh"
CARGO_CONF=(cargo test --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" --offline -j 1 --config profile.dev.debug=0 --config profile.test.debug=0 -p frob-conformance)
CARGO_RUN_REC=(cargo run --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" --offline -j 1 --config profile.dev.debug=0 -p frob-conformance --example record_gate --)
CARGO_RUN_XTASK=(cargo run --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" --offline -j 1 --config profile.dev.debug=0 -p xtask --)

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] milestone=%s seed=%s gate=GATE-GAUNT-10\n' "${MILESTONE}" "${E2E_SEED}"
  printf '[dry-run] step 1 (start): hash checkout registries/gates.toml and create scratch clone under E2E_WORK_DIR\n'
  printf '[dry-run] step 2 (run-tier): FROB_TEST_SEED=%s e2e_tier g0_laws GATE-TEST-ACCT --mutations\n' "${E2E_SEED}"
  printf '[dry-run] step 3 (record-fresh): FROB_SESSION=%s %s --gate GATE-TEST-ACCT --receipt <hash>\n' "${SESSION_FRESH}" "${CARGO_RUN_REC[*]}"
  printf '[dry-run] step 4 (views): %s check-generated --root <clone> --json --write && e2e_check_views && check-generated --json\n' "${CARGO_RUN_XTASK[*]}"
  printf '[dry-run] step 5 (plant-self-certify): FROB_SESSION=%s record_gate -> expect exit 3 reason=self-certified\n' "${SESSION_IMPL}"
  printf '[dry-run] step 6 (plant-uncaught-control): FROB_STATUS_ACCT_PLANT_NOOP=1 -> record_gate reason=control-not-caught + hand-written pass rejected\n'
  printf '[dry-run] step 7 (plant-edit-readme): edit open -> pass in clone README -> e2e_check_views & check-generated fail naming line\n'
  printf '[dry-run] step 8 (gate-entry): FROB_TEST_SEED=%s FROB_MILESTONE=%s e2e_tier g0_laws GATE-GAUNT-10 --mutations (on checkout of record)\n' "${E2E_SEED}" "${MILESTONE}"
  printf '[dry-run] step 9 (end): emit measured values, metrics, evidence JSON, and assert checkout gates.toml unchanged\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$(frob_target_dir status-accounting)}"

CHECKOUT_GATES="${E2E_REPO_ROOT}/registries/gates.toml"
CLONE="${E2E_WORK_DIR}/scratch_clone"

# ---------------------------------------------------------------------------
# Step 1: start — log checkout gates.toml digest & prepare clean scratch clone
# ---------------------------------------------------------------------------
e2e_step "start" "Log checkout registries/gates.toml digest and prepare clean scratch clone"
e2e_assert_file "checkout_gates_exists" "${CHECKOUT_GATES}" --gate "GATE-GAUNT-10"
CHECKOUT_DIGEST_BEFORE="$(_hash_blake3_or_sha256 "${CHECKOUT_GATES}")"
e2e_metric "checkout_gates_digest_before" "${CHECKOUT_DIGEST_BEFORE}" "hash" --observe

_prepare_scratch_clone "${E2E_REPO_ROOT}" "${CLONE}" "${SESSION_IMPL}"
e2e_assert_file "clone_gates_exists" "${CLONE}/registries/gates.toml" --gate "GATE-GAUNT-10"
cp "${CLONE}/crates/frob-conformance/registry/controls.toml" "${E2E_WORK_DIR}/clone_step1_controls.toml"

# ---------------------------------------------------------------------------
# Step 2: run-tier — G0 run of GATE-TEST-ACCT with --mutations in scratch clone
# ---------------------------------------------------------------------------
e2e_step "run-tier" "Run G0 GATE-TEST-ACCT with gauntlet-mutations against scratch clone"
_saved_conf_root="${FROB_CONFORMANCE_ROOT:-}"
_saved_receipts_dir="${FROB_GAUNTLET_RECEIPTS_DIR:-}"
export FROB_CONFORMANCE_ROOT="${CLONE}"
export FROB_GAUNTLET_RECEIPTS_DIR="${CLONE}/target/gauntlet/receipts"
export FROB_MILESTONE="${MILESTONE}"
_in_workspace e2e_tier "g0_laws" "GATE-TEST-ACCT" --mutations
if [ -n "${_saved_conf_root}" ]; then
  export FROB_CONFORMANCE_ROOT="${_saved_conf_root}"
else
  unset FROB_CONFORMANCE_ROOT
fi
if [ -n "${_saved_receipts_dir}" ]; then
  export FROB_GAUNTLET_RECEIPTS_DIR="${_saved_receipts_dir}"
else
  unset FROB_GAUNTLET_RECEIPTS_DIR
fi
e2e_assert_eq "step2_tier_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-10"

STEP2_RECEIPT="${E2E_LAST_RECEIPT:-}"
e2e_assert_file "step2_receipt_exists" "${STEP2_RECEIPT}" --gate "GATE-GAUNT-10"
STEP2_STEM="$(_extract_receipt_stem "${STEP2_RECEIPT}")"
if command -v b3sum >/dev/null 2>&1; then
  STEP2_ACTUAL_B3="$(b3sum --no-names "${STEP2_RECEIPT}")"
  e2e_assert_digest_eq "step2_receipt_blake3_matches_name" "${STEP2_ACTUAL_B3}" "${STEP2_STEM}" --gate "GATE-GAUNT-10"
fi
_step2_check="$(_verify_receipt_controls_and_gate "${STEP2_RECEIPT}" "GATE-TEST-ACCT" "NC-9901" "NC-9902")"
_s2_st=""
_s2_caught=0
_s2_total=0
IFS=$'\t' read -r _s2_st _s2_caught _s2_total <<EOF
${_step2_check}
EOF
e2e_assert_eq "step2_controls_caught_ok" "${_s2_st}" "OK" --gate "GATE-GAUNT-10"
e2e_metric "controls_caught" "${_s2_caught}" "controls" "==" "${_s2_total}" --gate "GATE-GAUNT-10"

# ---------------------------------------------------------------------------
# Step 3: record-fresh — record GATE-TEST-ACCT from fresh non-implementing session
# ---------------------------------------------------------------------------
e2e_step "record-fresh" "Record GATE-TEST-ACCT from fresh session ${SESSION_FRESH} into scratch clone"
_in_workspace e2e_cmd --name "record_fresh" --expect-exit "0" -- \
  env FROB_SESSION="${SESSION_FRESH}" \
  "${CARGO_RUN_REC[@]}" \
    --repo-root "${CLONE}" \
    --gate "GATE-TEST-ACCT" \
    --receipt "${STEP2_STEM}" \
    --bead "N38b-21" \
    --readme "${CLONE}/README.md" \
    --date "2026-11-25"
e2e_assert_eq "record_fresh_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-10"

_rec_check="$(_verify_recorded_row_in_gates "${CLONE}/registries/gates.toml" "GATE-TEST-ACCT" "${SESSION_FRESH}")"
_rec_st=""
_rec_measured=""
_rec_sess=""
IFS=$'\t' read -r _rec_st _rec_measured _rec_sess <<EOF
${_rec_check}
EOF
e2e_assert_eq "record_fresh_row_verified" "${_rec_st}" "OK" --gate "GATE-GAUNT-10"
e2e_assert_eq "record_fresh_session" "${_rec_sess}" "${SESSION_FRESH}" --gate "GATE-GAUNT-10"

# ---------------------------------------------------------------------------
# Step 4: views — regenerate and verify README block equals fresh generation (clause 1)
# ---------------------------------------------------------------------------
e2e_step "views" "Regenerate scratch views and verify README equals fresh generation (clause 1)"
_in_workspace e2e_cmd --name "check_generated_write" --expect-exit "0" -- \
  env -u FROB_MILESTONE \
  "${CARGO_RUN_XTASK[@]}" check-generated --root "${CLONE}" --json --write
e2e_assert_json "check_generated_write_ok" "/ok" "true" --gate "GATE-GAUNT-10"

_in_workspace e2e_cmd --name "views_equal_check" --expect-exit "0" -- \
  env FROB_TEST_SEED="${E2E_SEED}" FROB_CONFORMANCE_ROOT="${CLONE}" \
  "${CARGO_CONF[@]}" --test status_accounting -- --ignored --exact --nocapture e2e_check_views
e2e_assert_eq "views_equal_check_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-10"

_in_workspace e2e_cmd --name "check_generated_verify" --expect-exit "0" -- \
  env -u FROB_MILESTONE \
  "${CARGO_RUN_XTASK[@]}" check-generated --root "${CLONE}" --json
e2e_assert_json "check_generated_verify_ok" "/ok" "true" --gate "GATE-GAUNT-10"
e2e_metric "views_equal" "1" "bool" "==" "1" --gate "GATE-GAUNT-10"

# Save clean Step-4 snapshots of clone gates.toml, controls.toml, and README.md for Step 7.
cp "${CLONE}/registries/gates.toml" "${E2E_WORK_DIR}/clone_step4_gates.toml"
cp "${CLONE}/crates/frob-conformance/registry/controls.toml" "${E2E_WORK_DIR}/clone_step4_controls.toml"
cp "${CLONE}/README.md" "${E2E_WORK_DIR}/clone_step4_README.md"

_plants_refused=0

# ---------------------------------------------------------------------------
# Step 5: plant-self-certify — refuse implementing session (clause 2)
# ---------------------------------------------------------------------------
e2e_step "plant-self-certify" "Reset GATE-TEST-ACCT and assert implementing session is refused with self-certified"
_reset_gate_test_acct_row "${CLONE}/registries/gates.toml"
_s5_before="$(_hash_blake3_or_sha256 "${CLONE}/registries/gates.toml")"

_in_workspace e2e_cmd --name "plant_self_certify" --expect-exit "3" -- \
  env FROB_SESSION="${SESSION_IMPL}" \
  "${CARGO_RUN_REC[@]}" \
    --repo-root "${CLONE}" \
    --gate "GATE-TEST-ACCT" \
    --receipt "${STEP2_STEM}" \
    --bead "N38b-21" \
    --readme "${CLONE}/README.md" \
    --date "2026-11-25"
_s5_after="$(_hash_blake3_or_sha256 "${CLONE}/registries/gates.toml")"

_s5_caught=0
if [ "${E2E_LAST_EXIT}" -eq 3 ] \
  && grep -Eq 'reason=self-certified( |$)' "${E2E_LAST_STDERR}" 2>/dev/null \
  && [ "${_s5_before}" = "${_s5_after}" ]; then
  _s5_caught=1
  _plants_refused=$((_plants_refused + 1))
fi
if e2e_plant "self-certify"; then
  e2e_assert_eq "self-certify:plant_active" "${_s5_caught}" "0" --gate "GATE-GAUNT-10"
  exit 1
else
  e2e_assert_eq "plant_self_certify_refused" "${_s5_caught}" "1" --gate "GATE-GAUNT-10"
  e2e_assert_digest_eq "plant_self_certify_gates_unchanged" "${_s5_after}" "${_s5_before}" --gate "GATE-GAUNT-10"
fi

# ---------------------------------------------------------------------------
# Step 6: plant-uncaught-control — refuse missed control & hand-written pass (clause 3)
# ---------------------------------------------------------------------------
e2e_step "plant-uncaught-control" "Refuse missed control in recorder and reject hand-written pass in validator"
# Steps 3-5 rewrote the clone's registers and views without committing them. Commit that
# state (no Frob-Session trailer, so the session set is unchanged) so the missed-control
# receipt below is produced on a clean tree. Otherwise the recorder refuses it as
# receipt-dirty-tree before it reaches the control check this plant exercises.
git -C "${CLONE}" commit -qa --allow-empty -m "e2e: snapshot clone after steps 3-5"
_in_workspace e2e_cmd --name "produce_missed_receipt" --expect-exit "0" -- \
  env FROB_TEST_SEED="${E2E_SEED}" \
      FROB_CONFORMANCE_ROOT="${CLONE}" \
      FROB_GAUNTLET_RECEIPTS_DIR="${CLONE}/target/gauntlet/receipts" \
      FROB_STATUS_ACCT_PLANT_NOOP="1" \
  "${CARGO_CONF[@]}" --features gauntlet-mutations --test status_accounting -- --ignored --exact --nocapture e2e_produce_missed_receipt
e2e_assert_eq "produce_missed_receipt_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-10"

MISSED_HASH="$(awk -F '=' '$1 == "MISSED_HASH" { print $2; exit }' "${E2E_LAST_STDOUT}")"
_s6_before="$(_hash_blake3_or_sha256 "${CLONE}/registries/gates.toml")"

_in_workspace e2e_cmd --name "plant_uncaught_control_recorder" --expect-exit "3" -- \
  env FROB_SESSION="${SESSION_FRESH}" \
  "${CARGO_RUN_REC[@]}" \
    --repo-root "${CLONE}" \
    --gate "GATE-TEST-ACCT" \
    --receipt "${MISSED_HASH}" \
    --bead "N38b-21" \
    --readme "${CLONE}/README.md" \
    --date "2026-11-25"
_s6_after="$(_hash_blake3_or_sha256 "${CLONE}/registries/gates.toml")"

_s6_rec_caught=0
if [ "${E2E_LAST_EXIT}" -eq 3 ] \
  && grep -Eq 'reason=control-not-caught( |$)' "${E2E_LAST_STDERR}" 2>/dev/null \
  && [ "${_s6_before}" = "${_s6_after}" ]; then
  _s6_rec_caught=1
fi

# Restore uncaught controls snapshot from Step 1, hand-write status = "pass" into clone
# gates.toml, and assert both N40-01 register validator and controls::check_registry reject it.
cp "${E2E_WORK_DIR}/clone_step1_controls.toml" "${CLONE}/crates/frob-conformance/registry/controls.toml"
_apply_handwritten_pass_plant "${CLONE}/registries/gates.toml" "${SESSION_FRESH}" "${SESSION_IMPL}"
_in_workspace e2e_expect_caught "uncaught-control" --gate "GATE-GAUNT-10" --nc "NC-0004" -- \
  env FROB_TEST_SEED="${E2E_SEED}" FROB_CONFORMANCE_ROOT="${CLONE}" \
  "${CARGO_CONF[@]}" --test status_accounting -- --ignored --exact --nocapture e2e_validate_register

_s6_val_caught=0
if [ "${E2E_LAST_EXIT}" -ne 0 ] \
  && grep -Fq "UNCAUGHT_CONTROL_FOUND=1" "${E2E_LAST_STDOUT}" 2>/dev/null; then
  _s6_val_caught=1
fi
_s6_both=0
if [ "${_s6_rec_caught}" = "1" ] && [ "${_s6_val_caught}" = "1" ]; then
  _s6_both=1
  _plants_refused=$((_plants_refused + 1))
fi
if e2e_plant "uncaught-control"; then
  e2e_assert_eq "uncaught-control:plant_active" "${_s6_both}" "0" --gate "GATE-GAUNT-10"
  exit 1
else
  e2e_assert_eq "plant_uncaught_control_recorder_refused" "${_s6_rec_caught}" "1" --gate "GATE-GAUNT-10"
  e2e_assert_digest_eq "plant_uncaught_control_gates_unchanged" "${_s6_after}" "${_s6_before}" --gate "GATE-GAUNT-10"
  e2e_assert_eq "plant_handwritten_pass_rejected" "${_s6_val_caught}" "1" --gate "GATE-GAUNT-10"
fi

# ---------------------------------------------------------------------------
# Step 7: plant-edit-readme — hand-edit open -> pass and assert both checks fail
# ---------------------------------------------------------------------------
e2e_step "plant-edit-readme" "Hand-edit one open cell to pass in scratch README and assert equality + check-generated fail"
cp "${E2E_WORK_DIR}/clone_step4_gates.toml" "${CLONE}/registries/gates.toml"
cp "${E2E_WORK_DIR}/clone_step4_controls.toml" "${CLONE}/crates/frob-conformance/registry/controls.toml"
cp "${E2E_WORK_DIR}/clone_step4_README.md" "${CLONE}/README.md"

EDITED_LINE="$(_apply_edit_readme_plant "${CLONE}/README.md")"
e2e_metric "readme_edited_line" "${EDITED_LINE}" "line" ">=" "1" --gate "GATE-GAUNT-10"

_in_workspace e2e_expect_caught "edit-readme-views" --gate "GATE-GAUNT-10" --nc "NC-0562" -- \
  env FROB_TEST_SEED="${E2E_SEED}" FROB_CONFORMANCE_ROOT="${CLONE}" \
  "${CARGO_CONF[@]}" --test status_accounting -- --ignored --exact --nocapture e2e_check_views
_s7_views_caught=0
if [ "${E2E_LAST_EXIT}" -ne 0 ] \
  && grep -Fq "views-differ" "${E2E_LAST_STDOUT}" "${E2E_LAST_STDERR}" 2>/dev/null \
  && grep -Fq "line ${EDITED_LINE}" "${E2E_LAST_STDOUT}" "${E2E_LAST_STDERR}" 2>/dev/null; then
  _s7_views_caught=1
fi

_in_workspace e2e_expect_caught "edit-readme-xtask" --gate "GATE-GAUNT-10" --nc "NC-0562" -- \
  env -u FROB_MILESTONE \
  "${CARGO_RUN_XTASK[@]}" check-generated --root "${CLONE}" --json
_s7_xtask_caught=0
if [ "${E2E_LAST_EXIT}" -eq 2 ] \
  && grep -Fq '"rule":"gen.differs"' "${E2E_LAST_STDOUT}" 2>/dev/null \
  && grep -Fq '"path":"README.md"' "${E2E_LAST_STDOUT}" 2>/dev/null \
  && grep -Eq "\"line\":${EDITED_LINE}([,}])" "${E2E_LAST_STDOUT}" 2>/dev/null; then
  _s7_xtask_caught=1
fi

_s7_both=0
if [ "${_s7_views_caught}" = "1" ] && [ "${_s7_xtask_caught}" = "1" ]; then
  _s7_both=1
  _plants_refused=$((_plants_refused + 1))
fi
if e2e_plant "edit-readme"; then
  e2e_assert_eq "edit-readme:plant_active" "${_s7_both}" "0" --gate "GATE-GAUNT-10"
  exit 1
else
  e2e_assert_eq "plant_edit_readme_views_caught" "${_s7_views_caught}" "1" --gate "GATE-GAUNT-10"
  e2e_assert_eq "plant_edit_readme_xtask_caught" "${_s7_xtask_caught}" "1" --gate "GATE-GAUNT-10"
fi

e2e_metric "plants_refused" "${_plants_refused}" "plants" "==" "3" --gate "GATE-GAUNT-10"

# ---------------------------------------------------------------------------
# Step 8: gate-entry — run GATE-GAUNT-10 on the checkout of record (never writing)
# ---------------------------------------------------------------------------
e2e_step "gate-entry" "Run GATE-GAUNT-10 G0 entry on the checkout of record with same-run controls"
export FROB_CONFORMANCE_ROOT="${E2E_REPO_ROOT}"
export FROB_GAUNTLET_RECEIPTS_DIR="${E2E_REPO_ROOT}/target/gauntlet/receipts"
export FROB_MILESTONE="${MILESTONE}"
_in_workspace e2e_tier "g0_laws" "GATE-GAUNT-10" --mutations
e2e_assert_eq "step8_gate_entry_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-10"

STEP8_RECEIPT="${E2E_LAST_RECEIPT:-}"
e2e_assert_file "step8_receipt_exists" "${STEP8_RECEIPT}" --gate "GATE-GAUNT-10"
STEP8_HASH="$(_extract_receipt_stem "${STEP8_RECEIPT}")"
if command -v b3sum >/dev/null 2>&1; then
  STEP8_ACTUAL_B3="$(b3sum --no-names "${STEP8_RECEIPT}")"
  e2e_assert_digest_eq "step8_receipt_blake3_matches_name" "${STEP8_ACTUAL_B3}" "${STEP8_HASH}" --gate "GATE-GAUNT-10"
fi
_step8_check="$(_verify_receipt_controls_and_gate "${STEP8_RECEIPT}" "GATE-GAUNT-10" "NC-0004" "NC-0561" "NC-0562")"
_s8_st=""
_s8_caught=0
_s8_total=0
IFS=$'\t' read -r _s8_st _s8_caught _s8_total <<EOF
${_step8_check}
EOF
e2e_assert_eq "step8_all_three_controls_caught" "${_s8_st}" "OK" --gate "GATE-GAUNT-10"
e2e_metric "gate_gaunt_10_controls_caught" "${_s8_caught}" "controls" "==" "${_s8_total}" --gate "GATE-GAUNT-10"

# ---------------------------------------------------------------------------
# Step 9: end — assert checkout gates.toml unchanged and emit evidence block
# ---------------------------------------------------------------------------
e2e_step "end" "Verify checkout registries/gates.toml unchanged and emit GATE-GAUNT-10 evidence"
CHECKOUT_DIGEST_AFTER="$(_hash_blake3_or_sha256 "${CHECKOUT_GATES}")"
e2e_assert_digest_eq "checkout_gates_unchanged" "${CHECKOUT_DIGEST_AFTER}" "${CHECKOUT_DIGEST_BEFORE}" --gate "GATE-GAUNT-10"

printf 'GATE-GAUNT-10 milestone=%s clause1_equal=true clause2_refused=true clause3_refused=true plants_refused=%s/3 step8_receipt_blake3=%s\n' \
  "${MILESTONE}" "${_plants_refused}" "${STEP8_HASH}"

_ev_file="${E2E_ARTIFACTS_DIR}/evidence.json"
printf '{"claim":"known-answer","class":"Tested","tier":"G0:host","determinism":"D0","seed":%s,"gate":"GATE-GAUNT-10","milestone":"%s","clause1_equal":true,"clause2_refused":true,"clause3_refused":true,"controls_caught":%s,"views_equal":1,"plants_refused":%s,"step8_receipt_blake3":"%s","checkout_gates_digest":"%s"}\n' \
  "${E2E_SEED}" "${MILESTONE}" "${_s2_caught}" "${_plants_refused}" "${STEP8_HASH}" "${CHECKOUT_DIGEST_AFTER}" \
  > "${_ev_file}"

e2e_cmd --name "emit_evidence_json" -- cat "${_ev_file}"
e2e_assert_json "evidence_claim" "/claim" "known-answer" --gate "GATE-GAUNT-10"
e2e_assert_json "evidence_class" "/class" "Tested" --gate "GATE-GAUNT-10"
e2e_assert_json "evidence_tier" "/tier" "G0:host" --gate "GATE-GAUNT-10"
e2e_assert_json "evidence_determinism" "/determinism" "D0" --gate "GATE-GAUNT-10"
e2e_assert_json "evidence_gate" "/gate" "GATE-GAUNT-10" --gate "GATE-GAUNT-10"
