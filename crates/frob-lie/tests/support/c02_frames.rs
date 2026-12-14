//! Minimal C-02 typed witness until BD-047 supplies the public frame API.
//! Compile the good expressions and each ill-typed expression separately.
#![forbid(unsafe_code)]
use frob_lie::{Se3, Se3Ops, Twist, Wrench};
use std::marker::PhantomData;

pub enum BaseFrame {}
pub enum LinkFrame {}
pub enum ToolFrame {}
pub struct Reflection(pub [[f64; 3]; 3]);
#[repr(transparent)]
pub struct Transform<A, B>(Se3, PhantomData<fn(B) -> A>);
#[repr(transparent)]
pub struct Motion<F>(Twist, PhantomData<F>);
#[repr(transparent)]
pub struct Load<F>(Wrench, PhantomData<F>);
#[repr(transparent)]
pub struct TwistMap<A, B>(Transform<A, B>);
#[repr(transparent)]
pub struct WrenchPushforward<A, B>(Transform<A, B>);
#[repr(transparent)]
pub struct WrenchPullback<A, B>(Transform<A, B>);

impl<A, B> Transform<A, B> {
    fn new(g: Se3) -> Self {
        Self(g, PhantomData)
    }
    fn compose<C>(self, rhs: Transform<B, C>) -> Transform<A, C> {
        Transform::new(self.0.compose(rhs.0).unwrap())
    }
}
impl<F> Motion<F> {
    fn plus(self, y: Self) -> Self {
        Self(self.0.plus(y.0), PhantomData)
    }
}
impl<A, B> TwistMap<A, B> {
    pub fn apply(&self, x: Motion<B>) -> Motion<A> {
        Motion(self.0.0.adjoint_twist(x.0), PhantomData)
    }
}
impl<A, B> WrenchPullback<A, B> {
    pub fn apply(&self, w: Load<A>) -> Load<B> {
        Load(self.0.0.pullback_wrench(w.0).unwrap(), PhantomData)
    }
}
#[inline(always)]
fn push<A, B>(m: &WrenchPushforward<A, B>, w: Load<B>) -> Load<A> {
    Load(m.0.0.coadjoint_wrench(w.0), PhantomData)
}

// Keep the batch ABI untyped. The witness inside the loop must disappear.
#[inline(never)]
pub fn batch(g: Se3, loads: &mut [Wrench]) {
    let m = WrenchPushforward(Transform::<BaseFrame, ToolFrame>::new(g));
    for w in loads {
        *w = push(&m, Load(*w, PhantomData)).0;
    }
}

pub fn matching(g: Se3, h: Se3, x: Twist, y: Twist) -> Twist {
    let a = Transform::<BaseFrame, LinkFrame>::new(g);
    let b = Transform::<LinkFrame, ToolFrame>::new(h);
    let moved = TwistMap(a.compose(b)).apply(Motion(x, PhantomData));
    moved.plus(Motion(y, PhantomData)).0
}

// The integration test builds the valid witness itself. The extra cases
// are selected one at a time only by the standalone rustc invocations.
#[cfg(not(test))]
mod mismatches {
    use super::*;
    #[cfg(bad_compose)]
    pub fn bad(g: Transform<BaseFrame, LinkFrame>, h: Transform<ToolFrame, LinkFrame>) {
        g.compose(h);
    }
    #[cfg(bad_add)]
    pub fn bad(x: Motion<LinkFrame>, y: Motion<ToolFrame>) {
        x.plus(y);
    }
    #[cfg(bad_motion)]
    pub fn bad(m: &TwistMap<BaseFrame, LinkFrame>, w: Load<LinkFrame>) {
        push(m, w);
    }
    #[cfg(bad_pull)]
    pub fn bad(m: &WrenchPullback<BaseFrame, LinkFrame>, w: Load<LinkFrame>) {
        push(m, w);
    }
    #[cfg(bad_reflection)]
    pub fn bad(p: Reflection) {
        Transform::<BaseFrame, ToolFrame>::new(p);
    }
}
