//! Emit reproducible candidate bytes. No verification or status changes.
use frob_lemma::bundle::rigid::RigidCard;
use std::{
    env,
    io::{self, Write},
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args = env::args().skip(1).collect::<Vec<_>>();
    let mut out = io::stdout().lock();
    if args == ["--all"] {
        for &case in RigidCard::ALL {
            write!(out, "{}.frobcert\t", case.stem())?;
            out.write_all(&case.write()?.bundle_bytes)?;
            out.write_all(b"\n")?;
        }
        return Ok(());
    }
    let [name] = args.as_slice() else {
        return Err("expected specimen name or --all".into());
    };
    let card = RigidCard::ALL
        .iter()
        .find(|case| case.stem() == name)
        .ok_or("unknown specimen")?;
    out.write_all(&card.write()?.bundle_bytes)?;
    Ok(())
}
