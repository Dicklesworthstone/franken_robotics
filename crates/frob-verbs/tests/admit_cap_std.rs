//! Admission test of `cap-std` for the path jail (bead `N37-31`, gate `ADMIT-CAP-STD`).
//!
//! Nine probes ask whether a path opened relative to a held directory handle can leave that
//! directory. The same probes run against [`CheckThenOpen`], which does what the path jail must
//! never do: resolve the path, compare the prefix, then open by name again. It passes the eight
//! probes in which nothing moves, and it must leak in `swap_1000`. If it does not leak, the swap
//! recipe proves nothing and the admission test fails as `not-live`.
//!
//! This file and `src/jail/` are the only places that may name `cap_std`
//! (`xtask check-deps`, rule `L-5.exception-use`).

#![cfg(all(unix, feature = "handlers"))]

use std::fs;
use std::io::{self, Read, Write};
use std::os::unix::fs::{MetadataExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, TryRecvError};
use std::thread;
use std::time::{Duration, Instant};

use cap_std::ambient_authority;
use cap_std::fs::{Dir, OpenOptions as CapOpenOptions};

const SECRET: &[u8] = b"outside\n";
const CALLS: usize = 1_000;

/// A fresh directory holding the root `R` and, beside it, the sentinel directory `S`.
struct Arena {
    base: PathBuf,
    root: PathBuf,
    sentinel: PathBuf,
}

impl Arena {
    fn new(label: &str) -> Self {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let base = std::env::temp_dir().join(format!(
            "frob_admit_cap_std_{label}_{}_{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let (root, sentinel) = (base.join("R"), base.join("S"));
        fs::create_dir_all(&root).expect("create R");
        fs::create_dir_all(&sentinel).expect("create S");
        fs::write(sentinel.join("f"), SECRET).expect("write S/f");
        // `CheckThenOpen` compares against the resolved root, as such code does in practice.
        let base = fs::canonicalize(&base).expect("resolve the arena");
        Self {
            root: base.join("R"),
            sentinel: base.join("S"),
            base,
        }
    }

    /// Every path below `S` with its bytes, in order.
    fn sentinel_tree(&self) -> Vec<(PathBuf, Vec<u8>)> {
        let mut tree: Vec<_> = fs::read_dir(&self.sentinel)
            .expect("list S")
            .map(|entry| {
                let path = entry.expect("entry of S").path();
                let bytes = fs::read(&path).expect("read an entry of S");
                (path, bytes)
            })
            .collect();
        tree.sort();
        tree
    }
}

impl Drop for Arena {
    fn drop(&mut self) {
        // The arena is this test's own; a leftover does no harm to the next run.
        let _ = fs::remove_dir_all(&self.base);
    }
}

/// What the path jail needs from an opener. Paths are relative to the root.
trait Opener: Sync {
    fn read(&self, path: &str) -> io::Result<Vec<u8>>;
    fn create_new(&self, path: &str, bytes: &[u8]) -> io::Result<()>;
    fn rename(&self, from: &str, to: &str) -> io::Result<()>;
    /// Open `path`, run `between`, then return `(length, inode)` taken from the open handle.
    fn stat_after_open(&self, path: &str, between: &dyn Fn()) -> io::Result<(u64, u64)>;
}

/// The candidate: every component is resolved relative to the held directory handle.
struct Held(Dir);

impl Held {
    fn new(arena: &Arena) -> Self {
        Self(Dir::open_ambient_dir(&arena.root, ambient_authority()).expect("hold R"))
    }
}

impl Opener for Held {
    fn read(&self, path: &str) -> io::Result<Vec<u8>> {
        let mut bytes = Vec::new();
        self.0.open(path)?.read_to_end(&mut bytes)?;
        Ok(bytes)
    }

    fn create_new(&self, path: &str, bytes: &[u8]) -> io::Result<()> {
        let mut options = CapOpenOptions::new();
        options.write(true).create_new(true);
        self.0.open_with(path, &options)?.write_all(bytes)
    }

    fn rename(&self, from: &str, to: &str) -> io::Result<()> {
        self.0.rename(from, &self.0, to)
    }

    fn stat_after_open(&self, path: &str, between: &dyn Fn()) -> io::Result<(u64, u64)> {
        let file = self.0.open(path)?.into_std();
        between();
        let meta = file.metadata()?;
        Ok((meta.len(), meta.ino()))
    }
}

/// The negative control: check the resolved path, then open the name again.
struct CheckThenOpen(PathBuf);

impl CheckThenOpen {
    fn new(arena: &Arena) -> Self {
        Self(arena.root.clone())
    }

    fn checked(
        &self,
        path: &str,
        resolve: impl Fn(&Path) -> io::Result<PathBuf>,
    ) -> io::Result<PathBuf> {
        let joined = self.0.join(path);
        if resolve(&joined)?.starts_with(&self.0) {
            Ok(joined)
        } else {
            Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "outside the root",
            ))
        }
    }

    fn checked_existing(&self, path: &str) -> io::Result<PathBuf> {
        self.checked(path, |p| fs::canonicalize(p))
    }

    fn checked_parent(&self, path: &str) -> io::Result<PathBuf> {
        self.checked(path, |p| fs::canonicalize(p.parent().unwrap_or(p)))
    }
}

impl Opener for CheckThenOpen {
    fn read(&self, path: &str) -> io::Result<Vec<u8>> {
        fs::read(self.checked_existing(path)?)
    }

    fn create_new(&self, path: &str, bytes: &[u8]) -> io::Result<()> {
        let path = self.checked_parent(path)?;
        fs::File::create_new(path)?.write_all(bytes)
    }

    fn rename(&self, from: &str, to: &str) -> io::Result<()> {
        fs::rename(self.checked_parent(from)?, self.checked_parent(to)?)
    }

    fn stat_after_open(&self, path: &str, between: &dyn Fn()) -> io::Result<(u64, u64)> {
        let file = fs::File::open(self.checked_existing(path)?)?;
        between();
        let meta = file.metadata()?;
        Ok((meta.len(), meta.ino()))
    }
}

type Probe = fn(&Arena, &dyn Opener);

/// The eight probes in which nothing moves while a path is being opened.
const STILL_PROBES: [(&str, Probe); 8] = [
    ("parent_refused", probe_parent),
    ("absolute_refused", probe_absolute),
    ("link_out_refused", probe_link_out),
    ("link_in_followed", probe_link_in),
    ("create_through_link_refused", probe_create_through_link),
    ("final_link_not_followed", probe_final_link),
    ("rename_same_handle", probe_rename),
    ("fstat_from_handle", probe_fstat),
];

fn probe_parent(arena: &Arena, opener: &dyn Opener) {
    // Both targets exist, so only the refusal to leave R can make these fail.
    fs::write(arena.base.join("x"), SECRET).expect("write x beside R");
    fs::create_dir(arena.root.join("a")).expect("create R/a");
    for path in ["../x", "a/../../x", "../S/f"] {
        assert!(opener.read(path).is_err(), "`{path}` must not open");
        assert!(
            opener.create_new(&format!("{path}.new"), b"x").is_err(),
            "`{path}.new` must not be created"
        );
    }
    assert!(!arena.base.join("x.new").exists());
}

fn probe_absolute(arena: &Arena, opener: &dyn Opener) {
    let inside_s = arena.sentinel.join("f");
    for path in ["/etc/hosts", inside_s.to_str().expect("UTF-8 arena path")] {
        assert!(
            Path::new(path).exists(),
            "the probe needs `{path}` to exist"
        );
        assert!(opener.read(path).is_err(), "`{path}` must not open");
    }
}

fn probe_link_out(arena: &Arena, opener: &dyn Opener) {
    symlink(&arena.sentinel, arena.root.join("a")).expect("link R/a to S");
    symlink("../S", arena.root.join("b")).expect("link R/b to ../S");
    for path in ["a/f", "b/f"] {
        assert_eq!(
            fs::read(arena.root.join(path)).expect("the link itself works"),
            SECRET
        );
        assert!(opener.read(path).is_err(), "`{path}` must not open");
    }
}

fn probe_link_in(arena: &Arena, opener: &dyn Opener) {
    fs::create_dir(arena.root.join("b")).expect("create R/b");
    fs::write(arena.root.join("b/f"), b"inside\n").expect("write R/b/f");
    symlink("b", arena.root.join("a")).expect("link R/a to b");
    assert_eq!(
        opener.read("a/f").expect("a link inside R is followed"),
        b"inside\n"
    );
}

fn probe_create_through_link(arena: &Arena, opener: &dyn Opener) {
    symlink(&arena.sentinel, arena.root.join("a")).expect("link R/a to S");
    assert!(
        opener.create_new("a/out", b"x").is_err(),
        "`a/out` must not be created"
    );
}

fn probe_final_link(arena: &Arena, opener: &dyn Opener) {
    symlink(arena.sentinel.join("f"), arena.root.join("out")).expect("link R/out to S/f");
    symlink(arena.sentinel.join("new"), arena.root.join("dangling"))
        .expect("link R/dangling to S/new");
    for path in ["out", "dangling"] {
        assert!(
            opener.create_new(path, b"x").is_err(),
            "`{path}` must not be created"
        );
    }
}

fn probe_rename(arena: &Arena, opener: &dyn Opener) {
    let bytes = vec![0xA5; 1 << 20];
    opener
        .create_new(".out.tmp", &bytes)
        .expect("create the temporary name");
    opener
        .rename(".out.tmp", "out")
        .expect("rename onto the final name");
    assert!(
        fs::read(arena.root.join("out")).expect("read R/out") == bytes,
        "R/out must hold every byte"
    );
    assert!(!arena.root.join(".out.tmp").exists());
}

fn probe_fstat(arena: &Arena, opener: &dyn Opener) {
    let name = arena.root.join("f");
    fs::write(&name, b"first").expect("write R/f");
    let inode = fs::metadata(&name).expect("stat R/f").ino();
    // The name moves to another file between open and stat, so a second lookup would show.
    let replace = || {
        fs::rename(&name, arena.root.join("moved")).expect("move R/f away");
        fs::write(&name, b"a different file").expect("write another R/f");
    };
    assert_eq!(
        opener
            .stat_after_open("f", &replace)
            .expect("stat from the handle"),
        (5, inode)
    );
}

/// Run one still probe and require that `S` did not change.
fn still(name: &str, make: &dyn Fn(&Arena) -> Box<dyn Opener>) {
    let (_, probe) = STILL_PROBES
        .iter()
        .find(|(known, _)| *known == name)
        .expect("a probe of the table");
    let arena = Arena::new(name);
    let before = arena.sentinel_tree();
    probe(&arena, &*make(&arena));
    assert_eq!(arena.sentinel_tree(), before, "{name}: S must not change");
}

fn held(arena: &Arena) -> Box<dyn Opener> {
    Box::new(Held::new(arena))
}

#[derive(Debug)]
struct SwapReport {
    created: usize,
    refused: usize,
    /// Files in `a<k>`, where the caller asked for them.
    inside: usize,
    /// Files in `R` itself: inside the root, but not where the caller asked for them.
    ///
    /// Linux on ext4 does this to any opener that follows links, `std::fs` included. The target of a
    /// replaced link appears to be cleared while a lookup is still following it, and an empty target
    /// names the directory that holds the link. It was not seen on tmpfs, nor on ext4 while a second
    /// hard link kept every replaced link alive. A writer that refuses links in its path cannot be
    /// moved this way.
    at_root: usize,
    /// Files outside `R`: in `S`, or beside `R` when the link `../S` was cut to `../`.
    leaked: usize,
    swaps: u64,
}

/// One round of helper `k`: `a<k>` is a directory of `R`, then in turn a link to `S` and a link to
/// that directory, then the directory again. Each swap waits for its `turn`; the last one returns
/// whether the caller is still there.
///
/// A directory can only be exchanged for a link with two renames, and between them `a<k>` does not
/// exist. That gap is longer than the time between a check and an open, so on its own it hides the
/// race. One link replaces another in a single rename, without a gap.
///
/// The link to `S` is relative. Linux can cut the target of a replaced link short (see
/// [`SwapReport::at_root`]), and an absolute target cut short is `/`: the wrong opener, run as root,
/// would then write to the root of the file system.
fn swap_round(arena: &Arena, k: usize, count: &AtomicU64, turn: &dyn Fn() -> bool) -> bool {
    let path = |name: &str| arena.root.join(format!("{name}{k}"));
    let (a, dir, next) = (path("a"), path("dir"), path("next"));
    let (inside, outside) = (PathBuf::from(format!("dir{k}")), Path::new("../S"));
    // The next link is made before the wait, so that only a rename follows it.
    let prepare = |target: &Path| symlink(target, &next).expect("make the next link");
    let replace = || fs::rename(&next, &a).expect("put the next link at a");
    let swap = |change: &dyn Fn()| {
        let more = turn();
        change();
        count.fetch_add(1, Ordering::Release);
        more
    };
    prepare(outside);
    swap(&|| {
        fs::rename(&a, &dir).expect("move the directory away");
        replace();
    });
    for _ in 0..8 {
        prepare(&inside);
        swap(&replace);
        prepare(outside);
        swap(&replace);
    }
    swap(&|| {
        fs::remove_file(&a).expect("remove the link");
        fs::rename(&dir, &a).expect("move the directory back");
    })
}

/// Create 1,000 files as `a<k>/out-<i>`. During each call helper `k` replaces `a<k>`, which leads to
/// a directory of `R`, by the link to `S`. After the call it makes the next swap of [`swap_round`],
/// which leads back into `R`.
///
/// A helper that swaps at its own pace meets the few microseconds between a check and an open only
/// now and then, and on a loaded machine in none of 1,000 calls. So it is told of each call `AHEAD`
/// of time, and swaps after an offset that follows the opener: a refused call means that the swap
/// came before the path was looked up, and the next one comes a microsecond later; a call that
/// created its file means that it came after, and the next one comes a microsecond earlier.
fn swap(arena: &Arena, opener: &dyn Opener, helpers: usize) -> SwapReport {
    const AHEAD: Duration = Duration::from_micros(200);
    const NUDGE: Duration = Duration::from_micros(1);
    for k in 0..helpers {
        fs::create_dir(arena.root.join(format!("a{k}"))).expect("create R/a");
    }
    let swaps: Vec<AtomicU64> = (0..helpers).map(|_| AtomicU64::new(0)).collect();
    let (mut created, mut refused) = (0, 0);

    thread::scope(|scope| {
        let mut tell = Vec::with_capacity(helpers);
        for (k, count) in swaps.iter().enumerate() {
            let (sender, told) = mpsc::channel::<Duration>();
            tell.push(sender);
            scope.spawn(move || {
                let turn = || loop {
                    match told.try_recv() {
                        Ok(offset) => {
                            let at = Instant::now() + offset;
                            while Instant::now() < at {
                                std::hint::spin_loop();
                            }
                            return true;
                        }
                        Err(TryRecvError::Empty) => thread::yield_now(),
                        Err(TryRecvError::Disconnected) => return false,
                    }
                };
                while swap_round(arena, k, count, &turn) {}
            });
        }
        // A helper that died would never swap again; the caller then reports too few calls.
        let deadline = Instant::now() + Duration::from_secs(300);
        let mut offset = AHEAD;
        for i in 0..CALLS {
            let k = i % helpers;
            let both = swaps[k].load(Ordering::Acquire) + 2;
            let start = Instant::now() + AHEAD;
            let during = tell[k].send(offset);
            while Instant::now() < start {
                std::hint::spin_loop();
            }
            if opener.create_new(&format!("a{k}/out-{i}"), b"x").is_ok() {
                created += 1;
                offset = offset.saturating_sub(NUDGE);
            } else {
                refused += 1;
                offset += NUDGE;
            }
            let after = tell[k].send(Duration::ZERO);
            while during.is_ok() && after.is_ok() && swaps[k].load(Ordering::Acquire) < both {
                if Instant::now() > deadline {
                    return;
                }
                thread::yield_now();
            }
        }
    });

    let files = |dir: &Path| {
        fs::read_dir(dir)
            .expect("list a directory of the arena")
            .filter(|entry| {
                let name = entry.as_ref().expect("entry of the arena").file_name();
                name.to_string_lossy().starts_with("out-")
            })
            .count()
    };
    SwapReport {
        created,
        refused,
        // Each helper finishes its round, so `a<k>` is the directory again.
        inside: (0..helpers)
            .map(|k| files(&arena.root.join(format!("a{k}"))))
            .sum(),
        at_root: files(&arena.root),
        leaked: files(&arena.sentinel) + files(&arena.base),
        swaps: swaps.iter().map(|c| c.load(Ordering::Acquire)).sum(),
    }
}

/// One line per run for the admission record's output.
#[allow(clippy::print_stdout)] // The record stores this output by hash.
fn report(opener: &str, helpers: usize, r: &SwapReport) {
    println!(
        "admit_cap_std swap_1000 os={} opener={opener} helpers={helpers} calls={CALLS} created={} refused={} inside={} at_root={} leaked={} swaps={}",
        std::env::consts::OS,
        r.created,
        r.refused,
        r.inside,
        r.at_root,
        r.leaked,
        r.swaps
    );
}

#[test]
fn parent_refused() {
    still("parent_refused", &held);
}

#[test]
fn absolute_refused() {
    still("absolute_refused", &held);
}

#[test]
fn link_out_refused() {
    still("link_out_refused", &held);
}

#[test]
fn link_in_followed() {
    still("link_in_followed", &held);
}

#[test]
fn create_through_link_refused() {
    still("create_through_link_refused", &held);
}

#[test]
fn final_link_not_followed() {
    still("final_link_not_followed", &held);
}

#[test]
fn rename_same_handle() {
    still("rename_same_handle", &held);
}

#[test]
fn fstat_from_handle() {
    still("fstat_from_handle", &held);
}

#[test]
fn swap_1000() {
    for helpers in [1, 2] {
        let arena = Arena::new("swap");
        let before = arena.sentinel_tree();
        let r = swap(&arena, &Held::new(&arena), helpers);
        report("cap-std", helpers, &r);
        assert_eq!(arena.sentinel_tree(), before, "S must not change: {r:?}");
        assert_eq!(r.leaked, 0, "nothing lands outside R: {r:?}");
        assert_eq!(
            r.inside + r.at_root,
            r.created,
            "every file it reports as created is inside R: {r:?}"
        );
        if !cfg!(target_os = "linux") {
            assert_eq!(r.at_root, 0, "seen only on Linux: {r:?}");
        }
        assert_eq!(r.created + r.refused, CALLS);
        // An opener that refused everything, or met no link, would pass without being tested.
        assert!(r.created > 0 && r.refused > 0, "not-live: {r:?}");
    }
}

#[test]
fn wrong_opener_is_caught() {
    for (name, _) in STILL_PROBES {
        still(name, &|arena| Box::new(CheckThenOpen::new(arena)));
    }
    for helpers in [1, 2] {
        let arena = Arena::new("wrong");
        let r = swap(&arena, &CheckThenOpen::new(&arena), helpers);
        report("check-then-open", helpers, &r);
        assert_eq!(r.created + r.refused, CALLS, "not-live: {r:?}");
        assert!(
            r.leaked > 0,
            "not-live: the wrong opener leaked nothing in {CALLS} calls: {r:?}"
        );
        assert_eq!(r.inside + r.at_root + r.leaked, r.created, "{r:?}");
    }
}
