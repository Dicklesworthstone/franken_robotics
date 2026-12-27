#!/usr/bin/env bash
set -euo pipefail

# Runs the rch-compiled Linux ELF kitchen_bridge binary on a reachable Linux
# worker over a single persistent stdin/stdout SSH stream when no macOS rch
# worker is available to emit a Mach-O binary. Zero cargo is ever invoked here.

resolve_local_elf() {
  if [[ -n ${KITCHEN_BRIDGE_ELF:-} && -f ${KITCHEN_BRIDGE_ELF} ]]; then
    printf '%s\n' "$KITCHEN_BRIDGE_ELF"
    return 0
  fi
  local base="${RCH_TARGET_BASE:-${TMPDIR:-/tmp}}"
  local cand
  for cand in \
    "$base/frob-kitchen-bridge/x86_64-unknown-linux-gnu/debug/examples/kitchen_bridge" \
    "$base/frob-kitchen-bridge/debug/examples/kitchen_bridge" \
    "$base/frob-kitchen-bridge/release/examples/kitchen_bridge" \
    "/tmp/frob-kitchen-bridge/x86_64-unknown-linux-gnu/debug/examples/kitchen_bridge" \
    "/tmp/frob-kitchen-bridge/debug/examples/kitchen_bridge" \
    "/tmp/frob-kitchen-bridge/release/examples/kitchen_bridge"; do
    if [[ -f $cand ]]; then
      printf '%s\n' "$cand"
      return 0
    fi
  done
  return 1
}

local_elf=''
local_elf=$(resolve_local_elf || true)

remote_host="${KITCHEN_BRIDGE_SSH:-}"
[[ ${USER:-agent} =~ ^[a-zA-Z0-9_.-]+$ ]] || { printf 'Invalid bridge cache owner\n' >&2; exit 1; }
remote_bin="/tmp/frob_kitchen_bridge_${USER:-agent}"
hosts=(ubuntu@194.140.197.98 root@109.205.181.92 root@38.242.209.154 root@212.90.121.76 root@38.242.134.66)

if [[ -n $local_elf ]]; then
  if ! LC_ALL=C file -bL -- "$local_elf" | grep -q 'ELF 64-bit .*x86-64'; then
    printf 'remote_bridge_exec.sh: expected Linux x86-64 ELF at %s\n' "$local_elf" >&2
    exit 1
  fi
  if [[ -z $remote_host ]]; then
    for candidate_host in "${hosts[@]}"; do
      if ssh -n -T -o BatchMode=yes -o ConnectTimeout=3 "$candidate_host" "true" >/dev/null 2>&1; then
        remote_host="$candidate_host"
        break
      fi
    done
  fi
  if [[ -z $remote_host ]]; then
    printf 'remote_bridge_exec.sh: no reachable SSH Linux worker (set KITCHEN_BRIDGE_SSH)\n' >&2
    exit 1
  fi
  local_sha=$(shasum -a 256 "$local_elf" | awk '{print $1}')
  remote_sha=$(ssh -n -T -o BatchMode=yes -o ConnectTimeout=5 "$remote_host" "sha256sum '$remote_bin' 2>/dev/null | awk '{print \$1}'" || true)
  if [[ $local_sha != "$remote_sha" || -z $local_sha ]]; then
    remote_tmp="${remote_bin}.uploading.$$"
    scp -q -o BatchMode=yes -o ConnectTimeout=5 "$local_elf" "${remote_host}:${remote_tmp}"
    ssh -n -T -o BatchMode=yes -o ConnectTimeout=5 "$remote_host" "chmod 0755 '$remote_tmp' && mv -f '$remote_tmp' '$remote_bin'"
  fi
else
  # Locate an already-built binary inside a reachable worker's rch pool target directory.
  if [[ -n $remote_host ]]; then
    hosts=("$remote_host")
  fi
  cached_bin=$remote_bin
  remote_bin=''
  for candidate_host in "${hosts[@]}"; do
    found=$(ssh -T -o BatchMode=yes -o ConnectTimeout=3 "$candidate_host" bash -s -- "$cached_bin" <<'REMOTE' || true
cached=$1
if [[ -f $cached && -x $cached && -O $cached && ! -L $cached ]]; then
  printf '%s\n' "$cached"
else
  ls -1t /data/projects/franken_robotics/.rch-target-*-pool-*/debug/examples/kitchen_bridge 2>/dev/null | head -n 1
fi
REMOTE
)
    if [[ -n $found ]]; then
      remote_host="$candidate_host"
      remote_bin="$found"
      break
    fi
  done
  if [[ -z $remote_host || -z $remote_bin ]]; then
    printf 'remote_bridge_exec.sh: no local ELF kitchen_bridge and none found on candidate Linux workers\n' >&2
    exit 1
  fi
fi

# Rewrite macOS /Users/.../frankensim paths cleanly to remote /data/projects/frankensim if present.
forward_args=()
while (( $# > 0 )); do
  case "$1" in
    --site-metadata|--scene3d)
      flag="$1"
      val="${2:-}"
      shift 2 || break
      if [[ $val == */assets/kitchens/* ]]; then
        rel="${val#*/assets/kitchens/}"
        forward_args+=("$flag" "/data/projects/frankensim/assets/kitchens/$rel")
      else
        forward_args+=("$flag" "$val")
      fi
      ;;
    *)
      forward_args+=("$1")
      shift
      ;;
  esac
done

exec ssh -T -o BatchMode=yes -o ConnectTimeout=5 -o ServerAliveInterval=15 "$remote_host" \
  "$remote_bin" "${forward_args[@]}"
