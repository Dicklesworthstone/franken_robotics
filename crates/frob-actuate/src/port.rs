//! Typed power and signal ports, per-step energy accounting, and the [`Component`] trait
//! for Sinew (`N15a-01`, §15.2, `INV-SINEW-02`, `CX-142`).
//!
//! One sign convention holds across every powered port: **power is positive into the
//! component**. All physical quantities use [`frob_core::qty`]; no bare `f64` crosses any
//! public signature (rule L-6):
//!
//! ```compile_fail,E0308
//! use frob_actuate::port::ElecPort;
//! let _ = ElecPort { v: 10.0, i: 2.0 };
//! ```
//!
//! ```compile_fail,E0308
//! use frob_actuate::port::ShaftPort;
//! let _ = ShaftPort { torque: 3.0, omega: 4.0 };
//! ```
//!
//! ```compile_fail,E0308
//! use frob_actuate::port::{ElecPort, PowerPort};
//! use frob_core::qty::{Current, Voltage};
//! let p: f64 = ElecPort::new(Voltage::new(10.0), Current::new(2.0)).power_in();
//! let _ = p;
//! ```
//!
//! Signal ports carry typed messages and no power; they never implement [`PowerPort`]:
//!
//! ```compile_fail,E0277
//! use frob_actuate::port::{PowerPort, SignalPort};
//! fn take_power<P: PowerPort>(p: &P) { let _ = p.power_in(); }
//! take_power(&SignalPort::new(true));
//! ```

use std::fmt;

use frob_core::perf::workload::Rational;
use frob_core::qty::{AngularVelocity, Current, Energy, Power, Temperature, Time, Torque, Voltage};

/// Index of electrical port work in [`PortBalance::work_in`].
pub const ELEC_PORT_INDEX: usize = 0;

/// Index of mechanical shaft port work in [`PortBalance::work_in`].
pub const SHAFT_PORT_INDEX: usize = 1;

/// Index of thermal port work in [`PortBalance::work_in`].
pub const THERMAL_PORT_INDEX: usize = 2;

/// Classification of a Sinew component port.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PortKind {
    /// Electrical effort/flow pair `(Voltage, Current)`.
    Electrical,
    /// Mechanical rotational effort/flow pair `(Torque, AngularVelocity)`.
    Shaft,
    /// Thermal effort/flow pair `(Temperature, Power)`.
    Thermal,
    /// Information-only typed signal (carries zero physical power).
    Signal,
}

impl PortKind {
    /// Canonical lowercase wire name for this port kind.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Electrical => "electrical",
            Self::Shaft => "shaft",
            Self::Thermal => "thermal",
            Self::Signal => "signal",
        }
    }

    /// True for ports that exchange physical energy (`Electrical`, `Shaft`, `Thermal`).
    #[must_use]
    pub const fn carries_power(self) -> bool {
        !matches!(self, Self::Signal)
    }
}

/// Power into a component at a powered port, in watts.
///
/// Sign convention: positive means the component receives energy; negative means the
/// component delivers energy to its environment.
pub trait PowerPort {
    /// Instantaneous power flowing into the component at this port.
    #[must_use]
    fn power_in(&self) -> Power;
}

/// Mechanical shaft port with effort `torque` (N·m) and flow `omega` (rad/s).
///
/// Sign convention: `torque * omega > 0` when mechanical power flows into the component.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShaftPort {
    pub torque: Torque,
    pub omega: AngularVelocity,
}

impl ShaftPort {
    /// Construct a mechanical shaft port from typed SI torque and angular velocity.
    #[must_use]
    pub const fn new(torque: Torque, omega: AngularVelocity) -> Self {
        Self { torque, omega }
    }
}

impl PowerPort for ShaftPort {
    fn power_in(&self) -> Power {
        self.torque * self.omega
    }
}

/// Electrical terminal port with effort `v` (V) and flow `i` (A).
///
/// Sign convention: `v * i > 0` when electrical power flows into the component.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ElecPort {
    pub v: Voltage,
    pub i: Current,
}

impl ElecPort {
    /// Construct an electrical port from typed SI voltage and current.
    #[must_use]
    pub const fn new(v: Voltage, i: Current) -> Self {
        Self { v, i }
    }
}

impl PowerPort for ElecPort {
    fn power_in(&self) -> Power {
        self.v * self.i
    }
}

/// Thermal port with effort `t` (K) and heat-flow rate `q_dot` (W).
///
/// Sign convention: `q_dot > 0` when heat flows into the component.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ThermalPort {
    pub t: Temperature,
    pub q_dot: Power,
}

impl ThermalPort {
    /// Construct a thermal port from typed SI temperature and heat rate.
    #[must_use]
    pub const fn new(t: Temperature, q_dot: Power) -> Self {
        Self { t, q_dot }
    }
}

impl PowerPort for ThermalPort {
    fn power_in(&self) -> Power {
        self.q_dot
    }
}

/// Typed control or telemetry signal port carrying a message `M` and zero physical power.
///
/// Intentionally does not implement [`PowerPort`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SignalPort<M> {
    pub payload: M,
}

impl<M> SignalPort<M> {
    /// Wrap a typed signal message.
    #[must_use]
    pub const fn new(payload: M) -> Self {
        Self { payload }
    }

    /// Borrow the signal payload.
    #[must_use]
    pub const fn payload(&self) -> &M {
        &self.payload
    }

    /// Consume the signal port and return its payload.
    #[must_use]
    pub fn into_payload(self) -> M {
        self.payload
    }
}

/// Error constructing a step duration [`RationalSeconds`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StepError {
    /// Numerator or denominator was zero; a simulation step must be strictly positive.
    NonPositiveStep { num: u64, den: u64 },
}

impl fmt::Display for StepError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Self::NonPositiveStep { num, den } => {
                write!(
                    f,
                    "step duration must be strictly positive, got {num}/{den} s"
                )
            }
        }
    }
}

impl std::error::Error for StepError {}

const fn gcd_u64(mut a: u64, mut b: u64) -> u64 {
    while b != 0 {
        let r = a % b;
        a = b;
        b = r;
    }
    a
}

/// Strictly positive, reduced exact rational step duration in seconds (`num / den` s).
///
/// Wraps [`frob_core::perf::workload::Rational`] so step clocks stay exact across referee
/// and batched tiers (`ADR-SINEW-07`, D0).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RationalSeconds {
    rational: Rational,
}

impl RationalSeconds {
    /// Construct a reduced positive step duration `num / den` seconds.
    ///
    /// Reduces common factors deterministically; rejects `num == 0` or `den == 0`.
    pub fn new(num: u64, den: u64) -> Result<Self, StepError> {
        if num == 0 || den == 0 {
            return Err(StepError::NonPositiveStep { num, den });
        }
        let g = gcd_u64(num, den);
        let reduced =
            Rational::new(num / g, den / g).map_err(|_| StepError::NonPositiveStep { num, den })?;
        Ok(Self { rational: reduced })
    }

    /// Wrap an already-validated positive reduced [`Rational`].
    #[must_use]
    pub const fn from_rational(rational: Rational) -> Self {
        Self { rational }
    }

    /// Reduced numerator of the step duration in seconds.
    #[must_use]
    pub const fn num(self) -> u64 {
        self.rational.num()
    }

    /// Reduced denominator of the step duration in seconds.
    #[must_use]
    pub const fn den(self) -> u64 {
        self.rational.den()
    }

    /// Underlying exact positive reduced [`Rational`].
    #[must_use]
    pub const fn as_rational(self) -> Rational {
        self.rational
    }

    /// Convert to a typed SI [`Time`] quantity in seconds.
    #[must_use]
    pub fn as_time(self) -> Time {
        Time::new((self.rational.num() as f64) / (self.rational.den() as f64))
    }
}

impl fmt::Display for RationalSeconds {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{} s", self.num(), self.den())
    }
}

/// Static declaration of the ports exposed by a [`Component`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub struct PortSet {
    pub electrical: u16,
    pub shaft: u16,
    pub thermal: u16,
    pub signal: u16,
}

impl PortSet {
    /// Construct a port set declaring counts per port kind.
    #[must_use]
    pub const fn new(electrical: u16, shaft: u16, thermal: u16, signal: u16) -> Self {
        Self {
            electrical,
            shaft,
            thermal,
            signal,
        }
    }

    /// Total number of powered ports (`electrical + shaft + thermal`).
    #[must_use]
    pub const fn powered_count(self) -> u32 {
        (self.electrical as u32) + (self.shaft as u32) + (self.thermal as u32)
    }

    /// Total number of declared ports including signal ports.
    #[must_use]
    pub const fn total_count(self) -> u32 {
        self.powered_count() + (self.signal as u32)
    }
}

/// Typed boundary inputs applied at a component's powered ports for one step.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct PortInputs {
    pub electrical: Option<ElecPort>,
    pub shaft: Option<ShaftPort>,
    pub thermal: Option<ThermalPort>,
}

impl PortInputs {
    /// Construct an empty input set with no active powered boundary inputs.
    #[must_use]
    pub const fn empty() -> Self {
        Self {
            electrical: None,
            shaft: None,
            thermal: None,
        }
    }

    /// Construct inputs from optional electrical, shaft, and thermal ports.
    #[must_use]
    pub const fn new(
        electrical: Option<ElecPort>,
        shaft: Option<ShaftPort>,
        thermal: Option<ThermalPort>,
    ) -> Self {
        Self {
            electrical,
            shaft,
            thermal,
        }
    }

    /// Instantaneous total power flowing into the component across all active powered ports.
    #[must_use]
    pub fn total_power_in(&self) -> Power {
        let zero = Power::new(0.0);
        let e = self.electrical.map_or(zero, |p| p.power_in());
        let s = self.shaft.map_or(zero, |p| p.power_in());
        let t = self.thermal.map_or(zero, |p| p.power_in());
        e + s + t
    }
}

/// Per-step energy accounting for one element or composite (`INV-SINEW-02`, `CX-142`).
///
/// Every element and composite computes its residual through [`PortBalance::close`]:
///
/// `residual = Σ work_in - d_stored - dissipated - heat_to_ambient`
///
/// where `work_in` is `[electrical, shaft, thermal]` positive into the component.
/// A dissipating element records its internal loss in `dissipated` (never also as
/// negative `work_in[THERMAL_PORT_INDEX]`), and its assigned thermal node records the
/// same joules as positive `work_in[THERMAL_PORT_INDEX]`. When composed via
/// [`PortBalance::compose`], internal element dissipation cancels against thermal-node
/// `work_in[THERMAL_PORT_INDEX]` so stored heat is never double-counted (`CX-142`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PortBalance {
    /// Work into the component at the `[electrical, shaft, thermal]` ports, in joules.
    pub work_in: [Energy; 3],
    /// Change in stored energy `H(x_next) - H(x_prev)` over the step, in joules.
    pub d_stored: Energy,
    /// Element's own internal dissipation (R·i², friction, gear, iron) delivered as heat
    /// to its assigned thermal node, in joules.
    pub dissipated: Energy,
    /// Heat transferred directly to ambient, in joules.
    pub heat_to_ambient: Energy,
    /// Energy-balance defect `Σ work_in - d_stored - dissipated - heat_to_ambient`, in joules.
    pub residual: Energy,
}

impl PortBalance {
    /// Close a step energy balance using the single Sinew energy-balance identity
    /// shared with `BD-076`.
    ///
    /// `residual = (work_in[0] + work_in[1] + work_in[2]) - d_stored - dissipated - heat_to_ambient`.
    #[must_use]
    pub fn close(
        work_in: [Energy; 3],
        d_stored: Energy,
        dissipated: Energy,
        heat_to_ambient: Energy,
    ) -> Self {
        let total_work_in =
            work_in[ELEC_PORT_INDEX] + work_in[SHAFT_PORT_INDEX] + work_in[THERMAL_PORT_INDEX];
        let residual = total_work_in - d_stored - dissipated - heat_to_ambient;
        Self {
            work_in,
            d_stored,
            dissipated,
            heat_to_ambient,
            residual,
        }
    }

    /// Net work entering across the three powered ports (`Σ work_in`).
    #[must_use]
    pub fn net_work_in(&self) -> Energy {
        self.work_in[ELEC_PORT_INDEX]
            + self.work_in[SHAFT_PORT_INDEX]
            + self.work_in[THERMAL_PORT_INDEX]
    }

    /// Compose a closed network of element balances into one composite balance through
    /// [`PortBalance::close`].
    ///
    /// Internal element dissipation (`Σ dissipated`) cancels against thermal-port work
    /// (`Σ work_in[THERMAL_PORT_INDEX]`), leaving net external electrical, shaft, and
    /// thermal port work, total change in stored energy, and total heat to ambient.
    /// Any double-counting defect on an element is preserved identically in the composite
    /// residual (`CX-142`).
    #[must_use]
    pub fn compose(elements: &[Self]) -> Self {
        let zero = Energy::new(0.0);
        let mut elec = zero;
        let mut shaft = zero;
        let mut thermal = zero;
        let mut d_stored = zero;
        let mut dissipated = zero;
        let mut heat_to_ambient = zero;

        for b in elements {
            elec = elec + b.work_in[ELEC_PORT_INDEX];
            shaft = shaft + b.work_in[SHAFT_PORT_INDEX];
            thermal = thermal + b.work_in[THERMAL_PORT_INDEX];
            d_stored = d_stored + b.d_stored;
            dissipated = dissipated + b.dissipated;
            heat_to_ambient = heat_to_ambient + b.heat_to_ambient;
        }

        let net_thermal_port = thermal - dissipated;
        Self::close(
            [elec, shaft, net_thermal_port],
            d_stored,
            zero,
            heat_to_ambient,
        )
    }
}

/// Port-Hamiltonian actuator component interface shared by all ladder levels (L0–L4)
/// and Sinew elements (`N15a-01`, §15.2).
pub trait Component {
    /// Internal state carried across steps.
    type State;

    /// Ports exposed by this component.
    #[must_use]
    fn ports(&self) -> PortSet;

    /// Stored energy `H(x)` in joules (nonnegative for passive Sinew elements).
    #[must_use]
    fn stored_energy(&self, x: &Self::State) -> Energy;

    /// Advance `x` across step duration `h` under boundary inputs `u`, returning the
    /// closed per-step energy balance.
    #[must_use]
    fn step(&self, x: &mut Self::State, u: &PortInputs, h: RationalSeconds) -> PortBalance;
}
