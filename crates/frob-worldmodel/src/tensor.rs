//! Prepared video tensors preserve their axes and numeric dtype at the worker boundary.
//!
//! The caller names the temporal axis explicitly. Preparation never resizes, reshapes,
//! normalizes, pads, or truncates a tensor; it validates an already prepared model window.

use frob_weights::domain_hash_hex;

use crate::{DatasetScope, FrameWindowSpec, NpyArray, NpyDtype, WorldModelError};

/// Maximum encoded prepared tensor, including its NPY header (256 MiB).
pub const MAX_PREPARED_TENSOR_BYTES: usize = 256 * 1024 * 1024;

/// An already prepared model input, with an explicit temporal axis and frame rate.
///
/// Shape and dtype belong to the checkpoint's input contract. No batch, channel, or
/// spatial axis is inferred from the frame-window metadata. Legacy flat-frame callers
/// continue to use `FrameWindowInput` unchanged.
#[derive(Debug, Clone)]
pub struct PreparedTensorWindow {
    pub clip_id: String,
    pub scope: DatasetScope,
    pub tensor: NpyArray,
    pub frame_axis: usize,
    pub fps_num: u32,
    pub fps_den: u32,
}

impl PreparedTensorWindow {
    /// Validate and return canonical NPY bytes and the content/interpretation digest.
    ///
    /// Exact temporal length is required even when the legacy window's pad policy is
    /// `RepeatFirst`. The digest binds dtype, shape, values, temporal axis, frame rate,
    /// dataset scope, and clip identity. File names and host paths are not part of it.
    pub fn prepare(&self, spec: &FrameWindowSpec) -> Result<(Vec<u8>, String), WorldModelError> {
        tensor_elements(&self.tensor)?;
        let shape = &self.tensor.shape;
        let observed = *shape.get(self.frame_axis).ok_or_else(|| {
            invalid_tensor("prepared tensor frame_axis must identify an existing tensor axis")
        })?;
        if spec.num_frames == 0
            || self.fps_num == 0
            || self.fps_den == 0
            || spec.fps_num == 0
            || spec.fps_den == 0
        {
            return Err(WorldModelError::FrameWindowShort {
                observed,
                required: spec.num_frames,
                detail: "prepared tensor requires positive window length and frame rates"
                    .to_owned(),
            });
        }
        if observed != spec.num_frames {
            return Err(WorldModelError::FrameWindowShort {
                observed,
                required: spec.num_frames,
                detail: "prepared tensor temporal length must match exactly; no padding or truncation is performed".to_owned(),
            });
        }
        if u64::from(self.fps_num) * u64::from(spec.fps_den)
            != u64::from(spec.fps_num) * u64::from(self.fps_den)
        {
            return Err(WorldModelError::FrameWindowShort {
                observed,
                required: spec.num_frames,
                detail: "prepared tensor frame rate does not match the model window".to_owned(),
            });
        }
        let encoded = encode_prepared_tensor(&self.tensor)?;

        let payload_digest = domain_hash_hex("frob.wm.prepared_tensor.npy/1", &encoded);
        let scope = self.scope.as_str();
        let mut identity = Vec::new();
        for field in [
            self.clip_id.as_str(),
            scope.as_str(),
            payload_digest.as_str(),
        ] {
            identity.extend_from_slice(&(field.len() as u64).to_le_bytes());
            identity.extend_from_slice(field.as_bytes());
        }
        identity.extend_from_slice(&(self.frame_axis as u64).to_le_bytes());
        identity.extend_from_slice(&self.fps_num.to_le_bytes());
        identity.extend_from_slice(&self.fps_den.to_le_bytes());
        let digest = domain_hash_hex("frob.wm.prepared_window/1", &identity);
        Ok((encoded, digest))
    }
}

fn invalid_tensor(detail: &str) -> WorldModelError {
    WorldModelError::ManifestCorrupt {
        detail: detail.to_owned(),
    }
}

fn tensor_elements(tensor: &NpyArray) -> Result<usize, WorldModelError> {
    if !(1..=6).contains(&tensor.shape.len())
        || tensor
            .shape
            .iter()
            .any(|&dim| dim == 0 || dim > (1usize << 31))
    {
        return Err(invalid_tensor(
            "prepared tensor requires rank 1 through 6 and positive bounded dimensions",
        ));
    }
    tensor
        .shape
        .iter()
        .try_fold(1usize, |count, &dim| count.checked_mul(dim))
        .ok_or_else(|| invalid_tensor("prepared tensor shape product overflows"))
}

/// Bound and encode a tensor without changing its axes or dtype. Legacy frame
/// preparation can use the same admission before writing its two-dimensional NPY.
pub(crate) fn encode_prepared_tensor(tensor: &NpyArray) -> Result<Vec<u8>, WorldModelError> {
    let elements = tensor_elements(tensor)?;
    let encoded_len = encoded_npy_len(tensor, elements)
        .filter(|&bytes| bytes <= MAX_PREPARED_TENSOR_BYTES)
        .ok_or_else(|| invalid_tensor("encoded prepared tensor exceeds the 256 MiB byte limit"))?;
    if elements != tensor.data.len() {
        return Err(invalid_tensor(
            "prepared tensor shape does not match its element count",
        ));
    }
    if tensor.data.iter().any(|&value| {
        !value.is_finite() || (tensor.dtype == NpyDtype::F32 && !(value as f32).is_finite())
    }) {
        return Err(invalid_tensor(
            "prepared tensor contains non-finite values or values overflowing its dtype",
        ));
    }
    let encoded = tensor.encode_npy()?;
    if encoded.len() != encoded_len || encoded.len() > MAX_PREPARED_TENSOR_BYTES {
        return Err(invalid_tensor(
            "prepared tensor encoded size does not match the admitted size",
        ));
    }
    Ok(encoded)
}

// Match the canonical v1 header written by NpyArray::encode_npy so a payload at
// the byte limit cannot allocate/publish an extra header beyond that limit.
fn encoded_npy_len(array: &NpyArray, elements: usize) -> Option<usize> {
    let shape = if array.shape.len() == 1 {
        format!("({},)", array.shape[0])
    } else {
        let dims: Vec<_> = array.shape.iter().map(ToString::to_string).collect();
        format!("({})", dims.join(", "))
    };
    let dict = format!(
        "{{'descr': '{}', 'fortran_order': False, 'shape': {}, }}",
        array.dtype.descr(),
        shape
    );
    let unaligned = 10usize.checked_add(dict.len())?.checked_add(1)?;
    let blocks = unaligned.checked_add(63)? / 64;
    blocks
        .checked_mul(64)?
        .checked_add(elements.checked_mul(array.dtype.elem_bytes())?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::PadPolicy;

    fn spec(frames: usize) -> FrameWindowSpec {
        FrameWindowSpec {
            num_frames: frames,
            fps_num: 5,
            fps_den: 1,
            width: 3,
            height: 2,
            pad_policy: PadPolicy::RefuseShort,
        }
    }

    fn window(shape: Vec<usize>, dtype: NpyDtype, frame_axis: usize) -> PreparedTensorWindow {
        let count: usize = shape.iter().product();
        PreparedTensorWindow {
            clip_id: "prepared-video".to_owned(),
            scope: DatasetScope::Public,
            tensor: NpyArray::new(shape, dtype, (0..count).map(|v| v as f64 * 0.25).collect())
                .unwrap(),
            frame_axis,
            fps_num: 5,
            fps_den: 1,
        }
    }

    #[test]
    fn prepared_video_preserves_f32_rank_axes_and_values() {
        let input = window(vec![1, 2, 3, 2, 3], NpyDtype::F32, 1);
        let (bytes, digest) = input.prepare(&spec(2)).unwrap();
        let decoded = NpyArray::decode_npy(&bytes).unwrap();
        assert_eq!(decoded, input.tensor);
        assert_eq!(decoded.shape, [1, 2, 3, 2, 3]);
        assert_eq!(decoded.dtype, NpyDtype::F32);
        assert_eq!(input.prepare(&spec(2)).unwrap(), (bytes, digest));
    }

    #[test]
    fn prepared_f64_and_nonleading_temporal_axis_are_preserved() {
        let mut input = window(vec![1, 3, 2, 3, 2], NpyDtype::F64, 4);
        input.tensor.data[0] = -0.0;
        let (bytes, _) = input.prepare(&spec(2)).unwrap();
        let decoded = NpyArray::decode_npy(&bytes).unwrap();
        assert_eq!(decoded, input.tensor);
        assert!(decoded.data[0].is_sign_negative());
    }

    #[test]
    fn digest_binds_shape_dtype_values_axis_scope_and_clip() {
        let base = window(vec![2, 2, 3], NpyDtype::F32, 0);
        let (_, digest) = base.prepare(&spec(2)).unwrap();
        let mut variants = Vec::new();
        let mut input = base.clone();
        input.tensor.shape = vec![2, 3, 2];
        variants.push(input);
        let mut input = base.clone();
        input.tensor.dtype = NpyDtype::F64;
        variants.push(input);
        let mut input = base.clone();
        input.tensor.data[0] = 1.0;
        variants.push(input);
        let mut input = base.clone();
        input.frame_axis = 1;
        variants.push(input);
        let mut input = base.clone();
        input.scope = DatasetScope::Private("dashcam".to_owned());
        variants.push(input);
        let mut input = base.clone();
        input.clip_id = "another-clip".to_owned();
        variants.push(input);
        for input in variants {
            assert_ne!(input.prepare(&spec(2)).unwrap().1, digest);
        }
    }

    #[test]
    fn exact_rational_fps_is_required_and_recorded() {
        let mut input = window(vec![2, 3], NpyDtype::F64, 0);
        let (bytes, original) = input.prepare(&spec(2)).unwrap();
        input.fps_num = 10;
        input.fps_den = 2;
        let (equivalent, digest) = input.prepare(&spec(2)).unwrap();
        assert_eq!(bytes, equivalent);
        assert_ne!(original, digest);
        for (num, den) in [(0, 1), (5, 0), (6, 1)] {
            input.fps_num = num;
            input.fps_den = den;
            assert_eq!(
                input.prepare(&spec(2)).unwrap_err().refusal_code(),
                "FROB-REF-515"
            );
        }
    }

    #[test]
    fn prepared_windows_never_pad_or_truncate() {
        for frames in [1, 3] {
            let input = window(vec![1, frames, 3], NpyDtype::F32, 1);
            let mut required = spec(2);
            required.pad_policy = PadPolicy::RepeatFirst;
            assert!(matches!(
                input.prepare(&required),
                Err(WorldModelError::FrameWindowShort { observed, required: 2, .. })
                    if observed == frames
            ));
        }
    }

    #[test]
    fn invalid_rank_axis_dimensions_and_element_count_are_refused() {
        let base = window(vec![2, 3], NpyDtype::F32, 0);
        let mut invalid = Vec::new();
        for shape in [vec![], vec![1; 7], vec![2, 0], vec![2, (1usize << 31) + 1]] {
            let mut input = base.clone();
            input.tensor.shape = shape;
            invalid.push(input);
        }
        let mut input = base.clone();
        input.frame_axis = 2;
        invalid.push(input);
        let mut input = base;
        input.tensor.data.pop();
        invalid.push(input);
        for input in invalid {
            assert_eq!(
                input.prepare(&spec(2)).unwrap_err().refusal_code(),
                "FROB-REF-512"
            );
        }
    }

    #[test]
    fn nonfinite_and_f32_conversion_overflow_are_refused_before_encoding() {
        for value in [
            f64::NAN,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::MAX,
            -f64::MAX,
        ] {
            let mut input = window(vec![1], NpyDtype::F32, 0);
            input.tensor.data[0] = value;
            assert_eq!(
                input.prepare(&spec(1)).unwrap_err().refusal_code(),
                "FROB-REF-512"
            );
        }
        let mut finite = window(vec![1], NpyDtype::F64, 0);
        finite.tensor.data[0] = f64::MAX;
        assert_eq!(
            NpyArray::decode_npy(&finite.prepare(&spec(1)).unwrap().0)
                .unwrap()
                .data,
            [f64::MAX]
        );
    }

    #[test]
    fn encoded_byte_limit_includes_header_before_any_large_allocation() {
        let mut input = window(vec![1], NpyDtype::F32, 0);
        input.tensor.shape = vec![1, MAX_PREPARED_TENSOR_BYTES / 4];
        let error = input.prepare(&spec(1)).unwrap_err();
        assert_eq!(error.refusal_code(), "FROB-REF-512");
        assert!(
            error
                .to_string()
                .contains("encoded prepared tensor exceeds")
        );
        input.tensor.shape = vec![1, 1usize << 31, 1usize << 31, 4];
        assert!(
            input
                .prepare(&spec(1))
                .unwrap_err()
                .to_string()
                .contains("shape product overflows")
        );
    }
}
