//! Four-entry region palette and packed two-bit selectors per band brick
//! (bead `N19b-01`, §19.4, KA-428).

use crate::brick::codec::{BRICK_DIM, BRICK_SAMPLES, BrickError, linear_index};

/// Number of packed two-bit selector bytes (`512 * 2 / 8 = 128` bytes, 12.5% of samples).
pub const BRICK_SELECTORS_BYTES: usize = BRICK_SAMPLES / 4;

/// Number of palette entries per brick (`4`).
pub const BRICK_PALETTE_ENTRIES: usize = 4;

/// Serialized size of the palette header (`4 * 2 = 8` bytes).
pub const BRICK_PALETTE_BYTES: usize = BRICK_PALETTE_ENTRIES * 2;

/// Sentinel value marking an unused entry in the 4-entry region palette.
pub const PALETTE_UNUSED: u16 = 0xFFFF;

/// Four-entry region identifier palette stored in the final 8 bytes of a brick record.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct RegionPalette {
    pub entries: [u16; BRICK_PALETTE_ENTRIES],
}

impl RegionPalette {
    /// Empty palette with all four entries marked unused (`0xFFFF`).
    pub const EMPTY: Self = Self {
        entries: [PALETTE_UNUSED; BRICK_PALETTE_ENTRIES],
    };

    /// Single-region palette with `region_id` in slot 0 and slots 1..4 unused.
    #[must_use]
    pub const fn single(region_id: u16) -> Self {
        Self {
            entries: [region_id, PALETTE_UNUSED, PALETTE_UNUSED, PALETTE_UNUSED],
        }
    }

    /// Look up the region identifier selected by 2-bit selector at linear `index` (`0..512`).
    #[must_use]
    pub const fn region_at_index(
        &self,
        selectors: &[u8; BRICK_SELECTORS_BYTES],
        index: usize,
    ) -> u16 {
        let slot = get_selector_unchecked(selectors, index);
        self.entries[slot as usize]
    }
}

/// Const-friendly selector extraction for validated linear index `0..512`.
#[inline]
const fn get_selector_unchecked(selectors: &[u8; BRICK_SELECTORS_BYTES], index: usize) -> u8 {
    let byte = selectors[index / 4];
    let shift = (index % 4) * 2;
    (byte >> shift) & 0b11
}

/// Extract the 2-bit region selector (`0..4`) for sample `index` (`0..512`).
///
/// Little-endian 2-bit packing: sample `0` is bits `[1:0]` of byte `0`;
/// sample `511` is bits `[7:6]` (top two bits) of byte `127`.
pub fn get_selector(
    selectors: &[u8; BRICK_SELECTORS_BYTES],
    index: usize,
) -> Result<u8, BrickError> {
    if index >= BRICK_SAMPLES {
        return Err(BrickError::SampleIndexOutOfRange { index });
    }
    Ok(get_selector_unchecked(selectors, index))
}

/// Write a 2-bit region selector `slot ∈ 0..4` for sample `index ∈ 0..512`.
pub fn set_selector(
    selectors: &mut [u8; BRICK_SELECTORS_BYTES],
    index: usize,
    slot: u8,
) -> Result<(), BrickError> {
    if index >= BRICK_SAMPLES {
        return Err(BrickError::SampleIndexOutOfRange { index });
    }
    if slot >= BRICK_PALETTE_ENTRIES as u8 {
        return Err(BrickError::SelectorOutOfRange { slot });
    }
    let byte_idx = index / 4;
    let shift = (index % 4) * 2;
    let mask = !(0b11u8 << shift);
    selectors[byte_idx] = (selectors[byte_idx] & mask) | ((slot & 0b11) << shift);
    Ok(())
}

/// Pack 512 per-sample region identifiers into `(RegionPalette, selectors, palette_overflow)`.
///
/// - When at most 4 distinct region IDs appear, every sample maps losslessly to its
///   palette slot and `palette_overflow = false` (entries sorted ascending by region ID).
/// - When more than 4 distinct region IDs appear, `palette_overflow = true`, the 4 most
///   frequent regions (tie-broken by ascending region ID) occupy the palette, and each
///   sample whose region was excluded maps to the palette slot of the nearest in-brick
///   sample belonging to one of the 4 palette entries (tie-broken by lowest linear index),
///   guaranteeing every decoded sample returns one of the four palette entries (`N19b-01` §1).
#[must_use]
pub fn pack_regions(
    regions: &[u16; BRICK_SAMPLES],
) -> (RegionPalette, [u8; BRICK_SELECTORS_BYTES], bool) {
    // Count distinct region frequencies without heap allocation beyond a small Vec.
    let mut counts: Vec<(u16, u16)> = Vec::new();
    for &r in regions {
        if let Some(pair) = counts.iter_mut().find(|(id, _)| *id == r) {
            pair.1 += 1;
        } else {
            counts.push((r, 1));
        }
    }

    let overflow = counts.len() > BRICK_PALETTE_ENTRIES;
    if overflow {
        // Select top 4 by descending frequency, tie-break by ascending region ID.
        counts.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        counts.truncate(BRICK_PALETTE_ENTRIES);
    }
    // Canonical ascending order inside the palette header.
    counts.sort_by_key(|&(id, _)| id);

    let mut entries = [PALETTE_UNUSED; BRICK_PALETTE_ENTRIES];
    for (slot, &(id, _)) in counts.iter().enumerate() {
        entries[slot] = id;
    }
    let palette = RegionPalette { entries };
    let used_slots = counts.len();

    let mut selectors = [0u8; BRICK_SELECTORS_BYTES];
    let mut direct_slot = [None::<u8>; BRICK_SAMPLES];

    for (idx, &r) in regions.iter().enumerate() {
        for (slot, &entry) in entries.iter().enumerate().take(used_slots) {
            if entry == r {
                direct_slot[idx] = Some(slot as u8);
                break;
            }
        }
    }

    for k in 0..BRICK_DIM {
        for j in 0..BRICK_DIM {
            for i in 0..BRICK_DIM {
                let idx = linear_index(i, j, k);
                let slot = match direct_slot[idx] {
                    Some(s) => s,
                    None => nearest_in_palette_slot(i, j, k, &direct_slot),
                };
                let byte_idx = idx / 4;
                let shift = (idx % 4) * 2;
                selectors[byte_idx] |= (slot & 0b11) << shift;
            }
        }
    }

    (palette, selectors, overflow)
}

fn nearest_in_palette_slot(
    i: usize,
    j: usize,
    k: usize,
    direct_slot: &[Option<u8>; BRICK_SAMPLES],
) -> u8 {
    let mut best_dist_sq = usize::MAX;
    let mut best_slot = 0u8;
    for nk in 0..BRICK_DIM {
        let dz = k.abs_diff(nk);
        for nj in 0..BRICK_DIM {
            let dy = j.abs_diff(nj);
            for ni in 0..BRICK_DIM {
                let nidx = linear_index(ni, nj, nk);
                let Some(slot) = direct_slot[nidx] else {
                    continue;
                };
                let dx = i.abs_diff(ni);
                let d2 = dx * dx + dy * dy + dz * dz;
                if d2 < best_dist_sq {
                    best_dist_sq = d2;
                    best_slot = slot;
                }
            }
        }
    }
    best_slot
}
