use frob_actuate::port::{ElecPort, PortBalance, ShaftPort, ThermalPort};

fn main() {
    let _e = ElecPort::new(10.0, 2.0);
    let _s = ShaftPort::new(3.0, 4.0);
    let _t = ThermalPort::new(300.0, 5.0);
    let _b = PortBalance::close([20.0, -12.0, 0.0], 3.0, 5.0, 0.0);
}
