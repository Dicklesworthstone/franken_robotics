"""Gymnasium environment parity & replay-teleport verification suite (`RCB-08` / `RCB-T08`).

Verifies:
1. Bit-identical determinism across independent seeded rollouts (`D0` / `D1`).
2. Replay teleportation from an arbitrary mid-episode checkpoint reproduces exact
   subsequent trajectories and state digests (`GATE-SPARK-05` replay contract).
3. Observation/action space bounds, non-finite refusal (`FROB-REF-722`), and
   `NoAuthorization` (`execution_authorized=False`, `hardware_safety_signoff=False`).
4. Batched rollout parity: running 16 trajectories sequentially vs interleaved
   produces bit-identical terminal state digests.
"""

from __future__ import annotations

import math
import sys
import unittest
from pathlib import Path

ROOT_DIR = Path(__file__).resolve().parents[1]
if str(ROOT_DIR) not in sys.path:
    sys.path.insert(0, str(ROOT_DIR))

from frob_gymnasium_ref import FrobQuadrupedStrideEnv  # noqa: E402


def _pd_policy(obs: tuple[float, ...]) -> tuple[float, float]:
    _x, z, pitch, _vx, vz, omega = obs
    thrust = 12.0 * 9.81 + 180.0 * (0.32 - z) - 24.0 * vz
    torque = -18.0 * pitch - 2.5 * omega
    return (thrust, torque)


class TestFrobGymnasiumParity(unittest.TestCase):
    def test_seeded_rollout_bit_exact_determinism(self) -> None:
        env_a = FrobQuadrupedStrideEnv(dt=0.002, max_steps=200)
        env_b = FrobQuadrupedStrideEnv(dt=0.002, max_steps=200)

        obs_a, info_a = env_a.reset(seed=20261218)
        obs_b, info_b = env_b.reset(seed=20261218)
        self.assertEqual(obs_a, obs_b)
        self.assertEqual(info_a["state_digest"], info_b["state_digest"])

        for _ in range(200):
            act_a = _pd_policy(obs_a)
            act_b = _pd_policy(obs_b)
            obs_a, rew_a, term_a, trunc_a, info_a = env_a.step(act_a)
            obs_b, rew_b, term_b, trunc_b, info_b = env_b.step(act_b)
            self.assertEqual(obs_a, obs_b)
            self.assertEqual(rew_a, rew_b)
            self.assertEqual(term_a, term_b)
            self.assertEqual(trunc_a, trunc_b)
            self.assertEqual(info_a["state_digest"], info_b["state_digest"])
            self.assertTrue(env_a.observation_space.contains(obs_a))
            self.assertFalse(info_a["execution_authorized"])
            self.assertFalse(info_a["hardware_safety_signoff"])
            self.assertFalse(info_a["sim_to_real_certified"])

        self.assertTrue(trunc_a)
        self.assertFalse(term_a)

    def test_replay_teleport_mid_episode_bit_exact(self) -> None:
        full_env = FrobQuadrupedStrideEnv(dt=0.002, max_steps=160)
        obs, _ = full_env.reset(seed=77)
        checkpoint_obs = None
        for step_idx in range(160):
            if step_idx == 80:
                checkpoint_obs = obs
            obs, _rew, term, _trunc, _info = full_env.step(_pd_policy(obs))
            self.assertFalse(term)
        assert checkpoint_obs is not None

        replay_env = FrobQuadrupedStrideEnv(dt=0.002, max_steps=160)
        r_obs, _ = replay_env.reset(seed=999, options={"initial_state": checkpoint_obs})
        for _ in range(80):
            r_obs, _rew, term, _trunc, _info = replay_env.step(_pd_policy(r_obs))
            self.assertFalse(term)

        self.assertEqual(obs, r_obs)

    def test_batch_sequential_vs_interleaved_parity(self) -> None:
        seeds = list(range(100, 116))
        steps = 60

        seq_digests = []
        for s in seeds:
            env = FrobQuadrupedStrideEnv(dt=0.002, max_steps=steps)
            obs, _ = env.reset(seed=s)
            for _ in range(steps):
                obs, _, _, _, info = env.step(_pd_policy(obs))
            seq_digests.append(info["state_digest"])

        envs = [FrobQuadrupedStrideEnv(dt=0.002, max_steps=steps) for _ in seeds]
        obs_list = [e.reset(seed=s)[0] for e, s in zip(envs, seeds)]
        infos = [{} for _ in seeds]
        for _ in range(steps):
            for idx, env in enumerate(envs):
                obs_list[idx], _, _, _, infos[idx] = env.step(_pd_policy(obs_list[idx]))
        interleaved_digests = [info["state_digest"] for info in infos]

        self.assertEqual(seq_digests, interleaved_digests)

    def test_refuses_non_finite_action_with_frob_ref_722(self) -> None:
        env = FrobQuadrupedStrideEnv()
        env.reset(seed=1)
        with self.assertRaisesRegex(ValueError, "FROB-REF-722"):
            env.step((math.nan, 0.0))
        with self.assertRaisesRegex(ValueError, "FROB-REF-722"):
            env.step((100.0, math.inf))

    def test_refuses_non_finite_initial_state_and_reports_all_three_no_auth_flags(self) -> None:
        env = FrobQuadrupedStrideEnv()
        _obs, info = env.reset(seed=7)
        self.assertFalse(info["execution_authorized"])
        self.assertFalse(info["hardware_safety_signoff"])
        self.assertFalse(info["sim_to_real_certified"])
        with self.assertRaisesRegex(ValueError, "FROB-REF-722"):
            env.reset(seed=7, options={"initial_state": (0.0, math.nan, 0.0, 0.0, 0.0, 0.0)})
        with self.assertRaisesRegex(ValueError, "FROB-REF-722"):
            env.reset(seed=7, options={"initial_state": (0.0, 0.32, math.inf, 0.0, 0.0, 0.0)})


if __name__ == "__main__":
    unittest.main()
