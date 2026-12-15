#!/usr/bin/env bash
# Attached exit-review check `close-audit` (N38b-03 / N40-05 §5a, GATE-GAUNT-01).
#
# Contract:
#   scripts/exit/close-audit.sh <M0..M8> [--root <dir>] [--export <path>] \
#     [--logs <dir>] [--receipts <dir>] [--out <path>] [--json]
#
# Runs `frob-conformance`'s close audit over the tracker's exported issue file and
# per-bead logs, writes `target/gauntlet/close_audit.json` (or `--out`), and prints
# the N40-05 §5a attached-check JSON (`{blocks, check, milestone, report_path, section,
# warnings}`). Exits 0 whenever the check ran (blocks are reported in `blocks[]`;
# non-zero exit means `export-format-unreadable`, I/O error, or invocation error).
#
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (AGENTS.md Rule 6).

set -euo pipefail

if [ $# -lt 1 ]; then
  echo "usage: scripts/exit/close-audit.sh <M0..M8> [--root <dir>] [--export <path>] [--logs <dir>] [--receipts <dir>] [--out <path>] [--json]" >&2
  exit 2
fi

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

ROOT="${REPO_ROOT}"
EXPORT_PATH=""
LOGS_DIR=""
RECEIPTS_DIR=""
OUT_PATH=""

while [ $# -gt 0 ]; do
  case "$1" in
    --root)
      [ $# -ge 2 ] || { echo "close-audit: --root requires a path" >&2; exit 2; }
      ROOT="$2"
      shift 2
      ;;
    --export)
      [ $# -ge 2 ] || { echo "close-audit: --export requires a path" >&2; exit 2; }
      EXPORT_PATH="$2"
      shift 2
      ;;
    --logs)
      [ $# -ge 2 ] || { echo "close-audit: --logs requires a directory" >&2; exit 2; }
      LOGS_DIR="$2"
      shift 2
      ;;
    --receipts)
      [ $# -ge 2 ] || { echo "close-audit: --receipts requires a directory" >&2; exit 2; }
      RECEIPTS_DIR="$2"
      shift 2
      ;;
    --out)
      [ $# -ge 2 ] || { echo "close-audit: --out requires a path" >&2; exit 2; }
      OUT_PATH="$2"
      shift 2
      ;;
    --json)
      shift
      ;;
    *)
      echo "close-audit: unknown argument '$1'" >&2
      exit 2
      ;;
  esac
done

export FROB_CLOSE_AUDIT_ROOT="${ROOT}"
export FROB_CLOSE_AUDIT_ATTACHED_MILESTONE="${MILESTONE}"
export FROB_CLOSE_AUDIT_FAIL_ON_FINDINGS=0
[ -n "${EXPORT_PATH}" ] && export FROB_CLOSE_AUDIT_EXPORT="${EXPORT_PATH}"
[ -n "${LOGS_DIR}" ] && export FROB_CLOSE_AUDIT_LOGS="${LOGS_DIR}"
[ -n "${RECEIPTS_DIR}" ] && export FROB_CLOSE_AUDIT_RECEIPTS="${RECEIPTS_DIR}"
[ -n "${OUT_PATH}" ] && export FROB_CLOSE_AUDIT_OUT="${OUT_PATH}"

exec cargo test --manifest-path "${REPO_ROOT}/Cargo.toml" --quiet --offline \
  -p frob-conformance --test close_audit -- --ignored audit --exact --nocapture
