//! Compile the typed row for each possible subset size of two four-corner
//! soles. Only native builds opting in to the experiment use the generator.

#[cfg(feature = "stance-kernel")]
fn generate() {
    use frob_kir::{
        emit::{emit_rust, snake_ident},
        stance::solver_stance_program,
    };
    use std::{env, fmt::Write, fs, path::PathBuf};

    if env::var("CARGO_CFG_TARGET_ARCH").unwrap() == "wasm32" {
        return;
    }
    let mut source = String::new();
    let mut rows = String::from("pub(super) const ROWS: [super::Generated; 8] = [\n");
    for n in 1..=8 {
        let program = solver_stance_program(n).expect("dimensioned stance torque");
        let hash = program.content_hash().expect("stance KIR hash").to_hex();
        let name = snake_ident(&program.name);
        source.push_str(&emit_rust(&program).expect("typed native stance row"));
        // The generated function accepts scalar arguments. Bind in port
        // order once here, without interpreting the IR in the control loop.
        let args = (0..program.inputs.len())
            .map(|i| format!("x[{i}]"))
            .collect::<Vec<_>>()
            .join(", ");
        writeln!(
            rows,
            "super::Generated {{ hash: \"{hash}\", run: |x| {name}_body({args}) }},"
        )
        .unwrap();
    }
    source.push_str(&rows);
    source.push_str("];\n");
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("cargo output directory"));
    fs::write(out.join("stance_rows.rs"), source).expect("write generated stance rows");
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    #[cfg(feature = "stance-kernel")]
    generate();
}
