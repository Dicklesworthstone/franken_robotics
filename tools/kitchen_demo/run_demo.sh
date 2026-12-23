#!/usr/bin/env bash
set -euo pipefail

usage() {
  printf '%s\n' 'Usage: run_demo.sh [--port N] [--robot ID] [--menu minestrone|soup-and-broccoli] [--site-root PATH] [--no-open]' \
    'The catalog kitchen serves static assets and runs trained BADAS on the visitor device.' \
    'Research: add --native-bridge or --bridge-bin PATH and optionally --wm-mode nexar-hf|synthetic|auto and --wm-device auto|cpu|mps|cuda|cuda:N.'
}

demo_dir=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
repo_root=$(cd -- "$demo_dir/../.." && pwd)
envelope="$repo_root/scripts/lib/envelope.sh"
port=18795
wm_mode=''
wm_device=''
bridge_bin=''
web_kitchen=false
native_bridge=false
site_root=''
robot=''
menu=''
open_browser=true

while (( $# > 0 )); do
  case "$1" in
    --port|--wm-mode|--wm-device|--bridge-bin|--site-root|--robot|--menu)
      if (( $# < 2 )) || [[ -z $2 || $2 == --* ]]; then
        printf '%s needs a value\n' "$1" >&2
        exit 2
      fi
      case "$1" in
        --port) port=$2 ;;
        --wm-mode) wm_mode=$2 ;;
        --wm-device) wm_device=$2 ;;
        --bridge-bin) bridge_bin=$2; native_bridge=true ;;
        --site-root) site_root=$2 ;;
        --robot) robot=$2 ;;
        --menu) menu=$2 ;;
      esac
      shift 2
      ;;
    --web-kitchen) web_kitchen=true; shift ;;
    --native-bridge) native_bridge=true; shift ;;
    --no-open) open_browser=false; shift ;;
    -h|--help) usage; exit 0 ;;
    *) printf 'Unknown option %s\n' "$1" >&2; usage >&2; exit 2 ;;
  esac
done

if [[ $native_bridge == true && ( $web_kitchen == true || -n $site_root || -n $robot || -n $menu ) ]]; then
  printf '%s\n' 'Choose either the native bridge or the web kitchen options (--web-kitchen, --robot, --menu, --site-root).' >&2
  exit 2
fi
case "$menu" in
  ''|minestrone|soup-and-broccoli) ;;
  *) printf '%s\n' '--menu must be minestrone or soup-and-broccoli' >&2; exit 2 ;;
esac
if [[ $native_bridge == false && -n $wm_mode ]]; then
  printf '%s\n' '--wm-mode is only valid with the native research bridge' >&2
  exit 2
fi
if [[ $native_bridge == false && -n $wm_device ]]; then
  printf '%s\n' '--wm-device is only valid with the native research bridge' >&2
  exit 2
fi

if ! command -v node >/dev/null || ! node -e 'process.exit(Number(process.versions.node.split(".")[0]) < 20 ? 1 : 0)'; then
  printf '%s\n' 'Node.js 20 or newer is required.' >&2
  exit 1
fi
if ! node -e 'const port = process.argv[1]; process.exit(/^\d+$/.test(port) && Number(port) <= 65535 ? 0 : 1)' -- "$port"; then
  printf '%s\n' '--port must be 0 through 65535' >&2
  exit 2
fi
case "$wm_mode" in
  ''|auto|nexar-hf|synthetic) ;;
  *) printf '%s\n' '--wm-mode must be auto, nexar-hf, or synthetic' >&2; exit 2 ;;
esac
if [[ -n $wm_device ]]; then
  node --input-type=module -e 'import(process.argv[1]).then(m => m.validateBadasDevice(process.argv[2])).catch(error => {console.error(error.message); process.exitCode = 2;})' \
    "$demo_dir/badas_pipe.mjs" "$wm_device"
fi

args=(--port "$port")
if [[ $native_bridge == true ]]; then args+=(--wm-mode "${wm_mode:-auto}"); fi
if [[ -n $wm_device ]]; then args+=(--wm-device "$wm_device"); fi
if [[ $open_browser == true ]]; then
  args+=(--open)
fi
if [[ $native_bridge == false ]]; then
  args+=(--web-kitchen)
  if [[ -n $robot ]]; then args+=(--robot "$robot"); fi
  if [[ -n $menu ]]; then args+=(--menu "$menu"); fi
  if [[ -z $site_root ]]; then
    web_dir="$repo_root/web"
    site_root="$web_dir/out"
    entry="$site_root/kitchen/index.html"
    if [[ ! -f $entry || $repo_root/COMPREHENSIVE_PLAN_FOR_FRANKEN_ROBOTICS.md -nt $entry ||
          $web_dir/package.json -nt $entry || $web_dir/bun.lock -nt $entry ||
          $demo_dir/package_browser_checkpoint.mjs -nt $entry || $demo_dir/badas_browser_parts.sha256 -nt $entry ||
          $demo_dir/quantize_browser_badas.mjs -nt $entry ]] ||
       [[ -n $(find "$web_dir/src" "$web_dir/static" "$web_dir/media" -type f -newer "$entry" -print -quit) ]]; then
      if ! command -v bun >/dev/null || [[ ! -x $web_dir/node_modules/.bin/pagefind ]]; then
        printf '%s\n' 'Install the site dependencies with bun install --frozen-lockfile in web/, or pass --site-root with a built site.' >&2
        exit 1
      fi
      "$envelope" disk-preflight "${BIG_SCRATCH:-${TMPDIR:-/tmp}}" 0.1
      scratch=$("$envelope" scratch-dir frob-kitchen-site)
      mkdir -p -- "$scratch"
      preview=$(mktemp -d "$scratch/preview.XXXXXX")
      site_root="$preview/out"
      # A first build may need all 4.11 GB over the network. Subsequent runs
      # resume at the first missing or corrupt piece.
      "$envelope" run --class E0 --cores 2 --wall-s 1200 -- bun "$web_dir/src/build.ts" --fresh-out "$site_root"
      "$envelope" run --class E0 --cores 2 --wall-s 120 -- "$web_dir/node_modules/.bin/pagefind" --site "$site_root" --quiet
    fi
  fi
  args+=(--site-root "$site_root")
  exec "$envelope" run --class E0 --wall-s 3600 -- node "$demo_dir/server.mjs" "${args[@]}"
fi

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

exec "$envelope" run --class E0 --wall-s 3600 -- node "$demo_dir/server.mjs" "${args[@]}" --bridge-bin "$bridge_bin"
