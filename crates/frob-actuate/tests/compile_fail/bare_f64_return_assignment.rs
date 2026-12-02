use frob_actuate::port::{ElecPort, PowerPort};
use frob_core::qty::{Current, Voltage};

fn main() {
    let port = ElecPort::new(Voltage::new(10.0), Current::new(2.0));
    let raw_watts: f64 = port.power_in();
    let _ = raw_watts;
}
