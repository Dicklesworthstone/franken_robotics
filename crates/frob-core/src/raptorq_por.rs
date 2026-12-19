#![deny(unsafe_code)]

//! Lever M15 (Recipe A): Clean-room GF(256) Cauchy MDS Self-Healing Repair + BLAKE3
//! Merkle Proof-of-Retrievability (PoR) durability layer for `.frun` Chronicle chunks
//! (`RCB-20`, `§1.1` / `§11.10` / `§11.13`, `docs/provenance/LEGAL.md`).
//!
//! Uses strictly public-domain GF(256) Cauchy MDS erasure coding (Reed & Solomon 1960;
//! Cauchy matrices 1995) with `2%` systematic parity overhead (`>= 2` repair blocks) and
//! domain-separated `fs-blake3` Merkle inclusion proofs (`O(log N)` sub-chunk verification).
//! Bit-exact self-healing up to `R` corrupted/missing blocks (`>= 1.5%` loss); fails closed
//! with exact corrupted block diagnostics on `> R` corruption (e.g., `10%` loss).
//!
//! Determinism class D0; zero `unsafe`; zero `serde`; zero stdout/stderr (rule L-7).

/// Domain separation prefix for Merkle leaf hashes (`frob.por.leaf/1`).
const LEAF_DOMAIN: &[u8] = b"frob.por.leaf/1\0";
/// Domain separation prefix for Merkle internal node hashes (`frob.por.node/1`).
const NODE_DOMAIN: &[u8] = b"frob.por.node/1\0";

/// Primitive polynomial `x^8 + x^4 + x^3 + x^2 + 1` (`0x11d`) over GF(256).
const GF256_POLY: u16 = 0x11d;

/// Maximum combined `data_blocks + parity_blocks` supported in GF(256) (`<= 255`).
pub const MAX_TOTAL_BLOCKS: usize = 250;

/// Multiply two elements in GF(256) modulo `0x11d` (exact, branch-free loop, zero tables).
#[inline]
#[must_use]
pub const fn gf_mul(mut a: u8, mut b: u8) -> u8 {
    let mut acc: u8 = 0;
    let mut i = 0;
    while i < 8 {
        if (b & 1) != 0 {
            acc ^= a;
        }
        let hi = a & 0x80;
        a <<= 1;
        if hi != 0 {
            a ^= (GF256_POLY & 0xff) as u8;
        }
        b >>= 1;
        i += 1;
    }
    acc
}

/// Exact multiplicative inverse in GF(256) via Fermat's Little Theorem (`a^254`).
#[inline]
#[must_use]
pub const fn gf_inv(a: u8) -> u8 {
    if a == 0 {
        return 0;
    }
    let mut res: u8 = 1;
    let mut base = a;
    let mut exp: u8 = 254;
    while exp > 0 {
        if (exp & 1) != 0 {
            res = gf_mul(res, base);
        }
        base = gf_mul(base, base);
        exp >>= 1;
    }
    res
}

/// Cauchy parity matrix entry `C[r, k] = 1 / (x_r ^ y_k)` over GF(256), where
/// `y_k = k as u8` (`0..K`) and `x_r = (K + r) as u8` (`K..K+R`). Distinct elements
/// guarantee every square submatrix is non-singular (MDS property).
#[inline]
#[must_use]
fn cauchy_entry(k: usize, r: usize, data_blocks: usize) -> u8 {
    let x_r = (data_blocks + r) as u8;
    let y_k = k as u8;
    gf_inv(x_r ^ y_k)
}

/// Structured fail-closed durability errors.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DurabilityError {
    EmptyPayload,
    InvalidGeometry {
        detail: String,
    },
    UnrepairableCorruption {
        corrupted_blocks: Vec<usize>,
        max_repairable: usize,
        merkle_root_hex: String,
    },
    MerkleVerificationFailed {
        block_index: usize,
    },
    MatrixSingular,
}

/// `O(log N)` BLAKE3 Merkle inclusion proof for a single block inside a protected chunk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MerklePorProof {
    pub block_index: usize,
    pub leaf_hash: [u8; 32],
    /// `(sibling_hash, sibling_is_right)` from leaf to root.
    pub siblings: Vec<([u8; 32], bool)>,
}

/// Self-healing `.frun` chunk protected by GF(256) Cauchy parity blocks and BLAKE3 Merkle PoR.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProtectedChunk {
    pub original_len: usize,
    pub block_size: usize,
    pub data_blocks: usize,
    pub parity_blocks: usize,
    /// `data_blocks` systematic blocks followed by `parity_blocks` Cauchy repair blocks.
    pub blocks: Vec<Vec<u8>>,
    /// Domain-separated leaf hashes for every block (`len == data_blocks + parity_blocks`).
    pub leaf_hashes: Vec<[u8; 32]>,
    /// BLAKE3 Merkle root committing to all `data_blocks + parity_blocks` leaves.
    pub merkle_root: [u8; 32],
}

/// Successful recovery telemetry returned by [`ProtectedChunk::verify_and_recover`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecoveryReport {
    pub payload: Vec<u8>,
    pub healed_blocks: Vec<usize>,
    pub merkle_root_hex: String,
}

fn hash_leaf(index: usize, data: &[u8]) -> [u8; 32] {
    let idx_bytes = (index as u64).to_le_bytes();
    let mut buf = Vec::with_capacity(LEAF_DOMAIN.len() + 8 + data.len());
    buf.extend_from_slice(LEAF_DOMAIN);
    buf.extend_from_slice(&idx_bytes);
    buf.extend_from_slice(data);
    *fs_blake3::hash_bytes(&buf).as_bytes()
}

fn hash_node(left: &[u8; 32], right: &[u8; 32]) -> [u8; 32] {
    let mut buf = [0u8; 16 + 64];
    buf[..16].copy_from_slice(NODE_DOMAIN);
    buf[16..48].copy_from_slice(left);
    buf[48..80].copy_from_slice(right);
    *fs_blake3::hash_bytes(&buf).as_bytes()
}

fn build_merkle_levels(leaves: &[[u8; 32]]) -> Vec<Vec<[u8; 32]>> {
    let mut levels = Vec::new();
    let mut cur = leaves.to_vec();
    levels.push(cur.clone());
    while cur.len() > 1 {
        let mut next = Vec::with_capacity(cur.len().div_ceil(2));
        let mut i = 0;
        while i < cur.len() {
            let left = cur[i];
            let right = if i + 1 < cur.len() {
                cur[i + 1]
            } else {
                cur[i]
            };
            next.push(hash_node(&left, &right));
            i += 2;
        }
        levels.push(next.clone());
        cur = next;
    }
    levels
}

/// Verify an `O(log N)` BLAKE3 Merkle Proof-of-Retrievability for a single block payload.
#[must_use]
pub fn verify_merkle_por(
    block_data: &[u8],
    proof: &MerklePorProof,
    expected_root: &[u8; 32],
) -> bool {
    let computed_leaf = hash_leaf(proof.block_index, block_data);
    if computed_leaf != proof.leaf_hash {
        return false;
    }
    let mut acc = computed_leaf;
    for &(sib, sib_is_right) in &proof.siblings {
        acc = if sib_is_right {
            hash_node(&acc, &sib)
        } else {
            hash_node(&sib, &acc)
        };
    }
    acc == *expected_root
}

/// Format a 32-byte digest as 64 lowercase hex characters.
#[must_use]
pub fn hex_32(bytes: &[u8; 32]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(64);
    for &b in bytes {
        out.push(HEX[usize::from(b >> 4)] as char);
        out.push(HEX[usize::from(b & 0x0f)] as char);
    }
    out
}

impl ProtectedChunk {
    /// Encode `payload` into `data_blocks` systematic blocks plus `>= 2%` (at least 2)
    /// GF(256) Cauchy MDS repair blocks, committing all blocks under a BLAKE3 Merkle PoR tree.
    pub fn encode(payload: &[u8], target_data_blocks: usize) -> Result<Self, DurabilityError> {
        if payload.is_empty() {
            return Err(DurabilityError::EmptyPayload);
        }
        let k = target_data_blocks.clamp(2, 200);
        // 2% parity overhead (minimum 2 repair blocks so >= 1.5% loss is always strictly repairable)
        let r = k.div_ceil(50).max(2);
        if k + r > MAX_TOTAL_BLOCKS {
            return Err(DurabilityError::InvalidGeometry {
                detail: format!(
                    "data_blocks ({k}) + parity_blocks ({r}) exceeds {MAX_TOTAL_BLOCKS}"
                ),
            });
        }
        let block_size = payload.len().div_ceil(k).max(1);
        let mut blocks: Vec<Vec<u8>> = Vec::with_capacity(k + r);
        for b in 0..k {
            let mut blk = vec![0u8; block_size];
            let start = b * block_size;
            if start < payload.len() {
                let end = (start + block_size).min(payload.len());
                if let Some(src) = payload.get(start..end) {
                    blk[..src.len()].copy_from_slice(src);
                }
            }
            blocks.push(blk);
        }

        // Compute `r` GF(256) Cauchy parity blocks
        for p in 0..r {
            let mut parity = vec![0u8; block_size];
            for (d_idx, data_blk) in blocks.iter().take(k).enumerate() {
                let coeff = cauchy_entry(d_idx, p, k);
                for (dst, &src) in parity.iter_mut().zip(data_blk.iter()) {
                    *dst ^= gf_mul(coeff, src);
                }
            }
            blocks.push(parity);
        }

        let leaf_hashes: Vec<[u8; 32]> = blocks
            .iter()
            .enumerate()
            .map(|(idx, blk)| hash_leaf(idx, blk))
            .collect();
        let levels = build_merkle_levels(&leaf_hashes);
        let merkle_root = levels
            .last()
            .and_then(|top| top.first())
            .copied()
            .ok_or_else(|| DurabilityError::InvalidGeometry {
                detail: "empty Merkle tree".to_owned(),
            })?;

        Ok(Self {
            original_len: payload.len(),
            block_size,
            data_blocks: k,
            parity_blocks: r,
            blocks,
            leaf_hashes,
            merkle_root,
        })
    }

    /// Generate an `O(log N)` BLAKE3 Merkle Proof-of-Retrievability for block `block_index`.
    pub fn merkle_proof(&self, block_index: usize) -> Result<MerklePorProof, DurabilityError> {
        if block_index >= self.leaf_hashes.len() {
            return Err(DurabilityError::MerkleVerificationFailed { block_index });
        }
        let levels = build_merkle_levels(&self.leaf_hashes);
        let mut siblings = Vec::with_capacity(levels.len().saturating_sub(1));
        let mut idx = block_index;
        for level in levels.iter().take(levels.len().saturating_sub(1)) {
            let is_right = (idx & 1) == 1;
            let sib_idx = if is_right {
                idx - 1
            } else if idx + 1 < level.len() {
                idx + 1
            } else {
                idx
            };
            siblings.push((level[sib_idx], !is_right));
            idx /= 2;
        }
        Ok(MerklePorProof {
            block_index,
            leaf_hash: self.leaf_hashes[block_index],
            siblings,
        })
    }

    /// Audit every block against its committed Merkle leaf hash and self-heal up to
    /// `self.parity_blocks` corrupted blocks via exact GF(256) Gaussian inversion.
    /// Fails closed with exact corrupted block indices when `corrupted.len() > parity_blocks`.
    pub fn verify_and_recover(&self) -> Result<RecoveryReport, DurabilityError> {
        let Some(total) = self.data_blocks.checked_add(self.parity_blocks) else {
            return Err(DurabilityError::InvalidGeometry {
                detail: "block count overflow".to_owned(),
            });
        };
        if self.data_blocks == 0
            || self.block_size == 0
            || total > MAX_TOTAL_BLOCKS
            || self.blocks.len() != total
            || self.leaf_hashes.len() != total
        {
            return Err(DurabilityError::InvalidGeometry {
                detail: format!(
                    "invalid chunk geometry: k={}, r={}, block_size={}, blocks={}, leaves={}",
                    self.data_blocks,
                    self.parity_blocks,
                    self.block_size,
                    self.blocks.len(),
                    self.leaf_hashes.len()
                ),
            });
        }
        let max_payload = self.data_blocks.saturating_mul(self.block_size);
        if self.original_len > max_payload {
            return Err(DurabilityError::InvalidGeometry {
                detail: format!(
                    "original_len ({}) exceeds data capacity ({max_payload})",
                    self.original_len
                ),
            });
        }
        let levels = build_merkle_levels(&self.leaf_hashes);
        let recomputed_root = levels
            .last()
            .and_then(|top| top.first())
            .copied()
            .unwrap_or([0u8; 32]);
        if recomputed_root != self.merkle_root {
            return Err(DurabilityError::MerkleVerificationFailed { block_index: 0 });
        }

        let mut good_indices = Vec::with_capacity(total);
        let mut corrupted_blocks = Vec::new();
        for (idx, (blk, &expected_leaf)) in
            self.blocks.iter().zip(self.leaf_hashes.iter()).enumerate()
        {
            if blk.len() == self.block_size && hash_leaf(idx, blk) == expected_leaf {
                good_indices.push(idx);
            } else {
                corrupted_blocks.push(idx);
            }
        }

        let root_hex = hex_32(&self.merkle_root);
        if corrupted_blocks.is_empty() {
            let payload = self.assemble_payload(&self.blocks[..self.data_blocks]);
            return Ok(RecoveryReport {
                payload,
                healed_blocks: Vec::new(),
                merkle_root_hex: root_hex,
            });
        }

        if corrupted_blocks.len() > self.parity_blocks {
            return Err(DurabilityError::UnrepairableCorruption {
                corrupted_blocks,
                max_repairable: self.parity_blocks,
                merkle_root_hex: root_hex,
            });
        }

        // Select the first `k` intact blocks (systematic + parity) and invert their `k x k` encoding submatrix
        let k = self.data_blocks;
        let chosen = &good_indices[..k];
        let mut mat = vec![vec![0u8; k]; k];
        for (row_i, &blk_idx) in chosen.iter().enumerate() {
            if blk_idx < k {
                mat[row_i][blk_idx] = 1;
            } else {
                let p = blk_idx - k;
                for (col_j, cell) in mat[row_i].iter_mut().enumerate().take(k) {
                    *cell = cauchy_entry(col_j, p, k);
                }
            }
        }

        let inv = invert_gf256_matrix(&mat)?;
        let mut recovered_data = vec![vec![0u8; self.block_size]; k];
        for out_row in 0..k {
            for (in_col, &src_blk_idx) in chosen.iter().enumerate() {
                let coeff = inv[out_row][in_col];
                if coeff == 0 {
                    continue;
                }
                let src_blk = &self.blocks[src_blk_idx];
                for (dst_b, &src_b) in recovered_data[out_row].iter_mut().zip(src_blk.iter()) {
                    *dst_b ^= gf_mul(coeff, src_b);
                }
            }
            // Cryptographically verify every healed data block against its committed Merkle leaf!
            if hash_leaf(out_row, &recovered_data[out_row]) != self.leaf_hashes[out_row] {
                return Err(DurabilityError::MerkleVerificationFailed {
                    block_index: out_row,
                });
            }
        }

        let payload = self.assemble_payload(&recovered_data);
        Ok(RecoveryReport {
            payload,
            healed_blocks: corrupted_blocks,
            merkle_root_hex: root_hex,
        })
    }

    fn assemble_payload(&self, data_blocks: &[Vec<u8>]) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.original_len);
        for blk in data_blocks {
            let rem = self.original_len.saturating_sub(out.len());
            if rem == 0 {
                break;
            }
            let take = rem.min(blk.len());
            out.extend_from_slice(&blk[..take]);
        }
        out
    }
}

/// Exact Gauss-Jordan inversion over GF(256).
fn invert_gf256_matrix(matrix: &[Vec<u8>]) -> Result<Vec<Vec<u8>>, DurabilityError> {
    let n = matrix.len();
    let mut a = matrix.to_vec();
    let mut inv = vec![vec![0u8; n]; n];
    for (i, row) in inv.iter_mut().enumerate() {
        row[i] = 1;
    }

    for col in 0..n {
        let mut pivot_row = None;
        for (r, row) in a.iter().enumerate().skip(col) {
            if row[col] != 0 {
                pivot_row = Some(r);
                break;
            }
        }
        let Some(p) = pivot_row else {
            return Err(DurabilityError::MatrixSingular);
        };
        if p != col {
            a.swap(col, p);
            inv.swap(col, p);
        }
        let scale = gf_inv(a[col][col]);
        for j in 0..n {
            a[col][j] = gf_mul(a[col][j], scale);
            inv[col][j] = gf_mul(inv[col][j], scale);
        }
        for r in 0..n {
            if r == col {
                continue;
            }
            let factor = a[r][col];
            if factor == 0 {
                continue;
            }
            for j in 0..n {
                a[r][j] ^= gf_mul(factor, a[col][j]);
                inv[r][j] ^= gf_mul(factor, inv[col][j]);
            }
        }
    }
    Ok(inv)
}
