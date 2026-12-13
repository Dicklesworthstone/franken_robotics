"""Synthetic protocol tests. These bytes do not establish dynamics or parity."""

import io
import math
import os
import struct
import subprocess
import sys
import tempfile
import tomllib
import unittest
from pathlib import Path

from tools.oracle import fsim_g1_reference as ref


class ProjectionTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        fixture = tomllib.loads((ref.FIXTURES / "g1_fd_digest.toml").read_text())
        revisions, cls.payload = ref.inputs(fixture["pin"])
        cls.controls = ref.schedule()
        cls.header = ref.projection(
            fixture["pin"], fixture["payload"]["layout"], ref.BD038_SEED, cls.controls
        )
        cls.header["asupersync_pin"] = revisions["asupersync"]
        cls.scratch = Path(
            tempfile.mkdtemp(prefix="g1-protocol-", dir=ref.scratch_base())
        )
        cls.prefix = ref.canonical(cls.header)
        cls.width = 71 * 250 * 8 + 24
        cls.frames = b"".join(
            struct.pack("<QQQ", i, i * 250, 250) + bytes(71 * 250 * 8) for i in range(8)
        )
        cls.trace = cls.prefix + cls.frames

    def compare(self, other):
        return ref.compare(io.BytesIO(self.trace), io.BytesIO(other), self.header)

    def at(self, tick, col):
        index, row = divmod(tick, 250)
        return len(self.prefix) + index * self.width + 24 + (col * 250 + row) * 8

    def test_splitmix_controls(self):
        # SplitMix64 seed 0 starts e220a8397b1dcdaf, 6e789e6aa1b965f4.
        self.assertEqual(len(self.controls), 2000 * 29 * 8)
        self.assertEqual(
            struct.unpack_from("<dd", ref.schedule(0)),
            ((0xE220 - 32768) / 1048576, (0x6E78 - 32768) / 1048576),
        )
        self.assertNotEqual(self.controls, ref.schedule(1))
        for seed in (-1, True, 2**64):
            with self.assertRaises(ValueError):
                ref.schedule(seed)

    def test_shared_bd038_input(self):
        # Cross-checked via an independent BigInt implementation of SplitMix64.
        self.assertEqual(ref.BD038_SEED, 38)
        self.assertEqual(
            ref.sha(self.controls),
            "3a236919a3f1c30d8d95c8ba010dfd812d55e3f15a8025c6d7f9d4cb73c0c3ad",
        )

    def test_equal_all_windows(self):
        self.assertEqual(
            self.compare(self.trace),
            {"status": "equal", "ticks": 2000, "window_rows": [250] * 8},
        )
        self.assertEqual(
            self.header["unavailable"], ["events", "energy_ledger", "worker_digest"]
        )

    def test_boundaries_and_signed_zero(self):
        for tick in (0, 249, 250, 1750, 1999):
            with self.subTest(tick=tick):
                other = bytearray(self.trace)
                struct.pack_into("<d", other, self.at(tick, 70), -0.0)
                self.assertEqual(
                    self.compare(other),
                    {
                        "status": "different",
                        "window": tick // 250,
                        "tick": tick,
                        "field": self.header["columns"][70],
                        "left_bits": "0000000000000000",
                        "right_bits": "8000000000000000",
                    },
                )

    def test_time_precedes_column_and_reads_only_first_different_window(self):
        other = bytearray(self.trace[: len(self.prefix) + self.width])
        for tick, col in ((9, 0), (8, 70), (8, 36)):
            struct.pack_into(">d", other, self.at(tick, col), 1.0)
        diff = self.compare(other)
        self.assertEqual(
            (diff["tick"], diff["field"], diff["right_bits"]),
            (8, "v.base_wx_body", "000000000000f03f"),
        )

    def test_rejects_short_extra_shuffled_duplicate_and_wrong_count(self):
        first = len(self.prefix)
        second = first + self.width
        for other in (
            self.trace[:-1],
            self.trace + b"\0",
            self.trace[:second] + self.frames,
            self.prefix + self.trace[second:],
            self.trace[: first + 16]
            + struct.pack("<Q", 249)
            + self.trace[first + 24 :],
        ):
            with self.assertRaises(ValueError):
                self.compare(other)

    def test_rejects_nonfinite(self):
        for value in (math.inf, -math.inf, math.nan):
            other = bytearray(self.trace)
            struct.pack_into("<d", other, self.at(250, 0), value)
            with self.assertRaisesRegex(ValueError, "nonfinite q.base_x at tick 250"):
                self.compare(other)

    def test_inputs_checked_before_states(self):
        tampered = bytearray(self.controls)
        tampered[-1] ^= 1
        for field, value in (
            ("control_sha256", ref.sha(tampered)),
            ("seed", 1),
            ("seed", False),
            ("model", "other"),
            ("pin", "0" * 40),
            ("encoding", "f64-be-column-major"),
            ("columns", self.header["columns"][:-1]),
            ("dt", [1, 480]),
            ("unavailable", []),
        ):
            with self.subTest(field=field), self.assertRaisesRegex(ValueError, field):
                self.compare(ref.canonical({**self.header, field: value}))

    def test_refuses_wrong_pin_without_capture(self):
        with self.assertRaisesRegex(ValueError, "pin mismatch"):
            ref.inputs("0" * 40)

    def test_refuses_missing_worker_and_wrong_platform(self):
        channel = self.payload["toolchain"]
        mac = {
            "id": "mac",
            "capabilities": {"rustup_toolchains": [channel + "-aarch64-apple-darwin"]},
        }
        linux = {
            "id": "linux",
            "capabilities": {
                "rustup_toolchains": [channel + "-x86_64-unknown-linux-gnu"]
            },
        }
        for workers in ([], [mac], [{"id": "unknown", "capabilities": None}]):
            with self.assertRaisesRegex(RuntimeError, "no RCH worker"):
                ref.eligible_workers(channel, workers)
        self.assertEqual(ref.eligible_workers(channel, [mac, linux]), "linux")

    def test_refuses_fixture_directory_as_scratch(self):
        before = ref.protected_files()
        previous = os.environ.get("BIG_SCRATCH")
        try:
            os.environ["BIG_SCRATCH"] = str(ref.FIXTURES)
            with self.assertRaisesRegex(ValueError, "outside project checkouts"):
                ref.scratch_base()
        finally:
            if previous is None:
                os.environ.pop("BIG_SCRATCH")
            else:
                os.environ["BIG_SCRATCH"] = previous
        self.assertEqual(ref.protected_files(), before)

    def test_collision_leaves_existing_trace_intact(self):
        source = self.scratch / "raw.bin"
        target = self.scratch / "trace.bin"
        source.write_bytes(self.frames)
        ref.write_trace(source, target, self.header)
        self.assertEqual(target.read_bytes(), self.trace)
        with self.assertRaises(FileExistsError):
            ref.write_trace(source, target, {**self.header, "seed": 42})
        self.assertEqual(target.read_bytes(), self.trace)

    def test_fixture_unchanged_on_success_refusal_and_timeout(self):
        before = ref.protected_files()
        trace = self.scratch / "synthetic.bin"
        trace.write_bytes(self.trace)
        cmd = [
            sys.executable,
            "-B",
            ref.__file__,
            "compare",
            "--pin",
            self.header["pin"],
            "--seed",
        ]
        for seed, code, status in (("38", 0, "equal"), ("1", 3, "invalid")):
            result = subprocess.run(
                [*cmd, seed, trace, trace],
                stdout=subprocess.PIPE,
                timeout=15,
                check=False,
            )
            self.assertEqual(result.returncode, code)
            self.assertEqual(ref.parse_json(result.stdout, "compare")["status"], status)
            self.assertEqual(ref.protected_files(), before)
        # A real blocked reader lets us interrupt the diagnostic without starting a build.
        pipe = self.scratch / "stalled-input"
        os.mkfifo(pipe)
        with self.assertRaises(subprocess.TimeoutExpired):
            subprocess.run([*cmd, "38", trace, pipe], timeout=1, check=True)
        self.assertEqual(ref.protected_files(), before)

    def test_cli_reports_one_bit_at_second_window(self):
        left = self.scratch / "left.bin"
        right = self.scratch / "right.bin"
        left.write_bytes(self.trace)
        changed = bytearray(self.trace)
        changed[self.at(250, 0)] ^= 1
        right.write_bytes(changed)
        result = subprocess.run(
            [
                sys.executable,
                "-B",
                ref.__file__,
                "compare",
                "--pin",
                self.header["pin"],
                left,
                right,
            ],
            stdout=subprocess.PIPE,
            timeout=15,
            check=False,
        )
        self.assertEqual(result.returncode, 2)
        diff = ref.parse_json(result.stdout, "compare")
        self.assertEqual(
            (diff["tick"], diff["window"], diff["field"]), (250, 1, "q.base_x")
        )
        self.assertEqual(diff["left_bits"], "0000000000000000")
        self.assertEqual(diff["right_bits"], "0000000000000001")

    def test_probe_checks_actual_input_bytes_joint_order_and_legacy_digest(self):
        controls = self.scratch / "controls.f64le"
        controls.write_bytes(self.controls)
        legacy = self.scratch / "legacy.txt"
        keys = (
            "fd_digest",
            "rollout_2s_digest",
            "rollout_steps",
            "nq",
            "nv",
            "actuators",
        )
        legacy.write_text("".join(f"{key}={self.payload[key]}\n" for key in keys))
        inputs = self.scratch / "inputs.txt"
        names = ",".join(self.payload["layout"]["joint_names"])
        inputs.write_text(
            f"control_blake3={ref.blake3(controls)}\njoint_names={names}\n"
        )
        ref.validate_probe(self.scratch, self.payload, controls)
        controls.write_bytes(ref.schedule(1))
        with self.assertRaisesRegex(ValueError, "different control bytes"):
            ref.validate_probe(self.scratch, self.payload, controls)
        inputs.write_text(
            f"control_blake3={ref.blake3(controls)}\njoint_names={names[::-1]}\n"
        )
        with self.assertRaisesRegex(ValueError, "joint order"):
            ref.validate_probe(self.scratch, self.payload, controls)
        legacy.write_text(
            legacy.read_text().replace(self.payload["fd_digest"], "0" * 64)
        )
        with self.assertRaisesRegex(ValueError, "960-step regression: fd_digest"):
            ref.validate_probe(self.scratch, self.payload, controls)


if __name__ == "__main__":
    unittest.main()
