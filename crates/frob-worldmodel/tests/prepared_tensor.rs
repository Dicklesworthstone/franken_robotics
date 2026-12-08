//! Prepared video windows must reach the worker with their declared tensor axes.

#![cfg(unix)]

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use frob_worldmodel::{
    DatasetScope, FrameWindowSpec, NpyArray, NpyDtype, PadPolicy, PreparedTensorWindow,
    SubprocessWorkerConfig, SubprocessWorldModel,
};

static NEXT_FIXTURE: AtomicU64 = AtomicU64::new(0);

fn fixture() -> (SubprocessWorldModel, PathBuf) {
    let root = std::env::temp_dir().join(format!(
        "frob-prepared-worker-{}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos(),
        NEXT_FIXTURE.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(&root).unwrap();
    // Parse the actual NPY written by Rust using only Python's standard library.
    // These predictions are deliberately synthetic protocol fixtures.
    let script = r#"
import ast, json, struct, sys
reader = sys.stdin.buffer
size = struct.unpack('<I', reader.read(4))[0]
request = json.loads(reader.read(size))
with open(request['frames_npy'], 'rb') as source:
    assert source.read(8) == b'\x93NUMPY\x01\x00'
    header_size = struct.unpack('<H', source.read(2))[0]
    header = ast.literal_eval(source.read(header_size).decode('ascii').strip())
    payload = source.read()
shape = header['shape']
assert not header['fortran_order']
assert len(shape) == 5 and shape[1] == 2
assert header['descr'] in ('<f4', '<f8')
element_size = 4 if header['descr'] == '<f4' else 8
count = 1
for dimension in shape:
    count *= dimension
assert len(payload) == count * element_size
values = struct.unpack('<' + ('f' if element_size == 4 else 'd') * count, payload)
assert values[0] == 0.0 and values[-1] == 7.0
response = {
    'schema': 'frob.wm.ipc/1', 'model_mode': 'synthetic',
    'speed_mps': float(len(shape)) + shape[-1] / 100,
    'collision_risk': 0.125,
    'authorization': {
        'execution_authorized': False, 'hardware_safety_signoff': False,
        'sim_to_real_certified': False,
    },
}
encoded = json.dumps(response).encode()
sys.stdout.buffer.write(struct.pack('<I', len(encoded)) + encoded)
sys.stdout.buffer.flush()
"#;
    let config = SubprocessWorkerConfig {
        program: "python3".to_owned(),
        args: vec!["-c".to_owned(), script.to_owned()],
        model_weight_id: frob_weights::WeightId::from_hex_str(&"a".repeat(64)).unwrap(),
        window_spec: FrameWindowSpec {
            num_frames: 2,
            fps_num: 7,
            fps_den: 1,
            width: 2,
            height: 2,
            pad_policy: PadPolicy::RefuseShort,
        },
        scratch_dir: root.join("scratch"),
        watchdog_timeout_ms: 5_000,
        verify_d2_tolerance: Some(0.0),
    };
    let worker = SubprocessWorldModel::new(config, root.join("cache")).unwrap();
    (worker, root)
}

fn input(dtype: NpyDtype) -> PreparedTensorWindow {
    PreparedTensorWindow {
        clip_id: "prepared-video".to_owned(),
        scope: DatasetScope::Public,
        tensor: NpyArray::new(vec![1, 2, 1, 2, 2], dtype, (0..8).map(f64::from).collect()).unwrap(),
        frame_axis: 1,
        fps_num: 7,
        fps_den: 1,
    }
}

#[test]
fn five_dimensional_float32_window_reaches_worker_and_roundtrips_cache() {
    let (worker, root) = fixture();
    let clip = input(NpyDtype::F32);
    let (cold, taps) = worker.infer_prepared_window(&clip, &[], 19).unwrap();
    assert!(taps.is_none());
    assert_eq!(cold.speed_mps, Some(5.02));
    assert_eq!(cold.collision_risk, Some(0.125));
    assert!(cold.synthetic_label);
    assert!(!cold.padded_window);
    assert!(!cold.cache_hit);
    assert_eq!(worker.worker_invocations(), 2);

    let call = fs::read_dir(root.join("scratch"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let transported = NpyArray::decode_npy(&fs::read(call.join("frames.npy")).unwrap()).unwrap();
    assert_eq!(transported, clip.tensor);

    let (warm, _) = worker.infer_prepared_window(&clip, &[], 19).unwrap();
    assert!(warm.cache_hit);
    assert_eq!(warm.speed_mps, cold.speed_mps);
    assert_eq!(warm.latent_cache_key_hex, cold.latent_cache_key_hex);
    assert_eq!(worker.worker_invocations(), 2);
}

#[test]
fn tensor_shape_dtype_scope_and_seed_cannot_alias_cached_predictions() {
    let (worker, _) = fixture();
    let original = input(NpyDtype::F32);
    let (baseline, _) = worker.infer_prepared_window(&original, &[], 19).unwrap();
    let mut reshaped = input(NpyDtype::F32);
    reshaped.tensor.shape = vec![1, 2, 1, 4, 1];
    let mut private = input(NpyDtype::F32);
    private.scope = DatasetScope::parse("private:camera").unwrap();
    for (clip, seed) in [
        (reshaped, 19),
        (input(NpyDtype::F64), 19),
        (private, 19),
        (original, 20),
    ] {
        let (output, _) = worker.infer_prepared_window(&clip, &[], seed).unwrap();
        assert!(!output.cache_hit);
        assert_ne!(output.latent_cache_key_hex, baseline.latent_cache_key_hex);
    }
}

#[test]
fn malformed_temporal_window_is_rejected_before_worker_spawn() {
    let (worker, _) = fixture();
    for axis in [0, 5] {
        let mut clip = input(NpyDtype::F32);
        clip.frame_axis = axis;
        assert!(worker.infer_prepared_window(&clip, &[], 19).is_err());
    }
    let mut clip = input(NpyDtype::F32);
    clip.fps_num = 8;
    assert!(worker.infer_prepared_window(&clip, &[], 19).is_err());
    clip.fps_num = 7;
    clip.tensor.data[0] = f64::INFINITY;
    assert!(worker.infer_prepared_window(&clip, &[], 19).is_err());
    assert_eq!(worker.worker_invocations(), 0);
}
