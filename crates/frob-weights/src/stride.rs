//! Typed byte-stride to element-stride conversion (`BD-036`, `FD-FNP-01`, `ADR-WSP-03`).
//!
//! `franken_numpy` uses signed byte strides while `frankentorch` uses unsigned element
//! strides. Copying byte strides verbatim as element strides reads element 12 instead of
//! element 3 on a contiguous 2x2 `f32` matrix. This module forbids raw stride tuples by
//! separating [`ByteStrides`] and [`ElementStrides`] at the type level.

use crate::WeightsError;

/// Signed byte strides (`franken_numpy` convention).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ByteStrides {
    shape: Vec<usize>,
    byte_strides: Vec<isize>,
    elem_size_bytes: usize,
    byte_origin: usize,
}

/// Unsigned element strides (`frankentorch` convention).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ElementStrides {
    shape: Vec<usize>,
    elem_strides: Vec<usize>,
    elem_origin: usize,
}

/// How negative byte strides are handled when crossing to unsigned element strides.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NegativeStridePolicy {
    /// Fail closed rather than copying.
    RefuseZeroCopy,
    /// Materialize into a freshly allocated contiguous row-major buffer.
    MaterializeCopy,
}

/// Result of stride conversion on a typed buffer.
#[derive(Debug, Clone, PartialEq)]
pub struct ConvertedBuffer<T> {
    pub shape: Vec<usize>,
    pub strides: ElementStrides,
    pub data: Vec<T>,
    pub materialized_copy: bool,
}

impl ByteStrides {
    /// Construct validated signed byte strides for a tensor of `shape` and element byte width.
    pub fn new(
        shape: Vec<usize>,
        byte_strides: Vec<isize>,
        elem_size_bytes: usize,
        byte_origin: usize,
    ) -> Result<Self, WeightsError> {
        if shape.len() != byte_strides.len() || elem_size_bytes == 0 {
            return Err(WeightsError::InvalidStride {
                detail: format!(
                    "shape rank {} != stride rank {} or zero elem_size {elem_size_bytes}",
                    shape.len(),
                    byte_strides.len()
                ),
            });
        }
        let elem_i = isize::try_from(elem_size_bytes).map_err(|_| WeightsError::InvalidStride {
            detail: format!("elem_size_bytes {elem_size_bytes} overflows isize"),
        })?;
        for (axis, &s) in byte_strides.iter().enumerate() {
            if s % elem_i != 0 {
                return Err(WeightsError::InvalidStride {
                    detail: format!(
                        "axis {axis} byte stride {s} is not a multiple of element size {elem_size_bytes}"
                    ),
                });
            }
        }
        if !byte_origin.is_multiple_of(elem_size_bytes) {
            return Err(WeightsError::InvalidStride {
                detail: format!(
                    "byte_origin {byte_origin} is not aligned to element size {elem_size_bytes}"
                ),
            });
        }
        Ok(Self {
            shape,
            byte_strides,
            elem_size_bytes,
            byte_origin,
        })
    }

    /// Standard contiguous C-order (row-major) signed byte strides for `shape`.
    pub fn contiguous_c(shape: Vec<usize>, elem_size_bytes: usize) -> Result<Self, WeightsError> {
        let mut strides = vec![0isize; shape.len()];
        let mut acc =
            isize::try_from(elem_size_bytes).map_err(|_| WeightsError::InvalidStride {
                detail: "elem_size_bytes overflow".to_owned(),
            })?;
        for axis in (0..shape.len()).rev() {
            strides[axis] = acc;
            let dim = isize::try_from(shape[axis]).map_err(|_| WeightsError::InvalidStride {
                detail: "dimension overflow".to_owned(),
            })?;
            acc = acc
                .checked_mul(dim.max(1))
                .ok_or_else(|| WeightsError::InvalidStride {
                    detail: "stride multiplication overflow".to_owned(),
                })?;
        }
        Self::new(shape, strides, elem_size_bytes, 0)
    }

    #[must_use]
    pub fn shape(&self) -> &[usize] {
        &self.shape
    }

    #[must_use]
    pub fn byte_strides(&self) -> &[isize] {
        &self.byte_strides
    }

    #[must_use]
    pub fn elem_size_bytes(&self) -> usize {
        self.elem_size_bytes
    }

    #[must_use]
    pub fn has_negative_stride(&self) -> bool {
        self.byte_strides.iter().any(|&s| s < 0)
    }

    /// Convert signed byte strides into unsigned element strides (`BD-036`), refusing negative strides.
    pub fn to_element_strides(&self) -> Result<ElementStrides, WeightsError> {
        if self.has_negative_stride() {
            return Err(WeightsError::InvalidStride {
                detail: format!(
                    "negative byte strides {:?} cannot be represented as unsigned element strides without materialization",
                    self.byte_strides
                ),
            });
        }
        let elem_i = isize::try_from(self.elem_size_bytes).unwrap_or(1);
        let elem_strides: Vec<usize> = self
            .byte_strides
            .iter()
            .map(|&s| usize::try_from(s / elem_i).expect("non-negative"))
            .collect();
        Ok(ElementStrides {
            shape: self.shape.clone(),
            elem_strides,
            elem_origin: self.byte_origin / self.elem_size_bytes,
        })
    }

    /// Compute the flat element index into an element-addressed backing buffer for `indices`.
    pub fn flat_elem_index(&self, indices: &[usize]) -> Result<usize, WeightsError> {
        if indices.len() != self.shape.len() {
            return Err(WeightsError::InvalidStride {
                detail: format!(
                    "index rank {} != shape rank {}",
                    indices.len(),
                    self.shape.len()
                ),
            });
        }
        let mut byte_off =
            isize::try_from(self.byte_origin).map_err(|_| WeightsError::InvalidStride {
                detail: "byte_origin overflow".to_owned(),
            })?;
        for (axis, (&idx, &dim)) in indices.iter().zip(self.shape.iter()).enumerate() {
            if idx >= dim {
                return Err(WeightsError::InvalidStride {
                    detail: format!("index {idx} out of bounds for axis {axis} dim {dim}"),
                });
            }
            let idx_i = isize::try_from(idx).map_err(|_| WeightsError::InvalidStride {
                detail: "index overflow".to_owned(),
            })?;
            byte_off = byte_off
                .checked_add(idx_i.checked_mul(self.byte_strides[axis]).ok_or_else(|| {
                    WeightsError::InvalidStride {
                        detail: "offset multiply overflow".to_owned(),
                    }
                })?)
                .ok_or_else(|| WeightsError::InvalidStride {
                    detail: "offset add overflow".to_owned(),
                })?;
        }
        if byte_off < 0 {
            return Err(WeightsError::InvalidStride {
                detail: format!("negative resolved byte offset {byte_off}"),
            });
        }
        Ok((byte_off as usize) / self.elem_size_bytes)
    }

    /// Convert a backing slice addressed by signed byte strides into an unsigned-element-stride view
    /// or materialized contiguous buffer according to `policy`.
    pub fn convert_buffer<T: Copy>(
        &self,
        backing: &[T],
        policy: NegativeStridePolicy,
    ) -> Result<ConvertedBuffer<T>, WeightsError> {
        if !self.has_negative_stride() {
            let strides = self.to_element_strides()?;
            // Validate bounds for every addressable corner (including 0-rank scalars).
            if self.shape.is_empty() {
                if strides.elem_origin() >= backing.len() {
                    return Err(WeightsError::InvalidStride {
                        detail: format!(
                            "backing length {} too small for scalar element origin {}",
                            backing.len(),
                            strides.elem_origin()
                        ),
                    });
                }
            } else if !self.shape.contains(&0) {
                let max_idx: Vec<usize> = self.shape.iter().map(|&d| d - 1).collect();
                let last = strides.flat_index(&max_idx)?;
                if last >= backing.len() {
                    return Err(WeightsError::InvalidStride {
                        detail: format!(
                            "backing length {} too small for max element index {last}",
                            backing.len()
                        ),
                    });
                }
            }
            return Ok(ConvertedBuffer {
                shape: self.shape.clone(),
                strides,
                data: backing.to_vec(),
                materialized_copy: false,
            });
        }

        match policy {
            NegativeStridePolicy::RefuseZeroCopy => Err(WeightsError::InvalidStride {
                detail: format!(
                    "negative byte strides {:?} refused under NegativeStridePolicy::RefuseZeroCopy",
                    self.byte_strides
                ),
            }),
            NegativeStridePolicy::MaterializeCopy => {
                let total: usize = self
                    .shape
                    .iter()
                    .try_fold(1usize, |acc, &d| acc.checked_mul(d))
                    .ok_or_else(|| WeightsError::InvalidStride {
                        detail: "shape element count overflow during materialize copy".to_owned(),
                    })?;
                let mut out = Vec::with_capacity(total);
                let mut coords = vec![0usize; self.shape.len()];
                for flat in 0..total {
                    let mut rem = flat;
                    for axis in (0..self.shape.len()).rev() {
                        let d = self.shape[axis];
                        coords[axis] = rem % d;
                        rem /= d;
                    }
                    let src_idx = self.flat_elem_index(&coords)?;
                    let &val = backing
                        .get(src_idx)
                        .ok_or_else(|| WeightsError::InvalidStride {
                            detail: format!(
                                "resolved element index {src_idx} out of backing bounds {}",
                                backing.len()
                            ),
                        })?;
                    out.push(val);
                }
                let contiguous = ElementStrides::contiguous_c(self.shape.clone());
                Ok(ConvertedBuffer {
                    shape: self.shape.clone(),
                    strides: contiguous,
                    data: out,
                    materialized_copy: true,
                })
            }
        }
    }
}

impl ElementStrides {
    /// Contiguous row-major unsigned element strides for `shape`.
    #[must_use]
    pub fn contiguous_c(shape: Vec<usize>) -> Self {
        let mut strides = vec![0usize; shape.len()];
        let mut acc = 1usize;
        for axis in (0..shape.len()).rev() {
            strides[axis] = acc;
            acc = acc.saturating_mul(shape[axis].max(1));
        }
        Self {
            shape,
            elem_strides: strides,
            elem_origin: 0,
        }
    }

    #[must_use]
    pub fn shape(&self) -> &[usize] {
        &self.shape
    }

    #[must_use]
    pub fn elem_strides(&self) -> &[usize] {
        &self.elem_strides
    }

    #[must_use]
    pub fn elem_origin(&self) -> usize {
        self.elem_origin
    }

    /// Resolve a multi-dimensional index into an element offset.
    pub fn flat_index(&self, indices: &[usize]) -> Result<usize, WeightsError> {
        if indices.len() != self.shape.len() {
            return Err(WeightsError::InvalidStride {
                detail: format!(
                    "index rank {} != shape rank {}",
                    indices.len(),
                    self.shape.len()
                ),
            });
        }
        let mut off = self.elem_origin;
        for (axis, (&idx, &dim)) in indices.iter().zip(self.shape.iter()).enumerate() {
            if idx >= dim {
                return Err(WeightsError::InvalidStride {
                    detail: format!("index {idx} out of bounds for axis {axis} dim {dim}"),
                });
            }
            off = off
                .checked_add(idx.checked_mul(self.elem_strides[axis]).ok_or_else(|| {
                    WeightsError::InvalidStride {
                        detail: "element stride multiply overflow".to_owned(),
                    }
                })?)
                .ok_or_else(|| WeightsError::InvalidStride {
                    detail: "element stride add overflow".to_owned(),
                })?;
        }
        Ok(off)
    }
}
