#![allow(clippy::print_stdout)] // the end-to-end script reads the `fixture` and `partition` lines

use super::wire::{Frame, MAX_FRAME_BYTES, decode, encode};
use super::*;

/// SplitMix64.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// A value below `n`.
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }

    /// A value of random size, so that both spellings of whole numbers occur.
    fn whole(&mut self) -> u64 {
        let shift = self.below(64);
        self.next() >> shift
    }

    fn block(&mut self) -> Block {
        Block((0..self.below(40)).map(|_| self.next() as u8).collect())
    }

    fn hash(&mut self) -> Blake3 {
        frob_core::id::hash_blob(&self.next().to_le_bytes())
    }
}

fn nonzero(n: u64) -> NonZeroU64 {
    NonZeroU64::new(n).unwrap()
}

fn job(rng: &mut Rng) -> Job {
    let control = rng.block();
    Job {
        stack_receipt: rng.hash(),
        model: rng.block(),
        scene: rng.block(),
        initial_states: rng.block(),
        control: if rng.below(2) == 0 {
            Control::Schedule(control)
        } else {
            Control::Program(control)
        },
        horizon: rng.whole(),
        cadence: Cadence::new(
            [nonzero(1), nonzero(rng.whole().max(1))],
            nonzero(rng.whole().max(1)),
            nonzero(rng.whole().max(1)),
        )
        .unwrap(),
        seeds: (0..rng.below(4)).map(|_| rng.whole()).collect(),
        outputs: vec![
            Output::State("q".into()),
            Output::Digests,
            Output::State("v".into()),
            Output::EnergyLedger,
            Output::Events,
        ],
    }
}

fn chunk(rng: &mut Rng) -> Chunk {
    let partition = Partition::new(rng.below(5) * 7, nonzero(7));
    let extent = partition.extent(rng.below(partition.count())).unwrap();
    let events = [&b"[]"[..], br#"[{"kind":"contact","step":3}]"#][rng.below(2) as usize];
    Chunk::new(rng.hash(), extent, rng.block(), Block(events.to_vec())).unwrap()
}

/// One frame of each kind.
fn frames(rng: &mut Rng) -> [Frame; 6] {
    [
        Frame::Hello(Hello {
            protocol: PROTOCOL.into(),
            stack_receipt: rng.hash(),
            receipt_class: [ReceiptClass::Gate, ReceiptClass::Development][rng.below(2) as usize],
            groups: ["referee", "geometry"].map(str::to_owned).into(),
            capacities: [("sustained_contact_capacity".to_owned(), rng.whole())].into(),
            pid: rng.next() as u32,
        }),
        Frame::Job(job(rng)),
        Frame::Chunk(chunk(rng)),
        Frame::Refuse(Refuse {
            job_hash: rng.hash(),
            code: RefusalCode::FrobRef790,
            upstream_reason: "contact patch \"left\" has 22 points\n(\u{2264} 21)".into(),
        }),
        Frame::Resume(Resume {
            job_hash: rng.hash(),
            next_index: rng.whole(),
        }),
        Frame::Cancel(Cancel {
            job_hash: rng.hash(),
        }),
    ]
}

fn bytes_of(frame: &Frame) -> Vec<u8> {
    let mut bytes = Vec::new();
    encode(frame, &mut bytes).unwrap();
    bytes
}

/// Build a frame by hand.
fn raw(kind: u8, header: &str, blocks: &[u8]) -> Vec<u8> {
    let payload = 4 + header.len() + blocks.len();
    let mut bytes = (payload as u32).to_le_bytes().to_vec();
    bytes.push(kind);
    bytes.extend((header.len() as u32).to_le_bytes());
    bytes.extend(header.as_bytes());
    bytes.extend(blocks);
    bytes
}

/// Kind, header and blocks of an encoded frame.
fn parts(bytes: &[u8]) -> (u8, String, Vec<u8>) {
    let header = u32::from_le_bytes(bytes[5..9].try_into().unwrap()) as usize;
    let (header, blocks) = bytes[9..].split_at(header);
    (
        bytes[4],
        String::from_utf8(header.to_vec()).unwrap(),
        blocks.to_vec(),
    )
}

/// The same frame with one piece of its header replaced.
fn edited(frame: &Frame, from: &str, to: &str) -> Vec<u8> {
    let (kind, header, blocks) = parts(&bytes_of(frame));
    assert_eq!(header.matches(from).count(), 1, "`{from}` in {header}");
    raw(kind, &header.replace(from, to), &blocks)
}

fn resume(next_index: u64) -> Frame {
    Frame::Resume(Resume {
        job_hash: frob_core::id::hash_blob(b"job"),
        next_index,
    })
}

#[test]
fn frame_roundtrip_all_kinds() {
    let mut rng = Rng(1);
    for _ in 0..200 {
        let sent = frames(&mut rng);
        let stream: Vec<u8> = sent.iter().flat_map(bytes_of).collect();
        let mut from = stream.as_slice();
        let mut again = Vec::new();
        for frame in &sent {
            let received = decode(&mut from).unwrap();
            assert_eq!(received, *frame);
            encode(&received, &mut again).unwrap();
        }
        assert_eq!(again, stream);
        assert_eq!(decode(&mut from), Err(ProtocolError::Closed));
    }
}

#[test]
fn header_is_the_documented_text() {
    let (kind, header, blocks) = parts(&bytes_of(&resume(3)));
    let hash = frob_core::id::hash_blob(b"job");
    assert_eq!(kind, 5);
    assert_eq!(header, format!(r#"{{"job_hash":"{hash}","next_index":3}}"#));
    assert!(blocks.is_empty());
}

#[test]
fn job_hash_excludes_itself_and_is_stable() {
    let mut rng = Rng(2);
    for _ in 0..50 {
        let job = job(&mut rng);
        let hash = job.hash().unwrap();
        assert_eq!(job.hash().unwrap(), hash);

        let bytes = bytes_of(&Frame::Job(job));
        let Ok(Frame::Job(received)) = decode(&mut bytes.as_slice()) else {
            panic!("not a job");
        };
        assert_eq!(received.hash().unwrap(), hash);

        // Recomputed from the bytes on the wire: drop the member, append the blocks.
        let (_, header, blocks) = parts(&bytes);
        let member = format!(r#""job_hash":"{hash}","#);
        assert!(header.contains(&member));
        let canonical = [header.replace(&member, "").as_bytes(), &blocks].concat();
        assert_eq!(frob_core::id::hash_blob(&canonical), hash);
    }
}

#[test]
fn job_hash_sensitive() {
    let mut original = job(&mut Rng(3));
    original.seeds = vec![7, 8];
    let hash = original.hash().unwrap();
    type Change = fn(&mut Job);
    let changes: [(&str, Change); 11] = [
        ("seeds", |j| j.seeds[1] ^= 1),
        ("seed order", |j| j.seeds.swap(0, 1)),
        ("horizon", |j| j.horizon ^= 1),
        ("model", |j| flip(&mut j.model.0)),
        ("scene", |j| flip(&mut j.scene.0)),
        ("initial states", |j| flip(&mut j.initial_states.0)),
        ("control", |j| {
            j.control = match j.control.clone() {
                Control::Schedule(bytes) => Control::Program(bytes),
                Control::Program(bytes) => Control::Schedule(bytes),
            }
        }),
        ("control bytes", |j| {
            let (Control::Schedule(bytes) | Control::Program(bytes)) = &mut j.control;
            flip(&mut bytes.0);
        }),
        ("cadence", |j| {
            let [num, den] = j.cadence.dt();
            let more = nonzero(j.cadence.sample_every().get() ^ 2);
            j.cadence = Cadence::new([num, den], j.cadence.chunk_steps(), more).unwrap();
        }),
        ("output order", |j| j.outputs.swap(0, 1)),
        ("receipt", |j| {
            j.stack_receipt = frob_core::id::hash_blob(b"other");
        }),
    ];
    for (what, change) in changes {
        let mut changed = original.clone();
        change(&mut changed);
        assert_ne!(changed.hash().unwrap(), hash, "{what}");
    }
}

fn flip(bytes: &mut Vec<u8>) {
    match bytes.first_mut() {
        Some(byte) => *byte ^= 1,
        None => bytes.push(0),
    }
}

#[test]
fn job_fields_that_cannot_be_written_are_refused() {
    let mut twice = job(&mut Rng(4));
    twice.outputs.push(Output::Digests);
    assert!(matches!(twice.hash(), Err(ProtocolError::Header(_))));
    let mut unnamed = job(&mut Rng(4));
    unnamed.outputs.push(Output::State(String::new()));
    assert!(matches!(unnamed.hash(), Err(ProtocolError::Header(_))));
    let halves = Cadence::new([nonzero(2), nonzero(4)], DEFAULT_CHUNK_STEPS, nonzero(1));
    assert!(matches!(halves, Err(ProtocolError::Header(_))));
}

#[test]
fn partition_known_answers() {
    let bounds = |horizon| -> Vec<(u64, Option<u64>, bool)> {
        Partition::new(horizon, DEFAULT_CHUNK_STEPS)
            .extents()
            .inspect(|e| {
                let last = e.last_step().map_or("none".into(), |step| step.to_string());
                println!(
                    "partition horizon={horizon} index={} first_step={} last_step={last}",
                    e.index, e.first_step
                );
            })
            .map(|e| (e.first_step, e.last_step(), e.is_final))
            .collect()
    };
    let even = bounds(2_000);
    assert_eq!(even.len(), 8);
    for (k, chunk) in even.iter().enumerate() {
        let first = k as u64 * 250;
        assert_eq!(*chunk, (first, Some(first + 249), k == 7));
    }
    let odd = bounds(2_001);
    assert_eq!(odd.len(), 9);
    assert_eq!(odd[8], (2_000, Some(2_000), true));
    assert!(odd[..8].iter().all(|chunk| !chunk.2));
    assert_eq!(bounds(0), [(0, None, true)]);
}

#[test]
fn partition_tiles_the_horizon() {
    let mut rng = Rng(5);
    for _ in 0..2_000 {
        // Short horizons and chunks often enough to meet every remainder.
        let horizon = rng.whole() % 1_000_001;
        let chunk_steps = 1 + rng.whole() % 10_000;
        let partition = Partition::new(horizon, nonzero(chunk_steps));
        let mut next = 0;
        let mut finals = 0;
        for (k, extent) in partition.extents().enumerate() {
            assert_eq!((extent.index, extent.first_step), (k as u64, next));
            assert!(extent.steps <= chunk_steps);
            assert!(extent.steps > 0 || horizon == 0);
            next += extent.steps;
            finals += u64::from(extent.is_final);
        }
        assert_eq!((next, finals), (horizon, 1), "{horizon} / {chunk_steps}");
        assert_eq!(partition.extent(partition.count()), None);
    }
    let widest = Partition::new(u64::MAX, nonzero(u64::MAX - 1));
    assert_eq!(widest.extent(1).unwrap().last_step(), Some(u64::MAX - 1));
}

/// The key of a chunk is its place in the partition, not a range that the sender states.
#[test]
fn only_partition_extents_are_accepted() {
    let job_hash = frob_core::id::hash_blob(b"job");
    let partition = Partition::new(200, nonzero(100));
    let of =
        |extent| Chunk::new(job_hash, extent, Block(vec![0; 8]), Block(b"[]".to_vec())).unwrap();
    for extent in partition.extents() {
        assert_eq!(of(extent).check_place(&job_hash, &partition), Ok(()));
    }
    let first = partition.extent(0).unwrap();
    let overlapping = Extent {
        index: 1,
        first_step: 50,
        steps: 100,
        is_final: false,
    };
    let early_end = Extent {
        is_final: true,
        ..first
    };
    let beyond = Extent {
        index: 2,
        first_step: 200,
        steps: 100,
        is_final: true,
    };
    for extent in [overlapping, early_end, beyond] {
        assert_eq!(
            of(extent).check_place(&job_hash, &partition),
            Err(ProtocolError::NotAnExtent(extent))
        );
    }
    let other = frob_core::id::hash_blob(b"other");
    assert_eq!(
        of(first).check_place(&other, &partition),
        Err(ProtocolError::OtherJob)
    );
}

/// The digest of a chunk, computed here from its definition.
#[test]
fn chunk_digest_known_layout() {
    let mut rng = Rng(6);
    for _ in 0..50 {
        let chunk = chunk(&mut rng);
        let extent = chunk.extent();
        let bytes = [
            &chunk.job_hash().as_bytes()[..],
            &extent.index.to_le_bytes(),
            &extent.first_step.to_le_bytes(),
            &extent.steps.to_le_bytes(),
            chunk.columns(),
            chunk.events(),
        ]
        .concat();
        assert_eq!(*chunk.digest(), frob_core::id::hash_blob(&bytes));
    }
}

#[test]
fn chunk_digest_binds_position() {
    let job_hash = frob_core::id::hash_blob(b"job");
    // Same first step and count, so that only the index differs.
    let at = |index| {
        let extent = Extent {
            index,
            first_step: 750,
            steps: 250,
            is_final: false,
        };
        Chunk::new(
            job_hash,
            extent,
            Block(vec![1, 2, 3]),
            Block(b"[]".to_vec()),
        )
        .unwrap()
    };
    assert_ne!(at(3).digest(), at(4).digest());
}

#[test]
fn last_step_agrees_with_steps() {
    let job_hash = frob_core::id::hash_blob(b"job");
    let of = |horizon, index| {
        let extent = Partition::new(horizon, nonzero(250)).extent(index).unwrap();
        Frame::Chunk(
            Chunk::new(
                job_hash,
                extent,
                Block(vec![1, 2, 3]),
                Block(b"[]".to_vec()),
            )
            .unwrap(),
        )
    };
    let second = of(2_000, 1);
    let read = |bytes: Vec<u8>| decode(&mut bytes.as_slice());

    let longer = read(edited(&second, r#""last_step":499"#, r#""last_step":500"#));
    assert!(matches!(longer, Err(ProtocolError::Mismatch(_))));
    let backwards = read(edited(&second, r#""last_step":499"#, r#""last_step":249"#));
    assert!(matches!(backwards, Err(ProtocolError::Header(_))));
    let none = read(edited(
        &second,
        r#""last_step":499"#,
        r#""last_step":"none""#,
    ));
    assert!(matches!(none, Err(ProtocolError::Header(_))));

    let empty = of(0, 0);
    let (_, header, _) = parts(&bytes_of(&empty));
    assert!(header.contains(r#""last_step":"none""#), "{header}");
    let one_step = read(edited(&empty, r#""last_step":"none""#, r#""last_step":0"#));
    assert!(matches!(one_step, Err(ProtocolError::Mismatch(_))));
}

#[test]
fn u64_as_string() {
    const ABOVE: u64 = (1 << 53) + 1;
    let frame = resume(ABOVE);
    let bytes = bytes_of(&frame);
    assert!(
        parts(&bytes)
            .1
            .contains(r#""next_index":"9007199254740993""#)
    );
    assert_eq!(decode(&mut bytes.as_slice()), Ok(frame.clone()));

    let read = |bytes: Vec<u8>| decode(&mut bytes.as_slice());
    let as_number = edited(&frame, r#""9007199254740993""#, "9007199254740993");
    assert!(matches!(read(as_number), Err(ProtocolError::Header(_))));
    // The largest number written without quotes, and its neighbour.
    for (n, text) in [
        ((1 << 53) - 1, "9007199254740991"),
        (1 << 53, r#""9007199254740992""#),
    ] {
        let header = parts(&bytes_of(&resume(n))).1;
        assert!(header.contains(&format!(r#""next_index":{text}}}"#)));
    }
    let small_as_text = edited(&resume(3), ":3}", r#":"3"}"#);
    assert!(matches!(
        read(small_as_text),
        Err(ProtocolError::Mismatch(_))
    ));
}

#[test]
fn header_admits_one_spelling() {
    let read = |bytes: Vec<u8>| decode(&mut bytes.as_slice());
    let frame = resume(3);
    for float in ["3.0", "3e0", "0.5", "-3"] {
        let bytes = edited(&frame, ":3}", &format!(":{float}}}"));
        assert!(
            matches!(read(bytes), Err(ProtocolError::Header(_))),
            "{float}"
        );
    }
    let spaced = edited(&frame, ":3}", ": 3}");
    assert!(matches!(read(spaced), Err(ProtocolError::Mismatch(_))));
    let extra = edited(&frame, ":3}", r#":3,"priority":1}"#);
    assert!(matches!(read(extra), Err(ProtocolError::Mismatch(_))));
    let repeated = edited(&frame, ":3}", r#":3,"next_index":3}"#);
    assert!(matches!(read(repeated), Err(ProtocolError::Header(_))));
    let missing = edited(&frame, r#","next_index":3"#, "");
    assert!(matches!(read(missing), Err(ProtocolError::Header(_))));
}

#[test]
fn events_are_a_canonical_array() {
    let extent = Partition::new(1, nonzero(1)).extent(0).unwrap();
    let of = |events: &[u8]| {
        Chunk::new(
            frob_core::id::hash_blob(b"job"),
            extent,
            Block(Vec::new()),
            Block(events.to_vec()),
        )
    };
    assert!(of(b"[]").is_ok());
    assert!(of(br#"[{"a":1,"b":2}]"#).is_ok());
    for events in [&b""[..], b"{}", b"[ ]", br#"[{"b":2,"a":1}]"#, b"[] "] {
        assert!(matches!(of(events), Err(ProtocolError::Header(_))));
    }
}

#[test]
fn bad_lengths_and_kinds_are_typed() {
    let read = |bytes: &[u8]| decode(&mut &*bytes);
    let good = bytes_of(&Frame::Job(job(&mut Rng(7))));
    for cut in 1..good.len() {
        assert_eq!(
            read(&good[..cut]),
            Err(ProtocolError::Truncated),
            "cut at {cut}"
        );
    }
    let mut kind = good.clone();
    for unknown in [0, 7, 255] {
        kind[4] = unknown;
        assert_eq!(read(&kind), Err(ProtocolError::UnknownKind(unknown)));
    }
    // A claim of 1 GiB with nothing behind it reserves nothing and is cut off.
    let mut claim = MAX_FRAME_BYTES.to_le_bytes().to_vec();
    claim.push(3);
    assert_eq!(read(&claim), Err(ProtocolError::Truncated));
    let mut over = (MAX_FRAME_BYTES + 1).to_le_bytes().to_vec();
    over.push(3);
    let limit = u64::from(MAX_FRAME_BYTES);
    assert_eq!(read(&over), Err(ProtocolError::TooLarge(limit + 1)));

    let (kind, header, mut blocks) = parts(&good);
    blocks.push(0);
    assert_eq!(
        read(&raw(kind, &header, &blocks)),
        Err(ProtocolError::TrailingBytes(1))
    );
    let short = &blocks[..blocks.len() - 2];
    assert_eq!(
        read(&raw(kind, &header, short)),
        Err(ProtocolError::Truncated)
    );
}

/// Every damaged frame that carries a hash of its content is refused. The other four kinds carry none,
/// so a flipped digit can turn one into another valid frame, but never into the one that was sent.
#[test]
fn decode_rejects_malformed() {
    let mut rng = Rng(8);
    let mut altered = 0;
    for case in 0..1_000 {
        let frames = frames(&mut rng);
        let frame = &frames[case % frames.len()];
        let mut bytes = bytes_of(frame);
        if rng.below(2) == 0 {
            bytes.truncate(1 + rng.below(bytes.len() as u64 - 1) as usize);
        } else {
            let at = rng.below(bytes.len() as u64) as usize;
            bytes[at] ^= 1 << rng.below(8);
        }
        match decode(&mut bytes.as_slice()) {
            Err(_) => {}
            Ok(received) => {
                let sealed = matches!(frame, Frame::Job(_) | Frame::Chunk(_));
                assert!(!sealed, "case {case}: a damaged frame was accepted");
                assert_ne!(received, *frame, "case {case}");
                altered += 1;
            }
        }
    }
    assert!(altered < 500, "{altered} of 1,000 damaged frames accepted");
}

#[test]
fn debug_output_does_not_show_block_contents() {
    let mut job = job(&mut Rng(9));
    job.scene = Block(vec![211, 212, 213]);
    let text = format!("{job:?}");
    let hash = frob_core::id::hash_blob(&[211, 212, 213]);
    assert!(text.contains(&format!("scene: Block(3 bytes, {hash})")));
    assert!(!text.contains("211, 212"), "{text}");
}

#[test]
fn a_failing_stream_is_an_error() {
    struct Broken;
    impl std::io::Read for Broken {
        fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
            Err(std::io::ErrorKind::ConnectionReset.into())
        }
    }
    impl std::io::Write for Broken {
        fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
            Err(std::io::ErrorKind::BrokenPipe.into())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let reset = ProtocolError::Io(std::io::ErrorKind::ConnectionReset);
    assert_eq!(decode(&mut Broken), Err(reset));
    let pipe = ProtocolError::Io(std::io::ErrorKind::BrokenPipe);
    assert_eq!(encode(&resume(0), &mut Broken), Err(pipe));
}

#[test]
fn hello_must_match_protocol_and_receipt() {
    let receipt = frob_core::id::hash_blob(b"stack");
    let hello = Hello {
        protocol: PROTOCOL.into(),
        stack_receipt: receipt,
        receipt_class: ReceiptClass::Gate,
        groups: BTreeSet::new(),
        capacities: BTreeMap::new(),
        pid: 1,
    };
    assert_eq!(hello.check(&receipt), Ok(()));

    let other = frob_core::id::hash_blob(b"another stack");
    let wrong = hello.check(&other).unwrap_err();
    assert_eq!(
        wrong,
        WrongWorker::Receipt {
            expected: other,
            worker: receipt
        }
    );
    let newer = Hello {
        protocol: "frob.fsim-job/2".into(),
        ..hello
    };
    let wrong = newer.check(&receipt).unwrap_err().to_string();
    assert!(wrong.contains("frob.fsim-job/2") && wrong.contains(PROTOCOL));
}

/// One job, and the frames that belong to it. The expected hashes were computed with `b3sum` from bytes
/// put together outside this crate, so they check the format itself and must be the same on every machine.
#[test]
fn fixture_bytes_are_pinned() {
    let stack_receipt = frob_core::id::hash_blob(b"stack");
    let job = Job {
        stack_receipt,
        model: Block(b"model".to_vec()),
        scene: Block(b"scene".to_vec()),
        initial_states: Block((0..16).collect()),
        control: Control::Schedule(Block(b"control".to_vec())),
        horizon: 2_001,
        cadence: Cadence::new([nonzero(1), nonzero(500)], DEFAULT_CHUNK_STEPS, nonzero(5)).unwrap(),
        seeds: vec![7, (1 << 53) + 1],
        outputs: vec![Output::State("q".into()), Output::Digests, Output::Events],
    };
    let job_hash = job.hash().unwrap();
    let last = job.partition().extents().last().unwrap();
    let chunk = Chunk::new(
        job_hash,
        last,
        Block(1.5_f64.to_le_bytes().to_vec()),
        Block(br#"[{"kind":"contact","step":2000}]"#.to_vec()),
    )
    .unwrap();
    println!("fixture job blake3={job_hash}");
    println!("fixture digest blake3={}", chunk.digest());
    assert_eq!(
        job_hash.to_hex(),
        "d30138fa1f4d523de373f848f51986fe28d967477ac36cd0817fcd4e608a04db"
    );
    assert_eq!(
        chunk.digest().to_hex(),
        "b16be4f0f3596d4be558ad5bfb009ddf9a9fcd2bfeac1b0f375ea44ba744ffa0"
    );

    let frames = [
        (
            Frame::Hello(Hello {
                protocol: PROTOCOL.into(),
                stack_receipt,
                receipt_class: ReceiptClass::Gate,
                groups: ["referee", "geometry"].map(str::to_owned).into(),
                capacities: [("sustained_contact_capacity".to_owned(), 21)].into(),
                pid: 4_242,
            }),
            "58751ce9e15b008d487acadf41d76e2b019044112b3b3fcddd1dffc3b4f6cd7d",
        ),
        (
            Frame::Job(job),
            "442274c722cb2bf64c702a009560f20e793003bf9a2103956155c62ed51fe2cf",
        ),
        (
            Frame::Chunk(chunk),
            "a1f65764ba3279a69ff8de2f3fe34377ed389143593760eed6b250b6a6f842be",
        ),
        (
            Frame::Refuse(Refuse {
                job_hash,
                code: RefusalCode::FrobRef790,
                upstream_reason: "contact patch has 22 points".into(),
            }),
            "c7c6ba8d9fd432a3d7bef231dbe436d0129117d79807b45d769cd5df03b3c466",
        ),
        (
            Frame::Resume(Resume {
                job_hash,
                next_index: 8,
            }),
            "4467e576c897a55039cfb7542e343690b1191e6095148665b96e6740acd66e46",
        ),
        (
            Frame::Cancel(Cancel { job_hash }),
            "a6a805e6daa87808e09c7662edf198053da4e161c814179025c6ee7940fcf22b",
        ),
    ];
    for (frame, expected) in &frames {
        let bytes = bytes_of(frame);
        let hash = frob_core::id::hash_blob(&bytes);
        println!(
            "fixture frame-{} bytes={} blake3={hash}",
            bytes[4],
            bytes.len()
        );
        assert_eq!(hash.to_hex(), *expected);
    }
}
