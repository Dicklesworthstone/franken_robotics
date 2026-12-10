//! M0 in-crate seeded fuzz smoke lane (`UWM-01` §4, `N37-05` form).
//!
//! Runs 10^5 counter-based deterministic mutated executions per bounded reader
//! (`npy_reader`, `npz_reader`, `ipc_frame`, `manifest_reader`, seed 1) and enforces
//! `N37-05`'s oracle with zero `unsafe` code (core workspace rule `N34-07`):
//! 1. `Ok(())` or `Err(e)` carrying a registered `FROB-REF-511..519` code;
//! 2. Zero panics (`catch_unwind`);
//! 3. Per-call wall time <= 1 s;
//! 4. Bounded process RSS delta on Linux (`/proc/self/status` `VmRSS`) across the 10^5
//!    run and explicit multi-gigabyte hostile allocation-bomb rejection tests.

#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use frob_worldmodel::IpcJobKind;
use frob_worldmodel::fuzz_targets::{ipc_frame, manifest_reader, npy_reader, npz_reader};
use frob_worldmodel::{
    MAX_MANIFEST_BYTES, NpyArray, NpyDtype, WorldModelError, build_ipc_job_request,
    encode_npz_stored,
};

static FUZZ_SERIALIZE: Mutex<()> = Mutex::new(());

/// Safe Linux process RSS reader (`/proc/self/status` `VmRSS` in bytes); returns `None` on non-Linux.
fn current_rss_bytes() -> Option<usize> {
    #[cfg(target_os = "linux")]
    {
        let status = std::fs::read_to_string("/proc/self/status").ok()?;
        for line in status.lines() {
            if let Some(rest) = line.strip_prefix("VmRSS:") {
                let kb: usize = rest.split_ascii_whitespace().next()?.parse().ok()?;
                return kb.checked_mul(1024);
            }
        }
        None
    }
    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}

const M0_SMOKE_EXECUTIONS: u64 = 100_000;
const M0_SMOKE_SEED: u64 = 1;
const REPLAY_SEED: u64 = 7;
const MAX_MUTATED_BYTES: usize = 4096;
const MAX_CALL_DURATION: Duration = Duration::from_secs(1);
const RSS_SAMPLE_STRIDE: u64 = 1024;
const MAX_RSS_GROWTH_BYTES: usize = 64 * MAX_MUTATED_BYTES + 16 * 1024 * 1024;

struct SplitMix64(u64);

impl SplitMix64 {
    fn from_triple(seed: u64, target_id: u64, exec_idx: u64) -> Self {
        let mut s = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15);
        s ^= target_id.wrapping_mul(0xBF58_476D_1CE4_E5B9);
        s = s
            .rotate_left(27)
            .wrapping_add(exec_idx.wrapping_mul(0x94D0_49BB_1331_11EB));
        Self(s)
    }

    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn next_usize(&mut self, bound: usize) -> usize {
        if bound <= 1 {
            0
        } else {
            (self.next_u64() as usize) % bound
        }
    }
}

const INTERESTING_TOKENS: &[&[u8]] = &[
    b"\x00",
    b"\xff",
    b"\xff\xff\xff\xff",
    b"\xff\xff\xff\xff\xff\xff\xff\xff",
    b"\x93NUMPY\x01\x00",
    b"\x93NUMPY\x02\x00",
    b"PK\x03\x04",
    b"PK\x01\x02",
    b"PK\x05\x06",
    b"\x01\x00\x10\x00",
    b"|O",
    b"../",
    b"\\",
    b"NaN",
    b"true",
    b"execution_authorized = true\n",
];

fn generate_input(seed: u64, target_id: u64, exec_idx: u64, corpus: &[Vec<u8>]) -> Vec<u8> {
    if (exec_idx as usize) < corpus.len() {
        return corpus[exec_idx as usize].clone();
    }
    let mut rng = SplitMix64::from_triple(seed, target_id, exec_idx);
    let mut buf = if !corpus.is_empty() && rng.next_usize(100) < 88 {
        corpus[rng.next_usize(corpus.len())].clone()
    } else {
        let len = rng.next_usize(128);
        let mut fresh = vec![0u8; len];
        for b in &mut fresh {
            *b = rng.next_u64() as u8;
        }
        fresh
    };

    let num_ops = 1 + rng.next_usize(5);
    for _ in 0..num_ops {
        match rng.next_usize(8) {
            // Single bit flip
            0 if !buf.is_empty() => {
                let idx = rng.next_usize(buf.len());
                buf[idx] ^= 1u8 << rng.next_usize(8);
            }
            // Random byte overwrite
            1 if !buf.is_empty() => {
                let idx = rng.next_usize(buf.len());
                buf[idx] = rng.next_u64() as u8;
            }
            // Overwrite 4 bytes with boundary integer (0, 1, u32::MAX, 2 MiB)
            2 if buf.len() >= 4 => {
                let idx = rng.next_usize(buf.len() - 3);
                let val: u32 = match rng.next_usize(5) {
                    0 => 0,
                    1 => 1,
                    2 => 2 * 1024 * 1024,
                    3 => 0x7FFF_FFFF,
                    _ => u32::MAX,
                };
                buf[idx..idx + 4].copy_from_slice(&val.to_le_bytes());
            }
            // Truncate
            3 if !buf.is_empty() => {
                let new_len = rng.next_usize(buf.len());
                buf.truncate(new_len);
            }
            // Insert interesting token
            4 => {
                let tok = INTERESTING_TOKENS[rng.next_usize(INTERESTING_TOKENS.len())];
                if buf.len() + tok.len() <= MAX_MUTATED_BYTES {
                    let pos = rng.next_usize(buf.len() + 1);
                    buf.splice(pos..pos, tok.iter().copied());
                }
            }
            // Delete small slice
            5 if buf.len() > 2 => {
                let start = rng.next_usize(buf.len());
                let max_del = (buf.len() - start).min(16);
                let del = 1 + rng.next_usize(max_del);
                buf.drain(start..start + del);
            }
            // Splice chunk from another seed
            6 if !corpus.is_empty() => {
                let donor = &corpus[rng.next_usize(corpus.len())];
                if !donor.is_empty() && buf.len() < MAX_MUTATED_BYTES {
                    let d_start = rng.next_usize(donor.len());
                    let d_len = (1 + rng.next_usize(32))
                        .min(donor.len() - d_start)
                        .min(MAX_MUTATED_BYTES - buf.len());
                    let pos = rng.next_usize(buf.len() + 1);
                    buf.splice(pos..pos, donor[d_start..d_start + d_len].iter().copied());
                }
            }
            // Append repeated bytes
            _ => {
                let extra = 1 + rng.next_usize(32);
                let byte = rng.next_u64() as u8;
                let avail = MAX_MUTATED_BYTES.saturating_sub(buf.len());
                let take = extra.min(avail);
                buf.resize(buf.len() + take, byte);
            }
        }
    }
    buf
}

fn is_registered_refusal(code: &str) -> bool {
    matches!(
        code,
        "FROB-REF-511"
            | "FROB-REF-512"
            | "FROB-REF-513"
            | "FROB-REF-514"
            | "FROB-REF-515"
            | "FROB-REF-516"
            | "FROB-REF-517"
            | "FROB-REF-518"
            | "FROB-REF-519"
    )
}

fn run_fuzz_target(
    name: &str,
    target_id: u64,
    corpus: &[Vec<u8>],
    target: fn(&[u8]) -> Result<(), WorldModelError>,
) {
    let _guard = FUZZ_SERIALIZE.lock().unwrap_or_else(|e| e.into_inner());
    let base_rss = current_rss_bytes();
    let mut ok_count: u64 = 0;
    let mut err_count: u64 = 0;
    for exec_idx in 0..M0_SMOKE_EXECUTIONS {
        let input = generate_input(M0_SMOKE_SEED, target_id, exec_idx, corpus);
        let t0 = Instant::now();
        let outcome = std::panic::catch_unwind(|| target(&input));
        let elapsed = t0.elapsed();

        let res = outcome.unwrap_or_else(|_| {
            panic!("fuzz target `{name}` panicked on seed={M0_SMOKE_SEED} exec_idx={exec_idx}")
        });
        match res {
            Ok(()) => ok_count += 1,
            Err(ref e) => {
                assert!(
                    is_registered_refusal(e.refusal_code()),
                    "fuzz target `{name}` returned unregistered refusal `{}` on exec_idx={exec_idx}",
                    e.refusal_code()
                );
                err_count += 1;
            }
        }
        assert!(
            elapsed <= MAX_CALL_DURATION,
            "fuzz target `{name}` took {:?} > 1s on exec_idx={exec_idx}",
            elapsed
        );
        if exec_idx.is_multiple_of(RSS_SAMPLE_STRIDE)
            && let (Some(base), Some(now)) = (base_rss, current_rss_bytes())
        {
            let growth = now.saturating_sub(base);
            assert!(
                growth <= MAX_RSS_GROWTH_BYTES,
                "fuzz target `{name}` RSS grew by {growth} B > budget {MAX_RSS_GROWTH_BYTES} B at exec_idx={exec_idx}"
            );
        }
    }
    if let (Some(base), Some(now)) = (base_rss, current_rss_bytes()) {
        let growth = now.saturating_sub(base);
        assert!(
            growth <= MAX_RSS_GROWTH_BYTES,
            "fuzz target `{name}` final RSS grew by {growth} B > budget {MAX_RSS_GROWTH_BYTES} B"
        );
    }
    assert_eq!(ok_count + err_count, M0_SMOKE_EXECUTIONS);
    assert!(
        ok_count > 0 && err_count > 0,
        "fuzz target `{name}` must hit both Ok ({ok_count}) and Err ({err_count}) paths"
    );
}

fn npy_corpus() -> Vec<Vec<u8>> {
    let valid_f64 = NpyArray::new(
        vec![2, 3],
        NpyDtype::F64,
        vec![1.0, 2.0, 3.0, 4.0, 5.0, 6.0],
    )
    .unwrap()
    .encode_npy()
    .unwrap();
    let valid_f32 = NpyArray::new(vec![1, 4], NpyDtype::F32, vec![0.25, -0.5, 1.0, 2.0])
        .unwrap()
        .encode_npy()
        .unwrap();
    let mut obj_npy = b"\x93NUMPY\x01\x00".to_vec();
    let obj_hdr = b"{'descr': '|O', 'fortran_order': False, 'shape': (1,), }\n";
    obj_npy.extend_from_slice(&(obj_hdr.len() as u16).to_le_bytes());
    obj_npy.extend_from_slice(obj_hdr);

    let mut nan_npy = NpyArray::new(vec![1], NpyDtype::F64, vec![1.0])
        .unwrap()
        .encode_npy()
        .unwrap();
    let n = nan_npy.len();
    nan_npy[n - 8..].copy_from_slice(&f64::NAN.to_le_bytes());

    let mut ovf_npy = b"\x93NUMPY\x01\x00".to_vec();
    let ovf_hdr =
        b"{'descr': '<f8', 'fortran_order': False, 'shape': (2147483648, 2147483648, 8), }\n";
    ovf_npy.extend_from_slice(&(ovf_hdr.len() as u16).to_le_bytes());
    ovf_npy.extend_from_slice(ovf_hdr);

    vec![valid_f64, valid_f32, obj_npy, nan_npy, ovf_npy, Vec::new()]
}

fn npz_corpus() -> Vec<Vec<u8>> {
    let a1 = NpyArray::new(vec![1, 2], NpyDtype::F64, vec![1.0, 2.0]).unwrap();
    let a2 = NpyArray::new(vec![2, 2], NpyDtype::F32, vec![0.5, 1.5, -2.0, 3.0]).unwrap();
    let mut map = BTreeMap::new();
    map.insert("pool.npy".to_owned(), a1);
    map.insert("encoder.layer.39.npy".to_owned(), a2);
    let valid_std = encode_npz_stored(&map, false).unwrap();
    let valid_zip64 = encode_npz_stored(&map, true).unwrap();

    // Planted traversal name inside stored zip bytes
    let mut trav = valid_std.clone();
    if let Some(pos) = trav.windows(8).position(|w| w == b"pool.npy") {
        trav[pos..pos + 8].copy_from_slice(b"../x.npy");
    }

    vec![
        valid_std,
        valid_zip64,
        trav,
        b"PK\x05\x06\x00\x00\x00\x00".to_vec(),
        Vec::new(),
    ]
}

fn ipc_corpus() -> Vec<Vec<u8>> {
    let req = build_ipc_job_request(
        IpcJobKind::Infer,
        "j1",
        &[("frames.npy", &"0".repeat(64))],
        42,
        &["pool".to_owned()],
        "pretrained",
        0,
        true,
        512 * 1024 * 1024,
    )
    .unwrap();
    let mut valid_frame = (req.len() as u32).to_le_bytes().to_vec();
    valid_frame.extend_from_slice(&req);

    let resp = br#"{"outputs":[],"schema":"frob.wm.ipc/1","speed_mps":3.02,"collision_risk":0.99,"status":"ok"}"#;
    let mut valid_resp = (resp.len() as u32).to_le_bytes().to_vec();
    valid_resp.extend_from_slice(resp);

    let mut oversize = (2u32 * 1024 * 1024).to_le_bytes().to_vec();
    oversize.extend_from_slice(b"{}");

    vec![
        valid_frame,
        valid_resp,
        oversize,
        b"\x00\x00\x00\x00".to_vec(),
        Vec::new(),
    ]
}

fn manifest_corpus() -> Vec<Vec<u8>> {
    let sectioned = concat!(
        "schema = \"frob.worldmodel/1\"\n",
        "model_id = \"badas-3.0\"\n",
        "backend_hint = \"track-a\"\n",
        "latent_dim = 1408\n\n",
        "[input]\n",
        "num_frames = 16\n",
        "fps_num = 8\n",
        "fps_den = 1\n",
        "frame_stride = 1\n",
        "width = 256\n",
        "height = 256\n",
        "resize = \"squash_area\"\n\n",
        "[[head]]\n",
        "name = \"speed_mps\"\n",
        "kind = \"speed\"\n",
        "output_shape = [1]\n",
        "unit = \"m/s\"\n",
        "frame = \"ego\"\n",
        "horizon_s = \"0.0\"\n",
        "dt_s = \"0.0\"\n\n",
        "[decoder]\n",
        "has_video_decoder = false\n\n",
        "[taps]\n",
        "read = [\"pool\"]\n",
        "write = [\"pool\"]\n",
        "token_layout = \"t h w\"\n\n",
        "[lineage]\n",
        "backbone_cotrained_with_heads = \"yes\"\n",
        "cotrained_heads = [\"speed_mps\"]\n",
        "ssl_checkpoint = { kind = \"none\", ref = \"\", blake3 = \"\" }\n",
        "example_clips_in_training = \"yes\"\n\n",
        "[licence]\n",
        "license_id = \"Apache-2.0\"\n\n",
        "[worker]\n",
        "script_blake3 = \"b3:0000000000000000000000000000000000000000000000000000000000000000\"\n",
        "supports_random_init = true\n\n",
        "[authorization]\n",
        "execution_authorized = false\n",
        "hardware_safety_signoff = false\n",
        "sim_to_real_certified = false\n\n",
        "[source]\n",
        "\"latent_dim\" = \"config.json:/embed_dim\"\n",
        "\"input.num_frames\" = \"config.json:/num_frames\"\n",
        "\"input.fps_num\" = \"model-card:usage\"\n",
        "\"input.fps_den\" = \"model-card:usage\"\n",
        "\"input.frame_stride\" = \"model-card:usage\"\n",
        "\"input.width\" = \"config.json:/crop_size\"\n",
        "\"input.height\" = \"config.json:/crop_size\"\n",
        "\"input.resize\" = \"badas3:video_processor\"\n",
        "\"head.speed_mps\" = \"badas3:modeling\"\n",
        "\"decoder.has_video_decoder\" = \"model-card:arch\"\n",
        "\"taps.read\" = \"measured:describe\"\n",
        "\"taps.write\" = \"measured:describe\"\n",
        "\"taps.token_layout\" = \"badas3:encoder\"\n",
        "\"lineage.backbone_cotrained_with_heads\" = \"model-card:training\"\n",
        "\"lineage.cotrained_heads\" = \"model-card:training\"\n",
        "\"lineage.ssl_checkpoint\" = \"model-card:training\"\n",
        "\"lineage.example_clips_in_training\" = \"model-card:examples\"\n",
        "\"licence.license_id\" = \"LICENSE\"\n",
        "\"worker.script_blake3\" = \"measured:blake3\"\n",
        "\"worker.supports_random_init\" = \"measured:describe\"\n",
    )
    .as_bytes()
    .to_vec();

    let license = concat!(
        "model_id = \"badas-3.0\"\n",
        "license_id = \"Apache-2.0\"\n",
        "commercial_ok = true\n",
        "redistribution_ok = true\n",
        "source_ref = \"hf:empiricearth/badas-3.0\"\n\n",
        "[files]\n",
        "\"config.json\" = \"b3:0000000000000000000000000000000000000000000000000000000000000000\"\n"
    )
    .as_bytes()
    .to_vec();

    let bad_auth = concat!(
        "schema = \"frob.worldmodel/1\"\n",
        "model_id = \"bad\"\n",
        "[licence]\nlicense_id = \"Apache-2.0\"\n",
        "[authorization]\nexecution_authorized = true\nhardware_safety_signoff = false\nsim_to_real_certified = false\n"
    )
    .as_bytes()
    .to_vec();

    vec![
        sectioned,
        license,
        bad_auth,
        b"unknown_key = 1\n".to_vec(),
        Vec::new(),
    ]
}

#[test]
fn fuzz_smoke_npy_reader() {
    let corpus = npy_corpus();
    run_fuzz_target("npy_reader", 1, &corpus, npy_reader);
}

#[test]
fn fuzz_smoke_npz_reader() {
    let corpus = npz_corpus();
    run_fuzz_target("npz_reader", 2, &corpus, npz_reader);
}

#[test]
fn fuzz_smoke_ipc_frame() {
    let corpus = ipc_corpus();
    run_fuzz_target("ipc_frame", 3, &corpus, ipc_frame);
}

#[test]
fn fuzz_smoke_manifest_reader() {
    let corpus = manifest_corpus();
    run_fuzz_target("manifest_reader", 4, &corpus, manifest_reader);
}

/// Construct a structurally valid stored-only ZIP container (LFH + CD + EOCD) whose declared
/// entry size or EOCD member count violates `WmReadLimits` without carrying gigabytes of payload.
fn build_hostile_stored_zip(
    name: &[u8],
    comp_size: u32,
    uncomp_size: u32,
    eocd_total_entries: u16,
) -> Vec<u8> {
    let mut zip = Vec::new();
    // 1. Local File Header (`PK\x03\x04`)
    zip.extend_from_slice(b"PK\x03\x04");
    zip.extend_from_slice(&20u16.to_le_bytes()); // version needed
    zip.extend_from_slice(&0u16.to_le_bytes()); // flags
    zip.extend_from_slice(&0u16.to_le_bytes()); // method = stored
    zip.extend_from_slice(&0u32.to_le_bytes()); // mod time/date
    zip.extend_from_slice(&0u32.to_le_bytes()); // crc32
    zip.extend_from_slice(&comp_size.to_le_bytes());
    zip.extend_from_slice(&uncomp_size.to_le_bytes());
    zip.extend_from_slice(&(name.len() as u16).to_le_bytes());
    zip.extend_from_slice(&0u16.to_le_bytes()); // extra len
    zip.extend_from_slice(name);

    // 2. Central Directory Header (`PK\x01\x02`)
    let cd_offset = zip.len() as u32;
    zip.extend_from_slice(b"PK\x01\x02");
    zip.extend_from_slice(&20u16.to_le_bytes()); // version made by
    zip.extend_from_slice(&20u16.to_le_bytes()); // version needed
    zip.extend_from_slice(&0u16.to_le_bytes()); // flags
    zip.extend_from_slice(&0u16.to_le_bytes()); // method = stored
    zip.extend_from_slice(&0u32.to_le_bytes()); // mod time/date
    zip.extend_from_slice(&0u32.to_le_bytes()); // crc32
    zip.extend_from_slice(&comp_size.to_le_bytes());
    zip.extend_from_slice(&uncomp_size.to_le_bytes());
    zip.extend_from_slice(&(name.len() as u16).to_le_bytes());
    zip.extend_from_slice(&0u16.to_le_bytes()); // extra len
    zip.extend_from_slice(&0u16.to_le_bytes()); // comment len
    zip.extend_from_slice(&0u16.to_le_bytes()); // disk start
    zip.extend_from_slice(&0u16.to_le_bytes()); // internal attrs
    zip.extend_from_slice(&0u32.to_le_bytes()); // external attrs
    zip.extend_from_slice(&0u32.to_le_bytes()); // local header offset
    zip.extend_from_slice(name);
    let cd_size = (zip.len() as u32) - cd_offset;

    // 3. End of Central Directory (`PK\x05\x06`)
    zip.extend_from_slice(b"PK\x05\x06");
    zip.extend_from_slice(&0u16.to_le_bytes()); // disk number
    zip.extend_from_slice(&0u16.to_le_bytes()); // cd disk number
    zip.extend_from_slice(&eocd_total_entries.to_le_bytes());
    zip.extend_from_slice(&eocd_total_entries.to_le_bytes());
    zip.extend_from_slice(&cd_size.to_le_bytes());
    zip.extend_from_slice(&cd_offset.to_le_bytes());
    zip.extend_from_slice(&0u16.to_le_bytes()); // comment len
    zip
}

#[test]
fn hostile_allocation_bombs_refuse_before_allocating() {
    let _guard = FUZZ_SERIALIZE.lock().unwrap_or_else(|e| e.into_inner());
    let base_rss = current_rss_bytes();

    // 1. NPY shape claiming ~8 exabytes of f64 data.
    let mut npy_bomb = b"\x93NUMPY\x01\x00".to_vec();
    let hdr = b"{'descr': '<f8', 'fortran_order': False, 'shape': (1000000000, 1000000000), }\n";
    npy_bomb.extend_from_slice(&(hdr.len() as u16).to_le_bytes());
    npy_bomb.extend_from_slice(hdr);

    // 2. IPC length prefix claiming ~2 GiB frame body.
    let mut ipc_bomb = 0x7FFF_FFFFu32.to_le_bytes().to_vec();
    ipc_bomb.extend_from_slice(b"{}");

    // 3. Structurally valid stored NPZ (LFH+CD+EOCD) claiming a 512 MiB member (> 256 MiB per-array cap).
    let npz_size_bomb = build_hostile_stored_zip(b"a.npy", 512 * 1024 * 1024, 512 * 1024 * 1024, 1);

    // 4. Structurally valid EOCD claiming 65,535 members (> MAX_NPZ_MEMBERS cap) before Vec::with_capacity.
    let npz_member_count_bomb = build_hostile_stored_zip(b"a.npy", 0, 0, u16::MAX);

    // 5. Deeply nested TOML array bomb exceeding strict parser depth limit.
    let mut manifest_depth_bomb = b"k = ".to_vec();
    manifest_depth_bomb.extend(std::iter::repeat_n(b'[', 128));
    manifest_depth_bomb.extend(std::iter::repeat_n(b']', 128));
    manifest_depth_bomb.push(b'\n');

    // 6. Oversized TOML manifest exceeding MAX_MANIFEST_BYTES (1 MiB).
    let manifest_size_bomb = vec![b'a'; MAX_MANIFEST_BYTES + 64];

    type ByteDecoder = fn(&[u8]) -> Result<(), WorldModelError>;
    let cases: [(&str, &[u8], ByteDecoder, &str); 6] = [
        ("npy_shape_bomb", &npy_bomb, npy_reader, "exceeds cap"),
        ("ipc_length_bomb", &ipc_bomb, ipc_frame, "out of bounds"),
        (
            "npz_per_array_size_bomb",
            &npz_size_bomb,
            npz_reader,
            "exceeds per-array cap",
        ),
        (
            "npz_member_count_bomb",
            &npz_member_count_bomb,
            npz_reader,
            "member count",
        ),
        (
            "manifest_depth_bomb",
            &manifest_depth_bomb,
            manifest_reader,
            "",
        ),
        (
            "manifest_size_bomb",
            &manifest_size_bomb,
            manifest_reader,
            "exceeds cap",
        ),
    ];
    for (name, bytes, target, expected_reason) in cases {
        let t0 = Instant::now();
        let err = target(bytes).expect_err(&format!(
            "allocation bomb for `{name}` must refuse, not succeed"
        ));
        assert!(
            is_registered_refusal(err.refusal_code()),
            "bomb `{name}` returned unregistered refusal `{}`",
            err.refusal_code()
        );
        if !expected_reason.is_empty() {
            let msg = err.to_string();
            assert!(
                msg.contains(expected_reason),
                "bomb `{name}` refused for unexpected reason (wanted `{expected_reason}`): {msg}"
            );
        }
        assert!(
            t0.elapsed() < Duration::from_millis(500),
            "bomb `{name}` took too long ({:?})",
            t0.elapsed()
        );
    }
    if let (Some(base), Some(now)) = (base_rss, current_rss_bytes()) {
        let growth = now.saturating_sub(base);
        assert!(
            growth <= MAX_RSS_GROWTH_BYTES,
            "allocation bombs grew RSS by {growth} B > budget {MAX_RSS_GROWTH_BYTES} B"
        );
    }
}

#[test]
fn fuzz_replay_is_deterministic() {
    let corpora = [
        (1u64, npy_corpus()),
        (2u64, npz_corpus()),
        (3u64, ipc_corpus()),
        (4u64, manifest_corpus()),
    ];
    for (target_id, corpus) in &corpora {
        for exec_idx in 0..1000u64 {
            let a = generate_input(REPLAY_SEED, *target_id, exec_idx, corpus);
            let b = generate_input(REPLAY_SEED, *target_id, exec_idx, corpus);
            assert_eq!(
                a, b,
                "non-deterministic replay for target={target_id} idx={exec_idx}"
            );
        }
    }
}
