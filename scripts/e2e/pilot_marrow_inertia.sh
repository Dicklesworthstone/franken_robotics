#!/usr/bin/env bash
# e2e: bead=N13-29 milestone=M1 labels=marrow,frob-algebra,pilot seed=0 timeout_s=60 needs=cpu
set -euo pipefail
# shellcheck source=scripts/e2e/lib.sh
source "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)/lib.sh"
cd "$E2E_REPO_ROOT"
base=tools/pilots/marrow_inertia
script="$base/geodesic.py"
if [ "${1:-}" = --dry-run ] || [ "${E2E_DRY_RUN:-0}" = 1 ]; then
    printf 'python3 -I -B %s\n' "$script --check" "$script" "$base/test_geodesic.py"
    exit 77
fi
frob_disk_preflight "${BIG_SCRATCH:-${TMPDIR:-/tmp}}" 2
e2e_init pilot_marrow_inertia N13-29 tool=host evidence=none \
    "scope=arithmetic pilot, no frob verb" "script=$(b3sum --no-names "$script")" "$@"
cd "$E2E_REPO_ROOT"
e2e_step registration "Check the exact script and protocol against PILOT-MARROW-03"
e2e_cmd --name registration -- python3 -I -B "$script" --check
e2e_assert_eq registered "$E2E_LAST_EXIT" 0
if [ "$E2E_LAST_EXIT" != 0 ]; then exit 1; fi
e2e_assert_eq tool "$(cat "$E2E_LAST_STDOUT")" "blake3:$(b3sum --no-names "$script")"

e2e_step geodesic "Measure outward enclosures and compare the shifted body"
e2e_cmd --name transport -- python3 -I -B "$script"
e2e_assert_eq measured "$E2E_LAST_EXIT" 0
if [ "$E2E_LAST_EXIT" != 0 ]; then cat "$E2E_LAST_STDERR" >&2; exit 1; fi
data="$E2E_LAST_STDOUT"
e2e_assert_json pilot /pilot PILOT-MARROW-03
e2e_assert_json bits /fractional_bits 200
e2e_assert_json moment_zero /zero_times/0 16/15
e2e_assert_json mass_zero /zero_times/1 4/3
e2e_assert_json planted_entrywise /entrywise_detected true
e2e_assert_json cube /midpoint true
for direction in forward backward; do
    e2e_assert_eq "${direction}_count" "$(jq -er ".$direction | length" "$data")" 10
    for i in {0..9}; do
        row="/$direction/$i"
        point="$(jq -er ".${direction}[$i].t" "$data")"
        key="${direction}_$i"
        e2e_assert_json "${key}_positive" "$row/positive" true
        e2e_metric "${key}_t" "$point" ratio
        e2e_metric "${key}_geodesic" "$(jq -er ".${direction}[$i].min_lower" "$data")" SI '>' 0
        e2e_metric "${key}_euclidean" "$(jq -er ".${direction}[$i].linear_min" "$data")" SI
        if [ "$direction" = forward ]; then
            for check in overlaps narrow positive; do
                e2e_assert_json "${key}_shift_$check" "$row/transport/$check" true
            done
        fi
    done
done
digest="blake3:$(b3sum --no-names "$data")"
prior="$(python3 -I -B - <<'PY'
import tomllib
with open("crates/frob-conformance/registry/pilots.toml", "rb") as stream:
    row, = (r for r in tomllib.load(stream)["pilot"] if r["id"] == "PILOT-MARROW-03")
if row.get("result"):
    print(row["result"][0]["receipt"])
PY
)"
if [ -n "$prior" ]; then e2e_assert_eq first_receipt "$digest" "$prior"; fi
e2e_step controls "Recheck the tenth powers in rationals and exercise invalid domains"
e2e_cmd --name exact -- python3 -I -B "$base/test_geodesic.py" -v
e2e_assert_eq tests "$E2E_LAST_EXIT" 0
printf 'verdict=%s receipt=%s output=%s\n' "$(jq -er .verdict "$data")" "$digest" "$data"
