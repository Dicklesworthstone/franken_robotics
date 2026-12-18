#!/usr/bin/env bash
# Build-free checks for the Phylum entry point and the missing-seed refusal.
set -euo pipefail
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
driver="$here/../phylum_negative_controls.sh"
# shellcheck source=scripts/e2e/phylum_negative_controls.sh
source "$driver"

rc=0
dry=$(bash "$driver" --dry-run) || rc=$?
[[ $rc == 77 ]]
for name in phylum_counterexamples seed_controls seeded_controls_pass_bd025_loader \
  kill_decisions_survive_seeding_without_becoming_pass_gates seed_join registry_allocations; do
  [[ $dry == *"$name"* ]]
done
root="$(cd "$here/../../.." && pwd -P)"
scratch=$(mktemp -d "${BIG_SCRATCH:-${TMPDIR:-/tmp}}/phylum-report.XXXXXXXX")
reg=crates/frob-conformance/registry
mkdir -p "$scratch/$reg"
for file in allocations.toml counterexamples.toml seed_findings.toml control_history.ndjson controls.toml; do
  cp "$root/$reg/$file" "$scratch/$reg/$file"
done
# With the index absent, a plant must never be paired by row position.
printf 'schema = "frob.gauntlet.seed-map/1"\n' > "$scratch/$reg/seed_map.toml"
rc=0
diagnostic=$(phylum_report "$scratch" 2>&1) || rc=$?
if [[ $rc != 1 || $diagnostic != *"CX-153 "* || ( $diagnostic != *"wrong control count"* && $diagnostic != *"no unique NC"* ) ]]; then
  printf 'unexpected missing-seed outcome (%s) %s\n' "$rc" "$diagnostic" >&2
  exit 1
fi
printf 'Phylum dry run and missing-seed rejection passed\n'
