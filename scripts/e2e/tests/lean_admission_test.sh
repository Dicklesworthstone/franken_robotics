#!/usr/bin/env bash
# Build-free checks. The live proof and the Rust reader run on the Linux lane.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/../../.." || exit 1
script=scripts/e2e/lean_admission.sh
bash -n "$script"

check_preview() {
    local output status=0 expected
    output="$(bash "$script" "$@")" || status=$?
    [[ $status == 77 ]] || { printf 'dry run returned %s\n' "$status" >&2; return 1; }
    for expected in INT-FLN-01 INT-FLN-02 byte-flipped native_decide environment-mismatch \
                    'admission.py peer' g1_known_answers gauntlet-mutations --harness-receipt \
                    lean_capsule_records; do
        [[ $output == *"$expected"* ]] || { printf 'preview omits %s\n' "$expected" >&2; return 1; }
    done
}
check_preview --dry-run
E2E_DRY_RUN=1 check_preview

# The POSIX host gate must run before e2e_init can try to build an E2E tool.
if [[ $(uname -sm) != "Linux x86_64" ]]; then
    status=0
    bash "$script" || status=$?
    [[ $status == 77 ]] || { printf 'unsupported host returned %s\n' "$status" >&2; exit 1; }
else
    status=0
    refusal="$(env -u FROB_STACK_DEV -u FROB_PLANTED FROB_SESSION=author FROB_IMPLEMENTED_BY='peer, author' \
        bash "$script" 2>&1)" || status=$?
    printf '%s\n' "$refusal" >&2
    [[ $status == 1 && $refusal == *'independent recorder'* ]] || exit 1
fi
python3 -B lean/tests/admission/test_admission.py -v
