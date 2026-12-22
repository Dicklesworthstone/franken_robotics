#!/usr/bin/env bash
# e2e: bead=N40-07 milestone=M0 labels=delivery,gate,m0,solid,suite,test,workspace gates=INT-TOOLCHAIN-01,INT-ASUP-01 seed=0 timeout_s=600 needs=cpu plants=outside-firewall,admission-inherited,missing-route-m2,pin-moved-during-freeze
#
# End-to-end verification of the N40-07 dependency firewall at milestone exits (§43.2, §40.1 rule 7,
# §40.2, §33.6, §33.7, KA-866, KA-867, RC-22, RC-23, RC-24):
#   1. On a scratch copy, runs `cargo xtask check-deps` and `check-stack` (`--report firewall`),
#      then the M0 firewall check, recording U/A counts, package names, and lock digest.
#   2. Negative control `outside-firewall` (RC-23): plants a path dependency on unadmitted sibling
#      crate `cudarc` in an M1 crate and asserts `foundation-outside-firewall` names the package,
#      pulling crate, and manifest path.
#   3. Negative control `admission-inherited` (RC-22): plants an M0-pinned admission record for a
#      group (`stats`) first reached at M3 and asserts `admission-inherited` (delegating Step 3 to
#      N33a-07's `xtask check-stack --report never-inherited`).
#   4. Negative control `missing-route-m2`: marks `INT-CUDA-01` `fail` at M2 with no variant record
#      and asserts `missing-foundation-without-route` naming `FD-CUDA`, then adds the `m2-no-gpu`
#      variant record and asserts the block clears.
#   5. Negative control `pin-moved-during-freeze` (RC-24): plants a sibling pin change inside a
#      synthetic M7 `[freeze]` window and asserts `pin-moved-during-freeze` listing voided runs.
#   6. Emits structured evidence `{claim: known-answer, class: Tested, tier: G0:host, determinism: D0, seed: 0}`.
#
# Bash 3.2 (macOS) and Linux compatible. Never edits sibling repos; never deletes files or
# directories (AGENTS.md Rule 6).
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

PASS_ARGS=()
while [ "$#" -gt 0 ]; do
  case "$1" in
    --dry-run)
      export E2E_DRY_RUN=1
      shift
      ;;
    *)
      PASS_ARGS=("${PASS_ARGS[@]}" "$1")
      shift
      ;;
  esac
done

e2e_init "dependency_firewall" "N40-07" ${PASS_ARGS[@]+"${PASS_ARGS[@]}"}
e2e_gate "INT-TOOLCHAIN-01"
e2e_gate "INT-ASUP-01"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] dependency_firewall.sh (N40-07)\n'
  printf '[dry-run] step 1 (scratch_m0_firewall): check-deps + check-stack --report firewall + firewall M0\n'
  printf '[dry-run] step 2 (outside-firewall): plant cudarc in M1 crate -> foundation-outside-firewall\n'
  printf '[dry-run] step 3 (admission-inherited): plant M0 record for M3 group stats -> admission-inherited\n'
  printf '[dry-run] step 4 (missing-route-m2): fail INT-CUDA-01 at M2 -> missing-foundation-without-route, then variant clears\n'
  printf '[dry-run] step 5 (pin-moved-during-freeze): move pin inside synthetic M7 [freeze] -> pin-moved-during-freeze + voided runs\n'
  printf '[dry-run] step 6 (evidence_summary): emit known-answer/Tested/G0:host/D0/seed=0 evidence artifact\n'
  exit 77
fi

mkdir -p "${E2E_WORK_DIR}"

if [ -n "${FROB_XTASK_BIN:-}" ] && [ -x "${FROB_XTASK_BIN}" ]; then
  XTASK_CMD=("${FROB_XTASK_BIN}")
else
  XTASK_CMD=(cargo run --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" --quiet --offline -p xtask --bin xtask --)
fi

if [ -n "${FROB_EXIT_REVIEW_BIN:-}" ] && [ -x "${FROB_EXIT_REVIEW_BIN}" ]; then
  REVIEW_CMD=("${FROB_EXIT_REVIEW_BIN}")
else
  REVIEW_CMD=(cargo run --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" --quiet --offline -p frob-conformance --example exit_review --)
fi

run_xtask() {
  "${XTASK_CMD[@]}" "$@"
}

run_exit_review() {
  "${REVIEW_CMD[@]}" "$@"
}

blake3_file() {
  if command -v b3sum >/dev/null 2>&1; then
    b3sum --no-names "$1" | awk '{print $1}'
  else
    run_exit_review hash-blake3 "$1" | tr -d '[:space:]'
  fi
}

git_synth() {
  local dir="$1"
  shift
  GIT_CONFIG_COUNT=2 \
    GIT_CONFIG_KEY_0="commit.gpgsign" GIT_CONFIG_VALUE_0="false" \
    GIT_CONFIG_KEY_1="core.autocrlf" GIT_CONFIG_VALUE_1="false" \
    GIT_AUTHOR_NAME="synthetic" GIT_AUTHOR_EMAIL="synthetic@example.com" \
    GIT_COMMITTER_NAME="synthetic" GIT_COMMITTER_EMAIL="synthetic@example.com" \
    git -C "${dir}" "$@"
}

# Build a lightweight scratch repository carrying the real franken-stack.lock, milestones.toml,
# and gates.toml (plus optional workspace crates for graph checks).
stage_base_scratch() {
  local dst="$1"
  mkdir -p "${dst}/registries" "${dst}/crates/frob-core/src"
  cp "${E2E_REPO_ROOT}/franken-stack.lock" "${dst}/franken-stack.lock"
  cp "${E2E_REPO_ROOT}/registries/milestones.toml" "${dst}/registries/milestones.toml"
  cp "${E2E_REPO_ROOT}/registries/gates.toml" "${dst}/registries/gates.toml"
  cat > "${dst}/Cargo.toml" <<'EOF'
[workspace]
resolver = "3"
members = ["crates/frob-core"]
EOF
  cat > "${dst}/crates/frob-core/Cargo.toml" <<'EOF'
[package]
name = "frob-core"
version = "0.1.0"
edition = "2024"

[package.metadata.frob]
layer = 0
rank = 1
EOF
  printf 'pub const CORE_OK: u32 = 1;\n' > "${dst}/crates/frob-core/src/lib.rs"
}

# Helper: build the M1 outside-firewall scratch tree with `cudarc` linked by `frob-sim`.
build_outside_firewall_scratch() {
  local dst="$1"
  stage_base_scratch "${dst}"
  mkdir -p "${dst}/crates/frob-sim/src" "${dst}/vendor/cudarc/src"
  cat > "${dst}/vendor/cudarc/Cargo.toml" <<'EOF'
[package]
name = "cudarc"
version = "0.19.9"
edition = "2024"
EOF
  printf 'pub const CUDA_OK: u32 = 1;\n' > "${dst}/vendor/cudarc/src/lib.rs"
  cat > "${dst}/crates/frob-sim/Cargo.toml" <<'EOF'
[package]
name = "frob-sim"
version = "0.1.0"
edition = "2024"

[dependencies]
cudarc = { path = "../../vendor/cudarc" }
EOF
  printf 'pub const SIM_OK: u32 = 1;\n' > "${dst}/crates/frob-sim/src/lib.rs"
}

# Helper: build a real 2-commit git repo where group `stats` has only an M0-pinned record.
build_inherited_scratch() {
  local base="$1"
  local sib="${base}/frankensim"
  local repo="${base}/repo"
  mkdir -p "${sib}/crates/fs-uq/src"
  git_synth "${sib}" init -q -b main
  cat > "${sib}/crates/fs-uq/Cargo.toml" <<'EOF'
[package]
name = "fs-uq"
version = "0.1.0"
edition = "2024"
EOF
  printf 'pub const X: u32 = 1;\n' > "${sib}/crates/fs-uq/src/lib.rs"
  git_synth "${sib}" add .
  GIT_AUTHOR_DATE="2026-11-24T00:00:00Z" GIT_COMMITTER_DATE="2026-11-24T00:00:00Z" \
    git_synth "${sib}" commit -q -m "sib init"
  local sib_rev
  sib_rev="$(git_synth "${sib}" rev-parse HEAD)"

  mkdir -p "${repo}/crates/frob-fsim/src" "${repo}/.cargo" "${repo}/registries" \
    "${repo}/receipts/outputs" "${repo}/receipts/admissions/INT-FSIM-14"
  git_synth "${repo}" init -q -b main
  printf '[toolchain]\nchannel = "nightly-2026-08-31"\n' > "${repo}/rust-toolchain.toml"
  printf '[env]\nFRANKENSIM_DEPGRAPH_SALT = "synthetic-v1"\n' > "${repo}/.cargo/config.toml"
  printf 'schema = "frob.lifts/1"\n' > "${repo}/registries/lifts.toml"
  cp "${E2E_REPO_ROOT}/registries/gates.toml" "${repo}/registries/gates.toml"
  cp "${E2E_REPO_ROOT}/registries/milestones.toml" "${repo}/registries/milestones.toml"
  cat > "${repo}/Cargo.toml" <<'EOF'
[workspace]
resolver = "3"
members = ["crates/frob-fsim"]
EOF
  cat > "${repo}/crates/frob-fsim/Cargo.toml" <<'EOF'
[package]
name = "frob-fsim"
version = "0.1.0"
edition = "2024"

[dependencies]
fs-uq = { path = "../../../frankensim/crates/fs-uq", optional = true }

[features]
default = ["referee"]
referee = []
stats = ["dep:fs-uq"]
EOF
  printf 'pub const FSIM_OK: u32 = 1;\n' > "${repo}/crates/frob-fsim/src/lib.rs"
  cat > "${repo}/Cargo.lock" <<'EOF'
# This file is automatically @generated by Cargo.
version = 4

[[package]]
name = "frob-fsim"
version = "0.1.0"
dependencies = ["fs-uq"]

[[package]]
name = "fs-uq"
version = "0.1.0"
EOF
  cat > "${repo}/franken-stack.lock" <<EOF
toolchain = "nightly-2026-08-31"

[[foundation]]
id = "FD-FSIM"
name = "frankensim"
posture = "consume-path"
path = "../frankensim"
git_rev = "${sib_rev}"
toolchain = "nightly-2026-08-31"
features = ["referee"]
build_env = { FRANKENSIM_DEPGRAPH_SALT = "synthetic-v1" }
confined_to = ["frob-fsim"]
admission_gate = "INT-FSIM-01..18"
fallback = "KILL-FSIM"
first_needed = "M0"
required_at = ["M1", "M3"]
optional_at = []
firewall_cells = { M1 = "referee", M3 = "statistics" }
EOF
  git_synth "${repo}" add .
  GIT_AUTHOR_DATE="2026-11-25T00:00:00Z" GIT_COMMITTER_DATE="2026-11-25T00:00:00Z" \
    git_synth "${repo}" commit -q -m "M0 commit without stats"
  local m0_rev
  m0_rev="$(git_synth "${repo}" rev-parse HEAD)"

  # Write a clean stack receipt at M0 via xtask (or deterministic hash when stubbed).
  run_xtask check-stack --root "${repo}" --write-receipt --json >/dev/null
  local sr_hash
  sr_hash="$(tr -d '[:space:]' < "${repo}/receipts/HEAD")"

  # Now advance repo to an M3 commit enabling `stats` and recording M0 exit + M3 start calendar.
  cat > "${repo}/crates/frob-fsim/Cargo.toml" <<'EOF'
[package]
name = "frob-fsim"
version = "0.1.0"
edition = "2024"

[dependencies]
fs-uq = { path = "../../../frankensim/crates/fs-uq", optional = true }

[features]
default = ["referee", "stats"]
referee = []
stats = ["dep:fs-uq"]
EOF
  git_synth "${repo}" add crates/frob-fsim/Cargo.toml
  GIT_AUTHOR_DATE="2027-02-01T00:00:00Z" GIT_COMMITTER_DATE="2027-02-01T00:00:00Z" \
    git_synth "${repo}" commit -q -m "M3 commit enabling stats"
  local m3_rev
  m3_rev="$(git_synth "${repo}" rev-parse HEAD)"

  # Stamp M0 started/exited and M3 started in scratch registries/milestones.toml and write an
  # M0-pinned admission record covering `stats`.
  python3 -B - "${repo}" "${m0_rev}" "${m3_rev}" "${sib_rev}" "${sr_hash}" <<'PY'
import hashlib, json, pathlib, re, sys
repo = pathlib.Path(sys.argv[1])
m0_rev, m3_rev, sib_rev, sr_hash = sys.argv[2:6]

ms_p = repo / "registries/milestones.toml"
ms_txt = ms_p.read_text(encoding="utf-8")
def patch_ms(txt, ms_id, started, exited):
    pat = re.compile(rf'(?ms)^(\[\[milestone\]\]\nid = "{ms_id}".*?)(?=^\[\[milestone\]\]|\Z)')
    m = pat.search(txt)
    assert m, f"missing {ms_id}"
    blk = m.group(1)
    blk = re.sub(r'(?m)^started = ".*"$', f'started = "{started}"', blk, count=1)
    if exited is not None:
        blk = re.sub(r'(?m)^exited = ".*"$', f'exited = "{exited}"', blk, count=1)
    return txt[:m.start()] + blk + txt[m.end():]

ms_txt = patch_ms(ms_txt, "M0", f"{m0_rev} 2026-11-24T00:00Z", f"{m0_rev} 2026-12-01T00:00Z")
ms_txt = patch_ms(ms_txt, "M3", f"{m3_rev} 2027-02-01T00:00Z", None)
ms_p.write_text(ms_txt, encoding="utf-8")

# Write synthetic metadata JSON exposing ONLY `FD-FSIM:stats` so Step 3 checks it cleanly.
meta = {
    "packages": [
        {"id": "ws:frob-fsim", "name": "frob-fsim", "manifest_path": "crates/frob-fsim/Cargo.toml"}
    ],
    "workspace_members": ["ws:frob-fsim"],
    "resolve": {
        "nodes": [
            {"id": "ws:frob-fsim", "deps": [], "features": ["stats"]}
        ]
    },
}
(repo / "m3_metadata.json").write_text(json.dumps(meta), encoding="utf-8")

# Write output blob and canonical admission record using BLAKE3 if available, else deterministic
# hash via frob-e2e isn't needed when xtask hashes; write record via python blake3 fallback only
# when xtask is stubbed, otherwise let the shell compute blake3 if present.
out_txt = b"INT-FSIM-14 M0 record\n"
(repo / "receipts/outputs/out.tmp").write_bytes(out_txt)
PY

  local out_hash
  out_hash="$(blake3_file "${repo}/receipts/outputs/out.tmp")"
  cp "${repo}/receipts/outputs/out.tmp" "${repo}/receipts/outputs/${out_hash}.txt"

  python3 -B - "${repo}" "${m0_rev}" "${sib_rev}" "${sr_hash}" "${out_hash}" > "${repo}/rec_canon.tmp" <<'PY'
import json, sys
_, m0_rev, sib_rev, sr_hash, out_hash = sys.argv[1:6]
rec = {
    "command": ["cargo", "test"],
    "controls": [{"caught": True, "id": "NC-SYNTH-14"}],
    "covers": {"crates": [], "groups": ["stats"], "tool": None},
    "exit": 0,
    "facts_reread": [],
    "foundation": "FD-FSIM",
    "gate": "INT-FSIM-14",
    "harness_receipt": None,
    "host": {"class": "trj", "fingerprint": None},
    "measured": [{"name": "stats_ok", "relation": ">=", "threshold": 1, "unit": "count", "value": 1}],
    "output_excerpt": "INT-FSIM-14 M0 record\n",
    "output_hash": out_hash,
    "recorded": {"date": "2026-11-25T00:00:00Z", "implemented_by": "session:author", "session": "session:reviewer"},
    "repo_rev": m0_rev,
    "schema": "frob.admission/1",
    "sibling_rev": sib_rev,
    "stack_receipt": f"sr:{sr_hash}",
    "status": "pass",
    "toolchain": "nightly-2026-08-31",
    "workspace": "core",
}
sys.stdout.write(json.dumps(rec, separators=(",", ":"), sort_keys=True))
PY
  local rec_hash
  rec_hash="$(blake3_file "${repo}/rec_canon.tmp")"
  cp "${repo}/rec_canon.tmp" "${repo}/receipts/admissions/INT-FSIM-14/${rec_hash}.json"
}

# Helper: build a scratch tree with all M2 gates passing except INT-CUDA-01 = fail.
build_m2_missing_route_scratch() {
  local dst="$1"
  stage_base_scratch "${dst}"
  python3 -B - "${dst}/registries/gates.toml" <<'PY'
import pathlib, sys
all_ids = [
    "INT-TOOLCHAIN-01",
    "INT-FSIM-01", "INT-FSIM-02", "INT-FSIM-03", "INT-FSIM-04", "INT-FSIM-05",
    "INT-FSIM-06", "INT-FSIM-07", "INT-FSIM-08", "INT-FSIM-09", "INT-FSIM-10",
    "INT-FSIM-11", "INT-FSIM-13", "INT-FSIM-14", "INT-FSIM-15", "INT-FSIM-16",
    "INT-FSIM-17", "INT-FSIM-18",
    "INT-ASUP-01", "INT-ASUP-02", "INT-FSQL-01", "INT-FSQL-02",
    "INT-FT-01", "INT-FT-02", "INT-CUDA-01", "INT-FNP-01", "INT-FNP-02",
    "INT-FSYM-01", "INT-FSYM-02", "INT-FLN-01", "INT-FLN-02", "INT-FMCP-01",
    "INT-FTUI-01", "INT-F3D-01", "INT-FDGR-01", "INT-FJAX-01", "INT-FTX-01",
]
lines = ['schema = "frob.gates/1"', 'retired_ids = ["INT-FSIM-12"]', ""]
for gid in all_ids:
    st = "fail" if gid == "INT-CUDA-01" else "pass"
    lines += [
        "[[gate]]",
        f'id = "{gid}"',
        'milestone = "M0"',
        "[[gate.part]]",
        'milestone = "M0"',
        f'status = "{st}"',
        "",
    ]
pathlib.Path(sys.argv[1]).write_text("\n".join(lines), encoding="utf-8")
PY
}

# Helper: build a 3-commit synthetic M7 git repo with a sibling pin move inside `[freeze]`.
build_m7_freeze_scratch() {
  local repo="$1"
  mkdir -p "${repo}/registries" "${repo}/crates/frob-core/src"
  cp "${E2E_REPO_ROOT}/registries/milestones.toml" "${repo}/registries/milestones.toml"
  cp "${E2E_REPO_ROOT}/registries/gates.toml" "${repo}/registries/gates.toml"
  git_synth "${repo}" init -q -b main

  local frozen_receipt="ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff"
  local pin_a="aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
  local pin_b="bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"

  cat > "${repo}/franken-stack.lock" <<EOF
toolchain = "nightly-2026-08-31"

[freeze]
campaign = "tenfold-m7"
receipt = "${frozen_receipt}"
opened = ""
closed = ""
reason = "M7 ten-fold tournament freeze"

[[foundation]]
id = "FD-FSIM"
name = "frankensim"
git_rev = "${pin_a}"
admission_gate = "INT-FSIM-01"
fallback = "KILL-FSIM"
required_at = ["M1"]
optional_at = []
firewall_cells = { M7 = "frozen pin" }
EOF
  git_synth "${repo}" add .
  GIT_AUTHOR_DATE="2027-06-01T00:00:00Z" GIT_COMMITTER_DATE="2027-06-01T00:00:00Z" \
    git_synth "${repo}" commit -q -m "freeze opened"
  local c_open
  c_open="$(git_synth "${repo}" rev-parse HEAD)"

  # Mid commit moves FD-FSIM pin inside the freeze window.
  python3 -B - "${repo}/franken-stack.lock" "${c_open}" "${pin_a}" "${pin_b}" <<'PY'
import pathlib, sys
p = pathlib.Path(sys.argv[1])
txt = p.read_text(encoding="utf-8")
txt = txt.replace('opened = ""', f'opened = "{sys.argv[2]}"', 1)
txt = txt.replace(sys.argv[3], sys.argv[4], 1)
p.write_text(txt, encoding="utf-8")
PY
  git_synth "${repo}" add franken-stack.lock
  GIT_AUTHOR_DATE="2027-06-02T00:00:00Z" GIT_COMMITTER_DATE="2027-06-02T00:00:00Z" \
    git_synth "${repo}" commit -q -m "pin moved during freeze"
  local c_mid
  c_mid="$(git_synth "${repo}" rev-parse HEAD)"

  # Close commit sets `[freeze].closed`.
  python3 -B - "${repo}/franken-stack.lock" "${c_mid}" <<'PY'
import pathlib, sys
p = pathlib.Path(sys.argv[1])
txt = p.read_text(encoding="utf-8")
txt = txt.replace('closed = ""', f'closed = "{sys.argv[2]}"', 1)
p.write_text(txt, encoding="utf-8")
PY
  git_synth "${repo}" add franken-stack.lock
  GIT_AUTHOR_DATE="2027-06-03T00:00:00Z" GIT_COMMITTER_DATE="2027-06-03T00:00:00Z" \
    git_synth "${repo}" commit -q -m "freeze closed"
  local c_close
  c_close="$(git_synth "${repo}" rev-parse HEAD)"

  # Point `[freeze].closed` in the working copy at `c_close` (the window end commit).
  python3 -B - "${repo}/franken-stack.lock" "${c_mid}" "${c_close}" <<'PY'
import pathlib, sys
p = pathlib.Path(sys.argv[1])
txt = p.read_text(encoding="utf-8")
txt = txt.replace(f'closed = "{sys.argv[2]}"', f'closed = "{sys.argv[3]}"', 1)
p.write_text(txt, encoding="utf-8")
PY

  cat > "${repo}/campaign_runs.json" <<EOF
[
  {"run_id": "run-01-open", "commit": "${c_open}", "stack_receipt": "sr:${frozen_receipt}"},
  {"run_id": "run-02-mid", "commit": "${c_mid}", "stack_receipt": "sr:${frozen_receipt}"},
  {"run_id": "run-03-close", "commit": "${c_close}", "stack_receipt": "sr:${frozen_receipt}"}
]
EOF
}

# ---------------------------------------------------------------------------
# Planted negative-control lanes (`--verify-plants`): each plant asserts clean
# pass (`passed=true`), which MUST fail when the planted defect is caught.
# ---------------------------------------------------------------------------
if e2e_plant "outside-firewall"; then
  e2e_step "plant_outside-firewall" "Verify cudarc linked by M1 crate fails clean expectation"
  PDIR="${E2E_WORK_DIR}/plant_outside_fw"
  build_outside_firewall_scratch "${PDIR}"
  POUT="${E2E_WORK_DIR}/plant_outside_fw.json"
  _rc=0
  run_exit_review firewall-report M1 --root "${PDIR}" --skip-delegate --skip-missing-route --json >"${POUT}" 2>"${E2E_WORK_DIR}/plant_outside_fw.err" || _rc=$?
  e2e_assert_eq "outside-firewall:exit" "${_rc}" "0"
  exit 0
fi

if e2e_plant "admission-inherited"; then
  e2e_step "plant_admission-inherited" "Verify M0 record for M3 group stats fails clean expectation"
  PBASE="${E2E_WORK_DIR}/plant_inherited"
  build_inherited_scratch "${PBASE}"
  POUT="${E2E_WORK_DIR}/plant_inherited.json"
  _rc=0
  run_exit_review firewall-report M3 --root "${PBASE}/repo" --metadata "${PBASE}/repo/m3_metadata.json" --skip-missing-route --json >"${POUT}" 2>"${E2E_WORK_DIR}/plant_inherited.err" || _rc=$?
  e2e_assert_eq "admission-inherited:exit" "${_rc}" "0"
  exit 0
fi

if e2e_plant "missing-route-m2"; then
  e2e_step "plant_missing-route-m2" "Verify failed INT-CUDA-01 at M2 without variant fails clean expectation"
  PDIR="${E2E_WORK_DIR}/plant_missing_m2"
  build_m2_missing_route_scratch "${PDIR}"
  POUT="${E2E_WORK_DIR}/plant_missing_m2.json"
  _rc=0
  run_exit_review firewall-report M2 --root "${PDIR}" --skip-delegate --json >"${POUT}" 2>"${E2E_WORK_DIR}/plant_missing_m2.err" || _rc=$?
  e2e_assert_eq "missing-route-m2:exit" "${_rc}" "0"
  exit 0
fi

if e2e_plant "pin-moved-during-freeze"; then
  e2e_step "plant_pin-moved-during-freeze" "Verify moved pin in M7 [freeze] window fails clean expectation"
  PDIR="${E2E_WORK_DIR}/plant_freeze_m7"
  build_m7_freeze_scratch "${PDIR}"
  POUT="${E2E_WORK_DIR}/plant_freeze_m7.json"
  _rc=0
  run_exit_review firewall-report M7 --root "${PDIR}" --campaign-runs "${PDIR}/campaign_runs.json" --skip-delegate --skip-missing-route --json >"${POUT}" 2>"${E2E_WORK_DIR}/plant_freeze_m7.err" || _rc=$?
  e2e_assert_eq "pin-moved-during-freeze:exit" "${_rc}" "0"
  exit 0
fi

# ---------------------------------------------------------------------------
# Step 1: Scratch copy -> check-deps, check-stack, and M0 firewall check
# ---------------------------------------------------------------------------
e2e_step "scratch_m0_firewall" "Run check-deps, check-stack (--report firewall), and M0 firewall check on scratch copy"

SCRATCH_M0="${E2E_WORK_DIR}/scratch_m0"
stage_base_scratch "${SCRATCH_M0}"

e2e_cmd --name "xtask_check_deps" -- \
  "${XTASK_CMD[@]}" check-deps --root "${E2E_REPO_ROOT}" --json
e2e_assert_eq "check_deps_exit" "${E2E_LAST_EXIT}" "0" --gate "INT-TOOLCHAIN-01"

e2e_cmd --name "xtask_check_stack_firewall_m0" -- \
  "${XTASK_CMD[@]}" check-stack --root "${SCRATCH_M0}" --report firewall --milestone M0 --json
e2e_assert_eq "check_stack_firewall_m0_exit" "${E2E_LAST_EXIT}" "0" --gate "INT-ASUP-01"

e2e_cmd --name "exit_firewall_m0" -- \
  "${REVIEW_CMD[@]}" firewall-report M0 --root "${SCRATCH_M0}" --skip-delegate --skip-missing-route --json
e2e_assert_eq "m0_firewall_exit" "${E2E_LAST_EXIT}" "0" --gate "INT-TOOLCHAIN-01"
M0_REPORT="${E2E_LAST_STDOUT}"

M0_SUMMARY="$(python3 -B - "${M0_REPORT}" <<'PY'
import json, sys
doc = json.load(open(sys.argv[1], encoding="utf-8"))
print("\t".join([
    doc["schema"],
    doc["milestone"],
    doc["lock_digest"],
    str(len(doc["u_packages"])),
    str(len(doc["u_groups"])),
    str(len(doc["a_foundations"])),
    ",".join(doc["u_packages"]) or "none",
    ",".join(doc["a_foundations"]) or "none",
]))
PY
)"
IFS=$'\t' read -r M0_SCHEMA M0_MS M0_LOCK_DIGEST M0_U_PKGS_N M0_U_GRPS_N M0_A_N M0_U_NAMES M0_A_NAMES <<< "${M0_SUMMARY}"
e2e_assert_eq "m0_schema" "${M0_SCHEMA}" "frob.exit-firewall/1" --gate "INT-TOOLCHAIN-01"
e2e_assert_eq "m0_milestone" "${M0_MS}" "M0"
e2e_assert_num "m0_allowed_foundations" "${M0_A_N}" ">=" "8" --gate "INT-ASUP-01"
e2e_metric "u_packages_count" "${M0_U_PKGS_N}" "packages" --observe
e2e_metric "u_groups_count" "${M0_U_GRPS_N}" "groups" --observe
e2e_metric "a_foundations_count" "${M0_A_N}" "foundations" ">=" "8" --gate "INT-ASUP-01"

# ---------------------------------------------------------------------------
# Step 2: Plant path dependency on unadmitted sibling `cudarc` in M1 crate
# ---------------------------------------------------------------------------
e2e_step "nc_outside_firewall" "Plant cudarc in M1 crate and assert foundation-outside-firewall names package & manifest"

SCRATCH_M1="${E2E_WORK_DIR}/scratch_outside_fw"
build_outside_firewall_scratch "${SCRATCH_M1}"
e2e_expect_caught "outside-firewall" --gate "INT-TOOLCHAIN-01" -- \
  "${REVIEW_CMD[@]}" firewall-report M1 --root "${SCRATCH_M1}" --skip-delegate --skip-missing-route --json
e2e_assert_eq "outside_firewall_rc" "${E2E_LAST_EXIT}" "3" --gate "INT-TOOLCHAIN-01"
M1_REPORT="${E2E_LAST_STDOUT}"

M1_CHECK="$(python3 -B - "${M1_REPORT}" <<'PY'
import json, sys
doc = json.load(open(sys.argv[1], encoding="utf-8"))
hits = [f for f in doc["findings"] if f["kind"] == "foundation-outside-firewall"]
assert hits, f"no foundation-outside-firewall finding: {doc['findings']}"
h = hits[0]
print("\t".join([h["kind"], h.get("package") or "", h.get("pulling_crate") or "", h.get("manifest_path") or ""]))
PY
)"
IFS=$'\t' read -r F1_KIND F1_PKG F1_PULLER F1_MANIFEST <<< "${M1_CHECK}"
e2e_assert_eq "outside_firewall_kind" "${F1_KIND}" "foundation-outside-firewall"
e2e_assert_eq "outside_firewall_package" "${F1_PKG}" "cudarc"
e2e_assert_eq "outside_firewall_pulling_crate" "${F1_PULLER}" "frob-sim"
e2e_assert_eq "outside_firewall_manifest" "${F1_MANIFEST}" "crates/frob-sim/Cargo.toml"

# ---------------------------------------------------------------------------
# Step 3: Plant M0-pinned record for M3 group `stats` -> `admission-inherited`
# ---------------------------------------------------------------------------
e2e_step "nc_admission_inherited" "Plant M0 record for new M3 group stats and assert admission-inherited"

INHERITED_BASE="${E2E_WORK_DIR}/scratch_inherited"
build_inherited_scratch "${INHERITED_BASE}"
e2e_expect_caught "admission-inherited" --gate "INT-ASUP-01" -- \
  "${REVIEW_CMD[@]}" firewall-report M3 --root "${INHERITED_BASE}/repo" --metadata "${INHERITED_BASE}/repo/m3_metadata.json" --skip-missing-route --json
e2e_assert_eq "admission_inherited_rc" "${E2E_LAST_EXIT}" "3" --gate "INT-ASUP-01"
M3_REPORT="${E2E_LAST_STDOUT}"

M3_CHECK="$(python3 -B - "${M3_REPORT}" <<'PY'
import json, sys
doc = json.load(open(sys.argv[1], encoding="utf-8"))
hits = [f for f in doc["findings"] if f["kind"] == "admission-inherited"]
assert hits, f"no admission-inherited finding: {doc['findings']}"
print("\t".join([hits[0]["kind"], hits[0]["subject"]]))
PY
)"
IFS=$'\t' read -r F2_KIND F2_SUBJ <<< "${M3_CHECK}"
e2e_assert_eq "admission_inherited_kind" "${F2_KIND}" "admission-inherited"
e2e_assert_eq "admission_inherited_subject" "${F2_SUBJ}" "FD-FSIM:stats"

# ---------------------------------------------------------------------------
# Step 4: Mark INT-CUDA-01 fail at M2 without variant -> blocks; add variant -> clears
# ---------------------------------------------------------------------------
e2e_step "nc_missing_route_m2" "Fail INT-CUDA-01 at M2 -> missing-foundation-without-route, then add m2-no-gpu variant -> clears"

SCRATCH_M2="${E2E_WORK_DIR}/scratch_m2_missing"
build_m2_missing_route_scratch "${SCRATCH_M2}"
e2e_expect_caught "missing-route-m2" --gate "INT-TOOLCHAIN-01" -- \
  "${REVIEW_CMD[@]}" firewall-report M2 --root "${SCRATCH_M2}" --skip-delegate --json
e2e_assert_eq "missing_route_m2_blocked_rc" "${E2E_LAST_EXIT}" "3" --gate "INT-TOOLCHAIN-01"
M2_BLOCK_REPORT="${E2E_LAST_STDOUT}"

M2_BLOCK_CHECK="$(python3 -B - "${M2_BLOCK_REPORT}" <<'PY'
import json, sys
doc = json.load(open(sys.argv[1], encoding="utf-8"))
hits = [f for f in doc["findings"] if f["kind"] == "missing-foundation-without-route" and f["subject"] == "FD-CUDA"]
assert hits, f"no missing-foundation-without-route for FD-CUDA: {doc['findings']}"
print("\t".join([hits[0]["kind"], hits[0]["subject"]]))
PY
)"
IFS=$'\t' read -r F3_KIND F3_SUBJ <<< "${M2_BLOCK_CHECK}"
e2e_assert_eq "missing_route_kind" "${F3_KIND}" "missing-foundation-without-route"
e2e_assert_eq "missing_route_subject" "${F3_SUBJ}" "FD-CUDA"

# Add the M2 no-GPU variant record and re-run -> block must clear!
mkdir -p "${SCRATCH_M2}/registries/variants"
cat > "${SCRATCH_M2}/registries/variants/m2-no-gpu.toml" <<'EOF'
schema = "frob.exit-variant/1"
id = "m2-no-gpu"
name = "M2 no-GPU variant"
milestone = "M2"
adr = "docs/adr/ADR-OPEN-SPARK-1-NO-GPU.md"

[[gate]]
id = "GATE-SPARK-03"
reason = "CUDA throughput rows: no admitted, ratified device"
EOF
e2e_cmd --name "firewall_nc_missing_route_cleared" -- \
  "${REVIEW_CMD[@]}" firewall-report M2 --root "${SCRATCH_M2}" --skip-delegate --json
e2e_assert_eq "missing_route_m2_cleared_rc" "${E2E_LAST_EXIT}" "0" --gate "INT-TOOLCHAIN-01"

# ---------------------------------------------------------------------------
# Step 5: Plant sibling pin change inside synthetic M7 `[freeze]` window
# ---------------------------------------------------------------------------
e2e_step "nc_pin_moved_during_freeze" "Plant sibling pin move in synthetic M7 [freeze] window and assert voided runs"

SCRATCH_M7="${E2E_WORK_DIR}/scratch_m7_freeze"
build_m7_freeze_scratch "${SCRATCH_M7}"
e2e_expect_caught "pin-moved-during-freeze" --gate "INT-ASUP-01" -- \
  "${REVIEW_CMD[@]}" firewall-report M7 --root "${SCRATCH_M7}" --campaign-runs "${SCRATCH_M7}/campaign_runs.json" --skip-delegate --skip-missing-route --json
e2e_assert_eq "freeze_moved_rc" "${E2E_LAST_EXIT}" "3" --gate "INT-ASUP-01"
M7_REPORT="${E2E_LAST_STDOUT}"

M7_CHECK="$(python3 -B - "${M7_REPORT}" <<'PY'
import json, sys
doc = json.load(open(sys.argv[1], encoding="utf-8"))
hits = [f for f in doc["findings"] if f["kind"] == "pin-moved-during-freeze"]
assert hits, f"no pin-moved-during-freeze finding: {doc['findings']}"
voided = sorted(hits[0].get("voided_runs") or [])
print("\t".join([hits[0]["kind"], ",".join(voided), str(len(voided))]))
PY
)"
IFS=$'\t' read -r F4_KIND F4_VOIDED F4_VOIDED_N <<< "${M7_CHECK}"
e2e_assert_eq "freeze_kind" "${F4_KIND}" "pin-moved-during-freeze"
e2e_assert_eq "freeze_voided_runs" "${F4_VOIDED}" "run-01-open,run-02-mid,run-03-close"
e2e_assert_eq "freeze_voided_count" "${F4_VOIDED_N}" "3"

# ---------------------------------------------------------------------------
# Step 6: Evidence summary block
# ---------------------------------------------------------------------------
e2e_step "evidence_summary" "Emit structured N40-07 known-answer/Tested/G0:host/D0/seed=0 evidence artifact"

EVIDENCE_JSON="${E2E_ARTIFACTS_DIR}/dependency_firewall_evidence.json"
python3 -B - "${EVIDENCE_JSON}" "${M0_LOCK_DIGEST}" "${M0_U_NAMES}" "${M0_A_NAMES}" "${F1_PKG}" "${F1_MANIFEST}" "${F4_VOIDED}" <<'PY'
import json, pathlib, sys
out, digest, u_names, a_names, first_pkg, first_manifest, voided = sys.argv[1:8]
doc = {
    "schema": "frob.e2e.evidence/1",
    "bead": "N40-07",
    "gates": ["INT-TOOLCHAIN-01", "INT-ASUP-01"],
    "evidence": {
        "claim": "known-answer",
        "class": "Tested",
        "tier": "G0:host",
        "determinism": "D0",
        "seed": 0,
    },
    "lock_digest": digest,
    "u_packages": [] if u_names == "none" else u_names.split(","),
    "a_foundations": [] if a_names == "none" else a_names.split(","),
    "findings_verified": [
        "foundation-outside-firewall",
        "admission-inherited",
        "missing-foundation-without-route",
        "pin-moved-during-freeze",
    ],
    "first_offending_package": first_pkg,
    "first_offending_manifest": first_manifest,
    "voided_runs": voided.split(","),
}
pathlib.Path(out).write_text(json.dumps(doc, indent=2, sort_keys=True) + "\n", encoding="utf-8")
PY
e2e_assert_file "evidence_artifact_written" "${EVIDENCE_JSON}" --gate "INT-TOOLCHAIN-01"
e2e_metric "negative_controls_caught" "4" "controls" ">=" "4" --gate "INT-ASUP-01"
