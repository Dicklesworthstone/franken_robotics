#!/usr/bin/env bash
# Exact-pin conflict probe & sibling JSON-pin recorder (bead N33c-38, GATE-WS-06, §33.17).
#
# Admission test of the suite's serde_json exact-pin fact:
#   1. Builds scratch manifests outside every workspace under ${BIG_SCRATCH:-${TMPDIR:-/tmp}}
#      and resolves a fresh lock offline for each synthetic workspace. Only a successful
#      resolution proceeds to `cargo metadata --locked --offline`.
#   2. In default live-suite mode, probes:
#        - `frankensim_with_ftx_drape`: FrankenSim (reaching FrankenSciPy) + ftx-drape
#        - `frankensim_with_f3d_serde_on`: FrankenSim (reaching FrankenSciPy) + f3d-core (serde ON)
#        - `frankensim_with_f3d_serde_off`: FrankenSim (reaching FrankenSciPy) + f3d-core (serde OFF)
#      and records the watched siblings' pins (franken_textiles, franken_threed, fastmcp_rust,
#      frankenscipy, frankensqlite, frankensim + Cargo.lock) with git revisions, manifest paths,
#      line numbers, requirement strings, and enabled features.
#   3. Writes canonical JSON to `receipts/facts/serde-json-pins-<utc>.json` (or `<pkg>-pins-<utc>.json`
#      for another `--package <name>`) and prints the record path and BLAKE3 digest for N33c-40
#      (GATE-WS-06) to cite.
#
# Custom offline synthetic probe mode (for scripts/admission/tests/pin_conflict_probe_test.sh):
#   Pass one or more `--probe-pair <label> <path_a> <path_b> [features_b]` plus `--cargo-config <file>`
#   and `--skip-watched`.
#
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (AGENTS.md Rule 6).
# Invokes plain `cargo` (never an absolute path, AGENTS.md Rule 1).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
DEFAULT_REPO_ROOT="$(cd "${SCRIPT_DIR}/../.." && pwd -P)"

PACKAGE="serde_json"
REPO_ROOT="${DEFAULT_REPO_ROOT}"
SIBLINGS_ROOT=""
OUT_DIR=""
DATE_OVERRIDE=""
CARGO_CONFIG=""
NO_WRITE=0
JSON_STDOUT=0
SKIP_WATCHED=0
PROBE_SPECS=""

usage() {
  cat <<'EOF'
Usage: scripts/admission/pin_conflict_probe.sh [OPTIONS]

Exact-pin conflict probe and sibling pin recorder (N33c-38, GATE-WS-06).

Options:
  --package <name>        Target package name to check (default: serde_json)
  --repo-root <path>      Repository root (default: two levels above this script)
  --siblings-root <path>  Parent directory containing sibling repos (default: parent of --repo-root)
  --out-dir <path>        Directory to write pin receipt JSON (default: <repo-root>/receipts/facts)
  --date <utc>            Deterministic UTC timestamp YYYY-MM-DDTHH:MM:SSZ
  --cargo-config <path>   Optional .cargo/config.toml copied into scratch dirs (for offline local registries)
  --probe-pair <spec>     Custom probe spec `label|path_a|path_b[|default_feats_b|feats_b_csv]` (repeatable)
  --skip-watched          Skip scanning the 6 live sibling repos (for synthetic offline tests)
  --no-write              Do not write receipt file under --out-dir
  --json                  Print full canonical JSON summary to stdout
  -h, --help              Show this help and exit 0
EOF
}

while [ "$#" -gt 0 ]; do
  case "$1" in
    --package)
      [ "$#" -ge 2 ] || { echo "pin_conflict_probe: --package requires an argument" >&2; exit 2; }
      PACKAGE="$2"
      shift 2
      ;;
    --repo-root)
      [ "$#" -ge 2 ] || { echo "pin_conflict_probe: --repo-root requires an argument" >&2; exit 2; }
      REPO_ROOT="$2"
      shift 2
      ;;
    --siblings-root)
      [ "$#" -ge 2 ] || { echo "pin_conflict_probe: --siblings-root requires an argument" >&2; exit 2; }
      SIBLINGS_ROOT="$2"
      shift 2
      ;;
    --out-dir)
      [ "$#" -ge 2 ] || { echo "pin_conflict_probe: --out-dir requires an argument" >&2; exit 2; }
      OUT_DIR="$2"
      shift 2
      ;;
    --date)
      [ "$#" -ge 2 ] || { echo "pin_conflict_probe: --date requires an argument" >&2; exit 2; }
      DATE_OVERRIDE="$2"
      shift 2
      ;;
    --cargo-config)
      [ "$#" -ge 2 ] || { echo "pin_conflict_probe: --cargo-config requires an argument" >&2; exit 2; }
      CARGO_CONFIG="$2"
      shift 2
      ;;
    --probe-pair)
      [ "$#" -ge 2 ] || { echo "pin_conflict_probe: --probe-pair requires an argument" >&2; exit 2; }
      if [ -n "${PROBE_SPECS}" ]; then
        PROBE_SPECS="${PROBE_SPECS}
$2"
      else
        PROBE_SPECS="$2"
      fi
      shift 2
      ;;
    --skip-watched)
      SKIP_WATCHED=1
      shift
      ;;
    --no-write)
      NO_WRITE=1
      shift
      ;;
    --json)
      JSON_STDOUT=1
      shift
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      echo "pin_conflict_probe: unknown option: $1" >&2
      usage >&2
      exit 2
      ;;
  esac
done

REPO_ROOT="$(cd "${REPO_ROOT}" && pwd -P)"
if [ -z "${SIBLINGS_ROOT}" ]; then
  SIBLINGS_ROOT="$(cd "${REPO_ROOT}/.." && pwd -P)"
else
  SIBLINGS_ROOT="$(cd "${SIBLINGS_ROOT}" && pwd -P)"
fi
if [ -z "${OUT_DIR}" ]; then
  OUT_DIR="${REPO_ROOT}/receipts/facts"
fi

if [ -n "${DATE_OVERRIDE}" ]; then
  UTC_ISO="${DATE_OVERRIDE}"
else
  UTC_ISO="$(date -u '+%Y-%m-%dT%H:%M:%SZ')"
fi
UTC_STAMP="$(printf '%s' "${UTC_ISO}" | tr -cd '0-9TZ')"

SCRATCH_BASE="${BIG_SCRATCH:-${TMPDIR:-/tmp}}/frob-admission"
SELF_PATH="${SCRIPT_DIR}/$(basename "${BASH_SOURCE[0]}")"

# Execute embedded Python directly from this file rather than an active >16 KiB
# heredoc so GNU bash 5.3 on macOS cannot deadlock in heredoc_write().
python3 -B -c '
import sys
p = sys.argv[1]
with open(p, "r", encoding="utf-8") as fh:
    raw = fh.read()
marker = "\n: <<\x27PY\x27\n"
head, rest = raw.split(marker, 1)
code = "\n" * (head.count("\n") + 2) + rest.rsplit("\nPY", 1)[0]
sys.argv = [p, *sys.argv[2:]]
exec(compile(code, p, "exec"), {"__name__": "__main__", "__file__": p})
' "${SELF_PATH}" "${PACKAGE}" "${REPO_ROOT}" "${SIBLINGS_ROOT}" "${OUT_DIR}" "${UTC_ISO}" "${UTC_STAMP}" \
  "${SCRATCH_BASE}" "${CARGO_CONFIG}" "${NO_WRITE}" "${JSON_STDOUT}" "${SKIP_WATCHED}" "${PROBE_SPECS}"
exit $?

if false; then
: <<'PY'
import datetime
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import tomllib
from pathlib import Path

(
    package,
    repo_root_s,
    siblings_root_s,
    out_dir_s,
    utc_iso,
    utc_stamp,
    scratch_base_s,
    cargo_config_s,
    no_write_s,
    json_stdout_s,
    skip_watched_s,
    probe_specs_s,
) = sys.argv[1:13]

UTC_ISO_RE = re.compile(r"\A[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}Z\Z")
if not UTC_ISO_RE.match(utc_iso):
    sys.stderr.write(f"pin_conflict_probe: invalid --date (expected YYYY-MM-DDTHH:MM:SSZ): {utc_iso!r}\n")
    sys.exit(2)
try:
    datetime.datetime.strptime(utc_iso, "%Y-%m-%dT%H:%M:%SZ")
except ValueError as exc:
    sys.stderr.write(f"pin_conflict_probe: invalid --date calendar value {utc_iso!r}: {exc}\n")
    sys.exit(2)
utc_stamp = re.sub(r"[-:]", "", utc_iso)

repo_root = Path(repo_root_s)
siblings_root = Path(siblings_root_s)
out_dir = Path(out_dir_s)
scratch_parent = Path(scratch_base_s).resolve()
if scratch_parent.is_relative_to(repo_root) or any(
    (p / ".git").exists() for p in (scratch_parent, *scratch_parent.parents)
):
    raise SystemExit("pin_conflict_probe: scratch must be outside project checkouts")
scratch_parent.mkdir(parents=True, exist_ok=True)
scratch_base = Path(tempfile.mkdtemp(prefix="pins-", dir=scratch_parent))
cargo_config = Path(cargo_config_s) if cargo_config_s else None
no_write = no_write_s == "1"
json_stdout = json_stdout_s == "1"
skip_watched = skip_watched_s == "1"

WATCHED_SIBLINGS = [
    "fastmcp_rust",
    "franken_textiles",
    "franken_threed",
    "frankenscipy",
    "frankensim",
    "frankensqlite",
]


def git_head(repo: Path):
    if not (repo / ".git").exists():
        return None
    proc = subprocess.run(
        ["git", "--no-optional-locks", "-C", str(repo), "rev-parse", "HEAD"],
        capture_output=True,
        text=True,
        check=False,
    )
    return proc.stdout.strip() if proc.returncode == 0 else None


def git_status_porcelain(repo: Path):
    if not (repo / ".git").exists():
        return None
    proc = subprocess.run(
        ["git", "--no-optional-locks", "-C", str(repo), "status", "--porcelain"],
        capture_output=True,
        text=True,
        check=False,
    )
    if proc.returncode != 0:
        sys.stderr.write(
            f"pin_conflict_probe: git status failed in {repo.name}: {proc.stderr.strip()}\n"
        )
        sys.exit(2)
    return proc.stdout


def blake3_hex(data: bytes) -> str:
    b3 = shutil.which("b3sum")
    if not b3 and os.path.isfile("/opt/homebrew/bin/b3sum") and os.access("/opt/homebrew/bin/b3sum", os.X_OK):
        b3 = "/opt/homebrew/bin/b3sum"
    if not b3:
        sys.stderr.write("pin_conflict_probe: b3sum not found on PATH or at /opt/homebrew/bin/b3sum\n")
        sys.exit(2)
    proc = subprocess.run([b3, "--no-names"], input=data, capture_output=True, check=True)
    return proc.stdout.decode("utf-8").strip()


def parse_manifest_dep(manifest: Path, pkg: str):
    """Return dict(requirement, default_features, features, line) for [workspace.dependencies] or [dependencies]."""
    if not manifest.is_file():
        return None
    raw = manifest.read_text(encoding="utf-8", errors="replace")
    doc = tomllib.loads(raw)
    tables = [
        ("workspace.dependencies", doc.get("workspace", {}).get("dependencies", {})),
        ("dependencies", doc.get("dependencies", {})),
    ]
    entry = None
    matched_section = None
    for sec_name, tbl in tables:
        if isinstance(tbl, dict) and pkg in tbl:
            entry = tbl[pkg]
            matched_section = sec_name
            break
    if entry is None:
        return None

    req = None
    default_features = True
    features = []
    if isinstance(entry, str):
        req = entry
    elif isinstance(entry, dict):
        req = entry.get("version")
        if "default-features" in entry:
            default_features = bool(entry["default-features"])
        if isinstance(entry.get("features"), list):
            features = sorted(str(f) for f in entry["features"])

    line_no = None
    current_section = ""
    sec_header_re = re.compile(r"^\[([^\[\]]+)\]\s*(?:#.*)?$")
    for idx, line in enumerate(raw.splitlines(), 1):
        stripped = line.strip()
        if not stripped or stripped.startswith("#"):
            continue
        sm = sec_header_re.match(stripped)
        if sm:
            current_section = sm.group(1).strip()
            if current_section == f"{matched_section}.{pkg}":
                line_no = idx
                break
            continue
        if current_section == matched_section and re.match(rf"^{re.escape(pkg)}\s*=", stripped):
            line_no = idx
            break
    return {
        "requirement": req,
        "default_features": default_features,
        "features": features,
        "line": line_no,
    }


def parse_lockfile_versions(lockfile: Path, pkg: str):
    if not lockfile.is_file():
        return []
    raw = lockfile.read_text(encoding="utf-8", errors="replace")
    pat = re.compile(
        r'\[\[package\]\]\nname = "' + re.escape(pkg) + r'"\nversion = "([^"]+)"'
    )
    out = []
    for m in pat.finditer(raw):
        line_no = raw[: m.start()].count("\n") + 1
        out.append({"version": m.group(1), "line": line_no})
    return out


def collect_watched_siblings():
    records = []
    for sib in WATCHED_SIBLINGS:
        sib_dir = siblings_root / sib
        rel_prefix = f"../{sib}"
        rev = git_head(sib_dir) if sib_dir.is_dir() else None
        manifest = sib_dir / "Cargo.toml"
        parsed = parse_manifest_dep(manifest, package) if manifest.is_file() else None
        crate_extras = []
        crates_dir = sib_dir / "crates"
        if crates_dir.is_dir():
            for cm in sorted(crates_dir.glob("*/Cargo.toml")):
                cinfo = parse_manifest_dep(cm, package)
                if cinfo and (cinfo["requirement"] or cinfo["features"]):
                    crate_extras.append(
                        {
                            "manifest_path": f"{rel_prefix}/{cm.relative_to(sib_dir).as_posix()}",
                            "line": cinfo["line"],
                            "requirement": cinfo["requirement"],
                            "default_features": cinfo["default_features"],
                            "features": cinfo["features"],
                        }
                    )
        rec = {
            "sibling": sib,
            "present": sib_dir.is_dir(),
            "git_rev": rev,
            "manifest_path": f"{rel_prefix}/Cargo.toml" if parsed else None,
            "line": parsed["line"] if parsed else None,
            "requirement": parsed["requirement"] if parsed else None,
            "default_features": parsed["default_features"] if parsed else None,
            "features": parsed["features"] if parsed else [],
            "crate_overrides": crate_extras,
        }
        if sib == "frankensim":
            lock_hits = parse_lockfile_versions(sib_dir / "Cargo.lock", package)
            rec["lockfile_path"] = f"{rel_prefix}/Cargo.lock"
            rec["lockfile_versions"] = lock_hits
            rec["lockfile_version"] = lock_hits[0]["version"] if lock_hits else None
            rec["lockfile_line"] = lock_hits[0]["line"] if lock_hits else None
            if rec["requirement"] is None and lock_hits:
                rec["requirement"] = f"resolved:{lock_hits[0]['version']}"
        records.append(rec)
    return records


def crate_name_of(crate_dir: Path) -> str:
    mf = crate_dir / "Cargo.toml"
    doc = tomllib.loads(mf.read_text(encoding="utf-8"))
    return doc["package"]["name"]


def rel_path_display(p: Path) -> str:
    resolved = p.resolve()
    sr = siblings_root.resolve()
    sb = scratch_base.resolve()
    try:
        return f"../{resolved.relative_to(sr).as_posix()}"
    except ValueError:
        pass
    try:
        return f"<scratch>/{resolved.relative_to(sb).as_posix()}"
    except ValueError:
        return resolved.as_posix()


def normalize_paths_in_text(text: str) -> str:
    out = text
    for raw, repl in [
        (scratch_base.resolve().as_posix(), "<scratch>"),
        (scratch_base.as_posix(), "<scratch>"),
        (siblings_root.resolve().as_posix(), ".."),
        (siblings_root.as_posix(), ".."),
    ]:
        if raw:
            out = out.replace(raw, repl)
    return out


def extract_conflict_requirements(stderr: str, pkg: str, dep_paths):
    """Extract conflicting requirement strings and their declaring packages from Cargo stderr + manifests."""
    reqs = []
    seen = set()

    # Cargo diagnostic pattern: `package `X v...` depends on `<pkg> <req>`` or
    # `all possible versions conflict with previously selected packages` / `... which depends on <pkg> <req>`
    for line in stderr.splitlines():
        s = line.strip()
        m1 = re.search(
            r"package `([^`\s]+)(?:\s+v[^`]*)?`[^\n]*?`?" + re.escape(pkg) + r"\s+([^`\s,;)]+)`?",
            s,
        )
        if m1:
            origin, req = m1.group(1), m1.group(2).strip("`.,")
            key = (origin, req)
            if key not in seen:
                seen.add(key)
                reqs.append({"package": origin, "requirement": req, "source": "cargo-stderr"})
            continue
        m2 = re.search(
            r"([A-Za-z0-9_-]+)\s+v[0-9][^\n]*?depends on\s+`?"
            + re.escape(pkg)
            + r"\s+([^`\s,;)]+)`?",
            s,
        )
        if m2:
            origin, req = m2.group(1), m2.group(2).strip("`.,")
            key = (origin, req)
            if key not in seen:
                seen.add(key)
                reqs.append({"package": origin, "requirement": req, "source": "cargo-stderr"})

    # Also inspect the direct/workspace manifests of the probed crates so exact pins & workspace pins
    # are always attributed cleanly even when Cargo formats a compact resolver message.
    for dep in dep_paths:
        cdir = Path(dep["abs_path"])
        cname = dep["name"]
        c_manifest = cdir / "Cargo.toml"
        c_info = parse_manifest_dep(c_manifest, pkg)
        if c_info and c_info["requirement"]:
            key = (cname, c_info["requirement"])
            if key not in seen:
                seen.add(key)
                reqs.append(
                    {
                        "package": cname,
                        "requirement": c_info["requirement"],
                        "source": rel_path_display(c_manifest),
                    }
                )
        elif c_manifest.is_file():
            raw_c = c_manifest.read_text(encoding="utf-8", errors="replace")
            if re.search(rf"\b{re.escape(pkg)}\b", raw_c):
                # Look up parent workspace Cargo.toml
                for anc in [cdir.parent, cdir.parent.parent]:
                    ws_mf = anc / "Cargo.toml"
                    ws_info = parse_manifest_dep(ws_mf, pkg)
                    if ws_info and ws_info["requirement"]:
                        key = (cname, ws_info["requirement"])
                        if key not in seen:
                            seen.add(key)
                            reqs.append(
                                {
                                    "package": cname,
                                    "requirement": ws_info["requirement"],
                                    "source": f"{rel_path_display(ws_mf)} (workspace of {cname})",
                                }
                            )
                        break

    reqs.sort(key=lambda r: (r["requirement"], r["package"]))
    return reqs


def run_probe(label: str, deps):
    if not re.fullmatch(r"[A-Za-z0-9_-]+", label):
        raise SystemExit(f"invalid probe label: {label!r}")
    probe_dir = scratch_base / f"probe_{label}"
    (probe_dir / "src").mkdir(parents=True)
    if cargo_config is not None:
        cfg_dir = probe_dir / ".cargo"
        cfg_dir.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(cargo_config, cfg_dir / "config.toml")

    dep_lines = []
    dep_meta = []
    dep_meta_public = []
    for d in deps:
        cpath = Path(d["path"]).resolve()
        cname = crate_name_of(cpath)
        parts = [f'path = "{cpath.as_posix()}"']
        df = d.get("default_features", True)
        feats = d.get("features", [])
        if df is False:
            parts.append("default-features = false")
        if feats:
            f_str = ", ".join(f'"{f}"' for f in feats)
            parts.append(f"features = [{f_str}]")
        dep_lines.append(f'{cname} = {{ {", ".join(parts)} }}')
        pub = {
            "name": cname,
            "path": rel_path_display(cpath),
            "default_features": df,
            "features": list(feats),
        }
        dep_meta_public.append(pub)
        dep_meta.append({**pub, "abs_path": cpath.as_posix()})

    manifest_txt = (
        "[workspace]\n"
        'resolver = "3"\n'
        'members = ["."]\n\n'
        "[package]\n"
        f'name = "frob-pin-probe-{label.replace("_", "-")}"\n'
        'version = "0.0.1"\n'
        'edition = "2024"\n\n'
        "[dependencies]\n"
        + "\n".join(dep_lines)
        + "\n"
    )
    manifest_path = probe_dir / "Cargo.toml"
    manifest_path.write_text(manifest_txt, encoding="utf-8")
    (probe_dir / "src" / "lib.rs").write_text("// synthetic pin conflict probe\n", encoding="utf-8")

    # Never invoke /cargo by absolute path (AGENTS.md Rule 1).
    env = os.environ.copy()
    env["CARGO_NET_OFFLINE"] = "true"
    # The generated workspace has no lock to read. Resolve it once, keeping
    # any exact-pin conflict as resolver evidence. Never retry unlocked.
    for args in (["generate-lockfile"], ["metadata", "--locked", "--format-version", "1"]):
        proc = subprocess.run(
            ["cargo", *args, "--offline", "--manifest-path", str(manifest_path)],
            cwd=str(probe_dir),
            env=env,
            capture_output=True,
            text=True,
            check=False,
        )
        if proc.returncode != 0:
            break

    if proc.returncode == 0:
        meta = json.loads(proc.stdout)
        versions = sorted(
            {p["version"] for p in meta.get("packages", []) if p.get("name") == package}
        )
        reqs = []
        for p in meta.get("packages", []):
            for dp in p.get("dependencies", []):
                if dp.get("name") == package and dp.get("kind") is None:
                    reqs.append(
                        {
                            "package": p["name"],
                            "requirement": dp.get("req", ""),
                            "source": "cargo-metadata",
                        }
                    )
        reqs.sort(key=lambda r: (r["requirement"], r["package"]))
        return {
            "label": label,
            "package": package,
            "outcome": "resolves",
            "resolved_version": versions[0] if len(versions) == 1 else (",".join(versions) if versions else None),
            "resolved_versions": versions,
            "requirements": reqs,
            "dependencies": dep_meta_public,
            "exit_code": 0,
            "resolver_error": None,
        }

    stderr = proc.stderr.strip()
    # An incomplete offline registry also produces "failed to select a
    # version". Require Cargo to identify the conflicting package and
    # the competing selection. A locked read failure is always an error.
    is_conflict = (
        proc.args[1] == "generate-lockfile"
        and f"failed to select a version for `{package}`" in stderr
        and "conflict with previously selected" in stderr
    )
    reqs = extract_conflict_requirements(stderr, package, dep_meta)
    compact_err = normalize_paths_in_text(
        " | ".join(line.strip() for line in stderr.splitlines() if line.strip())
    )[:1200]
    return {
        "label": label,
        "package": package,
        "outcome": "conflict" if is_conflict else "error",
        "resolved_version": None,
        "resolved_versions": [],
        "requirements": reqs,
        "dependencies": dep_meta_public,
        "exit_code": proc.returncode,
        "resolver_error": compact_err,
    }


# Snapshot git status of watched siblings before probes to prove zero modifications.
before_status = {}
if not skip_watched:
    for sib in WATCHED_SIBLINGS:
        sib_dir = siblings_root / sib
        if sib_dir.is_dir():
            before_status[sib] = git_status_porcelain(sib_dir)

watched = [] if skip_watched else collect_watched_siblings()

probes = []
if probe_specs_s.strip():
    for raw_spec in probe_specs_s.splitlines():
        raw_spec = raw_spec.strip()
        if not raw_spec:
            continue
        parts = raw_spec.split("|")
        if len(parts) < 3:
            raise SystemExit(f"invalid --probe-pair spec (need label|path_a|path_b): {raw_spec}")
        label, path_a, path_b = parts[0], parts[1], parts[2]
        df_b = True
        feats_b = []
        if len(parts) >= 4 and parts[3] != "":
            df_b = parts[3].lower() not in ("false", "0", "no")
        if len(parts) >= 5 and parts[4] != "":
            feats_b = [f.strip() for f in parts[4].split(",") if f.strip()]
        probes.append(
            run_probe(
                label,
                [
                    {"path": path_a, "default_features": True, "features": []},
                    {"path": path_b, "default_features": df_b, "features": feats_b},
                ],
            )
        )
else:
    fs_math = siblings_root / "frankensim" / "crates" / "fs-math"
    fsci_runtime = siblings_root / "frankenscipy" / "crates" / "fsci-runtime"
    ftx_drape = siblings_root / "franken_textiles" / "crates" / "ftx-drape"
    f3d_core = siblings_root / "franken_threed" / "crates" / "f3d-core"

    probes.append(
        run_probe(
            "frankensim_with_ftx_drape",
            [
                {"path": str(fs_math), "default_features": False, "features": []},
                {"path": str(fsci_runtime), "default_features": True, "features": []},
                {"path": str(ftx_drape), "default_features": True, "features": []},
            ],
        )
    )
    probes.append(
        run_probe(
            "frankensim_with_f3d_serde_on",
            [
                {"path": str(fs_math), "default_features": False, "features": []},
                {"path": str(fsci_runtime), "default_features": True, "features": []},
                {"path": str(f3d_core), "default_features": False, "features": ["std", "serde"]},
            ],
        )
    )
    probes.append(
        run_probe(
            "frankensim_with_f3d_serde_off",
            [
                {"path": str(fs_math), "default_features": False, "features": []},
                {"path": str(fsci_runtime), "default_features": True, "features": []},
                {"path": str(f3d_core), "default_features": False, "features": ["std"]},
            ],
        )
    )

siblings_untouched = True
modified_siblings = []
if not skip_watched:
    for sib, prev in before_status.items():
        cur = git_status_porcelain(siblings_root / sib)
        if cur != prev:
            siblings_untouched = False
            modified_siblings.append(sib)

record = {
    "schema": "frob.facts.serde-json-pins/1",
    "bead": "N33c-38",
    "gate": "GATE-WS-06",
    "package": package,
    "recorded_utc": utc_iso,
    "siblings_untouched": siblings_untouched,
    "modified_siblings": modified_siblings,
    "probes": probes,
    "watched_siblings": watched,
}

canonical_bytes = (json.dumps(record, indent=2, sort_keys=True, ensure_ascii=False) + "\n").encode(
    "utf-8"
)
digest = blake3_hex(canonical_bytes)

pkg_slug = package.replace("_", "-")
record_path = None
if not no_write:
    out_dir.mkdir(parents=True, exist_ok=True)
    record_path = out_dir / f"{pkg_slug}-pins-{utc_stamp}.json"
    record_path.write_bytes(canonical_bytes)

if not siblings_untouched:
    print(f"pin_conflict_probe: ERROR sibling checkouts modified: {modified_siblings}", file=sys.stderr)
    sys.exit(3)

if any(p["outcome"] == "error" for p in probes):
    for p in probes:
        if p["outcome"] == "error":
            print(
                f"pin_conflict_probe: ERROR probe {p['label']} failed unexpectedly: {p['resolver_error']}",
                file=sys.stderr,
            )
    if json_stdout:
        print(json.dumps({"record_path": str(record_path) if record_path else None, "record_blake3": digest, "record": record}, indent=2, sort_keys=True))
    sys.exit(1)

if json_stdout:
    summary = {
        "record_blake3": digest,
        "record_path": str(record_path) if record_path else None,
        "record": record,
    }
    print(json.dumps(summary, indent=2, sort_keys=True, ensure_ascii=False))
else:
    for p in probes:
        if p["outcome"] == "conflict":
            req_desc = "; ".join(f"{r['package']}:{r['requirement']}" for r in p["requirements"])
            print(f"probe {p['label']}: outcome=conflict package={package} requirements=[{req_desc}]")
        else:
            print(f"probe {p['label']}: outcome=resolves package={package} resolved_version={p['resolved_version']}")
    if record_path is not None:
        print(f"record_path={record_path}")
    print(f"record_blake3={digest}")
PY
fi
