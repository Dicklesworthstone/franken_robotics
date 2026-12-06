#!/usr/bin/env bash
set -euo pipefail

usage() {
  printf '%s\n' 'Usage: run_demo.sh [--port N] [--wm-mode auto|nexar-hf|synthetic] [--bridge-bin PATH] [--no-open]'
}

demo_dir=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
repo_root=$(cd -- "$demo_dir/../.." && pwd)
envelope="$repo_root/scripts/lib/envelope.sh"
port=18795
wm_mode=auto
bridge_bin=''
open_browser=true

while (( $# > 0 )); do
  case "$1" in
    --port|--wm-mode|--bridge-bin)
      if (( $# < 2 )) || [[ -z $2 || $2 == --* ]]; then
        printf '%s needs a value\n' "$1" >&2
        exit 2
      fi
      case "$1" in
        --port) port=$2 ;;
        --wm-mode) wm_mode=$2 ;;
        --bridge-bin) bridge_bin=$2 ;;
      esac
      shift 2
      ;;
    --no-open) open_browser=false; shift ;;
    -h|--help) usage; exit 0 ;;
    *) printf 'Unknown option %s\n' "$1" >&2; usage >&2; exit 2 ;;
  esac
done

if ! command -v node >/dev/null || ! node -e 'process.exit(Number(process.versions.node.split(".")[0]) < 20 ? 1 : 0)'; then
  printf '%s\n' 'Node.js 20 or newer is required.' >&2
  exit 1
fi
if ! node -e 'const port = process.argv[1]; process.exit(/^\d+$/.test(port) && Number(port) <= 65535 ? 0 : 1)' -- "$port"; then
  printf '%s\n' '--port must be 0 through 65535' >&2
  exit 2
fi
case "$wm_mode" in
  auto|nexar-hf|synthetic) ;;
  *) printf '%s\n' '--wm-mode must be auto, nexar-hf, or synthetic' >&2; exit 2 ;;
esac

if [[ -z $bridge_bin ]]; then
  target_dir=$("$envelope" target-dir frob-kitchen-bridge)
  for candidate in "$target_dir/debug/examples/kitchen_bridge" /tmp/frob-kitchen-bridge/debug/examples/kitchen_bridge; do
    if [[ -x $candidate ]] && node "$demo_dir/server.mjs" --check-bridge-bin "$candidate" >/dev/null 2>&1; then
      bridge_bin=$candidate
      break
    fi
  done
  if [[ -z $bridge_bin && $(uname -s) == Darwin && -x "$demo_dir/remote_bridge_exec.sh" ]]; then
    for candidate in \
      "$target_dir/x86_64-unknown-linux-gnu/debug/examples/kitchen_bridge" \
      "$target_dir/debug/examples/kitchen_bridge" \
      /tmp/frob-kitchen-bridge/x86_64-unknown-linux-gnu/debug/examples/kitchen_bridge \
      /tmp/frob-kitchen-bridge/debug/examples/kitchen_bridge; do
      if [[ -f $candidate ]] && LC_ALL=C file -bL -- "$candidate" | grep -q 'ELF 64-bit .*x86-64'; then
        export KITCHEN_BRIDGE_ELF="$candidate"
        bridge_bin="$demo_dir/remote_bridge_exec.sh"
        break
      fi
    done
  fi
  if [[ -z $bridge_bin ]]; then
    host_target=$(cd -- "$repo_root" && rustc -vV | sed -n 's/^host: //p')
    if [[ -z $host_target ]]; then
      printf '%s\n' 'Could not determine the Rust target for this host.' >&2
      exit 1
    fi
    if [[ $(uname -s) == Darwin ]] && command -v rch >/dev/null && \
       rch diagnose "cargo build --offline -j 1 -p frob-worldmodel --example kitchen_bridge --features kitchen-demo --target $host_target" 2>&1 | grep -q 'Result: No worker selected'; then
      # No healthy Darwin rch worker available; build Linux x86-64 ELF via rch and run via SSH bridge.
      elf_bin="$target_dir/debug/examples/kitchen_bridge"
      (
        cd -- "$repo_root" || exit
        "$envelope" disk-preflight "$(dirname -- "$target_dir")" 4
        "$envelope" run --class E0 --cores 1 --wall-s 1800 -- \
          env CARGO_TARGET_DIR="$target_dir" RCH_ALLOW_FOREIGN_ARTIFACTS=1 rch exec --require-remote -- \
          cargo build --offline -j 1 -p frob-worldmodel --example kitchen_bridge --features kitchen-demo
      )
      export KITCHEN_BRIDGE_ELF="$elf_bin"
      bridge_bin="$demo_dir/remote_bridge_exec.sh"
    else
      bridge_bin="$target_dir/$host_target/debug/examples/kitchen_bridge"
      if [[ ! -x $bridge_bin ]] || ! node "$demo_dir/server.mjs" --check-bridge-bin "$bridge_bin"; then
        (
          cd -- "$repo_root" || exit
          "$envelope" disk-preflight "$(dirname -- "$target_dir")" 4
          "$envelope" run --class E0 --cores 1 --wall-s 1800 -- \
            env CARGO_TARGET_DIR="$target_dir" rch exec --require-remote -- \
            cargo build --offline -j 1 -p frob-worldmodel --example kitchen_bridge --features kitchen-demo --target "$host_target"
        )
      fi
    fi
  fi
fi
node "$demo_dir/server.mjs" --check-bridge-bin "$bridge_bin"

args=(--port "$port" --wm-mode "$wm_mode" --bridge-bin "$bridge_bin")
if [[ $open_browser == true ]]; then
  args+=(--open)
fi
exec "$envelope" run --class E0 --wall-s 3600 -- node "$demo_dir/server.mjs" "${args[@]}"
