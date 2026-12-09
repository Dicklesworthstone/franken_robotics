#!/usr/bin/env bash
# Fetch/stage and SHA-256 verify pinned headless browser builds from tools/browsers.lock (N32b-44).
# Development-only tool: writes strictly under target/browsers/, never installs system-wide, never deletes files.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../.." && pwd -P)"
LOCK_FILE="${REPO_ROOT}/tools/browsers.lock"
OFFLINE=0
PLATFORM=""
LOCK_OVERRIDE=""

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
      LOCK_OVERRIDE="$2"
      shift 2
      ;;
    -h|--help)
      printf 'usage: tools/browsers/fetch.sh [--offline] [--platform macos-arm64|linux-x86_64] [--lock PATH]\n'
      exit 0
      ;;
    *)
      printf 'tools/browsers/fetch.sh: unknown argument: %s\n' "$1" >&2
      exit 2
      ;;
  esac
done

if [ -n "${LOCK_OVERRIDE}" ]; then
  LOCK_FILE="${LOCK_OVERRIDE}"
fi

if [ ! -f "${LOCK_FILE}" ]; then
  printf 'tools/browsers/fetch.sh: lock file missing: %s\n' "${LOCK_FILE}" >&2
  exit 1
fi

if [ -z "${PLATFORM}" ]; then
  UNAME_S="$(uname -s)"
  UNAME_M="$(uname -m)"
  if [ "${UNAME_S}" = "Darwin" ] && [ "${UNAME_M}" = "arm64" ]; then
    PLATFORM="macos-arm64"
  elif [ "${UNAME_S}" = "Linux" ] && [ "${UNAME_M}" = "x86_64" ]; then
    PLATFORM="linux-x86_64"
  else
    printf 'tools/browsers/fetch.sh: unsupported platform %s-%s\n' "${UNAME_S}" "${UNAME_M}" >&2
    exit 1
  fi
fi

exec node --input-type=module - "${REPO_ROOT}" "${LOCK_FILE}" "${PLATFORM}" "${OFFLINE}" << 'NODE'
import fs from 'node:fs';
import path from 'node:path';
import crypto from 'node:crypto';
import { spawnSync } from 'node:child_process';

const [repoRoot, lockPath, platform, offlineStr] = process.argv.slice(2);
const offline = offlineStr === '1';

function sha256File(filePath) {
  const h = crypto.createHash('sha256');
  const fd = fs.openSync(filePath, 'r');
  try {
    const buf = Buffer.allocUnsafe(1024 * 1024);
    while (true) {
      const n = fs.readSync(fd, buf, 0, buf.length, null);
      if (n === 0) break;
      h.update(buf.subarray(0, n));
    }
  } finally {
    fs.closeSync(fd);
  }
  return h.digest('hex');
}

function parseBrowsersLock(text) {
  const browsers = [];
  let nodeTbl = {};
  let section = null;
  let cur = null;
  for (const rawLine of text.split(/\r?\n/)) {
    const line = rawLine.trim();
    if (!line || line.startsWith('#')) continue;
    if (line === '[[browser]]') {
      if (cur) browsers.push(cur);
      cur = {};
      section = 'browser';
      continue;
    }
    const hdr = line.match(/^\[([a-zA-Z0-9_.-]+)\]$/);
    if (hdr) {
      if (cur) { browsers.push(cur); cur = null; }
      section = hdr[1];
      continue;
    }
    const kv = line.match(/^([a-zA-Z0-9_]+)\s*=\s*(.+)$/);
    if (!kv) continue;
    const [, k, vRaw] = kv;
    let val = vRaw.trim();
    if (val.startsWith('"') && val.endsWith('"')) {
      val = val.slice(1, -1);
    } else if (val.startsWith('{') && val.endsWith('}')) {
      const inner = val.slice(1, -1).trim();
      const obj = {};
      for (const part of inner.split(',')) {
        const m = part.trim().match(/^"?([a-zA-Z0-9_-]+)"?\s*=\s*"([^"]*)"$/);
        if (m) obj[m[1]] = m[2];
      }
      val = obj;
    }
    if (section === 'browser' && cur) cur[k] = val;
    else if (section === 'node') nodeTbl[k] = val;
  }
  if (cur) browsers.push(cur);
  return { browsers, node: nodeTbl };
}

const lockText = fs.readFileSync(lockPath, 'utf8');
const lock = parseBrowsersLock(lockText);

const HEX64 = /^[0-9a-f]{64}$/;
let unavailable = 0;

const nodeExpected = lock.node?.sha256?.[platform];
const nodePath = lock.node?.binary_path || process.execPath;
if (!nodeExpected || nodeExpected === 'unavailable') {
  console.log(JSON.stringify({ tool: 'node', platform, status: 'unavailable' }));
  unavailable += 1;
} else if (!HEX64.test(nodeExpected)) {
  console.error(`invalid sha256 digest for node (${platform}): ${nodeExpected}`);
  process.exit(1);
} else {
  if (!fs.existsSync(nodePath)) {
    console.error(`node binary missing (${platform}): ${nodePath}`);
    process.exit(1);
  }
  const nodeActual = sha256File(nodePath);
  if (nodeActual !== nodeExpected) {
    console.error(`hash mismatch for node (${platform}): expected ${nodeExpected}, observed ${nodeActual}`);
    process.exit(1);
  }
  console.log(JSON.stringify({ tool: 'node', platform, status: 'verified', sha256: nodeActual }));
}

const rows = lock.browsers.filter((b) => b.platform === platform);
if (rows.length === 0) {
  console.error(`no browser entries for platform ${platform}`);
  process.exit(1);
}

for (const row of rows) {
  if (row.status === 'unavailable') {
    console.log(JSON.stringify({ browser: row.name, platform, status: 'unavailable', reason: row.unavailable_reason || '' }));
    unavailable += 1;
    continue;
  }
  if (row.status !== 'available') {
    console.error(`invalid status for ${row.name} (${platform}): ${row.status || '<missing>'}`);
    process.exit(1);
  }
  if (!row.binary_sha256 || !HEX64.test(row.binary_sha256)) {
    console.error(`invalid binary_sha256 for ${row.name} (${platform}): ${row.binary_sha256 || '<missing>'}`);
    process.exit(1);
  }
  if (!row.driver?.sha256 || !HEX64.test(row.driver.sha256)) {
    console.error(`invalid driver.sha256 for ${row.name} (${platform}): ${row.driver?.sha256 || '<missing>'}`);
    process.exit(1);
  }
  const rawSubdir = row.cache_subdir || `${row.name}-${row.version}-${platform}`;
  if (!/^[A-Za-z0-9._-]+$/.test(rawSubdir) || rawSubdir === '.' || rawSubdir === '..') {
    console.error(`unsafe cache_subdir for ${row.name} (${platform}): ${rawSubdir}`);
    process.exit(1);
  }
  const browsersRoot = path.resolve(repoRoot, 'target', 'browsers');
  const cacheDir = path.resolve(browsersRoot, rawSubdir);
  if (!cacheDir.startsWith(browsersRoot + path.sep)) {
    console.error(`cache_subdir escapes target/browsers for ${row.name} (${platform}): ${rawSubdir}`);
    process.exit(1);
  }
  const manifestPath = path.join(cacheDir, 'verified.json');
  const srcPath = row.binary_path;

  if (!srcPath || !fs.existsSync(srcPath)) {
    if (offline) {
      console.error(`offline cache missing binary for ${row.name} (${platform}): ${srcPath}`);
      process.exit(1);
    }
    console.error(`source binary missing for ${row.name} (${platform}): ${srcPath}`);
    process.exit(1);
  }
  const actualSha = sha256File(srcPath);
  if (actualSha !== row.binary_sha256) {
    console.error(`hash mismatch for ${row.name} (${platform}): expected ${row.binary_sha256}, observed ${actualSha}`);
    process.exit(1);
  }
  const driverPath = row.driver?.path || nodePath;
  if (!fs.existsSync(driverPath)) {
    console.error(`driver binary missing for ${row.name} (${platform}): ${driverPath}`);
    process.exit(1);
  }
  const driverSha = sha256File(driverPath);
  if (driverSha !== row.driver.sha256) {
    console.error(`driver hash mismatch for ${row.name} (${platform}): expected ${row.driver.sha256}, observed ${driverSha}`);
    process.exit(1);
  }
  const verProc = spawnSync(srcPath, ['--version'], { encoding: 'utf8', timeout: 5000 });
  if (verProc.error || verProc.status !== 0) {
    console.error(`failed executing ${srcPath} --version: ${verProc.error ? verProc.error.message : `exit ${verProc.status}`}`);
    process.exit(1);
  }
  const verOut = (verProc.stdout || '').trim();
  if (row.version && !verOut.includes(row.version)) {
    console.error(`version drift for ${row.name} (${platform}): expected substring ${row.version}, observed ${verOut}`);
    process.exit(1);
  }
  if (!offline && !fs.existsSync(manifestPath)) {
    fs.mkdirSync(cacheDir, { recursive: true });
    fs.writeFileSync(manifestPath, JSON.stringify({
      name: row.name,
      family: row.family,
      version: row.version,
      platform,
      binary_path: srcPath,
      binary_sha256: actualSha,
      driver: row.driver,
    }, null, 2) + '\n');
    try { fs.chmodSync(manifestPath, 0o444); } catch {}
    try { fs.chmodSync(cacheDir, 0o555); } catch {}
  } else if (offline && !fs.existsSync(manifestPath)) {
    console.error(`offline verification failed: staging manifest missing at ${manifestPath} (run tools/browsers/fetch.sh once to stage)`);
    process.exit(1);
  }
  console.log(JSON.stringify({
    browser: row.name,
    family: row.family,
    version: row.version,
    platform,
    status: 'verified',
    binary_sha256: actualSha,
    cache_dir: cacheDir,
  }));
}

if (unavailable > 0) {
  console.error(`fail-closed: ${unavailable} pinned tool/browser entry(s) unavailable for platform ${platform}`);
  process.exit(1);
}
NODE
