//! C-02 compiler witness against the production BD-047 frame API.
//! Compile the good expressions and each ill-typed expression separately.
#![forbid(unsafe_code)]
use frob_lie::{
    Frame, Se3, Transform, Twist, TwistIn as Motion, Wrench, WrenchIn as Load, WrenchPushforward,
};

pub enum BaseFrame {}
pub enum LinkFrame {}
pub enum ToolFrame {}
impl Frame for BaseFrame {}
impl Frame for LinkFrame {}
impl Frame for ToolFrame {}
pub struct Reflection(pub [[f64; 3]; 3]);
#[inline(always)]
fn push<A: Frame, B: Frame>(m: &WrenchPushforward<A, B>, w: Load<B>) -> Load<A> {
    m.apply(w)
}

// Keep the batch ABI untyped. The witness inside the loop must disappear.
#[inline(never)]
pub fn batch(g: Se3, loads: &mut [Wrench]) {
    let m = Transform::<BaseFrame, ToolFrame>::new(g).wrench_pushforward();
    for w in loads {
        *w = push(&m, Load::new(*w)).raw();
    }
}

pub fn matching(g: Se3, h: Se3, x: Twist, y: Twist) -> Twist {
    let a = Transform::<BaseFrame, LinkFrame>::new(g);
    let b = Transform::<LinkFrame, ToolFrame>::new(h);
    let moved = a.compose(b).unwrap().twist_map().apply(Motion::new(x));
    (moved + Motion::new(y)).raw()
}

// The integration test builds the valid witness itself. The extra cases
// are selected one at a time only by the standalone rustc invocations.
#[cfg(not(test))]
mod mismatches {
    use super::*;
    #[cfg(bad_compose)]
    pub fn bad(g: Transform<BaseFrame, LinkFrame>, h: Transform<ToolFrame, LinkFrame>) {
        let _ = g.compose(h);
    }
    #[cfg(bad_add)]
    pub fn bad(x: Motion<LinkFrame>, y: Motion<ToolFrame>) {
        let _ = x + y;
    }
    #[cfg(bad_motion)]
    pub fn bad(m: &frob_lie::TwistMap<BaseFrame, LinkFrame>, w: Load<LinkFrame>) {
        push(m, w);
    }
    #[cfg(bad_pull)]
    pub fn bad(m: &frob_lie::WrenchPullback<BaseFrame, LinkFrame>, w: Load<LinkFrame>) {
        push(m, w);
    }
    #[cfg(bad_reflection)]
    pub fn bad(p: Reflection) {
        Transform::<BaseFrame, ToolFrame>::new(p);
    }
}
