//! Emit the actual build-script output for the tether registry E2E check.

// A console program: the table it prints is its output (L-7 covers libraries).
#![allow(clippy::print_stdout)]

fn main() {
    print!(
        "{}",
        include_str!(concat!(env!("OUT_DIR"), "/verbs_table.rs"))
    );
}
