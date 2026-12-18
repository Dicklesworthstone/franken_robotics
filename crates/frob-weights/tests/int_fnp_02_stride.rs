#![deny(unsafe_code)]

//! Integration tests for `BD-036` / `INT-FNP-02` / `ADR-WS-11` typed byte-stride to
//! element-stride conversion in pure-Rust D0 `frob-weights::stride`.

use frob_weights::WeightsError;
use frob_weights::stride::{ByteStrides, ElementStrides, NegativeStridePolicy};

#[test]
fn int_fnp_02_contiguous_2x2_f32_reads_element_3_not_byte_offset_12() {
    // 2x2 row-major f32 matrix: byte strides = [8, 4], elem_size = 4.
    // Copying byte strides verbatim as element strides would compute 1*8 + 1*4 = 12 instead of 3.
    let bs = ByteStrides::contiguous_c(vec![2, 2], 4).expect("contiguous 2x2 f32");
    assert_eq!(bs.byte_strides(), &[8, 4]);
    assert!(!bs.has_negative_stride());

    let es = bs.to_element_strides().expect("convert to element strides");
    assert_eq!(es.elem_strides(), &[2, 1]);
    assert_eq!(es.elem_origin(), 0);
    assert_eq!(es.flat_index(&[0, 0]).expect("idx 0,0"), 0);
    assert_eq!(es.flat_index(&[0, 1]).expect("idx 0,1"), 1);
    assert_eq!(es.flat_index(&[1, 0]).expect("idx 1,0"), 2);
    assert_eq!(es.flat_index(&[1, 1]).expect("idx 1,1"), 3);

    let backing = [1.0f32, 2.0, 3.0, 4.0];
    let conv = bs
        .convert_buffer(&backing, NegativeStridePolicy::RefuseZeroCopy)
        .expect("zero-copy buffer conversion");
    assert!(!conv.materialized_copy);
    assert_eq!(conv.strides, es);
    assert_eq!(conv.data[conv.strides.flat_index(&[1, 1]).expect("1,1")], 4.0);
}

#[test]
fn int_fnp_02_fortran_transposed_2x2_f32() {
    let bs = ByteStrides::new(vec![2, 2], vec![4, 8], 4, 0).expect("column-major 2x2 f32");
    let es = bs.to_element_strides().expect("element strides");
    assert_eq!(es.elem_strides(), &[1, 2]);
    assert_eq!(es.flat_index(&[1, 0]).expect("1,0"), 1);
    assert_eq!(es.flat_index(&[0, 1]).expect("0,1"), 2);
    assert_eq!(es.flat_index(&[1, 1]).expect("1,1"), 3);
}

#[test]
fn int_fnp_02_negative_stride_refused_zero_copy_and_materialized_on_explicit_copy() {
    // Reversed columns on a 2x2 f32 matrix: row stride = +8 bytes, col stride = -4 bytes, origin = +4 bytes.
    let bs = ByteStrides::new(vec![2, 2], vec![8, -4], 4, 4).expect("valid reversed-column view");
    assert!(bs.has_negative_stride());

    // Direct conversion to unsigned element strides MUST refuse fail-closed.
    assert!(matches!(
        bs.to_element_strides(),
        Err(WeightsError::InvalidStride { .. })
    ));

    let backing = [10.0f32, 20.0, 30.0, 40.0];
    assert!(matches!(
        bs.convert_buffer(&backing, NegativeStridePolicy::RefuseZeroCopy),
        Err(WeightsError::InvalidStride { .. })
    ));

    // Explicit copy materialization produces contiguous row-major reversed columns.
    let mat = bs
        .convert_buffer(&backing, NegativeStridePolicy::MaterializeCopy)
        .expect("materialize negative stride copy");
    assert!(mat.materialized_copy);
    assert_eq!(mat.strides, ElementStrides::contiguous_c(vec![2, 2]));
    assert_eq!(mat.data, vec![20.0, 10.0, 40.0, 30.0]);
}

#[test]
fn int_fnp_02_rejects_misaligned_stride_origin_and_short_backing() {
    // Non-multiple of elem_size_bytes (6 % 4 != 0)
    assert!(matches!(
        ByteStrides::new(vec![2, 2], vec![6, 4], 4, 0),
        Err(WeightsError::InvalidStride { .. })
    ));

    // Misaligned byte_origin (2 % 4 != 0)
    assert!(matches!(
        ByteStrides::new(vec![2, 2], vec![8, 4], 4, 2),
        Err(WeightsError::InvalidStride { .. })
    ));

    // Backing buffer too short for (1, 1) -> index 3
    let bs = ByteStrides::contiguous_c(vec![2, 2], 4).expect("2x2");
    let short_buf = [1.0f32, 2.0, 3.0];
    assert!(matches!(
        bs.convert_buffer(&short_buf, NegativeStridePolicy::RefuseZeroCopy),
        Err(WeightsError::InvalidStride { .. })
    ));
}
