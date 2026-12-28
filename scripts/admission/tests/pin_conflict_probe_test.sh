#!/usr/bin/env bash
# Offline script tests for scripts/admission/pin_conflict_probe.sh (bead N33c-38, GATE-WS-06).
#
# Uses an isolated local directory registry (`[source.crates-io] replace-with = "local-reg"`)
# holding versions 1.0.0 and 1.0.1 of a one-file synthetic crate `synth_json` (zero network,
# zero registry index, zero sibling writes, never deletes files per AGENTS.md Rule 6).
#
# Tests:
#   1. conflict_two_exact_pins: `=1.0.0` vs `=1.0.1` -> outcome=conflict naming both strings and origins
#   2. resolves_when_pin_relaxed: `^1.0.0` vs `=1.0.1` -> outcome=resolves with version 1.0.1
#   3. optional_feature_off_resolves_on_conflicts: optional `=1.0.0` behind `serde` feature
#      conflicts when enabled and resolves to 1.0.1 when disabled
#   4. deterministic_record_and_blake3: two runs at the same --date produce byte-identical JSON & hash
#   5. locked_metadata: recorded invocations use the fresh, offline scratch lock
#   6. missing_offline_version: unavailable package data cannot prove a conflict

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../../.." && pwd -P)"
PROBE="${REPO_ROOT}/scripts/admission/pin_conflict_probe.sh"

STAMP="$(date -u '+%Y%m%dT%H%M%SZ')"
BASE="${BIG_SCRATCH:-${TMPDIR:-/tmp}}/frob-pin-probe-test-${STAMP}-$$"
REG="${BASE}/local-reg"
OUT_DIR="${BASE}/out"
mkdir -p "${REG}" "${OUT_DIR}"

# Observe the actual subprocess arguments without substituting a Cargo binary.
export BIG_SCRATCH="${BASE}"
export PYTHONPATH="${BASE}${PYTHONPATH:+:${PYTHONPATH}}"
cat > "${BASE}/sitecustomize.py" <<'PY'
import json
import os
import sys
from pathlib import Path

def record(event, args):
    if event == "subprocess.Popen" and args[0] == "cargo":
        _, argv, cwd, _ = args
        lock = Path(cwd) / "Cargo.lock"
        with (Path(os.environ["BIG_SCRATCH"]) / "commands.jsonl").open("a") as log:
            print(json.dumps([argv, str(lock), lock.read_text() if lock.is_file() else None]), file=log)

sys.addaudithook(record)
PY

write_reg_crate() {
  local name="$1" ver="$2"
  local dir="${REG}/${name}-${ver}"
  mkdir -p "${dir}/src"
  cat > "${dir}/Cargo.toml" <<EOF
[package]
name = "${name}"
version = "${ver}"
edition = "2021"
EOF
  printf '// synthetic registry crate %s %s\n' "${name}" "${ver}" > "${dir}/src/lib.rs"
  printf '{"files":{}}\n' > "${dir}/.cargo-checksum.json"
}

write_local_crate() {
  local rel="$1" name="$2" extra="$3"
  local dir="${BASE}/${rel}"
  mkdir -p "${dir}/src"
  cat > "${dir}/Cargo.toml" <<EOF
[package]
name = "${name}"
version = "0.1.0"
edition = "2021"

${extra}
EOF
  printf '// synthetic local crate %s\n' "${name}" > "${dir}/src/lib.rs"
}

write_reg_crate "synth_json" "1.0.0"
write_reg_crate "synth_json" "1.0.1"

CARGO_CFG="${BASE}/cargo-config.toml"
cat > "${CARGO_CFG}" <<EOF
[source.crates-io]
replace-with = "local-reg"

[source.local-reg]
directory = "${REG}"
EOF

write_local_crate "crate_a_exact" "crate-a-exact" '[dependencies]
synth_json = "=1.0.0"'

write_local_crate "crate_a_relaxed" "crate-a-relaxed" '[dependencies]
synth_json = "^1.0.0"'

write_local_crate "crate_b_exact" "crate-b-exact" '[dependencies]
synth_json = "=1.0.1"'

write_local_crate "crate_c_opt" "crate-c-opt" '[features]
default = ["std"]
std = []
serde = ["dep:synth_json"]

[dependencies]
synth_json = { version = "=1.0.0", optional = true }'

PASS=0
FAIL=0

assert_py() {
  local name="$1"
  local json_file="$2"
  local expr="$3"
  if python3 - "${json_file}" "${expr}" <<'PY'
import json, sys
doc = json.load(open(sys.argv[1], encoding="utf-8"))
ok = eval(sys.argv[2], {"__builtins__": {}}, {"doc": doc, "any": any, "all": all, "len": len, "set": set})
sys.exit(0 if ok else 1)
PY
  then
    printf 'PASS  %s\n' "${name}"
    PASS=$((PASS + 1))
  else
    printf 'FAIL  %s (expr: %s)\n' "${name}" "${expr}" >&2
    cat "${json_file}" >&2
    FAIL=$((FAIL + 1))
  fi
}

# Test 1: two incompatible exact pins (=1.0.0 vs =1.0.1) -> conflict naming both strings
OUT1="${BASE}/t1.json"
bash "${PROBE}" \
  --package synth_json \
  --repo-root "${REPO_ROOT}" \
  --cargo-config "${CARGO_CFG}" \
  --skip-watched \
  --out-dir "${OUT_DIR}/t1" \
  --date "2026-12-02T00:00:00Z" \
  --probe-pair "exact_conflict|${BASE}/crate_a_exact|${BASE}/crate_b_exact" \
  --json > "${OUT1}"

assert_py "conflict_two_exact_pins" "${OUT1}" \
  'doc["record"]["probes"][0]["outcome"] == "conflict" and any(r["requirement"] == "=1.0.0" for r in doc["record"]["probes"][0]["requirements"]) and any(r["requirement"] == "=1.0.1" for r in doc["record"]["probes"][0]["requirements"]) and len(doc["record_blake3"]) == 64'

# Test 2: relaxed pin (^1.0.0 vs =1.0.1) -> resolves with 1.0.1
OUT2="${BASE}/t2.json"
bash "${PROBE}" \
  --package synth_json \
  --repo-root "${REPO_ROOT}" \
  --cargo-config "${CARGO_CFG}" \
  --skip-watched \
  --out-dir "${OUT_DIR}/t2" \
  --date "2026-12-02T00:00:00Z" \
  --probe-pair "relaxed_ok|${BASE}/crate_a_relaxed|${BASE}/crate_b_exact" \
  --json > "${OUT2}"

assert_py "resolves_when_pin_relaxed" "${OUT2}" \
  'doc["record"]["probes"][0]["outcome"] == "resolves" and doc["record"]["probes"][0]["resolved_version"] == "1.0.1"'

# Test 3: optional serde feature ON conflicts; OFF resolves to 1.0.1
OUT3="${BASE}/t3.json"
bash "${PROBE}" \
  --package synth_json \
  --repo-root "${REPO_ROOT}" \
  --cargo-config "${CARGO_CFG}" \
  --skip-watched \
  --out-dir "${OUT_DIR}/t3" \
  --date "2026-12-02T00:00:00Z" \
  --probe-pair "opt_serde_on|${BASE}/crate_b_exact|${BASE}/crate_c_opt|false|std,serde" \
  --probe-pair "opt_serde_off|${BASE}/crate_b_exact|${BASE}/crate_c_opt|false|std" \
  --json > "${OUT3}"

assert_py "optional_feature_on_conflicts" "${OUT3}" \
  'doc["record"]["probes"][0]["outcome"] == "conflict" and any(r["requirement"] == "=1.0.0" for r in doc["record"]["probes"][0]["requirements"]) and any(r["requirement"] == "=1.0.1" for r in doc["record"]["probes"][0]["requirements"])'

assert_py "optional_feature_off_resolves" "${OUT3}" \
  'doc["record"]["probes"][1]["outcome"] == "resolves" and doc["record"]["probes"][1]["resolved_version"] == "1.0.1"'

# Test 4: D0 deterministic output and identical BLAKE3 across repeated runs
OUT4="${BASE}/t4.json"
bash "${PROBE}" \
  --package synth_json \
  --repo-root "${REPO_ROOT}" \
  --cargo-config "${CARGO_CFG}" \
  --skip-watched \
  --out-dir "${OUT_DIR}/t4" \
  --date "2026-12-02T00:00:00Z" \
  --probe-pair "exact_conflict|${BASE}/crate_a_exact|${BASE}/crate_b_exact" \
  --json > "${OUT4}"

H1="$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))["record_blake3"])' "${OUT1}")"
H4="$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))["record_blake3"])' "${OUT4}")"
if [ "${H1}" = "${H4}" ] && cmp -s "${OUT_DIR}/t1/synth-json-pins-20261202T000000Z.json" "${OUT_DIR}/t4/synth-json-pins-20261202T000000Z.json"; then
  printf 'PASS  deterministic_record_and_blake3 (%s)\n' "${H1}"
  PASS=$((PASS + 1))
else
  printf 'FAIL  deterministic_record_and_blake3 (%s vs %s)\n' "${H1}" "${H4}" >&2
  FAIL=$((FAIL + 1))
fi

python3 - "${BASE}" <<'PY'
import json
import sys
from pathlib import Path

base = Path(sys.argv[1]).resolve()
metadata = []
for line in (base / "commands.jsonl").read_text().splitlines():
    argv, lock, before = json.loads(line)
    assert Path(lock).resolve().is_relative_to(base), lock
    assert "--offline" in argv, argv
    if argv[1] == "metadata":
        assert "--locked" in argv and before, argv
        assert Path(lock).read_text() == before, lock
        metadata.append(Path(lock).parent.name)
assert metadata == ["probe_relaxed_ok", "probe_opt_serde_off"], metadata
assert not list(base.glob("crate_*/Cargo.lock"))
PY
printf 'PASS  locked_metadata\n'
PASS=$((PASS + 1))

write_local_crate "crate_missing" "crate-missing" '[dependencies]
synth_json = "=1.0.2"'
OUT6="${BASE}/t6.json"
rc=0
bash "${PROBE}" \
  --package synth_json --repo-root "${REPO_ROOT}" --cargo-config "${CARGO_CFG}" \
  --skip-watched --no-write --json \
  --probe-pair "unavailable|${BASE}/crate_missing|${BASE}/crate_a_relaxed" > "${OUT6}" || rc=$?
if [ "$rc" -ne 1 ]; then
  printf 'FAIL  missing_offline_version expected exit 1, got %s\n' "$rc" >&2
  exit 1
fi
assert_py "missing_offline_version" "${OUT6}" \
  'doc["record"]["probes"][0]["outcome"] == "error" and "1.0.2" in doc["record"]["probes"][0]["resolver_error"]'

# Test 7: invalid --date exits 2; [dev-dependencies] ignored and [features] line not misattributed
rc_date=0
bash "${PROBE}" \
  --package synth_json --repo-root "${REPO_ROOT}" --cargo-config "${CARGO_CFG}" \
  --skip-watched --no-write --date "not-a-date" --json \
  --probe-pair "exact_conflict|${BASE}/crate_a_exact|${BASE}/crate_b_exact" >/dev/null 2>&1 || rc_date=$?
if [ "${rc_date}" -eq 2 ]; then
  printf 'PASS  invalid_date_rejected\n'
  PASS=$((PASS + 1))
else
  printf 'FAIL  invalid_date_rejected expected exit 2, got %s\n' "${rc_date}" >&2
  FAIL=$((FAIL + 1))
fi

mkdir -p "${BASE}/sib_dev/crates/feat_crate/src" "${BASE}/sib_dev/crates/dev_only/src"
cat > "${BASE}/sib_dev/crates/feat_crate/Cargo.toml" <<'EOF'
[package]
name = "feat-crate"
version = "0.1.0"
edition = "2024"

[features]
synth_json = ["dep:synth_json"]

[dependencies]
synth_json = { version = "=1.0.0", optional = true }
EOF
printf 'pub fn f() {}\n' > "${BASE}/sib_dev/crates/feat_crate/src/lib.rs"
cat > "${BASE}/sib_dev/crates/dev_only/Cargo.toml" <<'EOF'
[package]
name = "dev-only"
version = "0.1.0"
edition = "2024"

[dev-dependencies]
synth_json = "=1.0.1"
EOF
printf 'pub fn d() {}\n' > "${BASE}/sib_dev/crates/dev_only/src/lib.rs"
mkdir -p "${BASE}/sibs_root"
ln -snf "${BASE}/sib_dev" "${BASE}/sibs_root/frankensim"
OUT7="${BASE}/t7.json"
bash "${PROBE}" \
  --package synth_json --repo-root "${REPO_ROOT}" --siblings-root "${BASE}/sibs_root" \
  --cargo-config "${CARGO_CFG}" --no-write --date "2026-12-02T00:00:00Z" --json \
  --probe-pair "relaxed_ok|${BASE}/crate_a_relaxed|${BASE}/crate_b_exact" > "${OUT7}"
assert_py "section_aware_line_and_dev_deps_ignored" "${OUT7}" \
  '[s["crate_overrides"] for s in doc["record"]["watched_siblings"] if s["sibling"] == "frankensim"] == [[{"default_features": True, "features": [], "line": 10, "manifest_path": "../frankensim/crates/feat_crate/Cargo.toml", "requirement": "=1.0.0"}]]'

# Test 8: git status failure on a watched sibling repo must fail closed (exit 2), never silently pass None == None
mkdir -p "${BASE}/broken_sib/.git"
mkdir -p "${BASE}/broken_sibs_root"
ln -snf "${BASE}/broken_sib" "${BASE}/broken_sibs_root/frankensim"
rc_broken=0
bash "${PROBE}" \
  --package synth_json --repo-root "${REPO_ROOT}" --siblings-root "${BASE}/broken_sibs_root" \
  --cargo-config "${CARGO_CFG}" --no-write --date "2026-12-02T00:00:00Z" --json \
  --probe-pair "relaxed_ok|${BASE}/crate_a_relaxed|${BASE}/crate_b_exact" >/dev/null 2>&1 || rc_broken=$?
if [ "${rc_broken}" -eq 2 ]; then
  printf 'PASS  broken_sibling_git_status_fails_closed\n'
  PASS=$((PASS + 1))
else
  printf 'FAIL  broken_sibling_git_status_fails_closed expected exit 2, got %s\n' "${rc_broken}" >&2
  FAIL=$((FAIL + 1))
fi

printf 'pin_conflict_probe_test: %d passed, %d failed\n' "${PASS}" "${FAIL}"
[ "${FAIL}" -eq 0 ]
