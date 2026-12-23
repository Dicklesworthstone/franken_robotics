//! Compile the public server builder from the exact FastMCP source pin.
use fastmcp_rust::auto::ServerBuilder;

fn main() {
    let _server = ServerBuilder::new("frob-fmcp-probe", env!("CARGO_PKG_VERSION")).build();
}
