#!/usr/bin/env bash
# e2e: bead=N19b-12 milestone=M6 labels=frob-scene,frontier,habitat,m6,pilot gates=KILL-SLOSH seed=0 timeout_s=600 needs=cpu plants=short-deep-box,long-box,worked-box,edited-protocol
# A negative measurement is valid. An unverified registry is not a full pass.
set -euo pipefail
# shellcheck source=scripts/e2e/lib.sh
source "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)/lib.sh"

MEASURE_ONLY="0"
PASS_ARGS=()
for arg in "$@"; do
  if [ "$arg" = "--measure-only" ]; then
    MEASURE_ONLY="1"
  else
    PASS_ARGS=(${PASS_ARGS[@]+"${PASS_ARGS[@]}"} "$arg")
  fi
done

cd "$E2E_REPO_ROOT" || exit 2
e2e_init "pilot_slosh_band" "N19b-12" ${PASS_ARGS[@]+"${PASS_ARGS[@]}"}
if [ "${E2E_DRY_RUN:-0}" = 1 ]; then exit 77; fi
frob_disk_preflight "$E2E_WORK_DIR" 1
e2e_gate "KILL-SLOSH"
pilot="$E2E_REPO_ROOT/tools/pilots/slosh_band/slosh_band.py"

if e2e_plant "short-deep-box"; then
  e2e_step "plant_short_deep_box" "Hand the short-deep control the worked box; its falsifier-holds check must fail"
  e2e_cmd --name "plant_short-deep-box" -- python3 -B "$pilot" --plant worked
  e2e_assert_json "short-deep-box:caught" /verdict falsifier-holds --gate "KILL-SLOSH"
  exit 0
fi
if e2e_plant "long-box"; then
  e2e_step "plant_long_box" "Hand the long control the worked box; its falsifier-holds check must fail"
  e2e_cmd --name "plant_long-box" -- python3 -B "$pilot" --plant worked
  e2e_assert_json "long-box:caught" /verdict falsifier-holds --gate "KILL-SLOSH"
  exit 0
fi
if e2e_plant "worked-box"; then
  e2e_step "plant_worked_box" "Hand the worked control the long box; its falsifier-rejected check must fail"
  e2e_cmd --name "plant_worked-box" -- python3 -B "$pilot" --plant long
  e2e_assert_json "worked-box:caught" /verdict falsifier-rejected --gate "KILL-SLOSH"
  exit 0
fi
if e2e_plant "edited-protocol"; then
  e2e_step "plant_edited_protocol" "Hand the tamper control the untampered repo root; its refusal check must fail"
  e2e_expect_caught "edited-protocol:refused" --gate "KILL-SLOSH" -- \
    python3 -B "$pilot" --verify --root "$E2E_REPO_ROOT"
  exit 0
fi

e2e_step "grid" "Assumed 229 and 289 mm pan spans, 93 mm height from service mesh, §19.8 fill 30 to 80 percent, assumed 1 to 2.5 Hz"
e2e_cmd --name unit -- python3 -B -m unittest discover -s "${pilot%/*}" -v
e2e_assert_eq unit_exit "$E2E_LAST_EXIT" 0
e2e_cmd --name registered -- python3 -B "$pilot"
e2e_assert_eq measurement_exit "$E2E_LAST_EXIT" 0
if [ "$E2E_LAST_EXIT" != 0 ]; then exit 1; fi
e2e_assert_json worked_point /worked_point_hz 1.4253 --ka KA-446
e2e_assert_json cells /samples 102
e2e_metric f1_min_hz "$(e2e_get /f1_min_hz)" Hz
e2e_metric f1_max_hz "$(e2e_get /f1_max_hz)" Hz
e2e_metric share_in_band "$(e2e_get /share_in_band)" fraction
decision="$(e2e_get /verdict)"
case "$decision" in
  falsifier-holds) fundable=false ;;
  falsifier-rejected) fundable=true ;;
  *) printf 'Unexpected verdict %s\n' "$decision" >&2; exit 1 ;;
esac

e2e_step controls "Check both out-of-band boxes, the worked-point box, and tampered-protocol refusal"
for box in short-deep long worked; do
  expected=falsifier-holds
  if [ "$box" = worked ]; then expected=falsifier-rejected; fi
  e2e_cmd --name "box_$box" -- python3 -B "$pilot" --plant "$box"
  e2e_assert_eq "${box}_exit" "$E2E_LAST_EXIT" 0
  e2e_assert_json "${box}_caught" /verdict "$expected"
done

tamper_root="${E2E_WORK_DIR}/tampered_slosh_archive"
mkdir -p \
  "${tamper_root}/crates/frob-conformance/registry" \
  "${tamper_root}/docs/pilots" \
  "${tamper_root}/web/static/kitchen/meal" \
  "${tamper_root}/receipts/pilots"
cp "${E2E_REPO_ROOT}/crates/frob-conformance/registry/pilots.toml" \
  "${tamper_root}/crates/frob-conformance/registry/pilots.toml"
cp "${E2E_REPO_ROOT}/docs/pilots/hab-slosh-band.md" \
  "${tamper_root}/docs/pilots/hab-slosh-band.md"
cp "${E2E_REPO_ROOT}/web/static/kitchen/meal/NSF-HOTEL-PAN-HALF-4IN.glb" \
  "${tamper_root}/web/static/kitchen/meal/NSF-HOTEL-PAN-HALF-4IN.glb"
cp "${E2E_REPO_ROOT}/receipts/pilots/b048fa634ae8033e54065a794e9318ab45ed2fe91c36f2e40acc07441a8cb12a.json" \
  "${tamper_root}/receipts/pilots/b048fa634ae8033e54065a794e9318ab45ed2fe91c36f2e40acc07441a8cb12a.json"
printf '\n<!-- post-registration tamper -->\n' >> "${tamper_root}/docs/pilots/hab-slosh-band.md"
e2e_expect_caught "control_edited_protocol_refused" --gate "KILL-SLOSH" -- \
  python3 -B "$pilot" --verify --root "${tamper_root}"
tamper_match="0"
if grep -F "Protocol, scope or ledger order differs" "${E2E_LAST_STDERR}" >/dev/null 2>&1; then
  tamper_match="1"
fi
e2e_assert_eq "control_edited_protocol_reason" "${tamper_match}" "1" --gate "KILL-SLOSH"

e2e_step receipt "Check commit order, both BLAKE3 digests and recomputed decision $decision"
e2e_cmd --name verify -- python3 -B "$pilot" --verify --root "$E2E_REPO_ROOT"
e2e_assert_eq verify_exit "$E2E_LAST_EXIT" 0
if [ "$E2E_LAST_EXIT" != 0 ]; then exit 1; fi
e2e_assert_json recorded_decision /verdict "$decision"

# Run the registered experiment on an author host without starting a Cargo
# build. The orchestrator runs the default lane, including the actual queries.
if [ "${MEASURE_ONLY}" = "1" ]; then
  e2e_skip "Native register and funding queries require the central lane"
  exit 77
fi
e2e_step funding "Verify register, delivery printout and both scoped decisions for $decision"
target="${FROB_E2E_CARGO_TARGET_DIR:-${CARGO_TARGET_DIR:-${RCH_TARGET_BASE:-${TMPDIR:-/tmp}}/frob-slosh-${E2E_RUN_ID}}}"
mkdir -p "$target"
pilots=(env "CARGO_TARGET_DIR=$target" "CARGO_BUILD_BUILD_DIR=$target"
  cargo run --manifest-path "$E2E_REPO_ROOT/Cargo.toml" --offline -j 2 -p frob-conformance --example pilots --)
e2e_cmd --name register -- "${pilots[@]}" check --root "$E2E_REPO_ROOT" --json
e2e_assert_eq register_exit "$E2E_LAST_EXIT" 0
e2e_cmd --name printout -- "${pilots[@]}" printout --root "$E2E_REPO_ROOT" --check
e2e_assert_eq printout_exit "$E2E_LAST_EXIT" 0
for key in N19b-13 N19b-14; do
  e2e_cmd --name "funding_$key" -- "${pilots[@]}" fundable --root "$E2E_REPO_ROOT" --bead "$key" --json
  e2e_assert_eq "${key}_exit" "$E2E_LAST_EXIT" 0
  e2e_assert_json "${key}_bead" /bead "$key"
  e2e_assert_json "${key}_pilot" /mechanisms/0/pilot_ids/0 PILOT-HAB-01
  e2e_assert_json "${key}_funded" /fundable "$fundable"
  if [ "$fundable" = false ]; then
    e2e_assert_json "${key}_reason" /reason falsifier-holds
  fi
done
