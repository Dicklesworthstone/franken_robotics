"""Declared tensor admission and dtype conversion, without an ML runtime.

The companion checkpoint test exercises the same boundary through real
float32 PyTorch weights and offline Hugging Face loading when installed.
"""

import importlib.util
from pathlib import Path
from types import SimpleNamespace
import unittest
from unittest import mock

try:
    import numpy as np
except ImportError:
    np = None

ROOT = Path(__file__).resolve().parents[3]
SPEC = importlib.util.spec_from_file_location(
    "frob_input_worker_test", ROOT / "scripts/workers/nexar_wm_worker.py",
)
WORKER = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(WORKER)
ABSENT = object()


def model(input_spec=ABSENT):
    configuration = {} if input_spec is ABSENT else {"input": input_spec}
    return SimpleNamespace(config=SimpleNamespace(to_dict=lambda: configuration))


class InputDeclarationTests(unittest.TestCase):
    def test_absent_input_is_legacy_but_present_incomplete_input_is_refused(self):
        self.assertIsNone(WORKER._declared_input(model()))
        for declaration in (None, [], {}, {"dtype": "<f4"}, {"rank": 2}):
            with self.subTest(declaration=declaration):
                with self.assertRaises(WORKER.WorkerError) as failure:
                    WORKER._declared_input(model(declaration))
                self.assertEqual(failure.exception.status, "invalid-configuration")

    def test_declared_shape_and_metadata_are_preserved_without_aliasing(self):
        declaration = {"dtype": "<f4", "rank": 3, "shape": [1, 2, 3], "layout": "t h w"}
        actual = WORKER._declared_input(model(declaration))
        self.assertEqual(actual, declaration)
        actual["shape"][0] = 9
        self.assertEqual(declaration["shape"], [1, 2, 3])

    def test_invalid_declared_dimensions_dtypes_and_ranks_are_refused(self):
        declarations = [
            {"dtype": ">f4", "rank": 2},
            {"dtype": "<i4", "rank": 2},
            {"dtype": "float32", "rank": 2},
            {"dtype": "<f4", "rank": True},
            {"dtype": "<f4", "rank": -1},
            {"dtype": "<f4", "rank": 7},
            {"dtype": "<f4", "rank": 2, "shape": [2]},
            {"dtype": "<f4", "rank": 2, "shape": "1 2"},
            {"dtype": "<f4", "rank": 2, "shape": [True, 2]},
            {"dtype": "<f4", "rank": 2, "shape": [1, -1]},
            {"dtype": "<f4", "rank": 2, "shape": [1, 2**31 + 1]},
            {"dtype": "<f4", "rank": 2, "shape": [1, WORKER.MAX_ARRAY_BYTES // 4 + 1]},
        ]
        for declaration in declarations:
            with self.subTest(declaration=declaration):
                with self.assertRaises(WORKER.WorkerError) as failure:
                    WORKER._declared_input(model(declaration))
                self.assertEqual(failure.exception.status, "invalid-configuration")


@unittest.skipUnless(np is not None, "optional NumPy is required for tensor conversion")
class InputTensorTests(unittest.TestCase):
    def assert_refused(self, frames, input_spec, expected_status="invalid-input"):
        with self.assertRaises(WORKER.WorkerError) as failure:
            WORKER._prepare_model_input(frames, model(input_spec))
        self.assertEqual(failure.exception.status, expected_status)

    def test_f64_transport_converts_to_declared_f32_with_correct_rounding(self):
        source = np.array([[0.1, -0.0, 16_777_217.0]], dtype="<f8")
        original = source.tobytes()
        source.flags.writeable = False
        prepared = WORKER._prepare_model_input(
            source, model({"dtype": "<f4", "rank": 2, "shape": [1, 3]}),
        )
        self.assertEqual(prepared.dtype, np.dtype("<f4"))
        self.assertEqual(prepared.shape, (1, 3))
        np.testing.assert_array_equal(prepared, [[np.float32(0.1), -0.0, 16_777_216.0]])
        self.assertTrue(np.signbit(prepared[0, 1]))
        self.assertTrue(prepared.flags.c_contiguous)
        self.assertTrue(prepared.flags.writeable)
        self.assertFalse(np.shares_memory(source, prepared))
        self.assertEqual(source.tobytes(), original)

    def test_f32_input_promotes_to_f64_without_changing_values_or_tensor_axes(self):
        source = np.arange(6, dtype="<f4").reshape(1, 2, 3)
        prepared = WORKER._prepare_model_input(
            source, model({"dtype": "<f8", "rank": 3, "shape": [1, 2, 3]}),
        )
        self.assertEqual(prepared.dtype, np.dtype("<f8"))
        self.assertEqual(prepared.shape, source.shape)
        np.testing.assert_array_equal(prepared, source)

    def test_same_element_count_never_allows_reshape_or_batch_squeeze(self):
        declaration = {"dtype": "<f4", "rank": 2, "shape": [1, 2]}
        for shape in ((2, 1), (2,), (1, 1, 2)):
            with self.subTest(shape=shape):
                self.assert_refused(np.ones(shape, dtype="<f8"), declaration)

    def test_absent_declaration_preserves_legacy_dtype_and_fortran_array_values(self):
        source = np.asfortranarray(np.arange(6, dtype="<f4").reshape(2, 3))
        prepared = WORKER._prepare_model_input(source, model())
        self.assertEqual(prepared.dtype, source.dtype)
        self.assertEqual(prepared.shape, source.shape)
        self.assertTrue(prepared.flags.c_contiguous)
        np.testing.assert_array_equal(prepared, source)

    def test_scalar_rank_is_preserved_when_explicitly_declared(self):
        prepared = WORKER._prepare_model_input(
            np.array(1.5, dtype="<f8"), model({"dtype": "<f4", "rank": 0, "shape": []}),
        )
        self.assertEqual(prepared.shape, ())
        self.assertEqual(prepared.item(), 1.5)

    def test_float32_overflow_and_nonfinite_input_are_refused(self):
        declaration = {"dtype": "<f4", "rank": 1}
        for value in (np.finfo(np.float64).max, -np.finfo(np.float64).max,
                      float("nan"), float("inf"), -float("inf")):
            with self.subTest(value=value):
                self.assert_refused(np.array([value], dtype="<f8"), declaration)

    def test_conversion_checks_the_expanded_byte_count_before_allocation(self):
        source = np.arange(4, dtype="<f4")
        with mock.patch.object(WORKER, "MAX_ARRAY_BYTES", source.nbytes):
            self.assert_refused(source, {"dtype": "<f8", "rank": 1})

    def test_non_numeric_or_unsupported_transport_dtype_never_reaches_model(self):
        for dtype in ("<i4", "<f2", ">f8", "O"):
            with self.subTest(dtype=dtype):
                self.assert_refused(np.array([1], dtype=dtype), {"dtype": "<f4", "rank": 1})


if __name__ == "__main__":
    unittest.main()
