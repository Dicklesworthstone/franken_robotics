//! Offline bridge to tools/kitchen_demo/steering_native.ts. Read the
//! actual source clips from stdin, bind each prefix to its original bytes
//! and emit two canonical SafeTensors archives and one JSON row per fit.
//! No simulator, actuator or network endpoint lives in this executable.
#![forbid(unsafe_code)]

use frob_core::id::BlobHasher;
use frob_core::json::{Limits, Spanned, admit};
use frob_learn::policy::orbit::BlockPolicy;
use frob_weights::safetensors::SafeTensorsArchive;
use frob_weights::steering::orbit::{Fit, FrozenSteering, PREFIXES, SourceTick};
use frob_weights::steering::{CLIP_LENGTH, Example};
use std::fs::File;
use std::io::{self, Read, Write};
use std::path::Path;
use std::time::Instant;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn array<'a, 's, const N: usize>(row: &'a Spanned<'s>) -> Result<&'a [Spanned<'s>; N]> {
    row.as_array()
        .and_then(|a| a.try_into().ok())
        .ok_or_else(|| "invalid row width".into())
}

fn number(x: &Spanned<'_>) -> Result<f64> {
    Ok(x.as_f64_lexeme()?.1)
}

fn example(row: &Spanned<'_>) -> Result<Example> {
    let [y, v, a, t, b] = array(row)?;
    Ok(Example {
        lateral_m: number(y)?,
        forward_mps: number(v)?,
        action: [number(a)?, number(t)?, number(b)?],
    })
}

fn tick(row: &Spanned<'_>) -> Result<SourceTick> {
    let [
        index,
        example_row,
        body,
        calibration,
        base,
        sensor,
        payload,
        goal,
        terrain,
        contact,
        force,
        split,
        parity,
    ] = array(row)?;
    if body.as_str() != Some("ackermann")
        || calibration.as_str() != Some("centre-v1")
        || contact.as_str() != Some("free")
    {
        return Err("unverified source lane".into());
    }
    let mut signs = [0_i8; 5];
    for (s, v) in signs.iter_mut().zip(array::<5>(parity)?) {
        *s = i8::try_from(v.as_int53()?)?;
    }
    Ok(SourceTick {
        tick: index.as_int53()?.try_into()?,
        example: example(example_row)?,
        wheelbase_m: number(base)?,
        sensor_y_m: number(sensor)?,
        payload_y_m: number(payload)?,
        goal_y_m: number(goal)?,
        dry: terrain.as_str() == Some("dry"),
        bumper_peak_n: number(force)?,
        friction_split: number(split)?,
        signs,
    })
}

fn write_archive(path: &Path, a: &SafeTensorsArchive) -> Result<String> {
    let id = a.compute_weight_id();
    let bytes = a.encode_canonical()?;
    if SafeTensorsArchive::decode_and_verify(&bytes)?.compute_weight_id() != id {
        return Err("canonical round trip changed model identity".into());
    }
    File::create_new(path)?.write_all(&bytes)?;
    Ok(id.as_str().into())
}

fn main() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let kind = match args.next().as_deref().and_then(|a| a.to_str()) {
        Some("schur") => Fit::Schur,
        Some("analytic") => Fit::Analytic,
        Some("literal") => Fit::Literal,
        Some("ordinary") => Fit::Ordinary,
        _ => return Err("specify schur, analytic, literal or ordinary".into()),
    };
    let path = args.next().ok_or("missing new output directory")?;
    if args.next().is_some() {
        return Err("unexpected extra argument".into());
    }
    let path = Path::new(&path);
    let start = Instant::now();
    let mut source = String::new();
    io::stdin()
        .lock()
        .take(1 << 20)
        .read_to_string(&mut source)?;
    if source.len() >= 1 << 20 || !source.ends_with('\n') {
        return Err("truncated steering input".into());
    }
    let mut lines = source.split_inclusive('\n');
    let header = lines.next().ok_or("missing validation rows")?;
    let mut hasher = BlobHasher::new();
    hasher.update(header.as_bytes());
    let doc = admit(header.as_bytes(), &Limits::default())?;
    let [version, seed, channels, a, b] = array(doc.root())?;
    let layout = ["lateral_m", "forward_mps", "steer_rad", "throttle", "brake"];
    if version.as_str() != Some("frob.steering-source/1")
        || !array::<5>(channels)?
            .iter()
            .map(|c| c.as_str())
            .eq(layout.map(Some))
    {
        return Err("source version or input/output channel order".into());
    }
    let seed = u32::try_from(seed.as_int53()?)?;
    let rows = lines.clone().count() * CLIP_LENGTH;
    if !PREFIXES.contains(&rows) {
        return Err("incomplete prefix".into());
    }
    let trainer = FrozenSteering::new(seed, [example(a)?, example(b)?])?;
    let mut stream = trainer.stream(kind)?;
    let setup = start.elapsed();
    std::fs::create_dir(path)?;
    let mut log = io::stdout().lock();
    let mut teacher_ns = 0;
    let mut main_ns = 0;
    let mut backup_ns = 0;
    let mut features = 0;
    let mut backup_calls = 0;
    for line in lines {
        let stamp = Instant::now();
        hasher.update(line.as_bytes());
        let doc = admit(line.as_bytes(), &Limits::default())?;
        let [start_row, values] = array(doc.root())?;
        for value in array::<3>(start_row)? {
            number(value)?;
        }
        let clip = array::<CLIP_LENGTH>(values)?
            .iter()
            .map(tick)
            .collect::<Result<Vec<_>>>()?;
        let clip = clip.try_into().map_err(|_| "incomplete clip")?;
        teacher_ns += stamp.elapsed().as_nanos();
        let cost = stream.train(&clip)?;
        teacher_ns += cost.supervision.as_nanos();
        main_ns += (cost.main.extraction + cost.main.accumulation).as_nanos();
        backup_ns += cost.backup.as_nanos();
        backup_calls += cost.backup_forwards;
        features += cost.main.feature_calls;
        let n = stream.originals();
        if !PREFIXES.contains(&n) {
            continue;
        }
        let checkpoint = stream.snapshot(BlockPolicy::Checked)?;
        let report = &checkpoint.readout;
        let stamp = Instant::now();
        let [primary, backup] = checkpoint.archives()?;
        let model = write_archive(&path.join(format!("{n}.safetensors")), &primary)?;
        let raw = write_archive(&path.join(format!("{n}-raw.safetensors")), &backup)?;
        let export_ns = stamp.elapsed().as_nanos();
        let origin = hasher.finalize().to_hex();
        let virtual_count = if kind == Fit::Ordinary { 0 } else { n };
        let fallback = report.dense_fallback.is_some();
        writeln!(
            log,
            r#"{{"seed":{seed},"steps":{n},"kind":"{kind:?}","source":"{origin}","model":"{model}","raw":"{raw}","virtual":{virtual_count},"features":{features},"validation_features":2,"backup_forwards":{backup_calls},"backup_backwards":{backup_calls},"ranks":{:?},"factors":{:?},"fallback":{fallback},"defect":{},"setup_ns":{},"preprocess_ns":{teacher_ns},"features_and_moments_ns":{main_ns},"backup_ns":{backup_ns},"averaging_ns":{},"prepare_ns":{},"solve_ns":{},"export_ns":{export_ns},"elapsed_ns":{}}}"#,
            report.isotypic_ranks,
            report.factor_dims,
            report.defect,
            setup.as_nanos(),
            report.averaging.as_nanos(),
            report.preparation.as_nanos(),
            report.solve.as_nanos(),
            start.elapsed().as_nanos()
        )?;
    }
    Ok(())
}
