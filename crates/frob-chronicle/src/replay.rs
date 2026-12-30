//! Offline presentation of verified referee runs (RC2-27).
//!
//! The extra input is stored alongside a completed episode. It never changes a
//! run's identity. Readers must still reconstruct and compare the manifest and
//! every chunk. The renderer receives only geometry and measurements.

use std::collections::BTreeMap;

use frob_core::canon::{CanonError, Canonical, CanonicalBytes, Value, to_canonical};
use frob_core::id::{Blake3, hash_blob};

use crate::m0::{TableId, Txn};

pub const FPS: i64 = 60;
pub const PAGE_BUDGET: usize = 600_000;
pub const EXPORT_BUDGET: usize = 8 * 1024 * 1024;
pub const HARD_LIMIT: usize = 15_000_000;
pub const ROW_BYTES: usize = 48;

#[must_use]
pub fn source_key(run: &str) -> String {
    format!("sim.run/scene-source/1/{run}")
}

#[must_use]
pub fn blob_key(digest: &str) -> String {
    format!("sim.run/robot-blob/1/{digest}")
}

/// The key of the card files of a robot's motors. `digest` is the identity of those motors.
#[must_use]
pub fn cards_key(digest: &str) -> String {
    format!("sim.run/motor-cards/1/{digest}")
}

/// The card files that a design names. The design knows only their names, so they are kept beside it.
#[derive(Clone)]
pub struct MotorCards {
    pub digest: String,
    /// An object with the text of each file under its name.
    pub files: CanonicalBytes,
}

/// A self-contained design as admitted by the design loader. The canonical
/// document itself binds the mesh paths to their digests. Neither a filesystem
/// root nor a filename from the command line belongs in the retained source.
#[derive(Clone)]
pub struct RetainedDesign {
    pub document: CanonicalBytes,
    pub meshes: BTreeMap<String, Vec<u8>>,
    pub cards: Option<MotorCards>,
}

pub struct SceneSource<'a> {
    pub design: &'a str,
    pub retained: Option<&'a RetainedDesign>,
    pub is_mjcf: bool,
    pub hold: Option<&'a str>,
}

impl Canonical for SceneSource<'_> {
    fn write(&self, value: Value<'_>) -> Result<(), CanonError> {
        value.object(|o| {
            o.str("format", if self.is_mjcf { "mjcf" } else { "urdf" })?;
            if let Some(hold) = self.hold {
                o.str("hold", hold)?;
            }
            if let Some(source) = self.retained {
                o.str("design", self.design)?;
                o.str("document", &hash_blob(source.document.as_bytes()).to_hex())?;
            }
            Ok(())
        })
    }
}

fn put_blob(txn: &mut Txn<'_>, bytes: &[u8]) -> Result<(), String> {
    put_once(txn, &blob_key(&hash_blob(bytes).to_hex()), bytes)
}

fn put_once(txn: &mut Txn<'_>, key: &str, bytes: &[u8]) -> Result<(), String> {
    match txn
        .get(TableId::Meta, key.as_bytes())
        .map_err(|e| e.to_string())?
    {
        Some(prior) if prior != bytes => Err("inconsistent robot blob at the stored digest".into()),
        Some(_) => Ok(()),
        None => txn
            .put(TableId::Meta, key.as_bytes(), bytes)
            .map_err(|e| e.to_string()),
    }
}

impl SceneSource<'_> {
    /// Deduplicate across seeds, durations, controls, and related designs.
    pub fn store(&self, txn: &mut Txn<'_>, run: &str) -> Result<(), String> {
        if let Some(source) = self.retained {
            put_blob(txn, source.document.as_bytes())?;
            for mesh in source.meshes.values() {
                put_blob(txn, mesh)?;
            }
            if let Some(cards) = &source.cards {
                put_once(txn, &cards_key(&cards.digest), cards.files.as_bytes())?;
            }
        }
        let row = to_canonical(self).map_err(|e| e.to_string())?;
        txn.put(TableId::Meta, source_key(run).as_bytes(), row.as_bytes())
            .map_err(|e| e.to_string())
    }
}

/// Keep only actual solver ticks. A time exactly between two ticks goes to the
/// later one. Comparing integer half-tick intervals avoids accumulated drift.
#[derive(Clone, Copy, Debug)]
pub struct Clock {
    stride: i128,
    divisor: i128,
    last: i64,
}

impl Clock {
    #[must_use]
    pub fn new(step: (i64, i64), steps: i64) -> Option<Self> {
        let (n, d) = step;
        if n <= 0 || d <= 0 || steps <= 0 {
            return None;
        }
        let stride = i128::from(n) * i128::from(FPS);
        (2 * i128::from(steps) + 1).checked_mul(stride)?;
        Some(Self {
            stride,
            divisor: 2 * i128::from(d),
            last: steps,
        })
    }

    #[must_use]
    pub fn frame_count(self) -> Option<usize> {
        // A solver slower than the presentation rate contributes every tick.
        // Otherwise the disjoint half-tick intervals telescope. They stop just
        // before the final tick's interval, since both endpoints always count.
        let last = i128::from(self.last);
        let count = if 2 * self.stride >= self.divisor {
            last + 1
        } else {
            2 + ((2 * last - 1) * self.stride - 1) / self.divisor
        };
        usize::try_from(count).ok()
    }

    #[must_use]
    pub fn keep(self, tick: i64) -> bool {
        if tick < 0 || tick > self.last {
            return false;
        }
        if tick == 0 || tick == self.last {
            return true;
        }
        let center = 2 * i128::from(tick);
        let before = ((center - 1) * self.stride - 1) / self.divisor;
        let after = ((center + 1) * self.stride - 1) / self.divisor;
        before != after
    }
}

/// Distance is in 0.1 mm, quaternion components in 1/32767. A translation
/// rounds by at most sqrt(3) * 0.05 mm. Renormalize the rotation when decoding.
#[must_use]
pub fn quantize(xyz: [f64; 3], wxyz: [f64; 4]) -> Option<[i32; 7]> {
    let norm2 = wxyz.iter().map(|v| v * v).sum::<f64>();
    if !norm2.is_finite() || (norm2 - 1.).abs() > 1e-6 {
        return None;
    }
    let mut out = [0; 7];
    for (target, scaled) in out.iter_mut().zip(
        xyz.map(|x| x * 10_000.)
            .into_iter()
            .chain(wxyz.map(|q| q * 32_767.)),
    ) {
        let x = scaled.round();
        if !(f64::from(i32::MIN)..=f64::from(i32::MAX)).contains(&x) {
            return None;
        }
        *target = x as i32;
    }
    Some(out)
}

/// N24a-41 uses a single 8 m anchor cell for all the links of one timeline.
/// An exact boundary belongs to the cell on the positive side.
pub fn anchor_cell(root: [f64; 3]) -> Option<[i32; 3]> {
    let cell = root.map(|x| (x / 8. + 0.5).floor());
    cell.iter()
        .all(|x| (f64::from(i32::MIN)..=f64::from(i32::MAX)).contains(x))
        .then(|| cell.map(|x| x as i32))
}

/// Append one row-major 3 x 4 link transform. The rotation columns are the
/// body's basis in world axes. Check translation after BOTH quantization and
/// conversion to f32, including for large offsets far from the chosen cell.
pub fn append_pose(out: &mut Vec<u8>, cell: [i32; 3], pose: [f64; 7]) -> Option<()> {
    let [px, py, pz, qw, qx, qy, qz] = pose;
    let [a, b, c, w, x, y, z] = quantize([px, py, pz], [qw, qx, qy, qz])?.map(f64::from);
    let scale = 2. / (w * w + x * x + y * y + z * z);
    let [dx, dy, dz] = cell.map(|v| 8. * f64::from(v));
    let m = [
        1. - scale * (y * y + z * z),
        scale * (x * y - z * w),
        scale * (x * z + y * w),
        a / 10_000. - dx,
        scale * (x * y + z * w),
        1. - scale * (x * x + z * z),
        scale * (y * z - x * w),
        b / 10_000. - dy,
        scale * (x * z - y * w),
        scale * (y * z + x * w),
        1. - scale * (x * x + y * y),
        c / 10_000. - dz,
    ]
    .map(|v| v as f32);
    let loss2 = [
        dx + f64::from(m[3]) - px,
        dy + f64::from(m[7]) - py,
        dz + f64::from(m[11]) - pz,
    ]
    .iter()
    .map(|v| v * v)
    .sum::<f64>();
    if !loss2.is_finite() || loss2 > 1e-8 {
        return None;
    }
    for v in m {
        // Opposite representatives give the same matrix, but a zero
        // product can carry a different sign bit into the packet digest.
        let value = if v == 0. { 0.0 } else { v };
        out.extend_from_slice(&value.to_le_bytes());
    }
    Some(())
}

/// Rising edges are measured at solver rate, including signals shorter than a
/// single display frame. A missing channel never generates a synthetic mark.
#[derive(Default, Clone, Copy)]
pub struct Signals {
    pub slip: bool,
    pub limit: bool,
    pub brownout: bool,
    pub failure: bool,
}

impl Signals {
    pub fn advance(&mut self, next: Self) -> impl Iterator<Item = &'static str> + use<> {
        let changes = [
            ("slip", !self.slip && next.slip),
            ("limit", !self.limit && next.limit),
            ("brownout", !self.brownout && next.brownout),
            ("failure", !self.failure && next.failure),
        ];
        *self = next;
        changes
            .into_iter()
            .filter_map(|(name, edge)| edge.then_some(name))
    }
}

const TEMPLATE: &str = include_str!("../../../viewer/replay/index.html");
const RENDERER: &str = include_str!("../../../viewer/replay/render.js");
const MARKER: &str = "<!--FROB-PACKET-BLOCKS-->";
const HEADER: &str = "<script type=\"application/json\" id=\"frob-header\">";
const END: &str = "</script>";

#[must_use]
pub const fn page_bytes() -> usize {
    TEMPLATE.len() + RENDERER.len() - "/* FROB_RENDERER */".len() - MARKER.len()
}

#[must_use]
pub const fn encoded_len(bytes: usize) -> usize {
    bytes.div_ceil(3).saturating_mul(4)
}

fn base64_into(out: &mut String, bytes: &[u8]) {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let symbol = |v: u32| char::from(TABLE[(v & 63) as usize]);
    for group in bytes.chunks(3) {
        let value = u32::from_be_bytes([
            0,
            group[0],
            group.get(1).copied().unwrap_or(0),
            group.get(2).copied().unwrap_or(0),
        ]);
        out.push(symbol(value >> 18));
        out.push(symbol(value >> 12));
        out.push(if group.len() > 1 {
            symbol(value >> 6)
        } else {
            '='
        });
        out.push(if group.len() > 2 { symbol(value) } else { '=' });
    }
}

fn escape_json(packet: &str) -> String {
    // Raw-text HTML parsing recognizes end tags even for application/json.
    let mut out = String::with_capacity(packet.len());
    for c in packet.chars() {
        match c {
            '<' => out.push_str("\\u003c"),
            '>' => out.push_str("\\u003e"),
            '&' => out.push_str("\\u0026"),
            '\u{2028}' => out.push_str("\\u2028"),
            '\u{2029}' => out.push_str("\\u2029"),
            _ => out.push(c),
        }
    }
    out
}

#[derive(Debug)]
pub struct Page {
    pub html: String,
    pub header_digest: Blake3,
    pub header_bytes: usize,
    pub encoded_bytes: usize,
}

/// Compute the exact byte count, including escape expansion, HTML framing and
/// padding, before encoding any block. Neither a path nor a clock enters the file.
pub fn page(packet: &CanonicalBytes, blocks: &[Vec<u8>]) -> Result<Page, usize> {
    let header = escape_json(packet.as_str());
    let header_digest = hash_blob(header.as_bytes());
    let tail = format!("<!-- frob-header-digest: {header_digest} -->");
    let tags: Vec<_> = (0..blocks.len())
        .map(|i| format!("<script type=\"application/octet-stream;base64\" id=\"frob-block-{i}\">"))
        .collect();
    let mut total = page_bytes() + HEADER.len() + header.len() + END.len() + tail.len();
    let mut encoded_bytes = 0_usize;
    for (tag, block) in tags.iter().zip(blocks) {
        let len = encoded_len(block.len());
        encoded_bytes = encoded_bytes.saturating_add(len);
        total = total
            .saturating_add(tag.len() + END.len())
            .saturating_add(len);
    }
    if page_bytes() > PAGE_BUDGET || total > EXPORT_BUDGET || total > HARD_LIMIT {
        return Err(total);
    }
    let template = TEMPLATE.replacen("/* FROB_RENDERER */", RENDERER, 1);
    let (before, after) = template.split_once(MARKER).ok_or(total)?;
    let mut html = String::with_capacity(total);
    html.push_str(before);
    html.push_str(HEADER);
    html.push_str(&header);
    html.push_str(END);
    for (tag, block) in tags.iter().zip(blocks) {
        html.push_str(tag);
        base64_into(&mut html, block);
        html.push_str(END);
    }
    html.push_str(after);
    html.push_str(&tail);
    debug_assert_eq!(html.len(), total);
    Ok(Page {
        html,
        header_digest,
        header_bytes: header.len(),
        encoded_bytes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nearest_ticks_include_both_ends_without_drift() {
        let clock = Clock::new((1, 1000), 10_000).expect("clock");
        let ticks: Vec<_> = (0..=10_000).filter(|t| clock.keep(*t)).collect();
        assert_eq!(ticks.len(), 601);
        assert_eq!(clock.frame_count(), Some(ticks.len()));
        assert_eq!(&ticks[..4], [0, 17, 33, 50]);
        assert_eq!(ticks.last(), Some(&10_000));
        let tie = Clock::new((1, 90), 6).expect("tie");
        assert!(!tie.keep(1));
        assert!(tie.keep(2));
        assert!(Clock::new((1, 0), 2).is_none());
        assert!(Clock::new((i64::MAX, 1), i64::MAX).is_none());
    }

    #[test]
    fn exact_packet_count_matches_partial_frames_and_slow_solvers() {
        for step in [(1, 30), (1, 60), (1, 90), (1, 500), (3, 1280), (1, 480)] {
            for steps in 1..=150 {
                let clock = Clock::new(step, steps).expect("positive clock");
                let kept = (0..=steps).filter(|tick| clock.keep(*tick)).count();
                assert_eq!(
                    clock.frame_count(),
                    Some(kept),
                    "{step:?} over {steps} ticks"
                );
            }
        }
    }

    #[test]
    fn quantization_preserves_position_and_orientation() {
        for i in -512..512 {
            let t = f64::from(i) / 313.;
            let p = [3.1 * t, t.sin(), t.cos() - 0.00005];
            let q = [t.cos(), t.sin() * 0.6, 0., t.sin() * 0.8];
            let b = quantize(p, q).expect("pose").map(f64::from);
            let distance = (0..3)
                .map(|j| (p[j] - b[j] / 10_000.).powi(2))
                .sum::<f64>()
                .sqrt();
            let length = b[3..].iter().map(|x| x * x).sum::<f64>().sqrt();
            let dot = (0..4).map(|j| q[j] * b[j + 3] / length).sum::<f64>();
            let angle = 2. * dot.abs().min(1.).acos().to_degrees();
            assert!(distance < 0.0001 && angle < 0.1);
        }
        assert!(quantize([f64::NAN; 3], [1., 0., 0., 0.]).is_none());
        assert!(quantize([0.; 3], [0.; 4]).is_none());
        assert!(quantize([214_749.; 3], [1., 0., 0., 0.]).is_none());
    }

    #[test]
    fn frame_row_layout_and_anchor_cell_roundtrip() {
        let cell = anchor_cell([20., -4., -20.]).expect("anchor");
        assert_eq!(cell, [3, 0, -2]);
        assert!(anchor_cell([f64::NAN, 0., 0.]).is_none());
        let mut bytes = Vec::new();
        let r = std::f64::consts::FRAC_1_SQRT_2;
        // A quarter turn around Z maps body X to world Y.
        append_pose(&mut bytes, cell, [20., -4., -20., r, 0., 0., r]).expect("row");
        assert_eq!(bytes.len(), ROW_BYTES);
        let row: Vec<_> = bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|&v| f32::from_le_bytes(v))
            .collect();
        assert_eq!(row, [0., -1., 0., -4., 1., 0., 0., -4., 0., 0., 1., -4.]);
        let position = [0, 1, 2].map(|i| 8. * f64::from(cell[i]) + f64::from(row[4 * i + 3]));
        assert_eq!(position, [20., -4., -20.]);
        // Offsets this large lose more than 0.1 mm in a single-precision row.
        assert!(append_pose(&mut bytes, cell, [100_000.001, 0., 0., 1., 0., 0., 0.]).is_none());
        assert_eq!(bytes.len(), ROW_BYTES);
    }

    #[test]
    fn opposite_quaternions_encode_the_same_row_even_at_half_turns() {
        let r = std::f64::consts::FRAC_1_SQRT_2;
        let encode = |[w, x, y, z]: [f64; 4]| {
            let mut bytes = Vec::new();
            append_pose(&mut bytes, [0; 3], [1., 2., 3., w, x, y, z]).expect("valid pose");
            bytes
        };
        for q in [[r, 0., 0., r], [0., r, r, 0.], [0., -0., r, -r]] {
            assert_eq!(encode(q), encode(q.map(|v| -v)));
        }
        assert_ne!(encode([r, 0., 0., r]), encode([r, 0., 0., -r]));
    }

    #[test]
    fn encoded_size_counts_padding_tags_and_the_trailing_digest() {
        for (input, expected) in [
            (&b""[..], ""),
            (b"f", "Zg=="),
            (b"fo", "Zm8="),
            (b"foo", "Zm9v"),
            (b"\xfb\xff\xff", "+///"),
            (b"foobar", "Zm9vYmFy"),
        ] {
            let mut out = String::new();
            base64_into(&mut out, input);
            assert_eq!(out, expected);
            assert_eq!(out.len(), encoded_len(input.len()));
        }
        let header = frob_core::json::admit(b"{}", &Default::default())
            .expect("header")
            .into_canonical()
            .expect("canonical");
        let result = page(&header, &[b"foo".to_vec(), b"x".to_vec()]).expect("small packet");
        assert_eq!((result.header_bytes, result.encoded_bytes), (2, 8));
        assert_eq!(result.header_digest, hash_blob(b"{}"));
        assert!(result.html.contains("id=\"frob-block-1\">eA==</script>"));
        assert!(result.html.ends_with(&format!(
            "<!-- frob-header-digest: {} -->",
            result.header_digest
        )));
        let base = result.html.len() - result.encoded_bytes;
        assert_eq!(
            page(&header, &[vec![0; 6_300_000], vec![0]]).expect_err("encoded overflow"),
            base + 8_400_004
        );
    }

    #[test]
    fn event_edges_are_sparse_and_can_recur() {
        let mut signals = Signals::default();
        let sample = Signals {
            slip: true,
            limit: true,
            ..Signals::default()
        };
        assert_eq!(
            signals.advance(sample).collect::<Vec<_>>(),
            ["slip", "limit"]
        );
        assert_eq!(signals.advance(sample).count(), 0);
        assert_eq!(signals.advance(Signals::default()).count(), 0);
        assert_eq!(signals.advance(sample).count(), 2);
        let alarm = Signals {
            failure: true,
            brownout: true,
            ..Signals::default()
        };
        assert_eq!(
            signals.advance(alarm).collect::<Vec<_>>(),
            ["brownout", "failure"]
        );
    }

    #[test]
    fn imported_names_cannot_end_the_script_or_inject_markup() {
        let name = "</sCrIpT><script>outside()</script>&\u{2028}\u{2029}/* FROB_RENDERER */";
        let escaped = escape_json(name);
        assert!(!escaped.contains(['<', '>', '&', '\u{2028}', '\u{2029}']));
        let json = format!("\"{escaped}\"");
        let value = frob_core::json::admit(json.as_bytes(), &Default::default()).expect("name");
        assert_eq!(value.value().as_str(), Some(name));
        let packet = to_canonical(name).expect("canonical");
        let html = page(&packet, &[]).expect("budget").html;
        assert_eq!(html.matches("</script>").count(), 2);
        assert!(!html.contains("<script>outside()"));
        assert!(!html.contains(MARKER));
        assert_eq!(html.matches("/* FROB_RENDERER */").count(), 1);
        assert!(html.len() <= PAGE_BUDGET);
    }
}
