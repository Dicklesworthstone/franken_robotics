"""Free-base MuJoCo quadruped for the incumbent velocity pilot.

A Cartesian leg has three powered prismatic joints and a spherical foot.
Only the feet and the chassis collide. No force is applied to the free base.
A high-level action gives each stance foot its own planar drive velocity.
"""

from dataclasses import dataclass

import mujoco as mj
import numpy as np

DT = 0.0025
STRIDE = 0.40
HALF = 0.5 * STRIDE
SUBSTEPS = 4
TICKS = round(HALF / (DT * SUBSTEPS))
HORIZON = 10
FEET = np.array([[0.26, 0.19], [0.26, -0.19], [-0.26, 0.19], [-0.26, -0.19]])
DIAGONAL = np.sign(FEET[:, 0] * FEET[:, 1])
SCALE = 0.48


def _mjcf():
    legs, motors = [], []
    for foot, (x, y) in enumerate(FEET):
        joints = []
        for axis, direction in zip("xyz", ("1 0 0", "0 1 0", "0 0 1"), strict=True):
            key = f"{axis}{foot}"
            joints.append(
                f'<joint name="{key}" type="slide" axis="{direction}" '
                'range="-.11 .11" damping="1.3"/>'
            )
            motors.append(
                f'<position joint="{key}" kp="2300" kv="26" '
                'ctrlrange="-.10 .10" forcerange="-145 145"/>'
            )
        legs.append(
            f'<body name="leg{foot}" pos="{x} {y} -.26">'
            + "".join(joints)
            + f'<geom name="foot{foot}" type="sphere" size=".035" mass=".22" '
            'friction=".8 .004 .0001" solref=".007 1"/></body>'
        )
    return f"""
    <mujoco model="cortex-cartesian-quadruped">
      <option timestep="{DT}" integrator="implicitfast" cone="elliptic"
              gravity="0 0 -9.81" tolerance="1e-10" iterations="35"/>
      <worldbody>
        <geom name="left" type="box" pos="0 3 -.05" size="8 3 .05"
              priority="1" solref=".007 1"/>
        <geom name="right" type="box" pos="0 -3 -.05" size="8 3 .05"
              priority="1" solref=".007 1"/>
        <geom name="gate" type="box" pos="5 0 .45" size=".05 5 .45"/>
        <body name="torso" pos="0 0 .295">
          <freejoint/>
          <geom name="chassis" type="box" size=".325 .175 .055" mass="8"/>
          <site name="imu" size=".005"/>
          <site name="lidar" pos=".326 0 0" zaxis="1 0 0" size=".005"/>
          {"".join(legs)}
        </body>
      </worldbody>
      <actuator>{"".join(motors)}</actuator>
      <sensor>
        <rangefinder site="lidar"/>
        <velocimeter site="imu"/>
        <gyro site="imu"/>
      </sensor>
    </mujoco>"""


@dataclass(frozen=True)
class World:
    sight: float
    lateral: float
    yaw_rate: float
    mu_left: float
    mu_right: float
    phase: int

    def mirror(self):
        return World(self.sight, -self.lateral, -self.yaw_rate,
                     self.mu_right, self.mu_left, -self.phase)


def world(rng, kind):
    """Fresh draws within each disjoint stream. No destination labels."""
    left, right = rng.uniform(.72, 1.12, 2)
    if kind == "patch":
        left, right = .09, .96
    elif kind == "shift":
        left, right = rng.uniform(.32, .56, 2)
    elif kind not in ("train", "look", "final"):
        raise ValueError("unknown world split")
    return World(rng.uniform(2.4, 4.5), rng.uniform(-.10, .10),
                 rng.uniform(-.25, .25), left, right, int(rng.choice([-1, 1])))


def _profile():
    # Same diagonal pair is in stance for 62.5% of its cycle. The other
    # pair moves half a period later, leaving two double-support windows.
    t = (np.arange(2 * TICKS)[:, None] + .5) / (2 * TICKS)
    phase = (t + .5 * (DIAGONAL < 0) + .0625) % 1
    duty = .625
    swing = np.clip((phase - duty) / (1 - duty), 0, 1)
    drift = np.where(phase <= duty, phase / duty - .5, .5 - swing)
    return -STRIDE * duty * drift, -.012 + .065 * np.sin(np.pi * swing) ** 2


DRIVE, LIFT = _profile()


def velocity(sight):
    # The forward-only beam encodes the speed limit at entry to the lane.
    # No signed forward-axis bit or hand-set motor bias is given to the net.
    return .24 + .18 * (sight - 2.4) / 2.1


def teacher(obs):
    """Body-velocity servo used for the common physical demonstrations."""
    sight, lateral, yaw_rate, vx, vy, wz, _, _, left, right, _ = obs
    goal = np.array([velocity(sight * 1.05 + 3.45), .10 * lateral, .25 * yaw_rate])
    measured = np.array([.40 * vx, .14 * vy, .35 * wz])
    x, y, w = goal + np.array([.16, .22, .18]) * (goal - measured)
    speeds = np.column_stack((x - w * FEET[:, 1], y + w * FEET[:, 0]))
    # Redistribute the yaw effort in proportion to available grip.
    grip = np.array([left, right, left, right]) * .4 + .92
    speeds[:, 0] += .04 * (grip - np.mean(grip))
    return speeds.flatten() / SCALE


class Quadruped:
    def __init__(self):
        if mj.__version__ != "3.2.7" or np.__version__ != "2.2.6":
            raise ValueError("unregistered simulator or numerical library")
        self.m = mj.MjModel.from_xml_string(_mjcf())
        self.d = mj.MjData(self.m)
        self.torso = self.m.body("torso").id
        self.feet = {self.m.geom(f"foot{i}").id for i in range(4)}
        self.ground = {self.m.geom(s).id for s in ("left", "right")}
        self.left = self.m.geom("left").id
        self.gate = self.m.geom("gate").id
        self.chassis = self.m.geom("chassis").id

    def reset(self, spec):
        if spec.phase not in (-1, 1):
            raise ValueError("invalid diagonal phase")
        m, d = self.m, self.d
        m.geom("left").friction[0] = spec.mu_left
        m.geom("right").friction[0] = spec.mu_right
        mj.mj_resetData(m, d)
        # Vary the initial distance rather than moving a static geom in the BVH.
        d.qpos[0] = 4.95 - .326 - spec.sight
        d.ctrl[2::3] = -.012
        mj.mj_step(m, d, nstep=120)
        mj.mj_forward(m, d)
        self._healthy()
        self.sight = float(d.sensordata[0])
        if abs(self.sight - spec.sight) > .01:
            raise ValueError("missing forward beam")
        self.spec, self.phase = spec, spec.phase
        self.rate = np.zeros(3)
        self.origin = d.qpos[:2].copy()
        self.goal = np.array([velocity(self.sight), spec.lateral, spec.yaw_rate])
        if len(self.support()) != 4:
            raise ValueError("incomplete standing contact")
        return self.observe()

    def _healthy(self):
        if (np.any(self.d.warning.number) or not np.all(np.isfinite(self.d.qpos))
                or not np.all(np.isfinite(self.d.sensordata))):
            raise FloatingPointError("MuJoCo warning or nonfinite state")

    def support(self):
        pairs = self.d.contact.geom
        return {int(i) for pair in pairs for i in pair
                if i in self.feet and any(j in self.ground for j in pair)}

    def observe(self):
        # IMU-derived down direction and body rates, no world position.
        up = self.d.xmat[self.torso].reshape(3, 3)[2, :2]
        p = self.spec
        return np.array([(self.sight - 3.45) / 1.05, p.lateral / .10, p.yaw_rate / .25,
                         *(self.rate / [.40, .14, .35]), *(up / .15),
                         (p.mu_left - .92) / .4, (p.mu_right - .92) / .4, self.phase])

    def step(self, action):
        if action.shape != (8,) or not np.isfinite(action).all():
            raise ValueError("invalid planar foot action")
        velocity_cmd = np.clip(action.reshape(4, 2) * SCALE, -.64, .64)
        base = 0 if self.phase > 0 else TICKS
        controls = self.d.ctrl.reshape(4, 3)
        rate = np.zeros(3)
        fallen = False
        slips, overloads, patches = 0, 0, 0
        for j in range(base, base + TICKS):
            controls[:, :2] = DRIVE[j, :, None] * velocity_cmd
            controls[:, 2] = LIFT[j]
            mj.mj_step(self.m, self.d, nstep=SUBSTEPS)
            rate[:2] += self.d.sensordata[1:3]
            rate[2] += self.d.sensordata[6]
            fallen |= bool(self.d.qpos[2] < .17 or self.d.xmat[self.torso, 8] < .75)
            overloads += int(np.max(np.abs(self.d.actuator_force)) >= 145)
            # Sliding feet count only while in physical ground contact.
            for (a, b), point in zip(self.d.contact.geom, self.d.contact.pos, strict=True):
                if self.gate in (a, b) or self.chassis in (a, b):
                    fallen = True
                elif a in self.ground or b in self.ground:
                    foot = int(b if a in self.ground else a)
                    if foot in self.feet:
                        body = self.m.geom_bodyid[foot]
                        v = self.d.cvel[body, 3:]
                        omega = self.d.cvel[body, :3]
                        r = point - self.d.subtree_com[self.torso]
                        dx = v[0] + omega[1] * r[2] - omega[2] * r[1]
                        dy = v[1] + omega[2] * r[0] - omega[0] * r[2]
                        slips += int(dx * dx + dy * dy > .10**2)
                        patches += int(self.left in (a, b))
        # mj_step integrates qpos after computing derived poses. Refresh
        # those poses at the same endpoint used for the displacement.
        mj.mj_forward(self.m, self.d)
        self._healthy()
        fallen |= bool(self.d.xmat[self.torso, 8] < .75)
        self.rate = rate / TICKS
        self.phase = -self.phase
        return self.observe(), self.rate.copy(), fallen, slips, overloads, patches
