#!/usr/bin/env bash
# e2e: bead=RC2-08 milestone=M0 labels=gauntlet,gate,claim-id gates= seed=0 timeout_s=1200 needs=cpu plants=stale-threshold,self-named-pass,comments-dropped
#
# Derived gate ClaimIds and the line-level recorder (RC2-08), in a scratch Git repository under
# ${E2E_WORK_DIR}:
#   1. the generator (`gate_claim_ids --write`) writes derived ids into a two-gate register with a
#      header comment, and its check passes;
#   2. one word of a threshold edited without regenerating fails the check, naming the row;
#   3. recording the gate that holds its derived id is accepted as `pass`; the register's diff is
#      the recorded part's lines only and its comments survive; controls.toml gains one
#      `last_seen` line and keeps its comments; control_history.ndjson gains one line;
#   4. recording a gate whose claim_id is its own name is refused with `evidence-unresolved`.
# Logs each reason, the ids and the size of each file diff.
#
# Plants: `stale-threshold` expects the check to pass after the threshold edit,
# `self-named-pass` expects the self-named gate to record, `comments-dropped` expects the
# recording to drop the register's comments. Each must fail the run.
#
# The CLIs are the `gate_claim_ids` and `record_gate` examples of frob-conformance:
# FROB_GATE_CLAIM_IDS_BIN and FROB_RECORD_GATE_BIN, or `cargo run` in the workspace.
# Never writes the checkout's registries (digest asserted unchanged); never deletes files.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"
e2e_init gate_claim_ids RC2-08 "$@"

CHECKOUT_GATES="${E2E_REPO_ROOT}/registries/gates.toml"
SCRATCH="${E2E_WORK_DIR}/scratch-repo"
mkdir -p "${E2E_WORK_DIR}"

if [ -n "${FROB_GATE_CLAIM_IDS_BIN:-}" ]; then
  CLAIM_IDS=("${FROB_GATE_CLAIM_IDS_BIN}")
else
  CLAIM_IDS=(cargo run -q --offline --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" -p frob-conformance
             --example gate_claim_ids --)
fi
if [ -n "${FROB_RECORD_GATE_BIN:-}" ]; then
  RECORD_GATE=("${FROB_RECORD_GATE_BIN}")
else
  RECORD_GATE=(cargo run -q --offline --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" -p frob-conformance
               --example record_gate --)
fi
B3SUM_BIN="$(command -v b3sum 2>/dev/null || true)"

digest() {
  python3 -B -c 'import hashlib,sys; print(hashlib.sha256(open(sys.argv[1],"rb").read()).hexdigest())' "$1"
}
# Lines changed between two files (removed plus added).
changed_lines() {
  python3 -B -c '
import difflib, sys
a = open(sys.argv[1]).read().splitlines()
b = open(sys.argv[2]).read().splitlines()
ops = difflib.SequenceMatcher(None, a, b, autojunk=False).get_opcodes()
print(sum((i2 - i1) + (j2 - j1) for tag, i1, i2, j1, j2 in ops if tag != "equal"))
' "$1" "$2"
}
# "yes" when every line outside the block that starts at line $3 of the old file (up to its first
# blank line) is unchanged, "no" otherwise.
only_block_changed() {
  python3 -B -c '
import sys
a = open(sys.argv[1]).read().splitlines()
b = open(sys.argv[2]).read().splitlines()
s = int(sys.argv[3]) - 1
e = s
while e < len(a) and a[e].strip():
    e += 1
tail = len(a) - e
ok = a[:s] == b[:s] and len(b) - tail >= s and a[e:] == b[len(b) - tail:]
print("yes" if ok else "no")
' "$1" "$2" "$3"
}

e2e_step b3sum_required "b3sum names the receipts by their BLAKE3 digest"
if [ -z "${B3SUM_BIN}" ]; then
  e2e_assert_eq b3sum_required "missing" "present"
  exit 1
fi

e2e_step checkout_digest_before "Digest of the checkout's registries/gates.toml"
CHECKOUT_BEFORE="$(digest "${CHECKOUT_GATES}")"

e2e_step scratch_repo "A scratch repository with a two-gate register, one control each, and a receipt per gate"
mkdir -p "${SCRATCH}/registries" "${SCRATCH}/crates/frob-conformance/registry" "${SCRATCH}/target/gauntlet/receipts" \
         "${SCRATCH}/receipts/gates"
git -C "${SCRATCH}" init -q
git -C "${SCRATCH}" config user.email "e2e@franken.invalid"
git -C "${SCRATCH}" config user.name "Franken E2E"
git -C "${SCRATCH}" config commit.gpgsign false
printf 'impl\n' > "${SCRATCH}/capability.txt"
git -C "${SCRATCH}" add capability.txt
git -C "${SCRATCH}" commit -q -m "implement capability" -m "Frob-Session: session:impl-e2e"

gate_row() { # id threshold control
  printf '\n[[gate]]\nid = "%s"\nkind = "convergence"\nclaim = "known-answer"\nclaim_id = "%s"\n' "$1" "$1"
  printf 'section = "38.15"\nthreshold = "%s"\nmilestone = "M0"\ntier = ["G1:host"]\ncontrols = ["%s"]\n' "$2" "$3"
  printf '\n[[gate.part]]\nmilestone = "M0"\nstatus = "not-run"\nmeasured = ""\nevidence = []\n'
  printf 'recorded = { date = "", session = "", implemented_by = "" }\n'
}
control_row() { # id gate
  printf '\n[[control]]\nid = "%s"\nseed = "%s"\ngate = ["%s"]\nkind = "planted-input"\n' "$1" "$2" "$2"
  printf 'target = "frob-conformance::test::e2e"\ndefect = "planted defect for %s"\n' "$2"
  printf 'expect = "fails with the planted defect"\nfixture = "fixtures/e2e.toml"\ndue = "M0"\n'
}
{
  printf '# Scratch gate register (RC2-08 e2e). This header must survive a recording.\n#\n# Second header line.\n\n'
  printf 'schema = "frob.gates/1"\n'
  gate_row GATE-E2E-01 "spectral radius <= 0.95" NC-0001
  printf '\n# Banner between gates: must survive too.\n'
  gate_row GATE-E2E-02 "spectral radius <= 0.90" NC-0002
} > "${SCRATCH}/registries/gates.toml"
{
  printf '# Scratch controls (RC2-08 e2e). This header must survive a recording.\n'
  printf 'schema = "frob.gauntlet.controls/1"\n'
  control_row NC-0001 GATE-E2E-01
  control_row NC-0002 GATE-E2E-02
} > "${SCRATCH}/crates/frob-conformance/registry/controls.toml"

e2e_step generate "The generator writes a derived ClaimId into each M0 row and changes no other line"
cp "${SCRATCH}/registries/gates.toml" "${E2E_WORK_DIR}/gates_self_named.toml"
e2e_cmd --name check_self_named --expect-exit 1 -- "${CLAIM_IDS[@]}" --root "${SCRATCH}"
# shellcheck disable=SC2016 # the backticks are literal text in the check's output
e2e_assert_eq check_self_named_rows "$(grep -c ': claim_id is `GATE-E2E-0[12]`' "${E2E_LAST_STDOUT}" || true)" "2"
e2e_cmd --name write_ids -- "${CLAIM_IDS[@]}" --root "${SCRATCH}" --write
e2e_assert_eq write_ids_rows "$(grep -c '^wrote GATE-E2E-0[12]$' "${E2E_LAST_STDOUT}" || true)" "2"
e2e_assert_eq generator_diff_lines \
  "$(changed_lines "${E2E_WORK_DIR}/gates_self_named.toml" "${SCRATCH}/registries/gates.toml")" "4"
e2e_assert_eq generator_only_claim_id_lines \
  "$(diff "${E2E_WORK_DIR}/gates_self_named.toml" "${SCRATCH}/registries/gates.toml" | grep '^[<>]' | grep -vc '^[<>] claim_id = ' || true)" "0"
ID1="$(sed -n 's/^claim_id = "\(clm:[0-9a-f]\{64\}\)"$/\1/p' "${SCRATCH}/registries/gates.toml" | head -n 1)"
echo "derived GATE-E2E-01 claim_id=${ID1}"
e2e_assert_eq derived_id_shape "${#ID1}" "68"
e2e_cmd --name check_after_write -- "${CLAIM_IDS[@]}" --root "${SCRATCH}"

e2e_step stale_threshold "One word of a threshold changed without regenerating fails the check and names the row"
cp "${SCRATCH}/registries/gates.toml" "${E2E_WORK_DIR}/gates_derived.toml"
python3 -B -c '
import sys
p = sys.argv[1]
s = open(p).read()
old = "threshold = \"spectral radius <= 0.95\""
assert s.count(old) == 1
open(p, "w").write(s.replace(old, "threshold = \"spectral norm <= 0.95\""))
' "${SCRATCH}/registries/gates.toml"
expected_exit=1
stale_cmd_name="check_stale_threshold"
if e2e_plant stale-threshold; then
  expected_exit=0
  stale_cmd_name="stale-threshold:check_stale_threshold"
fi
e2e_cmd --name "${stale_cmd_name}" --expect-exit "${expected_exit}" -- "${CLAIM_IDS[@]}" --root "${SCRATCH}"
# shellcheck disable=SC2016 # the backticks are literal text in the check's output
e2e_assert_eq stale_threshold_names_row "$(grep -c '^GATE-E2E-01: claim_id is `clm:' "${E2E_LAST_STDOUT}" || true)" "1"
cp "${E2E_WORK_DIR}/gates_derived.toml" "${SCRATCH}/registries/gates.toml"
e2e_cmd --name check_restored -- "${CLAIM_IDS[@]}" --root "${SCRATCH}"

# GATE-E2E-02 goes back to its own name: the state of 409 rows before RC2-08.
python3 -B -c '
import re, sys
p = sys.argv[1]
s = open(p).read()
s, n = re.subn(r"(id = \"GATE-E2E-02\"\nkind = \"convergence\"\nclaim = \"known-answer\"\n)claim_id = \"clm:[0-9a-f]{64}\"",
               "\\1claim_id = \"GATE-E2E-02\"", s)
assert n == 1
open(p, "w").write(s)
' "${SCRATCH}/registries/gates.toml"
git -C "${SCRATCH}" add -A registries crates
git -C "${SCRATCH}" commit -q -m "scratch registers" -m "Frob-Session: session:impl-e2e"
SCRATCH_HEAD="$(git -C "${SCRATCH}" rev-parse HEAD)"
echo "scratch registers committed at ${SCRATCH_HEAD}"

STACK_HEAD="$(tr -d '[:space:]' < "${E2E_REPO_ROOT}/receipts/HEAD")"
receipt_file() { # gate control value -> prints the BLAKE3 hash; writes target/gauntlet/receipts/<hash>.json
  local tmp="${E2E_WORK_DIR}/receipt_$1.json" hash
  printf '{"build_identity":"depgraph-receipt","commit":"%s","controls":[{"gate":"%s","id":"%s","outcome":"caught"}],"counts":{"fail":0,"obligations":0,"pass":1,"refused":0,"skipped":0},"dirty":false,"entries":[{"determinism":"D0","id":"ka:e2e","measured":{"name":"rho","threshold":"<= 0.95","unit":"1","value":"%s"},"outcome":"pass","site":"host","synthetic":false}],"filter":"gate:%s","fingerprint":"host-e2e","gates":[{"id":"%s","line":"pass"}],"profile":"dev","schema":"frob.gauntlet.receipt/1","seed":42,"session":"session:runner","stack_dev":false,"stack_receipt":"sr:%s","started":"2026-12-21T12:00:00Z","tier":"G1","toolchain":"rustc-nightly-2026-07-06","wall_ms":5}' \
    "${SCRATCH_HEAD}" "$1" "$2" "$3" "$1" "$1" "${STACK_HEAD}" > "${tmp}"
  hash="$("${B3SUM_BIN}" --no-names "${tmp}")"
  cp "${tmp}" "${SCRATCH}/target/gauntlet/receipts/${hash}.json"
  printf '%s\n' "${hash}"
}
HASH1="$(receipt_file GATE-E2E-01 NC-0001 0.9207)"
HASH2="$(receipt_file GATE-E2E-02 NC-0002 0.8807)"
echo "receipts: GATE-E2E-01 ${HASH1}, GATE-E2E-02 ${HASH2}"

e2e_step record_pass "Recording the gate that holds its derived id passes and edits only the recorded lines"
cp "${SCRATCH}/registries/gates.toml" "${E2E_WORK_DIR}/gates_before_record.toml"
cp "${SCRATCH}/crates/frob-conformance/registry/controls.toml" "${E2E_WORK_DIR}/controls_before_record.toml"
e2e_cmd --name record_derived_gate -- env FROB_SESSION=session:reviewer-e2e \
  "${RECORD_GATE[@]}" record --repo-root "${SCRATCH}" --gate GATE-E2E-01 --receipt "${HASH1}" --date 2026-12-21
n="$(changed_lines "${E2E_WORK_DIR}/gates_before_record.toml" "${SCRATCH}/registries/gates.toml")"
echo "gates.toml diff: ${n} lines changed"
e2e_assert_eq register_diff_changes_lines "$([ "${n}" -gt 0 ] && echo yes || echo no)" "yes"
part_lo="$(grep -n '^\[\[gate.part\]\]$' "${E2E_WORK_DIR}/gates_before_record.toml" | head -n 1 | cut -d: -f1)"
e2e_assert_eq register_diff_inside_recorded_part \
  "$(only_block_changed "${E2E_WORK_DIR}/gates_before_record.toml" "${SCRATCH}/registries/gates.toml" "${part_lo}")" "yes"
e2e_assert_eq recorded_status "$(grep -c '^status = "pass"$' "${SCRATCH}/registries/gates.toml" || true)" "1"
comments_before="$(grep -c '^#' "${E2E_WORK_DIR}/gates_before_record.toml" || true)"
comments_after="$(grep -c '^#' "${SCRATCH}/registries/gates.toml" || true)"
echo "gates.toml comment lines: ${comments_before} before, ${comments_after} after"
expected_comments="${comments_before}"
comments_assert="register_comments_survive"
if e2e_plant comments-dropped; then
  expected_comments=0
  comments_assert="comments-dropped:register_comments_survive"
fi
e2e_assert_eq "${comments_assert}" "${comments_after}" "${expected_comments}"
n="$(changed_lines "${E2E_WORK_DIR}/controls_before_record.toml" "${SCRATCH}/crates/frob-conformance/registry/controls.toml")"
echo "controls.toml diff: ${n} lines changed"
e2e_assert_eq controls_diff_one_line "${n}" "1"
e2e_assert_eq controls_last_seen_added \
  "$(diff "${E2E_WORK_DIR}/controls_before_record.toml" "${SCRATCH}/crates/frob-conformance/registry/controls.toml" | grep -c '^> last_seen = { caught = true, session = "session:reviewer-e2e", date = "2026-12-21" }$' || true)" "1"
e2e_assert_eq controls_comment_survives \
  "$(grep -c '^# Scratch controls' "${SCRATCH}/crates/frob-conformance/registry/controls.toml" || true)" "1"
e2e_assert_eq history_lines \
  "$(wc -l < "${SCRATCH}/crates/frob-conformance/registry/control_history.ndjson" | tr -d ' ')" "1"

e2e_step record_self_named "Recording a gate whose claim_id is its own name is refused with evidence-unresolved"
cp "${SCRATCH}/registries/gates.toml" "${E2E_WORK_DIR}/gates_before_refusal.toml"
expected_exit=3
self_named_cmd_name="record_self_named_gate"
if e2e_plant self-named-pass; then
  expected_exit=0
  self_named_cmd_name="self-named-pass:record_self_named_gate"
fi
e2e_cmd --name "${self_named_cmd_name}" --expect-exit "${expected_exit}" -- env FROB_SESSION=session:reviewer-e2e \
  "${RECORD_GATE[@]}" record --repo-root "${SCRATCH}" --gate GATE-E2E-02 --receipt "${HASH2}" --date 2026-12-21
reason="$(grep -Eo '^reason=[a-z-]+' "${E2E_LAST_STDERR}" | head -n 1 || true)"
echo "GATE-E2E-02 (claim_id GATE-E2E-02): ${reason:-no reason}"
e2e_assert_eq self_named_reason "${reason}" "reason=evidence-unresolved"
e2e_assert_eq self_named_register_unchanged \
  "$(digest "${SCRATCH}/registries/gates.toml")" "$(digest "${E2E_WORK_DIR}/gates_before_refusal.toml")"

e2e_step checkout_digest_after "The checkout's registries/gates.toml is byte-identical"
e2e_assert_eq checkout_gates_unchanged "$(digest "${CHECKOUT_GATES}")" "${CHECKOUT_BEFORE}"
