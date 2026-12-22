#!/usr/bin/env bash
# e2e: bead=N13-27 milestone=M1 labels=marrow,frob-lie,pilot gates=GATE-GAUNT-08 seed=0 timeout_s=60 needs=cpu
set -euo pipefail
# shellcheck source=scripts/e2e/lib.sh
source "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)/lib.sh"
cd "$E2E_REPO_ROOT"
program=pilots/c01-lattice-mobility/mobility.py
protocol=docs/delivery/pilots/marrow-lattice-mobility.md
frob_disk_preflight "${BIG_SCRATCH:-${TMPDIR:-/tmp}}" 2
e2e_init pilot_c01 N13-27 "scope=standalone rational program before analyze.mobility" "$@"
if [ "${E2E_DRY_RUN:-0}" = 1 ]; then exit 77; fi
cd "$E2E_REPO_ROOT"
e2e_gate GATE-GAUNT-08

e2e_step registration "Verify the recorded protocol and the committed measuring program"
e2e_cmd --name committed --expect-exit 0 -- python3 -I -B "$program" --check
e2e_assert_json protocol /protocol "blake3:$(b3sum --no-names "$protocol")"
e2e_assert_json program /tool "blake3:$(b3sum --no-names "$program")"
prior="$(jq -r '.prior // empty' "$E2E_LAST_STDOUT")"

e2e_step exact "Admit exact loop products, then compare the lattice with independent minors"
e2e_cmd --name reference --expect-exit 0 -- python3 -I -B "$program"
data="$E2E_LAST_STDOUT"
digest="blake3:$(b3sum --no-names "$data")"
printf 'receipt=%s output=%s\n' "$digest" "$data"
if [ -n "$prior" ]; then
    e2e_assert_eq immutable_first_output "$digest" "$prior"
fi
e2e_assert_json pilot /pilot PILOT-C-01
jq -c '.findings[]' "$data"
for name in sarrus sarrus345 bennett fourbar; do
    case "$name" in
        sarrus|sarrus345) count=0; rank=5 ;;
        bennett|fourbar) count=-2; rank=3 ;;
    esac
    e2e_metric "$name.admitted" "$(jq -r --arg k "$name" '.cases[$k]|length' "$data")" cases "==" 5
    for i in 0 1 2 3 4; do
        key="$name.$i"
        e2e_assert_json "$key.identity" "/cases/$name/$i/closed" true
        read -r g r m l <<< "$(jq -r --arg k "$name" --argjson i "$i" \
            '.cases[$k][$i]|[.count,.rank,.mobility,.lattice.value]|@tsv' "$data")"
        e2e_metric "$key.count" "$g" dof "==" "$count"
        e2e_metric "$key.rank" "$r" columns "==" "$rank"
        e2e_metric "$key.mobility" "$m" dof "==" 1
        if [ "$name" = bennett ]; then
            e2e_assert_eq "$key.lattice" "$l" undecided
        else
            e2e_metric "$key.lattice" "$l" dof "==" 1
        fi
    done
done
e2e_assert_json pure_edit_refused /controls/single_length_edit_rejected true
e2e_assert_json compensated_rank /reassembled_bennett/rank 4
e2e_assert_json compensated_rigid /reassembled_bennett/mobility 0
e2e_assert_json wrong_unfilled_intersection /controls/wrong_unfilled_intersection true
e2e_assert_json count_only /controls/cx_019_count true
e2e_assert_json invalid_sample /controls/sample_admission true
verdict="$(jq -r .verdict "$data")"

e2e_step potency "Require each planted rule to fail at all affected poses"
plant_guard="${E2E_WORK_DIR}/check_plant.py"
cat > "$plant_guard" <<'PY'
import json, subprocess, sys

program, plant, reason, arm, expected = (
    sys.argv[1],
    sys.argv[2],
    sys.argv[3],
    sys.argv[4],
    int(sys.argv[5]),
)
proc = subprocess.run(
    [sys.executable, "-I", "-B", program, "--plant", plant],
    capture_output=True,
    text=True,
)
sys.stdout.write(proc.stdout)
if proc.stderr:
    sys.stderr.write(proc.stderr)
if proc.returncode != 0:
    sys.exit(0)
try:
    doc = json.loads(proc.stdout)
except Exception:
    sys.exit(0)
if not isinstance(doc, dict) or doc.get("verdict") != "falsifier-holds":
    sys.exit(0)
findings = doc.get("findings")
if not isinstance(findings, list) or len(findings) != expected:
    sys.exit(0)
hits = {
    (f.get("linkage"), f.get("sample"))
    for f in findings
    if isinstance(f, dict)
    and f.get("reason") == reason
    and isinstance(f.get("linkage"), str)
    and f["linkage"].startswith(arm)
}
sys.exit(1 if len(hits) == expected else 0)
PY
for plant in bennett-number sarrus-plane; do
    case "$plant" in
        bennett-number) reason="number-on-bennett"; expected=5; arm=bennett ;;
        sarrus-plane) reason="rank-disagreement"; expected=10; arm=sarrus ;;
    esac
    e2e_expect_caught "$plant" --gate GATE-GAUNT-08 -- \
        python3 -I -B "$plant_guard" "$program" "$plant" "$reason" "$arm" "$expected"
    e2e_assert_json "$plant.caught" /verdict falsifier-holds
    caught="$(jq --arg reason "$reason" --arg arm "$arm" \
        '[.findings[] | select(.reason==$reason and (.linkage|startswith($arm))) | [.linkage,.sample]] | unique | length' \
        "$E2E_LAST_STDOUT")"
    e2e_metric "$plant.hits" "$caught" cases "==" "$expected"
    e2e_metric "$plant.total" "$(jq '.findings|length' "$E2E_LAST_STDOUT")" cases "==" "$expected"
done
e2e_step decision "PILOT-C-01 $verdict under KILL-MARROW-LATTICE"
e2e_assert_eq decision "$verdict" falsifier-rejected --gate GATE-GAUNT-08
e2e_cmd --name identities --expect-exit 0 -- python3 -I -B "$program" --test
e2e_assert_eq tests_pass "$(jq -r '(.tests|all) and .count==(.tests|length) and .count>0' "$E2E_LAST_STDOUT")" true
