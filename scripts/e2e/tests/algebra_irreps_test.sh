#!/usr/bin/env bash
# Exercise the actual command builder and pinned inputs. Dry runs start no candidate.
set -euo pipefail
cd "$(dirname "$0")/../../.."
run() {
    local small="$1" total="$2" code=0 lines
    lines="$(E2E_SMALL="$small" scripts/e2e/algebra_irreps.sh --dry-run)" || code=$?
    test "$code" -eq 77
    printf '%s\n' "$lines" | awk -v total="$total" -v small="$small" '
        /^frob algebra irreps --family .* --in natural --out natural / {natural++}
        /^frob-mcp --stdio-once / {mcp++}
        /^frob-with-nc-algebra-irreps / {mutants++}
        /^frob algebra irreps --args-file / {documents++}
        /^frob algebra irreps C2xC2 --rep permutation:4 --json --no-daemon$/ {example++}
        /^cargo test .*g1_known_answers .*GATE-MARROW-02$/ {gate++}
        END {exit !(natural==total && mcp==3 && mutants==3 && documents==2 &&
                    example==1 && gate+0==1-small)}'
}
run 0 98
run 1 50
printf 'algebra_irreps dry runs passed (49+25, repeated)\n'
