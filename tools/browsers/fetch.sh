#!/usr/bin/env bash
# Fetch/stage and SHA-256 verify pinned headless browser & Node.js archives from tools/browsers.lock (N32b-44).
# Development-only tool: writes strictly under target/browsers/ (or --cache-dir), never installs system-wide,
# never deletes files or directories (AGENTS.md Rule 6).
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../.." && pwd -P)"
LOCK_FILE="${REPO_ROOT}/tools/browsers.lock"
CACHE_ROOT="${REPO_ROOT}/target/browsers"
OFFLINE=0
PLATFORM=""

while [ "$#" -gt 0 ]; do
  case "$1" in
    --offline)
      OFFLINE=1
      shift
      ;;
    --platform)
      if [ "$#" -lt 2 ] || [ -z "${2:-}" ]; then
        printf 'tools/browsers/fetch.sh: --platform requires a value\n' >&2
        exit 2
      fi
      PLATFORM="$2"
      shift 2
      ;;
    --lock)
      if [ "$#" -lt 2 ] || [ -z "${2:-}" ]; then
        printf 'tools/browsers/fetch.sh: --lock requires a value\n' >&2
        exit 2
      fi
      LOCK_FILE="$2"
      shift 2
      ;;
    --cache-dir)
      if [ "$#" -lt 2 ] || [ -z "${2:-}" ]; then
        printf 'tools/browsers/fetch.sh: --cache-dir requires a value\n' >&2
        exit 2
      fi
      CACHE_ROOT="$2"
      shift 2
      ;;
    -h|--help)
      printf 'usage: tools/browsers/fetch.sh [--offline] [--platform macos-arm64|linux-x86_64] [--lock PATH] [--cache-dir PATH]\n'
      exit 0
      ;;
    *)
      printf 'tools/browsers/fetch.sh: unknown argument: %s\n' "$1" >&2
      exit 2
      ;;
  esac
done

if [ ! -f "${LOCK_FILE}" ]; then
  printf 'tools/browsers/fetch.sh: lock file missing: %s\n' "${LOCK_FILE}" >&2
  exit 1
fi

UNAME_S="$(uname -s)"
UNAME_M="$(uname -m)"
HOST_PLATFORM=""
if [ "${UNAME_S}" = "Darwin" ] && [ "${UNAME_M}" = "arm64" ]; then
  HOST_PLATFORM="macos-arm64"
elif [ "${UNAME_S}" = "Linux" ] && [ "${UNAME_M}" = "x86_64" ]; then
  HOST_PLATFORM="linux-x86_64"
else
  HOST_PLATFORM="${UNAME_S}-${UNAME_M}"
fi

if [ -z "${PLATFORM}" ]; then
  PLATFORM="${HOST_PLATFORM}"
fi
if [ "${PLATFORM}" != "macos-arm64" ] && [ "${PLATFORM}" != "linux-x86_64" ]; then
  printf 'tools/browsers/fetch.sh: unsupported platform %s\n' "${PLATFORM}" >&2
  exit 1
fi

exec python3 - "${REPO_ROOT}" "${LOCK_FILE}" "${CACHE_ROOT}" "${PLATFORM}" "${HOST_PLATFORM}" "${OFFLINE}" << 'PY'
import hashlib
import json
import os
import re
import subprocess
import sys
import time
import tomllib
from pathlib import Path

repo_root = Path(sys.argv[1]).resolve()
lock_path = Path(sys.argv[2]).resolve()
cache_root = Path(sys.argv[3]).resolve()
platform = sys.argv[4]
host_platform = sys.argv[5]
offline = sys.argv[6] == "1"

HEX64 = re.compile(r"^[0-9a-f]{64}$")
SAFE_SUBDIR = re.compile(r"^[A-Za-z0-9._-]+$")


def fail(msg: str) -> None:
    print(msg, file=sys.stderr)
    sys.exit(1)


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as fh:
        while True:
            chunk = fh.read(1024 * 1024)
            if not chunk:
                break
            h.update(chunk)
    return h.hexdigest()


def safe_subdir_path(subdir: str, label: str) -> Path:
    if not subdir or not SAFE_SUBDIR.match(subdir) or subdir in (".", ".."):
        fail(f"unsafe cache_subdir for {label}: {subdir!r}")
    dest = (cache_root / subdir).resolve()
    try:
        dest.relative_to(cache_root)
    except ValueError:
        fail(f"cache_subdir escapes cache_root for {label}: {subdir!r}")
    return dest


def safe_rel_binary(cache_dir: Path, rel_bin: str, label: str) -> Path:
    if not rel_bin or os.path.isabs(rel_bin) or ".." in Path(rel_bin).parts:
        fail(f"unsafe cache_binary for {label}: {rel_bin!r}")
    dest = (cache_dir / rel_bin).resolve()
    try:
        dest.relative_to(cache_dir)
    except ValueError:
        fail(f"cache_binary escapes cache_dir for {label}: {rel_bin!r}")
    return dest


def ensure_archive(label: str, archive_name: str, url: str, expected_sha: str) -> Path:
    if not HEX64.match(expected_sha or ""):
        fail(f"invalid archive_sha256 for {label}: {expected_sha!r}")
    if not archive_name or not SAFE_SUBDIR.match(archive_name) or archive_name in (".", ".."):
        fail(f"unsafe archive_name for {label}: {archive_name!r}")
    arc_dir = cache_root / "_archives"
    arc_path = arc_dir / archive_name
    if not arc_path.is_file():
        if offline:
            fail(f"offline cache missing archive for {label}: {arc_path}")
        if not url or not url.startswith("https://"):
            fail(f"invalid archive_url for {label}: {url!r}")
        arc_dir.mkdir(parents=True, exist_ok=True)
        part = arc_dir / f"{archive_name}.{os.getpid()}.part"
        proc = subprocess.run(
            ["curl", "-fsSL", "--retry", "4", "--retry-delay", "2", "--http1.1", "-o", str(part), url],
            capture_output=True,
            text=True,
        )
        if proc.returncode != 0:
            fail(f"download failed for {label} from {url}: {proc.stderr.strip()}")
        actual_dl = sha256_file(part)
        if actual_dl != expected_sha:
            fail(
                f"archive hash mismatch for {label}: expected {expected_sha}, observed {actual_dl} "
                f"(archive not unpacked)"
            )
        part.rename(arc_path)
        return arc_path

    actual = sha256_file(arc_path)
    if actual != expected_sha:
        fail(
            f"archive hash mismatch for {label}: expected {expected_sha}, observed {actual} "
            f"(archive not unpacked)"
        )
    return arc_path


def unpack_archive(label: str, arc_path: Path, fmt: str, target_dir: Path) -> None:
    target_dir.mkdir(parents=True, exist_ok=True)
    if fmt == "tar.gz":
        subprocess.run(["tar", "-xzf", str(arc_path), "-C", str(target_dir)], check=True)
    elif fmt == "tar.xz":
        subprocess.run(["tar", "-xJf", str(arc_path), "-C", str(target_dir)], check=True)
    elif fmt == "zip-mac":
        subprocess.run(["ditto", "-x", "-k", str(arc_path), str(target_dir)], check=True)
    elif fmt == "zip":
        subprocess.run(["unzip", "-q", "-o", str(arc_path), "-d", str(target_dir)], check=True)
    elif fmt == "dmg-mac":
        if host_platform != "macos-arm64":
            fail(f"cannot unpack macOS DMG for {label} on host {host_platform}")
        mnt = cache_root / "_mnt" / f"{target_dir.name}-{os.getpid()}-{int(time.time() * 1000)}"
        mnt.mkdir(parents=True, exist_ok=True)
        attach = subprocess.run(
            ["hdiutil", "attach", "-nobrowse", "-readonly", "-noverify", "-mountpoint", str(mnt), str(arc_path)],
            capture_output=True,
            text=True,
        )
        if attach.returncode != 0:
            fail(f"hdiutil attach failed for {label}: {attach.stderr.strip()}")
        try:
            app_src = mnt / "Firefox.app"
            if not app_src.exists():
                fail(f"Firefox.app missing inside mounted DMG for {label}")
            subprocess.run(["ditto", str(app_src), str(target_dir / "Firefox.app")], check=True)
        finally:
            subprocess.run(["hdiutil", "detach", "-quiet", str(mnt)], check=False)
    else:
        fail(f"unsupported archive_format for {label}: {fmt!r}")


def mark_readonly(path: Path) -> None:
    try:
        os.chmod(path, 0o444 if path.is_file() else 0o555)
    except OSError:
        pass


def verify_version(label: str, bin_path: Path, expected_substr: str) -> str:
    if platform != host_platform:
        return "cross-platform-unexecuted"
    proc = subprocess.run([str(bin_path), "--version"], capture_output=True, text=True, timeout=10)
    if proc.returncode != 0:
        fail(f"failed executing {bin_path} --version for {label}: exit {proc.returncode} {proc.stderr.strip()}")
    out = (proc.stdout or proc.stderr or "").strip()
    if expected_substr and expected_substr not in out:
        fail(f"version drift for {label}: expected substring {expected_substr!r}, observed {out!r}")
    return out


with lock_path.open("rb") as fh:
    lock = tomllib.load(fh)

node_tbl = lock.get("node") or {}
node_ver = str(node_tbl.get("version", ""))
node_sha = str((node_tbl.get("sha256") or {}).get(platform, ""))
node_arc_sha = str((node_tbl.get("archive_sha256") or {}).get(platform, ""))
node_arc_name = str((node_tbl.get("archive_name") or {}).get(platform, ""))
node_arc_fmt = str((node_tbl.get("archive_format") or {}).get(platform, ""))
node_arc_url = str((node_tbl.get("archive_url") or {}).get(platform, ""))
node_subdir = str((node_tbl.get("cache_subdir") or {}).get(platform, ""))
node_rel_bin = str((node_tbl.get("cache_binary") or {}).get(platform, ""))

if not HEX64.match(node_sha):
    fail(f"invalid binary sha256 for node ({platform}): {node_sha!r}")

node_label = f"node ({platform})"
ensure_archive(node_label, node_arc_name, node_arc_url, node_arc_sha)
node_dir = safe_subdir_path(node_subdir, node_label)
node_bin = safe_rel_binary(node_dir, node_rel_bin, node_label)
node_manifest = node_dir / "verified.json"

if not node_bin.is_file():
    if offline:
        fail(f"offline cache missing binary for {node_label}: {node_bin}")
    stage_dir = cache_root / f".stage-{node_subdir}-{os.getpid()}-{int(time.time() * 1000)}"
    unpack_archive(node_label, cache_root / "_archives" / node_arc_name, node_arc_fmt, stage_dir)
    staged_bin = safe_rel_binary(stage_dir, node_rel_bin, node_label)
    if not staged_bin.is_file():
        fail(f"unpacked archive missing expected binary for {node_label}: {node_rel_bin}")
    actual_node = sha256_file(staged_bin)
    if actual_node != node_sha:
        fail(f"binary hash mismatch for {node_label}: expected {node_sha}, observed {actual_node}")
    stage_dir.rename(node_dir)

actual_node = sha256_file(node_bin)
if actual_node != node_sha:
    fail(f"binary hash mismatch for {node_label}: expected {node_sha}, observed {actual_node}")
node_ver_out = verify_version(node_label, node_bin, node_ver)
if not node_manifest.is_file():
    if offline:
        fail(f"offline verification failed: staging manifest missing at {node_manifest} (run tools/browsers/fetch.sh once to stage)")
    try:
        os.chmod(node_dir, 0o755)
    except OSError:
        pass
    node_manifest.write_text(
        json.dumps(
            {
                "tool": "node",
                "version": node_ver,
                "platform": platform,
                "archive_sha256": node_arc_sha,
                "binary_path": str(node_bin),
                "binary_sha256": actual_node,
            },
            indent=2,
        )
        + "\n",
        encoding="utf-8",
    )
    mark_readonly(node_manifest)
    mark_readonly(node_dir)
print(
    json.dumps(
        {
            "tool": "node",
            "version": node_ver,
            "platform": platform,
            "status": "verified",
            "archive_sha256": node_arc_sha,
            "binary_sha256": actual_node,
            "version_output": node_ver_out,
            "offline": offline,
        }
    )
)

rows = [b for b in (lock.get("browser") or []) if b.get("platform") == platform]
families = {str(b.get("family", "")) for b in rows}
if len(rows) < 2 or not {"chromium", "gecko"}.issubset(families):
    fail(
        f"expected both chromium and gecko browser entries for platform {platform}, "
        f"found {len(rows)} ({sorted(families)})"
    )

for row in rows:
    name = str(row.get("name", ""))
    family = str(row.get("family", ""))
    ver = str(row.get("version", ""))
    status = str(row.get("status", ""))
    label = f"{name} ({platform})"
    if status != "available":
        fail(f"browser {label} is not available in lock (status={status!r})")
    arc_sha = str(row.get("archive_sha256", ""))
    bin_sha = str(row.get("binary_sha256", ""))
    drv = row.get("driver") or {}
    drv_sha = str(drv.get("sha256", ""))
    if not HEX64.match(arc_sha):
        fail(f"invalid archive_sha256 for {label}: {arc_sha!r}")
    if not HEX64.match(bin_sha):
        fail(f"invalid binary_sha256 for {label}: {bin_sha!r}")
    if not HEX64.match(drv_sha):
        fail(f"invalid driver.sha256 for {label}: {drv_sha!r}")

    arc_name = str(row.get("archive_name", ""))
    arc_fmt = str(row.get("archive_format", ""))
    arc_url = str(row.get("archive_url", ""))
    subdir = str(row.get("cache_subdir", ""))
    rel_bin = str(row.get("cache_binary", ""))

    arc_path = ensure_archive(label, arc_name, arc_url, arc_sha)
    cache_dir = safe_subdir_path(subdir, label)
    bin_path = safe_rel_binary(cache_dir, rel_bin, label)
    manifest_path = cache_dir / "verified.json"

    if not bin_path.is_file():
        if offline:
            fail(f"offline cache missing binary for {label}: {bin_path}")
        stage_dir = cache_root / f".stage-{subdir}-{os.getpid()}-{int(time.time() * 1000)}"
        unpack_archive(label, arc_path, arc_fmt, stage_dir)
        staged_bin = safe_rel_binary(stage_dir, rel_bin, label)
        if not staged_bin.is_file():
            fail(f"unpacked archive missing expected binary for {label}: {rel_bin}")
        actual_bin = sha256_file(staged_bin)
        if actual_bin != bin_sha:
            fail(f"binary hash mismatch for {label}: expected {bin_sha}, observed {actual_bin}")
        stage_dir.rename(cache_dir)

    actual_bin = sha256_file(bin_path)
    if actual_bin != bin_sha:
        fail(f"binary hash mismatch for {label}: expected {bin_sha}, observed {actual_bin}")

    driver_bin = Path(drv["path"]) if drv.get("path") else node_bin
    if not driver_bin.is_file():
        fail(f"driver binary missing for {label}: {driver_bin}")
    actual_drv = sha256_file(driver_bin)
    if actual_drv != drv_sha:
        fail(f"driver hash mismatch for {label}: expected {drv_sha}, observed {actual_drv}")

    ver_out = verify_version(label, bin_path, ver)
    if not manifest_path.is_file():
        if offline:
            fail(f"offline verification failed: staging manifest missing at {manifest_path} (run tools/browsers/fetch.sh once to stage)")
        try:
            os.chmod(cache_dir, 0o755)
        except OSError:
            pass
        manifest_path.write_text(
            json.dumps(
                {
                    "name": name,
                    "family": family,
                    "version": ver,
                    "platform": platform,
                    "archive_sha256": arc_sha,
                    "binary_path": str(bin_path),
                    "binary_sha256": actual_bin,
                    "driver": {**drv, "binary_path": str(driver_bin)},
                },
                indent=2,
            )
            + "\n",
            encoding="utf-8",
        )
        mark_readonly(manifest_path)
        mark_readonly(cache_dir)

    print(
        json.dumps(
            {
                "browser": name,
                "family": family,
                "version": ver,
                "platform": platform,
                "status": "verified",
                "archive_sha256": arc_sha,
                "binary_sha256": actual_bin,
                "driver_sha256": actual_drv,
                "version_output": ver_out,
                "offline": offline,
            }
        )
    )
PY
