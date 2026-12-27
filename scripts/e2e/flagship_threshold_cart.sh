#!/usr/bin/env bash
# e2e: bead=RC2-02 milestone=M1 labels=m1,referee,contact,verb:eval.compare,flagship gates= seed=1 timeout_s=3600 needs=cpu plants=identical,swapped,weak-drive
# The README question through the built CLI: the 60 mm and the 75 mm cart of fixtures/flagship over
# the same sill worlds on contact physics, paired by world address. Two processes give the same
# digest, a world re-run alone gives its row, swapping the arguments swaps every row, and the answer
# names where each cart wins. No winner is coded in.
# Needs a frob built with --features referee. A debug frob ran 256 worlds in 14 minutes on 8 cores
# of a loaded machine, so the script takes about half an hour; FLAGSHIP_WORLDS sets fewer, as for the plants:
#   FLAGSHIP_WORLDS=32 scripts/e2e/run-all.sh --script flagship_threshold_cart --verify-plants
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"
e2e_init flagship_threshold_cart RC2-02 "$@"

if [ "${E2E_DRY_RUN:-0}" = "1" ] || [ ! -x "${FROB_BIN}" ]; then
  e2e_skip "Needs a frob built with --features referee"
  exit 77
fi
WORLDS="${FLAGSHIP_WORLDS:-256}"
SWAP_WORLDS=32
if [ "${WORLDS}" -lt "${SWAP_WORLDS}" ]; then
  SWAP_WORLDS="${WORLDS}"
fi

# Designs are named by relative paths, so every command runs in the work directory.
cd "${E2E_WORK_DIR}"
cp "${E2E_REPO_ROOT}/fixtures/flagship/cart-60.xml" "${E2E_REPO_ROOT}/fixtures/flagship/cart-75.xml" .
A=cart-60.xml
B=cart-75.xml
if e2e_plant identical; then
  B=cart-60.xml
elif e2e_plant weak-drive; then
  sed 's/forcerange="-1.2 1.2"/forcerange="-0.4 0.4"/' cart-60.xml > weak-60.xml
  sed 's/forcerange="-1.2 1.2"/forcerange="-0.4 0.4"/' cart-75.xml > weak-75.xml
  A=weak-60.xml
  B=weak-75.xml
fi

# compare NAME BASELINE CANDIDATE ARGS...: one comparison in its own process under its own key.
compare() {
  local name="$1" baseline="$2" candidate="$3"
  shift 3
  e2e_cmd --name "${name}" -- "${FROB_BIN}" eval compare "${baseline}" "${candidate}" \
    --task sill-crossing --run-seed 1 --tier referee --key "${name}" --json "$@"
  cp "${E2E_LAST_STDOUT}" "${name}.json"
}

e2e_step compare "Both carts over ${WORLDS} sill worlds, each at two step lengths"
compare main "${A}" "${B}" --worlds "${WORLDS}"
e2e_assert_json main_completed /result/outcome completed
# A crossing depends on the lip laws, which the default (round-newton) fails: the comparison runs
# under the first profile of the registry's order that passes them (RC2-12, step 4).
e2e_assert_json main_contact_profile /result/contact_profile/name round-pgs-noslip-stiff
e2e_assert_json main_profile_needs_lip /result/contact_profile/needs/1 lip.front-0.7
main_digest="$(e2e_get /result/digest)"
python3 - main.json <<'PY' > main.summary
import json, sys
r = json.load(open(sys.argv[1]))["result"]
for arm in ("baseline", "candidate"):
    for k, v in r[arm]["counts"].items():
        print(f"{arm}_{k} {v}")
for k, v in r["pairs"].items():
    print(f"pairs_{k} {v}")
print(f"e_candidate {r['verdict']['e_candidate']}")
print(f"e_baseline {r['verdict']['e_baseline']}")
print(f"answer {r['verdict']['answer']}")
print(f"crossed_12_mm_up {sum(1 for w in r['rows'] if w['lip_mm'] >= 12 and 'crossed' in (w['baseline'], w['candidate']))}")
print(f"wins {r['answer']['baseline_wins'] + r['answer']['candidate_wins']}")
print(f"wall_s {r['wall_s']}")
PY
value() { awk -v k="$1" '$1 == k { print $2 }' main.summary; }
for arm in baseline candidate; do
  for k in crossed stuck tipped unresolved unknown; do
    e2e_metric "${arm}_${k}" "$(value "${arm}_${k}")" worlds --observe
  done
done
for k in both baseline_only candidate_only neither excluded; do
  e2e_metric "pairs_${k}" "$(value "pairs_${k}")" worlds --observe
done
e2e_metric e_candidate "$(value e_candidate)" wealth --observe
e2e_metric e_baseline "$(value e_baseline)" wealth --observe
e2e_metric wall_s "$(value wall_s)" s --observe
e2e_metric load_average "$(sysctl -n vm.loadavg 2>/dev/null | awk '{print $2}' || cut -d' ' -f1 /proc/loadavg)" load --observe
# A 0.4 N m drive may still take a 6 mm lip with a light load aft; at 12 mm it needs 0.57 N m
# with the lightest payload, so there the weak carts must both fail (RC2-02's control).
e2e_assert_num carts_cross_12_mm_or_more:weak-drive "$(value crossed_12_mm_up)" ">" 0
e2e_assert_num carts_differ_somewhere:identical:weak-drive "$(value wins)" ">" 0
# Unresolved and unknown worlds are counted, never passed or failed; more than a few means the
# contact settings are wrong again (RC2-02).
e2e_assert_num few_unresolved_or_unknown "$(value pairs_excluded)" "<=" "$(( WORLDS / 16 ))"
python3 - main.json <<'PY' > matrix.txt
import json, sys
r = json.load(open(sys.argv[1]))["result"]
print("payload_kg mu both baseline_only candidate_only neither excluded")
for c in r["by_payload_friction"]:
    print(c["payload_kg"], c["mu"], c["both"], c["baseline_only"], c["candidate_only"], c["neither"], c["excluded"])
print("lip_mm both baseline_only candidate_only neither excluded")
for c in r["by_lip"]:
    print(c["lip_mm"], c["both"], c["baseline_only"], c["candidate_only"], c["neither"], c["excluded"])
PY
e2e_assert_file pass_matrix matrix.txt

e2e_step repeat "Another process with a fresh key gives the same digest"
compare again "${A}" "${B}" --worlds "${WORLDS}"
e2e_assert_json same_digest /result/digest "${main_digest}"

e2e_step alone "Three world addresses re-run alone give their rows"
for w in 0 $(( WORLDS / 2 )) $(( WORLDS - 1 )); do
  compare "world_${w}" "${A}" "${B}" --worlds "${WORLDS}" --world "${w}"
  want="$(python3 -c 'import json, sys; r = json.load(open(sys.argv[1]))["result"]["rows"]; print(next(x["digest"] for x in r if x["world"] == int(sys.argv[2])))' main.json "${w}")"
  e2e_assert_json "world_${w}_same_row" /result/rows/0/digest "${want}"
done

e2e_step swap "Swapping the two designs swaps every row"
first="${B}"
second="${A}"
if e2e_plant swapped; then
  first="${A}"
  second="${B}"
fi
compare swap "${first}" "${second}" --worlds "${SWAP_WORLDS}"
mirrored="$(python3 - main.json swap.json "${SWAP_WORLDS}" <<'PY'
import json, sys
main = {r["world"]: r for r in json.load(open(sys.argv[1]))["result"]["rows"]}
swap = json.load(open(sys.argv[2]))["result"]["rows"]
n = int(sys.argv[3])
same = sum(
    1 for s in swap
    if s["world"] < n and (s["baseline"], s["candidate"]) == (main[s["world"]]["candidate"], main[s["world"]]["baseline"])
)
asym = sum(1 for w in range(n) if main[w]["baseline"] != main[w]["candidate"])
print(same, asym)
PY
)"
read -r same asym <<< "${mirrored}"
e2e_metric swap_rows_mirrored "${same}" worlds --observe
e2e_metric swap_rows_that_differ "${asym}" worlds --observe
e2e_assert_eq swap_mirrors_every_row:swapped "${same}" "${SWAP_WORLDS}"
# The swap shows something only if some row differs between the carts.
e2e_assert_num swap_rows_differ:identical:weak-drive "${asym}" ">" 0

e2e_step refusals "What cannot run is refused by the argument that caused it"
e2e_expect_refusal FROB-REF-734 5 -- "${FROB_BIN}" eval compare ../cart-60.xml "${B}" \
  --task sill-crossing --worlds 1 --run-seed 1 --tier referee --json
# A mesh is no robot file. A URDF is one, so one that is not there is refused as unreadable.
e2e_expect_refusal FROB-REF-724 5 -- "${FROB_BIN}" eval compare cart-60.obj "${B}" \
  --task sill-crossing --worlds 1 --run-seed 1 --tier referee --json
e2e_expect_refusal FROB-REF-802 3 -- "${FROB_BIN}" eval compare cart-60.urdf "${B}" \
  --task sill-crossing --worlds 1 --run-seed 1 --tier referee --json
e2e_assert_json missing_urdf_pointer /refusal/pointer /baseline
e2e_expect_refusal FROB-REF-802 3 -- "${FROB_BIN}" eval compare "${A}" "${B}" \
  --task sill-crossing --worlds 4 --world 4 --run-seed 1 --tier referee --json
# A named profile that fails a lip law (the default does) is refused with the law and a profile that
# passes (RC2-12, acceptance 5); a name the registry lacks is refused by the input schema.
e2e_expect_refusal FROB-REF-802 3 -- "${FROB_BIN}" eval compare "${A}" "${B}" \
  --task sill-crossing --worlds 1 --run-seed 1 --tier referee --contact-profile round-newton --json
e2e_assert_json named_profile_pointer /refusal/pointer /contact_profile
e2e_assert_json named_profile_law /refusal/required "a contact profile that passes lip.front-0.7"
e2e_assert_json named_profile_passing /refusal/repairs/0/action "--contact-profile round-pgs-noslip-stiff"
e2e_expect_refusal FROB-REF-802 3 -- "${FROB_BIN}" eval compare "${A}" "${B}" \
  --task sill-crossing --worlds 1 --run-seed 1 --tier referee --contact-profile round-cone --json
e2e_assert_json unknown_profile_pointer /refusal/pointer /contact_profile
