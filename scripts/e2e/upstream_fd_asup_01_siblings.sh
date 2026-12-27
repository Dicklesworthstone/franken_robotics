#!/usr/bin/env bash
# e2e: bead=NFp4-01 milestone=M0 labels=m0,suite,upstream,asupersync gates= seed=0 timeout_s=600 needs=cpu plants=frankensim-prechange-disagreement,consumer-manifest-bump,asupersync-tracked-byte-flip
#
# End-to-end verification of NFp4-01 (FD-ASUP-01 sibling half: one published
# asupersync version V = 0.7.0 across asupersync, frankensim, frankentorch,
# and fastmcp_rust).
#
# Sibling AGENTS.md precedence (frankensim Rule 2, asupersync Rule 2):
#   Uses read-only `git archive` exports under `target/upstream-scratch/exports/`
#   instead of `git clone` or `git worktree`, never writes into any sibling
#   checkout (INV-SUITE-04), and never deletes files or directories (COMMON.md 9b).
#
# Steps:
#   1. Re-run `scripts/admission/suite_survey.sh` twice at a fixed UTC timestamp,
#      assert byte-identical determinism, and log record BLAKE3 + sibling requirements.
#   2. Export `asupersync` at V's commit (`d6364ac476b51b5dea9abeb10d7897d96ac8fba3`),
#      assert tag `v0.7.0` points at that commit, assert registry `.crate` SHA-256
#      and canonical tree SHA-256 over all 1,349 packaged tracked files match the
#      exported git tree byte-for-byte, and run Negative Control 3 (1-byte flip).
#   3. In `git archive` exports of `frankensim`, `frankentorch`, and `fastmcp_rust`
#      at their landed commits: run `cargo tree -d --locked --offline` twice each
#      (asserting exit 0, zero duplicate `asupersync` roots, and determinism),
#      assert every consumer's manifests require V (`0.7.0`), run Negative Control 2
#      (`=V+1` manifest bump fails), and verify `frankensim`'s
#      `constellation_asupersync_matches_cargo_lock` check.
#   4. In `git archive` exports of `frankensim` at pre-change commits
#      (`d02ad9c1...` 0.5.0 vs 0.6.2 and `3caefa48...` 0.5.0 vs 0.7.0): run the
#      same constellation-vs-Cargo.lock reader and assert disagreement (NC 1).
#   5. Recompute BLAKE3 of `tests/upstream/FD-ASUP-01/before.tree-d.txt`, verify
#      all three `<repo>@<40-hex>` section headers and zero home-path leaks, and
#      assert equality against the closing record's hash.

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

e2e_init "upstream_fd_asup_01_siblings" "NFp4-01" ${PASS_ARGS[@]+"${PASS_ARGS[@]}"}

V_VERSION="0.7.0"
V_TAG="v0.7.0"
V_COMMIT="d6364ac476b51b5dea9abeb10d7897d96ac8fba3"
V_CRATE_SHA256="dd9be531765145b804069bc42322f736ef5b03e73717f0ff139110126eca7bf2"
V_TREE_SHA256="6149357a6573a44fa370031d31dcfad0544e1007d0d0f1ac810c2288516252e2"
V_PACKAGED_FILES="1349"

FRANKENSIM_SURVEY_PRE_REV="d02ad9c170d5932667d15359cd362d3198ac4806"
FRANKENSIM_PRE_REV="3caefa4814d76be323555e717fb3b1cbd0c45abe"
FRANKENSIM_LANDED_REV="${FROB_NFP4_FSIM_REV:-1d245ed6ecb05041297455565bbb2871fa0f5c52}"

# Immutable sibling commits whose Cargo.toml versions satisfy FrankenSim's locked
# Cargo.lock at FRANKENSIM_LANDED_REV (prevents bit-rot when sibling main advances).
FSIM_STAGE_ASUP_REV="813074de7bbafb27544ae03df15d4f925f05de76"
FSIM_STAGE_FSQL_REV="bfca9bffa83202d5115e9f1ea7e47885953d2d5e"
FSIM_STAGE_FNX_REV="d44946cc88fe76cfac18e0d1a1f48d0dc7a1b127"
FSIM_STAGE_FNP_REV="aadb4b00984c444bb80f932011a463ba447fe553"
FSIM_STAGE_FSCI_REV="fda9a55b3381848738ed2a5e9591355e9bc66273"
FSIM_STAGE_FT_REV="7e8b953b4dc8f99859930b20d1f240e18b19136b"

FRANKENTORCH_PRE_REV="e6752e8ffec95a56c584e202c722d3c617960abc"
FRANKENTORCH_LANDED_REV="6d9adb75a401e409d0d9dbf2534f79908fbd4c35"

FASTMCP_PRE_REV="b560b529d6d323ed1ffee605c2ad1468636131cb"
FASTMCP_LANDED_REV="146b47cc742100048dfb8682eae89cdb63e3b2c3"

BEFORE_TREE_PATH="${E2E_REPO_ROOT}/tests/upstream/FD-ASUP-01/before.tree-d.txt"
BEFORE_TREE_B3="4ebf4feaaf16c93dcd540792b1f99a3605a23ae2916f88213f1df756caf9b731"

PROJECTS_ROOT="$(cd "${E2E_REPO_ROOT}/.." && pwd -P)"
EXPORTS_ROOT="${E2E_REPO_ROOT}/target/upstream-scratch/exports"
TOOLCHAIN="${FROB_NFP4_TOOLCHAIN:-nightly-2026-08-31}"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] upstream_fd_asup_01_siblings.sh (NFp4-01)\n'
  printf '[dry-run] step 1 (suite_survey): run scripts/admission/suite_survey.sh twice, assert determinism\n'
  printf '[dry-run] step 2 (asupersync_v_provenance): verify tag %s -> %s and 1,349-file .crate parity + NC 3\n' "${V_TAG}" "${V_COMMIT}"
  printf '[dry-run] step 3 (consumers_after_alignment): cargo tree -d --locked --offline x2, manifest checks + NC 2, constellation_asupersync_matches_cargo_lock\n'
  printf '[dry-run] step 4 (frankensim_prechange_disagreement): NC 1 at %s (0.5.0 vs 0.6.2) and %s (0.5.0 vs 0.7.0)\n' "${FRANKENSIM_SURVEY_PRE_REV}" "${FRANKENSIM_PRE_REV}"
  printf '[dry-run] step 5 (before_tree_d_digest): verify b3sum(%s) == %s\n' "${BEFORE_TREE_PATH}" "${BEFORE_TREE_B3}"
  exit 77
fi

mkdir -p "${E2E_WORK_DIR}" "${EXPORTS_ROOT}"

find_asupersync_crate() {
  local cargo_home="${CARGO_HOME:-${HOME}/.cargo}"
  local candidate=""
  for candidate in "${cargo_home}"/registry/cache/*/asupersync-"${V_VERSION}".crate; do
    if [ -f "${candidate}" ]; then
      printf '%s\n' "${candidate}"
      return 0
    fi
  done
  return 1
}

copy_tree_fast() {
  local src="$1"
  local dst="$2"
  mkdir -p "${dst}"
  if [ "$(uname -s)" = "Darwin" ]; then
    cp -Rc "${src}/." "${dst}/"
  else
    cp -a "${src}/." "${dst}/"
  fi
}

export_repo_rev() {
  local repo_name="$1"
  local rev="$2"
  local dest="$3"
  shift 3
  local repo_dir="${PROJECTS_ROOT}/${repo_name}"
  local resolved=""
  resolved="$(git -C "${repo_dir}" rev-parse "${rev}^{commit}")"
  local sentinel="${dest}/.exported_rev"
  if [ -f "${sentinel}" ] && [ "$(cat "${sentinel}")" = "${resolved}" ]; then
    return 0
  fi
  mkdir -p "${dest}"
  # bsdtar stops reading at the end marker while git still writes the padding behind it. Read the rest,
  # or git dies of SIGPIPE now and then and pipefail ends the script.
  git -C "${repo_dir}" archive --format=tar "${resolved}" "$@" | { tar -xf - -C "${dest}" && cat > /dev/null; }
  printf '%s\n' "${resolved}" > "${sentinel}"
}

check_asupersync_crate_vs_dir() {
  local crate_file="$1"
  local tree_dir="$2"
  python3 -B - "${crate_file}" "${tree_dir}" "${V_VERSION}" "${V_COMMIT}" <<'PY'
import hashlib, json, pathlib, sys, tarfile

crate_path = pathlib.Path(sys.argv[1])
tree_dir = pathlib.Path(sys.argv[2])
v_ver = sys.argv[3]
v_commit = sys.argv[4]

prefix = f"asupersync-{v_ver}/"
reg_files = {}
vcs_sha1 = ""
with tarfile.open(crate_path, "r:gz") as tf:
    for m in tf.getmembers():
        if not m.isfile():
            continue
        assert m.name.startswith(prefix), f"unexpected member {m.name}"
        rel = m.name[len(prefix):]
        data = tf.extractfile(m).read()
        if rel == ".cargo_vcs_info.json":
            vcs_sha1 = json.loads(data.decode("utf-8"))["git"]["sha1"]
        elif rel == "Cargo.toml.orig":
            reg_files["Cargo.toml"] = data
        elif rel in {"Cargo.toml", "Cargo.lock"}:
            continue
        else:
            reg_files[rel] = data

h_reg = hashlib.sha256()
h_git = hashlib.sha256()
missing = 0
diffs = []
for rel in sorted(reg_files):
    reg_bytes = reg_files[rel]
    h_reg.update(rel.encode("utf-8") + b"\0" + hashlib.sha256(reg_bytes).digest())
    p = tree_dir / rel
    if not p.is_file():
        missing += 1
        continue
    git_bytes = p.read_bytes()
    h_git.update(rel.encode("utf-8") + b"\0" + hashlib.sha256(git_bytes).digest())
    if git_bytes != reg_bytes:
        diffs.append(rel)

crate_sha256 = hashlib.sha256(crate_path.read_bytes()).hexdigest()
print(json.dumps({
    "crate_sha256": crate_sha256,
    "vcs_sha1": vcs_sha1,
    "expected_commit": v_commit,
    "packaged_files": len(reg_files),
    "missing": missing,
    "diff_count": len(diffs),
    "first_diff": diffs[0] if diffs else "",
    "reg_tree_sha256": h_reg.hexdigest(),
    "git_tree_sha256": h_git.hexdigest(),
    "equal": (missing == 0 and len(diffs) == 0 and h_reg.hexdigest() == h_git.hexdigest()),
}))
PY
}

check_constellation_vs_cargo_lock() {
  local constellation_file="$1"
  local cargo_lock_file="$2"
  python3 -B - "${constellation_file}" "${cargo_lock_file}" <<'PY'
import json, pathlib, sys, tomllib

def fnv1a64(b: bytes) -> int:
    h = 0xcbf29ce484222325
    for byte in b:
        h ^= byte
        h = (h * 0x00000100000001b3) & 0xffffffffffffffff
    return h

cl = json.loads(pathlib.Path(sys.argv[1]).read_text(encoding="utf-8"))
rows = cl["libraries"]
ident = "".join(f"{r['lib']}={r['version']}@{r['git_head']}\n" for r in sorted(rows, key=lambda x: x["lib"]))
computed_hash = f"{fnv1a64(ident.encode('utf-8')):016x}"
asup_rows = [r for r in rows if r["lib"] == "asupersync"]
assert len(asup_rows) == 1, f"expected 1 asupersync row in constellation.lock, got {len(asup_rows)}"
asup = asup_rows[0]

lock = tomllib.loads(pathlib.Path(sys.argv[2]).read_text(encoding="utf-8"))
lock_versions = [p["version"] for p in lock.get("package", []) if p.get("name") == "asupersync"]
hash_ok = (cl.get("lock_hash") == computed_hash)
ver_ok = (len(lock_versions) == 1 and lock_versions[0] == asup["version"])
print(json.dumps({
    "recorded_hash": cl.get("lock_hash", ""),
    "computed_hash": computed_hash,
    "hash_ok": hash_ok,
    "constellation_version": asup["version"],
    "constellation_git_head": asup["git_head"],
    "cargo_lock_versions": lock_versions,
    "matches": (hash_ok and ver_ok),
}))
PY
}

check_consumer_manifest_req() {
  local consumer="$1"
  local manifest_or_root="$2"
  local expected_v="$3"
  python3 -B - "${consumer}" "${manifest_or_root}" "${expected_v}" <<'PY'
import json, pathlib, sys, tomllib

consumer = sys.argv[1]
target = pathlib.Path(sys.argv[2])
expected = sys.argv[3]
maj_min = ".".join(expected.split(".")[:2])

def req_ok(req: str, allow_maj_min: bool = False) -> bool:
    allowed = {expected, f"={expected}", f"^{expected}"}
    if allow_maj_min:
        allowed.add(maj_min)
        allowed.add(f"^{maj_min}")
    return req in allowed

errors = []
checked = 0

if consumer == "frankensim":
    ws = tomllib.loads((target / "Cargo.toml").read_text(encoding="utf-8"))
    patch = ws.get("patch", {}).get("crates-io", {}).get("asupersync", {})
    if patch.get("path") != "../asupersync":
        errors.append(f"Cargo.toml [patch.crates-io].asupersync={patch!r}")
    for m in ws["workspace"]["members"]:
        p = target / m / "Cargo.toml"
        if not p.is_file():
            continue
        doc = tomllib.loads(p.read_text(encoding="utf-8"))
        tables = [doc.get("dependencies"), doc.get("dev-dependencies"), doc.get("build-dependencies")]
        for tgt in (doc.get("target") or {}).values():
            if isinstance(tgt, dict):
                tables.extend([tgt.get("dependencies"), tgt.get("dev-dependencies"), tgt.get("build-dependencies")])
        for tbl in tables:
            if isinstance(tbl, dict) and "asupersync" in tbl:
                spec = tbl["asupersync"]
                ver = spec.get("version") if isinstance(spec, dict) else spec
                checked += 1
                if not isinstance(ver, str) or not req_ok(ver):
                    errors.append(f"{m}/Cargo.toml: asupersync={spec!r}")
elif consumer == "frankentorch":
    root_doc = tomllib.loads((target / "Cargo.toml").read_text(encoding="utf-8"))
    spec = root_doc.get("workspace", {}).get("dependencies", {}).get("asupersync")
    ver = spec.get("version") if isinstance(spec, dict) else spec
    checked += 1
    if not isinstance(ver, str) or not req_ok(ver):
        errors.append(f"Cargo.toml: asupersync={spec!r}")
    wasm_toml = target / "web/engine/Cargo.toml"
    if wasm_toml.is_file():
        wdoc = tomllib.loads(wasm_toml.read_text(encoding="utf-8"))
        wspec = wdoc.get("dependencies", {}).get("asupersync")
        if wspec is not None:
            wver = wspec.get("version") if isinstance(wspec, dict) else wspec
            checked += 1
            if not isinstance(wver, str) or not req_ok(wver, allow_maj_min=True):
                errors.append(f"web/engine/Cargo.toml: asupersync={wspec!r}")
elif consumer == "fastmcp_rust":
    manifest = target if target.is_file() else (target / "Cargo.toml")
    doc = tomllib.loads(manifest.read_text(encoding="utf-8"))
    spec = doc.get("workspace", {}).get("dependencies", {}).get("asupersync")
    ver = spec.get("version") if isinstance(spec, dict) else spec
    checked += 1
    if not isinstance(ver, str) or not req_ok(ver):
        errors.append(f"{manifest.name}: asupersync={spec!r}")
else:
    errors.append(f"unknown consumer {consumer}")

print(json.dumps({
    "consumer": consumer,
    "checked": checked,
    "ok": (checked > 0 and len(errors) == 0),
    "errors": errors,
}))
PY
}

# ---------------------------------------------------------------------------
# Planted-defect mode (`--verify-plants`): verify each declared plant triggers
# a real assertion failure.
# ---------------------------------------------------------------------------
if e2e_plant "frankensim-prechange-disagreement"; then
  e2e_step "plant_frankensim-prechange-disagreement" "Verify pre-change 0.5.0 vs 0.6.2 constellation fails clean match assertion"
  PLANT_DIR="${E2E_WORK_DIR}/plant_fsim_pre"
  export_repo_rev "frankensim" "${FRANKENSIM_SURVEY_PRE_REV}" "${PLANT_DIR}" constellation.lock Cargo.lock
  PLANT_JSON="$(check_constellation_vs_cargo_lock "${PLANT_DIR}/constellation.lock" "${PLANT_DIR}/Cargo.lock")"
  PLANT_MATCH="$(python3 -B -c 'import json,sys; print("1" if json.loads(sys.argv[1])["matches"] else "0")' "${PLANT_JSON}")"
  e2e_assert_eq "frankensim-prechange-disagreement:matches" "${PLANT_MATCH}" "1"
  exit 0
fi

if e2e_plant "consumer-manifest-bump"; then
  e2e_step "plant_consumer-manifest-bump" "Verify =V+1 manifest edit fails Step 3 manifest check"
  PLANT_DIR="${E2E_WORK_DIR}/plant_manifest_bump"
  export_repo_rev "fastmcp_rust" "${FASTMCP_LANDED_REV}" "${PLANT_DIR}" Cargo.toml
  python3 -B - "${PLANT_DIR}/Cargo.toml" <<'PY'
import pathlib, sys
p = pathlib.Path(sys.argv[1])
txt = p.read_text(encoding="utf-8")
bumped = txt.replace('"=0.7.0"', '"=0.8.0"', 1)
assert bumped != txt, "expected =0.7.0 in fastmcp_rust Cargo.toml"
p.write_text(bumped, encoding="utf-8")
PY
  PLANT_JSON="$(check_consumer_manifest_req "fastmcp_rust" "${PLANT_DIR}/Cargo.toml" "${V_VERSION}")"
  PLANT_OK="$(python3 -B -c 'import json,sys; print("1" if json.loads(sys.argv[1])["ok"] else "0")' "${PLANT_JSON}")"
  e2e_assert_eq "consumer-manifest-bump:ok" "${PLANT_OK}" "1"
  exit 0
fi

if e2e_plant "asupersync-tracked-byte-flip"; then
  e2e_step "plant_asupersync-tracked-byte-flip" "Verify 1-byte tracked mutation fails Step 2 digest comparison"
  CRATE_PATH="$(find_asupersync_crate)"
  ASUP_EXPORT="${EXPORTS_ROOT}/asupersync@${V_COMMIT}"
  export_repo_rev "asupersync" "${V_COMMIT}" "${ASUP_EXPORT}"
  PLANT_DIR="${E2E_WORK_DIR}/plant_asup_flip"
  copy_tree_fast "${ASUP_EXPORT}" "${PLANT_DIR}"
  python3 -B - "${PLANT_DIR}/src/lib.rs" <<'PY'
import pathlib, sys
p = pathlib.Path(sys.argv[1])
data = bytearray(p.read_bytes())
data[0] ^= 0x01
p.write_bytes(bytes(data))
PY
  PLANT_JSON="$(check_asupersync_crate_vs_dir "${CRATE_PATH}" "${PLANT_DIR}")"
  PLANT_EQ="$(python3 -B -c 'import json,sys; print("1" if json.loads(sys.argv[1])["equal"] else "0")' "${PLANT_JSON}")"
  e2e_assert_eq "asupersync-tracked-byte-flip:equal" "${PLANT_EQ}" "1"
  exit 0
fi

# ---------------------------------------------------------------------------
# Step 1: Re-run suite_survey.sh twice (determinism + log record hash & reqs)
# ---------------------------------------------------------------------------
e2e_step "suite_survey" "Re-run suite_survey.sh twice at fixed UTC timestamp and verify byte-identical determinism"

SURVEY_DATE="2026-12-22T18:00:00Z"
SURVEY_OUT_1="${E2E_WORK_DIR}/survey_run1"
SURVEY_OUT_2="${E2E_WORK_DIR}/survey_run2"
mkdir -p "${SURVEY_OUT_1}" "${SURVEY_OUT_2}"

S1_RC=0
bash "${E2E_REPO_ROOT}/scripts/admission/suite_survey.sh" \
  --out-dir "${SURVEY_OUT_1}" --date "${SURVEY_DATE}" \
  >"${E2E_WORK_DIR}/survey_run1.out" 2>"${E2E_WORK_DIR}/survey_run1.err" || S1_RC=$?
S2_RC=0
bash "${E2E_REPO_ROOT}/scripts/admission/suite_survey.sh" \
  --out-dir "${SURVEY_OUT_2}" --date "${SURVEY_DATE}" \
  >"${E2E_WORK_DIR}/survey_run2.out" 2>"${E2E_WORK_DIR}/survey_run2.err" || S2_RC=$?

S1_OK=0; if [ "${S1_RC}" -eq 0 ] || [ "${S1_RC}" -eq 3 ]; then S1_OK=1; fi
S2_OK=0; if [ "${S2_RC}" -eq 0 ] || [ "${S2_RC}" -eq 3 ]; then S2_OK=1; fi
e2e_assert_eq "survey_run1_exit_valid" "${S1_OK}" "1"
e2e_assert_eq "survey_run2_exit_valid" "${S2_OK}" "1"

SURVEY_FILE_1="${SURVEY_OUT_1}/20261222T180000Z.json"
SURVEY_FILE_2="${SURVEY_OUT_2}/20261222T180000Z.json"
e2e_assert_file "survey_run1_exists" "${SURVEY_FILE_1}"
e2e_assert_file "survey_run2_exists" "${SURVEY_FILE_2}"

SURVEY_B3_1="$(b3sum "${SURVEY_FILE_1}" | awk '{print $1}')"
SURVEY_B3_2="$(b3sum "${SURVEY_FILE_2}" | awk '{print $1}')"
e2e_assert_digest_eq "survey_deterministic_b3" "${SURVEY_B3_1}" "${SURVEY_B3_2}"

SURVEY_ROWS_COUNT="$(python3 -B - "${SURVEY_FILE_1}" <<'PY'
import json, sys
doc = json.load(open(sys.argv[1], encoding="utf-8"))
print(len(doc["rows"]))
PY
)"
e2e_assert_num "survey_row_count" "${SURVEY_ROWS_COUNT}" "==" "15"
e2e_metric "survey_rows" "${SURVEY_ROWS_COUNT}" "repos"

# ---------------------------------------------------------------------------
# Step 2: asupersync V = 0.7.0 tag, registry .crate SHA-256, 1,349-file parity + NC 3
# ---------------------------------------------------------------------------
e2e_step "asupersync_v_provenance" "Verify v0.7.0 tag commit, registry .crate parity over 1,349 tracked files, and NC 3 byte-flip"

TAG_COMMIT="$(git -C "${PROJECTS_ROOT}/asupersync" rev-parse "${V_TAG}^{commit}")"
e2e_assert_eq "asupersync_v_tag_commit" "${TAG_COMMIT}" "${V_COMMIT}"

CRATE_PATH="$(find_asupersync_crate)"
e2e_assert_file "asupersync_crate_cached" "${CRATE_PATH}"

ASUP_EXPORT="${EXPORTS_ROOT}/asupersync@${V_COMMIT}"
export_repo_rev "asupersync" "${V_COMMIT}" "${ASUP_EXPORT}"

ASUP_CHECK_JSON="$(check_asupersync_crate_vs_dir "${CRATE_PATH}" "${ASUP_EXPORT}")"
ASUP_FIELDS="$(python3 -B - "${ASUP_CHECK_JSON}" <<'PY'
import json, sys
d = json.loads(sys.argv[1])
print("\t".join([
    d["crate_sha256"],
    d["vcs_sha1"],
    str(d["packaged_files"]),
    str(d["missing"]),
    str(d["diff_count"]),
    d["reg_tree_sha256"],
    d["git_tree_sha256"],
    "1" if d["equal"] else "0",
]))
PY
)"
IFS=$'\t' read -r GOT_CRATE_SHA GOT_VCS_SHA GOT_FILES GOT_MISSING GOT_DIFFS GOT_REG_TREE GOT_GIT_TREE GOT_EQ <<< "${ASUP_FIELDS}"
e2e_assert_digest_eq "asupersync_crate_sha256" "${GOT_CRATE_SHA}" "${V_CRATE_SHA256}"
e2e_assert_eq "asupersync_vcs_sha1" "${GOT_VCS_SHA}" "${V_COMMIT}"
e2e_assert_eq "asupersync_packaged_files" "${GOT_FILES}" "${V_PACKAGED_FILES}"
e2e_assert_eq "asupersync_missing_files" "${GOT_MISSING}" "0"
e2e_assert_eq "asupersync_diff_files" "${GOT_DIFFS}" "0"
e2e_assert_digest_eq "asupersync_reg_tree_sha256" "${GOT_REG_TREE}" "${V_TREE_SHA256}"
e2e_assert_digest_eq "asupersync_git_tree_sha256" "${GOT_GIT_TREE}" "${GOT_REG_TREE}"
e2e_assert_eq "asupersync_tree_equal" "${GOT_EQ}" "1"
e2e_metric "asupersync_packaged_tracked_files" "${GOT_FILES}" "files"

# Negative control 3 (inline): 1 tracked byte flipped in scratch copy breaks digest equality.
NC3_DIR="${E2E_WORK_DIR}/nc3_asup_flip"
copy_tree_fast "${ASUP_EXPORT}" "${NC3_DIR}"
python3 -B - "${NC3_DIR}/src/lib.rs" <<'PY'
import pathlib, sys
p = pathlib.Path(sys.argv[1])
data = bytearray(p.read_bytes())
data[0] ^= 0x01
p.write_bytes(bytes(data))
PY
NC3_JSON="$(check_asupersync_crate_vs_dir "${CRATE_PATH}" "${NC3_DIR}")"
NC3_FIELDS="$(python3 -B - "${NC3_JSON}" <<'PY'
import json, sys
d = json.loads(sys.argv[1])
print("\t".join(["1" if d["equal"] else "0", str(d["diff_count"]), d["first_diff"]]))
PY
)"
IFS=$'\t' read -r NC3_EQ NC3_DIFFS NC3_FIRST <<< "${NC3_FIELDS}"
e2e_assert_eq "nc3_byte_flip_detected_unequal" "${NC3_EQ}" "0"
e2e_assert_eq "nc3_byte_flip_diff_count" "${NC3_DIFFS}" "1"
e2e_assert_eq "nc3_byte_flip_first_diff" "${NC3_FIRST}" "src/lib.rs"

# ---------------------------------------------------------------------------
# Step 3: Landed consumers — cargo tree -d x2, manifest checks + NC 2, constellation check
# ---------------------------------------------------------------------------
e2e_step "consumers_after_alignment" "Verify landed frankentorch, fastmcp_rust, and frankensim trees, manifests, NC 2, and constellation alignment"

# 3a. FrankenTorch at landed commit
FT_EXPORT="${EXPORTS_ROOT}/frankentorch@${FRANKENTORCH_LANDED_REV}"
export_repo_rev "frankentorch" "${FRANKENTORCH_LANDED_REV}" "${FT_EXPORT}"
(cd "${FT_EXPORT}" && RUSTUP_TOOLCHAIN="${TOOLCHAIN}" cargo tree -d --locked --offline) > "${E2E_WORK_DIR}/ft_after_1.txt"
(cd "${FT_EXPORT}" && RUSTUP_TOOLCHAIN="${TOOLCHAIN}" cargo tree -d --locked --offline) > "${E2E_WORK_DIR}/ft_after_2.txt"
FT_B3_1="$(b3sum "${E2E_WORK_DIR}/ft_after_1.txt" | awk '{print $1}')"
FT_B3_2="$(b3sum "${E2E_WORK_DIR}/ft_after_2.txt" | awk '{print $1}')"
e2e_assert_digest_eq "frankentorch_tree_d_deterministic" "${FT_B3_1}" "${FT_B3_2}"
FT_ASUP_DUP="$(grep -c '^asupersync ' "${E2E_WORK_DIR}/ft_after_1.txt" || true)"
e2e_assert_eq "frankentorch_no_duplicate_asupersync" "${FT_ASUP_DUP}" "0"
FT_MAN_JSON="$(check_consumer_manifest_req "frankentorch" "${FT_EXPORT}" "${V_VERSION}")"
FT_MAN_OK="$(python3 -B -c 'import json,sys; print("1" if json.loads(sys.argv[1])["ok"] else "0")' "${FT_MAN_JSON}")"
e2e_assert_eq "frankentorch_manifest_requires_v" "${FT_MAN_OK}" "1"

# 3b. fastmcp_rust at landed commit
FM_EXPORT="${EXPORTS_ROOT}/fastmcp_rust@${FASTMCP_LANDED_REV}"
export_repo_rev "fastmcp_rust" "${FASTMCP_LANDED_REV}" "${FM_EXPORT}"
(cd "${FM_EXPORT}" && RUSTUP_TOOLCHAIN="${TOOLCHAIN}" cargo tree -d --locked --offline) > "${E2E_WORK_DIR}/fm_after_1.txt"
(cd "${FM_EXPORT}" && RUSTUP_TOOLCHAIN="${TOOLCHAIN}" cargo tree -d --locked --offline) > "${E2E_WORK_DIR}/fm_after_2.txt"
FM_B3_1="$(b3sum "${E2E_WORK_DIR}/fm_after_1.txt" | awk '{print $1}')"
FM_B3_2="$(b3sum "${E2E_WORK_DIR}/fm_after_2.txt" | awk '{print $1}')"
e2e_assert_digest_eq "fastmcp_tree_d_deterministic" "${FM_B3_1}" "${FM_B3_2}"
FM_ASUP_DUP="$(grep -c '^asupersync ' "${E2E_WORK_DIR}/fm_after_1.txt" || true)"
e2e_assert_eq "fastmcp_no_duplicate_asupersync" "${FM_ASUP_DUP}" "0"
FM_MAN_JSON="$(check_consumer_manifest_req "fastmcp_rust" "${FM_EXPORT}" "${V_VERSION}")"
FM_MAN_OK="$(python3 -B -c 'import json,sys; print("1" if json.loads(sys.argv[1])["ok"] else "0")' "${FM_MAN_JSON}")"
e2e_assert_eq "fastmcp_manifest_requires_v" "${FM_MAN_OK}" "1"

# Negative control 2 (inline): consumer manifest edited to =V+1 (=0.8.0) fails check.
NC2_TOML="${E2E_WORK_DIR}/nc2_fastmcp_Cargo.toml"
cp "${FM_EXPORT}/Cargo.toml" "${NC2_TOML}"
python3 -B - "${NC2_TOML}" <<'PY'
import pathlib, sys
p = pathlib.Path(sys.argv[1])
txt = p.read_text(encoding="utf-8")
bumped = txt.replace('"=0.7.0"', '"=0.8.0"', 1)
assert bumped != txt, "expected =0.7.0 in fastmcp_rust Cargo.toml"
p.write_text(bumped, encoding="utf-8")
PY
NC2_JSON="$(check_consumer_manifest_req "fastmcp_rust" "${NC2_TOML}" "${V_VERSION}")"
NC2_OK="$(python3 -B -c 'import json,sys; print("1" if json.loads(sys.argv[1])["ok"] else "0")' "${NC2_JSON}")"
e2e_assert_eq "nc2_manifest_bump_fails" "${NC2_OK}" "0"

# 3c. FrankenSim at landed commit (or WORKTREE during pre-commit verification)
FSIM_STAGE="${EXPORTS_ROOT}/fsim-after"
FSIM_DIR="${FSIM_STAGE}/frankensim"
mkdir -p "${FSIM_STAGE}"
export_repo_rev "asupersync" "${FSIM_STAGE_ASUP_REV}" "${FSIM_STAGE}/asupersync" \
  Cargo.toml Cargo.lock build.rs src asupersync-macros asupersync-browser-core \
  asupersync-tokio-compat asupersync-zstd conformance franken_kernel \
  franken_evidence franken_decision frankenlab drop_unwrap_finder
export_repo_rev "frankensqlite" "${FSIM_STAGE_FSQL_REV}" "${FSIM_STAGE}/frankensqlite" Cargo.toml Cargo.lock crates LICENSE
export_repo_rev "franken_networkx" "${FSIM_STAGE_FNX_REV}" "${FSIM_STAGE}/franken_networkx" Cargo.toml Cargo.lock crates LICENSE
export_repo_rev "franken_numpy" "${FSIM_STAGE_FNP_REV}" "${FSIM_STAGE}/franken_numpy" Cargo.toml Cargo.lock crates LICENSE
export_repo_rev "frankenscipy" "${FSIM_STAGE_FSCI_REV}" "${FSIM_STAGE}/frankenscipy" Cargo.toml Cargo.lock crates LICENSE
export_repo_rev "frankentorch" "${FSIM_STAGE_FT_REV}" "${FSIM_STAGE}/frankentorch" Cargo.toml Cargo.lock crates LICENSE

if [ "${FRANKENSIM_LANDED_REV}" = "WORKTREE" ]; then
  # Pre-commit validation mode: export committed base and overlay our 25 NFp4-01 files.
  export_repo_rev "frankensim" "${FRANKENSIM_PRE_REV}" "${FSIM_DIR}" \
    Cargo.toml Cargo.lock constellation.lock rust-toolchain.toml LICENSE crates xtask tools/constellation-writers
  cp "${PROJECTS_ROOT}/frankensim/constellation.lock" "${FSIM_DIR}/constellation.lock"
  cp "${PROJECTS_ROOT}/frankensim/xtask/src/main.rs" "${FSIM_DIR}/xtask/src/main.rs"
  for _c in \
    fs-cheb fs-constraint fs-contact fs-exec fs-fft fs-flagship-e2e fs-flyer \
    fs-geocon fs-geom fs-marquee fs-mesh fs-opdsl fs-opt fs-plan fs-query \
    fs-render fs-rep-frep fs-rep-mesh fs-rep-nurbs fs-rep-sdf fs-rep-voxel \
    fs-surrogate fs-topo; do
    cp "${PROJECTS_ROOT}/frankensim/crates/${_c}/Cargo.toml" "${FSIM_DIR}/crates/${_c}/Cargo.toml"
  done
else
  export_repo_rev "frankensim" "${FRANKENSIM_LANDED_REV}" "${FSIM_DIR}" \
    Cargo.toml Cargo.lock constellation.lock rust-toolchain.toml LICENSE crates xtask tools/constellation-writers
fi

(cd "${FSIM_DIR}" && RUSTUP_TOOLCHAIN="${TOOLCHAIN}" cargo tree -d --locked --offline) > "${E2E_WORK_DIR}/fsim_after_1.txt"
(cd "${FSIM_DIR}" && RUSTUP_TOOLCHAIN="${TOOLCHAIN}" cargo tree -d --locked --offline) > "${E2E_WORK_DIR}/fsim_after_2.txt"
FSIM_B3_1="$(b3sum "${E2E_WORK_DIR}/fsim_after_1.txt" | awk '{print $1}')"
FSIM_B3_2="$(b3sum "${E2E_WORK_DIR}/fsim_after_2.txt" | awk '{print $1}')"
e2e_assert_digest_eq "frankensim_tree_d_deterministic" "${FSIM_B3_1}" "${FSIM_B3_2}"
FSIM_ASUP_DUP="$(grep -c '^asupersync ' "${E2E_WORK_DIR}/fsim_after_1.txt" || true)"
e2e_assert_eq "frankensim_no_duplicate_asupersync" "${FSIM_ASUP_DUP}" "0"

FSIM_MAN_JSON="$(check_consumer_manifest_req "frankensim" "${FSIM_DIR}" "${V_VERSION}")"
FSIM_MAN_FIELDS="$(python3 -B - "${FSIM_MAN_JSON}" <<'PY'
import json, sys
d = json.loads(sys.argv[1])
print("\t".join(["1" if d["ok"] else "0", str(d["checked"])]))
PY
)"
IFS=$'\t' read -r FSIM_MAN_OK FSIM_MAN_CHECKED <<< "${FSIM_MAN_FIELDS}"
e2e_assert_eq "frankensim_manifests_require_v" "${FSIM_MAN_OK}" "1"
e2e_assert_num "frankensim_manifests_checked" "${FSIM_MAN_CHECKED}" ">=" "27"
e2e_metric "frankensim_asupersync_manifest_entries" "${FSIM_MAN_CHECKED}" "entries"

FSIM_CONST_JSON="$(check_constellation_vs_cargo_lock "${FSIM_DIR}/constellation.lock" "${FSIM_DIR}/Cargo.lock")"
FSIM_CONST_FIELDS="$(python3 -B - "${FSIM_CONST_JSON}" <<'PY'
import json, sys
d = json.loads(sys.argv[1])
print("\t".join([
    "1" if d["matches"] else "0",
    "1" if d["hash_ok"] else "0",
    d["constellation_version"],
    d["constellation_git_head"],
    ",".join(d["cargo_lock_versions"]),
]))
PY
)"
IFS=$'\t' read -r FSIM_MATCH FSIM_HASH_OK FSIM_CVER FSIM_CHEAD FSIM_LVERS <<< "${FSIM_CONST_FIELDS}"
e2e_assert_eq "frankensim_constellation_matches_cargo_lock" "${FSIM_MATCH}" "1"
e2e_assert_eq "frankensim_constellation_hash_valid" "${FSIM_HASH_OK}" "1"
e2e_assert_eq "frankensim_constellation_version" "${FSIM_CVER}" "${V_VERSION}"
e2e_assert_eq "frankensim_constellation_git_head" "${FSIM_CHEAD}" "${V_COMMIT}"
e2e_assert_eq "frankensim_cargo_lock_asupersync" "${FSIM_LVERS}" "${V_VERSION}"

# Verify the Rust unit test symbol exists in xtask/src/main.rs, and execute it if a
# prebuilt xtask test binary is supplied (FROB_FSIM_XTASK_TEST_BIN) or cargo test is requested.
FSIM_TEST_PRESENT=0
if grep -q 'fn constellation_asupersync_matches_cargo_lock()' "${FSIM_DIR}/xtask/src/main.rs"; then
  FSIM_TEST_PRESENT=1
fi
e2e_assert_eq "frankensim_xtask_test_defined" "${FSIM_TEST_PRESENT}" "1"

# The name as libtest knows it. With --exact a wrong name selects no test and still exits 0, so the
# test's own line and the number of passed tests are checked too.
FSIM_TEST="tests::constellation_asupersync_matches_cargo_lock"
FSIM_TEST_RUN=1
if [ -n "${FROB_FSIM_XTASK_TEST_BIN:-}" ]; then
  e2e_cmd --name "fsim_xtask_constellation_test" --expect-exit 0 -- \
    "${FROB_FSIM_XTASK_TEST_BIN}" "${FSIM_TEST}" --exact --color never
elif [ "${FROB_NFP4_RUN_CARGO_TEST:-0}" = "1" ]; then
  e2e_cmd --name "fsim_xtask_constellation_test" --expect-exit 0 -- \
    env "CARGO_TARGET_DIR=${RCH_TARGET_BASE:-${TMPDIR:-/tmp}}/frob-nfp4-fsim-xtask" \
    cargo test --manifest-path "${FSIM_DIR}/Cargo.toml" --locked --offline -p xtask \
      "${FSIM_TEST}" -- --exact --color never
else
  FSIM_TEST_RUN=0
fi
e2e_metric "frankensim_xtask_test_run" "${FSIM_TEST_RUN}" "count"
if [ "${FSIM_TEST_RUN}" = "1" ]; then
  e2e_assert_eq "frankensim_xtask_test_named" \
    "$(grep -cxF "test ${FSIM_TEST} ... ok" "${E2E_LAST_STDOUT}" || true)" "1"
  e2e_assert_eq "frankensim_xtask_test_passed" \
    "$(grep -cF 'test result: ok. 1 passed; 0 failed;' "${E2E_LAST_STDOUT}" || true)" "1"
fi

# ---------------------------------------------------------------------------
# Step 4: Pre-change FrankenSim constellation disagreement (Negative Control 1)
# ---------------------------------------------------------------------------
e2e_step "frankensim_prechange_disagreement" "Assert pre-change FrankenSim constellation.lock disagrees with Cargo.lock (NC 1)"

PRE_SURVEY_DIR="${E2E_WORK_DIR}/fsim_pre_survey"
export_repo_rev "frankensim" "${FRANKENSIM_SURVEY_PRE_REV}" "${PRE_SURVEY_DIR}" constellation.lock Cargo.lock
PRE_SURVEY_JSON="$(check_constellation_vs_cargo_lock "${PRE_SURVEY_DIR}/constellation.lock" "${PRE_SURVEY_DIR}/Cargo.lock")"
PRE_SURVEY_FIELDS="$(python3 -B - "${PRE_SURVEY_JSON}" <<'PY'
import json, sys
d = json.loads(sys.argv[1])
print("\t".join([
    "1" if d["matches"] else "0",
    d["constellation_version"],
    ",".join(d["cargo_lock_versions"]),
]))
PY
)"
IFS=$'\t' read -r PRE_S_MATCH PRE_S_CVER PRE_S_LVERS <<< "${PRE_SURVEY_FIELDS}"
e2e_assert_eq "nc1_survey_prechange_disagrees" "${PRE_S_MATCH}" "0"
e2e_assert_eq "nc1_survey_constellation_0_5_0" "${PRE_S_CVER}" "0.5.0"
e2e_assert_eq "nc1_survey_cargo_lock_0_6_2" "${PRE_S_LVERS}" "0.6.2"

PRE_EDIT_DIR="${E2E_WORK_DIR}/fsim_pre_edit"
export_repo_rev "frankensim" "${FRANKENSIM_PRE_REV}" "${PRE_EDIT_DIR}" constellation.lock Cargo.lock
PRE_EDIT_JSON="$(check_constellation_vs_cargo_lock "${PRE_EDIT_DIR}/constellation.lock" "${PRE_EDIT_DIR}/Cargo.lock")"
PRE_EDIT_FIELDS="$(python3 -B - "${PRE_EDIT_JSON}" <<'PY'
import json, sys
d = json.loads(sys.argv[1])
print("\t".join([
    "1" if d["matches"] else "0",
    d["constellation_version"],
    ",".join(d["cargo_lock_versions"]),
]))
PY
)"
IFS=$'\t' read -r PRE_E_MATCH PRE_E_CVER PRE_E_LVERS <<< "${PRE_EDIT_FIELDS}"
e2e_assert_eq "nc1_preedit_disagrees" "${PRE_E_MATCH}" "0"
e2e_assert_eq "nc1_preedit_constellation_0_5_0" "${PRE_E_CVER}" "0.5.0"
e2e_assert_eq "nc1_preedit_cargo_lock_0_7_0" "${PRE_E_LVERS}" "0.7.0"

# ---------------------------------------------------------------------------
# Step 5: Recompute BLAKE3 of before.tree-d.txt and verify closing-record hash
# ---------------------------------------------------------------------------
e2e_step "before_tree_d_digest" "Verify before.tree-d.txt headers, portability, and BLAKE3 digest"

e2e_assert_file "before_tree_d_exists" "${BEFORE_TREE_PATH}"
GOT_BEFORE_B3="$(b3sum "${BEFORE_TREE_PATH}" | awk '{print $1}')"
e2e_assert_digest_eq "before_tree_d_blake3" "${GOT_BEFORE_B3}" "${BEFORE_TREE_B3}"

BEFORE_CHECK="$(python3 -B - "${BEFORE_TREE_PATH}" "${FRANKENSIM_PRE_REV}" "${FRANKENTORCH_PRE_REV}" "${FASTMCP_PRE_REV}" <<'PY'
import pathlib, sys
txt = pathlib.Path(sys.argv[1]).read_text(encoding="utf-8")
has_fsim = f"=== frankensim@{sys.argv[2]} ===" in txt
has_ft = f"=== frankentorch@{sys.argv[3]} ===" in txt
has_fm = f"=== fastmcp_rust@{sys.argv[4]} ===" in txt
no_home = ("/Users/" not in txt and "/home/" not in txt)
print("\t".join(["1" if x else "0" for x in (has_fsim, has_ft, has_fm, no_home)]))
PY
)"
IFS=$'\t' read -r HAS_FSIM_HDR HAS_FT_HDR HAS_FM_HDR NO_HOME_LEAK <<< "${BEFORE_CHECK}"
e2e_assert_eq "before_tree_d_has_frankensim_header" "${HAS_FSIM_HDR}" "1"
e2e_assert_eq "before_tree_d_has_frankentorch_header" "${HAS_FT_HDR}" "1"
e2e_assert_eq "before_tree_d_has_fastmcp_header" "${HAS_FM_HDR}" "1"
e2e_assert_eq "before_tree_d_no_home_path" "${NO_HOME_LEAK}" "1"
