#!/usr/bin/env bash
# e2e: bead=FD-ASUP-01 milestone=M0 labels=m0,suite,upstream,asupersync gates= seed=0 timeout_s=1800 needs=cpu plants=consumer-pin-swapped
#
# One published asupersync version for this repository and the siblings it consumes. Phase `pre` holds at
# any pin before the change is adopted: the upstream fixture fails with the disagreement recorded in
# expected.toml. Phase `post` holds once each consumer's pin contains its landed commit: the fixture
# passes. Without --phase the pins decide. The siblings' Git objects have to be present; no sibling is
# written to. INT-ASUP-01 itself is measured by BD-008.
set -euo pipefail

cd "$(dirname "${BASH_SOURCE[0]}")/../.." || exit 2
# shellcheck source=scripts/e2e/lib.sh
source scripts/e2e/lib.sh
phase=""
while [ "$#" -gt 0 ]; do
  case "$1" in
    --phase)
      if [ "$#" -lt 2 ] || [ -n "$phase" ] || { [ "$2" != pre ] && [ "$2" != post ]; }; then
        printf 'supply --phase pre or --phase post once\n' >&2
        exit 2
      fi
      phase="$2"
      shift 2 ;;
    --dry-run) E2E_DRY_RUN=1; shift ;;
    *) printf 'usage: %s [--phase pre|post] [--dry-run]\n' "$0" >&2; exit 2 ;;
  esac
done
if [ "${E2E_DRY_RUN:-0}" = 1 ]; then
  printf '[dry-run] upstream_fd_asup_01.sh\n'
  exit 77
fi
case "${E2E_PLANT_FAILURE:-}" in
  ""|consumer-pin-swapped) ;;
  *) printf 'unknown FD-ASUP-01 plant\n' >&2; exit 2 ;;
esac

targets=$(frob_target_dir frob-fd-asup-01)
frob_disk_preflight "$targets" 6
export CARGO_TARGET_DIR="$targets"
e2e_init upstream_fd_asup_01 FD-ASUP-01 --phase "${phase:-auto}"
# The harness starts in its scratch directory; Cargo and the test read the workspace.
cd "$E2E_REPO_ROOT" || exit 2
facts="$E2E_WORK_DIR/facts.py"
cat > "$facts" <<'PY'
"""The pins of the consumers, NFp4-01's landed commits, and what two copies of the stack lock say."""
import json
import re
import subprocess
import sys
import tomllib
from pathlib import Path

ROOT = Path.cwd()
# Bead, landed commit and commit before the change, from NFp4-01's closing record.
LANDED = {
    "FD-FSIM": ("1d245ed6ecb05041297455565bbb2871fa0f5c52", "a6633996dbf760bef8ff164f0538180fd8b51eb8"),
    "FD-FT": ("6d9adb75a401e409d0d9dbf2534f79908fbd4c35", "d138a752cf7fe4abd5ba4baae3f6597c2202461e"),
    "FD-FMCP": ("146b47cc742100048dfb8682eae89cdb63e3b2c3", "83e918637222a98bffc568ef29e1b6ec9a69722a"),
}


def contains(repo, commit, pin):
    done = subprocess.run(["git", "-C", repo, "merge-base", "--is-ancestor", commit, pin], check=False)
    if done.returncode not in (0, 1):
        sys.exit(f"{repo}: cannot compare {commit} with {pin}")
    return done.returncode == 0


def pins():
    lock = tomllib.loads((ROOT / "franken-stack.lock").read_text(encoding="utf-8"))
    rows = {row["id"]: row for row in lock["foundation"]}
    adopted = {i: contains(ROOT / rows[i]["path"], new, rows[i]["git_rev"]) for i, (new, _) in LANDED.items()}
    receipt = json.loads((ROOT / "receipts" / f"{(ROOT / 'receipts/HEAD').read_text().strip()}.json").read_text())
    expected = tomllib.loads((ROOT / "tests/upstream/FD-ASUP-01/expected.toml").read_text(encoding="utf-8"))
    return {
        "phase": "post" if all(adopted.values()) else "pre",
        "adopted": sorted(i for i, yes in adopted.items() if yes),
        "waiting": sorted(i for i, yes in adopted.items() if not yes),
        "version": rows["FD-ASUP"]["version"],
        "expected_version": "=" + expected["expected"],
        "observed": expected["observed"],
        "receipt_dirty": " ".join(s["fd"] for s in receipt["siblings"] if s["dirty"]),
        "receipt_duplicates": " ".join(d for d in receipt["duplicates"] if d.startswith("asupersync ")),
        "receipt_revisions_differ": " ".join(
            s["fd"] for s in receipt["siblings"] if s["fd"] in rows and s["rev"] != rows[s["fd"]].get("git_rev")
        ),
        "drift_class": {s["fd"]: s["own_lock"]["class"] for s in receipt["siblings"] if s["fd"] in LANDED or s["fd"] == "FD-ASUP"},
    }


def swapped(root):
    """A copy of the workspace's stack lock in which FrankenTorch stands on the other side of its change."""
    text = (ROOT / "franken-stack.lock").read_text(encoding="utf-8")
    head, row = text.split('id = "FD-FT"\n', 1)
    pin = re.search(r'git_rev = "([0-9a-f]{40})"', row).group(1)
    new, old = LANDED["FD-FT"]
    other = old if contains(ROOT / "../frankentorch", new, pin) else new
    here = Path(root) / "franken_robotics"
    (here / "tests").mkdir(parents=True)
    (here / "tests/upstream").symlink_to(ROOT / "tests/upstream")
    for name in ("frankensim", "frankentorch", "fastmcp_rust"):
        (Path(root) / name).symlink_to((ROOT / ".." / name).resolve())
    (here / "franken-stack.lock").write_text(head + 'id = "FD-FT"\n' + row.replace(pin, other, 1), encoding="utf-8")
    return {"root": str(here), "pin": other}


def packages(path):
    found = [p for p in json.loads(Path(path).read_text(encoding="utf-8"))["packages"] if p["name"] == "asupersync"]
    return {"count": len(found), "versions": " ".join(sorted({p["version"] for p in found})), "registry": sum(p["source"] is not None for p in found)}


print(json.dumps({"pins": pins, "swapped": swapped, "packages": packages}[sys.argv[1]](*sys.argv[2:]), sort_keys=True))
PY

checked() {
  local label="$1"
  shift
  e2e_cmd --name "$label" -- "$@"
  e2e_assert_eq "${label}_exit" "$E2E_LAST_EXIT" 0
  [ "$E2E_LAST_EXIT" = 0 ]
}

e2e_step pins "Read the consumers' pins and the receipt in force"
checked pins python3 -B "$facts" pins
found=$(e2e_get /phase)
if [ -z "$phase" ]; then
  phase="$found"
fi
e2e_assert_eq phase "$phase" "$found"
e2e_assert_eq pinned_version "$(e2e_get /version)" "$(e2e_get /expected_version)"
e2e_assert_eq receipt_has_no_dirty_sibling "$(e2e_get /receipt_dirty)" ""
e2e_assert_eq receipt_has_no_second_asupersync "$(e2e_get /receipt_duplicates)" ""
e2e_assert_eq receipt_is_of_these_pins "$(e2e_get /receipt_revisions_differ)" ""
observed=$(e2e_get /observed)
version=$(e2e_get /expected_version)
version="${version#=}"

e2e_step graph "Resolve the core and the worker: one asupersync package, by path, at V"
for workspace in Cargo.toml worker/Cargo.toml; do
  name=$(printf '%s' "$workspace" | tr -c 'a-zA-Z0-9\n' _)
  checked "metadata_$name" cargo metadata --locked --offline --format-version 1 --manifest-path "$workspace"
  checked "packages_$name" python3 -B "$facts" packages "$E2E_LAST_STDOUT"
  e2e_assert_eq "one_package_$name" "$(e2e_get /count)" 1
  e2e_assert_eq "version_$name" "$(e2e_get /versions)" "$version"
  e2e_assert_eq "not_from_the_registry_$name" "$(e2e_get /registry)" 0
  checked "duplicates_$name" cargo tree -d --locked --offline --manifest-path "$workspace"
  tree="$E2E_LAST_STDOUT"
  e2e_cmd --name "no_duplicate_$name" --expect-exit 1 -- grep -E '^asupersync v' "$tree"
  e2e_assert_eq "no_duplicate_asupersync_$name" "$E2E_LAST_EXIT" 1
done

e2e_step build "Build the fixture and the dependency checks"
program() {
  checked "build_$2" cargo test --locked -j 2 -p "$1" --test "$2" --no-run --message-format=json
  python3 -B -c '
import json, pathlib, sys
lines = (json.loads(s) for s in pathlib.Path(sys.argv[1]).read_text().splitlines() if s.startswith("{"))
binary, = (x["executable"] for x in lines if x.get("reason") == "compiler-artifact"
           and x["target"]["name"] == sys.argv[2] and x.get("executable"))
print(pathlib.Path(sys.argv[3]) / "debug/deps" / pathlib.Path(binary).name)
' "$E2E_LAST_STDOUT" "$2" "$CARGO_TARGET_DIR" > "$E2E_WORK_DIR/$2.path"
}
passed() {
  awk '/^test result: ok[.] [0-9]+ passed;/ {n += $4} END {print n + 0}' "$1"
}
# A filter that matches no test ends with exit 0 as well, so the number of tests is checked.
named() {
  local label="$1" count="$2"
  shift 2
  checked "$label" "$@" --test-threads 1
  e2e_assert_eq "${label}_ran" "$(passed "$E2E_LAST_STDOUT")" "$count"
}
program frob-conformance upstream_fd_asup_01
fixture=$(cat "$E2E_WORK_DIR/upstream_fd_asup_01.path")

e2e_step fixture "Read each consumer's own files at its pin"
if e2e_plant consumer-pin-swapped; then
  checked swap_pin python3 -B "$facts" swapped "$E2E_WORK_DIR/swapped"
  cd "$(e2e_get /root)" || exit 2
fi
e2e_cmd --name consumers --expect-exit 0,101 -- "$fixture" --ignored --exact consumers_agree_on_one_asupersync --test-threads 1
cd "$E2E_REPO_ROOT" || exit 2
if [ "$phase" = pre ]; then
  if e2e_plant consumer-pin-swapped; then
    e2e_assert_eq "fixture_exit:consumer-pin-swapped" "$E2E_LAST_EXIT" 101
    e2e_cmd --name recorded_disagreement --expect-exit 0,1 -- grep -F "FD-ASUP-01 $observed" "$E2E_LAST_STDOUT"
    e2e_assert_eq "recorded_disagreement:consumer-pin-swapped" "$E2E_LAST_EXIT" 0
    exit 0
  fi
  e2e_assert_eq fixture_exit "$E2E_LAST_EXIT" 101
  e2e_cmd --name recorded_disagreement --expect-exit 0,1 -- grep -F "FD-ASUP-01 $observed" "$E2E_LAST_STDOUT"
  e2e_assert_eq recorded_disagreement "$E2E_LAST_EXIT" 0
else
  if e2e_plant consumer-pin-swapped; then
    e2e_assert_eq "fixture_exit:consumer-pin-swapped" "$E2E_LAST_EXIT" 0
    e2e_assert_eq "fixture_ran:consumer-pin-swapped" "$(passed "$E2E_LAST_STDOUT")" 1
    exit 0
  fi
  e2e_assert_eq fixture_exit "$E2E_LAST_EXIT" 0
  e2e_assert_eq fixture_ran "$(passed "$E2E_LAST_STDOUT")" 1
fi
named other_checks 3 "$fixture"
named registry_and_path_unify 1 "$fixture" --ignored --exact registry_and_path_unify

e2e_step posture "A second asupersync and the 0.5 line are refused by check-deps"
program xtask deps_suite
program xtask check_deps_suite
suite=$(cat "$E2E_WORK_DIR/deps_suite.path")
named second_package_by_registry 1 "$suite" --exact second_asupersync_by_registry_fails
named second_package_by_path 1 "$suite" --exact second_asupersync_by_path_fails
suite=$(cat "$E2E_WORK_DIR/check_deps_suite.path")
named line_0_5 3 "$suite" denies_asupersync_0_5_0
named executor_feature 1 "$suite" --exact denies_ftui_executor_feature

if [ "$phase" = post ]; then
  e2e_step siblings "Run NFp4-01's own script again"
  checked siblings env -u E2E_PLANT_FAILURE bash scripts/e2e/upstream_fd_asup_01_siblings.sh
fi
