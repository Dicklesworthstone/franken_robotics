"""Independent rigid-body cross-checks against a live, nonplanar MuJoCo mechanism."""

import json
import math
import os
import sys
import tempfile
import unittest
from pathlib import Path

try:
    import mujoco
    import numpy as np
except ImportError as exc:
    raise ImportError(
        "MuJoCo f64 oracle required. Use scripts/admission/mujoco_env.sh provision "
        "then scripts/admission/mujoco_env.sh run -- -m unittest discover -s scripts/admission/tests"
    ) from exc

ROOT = Path(__file__).resolve().parents[3]
sys.path.insert(0, str(ROOT / "scripts/admission"))
sys.path.insert(0, str(ROOT / "tools/oracle/mujoco-c-f64"))
import capture_fd
import capture_fk
import check_robot_dynamics as check
from common import digest
from sample_configs import sample

MODEL = """<mujoco>
  <compiler angle="radian"/>
  <worldbody>
    <body name="base">
      <freejoint name="floating"/>
      <geom type="box" size=".15 .3 .25" pos=".1 -.02 .1"/>
      <body name="elbow" pos=".13 .2 -.2" euler=".2 .6 -.12">
        <joint name="slider" type="slide" ref=".3" springref="-.1" stiffness="2"
               damping=".09" armature=".12" axis="1 2 3" limited="true" range=".1 .6"/>
        <joint name="pin" type="hinge" axis="-1 2 1" pos=".02 -.05 .01" ref=".15"
               springref=".25" stiffness="4" damping=".1"/>
        <geom type="box" size=".22 .04 .12" pos=".06 .08 -.11" euler=".23 .45 .31"/>
        <body name="last" pos=".3 .12 .014" euler=".03 -.1 .2">
          <joint name="socket" type="ball" pos=".13 -.08 .04" damping=".07" armature=".03"/>
          <geom type="ellipsoid" size=".24 .04 .03" pos=".19 .08 .06"/>
        </body>
      </body>
      <body name="fixed" pos=".31 -.23 .14" euler=".24 -.03 .16">
        <geom type="box" size=".06 .08 .11"/>
      </body>
    </body>
  </worldbody>
</mujoco>"""


class OraclePrecision(unittest.TestCase):
    def test_pendulum_gravity_torque_with_offset_inertia(self):
        model = mujoco.MjModel.from_xml_string("""
            <mujoco><option gravity="0 0 -9.81"/>
            <worldbody><body>
              <joint type="hinge" axis="0 1 0"/>
              <inertial pos=".4 0 0" mass="2" diaginertia=".02 .02 .02"/>
            </body></worldbody></mujoco>""")
        data = mujoco.MjData(model)
        self.assertEqual(data.qacc.dtype, np.dtype("float64"))
        for angle in (0.0, 0.7, math.pi):
            data.qpos[0] = angle
            mujoco.mj_forward(model, data)
            torque = 2.0 * 9.81 * 0.4 * math.cos(angle)
            self.assertAlmostEqual(data.qacc[0], torque / (0.02 + 2.0 * 0.4**2), places=12)

    def test_sphere_contact_normal_balances_vertical_acceleration(self):
        model = mujoco.MjModel.from_xml_string("""
            <mujoco><option gravity="0 0 -9.81"/>
            <worldbody>
              <geom type="plane" size="1 1 .1"/>
              <body><freejoint/><geom type="sphere" size=".1" mass="2"/></body>
            </worldbody></mujoco>""")
        data = mujoco.MjData(model)
        data.qpos[2] = 0.101
        mujoco.mj_forward(model, data)
        self.assertEqual(data.ncon, 0)
        self.assertAlmostEqual(data.qacc[2], -9.81, places=12)
        data.qpos[2] = 0.099
        mujoco.mj_forward(model, data)
        self.assertEqual(data.ncon, 1)
        self.assertEqual(data.contact.dist.dtype, np.dtype("float64"))
        self.assertAlmostEqual(data.contact[0].dist, -0.001, places=14)
        wrench = np.empty(6, dtype=np.float64)
        mujoco.mj_contactForce(model, data, 0, wrench)
        self.assertGreater(wrench[0], 0.0)
        self.assertAlmostEqual(wrench[0], 2.0 * (data.qacc[2] + 9.81), places=11)
        np.testing.assert_allclose(wrench[1:], 0.0, atol=1e-12)


class RigidLinkMechanics(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.model = model = mujoco.MjModel.from_xml_string(MODEL)
        capture_fd.layout(model)
        cls.states = sample(model, 301, 71, np.full(model.nv, 3.), np.full(model.nv, 6.))
        data = mujoco.MjData(model)
        cls.fk = np.array([capture_fk.poses(model, data, s).ravel() for s in cls.states])
        cls.fd = np.array([capture_fd.accelerations(model, data, s).copy() for s in cls.states])

    def test_free_base_spring_slide_offset_hinge_and_ball(self):
        fk = self.fk.copy().reshape(len(self.states), -1, 7)
        fk[::2, :, 3:] *= -1  # Same physical rotations.
        result = check.compare(self.model, self.states, fk, self.fd)
        self.assertTrue(result["passed"], result)
        self.assertLess(result["maxima"]["generalized_force_scaled"]["error"], 1e-10)
        self.assertLess(result["maxima"]["acceleration_scaled"]["error"], 1e-10)

    def test_physical_faults_are_localized_to_record_and_body_or_dof(self):
        row = 277
        fk = self.fk.copy().reshape(len(self.states), -1, 7)
        fk[row, 1, 0] += .001
        fk[row, 1, 3:] = [1, 0, 0, 0]
        fd = self.fd.copy()
        fd[row, 2] += .5
        result = check.compare(self.model, self.states, fk, fd)
        self.assertFalse(result["passed"])
        for metric in ("position_m", "orientation_rad", "generalized_force_scaled", "acceleration_scaled"):
            self.assertEqual(result["maxima"][metric]["state"], row)
            self.assertGreater(result["maxima"][metric]["error"], 1e-4)
        self.assertEqual(result["maxima"]["position_m"]["body_id"], 2)
        self.assertEqual(result["maxima"]["acceleration_scaled"]["dof"], 2)
        self.assertEqual(result["failing_states"]["acceleration_scaled"], 1)

    def test_closed_form_pendulum(self):
        model = mujoco.MjModel.from_xml_string("""<mujoco><worldbody><body>
            <joint type="hinge" axis="0 1 0" damping=".3" armature=".2"/>
            <inertial pos="1 0 0" mass="2" diaginertia=".1 .1 .1"/>
            </body></worldbody></mujoco>""")
        q, v, a = self.states[:4, :1], self.states[:4, -2:-1], self.states[:4, -1:]
        q = q + [[0], [.4], [-1.7], [2.3]]
        mass = np.empty((len(q), 1, 1))
        _, _, force = check.reconstruct(model, q, v, a, mass_matrix=mass)
        np.testing.assert_allclose(force, 2.3*a + .3*v - 19.62*np.cos(q), atol=4e-14)
        np.testing.assert_allclose(mass, 2.3, atol=2e-15)

    def test_coupled_mass_matrix_against_native(self):
        model = self.model
        q = self.states[:6, :model.nq]
        vel = np.zeros((len(q), model.nv))
        mass = np.empty((len(q), model.nv, model.nv))
        check.reconstruct(model, q, vel, vel, mass_matrix=mass)
        data = mujoco.MjData(model)
        for position, matrix in zip(q, mass):
            data.qpos[:] = position
            mujoco.mj_forward(model, data)
            actual = np.empty_like(matrix)
            mujoco.mj_fullM(model, actual, data.qM)
            np.testing.assert_allclose(matrix, actual, rtol=1e-12, atol=1e-13)

    def test_read_rejects_other_inputs_and_damaged_payload(self):
        row = {"name": "robot", "commit": "a" * 40}
        values = self.fd[:2]
        body = values.astype("<f8").tobytes()
        meta = {
            "schema": "frob.oracle.fixture/1",
            "kind": "oracle",
            "oracle": "mujoco-c-f64",
            "pin": "pin",
            "native_sha256": "lib",
            "fixture_kind": "fd",
            "robot": "robot",
            "model_commit": row["commit"],
            "count": 2,
            "units": "SI",
            "data_sha256": digest(body),
            "inputs": [{"sha256": "model"}, {"sha256": "configs"}],
        }
        meta["layout"], meta["conventions"] = capture_fd.layout(self.model)
        base = os.environ.get("BIG_SCRATCH") or tempfile.gettempdir()
        path = Path(tempfile.mkdtemp(prefix="frob-dynamics-", dir=base)) / "fd.fixture"

        def read(payload, config="configs"):
            path.write_bytes((json.dumps(meta)+"\n").encode() + payload)
            return check.read_capture(path, "fd", self.model, row, "model", config, 2, "pin", "lib")

        np.testing.assert_equal(read(body), values)
        with self.assertRaisesRegex(ValueError, "different inputs"):
            read(body, "different")
        with self.assertRaisesRegex(ValueError, "digest mismatch"):
            read(bytes(len(body)))
        meta["compiled_model"] = check.compiled_model_inventory(self.model)
        np.testing.assert_equal(read(body), values)
        meta["compiled_model"]["bodies"][0]["mass_kg"] += 1
        with self.assertRaisesRegex(ValueError, "body inventory"):
            read(body)
        meta["layout"].reverse()
        with self.assertRaisesRegex(ValueError, "layout"):
            read(body)

    def test_fractional_and_full_passive_gravity_compensation(self):
        # mjModel counts gravcomp bodies at compile time.
        xml = MODEL.replace('name="elbow"', 'name="elbow" gravcomp="0.3"')
        xml = xml.replace('name="last"', 'name="last" gravcomp="1"')
        model = mujoco.MjModel.from_xml_string(xml)
        capture_fd.layout(model)
        data = mujoco.MjData(model)
        states = self.states[:19]
        for disabled in (False, True):
            if disabled:
                model.opt.disableflags |= int(mujoco.mjtDisableBit.mjDSBL_PASSIVE)
            fd = np.array([capture_fd.accelerations(model, data, s).copy() for s in states])
            result = check.compare(model, states, self.fk[:len(states)], fd)
            self.assertTrue(result["passed"], result)
        model.jnt_actgravcomp[-1] = 1
        with self.assertRaisesRegex(ValueError, "actuator-routed gravity compensation"):
            check.check_model(model)

    def test_force_free_actuator_tendon_and_passive_tendon_refusal(self):
        xml = MODEL.replace("</mujoco>", """<tendon><fixed name="transmission">
          <joint joint="pin" coef="1"/><joint joint="slider" coef="-.5"/>
        </fixed></tendon><actuator><motor tendon="transmission"/></actuator></mujoco>""")
        model = mujoco.MjModel.from_xml_string(xml)
        capture_fd.layout(model)  # Contact-free fixture disables actuators and constraints.
        data = mujoco.MjData(model)
        states = self.states[:19]
        fd = np.array([capture_fd.accelerations(model, data, s).copy() for s in states])
        result = check.compare(model, states, self.fk[:len(states)], fd)
        self.assertTrue(result["passed"], result)
        for field in (model.tendon_damping, model.tendon_stiffness):
            field[0] = 1
            with self.assertRaisesRegex(ValueError, "tendon spring or damping"):
                check.check_model(model)
            field[0] = 0


if __name__ == "__main__":
    unittest.main()
