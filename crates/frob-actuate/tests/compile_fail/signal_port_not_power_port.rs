use frob_actuate::port::{PowerPort, SignalPort};

fn read_power<P: PowerPort>(port: &P) -> frob_core::qty::Power {
    port.power_in()
}

fn main() {
    let sig = SignalPort::new(42_u32);
    let _ = read_power(&sig);
}
