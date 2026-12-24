//! Frames of the job protocol.
//!
//! ```text
//! frame   = payload length (u32 LE), kind (one byte), payload
//! payload = header length (u32 LE), canonical JSON header, binary blocks in header order
//! ```
//!
//! A header names each block by length and BLAKE3. Whole numbers above 2^53 - 1 are written as decimal
//! strings, smaller ones as numbers, and there are no fractions. [`decode`] rebuilds the value, writes
//! its header again and accepts the frame only if both headers are the same bytes. Unknown members,
//! other spellings, damaged blocks and wrong hashes all fail that one comparison.

use std::io::{Read, Write};
use std::num::NonZeroU64;

use frob_core::canon::{CanonError, CanonWriter, CanonicalBytes, Object, Value};
use frob_core::id::{Blake3, hash_blob};
use frob_core::json::{self, INT53_MAX, Json, Limits};
use frob_core::refusal::RefusalCode;

use super::{
    Block, Cadence, Cancel, Chunk, Control, Extent, Hello, Job, Output, ProtocolError,
    ReceiptClass, Refuse, Resume,
};

/// Largest payload, 1 GiB. A job chooses `chunk_steps` so that its chunks stay below it.
pub const MAX_FRAME_BYTES: u32 = 1 << 30;

/// `last_step` of the chunk of a zero-step job.
const NO_STEP: &str = "none";

/// One message in either direction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Frame {
    Hello(Hello),
    Job(Job),
    Chunk(Chunk),
    Refuse(Refuse),
    Resume(Resume),
    Cancel(Cancel),
}

impl Frame {
    /// The kind byte of the frame.
    #[must_use]
    pub const fn kind(&self) -> u8 {
        match self {
            Self::Hello(_) => 1,
            Self::Job(_) => 2,
            Self::Chunk(_) => 3,
            Self::Refuse(_) => 4,
            Self::Resume(_) => 5,
            Self::Cancel(_) => 6,
        }
    }

    fn header(&self) -> Result<CanonicalBytes, ProtocolError> {
        match self {
            Self::Hello(hello) => header(|o| hello_members(o, hello)),
            Self::Job(job) => job_header(job, Some(&job.hash()?)),
            Self::Chunk(chunk) => header(|o| chunk_members(o, chunk)),
            Self::Refuse(refuse) => header(|o| {
                o.str("code", refuse.code.as_str())?;
                hash(o, "job_hash", &refuse.job_hash)?;
                o.str("upstream_reason", &refuse.upstream_reason)
            }),
            Self::Resume(resume) => header(|o| {
                hash(o, "job_hash", &resume.job_hash)?;
                whole(o, "next_index", resume.next_index)
            }),
            Self::Cancel(cancel) => header(|o| hash(o, "job_hash", &cancel.job_hash)),
        }
    }

    fn blocks(&self) -> Vec<&[u8]> {
        match self {
            Self::Job(job) => job.blocks().to_vec(),
            Self::Chunk(chunk) => vec![chunk.columns(), chunk.events()],
            Self::Hello(_) | Self::Refuse(_) | Self::Resume(_) | Self::Cancel(_) => Vec::new(),
        }
    }
}

/// Write one frame.
///
/// # Errors
///
/// A value that has no header, a payload over [`MAX_FRAME_BYTES`], or a failed write.
pub fn encode(frame: &Frame, to: &mut impl Write) -> Result<(), ProtocolError> {
    let header = frame.header()?;
    let blocks = frame.blocks();
    let lengths = blocks.iter().map(|b| b.len() as u64);
    let payload = payload_length(header.len() as u64, lengths)?;
    let header_length = payload_length(header.len() as u64, [])? - 4;

    let mut put = |bytes: &[u8]| to.write_all(bytes).map_err(|e| ProtocolError::Io(e.kind()));
    put(&payload.to_le_bytes())?;
    put(&[frame.kind()])?;
    put(&header_length.to_le_bytes())?;
    put(header.as_bytes())?;
    blocks.into_iter().try_for_each(put)
}

fn payload_length(
    header: u64,
    blocks: impl IntoIterator<Item = u64>,
) -> Result<u32, ProtocolError> {
    let bytes = blocks.into_iter().fold(4 + header, u64::saturating_add);
    match u32::try_from(bytes) {
        Ok(length) if length <= MAX_FRAME_BYTES => Ok(length),
        _ => Err(ProtocolError::TooLarge(bytes)),
    }
}

/// Read one frame.
///
/// # Errors
///
/// [`ProtocolError::Closed`] when the stream ends before the frame starts, and another
/// [`ProtocolError`] for a frame that [`encode`] would not have written.
pub fn decode(from: &mut impl Read) -> Result<Frame, ProtocolError> {
    let start = read(from, 5)?;
    let &[a, b, c, d, kind] = start.as_slice() else {
        return Err(if start.is_empty() {
            ProtocolError::Closed
        } else {
            ProtocolError::Truncated
        });
    };
    let length = u32::from_le_bytes([a, b, c, d]);
    if length > MAX_FRAME_BYTES {
        return Err(ProtocolError::TooLarge(length.into()));
    }
    if !(1..=6).contains(&kind) {
        return Err(ProtocolError::UnknownKind(kind));
    }
    let payload = read(from, length)?;
    if payload.len() != length as usize {
        return Err(ProtocolError::Truncated);
    }

    let mut rest = payload.as_slice();
    let header_length = match take(&mut rest, 4)? {
        &[a, b, c, d] => u32::from_le_bytes([a, b, c, d]),
        _ => return Err(ProtocolError::Truncated),
    };
    let written = take(&mut rest, header_length.into())?;
    let admitted = json::admit(written, &Limits::default())
        .map_err(|e| ProtocolError::Header(e.to_string()))?;
    let frame = rebuild(kind, admitted.value(), &mut rest)?;
    if !rest.is_empty() {
        return Err(ProtocolError::TrailingBytes(rest.len()));
    }

    let expected = frame.header()?;
    let expected = expected.as_bytes();
    if written != expected {
        let same = written.iter().zip(expected).take_while(|(a, b)| a == b);
        return Err(ProtocolError::Mismatch(same.count()));
    }
    Ok(frame)
}

/// Read up to `length` bytes. Memory grows with the bytes that arrive, not with the length claimed.
fn read(from: &mut impl Read, length: u32) -> Result<Vec<u8>, ProtocolError> {
    let mut bytes = Vec::new();
    from.take(length.into())
        .read_to_end(&mut bytes)
        .map_err(|e| ProtocolError::Io(e.kind()))?;
    Ok(bytes)
}

fn take<'a>(rest: &mut &'a [u8], length: u64) -> Result<&'a [u8], ProtocolError> {
    let (taken, left) = usize::try_from(length)
        .ok()
        .and_then(|n| rest.split_at_checked(n))
        .ok_or(ProtocolError::Truncated)?;
    *rest = left;
    Ok(taken)
}

/// The value a header and its blocks describe. The caller compares hashes and spelling.
fn rebuild(kind: u8, h: &Json<'_>, rest: &mut &[u8]) -> Result<Frame, ProtocolError> {
    Ok(match kind {
        1 => {
            let features = member(h, "features")?;
            Frame::Hello(Hello {
                protocol: text(h, "protocol")?.to_owned(),
                stack_receipt: read_hash(h, "stack_receipt")?,
                receipt_class: match text(h, "receipt_class")? {
                    "gate" => ReceiptClass::Gate,
                    "development" => ReceiptClass::Development,
                    other => return Err(bad("receipt_class", other)),
                },
                groups: list(features, "groups")?
                    .map(|g| {
                        g.as_str()
                            .map(str::to_owned)
                            .ok_or_else(|| bad("groups", ""))
                    })
                    .collect::<Result<_, _>>()?,
                capacities: member(features, "capacities")?
                    .as_object()
                    .ok_or_else(|| bad("capacities", "not an object"))?
                    .iter()
                    .map(|m| Ok((m.name.to_string(), number(&m.value, "capacities")?)))
                    .collect::<Result<_, ProtocolError>>()?,
                pid: u32::try_from(read_whole(h, "pid")?).map_err(|e| bad("pid", e))?,
            })
        }
        2 => {
            let control = member(h, "control")?;
            let bytes = block(control, rest)?;
            let cadence = member(h, "cadence")?;
            let dt: Vec<_> = list(cadence, "dt")?
                .map(|n| positive(number(n, "dt")?, "dt"))
                .collect::<Result<_, _>>()?;
            let dt = <[NonZeroU64; 2]>::try_from(dt).map_err(|_| bad("dt", "not a pair"))?;
            Frame::Job(Job {
                control: match text(control, "kind")? {
                    "schedule" => Control::Schedule(bytes),
                    "program" => Control::Program(bytes),
                    other => return Err(bad("control", other)),
                },
                initial_states: block(member(h, "initial_states")?, rest)?,
                model: block(member(h, "model")?, rest)?,
                scene: block(member(h, "scene")?, rest)?,
                stack_receipt: read_hash(h, "stack_receipt")?,
                horizon: read_whole(h, "horizon")?,
                cadence: Cadence::new(
                    dt,
                    positive(read_whole(cadence, "chunk_steps")?, "chunk_steps")?,
                    positive(read_whole(cadence, "sample_every")?, "sample_every")?,
                )?,
                seeds: list(h, "seeds")?
                    .map(|n| number(n, "seeds"))
                    .collect::<Result<_, _>>()?,
                outputs: list(h, "outputs")?
                    .map(|o| {
                        o.as_str()
                            .and_then(Output::parse)
                            .ok_or_else(|| bad("outputs", "unknown output"))
                    })
                    .collect::<Result<_, _>>()?,
            })
        }
        3 => Frame::Chunk(Chunk::new(
            read_hash(h, "job_hash")?,
            read_extent(h)?,
            block(member(h, "columns")?, rest)?,
            block(member(h, "events")?, rest)?,
        )?),
        4 => {
            let code = text(h, "code")?;
            Frame::Refuse(Refuse {
                job_hash: read_hash(h, "job_hash")?,
                code: RefusalCode::parse(code).ok_or_else(|| bad("code", code))?,
                upstream_reason: text(h, "upstream_reason")?.to_owned(),
            })
        }
        5 => Frame::Resume(Resume {
            job_hash: read_hash(h, "job_hash")?,
            next_index: read_whole(h, "next_index")?,
        }),
        6 => Frame::Cancel(Cancel {
            job_hash: read_hash(h, "job_hash")?,
        }),
        other => return Err(ProtocolError::UnknownKind(other)),
    })
}

fn read_extent(h: &Json<'_>) -> Result<Extent, ProtocolError> {
    let index = read_whole(h, "index")?;
    let first_step = read_whole(h, "first_step")?;
    let is_final = member(h, "final")?
        .as_bool()
        .ok_or_else(|| bad("final", "not a boolean"))?;
    let last_step = member(h, "last_step")?;
    let steps = if last_step.as_str() == Some(NO_STEP) {
        if index != 0 || first_step != 0 || !is_final {
            return Err(bad("last_step", "only a zero-step job has no last step"));
        }
        0
    } else {
        number(last_step, "last_step")?
            .checked_sub(first_step)
            .and_then(|more| more.checked_add(1))
            .ok_or_else(|| bad("last_step", "before the first step"))?
    };
    Ok(Extent {
        index,
        first_step,
        steps,
        is_final,
    })
}

/// The header of a job. The hash of a job is taken over the header without `job_hash`.
pub(super) fn job_header(
    job: &Job,
    job_hash: Option<&Blake3>,
) -> Result<CanonicalBytes, ProtocolError> {
    job.check_outputs()?;
    header(|o| {
        o.object("cadence", |c| {
            let [num, den] = job.cadence.dt();
            whole(c, "chunk_steps", job.cadence.chunk_steps().get())?;
            c.array("dt", |a| {
                a.push(|v| write_whole(v, num.get()))?;
                a.push(|v| write_whole(v, den.get()))
            })?;
            whole(c, "sample_every", job.cadence.sample_every().get())
        })?;
        o.object("control", |c| {
            c.str("kind", job.control.kind())?;
            block_members(c, job.control.bytes())
        })?;
        whole(o, "horizon", job.horizon)?;
        o.object("initial_states", |c| block_members(c, &job.initial_states))?;
        if let Some(job_hash) = job_hash {
            hash(o, "job_hash", job_hash)?;
        }
        o.object("model", |c| block_members(c, &job.model))?;
        o.array("outputs", |a| {
            for output in &job.outputs {
                a.push_str(&output.to_string());
            }
            Ok(())
        })?;
        o.object("scene", |c| block_members(c, &job.scene))?;
        o.array("seeds", |a| {
            job.seeds
                .iter()
                .try_for_each(|&seed| a.push(|v| write_whole(v, seed)))
        })?;
        hash(o, "stack_receipt", &job.stack_receipt)
    })
}

fn chunk_members(o: &mut Object<'_>, chunk: &Chunk) -> Result<(), CanonError> {
    let extent = chunk.extent();
    o.object("columns", |c| block_members(c, chunk.columns()))?;
    hash(o, "digest", chunk.digest())?;
    o.object("events", |c| block_members(c, chunk.events()))?;
    o.bool("final", extent.is_final)?;
    whole(o, "first_step", extent.first_step)?;
    whole(o, "index", extent.index)?;
    hash(o, "job_hash", chunk.job_hash())?;
    match extent.last_step() {
        Some(step) => whole(o, "last_step", step),
        None => o.str("last_step", NO_STEP),
    }
}

fn hello_members(o: &mut Object<'_>, hello: &Hello) -> Result<(), CanonError> {
    o.object("features", |c| {
        c.object("capacities", |m| {
            hello
                .capacities
                .iter()
                .try_for_each(|(name, &limit)| whole(m, name, limit))
        })?;
        c.array("groups", |a| {
            for group in &hello.groups {
                a.push_str(group);
            }
            Ok(())
        })
    })?;
    whole(o, "pid", hello.pid.into())?;
    o.str("protocol", &hello.protocol)?;
    o.str(
        "receipt_class",
        match hello.receipt_class {
            ReceiptClass::Gate => "gate",
            ReceiptClass::Development => "development",
        },
    )?;
    hash(o, "stack_receipt", &hello.stack_receipt)
}

fn header(
    members: impl FnOnce(&mut Object<'_>) -> Result<(), CanonError>,
) -> Result<CanonicalBytes, ProtocolError> {
    let mut writer = CanonWriter::new();
    writer.value()?.object(members)?;
    Ok(writer.finish()?)
}

fn hash(o: &mut Object<'_>, name: &str, value: &Blake3) -> Result<(), CanonError> {
    o.str(name, &value.to_hex())
}

fn block_members(o: &mut Object<'_>, bytes: &[u8]) -> Result<(), CanonError> {
    hash(o, "blake3", &hash_blob(bytes))?;
    whole(o, "len", bytes.len() as u64)
}

fn whole(o: &mut Object<'_>, name: &str, n: u64) -> Result<(), CanonError> {
    o.member(name, |v| write_whole(v, n))
}

pub(crate) fn write_whole(v: Value<'_>, n: u64) -> Result<(), CanonError> {
    match i64::try_from(n) {
        Ok(small) if small <= INT53_MAX => v.int53(small),
        _ => {
            v.u64str(n);
            Ok(())
        }
    }
}

fn bad(name: &str, why: impl std::fmt::Display) -> ProtocolError {
    ProtocolError::Header(format!("`{name}`: {why}"))
}

fn member<'a, 'j>(h: &'a Json<'j>, name: &str) -> Result<&'a Json<'j>, ProtocolError> {
    h.get(name)
        .map(|node| &node.value)
        .ok_or_else(|| bad(name, "missing"))
}

fn text<'a>(h: &'a Json<'_>, name: &str) -> Result<&'a str, ProtocolError> {
    member(h, name)?
        .as_str()
        .ok_or_else(|| bad(name, "not a string"))
}

fn list<'a, 'j>(
    h: &'a Json<'j>,
    name: &str,
) -> Result<impl Iterator<Item = &'a Json<'j>> + use<'a, 'j>, ProtocolError> {
    let items = member(h, name)?
        .as_array()
        .ok_or_else(|| bad(name, "not an array"))?;
    Ok(items.iter().map(|node| &node.value))
}

fn number(node: &Json<'_>, name: &str) -> Result<u64, ProtocolError> {
    if node.as_str().is_some() {
        return node.as_u64str().map_err(|e| bad(name, e));
    }
    let n = node.as_int53().map_err(|e| bad(name, e))?;
    u64::try_from(n).map_err(|e| bad(name, e))
}

fn read_whole(h: &Json<'_>, name: &str) -> Result<u64, ProtocolError> {
    number(member(h, name)?, name)
}

fn positive(n: u64, name: &str) -> Result<NonZeroU64, ProtocolError> {
    NonZeroU64::new(n).ok_or_else(|| bad(name, "zero"))
}

fn read_hash(h: &Json<'_>, name: &str) -> Result<Blake3, ProtocolError> {
    Blake3::from_hex(text(h, name)?).map_err(|e| bad(name, e))
}

fn block(reference: &Json<'_>, rest: &mut &[u8]) -> Result<Block, ProtocolError> {
    Ok(Block(take(rest, read_whole(reference, "len")?)?.to_vec()))
}
