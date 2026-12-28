#!/bin/sh
# Unit & adversarial negative-control tests for RCB-03 (Levers M3 + M14):
#   - scripts/lib/closure_partition.py (Merkle-DAG Surface-Fast vs Airlock-Full + drift escalation)
#   - scripts/lib/srpt_verify_sched.py (Tropical (min,+) latency algebra + SRPT anti-starvation)
#   - scripts/lib/fast_check.sh & scripts/lib/verify_shard.sh
#   - .rch/config.toml bulk exclusions + preserved secret defaults
#
# POSIX sh compatible (`sh scripts/lib/tests/closure_partition_test.sh`).
# Never deletes any file or directory (AGENTS.md Rule 6).

set -eu
export LC_ALL=C

SCRIPT_DIR="$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd)"
REPO_ROOT="$(CDPATH='' cd -- "${SCRIPT_DIR}/../../.." && pwd)"
FROB_REPO_ROOT="${REPO_ROOT}"
export FROB_REPO_ROOT

# shellcheck source=scripts/lib/envelope.sh
. "${REPO_ROOT}/scripts/lib/envelope.sh"

SCRATCH_BASE="$(frob_scratch_dir "frob-closure-part-test")"
mkdir -p "${SCRATCH_BASE}"
TMP_ROOT="$(mktemp -d "${SCRATCH_BASE}/run.XXXXXX")"

PASS=0
FAIL=0

pass() {
  PASS=$((PASS + 1))
  printf 'PASS: %s\n' "$1"
}

fail() {
  FAIL=$((FAIL + 1))
  printf 'FAIL: %s — %s\n' "$1" "$2" >&2
}

# 1. Live workspace static partitioning (pre-pin safe)
LIVE_OUT="${TMP_ROOT}/live_part.json"
if python3 "${REPO_ROOT}/scripts/lib/closure_partition.py" --repo-root "${REPO_ROOT}" --mode static --json > "${LIVE_OUT}"; then
  if python3 - "${LIVE_OUT}" <<'PY'
import json, sys
d = json.load(open(sys.argv[1]))
assert d["schema"] == "frob.closure-partition/1"
assert d["cycle_free"] is True
fast = set(d["surface_fast_crates"])
air = set(d["airlock_full_crates"])
for c in ("frob-cert", "frob-core", "frob-cli", "frob-verbs", "frob-weights", "frob-worldmodel", "xtask"):
    assert c in fast, f"expected {c} in Surface-Fast, got {d['crates'][c]['partition']}"
for c in ("frob-fsim", "frob-chronicle", "frob-conformance", "frob-lie"):
    assert c in air, f"expected {c} in Airlock-Full, got {d['crates'][c]['partition']}"
PY
  then
    pass "live_static_partition_surface_fast_vs_airlock_full"
  else
    fail "live_static_partition_surface_fast_vs_airlock_full" "unexpected partition membership"
  fi
else
  fail "live_static_partition_surface_fast_vs_airlock_full" "closure_partition.py exited non-zero"
fi

# 2. Feature expansion: frob-verbs default is Surface-Fast, frob-verbs --features referee is Airlock-Full
VERBS_DEF="${TMP_ROOT}/verbs_def.json"
VERBS_REF="${TMP_ROOT}/verbs_ref.json"
python3 "${REPO_ROOT}/scripts/lib/closure_partition.py" --repo-root "${REPO_ROOT}" --mode static --crate frob-verbs --json > "${VERBS_DEF}"
python3 "${REPO_ROOT}/scripts/lib/closure_partition.py" --repo-root "${REPO_ROOT}" --mode static --crate frob-verbs --features referee --json > "${VERBS_REF}"
if python3 - "${VERBS_DEF}" "${VERBS_REF}" <<'PY'
import json, sys
d0 = json.load(open(sys.argv[1]))
d1 = json.load(open(sys.argv[2]))
assert d0["overall_partition"] == "Surface-Fast"
assert d1["overall_partition"] == "Airlock-Full"
assert d0["crates"]["frob-verbs"]["merkle_closure_digest"] != d1["crates"]["frob-verbs"]["merkle_closure_digest"]
PY
then
  pass "verbs_feature_expansion_flips_partition_and_digest"
else
  fail "verbs_feature_expansion_flips_partition_and_digest" "feature toggle did not flip partition/digest"
fi

# 3. Synthetic workspace negative controls:
#    (a) Cross-partition edge flips Surface-Fast -> Airlock-Full
#    (b) Feature-unification drift auto-escalates Surface-Fast -> Airlock-Full with escalation reason
#    (c) Merkle closure digest isomorphism: identical inputs match, 1-byte source change invalidates digest
SYNTH_WS="${TMP_ROOT}/synth_ws"
mkdir -p "${SYNTH_WS}/crates/alpha/src" "${SYNTH_WS}/crates/beta/src" "${SYNTH_WS}/crates/frob-fsim/src"
cat > "${SYNTH_WS}/Cargo.toml" <<'EOF'
[workspace]
resolver = "3"
members = ["crates/*"]
EOF
cat > "${SYNTH_WS}/rust-toolchain.toml" <<'EOF'
[toolchain]
channel = "nightly-2026-08-30"
EOF
cat > "${SYNTH_WS}/crates/frob-fsim/Cargo.toml" <<'EOF'
[package]
name = "frob-fsim"
version = "0.0.1"
edition = "2024"
EOF
printf 'pub fn sim() {}\n' > "${SYNTH_WS}/crates/frob-fsim/src/lib.rs"

cat > "${SYNTH_WS}/crates/alpha/Cargo.toml" <<'EOF'
[package]
name = "alpha"
version = "0.0.1"
edition = "2024"

[dependencies]
frob-fsim = { path = "../frob-fsim", optional = true }

[features]
default = []
extra-sim = ["dep:frob-fsim"]
EOF
printf 'pub fn alpha() -> u32 { 1 }\n' > "${SYNTH_WS}/crates/alpha/src/lib.rs"

cat > "${SYNTH_WS}/crates/beta/Cargo.toml" <<'EOF'
[package]
name = "beta"
version = "0.0.1"
edition = "2024"

[dependencies]
alpha = { path = "../alpha" }
EOF
printf 'pub fn beta() -> u32 { alpha::alpha() }\n' > "${SYNTH_WS}/crates/beta/src/lib.rs"

SYNTH_A="${TMP_ROOT}/synth_a.json"
SYNTH_B="${TMP_ROOT}/synth_b.json"
python3 "${REPO_ROOT}/scripts/lib/closure_partition.py" --repo-root "${SYNTH_WS}" --mode static --json > "${SYNTH_A}"
# Plant stray non-UTF-8 binary & doc files matching `crates/*` (e.g. macOS .DS_Store, README.md);
# member discovery must ignore them and produce the identical partition & Merkle digest.
python3 - "${SYNTH_WS}/crates/.DS_Store" <<'PY'
import pathlib, sys
pathlib.Path(sys.argv[1]).write_bytes(b"\x00\x00\x00\x01Bud1" + b"\x00" * 19 + b"\x86\xff\xfe")
PY
printf '# Not a crate manifest\n' > "${SYNTH_WS}/crates/README.md"
python3 "${REPO_ROOT}/scripts/lib/closure_partition.py" --repo-root "${SYNTH_WS}" --mode static --json > "${SYNTH_B}"

# Mutate 1 byte in alpha/src/lib.rs
printf 'pub fn alpha() -> u32 { 2 }\n' > "${SYNTH_WS}/crates/alpha/src/lib.rs"
SYNTH_MUT="${TMP_ROOT}/synth_mut.json"
python3 "${REPO_ROOT}/scripts/lib/closure_partition.py" --repo-root "${SYNTH_WS}" --mode static --json > "${SYNTH_MUT}"

# Plant feature-unification drift: beta requests alpha's optional feature `extra-sim`
cat > "${SYNTH_WS}/crates/beta/Cargo.toml" <<'EOF'
[package]
name = "beta"
version = "0.0.1"
edition = "2024"

[dependencies]
alpha = { path = "../alpha", features = ["extra-sim"] }
EOF
SYNTH_DRIFT="${TMP_ROOT}/synth_drift.json"
python3 "${REPO_ROOT}/scripts/lib/closure_partition.py" --repo-root "${SYNTH_WS}" --mode static --json > "${SYNTH_DRIFT}"

# Plant direct cross-partition airlock edge into alpha
cat > "${SYNTH_WS}/crates/alpha/Cargo.toml" <<'EOF'
[package]
name = "alpha"
version = "0.0.1"
edition = "2024"

[dependencies]
frob-fsim = { path = "../frob-fsim" }
EOF
SYNTH_CROSS="${TMP_ROOT}/synth_cross.json"
python3 "${REPO_ROOT}/scripts/lib/closure_partition.py" --repo-root "${SYNTH_WS}" --mode static --json > "${SYNTH_CROSS}"

if python3 - "${SYNTH_A}" "${SYNTH_B}" "${SYNTH_MUT}" "${SYNTH_DRIFT}" "${SYNTH_CROSS}" <<'PY'
import json, sys
a, b, m, dr, cr = [json.load(open(p)) for p in sys.argv[1:6]]
# Base: alpha and beta are Surface-Fast; deterministic identical Merkle digest
assert a["crates"]["alpha"]["partition"] == "Surface-Fast"
assert a["crates"]["beta"]["partition"] == "Surface-Fast"
assert a["crates"]["alpha"]["merkle_closure_digest"] == b["crates"]["alpha"]["merkle_closure_digest"]
# 1-byte source mutation changes Merkle digest of both alpha and dependent beta
assert a["crates"]["alpha"]["merkle_closure_digest"] != m["crates"]["alpha"]["merkle_closure_digest"]
assert a["crates"]["beta"]["merkle_closure_digest"] != m["crates"]["beta"]["merkle_closure_digest"]
# Feature-unification drift auto-escalates alpha -> Airlock-Full
assert dr["crates"]["alpha"]["partition"] == "Airlock-Full"
assert dr["crates"]["alpha"]["partition_escalation"] == "feature-unification-drift"
# Direct cross-partition edge promotes alpha & beta to Airlock-Full
assert cr["crates"]["alpha"]["partition"] == "Airlock-Full"
assert cr["crates"]["beta"]["partition"] == "Airlock-Full"
assert "frob-fsim" in cr["crates"]["alpha"]["airlock_boundary_hits"]
PY
then
  pass "synthetic_isomorphism_drift_escalation_and_cross_partition_controls"
else
  fail "synthetic_isomorphism_drift_escalation_and_cross_partition_controls" "synthetic control check failed"
fi

# 4. Tropical (min,+) latency algebra & Homa-style SRPT anti-starvation test
SRPT_OUT="${TMP_ROOT}/srpt.json"
python3 "${REPO_ROOT}/scripts/lib/srpt_verify_sched.py" --lanes 4 --json > "${SRPT_OUT}"
if python3 - "${REPO_ROOT}/scripts/lib" "${SRPT_OUT}" <<'PY'
import json, sys
sys.path.insert(0, sys.argv[1])
from srpt_verify_sched import min_plus_convolve, pipeline_p99_envelope_s, rate_latency_curve, schedule_srpt_with_aging, VerifyJob

# Verify Tropical (min,+) associativity: (f (*) g) (*) h == f (*) (g (*) h)
f = rate_latency_curve(1.0, 2.0, 20)
g = rate_latency_curve(1.0, 3.0, 20)
h = rate_latency_curve(1.0, 4.0, 20)
assert min_plus_convolve(min_plus_convolve(f, g), h) == min_plus_convolve(f, min_plus_convolve(g, h))

# Verify continuous (min,+) composition on non-integer latencies never underestimates
env_frac = pipeline_p99_envelope_s(0.49, 0.49, 0.49, workers=1)
assert abs(env_frac["tropical_p99_envelope_s"] - 2.47) < 1e-6, env_frac
env_multi = pipeline_p99_envelope_s(0.89, 0.89, 0.89, workers=10)
assert abs(env_multi["tropical_p99_envelope_s"] - 2.77) < 1e-6, env_multi
assert env_multi["tropical_p99_envelope_s"] > env_multi["sum_latency_s"], env_multi

# Verify default 8-Airlock vs 2-Surface-Fast: Surface-Fast finishes <= 30s (no HOL blocking)
d = json.load(open(sys.argv[2]))
assert d["schema"] == "frob.srpt-schedule/1"
assert d["scheduler_mode"] == "tropical-srpt-aging"
assert d["max_surface_fast_turnaround_s"] <= 30.0

# Verify anti-starvation aging cap: continuous stream of short jobs cannot starve an Airlock job
jobs = [VerifyJob("heavy-0", "frob-fsim", "Airlock-Full", 20.0, 10.0, 10.0, 0.0)]
for i in range(10):
    jobs.append(VerifyJob(f"short-{i}", "frob-cert", "Surface-Fast", 5.0, 3.0, 2.0, float(i * 10)))
sched = schedule_srpt_with_aging(jobs, num_lanes=1, short_epoch_s=10.0, aging_multiplier=2.0)
heavy_row = [r for r in sched["schedule"] if r["job_id"] == "heavy-0"][0]
assert heavy_row["aged_override"] is True, f"expected aged_override on heavy-0: {heavy_row}"
assert heavy_row["wait_s"] <= 30.0, f"heavy-0 starved past aging bound: {heavy_row}"

# Verify malformed non-finite / negative job timings fail closed instead of crashing in ceil()
import math
from srpt_verify_sched import schedule_fifo_fallback
for bad_job in (
    VerifyJob("neg", "frob-core", "Surface-Fast", -1.0, 1.0, 1.0, 0.0),
    VerifyJob("inf", "frob-core", "Surface-Fast", math.inf, 1.0, 1.0, 0.0),
    VerifyJob("nan", "frob-core", "Surface-Fast", math.nan, 1.0, 1.0, 0.0),
):
    for sched_fn in (schedule_srpt_with_aging, schedule_fifo_fallback):
        try:
            sched_fn([bad_job], num_lanes=1)
        except ValueError:
            pass
        else:
            raise AssertionError(f"expected ValueError for malformed job {bad_job} in {sched_fn.__name__}")

for bad_args in ((math.nan, 1.0, 5), (1.0, math.nan, 5), (math.inf, 1.0, 5)):
    try:
        rate_latency_curve(*bad_args)
    except ValueError:
        pass
    else:
        raise AssertionError(f"expected ValueError for rate_latency_curve{bad_args}")

try:
    min_plus_convolve([0.0, math.nan], [0.0, 1.0])
except ValueError:
    pass
else:
    raise AssertionError("expected ValueError for NaN in min_plus_convolve")
PY
then
  pass "tropical_min_plus_and_srpt_anti_starvation"
else
  fail "tropical_min_plus_and_srpt_anti_starvation" "tropical/SRPT invariant failed"
fi

# 5. .rch/config.toml bulk exclusions & secret default preservation
if python3 - "${REPO_ROOT}/.rch/config.toml" <<'PY'
import sys, tomllib
data = tomllib.loads(open(sys.argv[1], encoding="utf-8").read())
pats = set(data["transfer"]["exclude_patterns"])
for req in (
    "web/out/kitchen/badas/",
    "web/node_modules/",
    "target/",
    "artifacts/",
    ".pytest_cache/",
    "*.pem",
    "*.key",
    "*.p12",
    "*.pfx",
    "*.keystore",
    "*.jks",
    "_netrc",
    ".aws/credentials",
    ".docker/config.json",
    ".npmrc",
    ".pypirc",
    "secring.*",
):
    assert req in pats, f"missing required exclude_pattern: {req}"
for forbidden_excl in ("crates/", "registries/", "schemas/"):
    assert forbidden_excl not in pats, f"must not exclude Rust/registry dir: {forbidden_excl}"
PY
then
  pass "rch_config_excludes_bulk_and_preserves_secrets"
else
  fail "rch_config_excludes_bulk_and_preserves_secrets" ".rch/config.toml check failed"
fi

# 6. fast_check.sh --dry-run --json & verify_shard.sh --plan-only --json
FAST_OUT="${TMP_ROOT}/fast_dry.json"
SHARD_OUT="${TMP_ROOT}/shard_plan.json"
BASH_BIN="bash"
if [ "$(uname -s)" = "Darwin" ] && [ -x /bin/bash ]; then
  BASH_BIN="/bin/bash"
fi
if "${BASH_BIN}" "${REPO_ROOT}/scripts/lib/fast_check.sh" -p frob-cert -p frob-core --mode static --dry-run --json > "${FAST_OUT}" \
  && "${BASH_BIN}" "${REPO_ROOT}/scripts/lib/verify_shard.sh" --crates frob-cert,frob-core,frob-fsim --plan-only --json > "${SHARD_OUT}"; then
  if python3 - "${FAST_OUT}" "${SHARD_OUT}" <<'PY'
import json, sys
f = json.load(open(sys.argv[1]))
s = json.load(open(sys.argv[2]))
assert f["overall_partition"] == "Surface-Fast"
assert f["dry_run"] is True
assert f["command"][0] == "cargo"
assert s["schema"] == "frob.srpt-schedule/1"
assert s["schedule"][0]["partition"] == "Surface-Fast"
assert s["schedule"][-1]["partition"] == "Airlock-Full"
PY
  then
    pass "fast_check_and_verify_shard_drivers"
  else
    fail "fast_check_and_verify_shard_drivers" "driver JSON assertions failed"
  fi
else
  fail "fast_check_and_verify_shard_drivers" "driver script exited non-zero"
fi

# 7. Per-edge default-features = false and transitive feature propagation (e.g. frob-verbs -> frob-analyze, frob-cli -> frob-verbs/referee)
DF_WS="${TMP_ROOT}/df_ws"
mkdir -p "${DF_WS}/crates/core/src" "${DF_WS}/crates/mid/src" "${DF_WS}/crates/surface/src" "${DF_WS}/crates/cli/src" "${DF_WS}/crates/frob-fsim/src"
cat > "${DF_WS}/Cargo.toml" <<'EOF'
[workspace]
resolver = "3"
members = ["crates/*"]
EOF
cat > "${DF_WS}/rust-toolchain.toml" <<'EOF'
[toolchain]
channel = "nightly-2026-08-31"
EOF
for c in core mid surface cli frob-fsim; do
  printf 'pub fn %s() -> u32 { 1 }\n' "$(printf '%s' "${c}" | tr '-' '_')" > "${DF_WS}/crates/${c}/src/lib.rs"
done
cat > "${DF_WS}/crates/core/Cargo.toml" <<'EOF'
[package]
name = "core"
version = "0.0.1"
edition = "2024"
EOF
cat > "${DF_WS}/crates/frob-fsim/Cargo.toml" <<'EOF'
[package]
name = "frob-fsim"
version = "0.0.1"
edition = "2024"
EOF
cat > "${DF_WS}/crates/mid/Cargo.toml" <<'EOF'
[package]
name = "mid"
version = "0.0.1"
edition = "2024"

[dependencies]
core = { path = "../core" }
frob-fsim = { path = "../frob-fsim", optional = true }

[features]
default = ["physics"]
physics = ["dep:frob-fsim"]
EOF
cat > "${DF_WS}/crates/surface/Cargo.toml" <<'EOF'
[package]
name = "surface"
version = "0.0.1"
edition = "2024"

[dependencies]
mid = { path = "../mid", default-features = false }

[features]
default = []
referee = ["mid/physics"]
EOF
cat > "${DF_WS}/crates/cli/Cargo.toml" <<'EOF'
[package]
name = "cli"
version = "0.0.1"
edition = "2024"

[dependencies]
surface = { path = "../surface", default-features = false }

[features]
default = []
referee = ["surface/referee"]
EOF

DF_BASE="${TMP_ROOT}/df_base.json"
DF_CLI_REF="${TMP_ROOT}/df_cli_ref.json"
LIVE_CLI_DEF="${TMP_ROOT}/live_cli_def.json"
LIVE_CLI_REF="${TMP_ROOT}/live_cli_ref.json"
python3 "${REPO_ROOT}/scripts/lib/closure_partition.py" --repo-root "${DF_WS}" --mode static --json > "${DF_BASE}"
python3 "${REPO_ROOT}/scripts/lib/closure_partition.py" --repo-root "${DF_WS}" --mode static --crate cli --features referee --json > "${DF_CLI_REF}"
python3 "${REPO_ROOT}/scripts/lib/closure_partition.py" --repo-root "${REPO_ROOT}" --mode static --crate frob-cli --json > "${LIVE_CLI_DEF}"
python3 "${REPO_ROOT}/scripts/lib/closure_partition.py" --repo-root "${REPO_ROOT}" --mode static --crate frob-cli --features referee --json > "${LIVE_CLI_REF}"

if python3 - "${DF_BASE}" "${DF_CLI_REF}" "${LIVE_CLI_DEF}" "${LIVE_CLI_REF}" <<'PY'
import json, sys
base, cli_ref, live_def, live_ref = [json.load(open(p)) for p in sys.argv[1:5]]
# mid itself has default=["physics"] -> Airlock-Full, while surface & cli pass default-features=false -> Surface-Fast
assert base["crates"]["mid"]["partition"] == "Airlock-Full", base["crates"]["mid"]
assert base["crates"]["surface"]["partition"] == "Surface-Fast", base["crates"]["surface"]
assert base["crates"]["cli"]["partition"] == "Surface-Fast", base["crates"]["cli"]
assert "frob-fsim" not in base["crates"]["surface"]["closure"]
assert "frob-fsim" not in base["crates"]["cli"]["closure"]
# Transitive feature forwarding cli/referee -> surface/referee -> mid/physics -> dep:frob-fsim flips cli to Airlock-Full
assert cli_ref["overall_partition"] == "Airlock-Full", cli_ref
assert "frob-fsim" in cli_ref["crates"]["cli"]["airlock_boundary_hits"]
assert cli_ref["crates"]["cli"]["merkle_closure_digest"] != base["crates"]["cli"]["merkle_closure_digest"]
# Live workspace frob-cli default is Surface-Fast, while frob-cli --features referee propagates through frob-verbs to Airlock-Full
assert live_def["overall_partition"] == "Surface-Fast", live_def
assert live_ref["overall_partition"] == "Airlock-Full", live_ref
assert "frob-fsim" in live_ref["crates"]["frob-cli"]["airlock_boundary_hits"]
assert live_def["crates"]["frob-cli"]["merkle_closure_digest"] != live_ref["crates"]["frob-cli"]["merkle_closure_digest"]
PY
then
  pass "default_features_false_and_transitive_feature_propagation"
else
  fail "default_features_false_and_transitive_feature_propagation" "default-features=false or transitive feature propagation check failed"
fi

# 8. Space-separated --features, pass-through -- --all-features / -- --features, and multi-hop workspace drift
SPACE_OUT="${TMP_ROOT}/fast_space.json"
ALLF_OUT="${TMP_ROOT}/fast_allf.json"
PASSF_OUT="${TMP_ROOT}/fast_passf.json"
if "${BASH_BIN}" "${REPO_ROOT}/scripts/lib/fast_check.sh" -p frob-verbs --features "default referee" --mode static --dry-run --json > "${SPACE_OUT}" \
  && "${BASH_BIN}" "${REPO_ROOT}/scripts/lib/fast_check.sh" -p frob-verbs --mode static --dry-run --json -- --all-features > "${ALLF_OUT}" \
  && "${BASH_BIN}" "${REPO_ROOT}/scripts/lib/fast_check.sh" -p frob-verbs --mode static --dry-run --json -- --features referee > "${PASSF_OUT}"; then
  if python3 - "${SPACE_OUT}" "${ALLF_OUT}" "${PASSF_OUT}" <<'PY'
import json, sys
space_d, allf_d, passf_d = [json.load(open(p)) for p in sys.argv[1:4]]
for name, doc in (("space", space_d), ("all-features", allf_d), ("passthrough-features", passf_d)):
    assert doc["overall_partition"] == "Airlock-Full", f"{name}: {doc}"
    assert "frob-airlock-" in doc["target_dir"], f"{name}: {doc['target_dir']}"
    assert "frob-fsim" in doc["crates"]["frob-verbs"]["airlock_boundary_hits"], f"{name}: {doc}"
PY
  then
    pass "fast_check_space_and_passthrough_features_escalate"
  else
    fail "fast_check_space_and_passthrough_features_escalate" "feature-forwarding partition assertions failed"
  fi
else
  fail "fast_check_space_and_passthrough_features_escalate" "fast_check.sh exited non-zero"
fi

TRANS_WS="${TMP_ROOT}/trans_ws"
mkdir -p "${TRANS_WS}/crates/alpha/src" "${TRANS_WS}/crates/beta/src" "${TRANS_WS}/crates/gamma/src" \
  "${TRANS_WS}/crates/alpha2/src" "${TRANS_WS}/crates/mid2/src" "${TRANS_WS}/crates/top2/src" \
  "${TRANS_WS}/crates/frob-fsim/src"
cat > "${TRANS_WS}/Cargo.toml" <<'EOF'
[workspace]
resolver = "3"
members = ["crates/*"]
EOF
cat > "${TRANS_WS}/rust-toolchain.toml" <<'EOF'
[toolchain]
channel = "nightly-2026-08-31"
EOF
for c in alpha beta gamma alpha2 mid2 top2 frob-fsim; do
  printf 'pub fn %s() -> u32 { 1 }\n' "$(printf '%s' "${c}" | tr '-' '_')" > "${TRANS_WS}/crates/${c}/src/lib.rs"
done
cat > "${TRANS_WS}/crates/frob-fsim/Cargo.toml" <<'EOF'
[package]
name = "frob-fsim"
version = "0.0.1"
edition = "2024"
EOF
cat > "${TRANS_WS}/crates/alpha/Cargo.toml" <<'EOF'
[package]
name = "alpha"
version = "0.0.1"
edition = "2024"

[dependencies]
frob-fsim = { path = "../frob-fsim", optional = true }

[features]
default = []
extra-sim = ["dep:frob-fsim"]
EOF
cat > "${TRANS_WS}/crates/beta/Cargo.toml" <<'EOF'
[package]
name = "beta"
version = "0.0.1"
edition = "2024"

[dependencies]
alpha = { path = "../alpha", features = ["extra-sim"] }
EOF
cat > "${TRANS_WS}/crates/gamma/Cargo.toml" <<'EOF'
[package]
name = "gamma"
version = "0.0.1"
edition = "2024"

[dependencies]
alpha = { path = "../alpha" }
EOF
cat > "${TRANS_WS}/crates/alpha2/Cargo.toml" <<'EOF'
[package]
name = "alpha2"
version = "0.0.1"
edition = "2024"

[dependencies]
frob-fsim = { path = "../frob-fsim", optional = true }

[features]
default = []
extra-sim = ["dep:frob-fsim"]
EOF
cat > "${TRANS_WS}/crates/mid2/Cargo.toml" <<'EOF'
[package]
name = "mid2"
version = "0.0.1"
edition = "2024"

[dependencies]
alpha2 = { path = "../alpha2" }

[features]
default = []
m = ["alpha2/extra-sim"]
EOF
cat > "${TRANS_WS}/crates/top2/Cargo.toml" <<'EOF'
[package]
name = "top2"
version = "0.0.1"
edition = "2024"

[dependencies]
mid2 = { path = "../mid2", features = ["m"] }
EOF

TRANS_OUT="${TMP_ROOT}/trans_ws.json"
python3 "${REPO_ROOT}/scripts/lib/closure_partition.py" --repo-root "${TRANS_WS}" --mode static --json > "${TRANS_OUT}"
if python3 - "${TRANS_OUT}" <<'PY'
import json, sys
d = json.load(open(sys.argv[1]))
# Dependent of escalated crate (gamma -> alpha) must escalate to Airlock-Full
assert d["crates"]["alpha"]["partition"] == "Airlock-Full", d["crates"]["alpha"]
assert d["crates"]["beta"]["partition"] == "Airlock-Full", d["crates"]["beta"]
assert d["crates"]["gamma"]["partition"] == "Airlock-Full", d["crates"]["gamma"]
assert d["crates"]["gamma"]["partition_escalation"] == "feature-unification-drift", d["crates"]["gamma"]
# 2-hop transitive workspace feature chain (top2 -> mid2/m -> alpha2/extra-sim) must escalate alpha2 too
assert d["crates"]["top2"]["partition"] == "Airlock-Full", d["crates"]["top2"]
assert d["crates"]["mid2"]["partition"] == "Airlock-Full", d["crates"]["mid2"]
assert d["crates"]["alpha2"]["partition"] == "Airlock-Full", d["crates"]["alpha2"]
assert d["crates"]["alpha2"]["partition_escalation"] == "feature-unification-drift", d["crates"]["alpha2"]
PY
then
  pass "workspace_drift_escalates_dependents_and_multihop_chains"
else
  fail "workspace_drift_escalates_dependents_and_multihop_chains" "transitive workspace drift check failed"
fi

# 10. fast_check.sh never fails open on attached -F<feat> or extra -p/--workspace after --
FC_ATTACHED_OUT="${TMP_ROOT}/fc_attached_F.json"
FC_EXTRA_P_OUT="${TMP_ROOT}/fc_extra_p.json"
FC_WS_OUT="${TMP_ROOT}/fc_ws.json"
bash "${REPO_ROOT}/scripts/lib/fast_check.sh" -p frob-verbs --mode static --dry-run --json -- -Freferee > "${FC_ATTACHED_OUT}"
bash "${REPO_ROOT}/scripts/lib/fast_check.sh" -p frob-verbs --mode static --dry-run --json -- -pfrob-fsim > "${FC_EXTRA_P_OUT}"
bash "${REPO_ROOT}/scripts/lib/fast_check.sh" -p frob-verbs --mode static --dry-run --json -- --workspace > "${FC_WS_OUT}"
if python3 - "${FC_ATTACHED_OUT}" "${FC_EXTRA_P_OUT}" "${FC_WS_OUT}" <<'PY'
import json, sys
for label, path in [("attached -Freferee", sys.argv[1]), ("extra -pfrob-fsim", sys.argv[2]), ("extra --workspace", sys.argv[3])]:
    d = json.load(open(path))
    assert d["overall_partition"] == "Airlock-Full", f"{label}: expected Airlock-Full, got {d['overall_partition']}"
    assert "frob-airlock-" in d["target_dir"], f"{label}: expected frob-airlock target_dir, got {d['target_dir']}"
PY
then
  pass "fast_check_attached_feature_and_extra_package_flags_escalate"
else
  fail "fast_check_attached_feature_and_extra_package_flags_escalate" "attached -F or extra -p/--workspace failed open"
fi

# 11. Dep-qualified CLI features (`dep/feat`), global `--all-features` without `--crate`,
#     1-node self-loop cycle detection, and `--mode auto` fallback when `cargo` is unavailable.
CLI_DEP_FEAT_OUT="${TMP_ROOT}/cli_dep_feat.json"
bash "${REPO_ROOT}/scripts/lib/fast_check.sh" -p frob-cli --features frob-verbs/referee --mode static --dry-run --json > "${CLI_DEP_FEAT_OUT}"

SINGLE_WS="${TMP_ROOT}/single_allf_ws"
mkdir -p "${SINGLE_WS}/crates/solo/src" "${SINGLE_WS}/crates/frob-fsim/src"
cat > "${SINGLE_WS}/Cargo.toml" <<'EOF'
[workspace]
resolver = "3"
members = ["crates/*"]
EOF
cat > "${SINGLE_WS}/rust-toolchain.toml" <<'EOF'
[toolchain]
channel = "nightly-2026-08-31"
EOF
cat > "${SINGLE_WS}/crates/frob-fsim/Cargo.toml" <<'EOF'
[package]
name = "frob-fsim"
version = "0.0.1"
edition = "2024"
EOF
printf 'pub fn sim() {}\n' > "${SINGLE_WS}/crates/frob-fsim/src/lib.rs"
cat > "${SINGLE_WS}/crates/solo/Cargo.toml" <<'EOF'
[package]
name = "solo"
version = "0.0.1"
edition = "2024"

[dependencies]
frob-fsim = { path = "../frob-fsim", optional = true }

[features]
default = []
sim = ["dep:frob-fsim"]
EOF
printf 'pub fn solo() {}\n' > "${SINGLE_WS}/crates/solo/src/lib.rs"

SINGLE_DEF="${TMP_ROOT}/single_def.json"
SINGLE_ALLF="${TMP_ROOT}/single_allf.json"
SINGLE_AUTO_NOCARGO="${TMP_ROOT}/single_auto_nocargo.json"
python3 "${REPO_ROOT}/scripts/lib/closure_partition.py" --repo-root "${SINGLE_WS}" --mode static --json > "${SINGLE_DEF}"
python3 "${REPO_ROOT}/scripts/lib/closure_partition.py" --repo-root "${SINGLE_WS}" --mode static --all-features --json > "${SINGLE_ALLF}"
PY_BIN="$(command -v python3)"
PATH="" "${PY_BIN}" "${REPO_ROOT}/scripts/lib/closure_partition.py" --repo-root "${SINGLE_WS}" --mode auto --json > "${SINGLE_AUTO_NOCARGO}"

SELF_WS="${TMP_ROOT}/self_loop_ws"
mkdir -p "${SELF_WS}/crates/selfloop/src"
cat > "${SELF_WS}/Cargo.toml" <<'EOF'
[workspace]
resolver = "3"
members = ["crates/*"]
EOF
cat > "${SELF_WS}/rust-toolchain.toml" <<'EOF'
[toolchain]
channel = "nightly-2026-08-31"
EOF
cat > "${SELF_WS}/crates/selfloop/Cargo.toml" <<'EOF'
[package]
name = "selfloop"
version = "0.0.1"
edition = "2024"

[dependencies]
selfloop = { path = "." }
EOF
printf 'pub fn selfloop() {}\n' > "${SELF_WS}/crates/selfloop/src/lib.rs"
SELF_ERR="${TMP_ROOT}/self_loop.err"
SELF_RC=0
python3 "${REPO_ROOT}/scripts/lib/closure_partition.py" --repo-root "${SELF_WS}" --mode static --json >/dev/null 2>"${SELF_ERR}" || SELF_RC=$?

if [ "${SELF_RC}" -ne 0 ] && grep -qi "cycle" "${SELF_ERR}" \
  && python3 - "${CLI_DEP_FEAT_OUT}" "${SINGLE_DEF}" "${SINGLE_ALLF}" "${SINGLE_AUTO_NOCARGO}" <<'PY'
import json, sys
cli_dep, s_def, s_allf, s_auto = [json.load(open(p)) for p in sys.argv[1:5]]
assert cli_dep["overall_partition"] == "Airlock-Full", cli_dep
assert "frob-fsim" in cli_dep["crates"]["frob-cli"]["airlock_boundary_hits"], cli_dep
assert s_def["crates"]["solo"]["partition"] == "Surface-Fast", s_def
assert s_allf["crates"]["solo"]["partition"] == "Airlock-Full", s_allf
assert "frob-fsim" in s_allf["crates"]["solo"]["airlock_boundary_hits"], s_allf
assert s_auto["resolution_source"] == "static-manifest", s_auto
assert s_auto["crates"]["solo"]["partition"] == "Surface-Fast", s_auto
PY
then
  pass "dep_qualified_features_global_all_features_self_loop_and_missing_cargo"
else
  fail "dep_qualified_features_global_all_features_self_loop_and_missing_cargo" "self_rc=${SELF_RC} err=$(cat "${SELF_ERR}")"
fi

# 12. verify_shard.sh argument validation and srpt_verify_sched.py strict bounds/JSON validation
VS_EMPTY_RC=0
"${BASH_BIN}" "${REPO_ROOT}/scripts/lib/verify_shard.sh" --crates "," --plan-only >/dev/null 2>&1 || VS_EMPTY_RC=$?
VS_BLANK_RC=0
"${BASH_BIN}" "${REPO_ROOT}/scripts/lib/verify_shard.sh" --crates "" --plan-only >/dev/null 2>&1 || VS_BLANK_RC=$?
VS_ZERO_LANES_RC=0
"${BASH_BIN}" "${REPO_ROOT}/scripts/lib/verify_shard.sh" --lanes 0 --plan-only >/dev/null 2>&1 || VS_ZERO_LANES_RC=$?
VS_NEG_RET_RC=0
"${BASH_BIN}" "${REPO_ROOT}/scripts/lib/verify_shard.sh" --max-retries -1 --plan-only >/dev/null 2>&1 || VS_NEG_RET_RC=$?
VS_ZERO_RET_RC=0
"${BASH_BIN}" "${REPO_ROOT}/scripts/lib/verify_shard.sh" --crates frob-cert --max-retries 0 --plan-only --json >/dev/null 2>&1 || VS_ZERO_RET_RC=$?

if [ "${VS_EMPTY_RC}" -eq 2 ] && [ "${VS_BLANK_RC}" -eq 2 ] && [ "${VS_ZERO_LANES_RC}" -eq 2 ] && [ "${VS_NEG_RET_RC}" -eq 2 ] && [ "${VS_ZERO_RET_RC}" -eq 0 ] \
  && python3 - "${REPO_ROOT}/scripts/lib" "${TMP_ROOT}" <<'PY'
import math, pathlib, subprocess, sys
sys.path.insert(0, sys.argv[1])
from srpt_verify_sched import service_curve_delay_bound_s

assert math.isinf(service_curve_delay_bound_s(10.0, [0.0, 1.0, 2.0]))
assert math.isinf(service_curve_delay_bound_s(1.0, []))
assert service_curve_delay_bound_s(0.0, []) == 0.0
for bad_demand, bad_curve in (
    (math.nan, [0.0, 1.0]),
    (math.inf, [0.0, 1.0]),
    (True, [0.0, 1.0]),
    (1.0, [0.0, math.nan]),
    (1.0, [0.0, True]),
):
    try:
        service_curve_delay_bound_s(bad_demand, bad_curve)
    except ValueError:
        pass
    else:
        raise AssertionError(f"expected ValueError for ({bad_demand!r}, {bad_curve!r})")

tmp = pathlib.Path(sys.argv[2])
script = pathlib.Path(sys.argv[1]) / "srpt_verify_sched.py"
for name, body in (
    ("list_root", "[]"),
    ("null_root", "null"),
    ("bool_sync", '{"jobs": [{"sync_s": true}]}'),
    ("null_compile", '{"jobs": [{"compile_s": null}]}'),
):
    p = tmp / f"srpt_bad_{name}.json"
    p.write_text(body, encoding="utf-8")
    r = subprocess.run([sys.executable, str(script), "--jobs-json", str(p), "--json"], capture_output=True, text=True, check=False)
    assert r.returncode == 2, f"{name}: expected rc=2, got {r.returncode} stderr={r.stderr!r}"
    assert "Traceback" not in r.stderr, f"{name}: unexpected traceback in stderr: {r.stderr!r}"
PY
then
  pass "verify_shard_and_srpt_strict_validation"
else
  fail "verify_shard_and_srpt_strict_validation" "empty=${VS_EMPTY_RC} blank=${VS_BLANK_RC} lanes=${VS_ZERO_LANES_RC} neg=${VS_NEG_RET_RC} zero=${VS_ZERO_RET_RC}"
fi

printf '\nclosure_partition_test.sh: passed=%s failed=%s\n' "${PASS}" "${FAIL}"
if [ "${FAIL}" -ne 0 ]; then
  exit 1
fi
exit 0
