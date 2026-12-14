#!/usr/bin/env bash
# e2e: bead=UWSP-02 milestone=M0 labels=m0,wsp,frob-weights,anchor-identity seed=0 timeout_s=300 needs=cpu
# Focused protected-bank phase only. XRay and the other UWSP-02 checks remain separate.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

frob_disk_preflight "${RCH_TARGET_BASE:-${TMPDIR:-/tmp}}" 2
e2e_init "wsp_xray_and_projectors" "UWSP-02" "$@"
e2e_step "anchor_identity" "Rebuild ordered banks and check final projected leakage and substitution"
if [ "${E2E_DRY_RUN:-0}" = 1 ]; then
  e2e_skip "Dry run skips the frob-weights integration test"
  exit 77
fi

target_dir="$(frob_target_dir "frob-anchor-${E2E_RUN_ID}")"
cd "${E2E_REPO_ROOT}" || exit 2
e2e_cmd --name "anchor_identity" -- env "CARGO_TARGET_DIR=${target_dir}" RCH_REQUIRE_REMOTE=1 \
  cargo test --offline -j 1 -p frob-weights --test anchor_identity -- --nocapture --test-threads=1
cat "${E2E_LAST_STDERR}" >&2
cat "${E2E_LAST_STDOUT}"
e2e_assert_eq "integration_exit" "${E2E_LAST_EXIT}" "0"
# An empty or filtered test run must never count as evidence.
count="$(awk '/anchor_identity rows=2 dim=1 gram=65 / && /leakage=FROB-REF-505 substitution=FROB-REF-503 / { n++ } END {print n+0}' "${E2E_LAST_STDOUT}")"
e2e_assert_eq "measured_bank_pair" "${count}" "1"
stored="$(awk '/stored_anchor_effect f16=/ && /retained_f16=/ && /f32=/ && /refusal=FROB-REF-505/ { n++ } END { print n+0 }' "${E2E_LAST_STDOUT}")"
e2e_assert_eq "measured_stored_effects" "${stored}" "1"
stack="$(awk '/anchor_stack patches=2 bank=/ && /max=0.15625 tighter=FROB-REF-506 offender=1 excision=true/ { n++ } END { print n+0 }' "${E2E_LAST_STDOUT}")"
e2e_assert_eq "measured_stack" "${stack}" "1"
evaluation="$(awk '/anchor_eval checkpoint=w:/ && /original=0.0078125 accepted=0.0068359375 bank=/ { n++ } END { print n+0 }' "${E2E_LAST_STDOUT}")"
e2e_assert_eq "measured_checkpoint_pair" "${evaluation}" "1"
clamp="$(awk '/anchor_clamp patch=wp:/ && /accepted=0.0068359375 limit=0.00732421875 refused=FROB-REF-505 substitution=FROB-REF-503 stored_f16=0.0001220703125/ { n++ } END { print n+0 }' "${E2E_LAST_STDOUT}")"
e2e_assert_eq "measured_clamp" "${clamp}" "1"
