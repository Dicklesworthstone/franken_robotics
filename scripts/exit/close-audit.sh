#!/usr/bin/env bash
# Attached exit-review check `close-audit` (N38b-03 / N40-05 §5a, GATE-GAUNT-01).
#
# Contract:
#   scripts/exit/close-audit.sh <M0..M8> [--root <dir>] [--export <path>] \
#     [--logs <dir>] [--receipts <dir>] [--out <path>] [--json] [--fail-on-findings]
#
# Thin wrapper over `cargo run -p frob-conformance --example close_audit -- ...`
# (or a prebuilt binary pointed to by FROB_CLOSE_AUDIT_BIN for fast scratch-root tests).
# Runs `frob-conformance`'s close audit over the tracker's exported issue file and
# per-bead logs, writes `target/gauntlet/close_audit.json` (or `--out`), and prints
# pure canonical N40-05 §5a attached-check JSON (`{blocks, check, milestone, report_path,
# section, warnings}`) when given `--json` (or the Markdown section without `--json`).
# Exits 0 whenever the check ran (blocks are reported in `blocks[]`; non-zero exit
# means `export-format-unreadable`, I/O error, or invocation error).
#
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (AGENTS.md Rule 6).

set -euo pipefail

USAGE="usage: scripts/exit/close-audit.sh <M0..M8> [--root <dir>] [--export <path>] [--logs <dir>] [--receipts <dir>] [--out <path>] [--json] [--fail-on-findings]"

if [ $# -lt 1 ]; then
  echo "${USAGE}" >&2
  exit 2
fi

case "$1" in
  -h|--help)
    echo "${USAGE}"
    exit 0
    ;;
esac

MILESTONE="$1"
shift

case "${MILESTONE}" in
  M0|M1|M2|M3|M4|M5|M6|M7|M8) ;;
  *)
    echo "close-audit: invalid milestone '${MILESTONE}' (expected M0..M8)" >&2
    exit 2
    ;;
esac

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../.." && pwd -P)"

ROOT="${FROB_CLOSE_AUDIT_ROOT:-${REPO_ROOT}}"
EXPORT_PATH="${FROB_CLOSE_AUDIT_EXPORT:-}"
LOGS_DIR="${FROB_CLOSE_AUDIT_LOGS:-}"
RECEIPTS_DIR="${FROB_CLOSE_AUDIT_RECEIPTS:-}"
OUT_PATH="${FROB_CLOSE_AUDIT_OUT:-}"
JSON_MODE=0
FAIL_ON_FINDINGS=0

while [ $# -gt 0 ]; do
  case "$1" in
    -h|--help)
      echo "${USAGE}"
      exit 0
      ;;
    --root)
      [ $# -ge 2 ] && [ -n "$2" ] || { echo "close-audit: --root requires a path" >&2; exit 2; }
      ROOT="$2"
      shift 2
      ;;
    --export)
      [ $# -ge 2 ] && [ -n "$2" ] || { echo "close-audit: --export requires a path" >&2; exit 2; }
      EXPORT_PATH="$2"
      shift 2
      ;;
    --logs)
      [ $# -ge 2 ] && [ -n "$2" ] || { echo "close-audit: --logs requires a directory" >&2; exit 2; }
      LOGS_DIR="$2"
      shift 2
      ;;
    --receipts)
      [ $# -ge 2 ] && [ -n "$2" ] || { echo "close-audit: --receipts requires a directory" >&2; exit 2; }
      RECEIPTS_DIR="$2"
      shift 2
      ;;
    --out)
      [ $# -ge 2 ] && [ -n "$2" ] || { echo "close-audit: --out requires a path" >&2; exit 2; }
      OUT_PATH="$2"
      shift 2
      ;;
    --json)
      JSON_MODE=1
      shift
      ;;
    --fail-on-findings)
      FAIL_ON_FINDINGS=1
      shift
      ;;
    *)
      echo "close-audit: unknown argument '$1'" >&2
      exit 2
      ;;
  esac
done

ARGS=("${MILESTONE}" --root "${ROOT}")
[ -n "${EXPORT_PATH}" ] && ARGS+=(--export "${EXPORT_PATH}")
[ -n "${LOGS_DIR}" ] && ARGS+=(--logs "${LOGS_DIR}")
[ -n "${RECEIPTS_DIR}" ] && ARGS+=(--receipts "${RECEIPTS_DIR}")
[ -n "${OUT_PATH}" ] && ARGS+=(--out "${OUT_PATH}")
[ "${JSON_MODE}" -eq 1 ] && ARGS+=(--json)
[ "${FAIL_ON_FINDINGS}" -eq 1 ] && ARGS+=(--fail-on-findings)

if [ -n "${FROB_CLOSE_AUDIT_BIN:-}" ] && [ -x "${FROB_CLOSE_AUDIT_BIN}" ]; then
  exec "${FROB_CLOSE_AUDIT_BIN}" "${ARGS[@]}"
fi

exec cargo run --manifest-path "${REPO_ROOT}/Cargo.toml" --quiet --offline \
  -p frob-conformance --example close_audit -- "${ARGS[@]}"
