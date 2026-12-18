"""Deterministic pure-Python reference Gymnasium environment bridge for FrankenRobotics.

Implements the standard Gymnasium ``reset(seed=...) -> (obs, info)`` and
``step(action) -> (obs, reward, terminated, truncated, info)`` contract using
exact IEEE-754 symplectic semi-implicit Euler dynamics and SHA-256/BLAKE2b
state digests for bit-identical replay teleport parity (`RCB-08` / `RCB-T08`).

Always attaches ``execution_authorized=False`` and ``hardware_safety_signoff=False``
(`NoAuthorization` envelope) and ``reality_scope="no-claim"``.
"""

from __future__ import annotations

import hashlib
import math
import struct
from dataclasses import dataclass
from typing import Dict, List, Optional, Tuple


@dataclass(frozen=True)
class BoxSpace:
    """Minimal self-contained Box space descriptor matching Gymnasium semantics."""

    low: Tuple[float, ...]
    high: Tuple[float, ...]
    shape: Tuple[int, ...]
    dtype: str = "float64"

    def contains(self, value: Tuple[float, ...] | List[float]) -> bool:
        if len(value) != self.shape[0]:
            return False
        for v, lo, hi in zip(value, self.low, self.high):
            if not math.isfinite(v) or v < lo or v > hi:
                return False
        return True


def _splitmix64(state: int) -> Tuple[int, float]:
    state = (state + 0x9E3779B97F4A7C15) & 0xFFFFFFFFFFFFFFFF
    z = state
    z = ((z ^ (z >> 30)) * 0xBF58476D1CE4E5B9) & 0xFFFFFFFFFFFFFFFF
    z = ((z ^ (z >> 27)) * 0x94D049BB133111EB) & 0xFFFFFFFFFFFFFFFF
    z = (z ^ (z >> 31)) & 0xFFFFFFFFFFFFFFFF
    unit = (z >> 11) * (1.0 / (1 << 53))
    return state, unit


class FrobQuadrupedStrideEnv:
    """Deterministic planar stride / balance reference environment (`D0` / `D1` parity).

    State vector (6D): ``(x, z, pitch, vx, vz, pitch_rate)``.
    Action vector (2D): ``(thrust_n, pitch_torque_nm)`` clamped to actuator box.
    """

    def __init__(self, dt: float = 0.002, max_steps: int = 500) -> None:
        if not math.isfinite(dt) or dt <= 0.0:
            raise ValueError("dt must be positive and finite")
        if max_steps <= 0:
            raise ValueError("max_steps must be positive")
        self.dt = float(dt)
        self.max_steps = int(max_steps)
        self.mass_kg = 12.0
        self.inertia_kgm2 = 0.45
        self.gravity_mps2 = 9.81
        self.nominal_z_m = 0.32

        self.observation_space = BoxSpace(
            low=(-100.0, 0.0, -math.pi, -20.0, -20.0, -50.0),
            high=(100.0, 5.0, math.pi, 20.0, 20.0, 50.0),
            shape=(6,),
        )
        self.action_space = BoxSpace(
            low=(0.0, -35.0),
            high=(240.0, 35.0),
            shape=(2,),
        )

        self._seed: int = 0
        self._step_idx: int = 0
        self._state: Tuple[float, float, float, float, float, float] = (
            0.0,
            self.nominal_z_m,
            0.0,
            0.0,
            0.0,
            0.0,
        )

    def reset(
        self,
        *,
        seed: Optional[int] = None,
        options: Optional[Dict[str, object]] = None,
    ) -> Tuple[Tuple[float, ...], Dict[str, object]]:
        if seed is not None:
            self._seed = int(seed) & 0xFFFFFFFFFFFFFFFF
        rng = self._seed ^ 0xA5A5A5A55A5A5A5A
        rng, u_z = _splitmix64(rng)
        rng, u_pitch = _splitmix64(rng)
        rng, u_vx = _splitmix64(rng)

        z0 = self.nominal_z_m + (u_z - 0.5) * 0.02
        pitch0 = (u_pitch - 0.5) * 0.08
        vx0 = (u_vx - 0.5) * 0.10
        if options and "initial_state" in options:
            raw = options["initial_state"]
            if isinstance(raw, (list, tuple)) and len(raw) == 6:
                parsed = tuple(float(v) for v in raw)
                if not all(math.isfinite(v) for v in parsed):
                    raise ValueError("FROB-REF-722: initial_state must be a 6-tuple of finite floats")
                self._state = parsed  # type: ignore[assignment]
            else:
                raise ValueError("FROB-REF-722: initial_state must be a 6-tuple of finite floats")
        else:
            self._state = (0.0, z0, pitch0, vx0, 0.0, 0.0)

        self._step_idx = 0
        return self._state, self._info()

    def step(
        self, action: Tuple[float, float] | List[float]
    ) -> Tuple[Tuple[float, ...], float, bool, bool, Dict[str, object]]:
        if len(action) != 2:
            raise ValueError(f"expected 2D action, got len={len(action)}")
        thrust_raw, torque_raw = float(action[0]), float(action[1])
        if not (math.isfinite(thrust_raw) and math.isfinite(torque_raw)):
            raise ValueError("FROB-REF-722: non-finite action refused")

        thrust = min(max(thrust_raw, self.action_space.low[0]), self.action_space.high[0])
        torque = min(max(torque_raw, self.action_space.low[1]), self.action_space.high[1])

        x, z, pitch, vx, vz, omega = self._state
        ax = (thrust * math.sin(pitch) - 0.25 * vx) / self.mass_kg
        az = (thrust * math.cos(pitch) - self.mass_kg * self.gravity_mps2 - 0.5 * vz) / self.mass_kg
        alpha = (torque - 0.12 * omega) / self.inertia_kgm2

        # Semi-implicit Euler update (explicit, contraction-free Python float64).
        vx_next = vx + self.dt * ax
        vz_next = vz + self.dt * az
        omega_next = omega + self.dt * alpha

        x_next = x + self.dt * vx_next
        z_next = max(0.0, z + self.dt * vz_next)
        if z_next == 0.0 and vz_next < 0.0:
            vz_next = 0.0
        pitch_next = pitch + self.dt * omega_next

        self._state = (x_next, z_next, pitch_next, vx_next, vz_next, omega_next)
        self._step_idx += 1

        terminated = (z_next < 0.08) or (abs(pitch_next) > 0.85)
        truncated = (not terminated) and (self._step_idx >= self.max_steps)

        height_err = abs(z_next - self.nominal_z_m)
        reward = 1.0 - 2.0 * height_err - 0.5 * abs(pitch_next) - 1e-4 * (torque * torque)
        if terminated:
            reward -= 10.0

        return self._state, float(reward), terminated, truncated, self._info()

    def state_digest(self) -> str:
        """Deterministic canonical state digest matching batch-cpu replay teleport."""
        packed = struct.pack("<Q6d", self._step_idx, *self._state)
        return hashlib.blake2b(packed, digest_size=32).hexdigest()

    def _info(self) -> Dict[str, object]:
        return {
            "step": self._step_idx,
            "seed": self._seed,
            "state_digest": self.state_digest(),
            "execution_authorized": False,
            "hardware_safety_signoff": False,
            "sim_to_real_certified": False,
            "reality_scope": "no-claim",
        }
