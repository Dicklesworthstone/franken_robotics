#!/usr/bin/env bash
# First admission, frob-fsim-first-admission-rj4bo. Local mode only prepares
# immutable inputs. Cargo runs inside the RCH job in an exclusive directory.
set -eo pipefail
if [[ ${0##*/} != run.sh ]]; then
    here=$(cd "$(dirname "$0")" && pwd -P)
    # shellcheck source=scripts/lib/envelope.sh
    source "$here/../lib/envelope.sh"
    preflight=$(frob_scratch_dir frob-first)
    frob_disk_preflight "$(dirname "$preflight")" 8
    frob_envelope_run --class E0 --cores 2 --mem-gib 5 --wall-s 3500 -- \
        python3 -B "$here/fsim_candidate.py" "$@"
    exit
fi

# Transported as run.sh by fsim_g1_reference.remote. The second argument
# is the one-use job name. Nothing here writes back through a path dependency.
[[ $2 == frob-first-* && $1 == nightly-????-??-?? ]]
mkdir results
sha256sum -c inputs.sha256
# shellcheck source=scripts/lib/envelope.sh
source ./envelope.sh
target=$(frob_target_dir frob-first.XXXXXXXX)
frob_disk_preflight "$target" 12
frob_disk_preflight "$PWD" 6
export CARGO_TARGET_DIR RUSTUP_TOOLCHAIN="$1"
CARGO_TARGET_DIR=$(mktemp -d "$target")
unset FRANKENSIM_DEPGRAPH_SALT FRANKENSIM_DEPGRAPH_RECEIPT
# Keep the host build dependencies and the target compiler from overlapping.
export CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 CARGO_BUILD_JOBS=1
out=$PWD/results
export FROB_ENVELOPE_LOG_FILE="$out/envelope.jsonl"

phase() {
    local name=$1 began=$SECONDS rc=0
    shift
    printf 'phase %s:' "$name"
    printf ' %q' "$@"
    printf '\n'
    "$@" > "$out/$name.out" 2> >(tee "$out/$name.stderr" >&2) || rc=$?
    printf '%s\t%s\t%s\n' "$name" "$rc" "$((SECONDS-began))" | tee -a "$out/phases.tsv"
    return "$rc"
}

probe() {
    local top=$PWD label archive name
    rustc -vV | tee "$out/rustc.txt"
    cargo --version
    for label in original candidate; do
        mkdir "$top/$label"
        cd "$top/$label" || return 1
        for name in franken_robotics asupersync frankensqlite frankenscipy frankensim; do
            archive=$name
            if [[ $label == candidate && $name == frankensim ]]; then archive=candidate; fi
            if [[ $label == candidate && $name == frankensqlite && -f "$top/candidate-fsql.tgz" ]]; then
                archive=candidate-fsql
            fi
            mkdir "$name"
            tar -xzf "$top/$archive.tgz" -C "$name"
        done
        cd franken_robotics || return 1
        cp Cargo.lock "$out/$label.original.lock"
        sha256sum Cargo.lock franken-stack.lock ../frankensim/Cargo.lock
        phase "$label.stack" cargo xtask check-stack || :
        if ! phase "$label.locked" cargo metadata --format-version 1 --locked; then
            # Record the untouched failure before trying a disposable lock.
            phase "$label.locked-check" cargo check -p frob-fsim --all-targets --locked || :
            if [[ $label == original ]]; then continue; fi
            phase "$label.resolve" cargo metadata --format-version 1 || continue
            cp Cargo.lock "$out/$label.resolved.lock"
            phase "$label.resolved-stack" cargo xtask check-stack || :
            phase "$label.relocked" cargo metadata --format-version 1 --locked || continue
        fi
        if [[ $label == original ]]; then
            phase "$label.locked-check" cargo check -p frob-fsim --all-targets --locked || :
            continue
        fi
        # Keep xtask artifacts out of the cold referee build.
        export CARGO_TARGET_DIR="$CARGO_TARGET_DIR/cold"
        phase candidate.tree cargo tree --locked -p frob-fsim --format '{p} {f}' || continue
        phase candidate.cold cargo check -p frob-fsim --all-targets --locked || continue
        phase candidate.warm cargo check -p frob-fsim --all-targets --locked || continue
        cp Cargo.lock "$out/candidate.final.lock"
    done
}

export out
export -f phase probe
frob_envelope_run --class E0 --cores 4 --mem-gib 15 --wall-s 2800 -- bash -ec probe
