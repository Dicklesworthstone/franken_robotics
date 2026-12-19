//! One machine-readable settlement on stdout after the arm's output.
#![allow(clippy::print_stdout,clippy::print_stderr)]

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::PathBuf;
use std::process::{Command,ExitCode};
use frob_core::envelope::{Demand,GIB};
use frob_core::refusal::Refusal;
use frob_conformance::launch::{admit_command,run_admitted};
use frob_verbs::envelope::{Cost,Envelope,JsonBody,Tree};
use frob_verbs::envelope_meter::{Error,machine,registries};

const USAGE:&str="frob-launch --scope <gate:id|campaign:id|pretrain:id|adhoc> [--request ID] --devices N [--device-ids 0,1] --cores C --mem-gib G --wall-s S [--registries-root DIR] [--json] -- CMD [ARG...]";

struct Request {
    demand:Demand,
    cmd:Command,
    root:Option<PathBuf>,
    request:Option<String>,
}

fn parse(args:impl Iterator<Item=OsString>)->Result<Request,String>{
    let mut args=args.peekable();
    let mut fields=BTreeMap::new();
    while let Some(arg)=args.next(){
        if arg=="--" {break;}
        if arg=="--json" {continue;}
        let key=arg.into_string().map_err(|_|"invalid flag")?;
        if !matches!(key.as_str(),"--scope"|"--request"|"--devices"|"--device-ids"|"--cores"|"--mem-gib"|"--wall-s"|"--registries-root"){
            return Err(format!("unrecognized flag {key}"));
        }
        let value=args.next().and_then(|v|v.into_string().ok()).filter(|v|!v.is_empty())
            .ok_or_else(||format!("missing {key} value"))?;
        if fields.insert(key,value).is_some(){return Err("duplicate flag".into());}
    }
    let mut cmd=Command::new(args.next().ok_or("missing -- CMD")?);
    cmd.args(args);
    let field=|key:&str|fields.get(key).ok_or_else(||format!("missing {key}"));
    let positive=|key:&str|field(key)?.parse::<u64>().ok().filter(|n|*n>0).ok_or_else(||format!("invalid {key}"));
    let count=u32::try_from(positive("--devices")?).map_err(|_|"device count overflow")?;
    if count>65536{return Err("device count overflow".into());}
    let devices=if let Some(ids)=fields.get("--device-ids"){
        ids.split(',').map(|s|s.parse::<u32>().map_err(|_|"invalid device id")).collect::<Result<Vec<_>,_>>()?
    } else {(0..count).collect()};
    let demand=Demand{
        scope:field("--scope")?.clone(),machine:machine(),devices,
        cores:u32::try_from(positive("--cores")?).map_err(|_|"core count overflow")?,
        memory_bytes:positive("--mem-gib")?.checked_mul(GIB).ok_or("memory overflow")?,
        wall_s_upper:positive("--wall-s")?,
    };
    if !demand.valid() || demand.devices.len()!=count as usize {return Err("invalid scope or device list".into());}
    Ok(Request{demand,cmd,request:fields.remove("--request"),root:fields.remove("--registries-root")
        .map(PathBuf::from).or_else(||std::env::var_os("FROB_REGISTRIES_ROOT").map(PathBuf::from))})
}

fn refused(mut r:Refusal)->Result<i32,String>{
    let scratch=r.detail.as_deref()==Some("scratch-approval");
    if scratch {r.detail=None;}
    let mut envelope=Envelope::from_refusal("frob-launch",&r,Cost::ZERO).map_err(|e|e.to_string())?;
    if scratch {
        let delta=Tree::Obj(vec![("scratch_verdict".into(),Tree::Str("admitted".into()))]);
        envelope=envelope.with_delta(JsonBody::from_term(&delta).map_err(|e|e.to_string())?).map_err(|e|e.to_string())?;
    }
    println!("{}",envelope.to_canonical().map_err(|e|e.to_string())?.as_str());
    Ok(4)
}

fn launch(args:impl Iterator<Item=OsString>)->Result<i32,String>{
    let Request{demand,cmd,root,request}=parse(args)?;
    let policy=registries(root.as_deref());
    let (token,limits)=match admit_command(demand,&cmd,request.as_deref(),&policy){
        Err(Error::Refused(r))=>return refused(*r),
        Err(e)=>return Err(e.to_string()),
        Ok(pair)=>pair,
    };
    let result=run_admitted(token,cmd,limits);
    if let Some(diag)=result.diagnostic {eprintln!("{diag}");}
    let row=result.row.map_err(|e|e.to_string())?;
    println!("{}",row.to_canonical().map_err(|e|e.to_string())?.as_str());
    Ok(result.exit_code)
}

// Keep the metering process alive long enough to settle on TERM/INT/HUP.
// Rust itself uses no unsafe signal handlers. The launcher PID is retained
// by exec. Only its private process group ever receives forwarded signals.
#[cfg(unix)]
fn supervise()->std::io::Error{
    use std::os::unix::process::CommandExt;
    const WATCH:&str=r#"
import os, signal, subprocess, sys, time
requested = 0
signals = (signal.SIGTERM, signal.SIGINT, signal.SIGHUP)
def mark(signum, frame):
    global requested
    requested = signum
for sig in signals:
    signal.signal(sig, mark)
def protect_settlement():
    os.setsid()
    for sig in signals:
        signal.signal(sig, signal.SIG_IGN)
os.environ["FROB_LAUNCH_PARENT"] = str(os.getpid())
p = subprocess.Popen(sys.argv[1:], preexec_fn=protect_settlement)
while p.poll() is None:
    if requested:
        try: os.killpg(p.pid, requested)
        except ProcessLookupError: pass
    time.sleep(0.05)
sys.exit(p.returncode if p.returncode >= 0 else 128 - p.returncode)
"#;
    let exe=match std::env::current_exe(){Ok(path)=>path,Err(e)=>return e};
    Command::new("python3").args(["-I","-B","-c",WATCH]).arg(exe).arg("--settling")
        .args(std::env::args_os().skip(1)).exec()
}

fn main()->ExitCode{
    let mut args=std::env::args_os().skip(1).peekable();
    if args.peek().is_some_and(|s|s=="--help"){println!("{USAGE}");return ExitCode::SUCCESS;}
    #[cfg(unix)]
    if args.peek().is_some_and(|s|s=="--settling"){args.next();}
    else {eprintln!("frob-launch supervisor failed: {}",supervise());return ExitCode::from(125);}
    match launch(args) {
        Ok(code)=>ExitCode::from(u8::try_from(code).unwrap_or(125)),
        Err(e)=>{eprintln!("{e}\n{USAGE}");ExitCode::from(3)}
    }
}
