#!/usr/bin/env bash
# Build-free checks of the frozen protocol and funding responses. The
# synthetic reports here are never installed in the register or E2E logs.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/../../.." || exit 2
# shellcheck source=scripts/e2e/pilot_ingest_inspect.sh
source scripts/e2e/pilot_ingest_inspect.sh

preview() {
  local rc=0 output
  output=$(FROB_E2E_SEED=invalid "$BASH" scripts/e2e/pilot_ingest_inspect.sh "$@") || rc=$?
  [[ $rc == 77 && $output == '[dry-run] pilot_ingest_inspect.sh' ]]
}
preview --dry-run
E2E_DRY_RUN=1 preview --measure-only

checklist=docs/pilots/hab-ingest-inspect.md
register=crates/frob-conformance/registry/pilots.toml
freeze=$(git log --diff-filter=A --format=%H -- "$checklist" | tail -n 1)
git merge-base --is-ancestor "$freeze" HEAD
digest="blake3:$(git show "$freeze:$checklist" | b3sum --no-names)"
[[ $digest == "blake3:$(b3sum --no-names "$checklist")" ]]
ingest_funding "$register" "$digest"
ingest_funding <(git show "$freeze:$register") "$digest" | grep -Fx 'registered -'

# Independent known answers for the inputs, without invoking the Rust inspector.
python3 -B - tools/pilots/ingest_inspect/fixtures <<'PY'
import itertools
import json
import math
from pathlib import Path
import sys

fixtures = Path(sys.argv[1])
for name in ("complete", "three_landmarks", "missing_coverage", "unstated_axis"):
    doc = json.loads((fixtures / (name + ".json")).read_bytes())
    assert doc["synthetic"] is True and doc["geometry"]["units"] == "m", name
    scale = doc["scale_witness"]
    assert (scale["true_size_m"], scale["measured_size_m"], scale["uncertainty_m"]) == (0.8, 0.796, 0.004)
    assert scale["object"] and scale["surveyed"] is False, name
    marks = doc["landmarks"]["points"]
    assert doc["landmarks"]["frame"] and len({p["id"] for p in marks if p["id"]}) == len(marks)
    points = [p["xyz_m"] for p in marks]
    assert len(points) == (3 if name == "three_landmarks" else 4), name
    ratio = None
    if len(points) == 4:
        a, b, c, d = points
        u, v, w = ([x - y for x, y in zip(p, a)] for p in (b, c, d))
        det = sum(u[i] * (v[(i+1)%3] * w[(i+2)%3] - v[(i+2)%3] * w[(i+1)%3]) for i in range(3))
        longest = max(math.dist(p, q) for p, q in itertools.combinations(points, 2))
        ratio = abs(det) / (6 * longest**3)
        assert math.isclose(ratio, math.sqrt(2) / 24) and ratio >= 0.01, name
    if name == "missing_coverage":
        assert "coverage" not in doc, name
    else:
        assert doc["coverage"]["distinguishes_unknown"] is True and doc["coverage"]["path"], name
    if name == "unstated_axis":
        assert "coordinate_contract" not in doc, name
    else:
        assert doc["coordinate_contract"]["handedness"] and doc["coordinate_contract"]["up_axis"], name
    print(f"synthetic input {name}: landmarks={len(points)} V/L^3={ratio}")
PY

base=$(frob_scratch_dir frob-ingest-funding-test)
mkdir -p "$base"
scratch=$(mktemp -d "$base/case.XXXXXXXX")
row="$scratch/pilots.toml"
bead="$scratch/bead.json"
package="$scratch/package.json"

sample() {
  local status=$1
  cat >"$row" <<TOML
schema = "frob.gauntlet.pilot/1"
[[pilot]]
id = "PILOT-HAB-03"
mechanism = "twin"
bead = "N19c-01"
work_package = "WP-32"
gated_beads = ["N19c-02", "N19c-03", "N19c-04", "N19c-05", "N19c-07", "BD-398"]
protocol = { path = "$checklist", blake3 = "$digest" }
fallback = { ships = "surveyed proxy (N19c-06)", kill_gate = "KILL-INGEST" }
status = "$status"
TOML
  if [ "$status" != registered ]; then
    cat >>"$row" <<TOML
[[pilot.result]]
protocol_blake3 = "$digest"
verdict = "$status"
site = "host"
synthetic = false
receipt = "blake3:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
TOML
  fi
  jq -n --arg status "$status" '
    (if $status == "falsifier-rejected"
     then {fundable:true, reason:null, fallback:null, kill_gate:null}
     else {fundable:false, reason:$status, fallback:"surveyed proxy (N19c-06)", kill_gate:"KILL-INGEST"} end)
    as $decision | $decision + {bead:"N19c-04", work_package:"WP-32",
      mechanisms:[$decision + {mechanism:"twin",pilot_ids:["PILOT-HAB-03"]}]}' >"$bead"
  jq '{work_package, status:"Partial", mechanisms:[
    {mechanism:"other", pilot_ids:["other"], fundable:(.fundable|not)}, .mechanisms[0]]}' "$bead" >"$package"
}

reject() {
  if ingest_funding "$@"; then
    printf 'inconsistent funding response passed\n' >&2
    exit 1
  fi
}

for state in registered falsifier-holds falsifier-rejected; do
  sample "$state"
  [[ $(ingest_funding "$row" "$digest" "$bead" "$package") == "$state" ]]
  reject "$row" "$digest" <(jq '.fundable |= not' "$bead") "$package"
  reject "$row" "$digest" <(jq '.reason = "other"' "$bead") "$package"
  reject "$row" "$digest" <(jq '.mechanisms += [.mechanisms[0]]' "$bead") "$package"
  reject "$row" "$digest" "$bead" <(jq '.mechanisms[1].fundable |= not' "$package")
  reject "$row" "$digest" "$bead" <(jq '.status = "Blocked"' "$package")
done
sample falsifier-holds
reject "$row" "$digest" <(jq '.fallback = null' "$bead") "$package"
reject "$row" "$digest" "$bead" <(jq '.mechanisms[1].kill_gate = null' "$package")
reject "$row" "blake3:wrong"
reject <(sed 's/N19c-07/N19c-06/' "$row") "$digest"
reject <(sed 's/synthetic = false/synthetic = true/' "$row") "$digest"
reject <(sed 's/verdict = "falsifier-holds"/verdict = "falsifier-rejected"/' "$row") "$digest"
printf 'PASS: CLI previews, frozen checklist, registered and both inspection outcomes, 21 negative controls\n'
