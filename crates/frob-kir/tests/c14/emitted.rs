//! Compile the actual emitter output once on the test worker. Separate
//! modules preserve the original program names and their content hashes.
use crate::c14::{corrupt_half, double};
use frob_core::id::hash_blob;
use frob_kir::emit::emit_rust;
use frob_kir::ir::Program;
use std::fmt::Write as _;
use std::fs;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::OnceLock;

static ARTIFACTS: OnceLock<String> = OnceLock::new();

pub fn artifacts() -> &'static str {
    ARTIFACTS.get().unwrap()
}

fn compile() -> PathBuf {
    let root = std::env::var_os("BIG_SCRATCH").map_or_else(std::env::temp_dir, PathBuf::from);
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = root.join(format!("frob-c14-{}-{stamp}", std::process::id()));
    fs::create_dir_all(&root).unwrap();
    let mut create = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        create.mode(0o700);
    }
    create
        .create(&dir)
        .expect("fresh private compiler directory");
    let mut src = String::from("#![forbid(unsafe_code)]\n");
    let mut artifacts = String::new();
    for mut program in [
        frob_kir::cay_step::k_cay_step_program().unwrap(),
        crate::c14::normalize(),
    ] {
        if program.name == "K-cay-step" {
            assert_eq!(
                emit_rust(&program).unwrap(),
                include_str!("../generated/k_cay_step.rs")
            );
            if frob_core::planted!(frob_kir::planted::CATALOG, "nc-0477") {
                corrupt_half(&mut program);
            }
        }
        let (target, steps) = crate::rewrite(&program);
        if program.name == "K-cay-step" {
            assert!(steps.len() >= 20);
        }
        let id = |p: &Program| p.content_hash().unwrap().to_hex();
        assert_eq!(
            crate::c14::trace::replay(&program, &id(&program), &steps, &id(&target), &[]),
            Some(target.clone())
        );
        for (suffix, p) in [("a", program), ("b", target)] {
            let name = if p.name == "K-cay-step" {
                "pose"
            } else {
                "norm"
            };
            for (width, mut p) in [(32, p.clone()), (64, double(p))] {
                if frob_core::planted!(frob_kir::planted::CATALOG, "nc-0488")
                    && name == "norm"
                    && suffix == "b"
                    && width == 32
                {
                    // A backend changes ((w² + x²) + y²) into (w² + (x² + y²)).
                    use frob_kir::ir::Op;
                    p.nodes[8].op = Op::Add(5, 6);
                    p.nodes[9].op = Op::Add(4, 8);
                }
                let text = emit_rust(&p).unwrap();
                writeln!(
                    artifacts,
                    "C14_ARTIFACT {name}_{suffix}{width}_source={} {name}_{suffix}{width}_rust={}",
                    id(&p),
                    hash_blob(text.as_bytes()).to_hex()
                )
                .unwrap();
                writeln!(src, "mod {name}_{suffix}{width} {{\n{text}\n}}").unwrap();
            }
        }
    }
    src.push_str(r#"
use std::io::{Read, Write};
macro_rules! pose {
    ($m:ident,$input:expr) => {{
        let [a,b,c,d,e,f,g,h,i,j,k,l,m,n]=std::hint::black_box($input);
        let (a,b,c,d,e,f,g,h)=$m::k_cay_step_body(a,b,c,d,e,f,g,h,i,j,k,l,m,n);
        [a,b,c,d,e,f,g,h]
    }}
}
macro_rules! norm {
    ($m:ident,$input:expr) => {{
        let [a,b,c,d]=std::hint::black_box($input);
        let (a,b,c,d)=$m::k_normalize_body(a,b,c,d);
        [a,b,c,d]
    }}
}
fn main(){
    if let Some(seed)=std::env::args().nth(1) {
        let mut state=seed.parse::<u64>().unwrap();
        let mut draw=||{
            state=state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            f64::from((state>>32) as i32)/2147483648.
        };
        for i in 0..1_000_000 {
            let mut x:[f64;14]=std::array::from_fn(|_|draw());
            x[13]*=0.1;
            let q=[x[0],x[1],x[2],x[3]];
            let n=q.iter().map(|v|v*v).sum::<f64>().sqrt();
            for v in &mut x[..4] {*v/=n;}
            let y=x.map(|v|v as f32);
            let r=q.map(|v|v as f32);
            assert_eq!(pose!(pose_a64,x).map(f64::to_bits),pose!(pose_b64,x).map(f64::to_bits),"pose f64 i={i} x={x:?}");
            assert_eq!(pose!(pose_a32,y).map(f32::to_bits),pose!(pose_b32,y).map(f32::to_bits),"pose f32 i={i} x={y:?}");
            assert_eq!(norm!(norm_a64,q).map(f64::to_bits),norm!(norm_b64,q).map(f64::to_bits),"norm f64 i={i} q={q:?}");
            assert_eq!(norm!(norm_a32,r).map(f32::to_bits),norm!(norm_b32,r).map(f32::to_bits),"norm f32 i={i} q={r:?}");
        }
        println!("1000000");
    } else {
        let mut data=Vec::new();
        std::io::stdin().read_to_end(&mut data).unwrap();
        let mut bytes=data.chunks_exact(8);
        let mut value=|| f64::from_le_bytes(bytes.next().unwrap().try_into().unwrap());
        let mut out=std::io::BufWriter::new(std::io::stdout().lock());
        for _ in 0..10_000 {
            let x:[f64;14]=std::array::from_fn(|_|value());
            let q:[f64;4]=std::array::from_fn(|_|value());
            for word in pose!(pose_a64,x).into_iter().chain(norm!(norm_a64,q)){
                out.write_all(&word.to_le_bytes()).unwrap();
            }
        }
        assert!(bytes.next().is_none());
        out.flush().unwrap();
    }
}
"#);
    ARTIFACTS.set(artifacts).unwrap();
    let path = dir.join("emitted.rs");
    let binary = dir.join("laws");
    fs::write(&path, src).unwrap();
    let built = Command::new("rustc")
        .args(["--edition=2024", "-O", "-C", "codegen-units=1"])
        .arg(path)
        .arg("-o")
        .arg(&binary)
        .output()
        .unwrap();
    assert!(
        built.status.success(),
        "C-14 emitter: {}",
        String::from_utf8_lossy(&built.stderr)
    );
    dir
}

fn run(arg: Option<u64>, input: &[u8]) -> Vec<u8> {
    static BUILD: OnceLock<PathBuf> = OnceLock::new();
    let dir = BUILD.get_or_init(compile);
    let mut cmd = Command::new(dir.join("laws"));
    if let Some(seed) = arg {
        cmd.arg(seed.to_string());
    } else {
        let file = dir.join("inputs");
        fs::write(&file, input).unwrap();
        cmd.stdin(Stdio::from(fs::File::open(file).unwrap()));
    }
    let output = cmd.output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    output.stdout
}

pub fn rational(inputs: &[u8]) -> Vec<f64> {
    let bytes = run(None, inputs);
    assert_eq!(bytes.len(), 10_000 * 12 * 8);
    bytes
        .as_chunks::<8>()
        .0
        .iter()
        .map(|x| f64::from_le_bytes(*x))
        .collect()
}

pub fn million(seed: u64) {
    assert_eq!(run(Some(seed), &[]), b"1000000\n");
}
