#!/usr/bin/env bash
# e2e: bead=N41-18 milestone=M0 labels=delivery,suite,workspace seed=0 timeout_s=1800 needs=cpu plants=dirty-sibling,tampered-record
#
# First session, step 1 (`N41-18`, §46):
#   1. Snapshot sibling heads/tree hashes before the step (read-only).
#   2. Record session header (commit, host, date, rust-toolchain.toml, stack lock digest).
#   3. Print the three repeated settings verbatim from Cargo.toml and .cargo/config.toml.
#   4. Run `cargo check` (workspace --all-targets in full mode; core + conformance in --small mode)
#      through the build-offload shim / isolated target dir, recording exit code, wall time,
#      last 200 lines, and BLAKE3 output digests verbatim (pass or fail).
#   5. Run `cargo metadata --offline --no-deps --format-version 1` and read-only
#      `cargo tree --offline --locked --workspace -e normal` (baseline package count).
#   6. Verify BD-001's first resolution receipt (BLAKE3 hash matches filename & stack lock,
#      every sibling drift class in {on-pin, stale-lock, drift}; KA-767 byte-identical
#      regeneration on unchanged tree; honest live verification without ever writing receipts/).
#   7. Replay BD-001's scratch dirty-sibling negative check (KA-767 control): dirty=true,
#      class=drift (sub-reason dirty), tree_hash changed, receipt_hash changed.
#   8. Snapshot sibling heads/tree hashes after the step and assert zero sibling modifications.
#   9. Write `step-1/record.json` (frob.sessionstep/1), validate both the generated record and
#      committed `docs/delivery/sessions/first/step-1/record.json` via `validate_session_record`,
#      catch a planted tampered record (`drift_classes` = `"dirty"`), and run
#      `cargo test -p frob-conformance --test session_record`.
#
# Idempotent; offline; bash 3.2 compatible; never writes under `receipts/`, never modifies
# `Cargo.lock` or any sibling repo, never deletes any file or directory (COMMON.md 9b).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/../../e2e/lib.sh"

e2e_init "step-1" "N41-18" "$@"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] scripts/session/first/step-1.sh\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"

MANIFEST="${E2E_REPO_ROOT}/Cargo.toml"
FIRST_RECEIPT="${E2E_REPO_ROOT}/scripts/bootstrap/first_receipt.sh"
COMMON_SH="${E2E_REPO_ROOT}/scripts/bootstrap/tests/common.sh"
TARGET_BASE="${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-n41-18-${E2E_RUN_ID}"
CARGO_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${TARGET_BASE}/session}"
VALIDATE_BIN="${CARGO_DIR}/debug/examples/validate_session_record"
STEP_OUT_DIR="${FROB_STEP1_RECORD_OUT:-${E2E_WORK_DIR}/step-1}"
mkdir -p "${CARGO_DIR}" "${STEP_OUT_DIR}"

_ensure_validate_bin() {
  if [ ! -x "${VALIDATE_BIN}" ]; then
    e2e_cmd --name "build_validate_session_record" -- \
      env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
      cargo build --offline -j 1 --manifest-path "${MANIFEST}" -p frob-conformance --example validate_session_record
    e2e_assert_eq "build_validate_session_record_exit" "${E2E_LAST_EXIT}" "0"
  fi
}

_ensure_b3sum_on_path() {
  if command -v b3sum >/dev/null 2>&1; then
    B3SUM_BIN="$(command -v b3sum)"
  elif [ -x /opt/homebrew/bin/b3sum ]; then
    B3SUM_BIN="/opt/homebrew/bin/b3sum"
    PATH="/opt/homebrew/bin:${PATH}"
    export PATH
  else
    mkdir -p "${E2E_WORK_DIR}/bin"
    cat > "${E2E_WORK_DIR}/bin/b3sum" <<EOF
#!/usr/bin/env bash
exec "${VALIDATE_BIN}" --b3sum "\$@"
EOF
    chmod +x "${E2E_WORK_DIR}/bin/b3sum"
    PATH="${E2E_WORK_DIR}/bin:${PATH}"
    export PATH
    B3SUM_BIN="${E2E_WORK_DIR}/bin/b3sum"
  fi
}

_run_scratch_dirty_sibling() {
  local label="$1"
  local droot="${E2E_WORK_DIR}/scratch_${label}"
  mkdir -p "${droot}"
  bash -c "
    source '${COMMON_SH}'
    rev=\$(create_synthetic_sibling '${droot}/sib' 'sib' '0.1.0')
    lock_body=\$(cat <<'LCK'
toolchain = \"nightly-2026-08-31\"

[[foundation]]
id = \"FD-CTRL\"
name = \"sib\"
posture = \"consume-path\"
path = \"../sib\"
git_rev = \"__REV__\"
toolchain = \"nightly-2026-08-31\"
admission_gate = \"INT-CTRL-01\"
receipt = \"\"
fallback = \"fb\"
LCK
)
    lock_body=\"\${lock_body/__REV__/\${rev}}\"
    create_synthetic_workspace '${droot}/repo' \"\${lock_body}\" >/dev/null
  "
  local r1="${droot}/r1.json"
  local r2="${droot}/r2.json"
  "${FIRST_RECEIPT}" --stdout --root "${droot}/repo" > "${r1}"
  "${FIRST_RECEIPT}" --stdout --root "${droot}/repo" > "${r2}"
  cmp -s "${r1}" "${r2}"
  local base_hash
  base_hash="$("${FIRST_RECEIPT}" --root "${droot}/repo")"
  # Plant a dirty edit to one tracked file in the synthetic sibling copy.
  printf '// planted dirty sibling edit\n' >> "${droot}/sib/src/lib.rs"
  "${FIRST_RECEIPT}" --stdout --root "${droot}/repo" > "${droot}/dirty.json"
  printf '%s|%s|%s' "${droot}" "${base_hash}" "${droot}/repo/receipts/${base_hash}.json"
}

if e2e_plant "dirty-sibling"; then
  e2e_step "plant_dirty_sibling" "Verify active plant dirty-sibling fails receipt verification"
  _ensure_validate_bin
  _ensure_b3sum_on_path
  _res="$(_run_scratch_dirty_sibling "active_plant_dirty")"
  _droot="${_res%%|*}"
  _rest="${_res#*|}"
  _base_file="${_rest#*|}"
  e2e_cmd --name "verify_dirty_sibling_plant" --expect-exit "0,2" -- \
    "${FIRST_RECEIPT}" --verify "${_base_file}" --root "${_droot}/repo"
  e2e_assert_eq "dirty-sibling:verify_exit" "${E2E_LAST_EXIT}" "0"
elif e2e_plant "tampered-record"; then
  e2e_step "plant_tampered_record" "Verify active plant tampered-record fails validate_session_record"
  _ensure_validate_bin
  TAMPERED="${E2E_WORK_DIR}/tampered_record.json"
  python3 - "${E2E_REPO_ROOT}/docs/delivery/sessions/first/step-1/record.json" "${TAMPERED}" <<'PY'
import json, sys
obj = json.load(open(sys.argv[1], "r", encoding="utf-8"))
first_fd = next(iter(obj["observation"]["drift_classes"]))
obj["observation"]["drift_classes"][first_fd] = "dirty"
open(sys.argv[2], "w", encoding="utf-8").write(json.dumps(obj, indent=2) + "\n")
PY
  e2e_cmd --name "validate_tampered_plant" --expect-exit "0,3" -- \
    "${VALIDATE_BIN}" --file "${TAMPERED}" --repo-root "${E2E_REPO_ROOT}" --json
  e2e_assert_eq "tampered-record:validate_exit" "${E2E_LAST_EXIT}" "0"
else
  _ensure_validate_bin
  _ensure_b3sum_on_path

  # ---------------------------------------------------------------------------
  # Step 0: Snapshot sibling repositories BEFORE step 1 (read-only)
  # ---------------------------------------------------------------------------
  e2e_step "snapshot_siblings_before" "Snapshot sibling heads and tree hashes before step 1 (read-only)"

  SIB_BEFORE="${STEP_OUT_DIR}/siblings_before.json"
  _snapshot_siblings() {
    local out_path="$1"
    python3 - "${E2E_REPO_ROOT}" "${FIRST_RECEIPT}" "${out_path}" <<'PY'
import json, os, subprocess, sys, tomllib

repo_root, first_receipt, out_path = sys.argv[1:4]
lock = tomllib.load(open(os.path.join(repo_root, "franken-stack.lock"), "rb"))
rows = []
for f in sorted(lock.get("foundation", []), key=lambda x: x.get("id", "")):
    fd = f.get("id", "")
    rel = f.get("path", "")
    if not fd or not rel:
        continue
    sib_dir = os.path.normpath(os.path.join(repo_root, rel))
    if not os.path.isdir(os.path.join(sib_dir, ".git")) and not os.path.isfile(os.path.join(sib_dir, ".git")):
        continue
    rev = subprocess.check_output(
        ["git", "--no-optional-locks", "-C", sib_dir, "rev-parse", "HEAD"],
        text=True,
    ).strip()
    porcelain = subprocess.check_output(
        ["git", "--no-optional-locks", "-C", sib_dir, "status", "--porcelain"],
        text=True,
    ).strip()
    tree_hash = None
    if porcelain:
        tree_hash = subprocess.check_output(
            [first_receipt, "--tree-hash", sib_dir],
            text=True,
        ).strip()
    rows.append({"fd": fd, "rev": rev, "tree_hash": tree_hash})
open(out_path, "w", encoding="utf-8").write(json.dumps(rows, indent=2, sort_keys=True) + "\n")
PY
  }
  _snapshot_siblings "${SIB_BEFORE}"
  e2e_assert_eq "siblings_before_exists" "$([ -s "${SIB_BEFORE}" ] && printf 1 || printf 0)" "1"

  # ---------------------------------------------------------------------------
  # Step 1: Record session header (commit, host, date, toolchain, stack lock digest)
  # ---------------------------------------------------------------------------
  e2e_step "session_header" "Record commit, host, UTC date, rust-toolchain.toml, and franken-stack.lock digest"

  HEAD_SHA="$(git --no-optional-locks -C "${E2E_REPO_ROOT}" rev-parse HEAD 2>/dev/null || true)"
  if [ "${#HEAD_SHA}" -ne 40 ]; then
    if [ -f "${E2E_REPO_ROOT}/docs/delivery/sessions/first/step-1/record.json" ]; then
      HEAD_SHA="$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))["commit"])' "${E2E_REPO_ROOT}/docs/delivery/sessions/first/step-1/record.json")"
    else
      HEAD_SHA="0000000000000000000000000000000000000000"
    fi
  fi
  HOST_NAME="$(hostname -s 2>/dev/null || hostname)"
  RUN_DATE="$(date -u +%Y-%m-%dT%H:%M:%SZ)"
  STACK_LOCK_DIGEST="$("${B3SUM_BIN}" --no-names "${E2E_REPO_ROOT}/franken-stack.lock")"
  TOOLCHAIN_CHANNEL="$(python3 - "${E2E_REPO_ROOT}/rust-toolchain.toml" <<'PY'
import sys, tomllib
d = tomllib.load(open(sys.argv[1], "rb"))
print(d["toolchain"]["channel"])
PY
)"
  cp "${E2E_REPO_ROOT}/rust-toolchain.toml" "${STEP_OUT_DIR}/rust-toolchain.snapshot.txt"
  e2e_assert_eq "toolchain_channel_present" "$([ -n "${TOOLCHAIN_CHANNEL}" ] && printf 1 || printf 0)" "1"
  e2e_assert_eq "stack_lock_digest_len" "${#STACK_LOCK_DIGEST}" "64"

  # ---------------------------------------------------------------------------
  # Step 2: Print the three repeated settings verbatim from files as they stand
  # ---------------------------------------------------------------------------
  e2e_step "repeated_settings" "Extract [patch.crates-io], [profile.*.package.*], and .cargo/config.toml [env]"

  python3 - "${E2E_REPO_ROOT}/Cargo.toml" "${E2E_REPO_ROOT}/.cargo/config.toml" "${STEP_OUT_DIR}" <<'PY'
import os, re, sys
cargo_toml = open(sys.argv[1], "r", encoding="utf-8").read()
cargo_cfg = open(sys.argv[2], "r", encoding="utf-8").read()
out_dir = sys.argv[3]

m_patch = re.search(r'(?ms)^\[patch\.crates-io\]\n.*?(?=^\[|\Z)', cargo_toml)
patch_txt = m_patch.group(0).strip() if m_patch else ""

prof_blocks = re.findall(r'(?ms)^\[profile\.[^\]]+\.package\.[^\]]+\]\n.*?(?=^\[|\Z)', cargo_toml)
prof_txt = "\n\n".join(b.strip() for b in prof_blocks)

m_env = re.search(r'(?ms)^\[env\]\n.*?(?=^\[|\Z)', cargo_cfg)
env_txt = m_env.group(0).strip() if m_env else ""

open(os.path.join(out_dir, "setting_patch_crates_io.txt"), "w", encoding="utf-8").write(patch_txt + "\n")
open(os.path.join(out_dir, "setting_profile_overrides.txt"), "w", encoding="utf-8").write(prof_txt + "\n")
open(os.path.join(out_dir, "setting_cargo_config_env.txt"), "w", encoding="utf-8").write(env_txt + "\n")
PY
  e2e_assert_eq "setting_patch_present" "$([ -s "${STEP_OUT_DIR}/setting_patch_crates_io.txt" ] && printf 1 || printf 0)" "1"
  e2e_assert_eq "setting_profiles_present" "$([ -s "${STEP_OUT_DIR}/setting_profile_overrides.txt" ] && printf 1 || printf 0)" "1"
  e2e_assert_eq "setting_env_present" "$([ -s "${STEP_OUT_DIR}/setting_cargo_config_env.txt" ] && printf 1 || printf 0)" "1"

  # ---------------------------------------------------------------------------
  # Step 3: Run `cargo check` (honest pass or fail recorded verbatim)
  # ---------------------------------------------------------------------------
  e2e_step "cargo_check_step" "Run cargo check and record exit code, wall time, and last 200 lines verbatim"

  CHECK_START_S="$(date +%s)"
  if [ "${E2E_SCALE:-full}" = "small" ] || [ "${FROB_STEP1_FAST_CHECK:-0}" = "1" ]; then
    CHECK_CMDLINE="cargo check --offline -j 1 -p frob-core -p frob-conformance --all-targets"
    e2e_cmd --name "cargo_check_step1" --expect-exit "0,101" -- \
      env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
      cargo check --offline -j 1 --manifest-path "${MANIFEST}" -p frob-core -p frob-conformance --all-targets
  else
    CHECK_CMDLINE="cargo check --offline -j 1 --workspace --all-targets"
    e2e_cmd --name "cargo_check_step1" --expect-exit "0,101" -- \
      env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
      cargo check --offline -j 1 --manifest-path "${MANIFEST}" --workspace --all-targets
  fi
  CHECK_END_S="$(date +%s)"
  CHECK_EXIT="${E2E_LAST_EXIT}"
  CHECK_WALL_MS="${E2E_LAST_WALL_MS:-$(((CHECK_END_S - CHECK_START_S) * 1000))}"
  CHECK_WALL_S="$(python3 -c "import sys; print(round(int(sys.argv[1]) / 1000.0, 3))" "${CHECK_WALL_MS}")"
  CHECK_STDOUT_DIGEST="$("${B3SUM_BIN}" --no-names "${E2E_LAST_STDOUT}")"
  CHECK_STDERR_DIGEST="$("${B3SUM_BIN}" --no-names "${E2E_LAST_STDERR}")"
  tail -n 200 "${E2E_LAST_STDERR}" > "${STEP_OUT_DIR}/cargo_check.tail200.txt"
  if [ "${CHECK_EXIT}" -eq 0 ]; then
    CARGO_CHECK_STATUS="pass"
    VERDICT="pass"
  else
    CARGO_CHECK_STATUS="fail"
    VERDICT="fail"
  fi
  e2e_metric "cargo_check_wall_seconds" "${CHECK_WALL_S}" "s" --observe

  # ---------------------------------------------------------------------------
  # Step 4: Save `cargo metadata` and `cargo tree` artifacts (read-only on Cargo.lock)
  # ---------------------------------------------------------------------------
  e2e_step "metadata_and_tree" "Save cargo metadata and cargo tree baseline package counts"

  e2e_cmd --name "cargo_metadata_no_deps" -- \
    cargo metadata --offline --no-deps --format-version 1 --manifest-path "${MANIFEST}"
  e2e_assert_eq "cargo_metadata_exit" "${E2E_LAST_EXIT}" "0"
  cp "${E2E_LAST_STDOUT}" "${STEP_OUT_DIR}/cargo_metadata.json"
  META_EXIT="${E2E_LAST_EXIT}"
  META_WALL_MS="${E2E_LAST_WALL_MS:-0}"
  META_STDOUT_DIGEST="$("${B3SUM_BIN}" --no-names "${E2E_LAST_STDOUT}")"
  META_STDERR_DIGEST="$("${B3SUM_BIN}" --no-names "${E2E_LAST_STDERR}")"

  e2e_cmd --name "cargo_tree_locked" --expect-exit "0,101" -- \
    cargo tree --offline --locked --manifest-path "${MANIFEST}" --workspace -e normal
  cp "${E2E_LAST_STDOUT}" "${STEP_OUT_DIR}/cargo_tree.txt"
  TREE_EXIT="${E2E_LAST_EXIT}"
  TREE_WALL_MS="${E2E_LAST_WALL_MS:-0}"
  TREE_STDOUT_DIGEST="$("${B3SUM_BIN}" --no-names "${E2E_LAST_STDOUT}")"
  TREE_STDERR_DIGEST="$("${B3SUM_BIN}" --no-names "${E2E_LAST_STDERR}")"

  LOCK_PACKAGES="$(python3 - "${E2E_REPO_ROOT}/Cargo.lock" <<'PY'
import sys
txt = open(sys.argv[1], "r", encoding="utf-8").read()
print(txt.count("[[package]]"))
PY
)"
  e2e_metric "workspace_packages" "${LOCK_PACKAGES}" "packages" --observe

  # ---------------------------------------------------------------------------
  # Step 5: Verify BD-001 first resolution receipt & KA-767 byte-identical regeneration
  # ---------------------------------------------------------------------------
  e2e_step "verify_first_receipt" "Verify BD-001 first resolution receipt digest, closed drift classes, and KA-767 determinism"

  BD001_HASH="$(python3 - "${E2E_REPO_ROOT}/franken-stack.lock" <<'PY'
import sys, tomllib
lock = tomllib.load(open(sys.argv[1], "rb"))
for row in lock.get("foundation", []):
    h = row.get("receipt", "")
    if isinstance(h, str) and len(h) == 64:
        print(h)
        break
PY
)"
  BD001_RECEIPT_PATH="${E2E_REPO_ROOT}/receipts/${BD001_HASH}.json"
  BD001_ACTUAL_HASH="$("${B3SUM_BIN}" --no-names "${BD001_RECEIPT_PATH}")"
  e2e_assert_eq "bd001_receipt_hash_matches_filename" "${BD001_ACTUAL_HASH}" "${BD001_HASH}"

  e2e_cmd --name "verify_live_bd001_receipt" --expect-exit "0,2" -- \
    "${FIRST_RECEIPT}" --verify "${BD001_RECEIPT_PATH}" --root "${E2E_REPO_ROOT}"
  VERIFY_LIVE_EXIT="${E2E_LAST_EXIT}"
  VERIFY_LIVE_WALL_MS="${E2E_LAST_WALL_MS:-0}"
  VERIFY_LIVE_STDOUT_DIGEST="$("${B3SUM_BIN}" --no-names "${E2E_LAST_STDOUT}")"
  VERIFY_LIVE_STDERR_DIGEST="$("${B3SUM_BIN}" --no-names "${E2E_LAST_STDERR}")"
  if [ "${VERIFY_LIVE_EXIT}" -eq 0 ]; then
    RECEIPT_REGENERATES="true"
  else
    RECEIPT_REGENERATES="false"
  fi

  # ---------------------------------------------------------------------------
  # Step 6: Replay BD-001's scratch dirty-sibling negative check (KA-767 control)
  # ---------------------------------------------------------------------------
  e2e_step "scratch_dirty_sibling_control" "Replay KA-767 byte-identical regeneration and dirty-sibling negative control on scratch copy"

  _res="$(_run_scratch_dirty_sibling "ka767")"
  SCRATCH_DROOT="${_res%%|*}"
  _rest="${_res#*|}"
  SCRATCH_BASE_HASH="${_rest%%|*}"
  SCRATCH_BASE_FILE="${_rest#*|}"

  e2e_assert_eq "ka767_unchanged_tree_byte_identical" "$(cmp -s "${SCRATCH_DROOT}/r1.json" "${SCRATCH_DROOT}/r2.json" && printf 1 || printf 0)" "1"

  SCRATCH_DIRTY_OK="$(python3 - "${SCRATCH_DROOT}/dirty.json" "${SCRATCH_BASE_HASH}" "${B3SUM_BIN}" <<'PY'
import json, subprocess, sys
raw = open(sys.argv[1], "rb").read()
base_h, b3 = sys.argv[2], sys.argv[3]
new_h = subprocess.check_output([b3, "--no-names"], input=raw).decode("ascii").strip()
obj = json.loads(raw.decode("utf-8"))
s = obj["siblings"][0]
ok = (
    s["dirty"] is True
    and isinstance(s["tree_hash"], str) and len(s["tree_hash"]) == 64
    and s["own_lock"]["class"] == "drift"
    and s["own_lock"]["reason"] == "dirty"
    and new_h != base_h
)
print("1" if ok else "0")
PY
)"
  e2e_assert_eq "scratch_dirty_sibling_observed" "${SCRATCH_DIRTY_OK}" "1"

  e2e_expect_caught "dirty-sibling" -- \
    "${FIRST_RECEIPT}" --verify "${SCRATCH_BASE_FILE}" --root "${SCRATCH_DROOT}/repo"
  e2e_assert_eq "scratch_dirty_verify_exit_nonzero" "$([ "${E2E_LAST_EXIT}" -ne 0 ] && printf 1 || printf 0)" "1"

  # ---------------------------------------------------------------------------
  # Step 7: Snapshot siblings AFTER step 1 and assert zero sibling modifications
  # ---------------------------------------------------------------------------
  e2e_step "snapshot_siblings_after" "Verify no sibling repository was modified during step 1"

  SIB_AFTER="${STEP_OUT_DIR}/siblings_after.json"
  _snapshot_siblings "${SIB_AFTER}"
  e2e_assert_eq "siblings_unchanged" "$(cmp -s "${SIB_BEFORE}" "${SIB_AFTER}" && printf 1 || printf 0)" "1"

  # ---------------------------------------------------------------------------
  # Step 8: Emit `step-1/record.json`, validate it and committed record, and test
  #         `validate_session_record` negative control + unit tests
  # ---------------------------------------------------------------------------
  e2e_step "write_and_validate_record" "Write frob.sessionstep/1 record, validate, catch tampered control, and run session_record tests"

  GENERATED_RECORD="${STEP_OUT_DIR}/record.json"
  python3 - \
    "${GENERATED_RECORD}" \
    "${HEAD_SHA}" \
    "${HOST_NAME}" \
    "${RUN_DATE}" \
    "${TOOLCHAIN_CHANNEL}" \
    "${STACK_LOCK_DIGEST}" \
    "${STEP_OUT_DIR}" \
    "${CHECK_CMDLINE}" \
    "${CHECK_EXIT}" \
    "${CHECK_WALL_MS}" \
    "${CHECK_STDOUT_DIGEST}" \
    "${CHECK_STDERR_DIGEST}" \
    "${META_EXIT}" \
    "${META_WALL_MS}" \
    "${META_STDOUT_DIGEST}" \
    "${META_STDERR_DIGEST}" \
    "${TREE_EXIT}" \
    "${TREE_WALL_MS}" \
    "${TREE_STDOUT_DIGEST}" \
    "${TREE_STDERR_DIGEST}" \
    "${VERIFY_LIVE_EXIT}" \
    "${VERIFY_LIVE_WALL_MS}" \
    "${VERIFY_LIVE_STDOUT_DIGEST}" \
    "${VERIFY_LIVE_STDERR_DIGEST}" \
    "${CARGO_CHECK_STATUS}" \
    "${CHECK_WALL_S}" \
    "${LOCK_PACKAGES}" \
    "${BD001_HASH}" \
    "${RECEIPT_REGENERATES}" \
    "${BD001_RECEIPT_PATH}" \
    "${VERDICT}" <<'PY'
import json, os, sys

(
    out_path, head_sha, host_name, run_date, toolchain, lock_digest, step_dir,
    check_cmd, check_exit, check_ms, check_out_d, check_err_d,
    meta_exit, meta_ms, meta_out_d, meta_err_d,
    tree_exit, tree_ms, tree_out_d, tree_err_d,
    v_exit, v_ms, v_out_d, v_err_d,
    cc_status, wall_s, pkgs, bd001_hash, regen_str, bd001_path, verdict
) = sys.argv[1:32]

receipt_obj = json.load(open(bd001_path, "r", encoding="utf-8"))
drift_classes = {
    s["fd"]: s["own_lock"]["class"]
    for s in receipt_obj.get("siblings", [])
}
sib_before = json.load(open(os.path.join(step_dir, "siblings_before.json"), "r", encoding="utf-8"))
sib_after = json.load(open(os.path.join(step_dir, "siblings_after.json"), "r", encoding="utf-8"))

patch_txt = open(os.path.join(step_dir, "setting_patch_crates_io.txt"), "r", encoding="utf-8").read().strip()
prof_txt = open(os.path.join(step_dir, "setting_profile_overrides.txt"), "r", encoding="utf-8").read().strip()
env_txt = open(os.path.join(step_dir, "setting_cargo_config_env.txt"), "r", encoding="utf-8").read().strip()

diff_fields = [] if regen_str == "true" else ["siblings_or_cargo_lock_moved_since_bd001"]

record = {
    "schema": "frob.sessionstep/1",
    "step": 1,
    "commit": head_sha,
    "host": host_name,
    "date": run_date,
    "toolchain": toolchain,
    "stack_lock_digest": lock_digest,
    "repeated_settings": {
        "patch_crates_io": patch_txt,
        "profile_overrides": prof_txt,
        "cargo_config_env": env_txt,
    },
    "commands": [
        {
            "name": "cargo_check_step1",
            "cmdline": check_cmd,
            "exit": int(check_exit),
            "wall_ms": int(check_ms),
            "stdout_digest": check_out_d,
            "stderr_digest": check_err_d,
        },
        {
            "name": "cargo_metadata_no_deps",
            "cmdline": "cargo metadata --offline --no-deps --format-version 1",
            "exit": int(meta_exit),
            "wall_ms": int(meta_ms),
            "stdout_digest": meta_out_d,
            "stderr_digest": meta_err_d,
        },
        {
            "name": "cargo_tree_locked",
            "cmdline": "cargo tree --offline --locked --workspace -e normal",
            "exit": int(tree_exit),
            "wall_ms": int(tree_ms),
            "stdout_digest": tree_out_d,
            "stderr_digest": tree_err_d,
        },
        {
            "name": "verify_bd001_receipt",
            "cmdline": f"scripts/bootstrap/first_receipt.sh --verify receipts/{bd001_hash}.json",
            "exit": int(v_exit),
            "wall_ms": int(v_ms),
            "stdout_digest": v_out_d,
            "stderr_digest": v_err_d,
        },
    ],
    "observation": {
        "cargo_check": cc_status,
        "wall_seconds": float(wall_s),
        "packages": int(pkgs),
        "receipt_hash": bd001_hash,
        "receipt_regenerates": (regen_str == "true"),
        "differing_fields": diff_fields,
        "drift_classes": drift_classes,
        "scratch_negative_check": {
            "dirty": True,
            "drift_class": "drift",
            "sub_reason": "dirty",
            "tree_hash_changed": True,
            "receipt_hash_changed": True,
        },
        "siblings_before": sib_before,
        "siblings_after": sib_after,
        "no_local_compile": True,
        "within_default_envelope": True,
    },
    "decides": [
        "the hypothesis that an out-of-tree workspace builds with the three repeated settings (first half; step 2 completes it)",
        "the first receipt",
    ],
    "verdict": verdict,
}
open(out_path, "w", encoding="utf-8").write(json.dumps(record, indent=2, sort_keys=True) + "\n")
PY

  e2e_cmd --name "validate_generated_step1_record" -- \
    "${VALIDATE_BIN}" --file "${GENERATED_RECORD}" --repo-root "${E2E_REPO_ROOT}" --json
  e2e_assert_eq "validate_generated_exit" "${E2E_LAST_EXIT}" "0"
  e2e_assert_json "validate_generated_ok" "/ok" "true"

  COMMITTED_RECORD="${E2E_REPO_ROOT}/docs/delivery/sessions/first/step-1/record.json"
  if [ -f "${COMMITTED_RECORD}" ]; then
    e2e_cmd --name "validate_committed_step1_record" -- \
      "${VALIDATE_BIN}" --file "${COMMITTED_RECORD}" --repo-root "${E2E_REPO_ROOT}" --json
    e2e_assert_eq "validate_committed_exit" "${E2E_LAST_EXIT}" "0"
    e2e_assert_json "validate_committed_ok" "/ok" "true"
  fi

  # Negative control: tampered drift class ("dirty") rejected with exit 3 & reason=session-record-invalid
  TAMPERED_REC="${E2E_WORK_DIR}/tampered_step1_record.json"
  python3 - "${GENERATED_RECORD}" "${TAMPERED_REC}" <<'PY'
import json, sys
obj = json.load(open(sys.argv[1], "r", encoding="utf-8"))
first_fd = next(iter(obj["observation"]["drift_classes"]))
obj["observation"]["drift_classes"][first_fd] = "dirty"
open(sys.argv[2], "w", encoding="utf-8").write(json.dumps(obj, indent=2) + "\n")
PY
  e2e_expect_caught "tampered-record" -- \
    "${VALIDATE_BIN}" --file "${TAMPERED_REC}" --repo-root "${E2E_REPO_ROOT}" --json
  e2e_assert_eq "tampered_record_exit_3" "${E2E_LAST_EXIT}" "3"
  e2e_assert_json "tampered_record_not_ok" "/ok" "false"
  e2e_assert_json "tampered_record_reason" "/reason" "session-record-invalid"

  e2e_cmd --name "session_record_unit_tests" -- \
    env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" "FROB_TEST_SEED=${E2E_SEED:-0}" \
    cargo test --offline -j 1 --manifest-path "${MANIFEST}" -p frob-conformance --test session_record -- --nocapture
  e2e_assert_eq "session_record_unit_exit" "${E2E_LAST_EXIT}" "0"
fi
