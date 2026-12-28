"""Reference captures through the actual MuJoCo loader and the published CLI."""
import hashlib
import json
import math
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

import numpy as np

HERE = Path(__file__).resolve().parent
MODEL = """<mujoco><option gravity="0 0 -9.81"/><compiler angle="radian"/>
  <worldbody><body name="arm"><joint name="hinge" type="hinge" axis="0 1 0" damping=".3" range="-1.2 1.2"/>
    <inertial pos="1 0 0" mass="2" diaginertia=".1 .1 .1"/>
    <body name="tip" pos="1 0 0"/></body></worldbody>
  <equality><joint joint1="hinge" polycoef="0 0 0 0 0"/></equality></mujoco>"""


def read_file(path):
    header, payload = path.read_bytes().split(b"\n", 1)
    header = json.loads(header)
    assert hashlib.sha256(payload).hexdigest() == header["data_sha256"]
    return header, np.frombuffer(payload, "<f8").reshape(header["count"], -1)


class ReferenceCaptures(unittest.TestCase):
    def test_both_oracles_use_frozen_states_and_pinned_model(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            def git(*args):
                return subprocess.check_output(["git", "-C", str(root), *args], text=True).strip()
            git("init", "-q")
            robot = root / "arm"
            robot.mkdir()
            (robot / "model.xml").write_text(MODEL)
            licence = b"SPDX-License-Identifier: CC0-1.0\n"
            (robot / "LICENSE").write_bytes(licence)
            git("add", "arm")
            git("-c", "user.email=test@example.invalid", "-c", "user.name=Fixture", "commit", "-qm", "arm")
            rev = git("rev-parse", "HEAD")
            record = root / "models.toml"
            record.write_text(f'''[[model]]
name = "arm"
commit = "{rev}"
repository = "local-test"
path = "arm"
entry = "model.xml"
spdx = "CC0-1.0"
text_sha256 = "{hashlib.sha256(licence).hexdigest()}"
redistribution = "allowed"
''')
            # An uncommitted substitution must not influence any capture.
            (robot / "model.xml").write_text("<invalid/>")

            def call(name, out, *extra, pin="3.2.7", ok=True):
                result = subprocess.run([sys.executable, str(HERE / (name + ".py")),
                                         "--pin", pin, "--models", str(record), "--robot", "arm",
                                         "--checkout", str(root), "--out", str(out), *map(str, extra)],
                                        capture_output=True, text=True, timeout=30)
                self.assertEqual(result.returncode == 0, ok, result.stderr)
                return result

            configs = root / "configs.bin"
            options = ("--seed", 42, "--count", 12, "--velocity-limit", 2, "--force-limit", 3)
            call("sample_configs", configs, *options)
            twin = root / "repeat.bin"
            call("sample_configs", twin, *options)
            self.assertEqual(twin.read_bytes(), configs.read_bytes())
            _, states = read_file(configs)
            self.assertTrue(np.all(np.abs(states) <= [1.2, 2, 3]))
            outputs = {}
            for kind in ("fk", "fd"):
                path = root / (kind + ".fixture")
                cmd = "capture_" + kind
                call(cmd, path, "--configs", configs)
                head, values = read_file(path)
                self.assertEqual(head["model_commit"], rev)
                self.assertEqual(head["inputs"][0]["sha256"], hashlib.sha256(MODEL.encode()).hexdigest())
                self.assertEqual(head["inputs"][1]["sha256"], hashlib.sha256(configs.read_bytes()).hexdigest())
                self.assertEqual(head["count"], len(states))
                self.assertEqual(head["compiled_model"], {
                    "nq": 1, "nv": 1, "actuator_count": 0, "body_count": 2, "total_mass_kg": 2.0,
                    "bodies": [{"id": 1, "name": "arm", "parent_id": 0, "mass_kg": 2.0},
                               {"id": 2, "name": "tip", "parent_id": 1, "mass_kg": 0.0}]})
                outputs[kind] = values
                before = path.read_bytes()
                call(cmd, path, "--configs", configs, ok=False)
                self.assertEqual(path.read_bytes(), before)
            for (q, v, force), poses, accel in zip(states, outputs["fk"], outputs["fd"]):
                rot = [math.cos(q / 2), 0, math.sin(q / 2), 0]
                np.testing.assert_allclose(poses, [0,0,0,*rot,math.cos(q),0,-math.sin(q),*rot], atol=1e-12)
                self.assertAlmostEqual(accel[0], (force + 19.62*math.cos(q) - 0.3*v) / 2.1, places=11)
            refused = root / "refused.fixture"
            call("capture_fk", refused, "--configs", configs, pin="0.0", ok=False)
            broken = bytearray(configs.read_bytes())
            broken[-1] ^= 1
            configs.write_bytes(broken)
            call("capture_fd", refused, "--configs", configs, ok=False)
            self.assertFalse(refused.exists())

            non_dict_cfg = root / "non_dict_configs.bin"
            non_dict_cfg.write_bytes(b"[]\n")
            res_non_dict = call("capture_fd", refused, "--configs", non_dict_cfg, ok=False)
            self.assertEqual(res_non_dict.returncode, 2, res_non_dict.stderr)
            self.assertIn("invalid configuration header", res_non_dict.stderr)
            self.assertFalse(refused.exists())


if __name__ == "__main__":
    unittest.main()
