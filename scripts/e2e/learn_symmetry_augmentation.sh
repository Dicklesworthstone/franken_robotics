#!/usr/bin/env bash
# e2e: bead=frob-n23a-32-ibdpi milestone=M4 labels=learn,geometry,symmetry gates= seed=5 timeout_s=3300 needs=cpu plants=
#
# In-memory Rust learner and native planar simulator. This is a paired
# development comparison. The full remote-job and free-base gate needs
# its own reference task, job, export and evaluation evidence.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"
export RCH_REQUIRE_REMOTE=1 CARGO_BUILD_JOBS=1
frob_disk_preflight "${RCH_TARGET_BASE:-${TMPDIR:-/tmp}}" 4
frob_disk_preflight "${BIG_SCRATCH:-${TMPDIR:-/tmp}}" 4
e2e_init learn_symmetry_augmentation frob-n23a-32-ibdpi "$@"
if [ "${E2E_DRY_RUN:-0}" = 1 ]; then
  printf '[dry-run] learn_symmetry_augmentation.sh\n'
  exit 77
fi

CARGO_TARGET_DIR="$(frob_target_dir "frob-learn-augmentation-${E2E_RUN_ID}")"
export CARGO_TARGET_DIR
cd "${E2E_REPO_ROOT}" || exit 1
e2e_step native_velocity "Compare fixed-budget seed 5 PPO and signed transition augmentation"
e2e_assert_eq prescribed_seed "${E2E_SEED}" 5
e2e_cmd --name paired_velocity -- cargo test --config profile.test.debug=0 -j 1 -p frob-learn \
  -p frob-weights --features frob-weights/offline-orbit --test augmentation \
  --test augmentation_checkpoint -- --nocapture --test-threads=1
e2e_assert_eq cargo_exit "${E2E_LAST_EXIT}" 0

# Require one row and one nonnegative number or lowercase digest. libtest can
# prefix the first row of each test with a name and ellipsis.
measurement() {
  awk -v tag="$1" -v key="$2" -v kind="${3:-number}" '
    index($0,tag " ") {
      rows++
      for(i=1;i<=NF;i++) {
        if(index($i,key "=")!=1) continue
        value=substr($i,length(key)+2)
        fields++
      }
    }
    END {
      if(kind=="digest") valid=(length(value)==64 && value ~ /^[0-9a-f]+$/)
      else valid=(kind=="number" && value ~ /^[0-9]+([.][0-9]+)?([eE][-+]?[0-9]+)?$/)
      print (rows==1 && fields==1 && valid ? value : "invalid")
    }' "${E2E_LAST_STDOUT}"
}

for arm in none augmentation; do
  row="arm name=$arm"
  count="$(awk -v arm="$arm" 'index($0,"checkpoint arm=" arm " "){n++} END{print n+0}' "${E2E_LAST_STDOUT}")"
  e2e_assert_eq "${arm}_checkpoint_count" "$count" 6
  e2e_assert_eq "${arm}_seed" "$(measurement "$row" seed)" 5
  e2e_metric "${arm}_residual" "$(measurement "$row" residual)" ratio --n 32
  e2e_metric "${arm}_score" "$(measurement "$row" score)" ratio --n 32
  e2e_metric "${arm}_steps_to_threshold" "$(measurement "$row" steps_to_threshold)" steps
  e2e_metric "${arm}_threshold_observed" "$(measurement "$row" hit)" boolean
  if [ "$arm" = none ]; then expected=1; else expected=2; fi
  e2e_metric "${arm}_update_cost_multiplier" "$(measurement "$row" multiplier)" ratio '==' "$expected"
  e2e_metric "${arm}_elements_used" "$(measurement "$row" elements_used)" count '==' "$expected"
  e2e_metric "${arm}_elements_dropped" "$(measurement "$row" elements_dropped)" count '>=' 2
  e2e_assert_eq "${arm}_patch_count" "$(measurement "$row" patch_n)" 32
  e2e_metric "${arm}_crossed" "$(measurement "$row" crossed)" episodes --n 32
  for size in 16 32 512; do
    row="policy_replay arm=$arm episodes=$size"
    if [ "$size" = 512 ]; then replays=32; else replays=8; fi
    e2e_assert_eq "${arm}_${size}_test_replays" "$(measurement "$row" held_out)" "$replays"
    e2e_assert_eq "${arm}_${size}_patch_replays" "$(measurement "$row" patch)" "$replays"
    for field in model trajectory; do
      source_id="$(measurement "checkpoint arm=$arm episodes=$size" "$field" digest)"
      replay_id="$(measurement "$row" "$field" digest)"
      e2e_assert_eq "${arm}_${size}_${field}_length" "${#source_id}" 64
      e2e_assert_digest_eq "${arm}_${size}_${field}_replayed" "$replay_id" "$source_id"
    done
    e2e_metric "${arm}_${size}_head_norm" "$(measurement "$row" head_norm)" ratio '>' 0
    e2e_metric "${arm}_${size}_policy_bytes" "$(measurement "$row" bytes)" bytes '>' 0
  done
  e2e_assert_eq "${arm}_patch_reproduced" "$(measurement "policy_replay arm=$arm episodes=512" crossed)" "$(measurement "arm name=$arm" crossed)"
done

for split in Test Patch; do
  row="controls split=$split"
  e2e_assert_eq "${split}_zero_fails" "$(measurement "$row" zero_pass)" 0
  e2e_assert_eq "${split}_random_fails" "$(measurement "$row" random_pass)" 0
  e2e_assert_eq "${split}_nominal_passes" "$(measurement "$row" nominal_pass)" 1
done
e2e_assert_eq front_lidar_order "$(measurement "admission seed=5" lidar_order)" 2
e2e_assert_eq trivial_exit "$(measurement "admission seed=5" exit)" 3
refused="$(awk '/refusal=tying-group-trivial pointer=tying observed=aug order 1 .*repair1=.*--tying none repair2=.*frob analyze symmetry/{n++} END{print n+0}' "${E2E_LAST_STDOUT}")"
e2e_assert_eq trivial_ordered_repairs "$refused" 1

row="arm name=augmentation"
e2e_assert_eq augmented_validation_hit "$(measurement "$row" hit)" 1
e2e_assert_eq augmented_held_out_target "$(measurement "$row" passed)" 1
e2e_assert_eq augmented_patch_crossing "$(measurement "$row" crossed)" 32
e2e_metric symmetry_improvement "$(measurement comparison factor)" ratio '>=' 5 --n 32
