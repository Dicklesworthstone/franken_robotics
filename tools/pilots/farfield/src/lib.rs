#![deny(unsafe_code)]

//! Standalone CPU pilot for `PILOT-FARFIELD-01` (`N19c-33`, `WP-73`, §19.21,
//! `KILL-FARFIELD`, `GATE-HAB-15`).
//!
//! Measures far-field tile reuse across 100 forks of a 256×256-tile (16×16-cell)
//! exact-integer thin-film lubrication + sliding-contact lattice on three variants
//! (`two-room-dry`, `two-room-wet`, `open-plan`) plus three planted negative controls
//! (`key-without-events`, `recompute-flags`, `key-without-stencil`) and counterexample
//! `CXH-C` (`N19c-33:cxh-c`).

use std::collections::HashMap;
use std::fmt::Write as _;
use std::fs;
use std::hash::{BuildHasher, Hasher};
use std::path::Path;
use std::time::Instant;

/// Repository-relative path to the frozen pre-registered protocol.
pub const PROTOCOL_PATH: &str = "docs/pilots/habitat-farfield.md";

/// BLAKE3 digest of `docs/pilots/habitat-farfield.md` frozen before execution.
pub const PROTOCOL_BLAKE3: &str =
    "14c1ba099a7ff076bb7b9290a840b51f12a74ee7a86b245f7f020f5c912fa799";

/// Registered pilot grid dimensions (`256 × 256` tiles, `16 × 16` cells per tile).
pub const GRID_TILES_X: usize = 256;
pub const GRID_TILES_Y: usize = 256;
pub const TILE_CELLS: usize = 16;
pub const CELLS_PER_TILE: usize = TILE_CELLS * TILE_CELLS; // 256 cells = 1,024 bytes of u32
pub const WALL_X_LEFT: usize = 127;
pub const DOORWAY_Y_START: usize = 126;
pub const DOORWAY_Y_END: usize = 130;

/// Pre-fork setup substeps and fork-window substep horizon.
pub const SETUP_SUBSTEPS: usize = 4;
pub const FORK_SUBSTEPS: usize = 20;
pub const DEFAULT_NUM_FORKS: usize = 100;
pub const DEFAULT_SEED: u64 = 0x5eed_0f21;

/// Registered falsifier bounds (`N19c-33` §5).
pub const FALSIFIER_MAX_DIRTY_FRACTION: f64 = 0.0421;
pub const FALSIFIER_MAX_BOOKKEEPING_FRACTION: f64 = 0.05;
/// Minimum admitted living-field share `a` for reuse eligibility (`§19.21`, `KILL-FARFIELD`).
pub const MIN_ADMITTED_FIELD_SHARE_A: f64 = 0.80;
/// Default E0 envelope memory limit in bytes (`16 GiB`).
pub const E0_MEMORY_LIMIT_BYTES: u64 = 16 * 1024 * 1024 * 1024;

/// Integer lubrication denominator `2^28` (exact right-shift by 28 bits).
const LUBRICATION_SHIFT: u32 = 28;

/// Domain tag for `TileKey` (`24` bytes).
const TILE_KEY_DOMAIN: &[u8; 24] = b"frob.farfield.tilekey/1\0";
const FIELD_KIND_THIN_FILM: u32 = 1;
const MATH_CONTRACT_VER: u32 = 1;
const KERNEL_VER: u32 = 1;

/// 32-byte BLAKE3 digest.
pub type Digest = [u8; 32];

/// 16×16 cell tile of exact integer film quanta (`u32`, `1 quantum = 1 um`).
pub type TileData = [u32; CELLS_PER_TILE];

/// Fast deterministic identity hasher for already-uniform 32-byte BLAKE3 digests.
#[derive(Default, Clone, Copy)]
pub struct DigestHasher(u64);

impl Hasher for DigestHasher {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        if bytes.len() >= 8 {
            let mut arr = [0u8; 8];
            arr.copy_from_slice(&bytes[..8]);
            self.0 = u64::from_le_bytes(arr);
        } else {
            let mut acc = 0u64;
            for (i, &b) in bytes.iter().enumerate() {
                acc |= (b as u64) << (8 * i);
            }
            self.0 = acc;
        }
    }
}

#[derive(Default, Clone, Copy)]
pub struct DigestBuildHasher;

impl BuildHasher for DigestBuildHasher {
    type Hasher = DigestHasher;

    fn build_hasher(&self) -> Self::Hasher {
        DigestHasher::default()
    }
}

pub type DigestMap<V> = HashMap<Digest, V, DigestBuildHasher>;

/// Compute the exact BLAKE3 digest of arbitrary bytes.
#[must_use]
pub fn blake3_bytes(data: &[u8]) -> Digest {
    *blake3::hash(data).as_bytes()
}

/// Format a 32-byte digest as lowercase hex.
#[must_use]
pub fn digest_to_hex(d: &Digest) -> String {
    let mut s = String::with_capacity(64);
    for b in d {
        let _ = write!(s, "{b:02x}");
    }
    s
}

/// Verify the protocol file on disk matches `PROTOCOL_BLAKE3` (`protocol-edited-after-registration`).
pub fn verify_protocol_digest(protocol_path: &Path) -> Result<String, String> {
    let bytes = fs::read(protocol_path)
        .map_err(|e| format!("failed reading protocol {}: {e}", protocol_path.display()))?;
    let hex = digest_to_hex(&blake3_bytes(&bytes));
    if hex != PROTOCOL_BLAKE3 {
        return Err(format!(
            "protocol-edited-after-registration: expected blake3:{PROTOCOL_BLAKE3}, observed blake3:{hex}"
        ));
    }
    Ok(hex)
}

/// Domain-separated sentinel digest for an out-of-bounds neighbour face.
#[must_use]
pub fn oob_sentinel_digest() -> Digest {
    blake3_bytes(b"frob.farfield.sentinel.oob/1")
}

/// Domain-separated sentinel digest for an impermeable wall neighbour face.
#[must_use]
pub fn wall_sentinel_digest() -> Digest {
    blake3_bytes(b"frob.farfield.sentinel.wall/1")
}

/// Exact BLAKE3 content digest of a 16×16 `u32` tile (`1,024` little-endian bytes).
#[must_use]
pub fn tile_content_digest(tile: &TileData) -> Digest {
    let mut buf = [0u8; CELLS_PER_TILE * 4];
    for (i, &cell) in tile.iter().enumerate() {
        let le = cell.to_le_bytes();
        let base = i * 4;
        buf[base] = le[0];
        buf[base + 1] = le[1];
        buf[base + 2] = le[2];
        buf[base + 3] = le[3];
    }
    blake3_bytes(&buf)
}

/// Exact content digest of an all-dry tile (`[0u32; 256]`).
#[must_use]
pub fn dry_tile_digest() -> Digest {
    tile_content_digest(&[0u32; CELLS_PER_TILE])
}

// ---------------------------------------------------------------------------
// Analytic known-answer formulas and CXH-C claim checker
// ---------------------------------------------------------------------------

/// Fork cost fraction `C = (1 - a) + a * d + b` (§19.21).
#[must_use]
pub fn fork_cost(a: f64, d: f64, b: f64) -> f64 {
    (1.0 - a) + a * d + b
}

/// Speedup factor `1 / C`.
#[must_use]
pub fn fork_factor(a: f64, d: f64, b: f64) -> f64 {
    1.0 / fork_cost(a, d, b)
}

/// Ceiling speedup factor when every far tile is clean (`d = 0`): `1 / ((1 - a) + b)`.
#[must_use]
pub fn ceiling_factor(a: f64, b: f64) -> f64 {
    1.0 / ((1.0 - a) + b)
}

/// Dirty fraction threshold `d` that achieves `target_factor` at `(a, b)`:
/// `d = (1 / target_factor - (1 - a) - b) / a`.
#[must_use]
pub fn threshold_dirty_fraction(a: f64, b: f64, target_factor: f64) -> f64 {
    ((1.0 / target_factor) - (1.0 - a) - b) / a
}

/// Worst-case 1D row stencil cone dirty tile-updates over `k` substeps: `k * (k + 1) / 2`.
#[must_use]
pub fn row_cone_dirty_updates(k: u64) -> u64 {
    k * (k + 1) / 2
}

/// Worst-case 2D square stencil cone dirty tile-updates over `k` substeps:
/// `sum_{t=0}^{k-1} (2t + 1)^2 = k * (2k - 1) * (2k + 1) / 3`.
#[must_use]
pub fn plane_cone_dirty_updates(k: u64) -> u64 {
    k * (2 * k - 1) * (2 * k + 1) / 3
}

/// Parsed synthetic claim fixture (e.g., `tools/pilots/farfield/fixtures/cxh-c.toml`).
#[derive(Debug, Clone)]
pub struct ClaimFixture {
    pub id: String,
    pub plant: String,
    pub synthetic: bool,
    pub scope: String,
    pub claim: String,
    pub claimed_factor: f64,
    pub field_share_a: f64,
    pub bookkeeping_b: f64,
    pub dirty_fraction_d: f64,
    pub min_admitted_field_share_a: f64,
}

/// Result of auditing a reuse claim against the §19.21 ceiling and scope rule.
#[derive(Debug, Clone)]
pub struct ClaimDecision {
    pub fixture_id: String,
    pub accepted: bool,
    pub cost_floor: f64,
    pub ceiling_factor: f64,
    pub reason: String,
}

/// Parse a flat key-value TOML claim fixture without external TOML dependencies.
pub fn parse_claim_toml(src: &str) -> Result<ClaimFixture, String> {
    let mut map: HashMap<String, String> = HashMap::new();
    for raw_line in src.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            return Err(format!("invalid TOML line: {line}"));
        };
        let key = k.trim().to_owned();
        let val = v.trim().trim_matches('"').to_owned();
        map.insert(key, val);
    }
    let get_str = |k: &str| -> Result<String, String> {
        map.get(k)
            .cloned()
            .ok_or_else(|| format!("missing key `{k}` in claim fixture"))
    };
    let get_f64 = |k: &str| -> Result<f64, String> {
        get_str(k)?
            .parse::<f64>()
            .map_err(|e| format!("invalid f64 for `{k}`: {e}"))
    };
    let synthetic = get_str("synthetic")? == "true";
    Ok(ClaimFixture {
        id: get_str("id")?,
        plant: get_str("plant")?,
        synthetic,
        scope: get_str("scope")?,
        claim: get_str("claim")?,
        claimed_factor: get_f64("claimed_factor")?,
        field_share_a: get_f64("field_share_a")?,
        bookkeeping_b: get_f64("bookkeeping_b")?,
        dirty_fraction_d: get_f64("dirty_fraction_d")?,
        min_admitted_field_share_a: get_f64("min_admitted_field_share_a")?,
    })
}

/// Evaluate a fork-reuse claim against the §19.21 ceiling and `a >= 0.8` field-tile rule.
#[must_use]
pub fn evaluate_claim(f: &ClaimFixture) -> ClaimDecision {
    let cost_floor = fork_cost(f.field_share_a, f.dirty_fraction_d, f.bookkeeping_b);
    let ceil = 1.0 / cost_floor;
    let mut reasons = Vec::new();
    if f.scope != "field-tiles" {
        reasons.push(format!(
            "scope `{}` violates rule that reuse is limited to field tiles where a >= {:.1}",
            f.scope, MIN_ADMITTED_FIELD_SHARE_A
        ));
    }
    if f.field_share_a < MIN_ADMITTED_FIELD_SHARE_A {
        reasons.push(format!(
            "field share a = {:.2} is below the a >= {:.1} field-tile reuse threshold (cost floor = {:.2}, ceiling factor = {:.2})",
            f.field_share_a, MIN_ADMITTED_FIELD_SHARE_A, cost_floor, ceil
        ));
    }
    if f.claimed_factor > ceil {
        reasons.push(format!(
            "claimed factor {:.2} exceeds ceiling {:.2} (cost floor {:.2}) at a = {:.2}, b = {:.2}",
            f.claimed_factor, ceil, cost_floor, f.field_share_a, f.bookkeeping_b
        ));
    }
    if reasons.is_empty() {
        ClaimDecision {
            fixture_id: f.id.clone(),
            accepted: true,
            cost_floor,
            ceiling_factor: ceil,
            reason: "admitted inside field-tile regime a >= 0.8 and within ceiling".to_owned(),
        }
    } else {
        ClaimDecision {
            fixture_id: f.id.clone(),
            accepted: false,
            cost_floor,
            ceiling_factor: ceil,
            reason: reasons.join("; "),
        }
    }
}

/// Load and evaluate `cxh-c.toml` from disk.
pub fn evaluate_claim_file(path: &Path) -> Result<ClaimDecision, String> {
    let text = fs::read_to_string(path)
        .map_err(|e| format!("failed reading claim fixture {}: {e}", path.display()))?;
    let fixture = parse_claim_toml(&text)?;
    Ok(evaluate_claim(&fixture))
}

// ---------------------------------------------------------------------------
// Geometry, variants, events, and planted negative controls
// ---------------------------------------------------------------------------

/// Registered fixture variant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Variant {
    TwoRoomDry,
    TwoRoomWet,
    OpenPlan,
}

impl Variant {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::TwoRoomDry => "two-room-dry",
            Self::TwoRoomWet => "two-room-wet",
            Self::OpenPlan => "open-plan",
        }
    }

    pub fn parse(s: &str) -> Result<Self, String> {
        match s {
            "two-room-dry" => Ok(Self::TwoRoomDry),
            "two-room-wet" => Ok(Self::TwoRoomWet),
            "open-plan" => Ok(Self::OpenPlan),
            other => Err(format!("unknown variant `{other}`")),
        }
    }
}

/// Planted negative-control mode (`--plant`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlantMode {
    None,
    KeyWithoutEvents,
    RecomputeFlags,
    KeyWithoutStencil,
}

impl PlantMode {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::KeyWithoutEvents => "key-without-events",
            Self::RecomputeFlags => "recompute-flags",
            Self::KeyWithoutStencil => "key-without-stencil",
        }
    }

    pub fn parse(s: &str) -> Result<Self, String> {
        match s {
            "none" => Ok(Self::None),
            "key-without-events" => Ok(Self::KeyWithoutEvents),
            "recompute-flags" => Ok(Self::RecomputeFlags),
            "key-without-stencil" => Ok(Self::KeyWithoutStencil),
            other => Err(format!("unknown plant `{other}`")),
        }
    }
}

/// Lattice geometry specification (parameterized so unit tests can use small grids
/// while the registered pilot runs at `256 × 256` tiles).
#[derive(Debug, Clone, Copy)]
pub struct GridSpec {
    pub tiles_x: usize,
    pub tiles_y: usize,
    pub has_wall: bool,
    pub wall_x_left: usize,
    pub doorway_y_start: usize,
    pub doorway_y_end: usize,
}

impl GridSpec {
    #[must_use]
    pub const fn registered(variant: Variant) -> Self {
        Self {
            tiles_x: GRID_TILES_X,
            tiles_y: GRID_TILES_Y,
            has_wall: !matches!(variant, Variant::OpenPlan),
            wall_x_left: WALL_X_LEFT,
            doorway_y_start: DOORWAY_Y_START,
            doorway_y_end: DOORWAY_Y_END,
        }
    }

    #[must_use]
    pub const fn total_tiles(self) -> usize {
        self.tiles_x * self.tiles_y
    }

    #[must_use]
    pub const fn idx(self, tx: usize, ty: usize) -> usize {
        ty * self.tiles_x + tx
    }

    #[must_use]
    pub const fn wall_east_of(self, tx: usize, ty: usize) -> bool {
        self.has_wall
            && tx == self.wall_x_left
            && (ty < self.doorway_y_start || ty >= self.doorway_y_end)
    }

    #[must_use]
    pub const fn wall_west_of(self, tx: usize, ty: usize) -> bool {
        self.has_wall
            && tx == self.wall_x_left + 1
            && (ty < self.doorway_y_start || ty >= self.doorway_y_end)
    }
}

/// Deterministic event overlapping a single tile at one substep.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TileEvent {
    /// Whether a robot contact patch overlaps this tile (`deposit`/`advect` active).
    pub contact_active: bool,
    /// Tangential patch velocity in `{-1, 0, +1}` along `(x, y)`.
    pub vx: i8,
    pub vy: i8,
    /// Paired deposit (`> 0`) or pickup (`< 0`) quanta applied uniformly on patch interior cells.
    pub deposit_quanta: i32,
    /// Non-zero fixture/door overlap tag (can overlap a dry tile without depositing film,
    /// exercising content-equal recomputation).
    pub fixture_tag: u32,
}

impl TileEvent {
    #[must_use]
    pub fn is_empty(self) -> bool {
        !self.contact_active
            && self.vx == 0
            && self.vy == 0
            && self.deposit_quanta == 0
            && self.fixture_tag == 0
    }

    /// Exact BLAKE3 digest of this tile's substep event.
    #[must_use]
    pub fn digest(self) -> Digest {
        let mut buf = [0u8; 24];
        buf[0..12].copy_from_slice(b"frob.ff.ev/1");
        buf[12] = u8::from(self.contact_active);
        buf[13] = self.vx as u8;
        buf[14] = self.vy as u8;
        buf[15] = 0;
        buf[16..20].copy_from_slice(&self.deposit_quanta.to_le_bytes());
        buf[20..24].copy_from_slice(&self.fixture_tag.to_le_bytes());
        blake3_bytes(&buf)
    }
}

/// Precomputed empty-event digest (`TileEvent::default().digest()`).
#[must_use]
pub fn empty_event_digest() -> Digest {
    TileEvent::default().digest()
}

/// Form `TileKey` per §19.21 (or its planted defective form for negative controls).
#[allow(clippy::too_many_arguments)]
#[must_use]
pub fn make_tile_key(
    substep: u32,
    center: &Digest,
    north: &Digest,
    south: &Digest,
    east: &Digest,
    west: &Digest,
    event_digest: &Digest,
    plant: PlantMode,
) -> Digest {
    let zero = [0u8; 32];
    let (n, s, e, w) = match plant {
        PlantMode::KeyWithoutStencil => (&zero, &zero, &zero, &zero),
        _ => (north, south, east, west),
    };
    let ev = match plant {
        PlantMode::KeyWithoutEvents => &zero,
        _ => event_digest,
    };

    let mut buf = [0u8; 232];
    buf[0..24].copy_from_slice(TILE_KEY_DOMAIN);
    buf[24..28].copy_from_slice(&FIELD_KIND_THIN_FILM.to_le_bytes());
    buf[28..32].copy_from_slice(&MATH_CONTRACT_VER.to_le_bytes());
    buf[32..36].copy_from_slice(&KERNEL_VER.to_le_bytes());
    buf[36..40].copy_from_slice(&substep.to_le_bytes());
    buf[40..72].copy_from_slice(center);
    buf[72..104].copy_from_slice(n);
    buf[104..136].copy_from_slice(s);
    buf[136..168].copy_from_slice(e);
    buf[168..200].copy_from_slice(w);
    buf[200..232].copy_from_slice(ev);
    blake3_bytes(&buf)
}

// ---------------------------------------------------------------------------
// Conservative exact-integer thin-film update kernel
// ---------------------------------------------------------------------------

/// 1-cell border strips from the 4 cardinal neighbour tiles (`None` = wall or OOB).
#[derive(Debug, Clone, Copy)]
pub struct TileHalos {
    /// Bottom row (`ly = 15`) of the north neighbour `(tx, ty - 1)`.
    pub north: Option<[u32; TILE_CELLS]>,
    /// Top row (`ly = 0`) of the south neighbour `(tx, ty + 1)`.
    pub south: Option<[u32; TILE_CELLS]>,
    /// Left column (`lx = 0`) of the east neighbour `(tx + 1, ty)`.
    pub east: Option<[u32; TILE_CELLS]>,
    /// Right column (`lx = 15`) of the west neighbour `(tx - 1, ty)`.
    pub west: Option<[u32; TILE_CELLS]>,
}

/// Antisymmetric exact-integer lubrication gravity flux `F_{L -> R}` (`> 0` flows from `L` to `R`).
#[inline]
fn face_grav_flux(hl: u32, hr: u32) -> i64 {
    if hl == hr {
        return 0;
    }
    let a = hl as u64;
    let b = hr as u64;
    let mob = a * a * a + b * b * b;
    if hl > hr {
        let diff = a - b;
        let raw = (mob.saturating_mul(diff)) >> LUBRICATION_SHIFT;
        let cap = a >> 3;
        raw.min(cap) as i64
    } else {
        let diff = b - a;
        let raw = (mob.saturating_mul(diff)) >> LUBRICATION_SHIFT;
        let cap = b >> 3;
        -(raw.min(cap) as i64)
    }
}

/// Antisymmetric exact-integer upwind advection flux under an active sliding patch.
#[inline]
fn face_adv_flux(hl: u32, hr: u32, v: i8) -> i64 {
    if v > 0 {
        let src = hl as u64;
        ((src >> 2).min(src >> 3)) as i64
    } else if v < 0 {
        let src = hr as u64;
        -(((src >> 2).min(src >> 3)) as i64)
    } else {
        0
    }
}

/// Conservative finite-volume update of one `16 × 16` tile in exact integer quanta.
///
/// Always executes the full dense face-flux stencil (never shortcuts dry tiles) so
/// no-reuse timing measures honest full tile recomputation.
#[must_use]
pub fn update_tile(tile: &TileData, halos: &TileHalos, event: &TileEvent) -> TileData {
    let mut delta = [0i64; CELLS_PER_TILE];

    // 1. Interior horizontal faces: (lx, ly) <-> (lx + 1, ly).
    for ly in 0..TILE_CELLS {
        let row = ly * TILE_CELLS;
        let patch_row = event.contact_active && (2..14).contains(&ly);
        for lx in 0..(TILE_CELLS - 1) {
            let i_l = row + lx;
            let i_r = i_l + 1;
            let hl = tile[i_l];
            let hr = tile[i_r];
            let mut f = face_grav_flux(hl, hr);
            if patch_row && (2..13).contains(&lx) && event.vx != 0 {
                f += face_adv_flux(hl, hr, event.vx);
                let max_pos = (hl as i64) >> 3;
                let max_neg = -((hr as i64) >> 3);
                f = f.clamp(max_neg, max_pos);
            }
            delta[i_l] -= f;
            delta[i_r] += f;
        }
    }

    // 2. Interior vertical faces: (lx, ly) <-> (lx, ly + 1).
    for ly in 0..(TILE_CELLS - 1) {
        let row_t = ly * TILE_CELLS;
        let row_b = (ly + 1) * TILE_CELLS;
        let patch_face = event.contact_active && (2..13).contains(&ly);
        for lx in 0..TILE_CELLS {
            let i_t = row_t + lx;
            let i_b = row_b + lx;
            let ht = tile[i_t];
            let hb = tile[i_b];
            let mut f = face_grav_flux(ht, hb);
            if patch_face && (2..14).contains(&lx) && event.vy != 0 {
                f += face_adv_flux(ht, hb, event.vy);
                let max_pos = (ht as i64) >> 3;
                let max_neg = -((hb as i64) >> 3);
                f = f.clamp(max_neg, max_pos);
            }
            delta[i_t] -= f;
            delta[i_b] += f;
        }
    }

    // 3. Cross-tile gravity faces (exact antisymmetry with adjacent tile).
    if let Some(west) = halos.west {
        for (ly, &hw) in west.iter().enumerate() {
            let idx = ly * TILE_CELLS;
            let f = face_grav_flux(hw, tile[idx]); // west -> self
            delta[idx] += f;
        }
    }
    if let Some(east) = halos.east {
        for (ly, &he) in east.iter().enumerate() {
            let idx = ly * TILE_CELLS + (TILE_CELLS - 1);
            let f = face_grav_flux(tile[idx], he); // self -> east
            delta[idx] -= f;
        }
    }
    if let Some(north) = halos.north {
        for (lx, &hn) in north.iter().enumerate() {
            let f = face_grav_flux(hn, tile[lx]); // north -> self
            delta[lx] += f;
        }
    }
    if let Some(south) = halos.south {
        let row = (TILE_CELLS - 1) * TILE_CELLS;
        for (lx, &hs) in south.iter().enumerate() {
            let idx = row + lx;
            let f = face_grav_flux(tile[idx], hs); // self -> south
            delta[idx] -= f;
        }
    }

    // 4. Assemble updated cells + paired contact deposit/pickup on interior patch cells.
    let mut next = [0u32; CELLS_PER_TILE];
    for i in 0..CELLS_PER_TILE {
        let v = (tile[i] as i64) + delta[i];
        debug_assert!(v >= 0, "negative film quantum after conservative flux");
        next[i] = v.max(0) as u32;
    }

    if event.contact_active && event.deposit_quanta != 0 {
        for ly in 4..12 {
            let row = ly * TILE_CELLS;
            for lx in 4..12 {
                let idx = row + lx;
                let cur = next[idx] as i64 + event.deposit_quanta as i64;
                next[idx] = cur.clamp(0, 2_500) as u32;
            }
        }
    }

    next
}

// ---------------------------------------------------------------------------
// Content-addressed tile store & scripted fork schedules
// ---------------------------------------------------------------------------

/// Content-addressed tile store for the parent's fork window.
#[derive(Default)]
pub struct TileStore {
    /// Content digest -> exact `16 × 16` cell array (`1,024` bytes).
    pub contents: DigestMap<TileData>,
    /// `TileKey` -> output `ContentDigest` from the parent run.
    pub memo: DigestMap<Digest>,
}

impl TileStore {
    #[must_use]
    pub fn new() -> Self {
        let mut s = Self {
            contents: DigestMap::with_hasher(DigestBuildHasher),
            memo: DigestMap::with_hasher(DigestBuildHasher),
        };
        let dry = [0u32; CELLS_PER_TILE];
        s.contents.insert(tile_content_digest(&dry), dry);
        s
    }

    #[must_use]
    pub fn insert_content(&mut self, data: TileData) -> Digest {
        let d = tile_content_digest(&data);
        self.contents.entry(d).or_insert(data);
        d
    }

    /// Conservative byte estimate of the store footprint (unique tile contents + memo entries).
    #[must_use]
    pub fn estimated_bytes(&self) -> u64 {
        let tile_bytes = (self.contents.len() as u64) * ((CELLS_PER_TILE * 4 + 32) as u64);
        let memo_bytes = (self.memo.len() as u64) * 64;
        tile_bytes + memo_bytes
    }
}

/// Fork perturbation class drawn deterministically from `(seed, fork_idx)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ForkAction {
    TurnNorth,
    TurnSouth,
    Stop,
    SpeedUp,
}

impl ForkAction {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::TurnNorth => "turn-north",
            Self::TurnSouth => "turn-south",
            Self::Stop => "stop",
            Self::SpeedUp => "speed-up",
        }
    }
}

/// Sparse per-substep event map (`tile_idx -> TileEvent`).
pub type SubstepEvents = HashMap<usize, TileEvent>;

/// Deterministic SplitMix64 mixer for fork-address draws.
#[must_use]
pub fn mix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9e37_79b9_7f4a_7c15);
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^ (x >> 31)
}

/// Build initial grid state (before pre-fork setup) for one variant.
#[must_use]
pub fn build_initial_grid(spec: GridSpec, variant: Variant) -> Vec<TileData> {
    let mut grid = vec![[0u32; CELLS_PER_TILE]; spec.total_tiles()];
    if spec.tiles_x == GRID_TILES_X && spec.tiles_y == GRID_TILES_Y {
        // Room 1 spill (shared across all three variants; wider in open-plan).
        let (x_lo, x_hi, y_lo, y_hi) = match variant {
            Variant::TwoRoomDry | Variant::TwoRoomWet => (116, 126, 122, 134),
            Variant::OpenPlan => (112, 144, 112, 144),
        };
        let spill_tile = [400u32; CELLS_PER_TILE];
        for ty in y_lo..y_hi {
            for tx in x_lo..x_hi {
                grid[spec.idx(tx, ty)] = spill_tile;
            }
        }
        // Room 2 actively spreading spill for `two-room-wet`.
        if variant == Variant::TwoRoomWet {
            let room2_tile = [500u32; CELLS_PER_TILE];
            for ty in 120..136 {
                for tx in 180..196 {
                    grid[spec.idx(tx, ty)] = room2_tile;
                }
            }
        }
    }
    grid
}

/// Build the parent's scripted robot path events over `substeps` inside Room 1.
#[must_use]
pub fn parent_schedule(spec: GridSpec, substeps: usize) -> Vec<SubstepEvents> {
    let mut out = Vec::with_capacity(substeps);
    let mut tx = 120usize.min(spec.tiles_x.saturating_sub(2));
    let ty = 128usize.min(spec.tiles_y.saturating_sub(2));
    let x_cap = if spec.has_wall {
        spec.wall_x_left.saturating_sub(2)
    } else {
        spec.tiles_x.saturating_sub(2)
    };
    for step in 0..substeps {
        let mut evs = SubstepEvents::new();
        if step % 3 == 0 && tx < x_cap {
            tx += 1;
        }
        evs.insert(
            spec.idx(tx, ty),
            TileEvent {
                contact_active: true,
                vx: 1,
                vy: 0,
                deposit_quanta: 25,
                fixture_tag: 0,
            },
        );
        out.push(evs);
    }
    out
}

/// Draw a deterministic fork perturbation and its per-substep event schedule.
#[must_use]
pub fn fork_schedule(
    spec: GridSpec,
    seed: u64,
    fork_idx: usize,
    substeps: usize,
) -> (u64, ForkAction, Vec<SubstepEvents>) {
    let addr = mix64(seed ^ ((fork_idx as u64).wrapping_mul(0x517c_c1b7_2722_0a95)));
    let action = match addr & 3 {
        0 => ForkAction::TurnNorth,
        1 => ForkAction::TurnSouth,
        2 => ForkAction::Stop,
        _ => ForkAction::SpeedUp,
    };
    let start_tx = 120usize.min(spec.tiles_x.saturating_sub(2));
    let start_ty = 128usize.min(spec.tiles_y.saturating_sub(2));
    let x_cap = if spec.has_wall {
        spec.wall_x_left.saturating_sub(2)
    } else {
        spec.tiles_x.saturating_sub(2)
    };
    let shift_step = ((addr >> 4) % 4) as usize;
    let deposit_delta = (((addr >> 8) % 5) as i32) * 5; // 0..20 extra quanta

    let mut tx = start_tx;
    let mut ty = start_ty;
    let mut out = Vec::with_capacity(substeps);
    for step in 0..substeps {
        let mut evs = SubstepEvents::new();
        if step < shift_step {
            if step % 3 == 0 && tx < x_cap {
                tx += 1;
            }
            evs.insert(
                spec.idx(tx, ty),
                TileEvent {
                    contact_active: true,
                    vx: 1,
                    vy: 0,
                    deposit_quanta: 25,
                    fixture_tag: 0,
                },
            );
        } else {
            match action {
                ForkAction::TurnNorth => {
                    if step % 2 == 0 && ty > 1 {
                        ty -= 1;
                    }
                    evs.insert(
                        spec.idx(tx, ty),
                        TileEvent {
                            contact_active: true,
                            vx: 0,
                            vy: -1,
                            deposit_quanta: 20 + deposit_delta,
                            fixture_tag: 0,
                        },
                    );
                }
                ForkAction::TurnSouth => {
                    if step % 2 == 0 && ty + 2 < spec.tiles_y {
                        ty += 1;
                    }
                    evs.insert(
                        spec.idx(tx, ty),
                        TileEvent {
                            contact_active: true,
                            vx: 0,
                            vy: 1,
                            deposit_quanta: 20 + deposit_delta,
                            fixture_tag: 0,
                        },
                    );
                }
                ForkAction::Stop => {
                    // Robot halts on its tile after `shift_step`; only the first halt tick deposits.
                    if step == shift_step {
                        evs.insert(
                            spec.idx(tx, ty),
                            TileEvent {
                                contact_active: true,
                                vx: 0,
                                vy: 0,
                                deposit_quanta: 10 + deposit_delta,
                                fixture_tag: 0,
                            },
                        );
                    }
                }
                ForkAction::SpeedUp => {
                    if tx < x_cap {
                        tx += 1;
                    }
                    evs.insert(
                        spec.idx(tx, ty),
                        TileEvent {
                            contact_active: true,
                            vx: 1,
                            vy: 0,
                            deposit_quanta: 30 + deposit_delta,
                            fixture_tag: 0,
                        },
                    );
                }
            }
        }
        out.push(evs);
    }
    (addr, action, out)
}

/// Extract 4 cardinal 1-cell border halos for tile `(tx, ty)` from a dense tile slice.
#[inline]
fn extract_halos_dense(spec: GridSpec, grid: &[TileData], tx: usize, ty: usize) -> TileHalos {
    let north = if ty > 0 {
        let src = &grid[spec.idx(tx, ty - 1)];
        let mut strip = [0u32; TILE_CELLS];
        strip.copy_from_slice(&src[(TILE_CELLS - 1) * TILE_CELLS..CELLS_PER_TILE]);
        Some(strip)
    } else {
        None
    };
    let south = if ty + 1 < spec.tiles_y {
        let src = &grid[spec.idx(tx, ty + 1)];
        let mut strip = [0u32; TILE_CELLS];
        strip.copy_from_slice(&src[0..TILE_CELLS]);
        Some(strip)
    } else {
        None
    };
    let west = if tx > 0 && !spec.wall_west_of(tx, ty) {
        let src = &grid[spec.idx(tx - 1, ty)];
        let mut strip = [0u32; TILE_CELLS];
        for ly in 0..TILE_CELLS {
            strip[ly] = src[ly * TILE_CELLS + (TILE_CELLS - 1)];
        }
        Some(strip)
    } else {
        None
    };
    let east = if tx + 1 < spec.tiles_x && !spec.wall_east_of(tx, ty) {
        let src = &grid[spec.idx(tx + 1, ty)];
        let mut strip = [0u32; TILE_CELLS];
        for ly in 0..TILE_CELLS {
            strip[ly] = src[ly * TILE_CELLS];
        }
        Some(strip)
    } else {
        None
    };
    TileHalos {
        north,
        south,
        east,
        west,
    }
}

/// Extract 4 cardinal 1-cell border halos for tile `(tx, ty)` from digest-indexed `TileStore`.
#[inline]
fn extract_halos_from_store(
    spec: GridSpec,
    digests: &[Digest],
    store: &TileStore,
    tx: usize,
    ty: usize,
) -> TileHalos {
    let north = if ty > 0 {
        let src = &store.contents[&digests[spec.idx(tx, ty - 1)]];
        let mut strip = [0u32; TILE_CELLS];
        strip.copy_from_slice(&src[(TILE_CELLS - 1) * TILE_CELLS..CELLS_PER_TILE]);
        Some(strip)
    } else {
        None
    };
    let south = if ty + 1 < spec.tiles_y {
        let src = &store.contents[&digests[spec.idx(tx, ty + 1)]];
        let mut strip = [0u32; TILE_CELLS];
        strip.copy_from_slice(&src[0..TILE_CELLS]);
        Some(strip)
    } else {
        None
    };
    let west = if tx > 0 && !spec.wall_west_of(tx, ty) {
        let src = &store.contents[&digests[spec.idx(tx - 1, ty)]];
        let mut strip = [0u32; TILE_CELLS];
        for ly in 0..TILE_CELLS {
            strip[ly] = src[ly * TILE_CELLS + (TILE_CELLS - 1)];
        }
        Some(strip)
    } else {
        None
    };
    let east = if tx + 1 < spec.tiles_x && !spec.wall_east_of(tx, ty) {
        let src = &store.contents[&digests[spec.idx(tx + 1, ty)]];
        let mut strip = [0u32; TILE_CELLS];
        for ly in 0..TILE_CELLS {
            strip[ly] = src[ly * TILE_CELLS];
        }
        Some(strip)
    } else {
        None
    };
    TileHalos {
        north,
        south,
        east,
        west,
    }
}

/// Gather neighbour digests for tile `(tx, ty)`, using wall/OOB sentinels where blocked.
#[inline]
fn neighbor_digests<'a>(
    spec: GridSpec,
    digests: &'a [Digest],
    oob: &'a Digest,
    wall: &'a Digest,
    tx: usize,
    ty: usize,
) -> (&'a Digest, &'a Digest, &'a Digest, &'a Digest) {
    let north = if ty > 0 {
        &digests[spec.idx(tx, ty - 1)]
    } else {
        oob
    };
    let south = if ty + 1 < spec.tiles_y {
        &digests[spec.idx(tx, ty + 1)]
    } else {
        oob
    };
    let west = if tx == 0 {
        oob
    } else if spec.wall_west_of(tx, ty) {
        wall
    } else {
        &digests[spec.idx(tx - 1, ty)]
    };
    let east = if tx + 1 >= spec.tiles_x {
        oob
    } else if spec.wall_east_of(tx, ty) {
        wall
    } else {
        &digests[spec.idx(tx + 1, ty)]
    };
    (north, south, east, west)
}

/// Run one dense substep over all tiles (no reuse).
pub fn step_dense(spec: GridSpec, cur: &[TileData], next: &mut [TileData], events: &SubstepEvents) {
    let default_ev = TileEvent::default();
    for ty in 0..spec.tiles_y {
        for tx in 0..spec.tiles_x {
            let idx = spec.idx(tx, ty);
            let halos = extract_halos_dense(spec, cur, tx, ty);
            let ev = events.get(&idx).unwrap_or(&default_ev);
            next[idx] = update_tile(&cur[idx], &halos, ev);
        }
    }
}

/// Parent snapshot + precomputed fork-window tile store.
pub struct ParentRun {
    pub spec: GridSpec,
    pub fork_snapshot_tiles: Vec<TileData>,
    pub fork_snapshot_digests: Vec<Digest>,
    pub parent_events: Vec<SubstepEvents>,
    pub store: TileStore,
    pub parent_wall_s: f64,
}

/// Execute the parent run (setup substeps + fork-window substeps populating `TileStore`).
#[must_use]
pub fn run_parent(
    spec: GridSpec,
    initial_grid: Vec<TileData>,
    setup_substeps: usize,
    fork_substeps: usize,
    parent_events: Vec<SubstepEvents>,
    plant: PlantMode,
) -> ParentRun {
    let t_start = Instant::now();
    let total = spec.total_tiles();
    let mut cur = initial_grid;
    let mut nxt = vec![[0u32; CELLS_PER_TILE]; total];
    let empty_evs = SubstepEvents::new();

    for _ in 0..setup_substeps {
        step_dense(spec, &cur, &mut nxt, &empty_evs);
        std::mem::swap(&mut cur, &mut nxt);
    }

    let fork_snapshot_tiles = cur.clone();
    let mut store = TileStore::new();
    let mut cur_digests = Vec::with_capacity(total);
    for tile in &cur {
        cur_digests.push(store.insert_content(*tile));
    }
    let fork_snapshot_digests = cur_digests.clone();

    let oob = oob_sentinel_digest();
    let wall = wall_sentinel_digest();
    let empty_ev_digest = empty_event_digest();
    let default_ev = TileEvent::default();
    let mut next_digests = vec![[0u8; 32]; total];

    for (k, evs) in parent_events.iter().enumerate().take(fork_substeps) {
        for ty in 0..spec.tiles_y {
            for tx in 0..spec.tiles_x {
                let idx = spec.idx(tx, ty);
                let (n, s, e, w) = neighbor_digests(spec, &cur_digests, &oob, &wall, tx, ty);
                let ev = evs.get(&idx).unwrap_or(&default_ev);
                let ev_d = if ev.is_empty() {
                    empty_ev_digest
                } else {
                    ev.digest()
                };
                let key = make_tile_key(k as u32, &cur_digests[idx], n, s, e, w, &ev_d, plant);
                if let Some(&cached) = store.memo.get(&key) {
                    next_digests[idx] = cached;
                } else {
                    let halos = extract_halos_from_store(spec, &cur_digests, &store, tx, ty);
                    let updated = update_tile(&store.contents[&cur_digests[idx]], &halos, ev);
                    let out_d = store.insert_content(updated);
                    store.memo.insert(key, out_d);
                    next_digests[idx] = out_d;
                }
            }
        }
        std::mem::swap(&mut cur_digests, &mut next_digests);
    }

    ParentRun {
        spec,
        fork_snapshot_tiles,
        fork_snapshot_digests,
        parent_events,
        store,
        parent_wall_s: t_start.elapsed().as_secs_f64(),
    }
}

/// Per-substep dirty-vs-cone measurement.
#[derive(Debug, Clone, Copy)]
pub struct SubstepSample {
    pub substep: usize,
    pub dirty_tiles: u64,
    pub cone_tiles: u64,
}

/// First difference in substep and row-major tile order within a fork.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DigestMismatch {
    pub substep: usize,
    pub tile_x: usize,
    pub tile_y: usize,
    pub reuse: Digest,
    pub no_reuse: Digest,
}

/// Complete measurement for one fork across both arms.
#[derive(Debug, Clone)]
pub struct ForkMetrics {
    pub fork_idx: usize,
    pub fork_address: u64,
    pub action: ForkAction,
    pub a: f64,
    pub d: f64,
    pub b: f64,
    pub dirty_tile_updates: u64,
    pub total_tile_updates: u64,
    pub digest_mismatches: u64,
    pub first_mismatch: Option<DigestMismatch>,
    pub cone_violations: u64,
    pub reuse_wall_s: f64,
    pub bookkeeping_wall_s: f64,
    pub no_reuse_wall_s: f64,
    pub dirty_shrank: bool,
    pub substep_samples: Vec<SubstepSample>,
}

/// Run a single fork in both the reuse arm and the no-reuse arm, checking every tile
/// digest at every substep and verifying the dirty set against the exact stencil cone.
pub fn run_fork_both_arms(
    parent: &mut ParentRun,
    fork_idx: usize,
    fork_address: u64,
    action: ForkAction,
    fork_events: &[SubstepEvents],
    plant: PlantMode,
    compare_no_reuse: bool,
) -> ForkMetrics {
    let spec = parent.spec;
    let total = spec.total_tiles();
    let substeps = fork_events.len();
    let oob = oob_sentinel_digest();
    let wall = wall_sentinel_digest();
    let empty_ev_digest = empty_event_digest();
    let default_ev = TileEvent::default();

    // --- Arm 1: Reuse arm ---
    let t_reuse_start = Instant::now();
    let mut cur_digests = parent.fork_snapshot_digests.clone();
    let mut next_digests = vec![[0u8; 32]; total];
    let mut reuse_history: Vec<Vec<Digest>> = if compare_no_reuse {
        Vec::with_capacity(substeps)
    } else {
        Vec::new()
    };

    // Exact stencil cone mask (dilated by 1 cardinal step per substep, blocked by walls).
    let mut cone_mask = vec![false; total];
    let mut next_cone_mask = vec![false; total];

    // Used only for `PlantMode::RecomputeFlags` negative control.
    let mut recomputed_prev = vec![false; total];
    let mut recomputed_next = vec![false; total];

    let mut dirty_tile_updates = 0u64;
    let mut cone_violations = 0u64;
    let mut bookkeeping_ns = 0u128;
    let mut substep_samples = Vec::with_capacity(substeps);

    for (k, evs) in fork_events.iter().enumerate() {
        // Advance exact stencil cone (outside timed reuse bookkeeping).
        next_cone_mask.fill(false);
        let p_evs = &parent.parent_events[k];
        for ty in 0..spec.tiles_y {
            for tx in 0..spec.tiles_x {
                let idx = spec.idx(tx, ty);
                let mut in_cone = cone_mask[idx];
                if !in_cone && ty > 0 && cone_mask[spec.idx(tx, ty - 1)] {
                    in_cone = true;
                }
                if !in_cone && ty + 1 < spec.tiles_y && cone_mask[spec.idx(tx, ty + 1)] {
                    in_cone = true;
                }
                if !in_cone
                    && tx > 0
                    && !spec.wall_west_of(tx, ty)
                    && cone_mask[spec.idx(tx - 1, ty)]
                {
                    in_cone = true;
                }
                if !in_cone
                    && tx + 1 < spec.tiles_x
                    && !spec.wall_east_of(tx, ty)
                    && cone_mask[spec.idx(tx + 1, ty)]
                {
                    in_cone = true;
                }
                if !in_cone && evs.get(&idx) != p_evs.get(&idx) {
                    in_cone = true;
                }
                next_cone_mask[idx] = in_cone;
            }
        }
        std::mem::swap(&mut cone_mask, &mut next_cone_mask);
        let cone_tiles = cone_mask.iter().filter(|&&b| b).count() as u64;

        let mut step_dirty = 0u64;
        if plant == PlantMode::RecomputeFlags {
            recomputed_next.fill(false);
            let t_bk = Instant::now();
            for ty in 0..spec.tiles_y {
                for tx in 0..spec.tiles_x {
                    let idx = spec.idx(tx, ty);
                    let ev = evs.get(&idx).unwrap_or(&default_ev);
                    let mut flag_dirty = recomputed_prev[idx] || evs.get(&idx) != p_evs.get(&idx);
                    if !flag_dirty && ty > 0 && recomputed_prev[spec.idx(tx, ty - 1)] {
                        flag_dirty = true;
                    }
                    if !flag_dirty && ty + 1 < spec.tiles_y && recomputed_prev[spec.idx(tx, ty + 1)]
                    {
                        flag_dirty = true;
                    }
                    if !flag_dirty
                        && tx > 0
                        && !spec.wall_west_of(tx, ty)
                        && recomputed_prev[spec.idx(tx - 1, ty)]
                    {
                        flag_dirty = true;
                    }
                    if !flag_dirty
                        && tx + 1 < spec.tiles_x
                        && !spec.wall_east_of(tx, ty)
                        && recomputed_prev[spec.idx(tx + 1, ty)]
                    {
                        flag_dirty = true;
                    }

                    let (n, s, e, w) = neighbor_digests(spec, &cur_digests, &oob, &wall, tx, ty);
                    let ev_d = if ev.is_empty() {
                        empty_ev_digest
                    } else {
                        ev.digest()
                    };
                    let key = make_tile_key(
                        k as u32,
                        &cur_digests[idx],
                        n,
                        s,
                        e,
                        w,
                        &ev_d,
                        PlantMode::None,
                    );
                    if !flag_dirty && let Some(&cached) = parent.store.memo.get(&key) {
                        next_digests[idx] = cached;
                    } else {
                        recomputed_next[idx] = true;
                        step_dirty += 1;
                        let halos =
                            extract_halos_from_store(spec, &cur_digests, &parent.store, tx, ty);
                        let updated =
                            update_tile(&parent.store.contents[&cur_digests[idx]], &halos, ev);
                        let out_d = parent.store.insert_content(updated);
                        next_digests[idx] = out_d;
                    }
                }
            }
            bookkeeping_ns += t_bk.elapsed().as_nanos();
            std::mem::swap(&mut recomputed_prev, &mut recomputed_next);
        } else {
            // Standard content-addressed TileKey pass (and KeyWithoutEvents / KeyWithoutStencil plants).
            let mut dirty_list: Vec<(usize, usize, usize, TileEvent)> = Vec::new();
            let t_bk = Instant::now();
            for ty in 0..spec.tiles_y {
                for tx in 0..spec.tiles_x {
                    let idx = spec.idx(tx, ty);
                    let (n, s, e, w) = neighbor_digests(spec, &cur_digests, &oob, &wall, tx, ty);
                    let ev = evs.get(&idx).unwrap_or(&default_ev);
                    let ev_d = if ev.is_empty() {
                        empty_ev_digest
                    } else {
                        ev.digest()
                    };
                    let key = make_tile_key(k as u32, &cur_digests[idx], n, s, e, w, &ev_d, plant);
                    if let Some(&cached) = parent.store.memo.get(&key) {
                        next_digests[idx] = cached;
                    } else {
                        dirty_list.push((idx, tx, ty, *ev));
                    }
                }
            }
            bookkeeping_ns += t_bk.elapsed().as_nanos();

            step_dirty = dirty_list.len() as u64;
            for (idx, tx, ty, ev) in dirty_list {
                if !cone_mask[idx] {
                    cone_violations += 1;
                }
                let halos = extract_halos_from_store(spec, &cur_digests, &parent.store, tx, ty);
                let updated = update_tile(&parent.store.contents[&cur_digests[idx]], &halos, &ev);
                let t_hash = Instant::now();
                let out_d = parent.store.insert_content(updated);
                bookkeeping_ns += t_hash.elapsed().as_nanos();
                next_digests[idx] = out_d;
            }
        }

        if step_dirty > cone_tiles {
            cone_violations += step_dirty - cone_tiles;
        }
        dirty_tile_updates += step_dirty;
        substep_samples.push(SubstepSample {
            substep: k,
            dirty_tiles: step_dirty,
            cone_tiles,
        });
        std::mem::swap(&mut cur_digests, &mut next_digests);
        if compare_no_reuse {
            reuse_history.push(cur_digests.clone());
        }
    }
    let reuse_wall_s = t_reuse_start.elapsed().as_secs_f64();
    let bookkeeping_wall_s = (bookkeeping_ns as f64) * 1.0e-9;

    // --- Arm 2: Full no-reuse arm + exact tile-by-tile digest audit ---
    let mut digest_mismatches = 0u64;
    let mut first_mismatch = None;
    let mut a = 1.0_f64;
    let mut b = 0.0_f64;
    let mut no_reuse_wall_s = 0.0_f64;

    if compare_no_reuse {
        let dry_d = dry_tile_digest();
        let t_fork_overhead_start = Instant::now();
        let mut cur_tiles = parent.fork_snapshot_tiles.clone();
        let mut next_tiles = vec![[0u32; CELLS_PER_TILE]; total];
        let t_setup_s = t_fork_overhead_start.elapsed().as_secs_f64();

        let mut tile_update_s = 0.0_f64;
        for (k, evs) in fork_events.iter().enumerate() {
            let t_step = Instant::now();
            step_dense(spec, &cur_tiles, &mut next_tiles, evs);
            tile_update_s += t_step.elapsed().as_secs_f64();
            std::mem::swap(&mut cur_tiles, &mut next_tiles);

            // Audit every tile digest at this substep (timed outside tile_update_s).
            let expected = &reuse_history[k];
            for (idx, tile) in cur_tiles.iter().enumerate() {
                let d_ref = if tile.iter().all(|&c| c == 0) {
                    dry_d
                } else {
                    tile_content_digest(tile)
                };
                if d_ref != expected[idx] {
                    if digest_mismatches == 0 {
                        first_mismatch = Some(DigestMismatch {
                            substep: k,
                            tile_x: idx % spec.tiles_x,
                            tile_y: idx / spec.tiles_x,
                            reuse: expected[idx],
                            no_reuse: d_ref,
                        });
                    }
                    digest_mismatches += 1;
                }
            }
        }
        no_reuse_wall_s = t_setup_s + tile_update_s;
        if no_reuse_wall_s > 0.0 {
            a = tile_update_s / no_reuse_wall_s;
            b = bookkeeping_wall_s / no_reuse_wall_s;
        }
    }

    let total_tile_updates = (total as u64) * (substeps as u64);
    let d = if total_tile_updates > 0 {
        (dirty_tile_updates as f64) / (total_tile_updates as f64)
    } else {
        0.0
    };
    let dirty_shrank = substep_samples
        .windows(2)
        .any(|w| w[1].dirty_tiles < w[0].dirty_tiles);

    ForkMetrics {
        fork_idx,
        fork_address,
        action,
        a,
        d,
        b,
        dirty_tile_updates,
        total_tile_updates,
        digest_mismatches,
        first_mismatch,
        cone_violations,
        reuse_wall_s,
        bookkeeping_wall_s,
        no_reuse_wall_s,
        dirty_shrank,
        substep_samples,
    }
}

/// Summary distribution over a slice of `f64` values.
#[derive(Debug, Clone, Copy)]
pub struct DistStats {
    pub min: f64,
    pub median: f64,
    pub p95: f64,
    pub max: f64,
    pub mean: f64,
}

#[must_use]
pub fn summarize_dist(values: &[f64]) -> DistStats {
    if values.is_empty() {
        return DistStats {
            min: 0.0,
            median: 0.0,
            p95: 0.0,
            max: 0.0,
            mean: 0.0,
        };
    }
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    let n = sorted.len();
    let min = sorted[0];
    let max = sorted[n - 1];
    let median = if n % 2 == 1 {
        sorted[n / 2]
    } else {
        0.5 * (sorted[n / 2 - 1] + sorted[n / 2])
    };
    let p95_idx = ((n - 1) * 95) / 100;
    let p95 = sorted[p95_idx];
    let mean = sorted.iter().sum::<f64>() / (n as f64);
    DistStats {
        min,
        median,
        p95,
        max,
        mean,
    }
}

/// Aggregated report for one variant (`two-room-dry`, `two-room-wet`, or `open-plan`).
#[derive(Debug, Clone)]
pub struct VariantReport {
    pub variant: Variant,
    pub plant: PlantMode,
    pub num_forks: usize,
    pub substeps: usize,
    pub tiles_x: usize,
    pub tiles_y: usize,
    pub cells_per_tile: usize,
    pub parent_wall_s: f64,
    pub peak_store_bytes: u64,
    pub pooled_a: f64,
    pub pooled_d: f64,
    pub pooled_b: f64,
    pub a_dist: DistStats,
    pub d_dist: DistStats,
    pub b_dist: DistStats,
    pub total_dirty_updates: u64,
    pub total_tile_updates: u64,
    pub total_mismatches: u64,
    pub total_cone_violations: u64,
    pub forks_where_dirty_shrank: usize,
    pub mean_dirty_by_substep: Vec<f64>,
    pub max_cone_by_substep: Vec<u64>,
    pub forks: Vec<ForkMetrics>,
}

/// Execute one variant across `num_forks` deterministic forks.
#[must_use]
pub fn run_variant(
    variant: Variant,
    seed: u64,
    num_forks: usize,
    substeps: usize,
    plant: PlantMode,
) -> VariantReport {
    let spec = GridSpec::registered(variant);
    let initial = build_initial_grid(spec, variant);
    let parent_events = parent_schedule(spec, substeps);
    let mut parent = run_parent(
        spec,
        initial,
        SETUP_SUBSTEPS,
        substeps,
        parent_events,
        plant,
    );

    let mut forks = Vec::with_capacity(num_forks);
    let mut peak_store_bytes = parent.store.estimated_bytes();

    for fork_idx in 0..num_forks {
        let (addr, action, f_events) = fork_schedule(spec, seed, fork_idx, substeps);
        let m = run_fork_both_arms(&mut parent, fork_idx, addr, action, &f_events, plant, true);
        let bytes = parent.store.estimated_bytes();
        if bytes > peak_store_bytes {
            peak_store_bytes = bytes;
        }
        forks.push(m);
    }

    let a_vals: Vec<f64> = forks.iter().map(|f| f.a).collect();
    let d_vals: Vec<f64> = forks.iter().map(|f| f.d).collect();
    let b_vals: Vec<f64> = forks.iter().map(|f| f.b).collect();

    let total_dirty_updates: u64 = forks.iter().map(|f| f.dirty_tile_updates).sum();
    let total_tile_updates: u64 = forks.iter().map(|f| f.total_tile_updates).sum();
    let total_mismatches: u64 = forks.iter().map(|f| f.digest_mismatches).sum();
    let total_cone_violations: u64 = forks.iter().map(|f| f.cone_violations).sum();
    let total_no_reuse_s: f64 = forks.iter().map(|f| f.no_reuse_wall_s).sum();
    let total_book_s: f64 = forks.iter().map(|f| f.bookkeeping_wall_s).sum();
    let total_tile_only_s: f64 = forks.iter().map(|f| f.a * f.no_reuse_wall_s).sum();

    let pooled_a = if total_no_reuse_s > 0.0 {
        total_tile_only_s / total_no_reuse_s
    } else {
        1.0
    };
    let pooled_d = if total_tile_updates > 0 {
        (total_dirty_updates as f64) / (total_tile_updates as f64)
    } else {
        0.0
    };
    let pooled_b = if total_no_reuse_s > 0.0 {
        total_book_s / total_no_reuse_s
    } else {
        0.0
    };

    let forks_where_dirty_shrank = forks.iter().filter(|f| f.dirty_shrank).count();
    let mut mean_dirty_by_substep = vec![0.0_f64; substeps];
    let mut max_cone_by_substep = vec![0u64; substeps];
    if !forks.is_empty() {
        for k in 0..substeps {
            let sum_d: u64 = forks.iter().map(|f| f.substep_samples[k].dirty_tiles).sum();
            mean_dirty_by_substep[k] = (sum_d as f64) / (forks.len() as f64);
            max_cone_by_substep[k] = forks
                .iter()
                .map(|f| f.substep_samples[k].cone_tiles)
                .max()
                .unwrap_or(0);
        }
    }

    VariantReport {
        variant,
        plant,
        num_forks,
        substeps,
        tiles_x: spec.tiles_x,
        tiles_y: spec.tiles_y,
        cells_per_tile: CELLS_PER_TILE,
        parent_wall_s: parent.parent_wall_s,
        peak_store_bytes,
        pooled_a,
        pooled_d,
        pooled_b,
        a_dist: summarize_dist(&a_vals),
        d_dist: summarize_dist(&d_vals),
        b_dist: summarize_dist(&b_vals),
        total_dirty_updates,
        total_tile_updates,
        total_mismatches,
        total_cone_violations,
        forks_where_dirty_shrank,
        mean_dirty_by_substep,
        max_cone_by_substep,
        forks,
    }
}

/// Summary of the three planted negative controls + null fork + `CXH-C`.
#[derive(Debug, Clone)]
pub struct ControlsReport {
    pub null_fork_dirty_updates: u64,
    pub null_fork_ok: bool,
    pub key_without_events_mismatches: u64,
    pub key_without_events_caught: bool,
    pub recompute_flags_content_dirty: u64,
    pub recompute_flags_planted_dirty: u64,
    pub recompute_flags_caught: bool,
    pub key_without_stencil_mismatches: u64,
    pub key_without_stencil_caught: bool,
    pub cxh_c_rejected: bool,
    pub cxh_c_cost_floor: f64,
    pub cxh_c_ceiling_factor: f64,
    pub cxh_c_reason: String,
    pub all_ok: bool,
}

/// Execute all three planted negative controls, the null-fork known answer, and `CXH-C`
/// on a fast deterministic `16 × 16` tile verification lattice.
pub fn run_controls(cxh_c_path: &Path) -> Result<ControlsReport, String> {
    let spec = GridSpec {
        tiles_x: 16,
        tiles_y: 16,
        has_wall: true,
        wall_x_left: 7,
        doorway_y_start: 7,
        doorway_y_end: 9,
    };

    // 1. Null fork: identical events to parent -> 0 dirty tiles at every substep.
    let mut init_null = vec![[0u32; CELLS_PER_TILE]; spec.total_tiles()];
    init_null[spec.idx(4, 8)] = [400u32; CELLS_PER_TILE];
    let mut p_evs = Vec::with_capacity(6);
    for _ in 0..6 {
        let mut m = SubstepEvents::new();
        m.insert(
            spec.idx(4, 8),
            TileEvent {
                contact_active: true,
                vx: 1,
                vy: 0,
                deposit_quanta: 20,
                fixture_tag: 0,
            },
        );
        p_evs.push(m);
    }
    let mut parent_null = run_parent(spec, init_null, 2, 6, p_evs.clone(), PlantMode::None);
    let null_m = run_fork_both_arms(
        &mut parent_null,
        0,
        0,
        ForkAction::Stop,
        &p_evs,
        PlantMode::None,
        true,
    );
    let null_fork_dirty_updates = null_m.dirty_tile_updates;
    let null_fork_ok = null_fork_dirty_updates == 0 && null_m.digest_mismatches == 0;

    // 2. Plant `key-without-events`: fork deposits film on dry tile (5, 8); omitting event_digest
    //    reuses the parent's dry tile -> guaranteed digest mismatch.
    let init_ev = vec![[0u32; CELLS_PER_TILE]; spec.total_tiles()];
    let p_evs_empty = vec![SubstepEvents::new(); 4];
    let mut f_evs_deposit = vec![SubstepEvents::new(); 4];
    f_evs_deposit[0].insert(
        spec.idx(5, 8),
        TileEvent {
            contact_active: true,
            vx: 0,
            vy: 0,
            deposit_quanta: 50,
            fixture_tag: 0,
        },
    );
    let mut parent_ev = run_parent(
        spec,
        init_ev,
        0,
        4,
        p_evs_empty,
        PlantMode::KeyWithoutEvents,
    );
    let m_ev = run_fork_both_arms(
        &mut parent_ev,
        0,
        1,
        ForkAction::Stop,
        &f_evs_deposit,
        PlantMode::KeyWithoutEvents,
        true,
    );
    let key_without_events_mismatches = m_ev.digest_mismatches;
    let key_without_events_caught = key_without_events_mismatches > 0;

    // 3. Plant `recompute-flags`: a door-overlap event hits dry tile (5, 8) at substep 0 without
    //    depositing film. With content digests, the tile's content stays dry so dirty set = 1
    //    at substep 0 and 0 thereafter (total = 1). With `recompute-flags`, the dirty set spreads
    //    across neighbours on substeps 1..5 (total >> 1).
    let init_door = vec![[0u32; CELLS_PER_TILE]; spec.total_tiles()];
    let p_evs_door = vec![SubstepEvents::new(); 6];
    let mut f_evs_door = vec![SubstepEvents::new(); 6];
    f_evs_door[0].insert(
        spec.idx(5, 8),
        TileEvent {
            contact_active: false,
            vx: 0,
            vy: 0,
            deposit_quanta: 0,
            fixture_tag: 42,
        },
    );
    let mut parent_clean = run_parent(
        spec,
        init_door.clone(),
        0,
        6,
        p_evs_door.clone(),
        PlantMode::None,
    );
    let m_clean = run_fork_both_arms(
        &mut parent_clean,
        0,
        2,
        ForkAction::Stop,
        &f_evs_door,
        PlantMode::None,
        true,
    );
    let mut parent_flags = run_parent(spec, init_door, 0, 6, p_evs_door, PlantMode::RecomputeFlags);
    let m_flags = run_fork_both_arms(
        &mut parent_flags,
        0,
        2,
        ForkAction::Stop,
        &f_evs_door,
        PlantMode::RecomputeFlags,
        true,
    );
    let recompute_flags_content_dirty = m_clean.dirty_tile_updates;
    let recompute_flags_planted_dirty = m_flags.dirty_tile_updates;
    let recompute_flags_caught = recompute_flags_content_dirty == 1
        && recompute_flags_planted_dirty > recompute_flags_content_dirty;

    // 4. Plant `key-without-stencil`: fork deposits deep film right on tile (5, 8) at substep 0;
    //    by substep 1..4 film spreads across the tile edge into neighbours (4,8), (6,8), (5,7),
    //    (5,9). Omitting stencil neighbours causes those neighbours to reuse stale dry tiles!
    let mut init_st = vec![[0u32; CELLS_PER_TILE]; spec.total_tiles()];
    init_st[spec.idx(5, 8)] = [800u32; CELLS_PER_TILE];
    let mut p_evs_st = vec![SubstepEvents::new(); 5];
    let mut f_evs_st = vec![SubstepEvents::new(); 5];
    // Fork adds a deep tile next to (5, 8) on (6, 8) via deposit on its cells so cross-tile flux
    // into (7, 8) differs from parent.
    let mut deep_tile = [0u32; CELLS_PER_TILE];
    for ly in 0..TILE_CELLS {
        deep_tile[ly * TILE_CELLS + (TILE_CELLS - 1)] = 1_500;
    }
    init_st[spec.idx(6, 8)] = deep_tile;
    p_evs_st[0].insert(
        spec.idx(6, 8),
        TileEvent {
            contact_active: true,
            vx: 0,
            vy: 0,
            deposit_quanta: 0,
            fixture_tag: 0,
        },
    );
    f_evs_st[0].insert(
        spec.idx(6, 8),
        TileEvent {
            contact_active: true,
            vx: 1,
            vy: 0,
            deposit_quanta: 1_200,
            fixture_tag: 0,
        },
    );
    let mut parent_st = run_parent(spec, init_st, 0, 5, p_evs_st, PlantMode::KeyWithoutStencil);
    let m_st = run_fork_both_arms(
        &mut parent_st,
        0,
        3,
        ForkAction::SpeedUp,
        &f_evs_st,
        PlantMode::KeyWithoutStencil,
        true,
    );
    let key_without_stencil_mismatches = m_st.digest_mismatches;
    let key_without_stencil_caught = key_without_stencil_mismatches > 0;

    // 5. Counterexample CXH-C (`N19c-33:cxh-c`).
    let cxh = evaluate_claim_file(cxh_c_path)?;
    let cxh_c_rejected = !cxh.accepted;

    let all_ok = null_fork_ok
        && key_without_events_caught
        && recompute_flags_caught
        && key_without_stencil_caught
        && cxh_c_rejected;

    Ok(ControlsReport {
        null_fork_dirty_updates,
        null_fork_ok,
        key_without_events_mismatches,
        key_without_events_caught,
        recompute_flags_content_dirty,
        recompute_flags_planted_dirty,
        recompute_flags_caught,
        key_without_stencil_mismatches,
        key_without_stencil_caught,
        cxh_c_rejected,
        cxh_c_cost_floor: cxh.cost_floor,
        cxh_c_ceiling_factor: cxh.ceiling_factor,
        cxh_c_reason: cxh.reason,
        all_ok,
    })
}

/// Complete registered pilot report across all three variants + controls + verdict.
#[derive(Debug, Clone)]
pub struct FarfieldReport {
    pub protocol_path: String,
    pub protocol_blake3: String,
    pub seed: u64,
    pub two_room_dry: VariantReport,
    pub two_room_wet: VariantReport,
    pub open_plan: VariantReport,
    pub controls: ControlsReport,
    pub peak_store_bytes: u64,
    pub two_room_pooled_d: f64,
    pub two_room_pooled_b: f64,
    pub two_room_pooled_a: f64,
    pub total_mismatches: u64,
    pub total_cone_violations: u64,
    pub verdict: &'static str,
    pub offending_quantities: Vec<String>,
}

/// Evaluate the registered pilot (`PILOT-FARFIELD-01`) end-to-end.
pub fn run_registered_pilot(
    protocol_path: &Path,
    cxh_c_path: &Path,
    seed: u64,
    num_forks: usize,
) -> Result<FarfieldReport, String> {
    let proto_hex = verify_protocol_digest(protocol_path)?;
    let controls = run_controls(cxh_c_path)?;

    let two_room_dry = run_variant(
        Variant::TwoRoomDry,
        seed,
        num_forks,
        FORK_SUBSTEPS,
        PlantMode::None,
    );
    let two_room_wet = run_variant(
        Variant::TwoRoomWet,
        seed,
        num_forks,
        FORK_SUBSTEPS,
        PlantMode::None,
    );
    let open_plan = run_variant(
        Variant::OpenPlan,
        seed,
        num_forks,
        FORK_SUBSTEPS,
        PlantMode::None,
    );

    let peak_store_bytes = two_room_dry
        .peak_store_bytes
        .max(two_room_wet.peak_store_bytes)
        .max(open_plan.peak_store_bytes);
    let total_mismatches =
        two_room_dry.total_mismatches + two_room_wet.total_mismatches + open_plan.total_mismatches;
    let total_cone_violations = two_room_dry.total_cone_violations
        + two_room_wet.total_cone_violations
        + open_plan.total_cone_violations;

    let tr_dirty = two_room_dry.total_dirty_updates + two_room_wet.total_dirty_updates;
    let tr_total = two_room_dry.total_tile_updates + two_room_wet.total_tile_updates;
    let two_room_pooled_d = if tr_total > 0 {
        (tr_dirty as f64) / (tr_total as f64)
    } else {
        0.0
    };
    let tr_no_reuse_s: f64 = two_room_dry
        .forks
        .iter()
        .chain(two_room_wet.forks.iter())
        .map(|f| f.no_reuse_wall_s)
        .sum();
    let tr_book_s: f64 = two_room_dry
        .forks
        .iter()
        .chain(two_room_wet.forks.iter())
        .map(|f| f.bookkeeping_wall_s)
        .sum();
    let tr_tile_s: f64 = two_room_dry
        .forks
        .iter()
        .chain(two_room_wet.forks.iter())
        .map(|f| f.a * f.no_reuse_wall_s)
        .sum();
    let two_room_pooled_b = if tr_no_reuse_s > 0.0 {
        tr_book_s / tr_no_reuse_s
    } else {
        0.0
    };
    let two_room_pooled_a = if tr_no_reuse_s > 0.0 {
        tr_tile_s / tr_no_reuse_s
    } else {
        1.0
    };

    let mut offending = Vec::new();
    if two_room_dry.pooled_d > FALSIFIER_MAX_DIRTY_FRACTION {
        offending.push(format!(
            "two-room-dry pooled d = {:.6} > {:.4}",
            two_room_dry.pooled_d, FALSIFIER_MAX_DIRTY_FRACTION
        ));
    }
    if two_room_wet.pooled_d > FALSIFIER_MAX_DIRTY_FRACTION {
        offending.push(format!(
            "two-room-wet pooled d = {:.6} > {:.4}",
            two_room_wet.pooled_d, FALSIFIER_MAX_DIRTY_FRACTION
        ));
    }
    if two_room_dry.pooled_b > FALSIFIER_MAX_BOOKKEEPING_FRACTION {
        offending.push(format!(
            "two-room-dry pooled b = {:.6} > {:.4}",
            two_room_dry.pooled_b, FALSIFIER_MAX_BOOKKEEPING_FRACTION
        ));
    }
    if two_room_wet.pooled_b > FALSIFIER_MAX_BOOKKEEPING_FRACTION {
        offending.push(format!(
            "two-room-wet pooled b = {:.6} > {:.4}",
            two_room_wet.pooled_b, FALSIFIER_MAX_BOOKKEEPING_FRACTION
        ));
    }
    if total_mismatches > 0 {
        offending.push(format!("digest_mismatches = {total_mismatches} > 0"));
    }
    if total_cone_violations > 0 {
        offending.push(format!("cone_violations = {total_cone_violations} > 0"));
    }

    let verdict = if offending.is_empty() {
        "falsifier-rejected"
    } else {
        "falsifier-holds"
    };

    Ok(FarfieldReport {
        protocol_path: PROTOCOL_PATH.to_owned(),
        protocol_blake3: format!("blake3:{proto_hex}"),
        seed,
        two_room_dry,
        two_room_wet,
        open_plan,
        controls,
        peak_store_bytes,
        two_room_pooled_d,
        two_room_pooled_b,
        two_room_pooled_a,
        total_mismatches,
        total_cone_violations,
        verdict,
        offending_quantities: offending,
    })
}

// ---------------------------------------------------------------------------
// Canonical sorted JSON serializer (zero external dependencies)
// ---------------------------------------------------------------------------

fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn push_dist_json(out: &mut String, d: &DistStats) {
    let _ = write!(
        out,
        "{{\"max\":{:.6},\"mean\":{:.6},\"median\":{:.6},\"min\":{:.6},\"p95\":{:.6}}}",
        d.max, d.mean, d.median, d.min, d.p95
    );
}

fn push_variant_json(out: &mut String, v: &VariantReport) {
    out.push('{');
    let _ = write!(out, "\"a_dist\":");
    push_dist_json(out, &v.a_dist);
    let _ = write!(out, ",\"b_dist\":");
    push_dist_json(out, &v.b_dist);
    let _ = write!(out, ",\"cells_per_tile\":{}", v.cells_per_tile);
    let _ = write!(out, ",\"d_dist\":");
    push_dist_json(out, &v.d_dist);
    let _ = write!(out, ",\"forks\":[");
    for (i, f) in v.forks.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        let _ = write!(
            out,
            "{{\"a\":{:.6},\"action\":{},\"b\":{:.6},\"bookkeeping_wall_s\":{:.6},\"cone_violations\":{},\"d\":{:.8},\"digest_mismatches\":{},\"dirty_shrank\":{},\"dirty_tile_updates\":{},\"first_mismatch\":",
            f.a,
            json_escape(f.action.as_str()),
            f.b,
            f.bookkeeping_wall_s,
            f.cone_violations,
            f.d,
            f.digest_mismatches,
            f.dirty_shrank,
            f.dirty_tile_updates,
        );
        if let Some(diff) = f.first_mismatch {
            let _ = write!(
                out,
                "{{\"no_reuse\":\"{}\",\"reuse\":\"{}\",\"substep\":{},\"tile_x\":{},\"tile_y\":{}}}",
                digest_to_hex(&diff.no_reuse),
                digest_to_hex(&diff.reuse),
                diff.substep,
                diff.tile_x,
                diff.tile_y,
            );
        } else {
            out.push_str("null");
        }
        let _ = write!(
            out,
            ",\"fork_address\":\"0x{:016x}\",\"fork_idx\":{},\"no_reuse_wall_s\":{:.6},\"reuse_wall_s\":{:.6},\"substep_samples\":[",
            f.fork_address, f.fork_idx, f.no_reuse_wall_s, f.reuse_wall_s,
        );
        for (n, s) in f.substep_samples.iter().enumerate() {
            if n > 0 {
                out.push(',');
            }
            let _ = write!(
                out,
                "{{\"cone_tiles\":{},\"dirty_tiles\":{},\"substep\":{}}}",
                s.cone_tiles, s.dirty_tiles, s.substep,
            );
        }
        let _ = write!(out, "],\"total_tile_updates\":{}}}", f.total_tile_updates);
    }
    out.push(']');
    let _ = write!(
        out,
        ",\"forks_where_dirty_shrank\":{}",
        v.forks_where_dirty_shrank
    );
    let _ = write!(out, ",\"max_cone_by_substep\":[");
    for (i, c) in v.max_cone_by_substep.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        let _ = write!(out, "{c}");
    }
    out.push(']');
    let _ = write!(out, ",\"mean_dirty_by_substep\":[");
    for (i, d) in v.mean_dirty_by_substep.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        let _ = write!(out, "{d:.3}");
    }
    out.push(']');
    let _ = write!(
        out,
        ",\"num_forks\":{},\"parent_wall_s\":{:.6},\"peak_store_bytes\":{},\"plant\":{},\"pooled_a\":{:.6},\"pooled_b\":{:.6},\"pooled_d\":{:.8},\"substeps\":{},\"tiles_x\":{},\"tiles_y\":{},\"total_cone_violations\":{},\"total_dirty_updates\":{},\"total_mismatches\":{},\"total_tile_updates\":{},\"variant\":{}}}",
        v.num_forks,
        v.parent_wall_s,
        v.peak_store_bytes,
        json_escape(v.plant.as_str()),
        v.pooled_a,
        v.pooled_b,
        v.pooled_d,
        v.substeps,
        v.tiles_x,
        v.tiles_y,
        v.total_cone_violations,
        v.total_dirty_updates,
        v.total_mismatches,
        v.total_tile_updates,
        json_escape(v.variant.as_str()),
    );
}

/// Serialize `FarfieldReport` as sorted compact UTF-8 canonical JSON with trailing LF.
#[must_use]
pub fn report_to_canonical_json(r: &FarfieldReport) -> String {
    let mut out = String::with_capacity(65_536);
    out.push('{');
    let _ = write!(out, "\"bead\":\"N19c-33\"");
    let _ = write!(
        out,
        ",\"controls\":{{\"all_ok\":{},\"cxh_c_ceiling_factor\":{:.6},\"cxh_c_cost_floor\":{:.6},\"cxh_c_reason\":{},\"cxh_c_rejected\":{},\"key_without_events_caught\":{},\"key_without_events_mismatches\":{},\"key_without_stencil_caught\":{},\"key_without_stencil_mismatches\":{},\"null_fork_dirty_updates\":{},\"null_fork_ok\":{},\"recompute_flags_caught\":{},\"recompute_flags_content_dirty\":{},\"recompute_flags_planted_dirty\":{}}}",
        r.controls.all_ok,
        r.controls.cxh_c_ceiling_factor,
        r.controls.cxh_c_cost_floor,
        json_escape(&r.controls.cxh_c_reason),
        r.controls.cxh_c_rejected,
        r.controls.key_without_events_caught,
        r.controls.key_without_events_mismatches,
        r.controls.key_without_stencil_caught,
        r.controls.key_without_stencil_mismatches,
        r.controls.null_fork_dirty_updates,
        r.controls.null_fork_ok,
        r.controls.recompute_flags_caught,
        r.controls.recompute_flags_content_dirty,
        r.controls.recompute_flags_planted_dirty,
    );
    let _ = write!(
        out,
        ",\"e0_memory_limit_bytes\":{},\"falsifier_max_bookkeeping_fraction\":{:.4},\"falsifier_max_dirty_fraction\":{:.4}",
        E0_MEMORY_LIMIT_BYTES, FALSIFIER_MAX_BOOKKEEPING_FRACTION, FALSIFIER_MAX_DIRTY_FRACTION
    );
    let _ = write!(out, ",\"offending_quantities\":[");
    for (i, q) in r.offending_quantities.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push_str(&json_escape(q));
    }
    out.push(']');
    let _ = write!(out, ",\"open_plan\":");
    push_variant_json(&mut out, &r.open_plan);
    let _ = write!(
        out,
        ",\"peak_store_bytes\":{},\"pilot\":\"PILOT-FARFIELD-01\",\"protocol_blake3\":{},\"protocol_path\":{},\"seed\":\"0x{:08x}\",\"total_cone_violations\":{},\"total_mismatches\":{}",
        r.peak_store_bytes,
        json_escape(&r.protocol_blake3),
        json_escape(&r.protocol_path),
        r.seed,
        r.total_cone_violations,
        r.total_mismatches,
    );
    let _ = write!(out, ",\"two_room_dry\":");
    push_variant_json(&mut out, &r.two_room_dry);
    let _ = write!(
        out,
        ",\"two_room_pooled_a\":{:.6},\"two_room_pooled_b\":{:.6},\"two_room_pooled_d\":{:.8}",
        r.two_room_pooled_a, r.two_room_pooled_b, r.two_room_pooled_d
    );
    let _ = write!(out, ",\"two_room_wet\":");
    push_variant_json(&mut out, &r.two_room_wet);
    let _ = writeln!(out, ",\"verdict\":{}}}", json_escape(r.verdict));
    out
}
