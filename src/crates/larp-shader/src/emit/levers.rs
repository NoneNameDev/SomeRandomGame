//! Translation optimization levers (GPL-3.0-or-later), ported from community
//! forks (DropItLikeItsHot / Darner). Every switch is in [`crate::SWITCHES`],
//! so the shader cache keys on it automatically.
//!
//! Default ON (set `=0` to disable for A/B testing):
//! - `LARP_LEGACY_NEUTRAL`: a legacy multiply (`v_mul_legacy_f32` and kin) by a
//!   finite non-zero constant is a plain product; elsewhere a single
//!   `min(|a|, |b|) == 0` test instead of two compares + OR.
//! - `LARP_BARRIER_UAV`: a group barrier (`s_barrier`) fences UAVs only when a
//!   device memory access reaches it without an intervening fenced barrier.
//! - `LARP_F16_NATIVE`: shorter exact f32->f16 narrowing (`f16_short`, ~18 ops
//!   instead of ~43 ops).
//!
//! Opt-in (default OFF, set `=1` to enable):
//! - `LARP_LEGACY_FINITE`: assumes constant buffer / texture / buffer loads are
//!   finite for legacy multiplies (can cause minor sunset road speckles on some GPUs).
//! - `LARP_COLOUR_GUARD`: clamps NaN/overflow on pixel float colour exports.

use std::collections::HashSet;

use super::super::bitcode::{Attr, Bin, V, pred};
use super::Lower;
use crate::gfx10::Fields;
use crate::ir::{Inst, Program};

fn switch_default_on(name: &str) -> bool {
    std::env::var_os(name).is_none_or(|v| v != "0")
}

fn switch_default_off(name: &str) -> bool {
    std::env::var_os(name).is_some_and(|v| v == "1")
}

macro_rules! once_on {
    ($name:literal) => {{
        static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *ON.get_or_init(|| switch_default_on($name))
    }};
}

macro_rules! once_off {
    ($name:literal) => {{
        static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *ON.get_or_init(|| switch_default_off($name))
    }};
}

pub(super) fn f16_native_on() -> bool {
    once_on!("LARP_F16_NATIVE")
}

fn colour_guard_on() -> bool {
    once_off!("LARP_COLOUR_GUARD")
}

fn barrier_uav_on() -> bool {
    once_on!("LARP_BARRIER_UAV")
}

/// `LARP_CLASS_SHORT` (default ON; `=0` disables): a class compare (`v_cmp_class_f32/f16`)
/// whose mask is a constant naming each class for both signs alike is one
/// compare of the magnitude's bits with infinity's ([`class_by_magnitude`])
/// in place of the full class decode (~22 operations). Bit-exact: the classes
/// are read from the same bits. Every mask in the title's programs (32,763
/// sites) is one of the four.
pub(super) fn class_short_on() -> bool {
    once_on!("LARP_CLASS_SHORT")
}

/// For a constant class mask, the unsigned compare of `bits & !sign` against
/// infinity's bits that answers it, when the mask names each class for both
/// signs alike: NaN (3), infinity (0x204), finite (0x1f8), NaN or infinity
/// (0x207). (Bits past the tenth name no class.)
pub(super) fn class_by_magnitude(mask: u32) -> Option<u8> {
    match mask & 0x3ff {
        0x003 => Some(pred::IUGT),
        0x204 => Some(pred::EQ),
        0x1f8 => Some(pred::IULT),
        0x207 => Some(pred::IUGE),
        _ => None,
    }
}

/// The zero test a legacy product keeps ([`Lower::legacy_mul_lever`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ZeroTest {
    Plain,
    A,
    B,
    Min,
    Both,
}

fn zero_test(
    neutral: bool,
    finite: bool,
    (fa, ka): (bool, Option<f32>),
    (fb, kb): (bool, Option<f32>),
) -> ZeroTest {
    let nonzero = |k: Option<f32>| k.is_some_and(|k| k != 0.0 && k.is_finite());
    let (fa, fb) = (finite && fa, finite && fb);
    if fa && fb || neutral && (nonzero(ka) || nonzero(kb)) {
        ZeroTest::Plain
    } else if fa {
        ZeroTest::A
    } else if fb {
        ZeroTest::B
    } else if neutral {
        ZeroTest::Min
    } else {
        ZeroTest::Both
    }
}

const HDR_MAX: f32 = 64512.0;

fn guarded_bits(bits: u32) -> u32 {
    let abs = bits & 0x7FFF_FFFF;
    if abs > 0x7F80_0000 {
        0
    } else if abs > HDR_MAX.to_bits() {
        bits & 0x8000_0000 | HDR_MAX.to_bits()
    } else {
        bits
    }
}

impl Lower<'_> {
    /// `LARP_COLOUR_GUARD=1`: clamps NaN to 0 and overflow to `HDR_MAX`.
    pub(super) fn colour_guard(&mut self, f: V) -> V {
        if !colour_guard_on() {
            return f;
        }
        if let Some(k) = self.s.m.float_k(f) {
            return self.s.m.f32(guarded_bits(k.to_bits()));
        }
        let c = self.cur;
        let bits = self.as_int(f);
        let mag = self.s.m.i32(0x7FFF_FFFF);
        let abs = self.s.m.bin(c, Bin::And, bits, mag);
        let inf = self.s.m.i32(0x7F80_0000);
        let nan = self.s.m.cmp(c, pred::IUGT, abs, inf);
        let bound = self.s.m.i32(HDR_MAX.to_bits());
        let over = self.s.m.cmp(c, pred::IUGT, abs, bound);
        let sign_bit = self.s.m.i32(0x8000_0000);
        let sign = self.s.m.bin(c, Bin::And, bits, sign_bit);
        let big = self.s.m.bin(c, Bin::Or, sign, bound);
        let zero = self.s.m.i32(0);
        let r = self.s.m.select(c, over, big, bits);
        let r = self.s.m.select(c, nan, zero, r);
        self.as_float(r)
    }

    /// `LARP_LEGACY_FAST` (default ON): lowers `v_mul_legacy_f32` directly to
    /// IEEE `fmul` (eliminates FAbs/FMin/FCmp/Select guards on buffer-loaded
    /// operands; set `LARP_LEGACY_FAST=0` to fall back to `LARP_LEGACY_NEUTRAL`
    /// + `LARP_LEGACY_FINITE`).
    pub(super) fn legacy_mul_lever(&mut self, a: V, b: V) -> Option<V> {
        if once_on!("LARP_LEGACY_FAST") {
            return Some(self.s.m.bin(self.cur, Bin::Mul, a, b));
        }
        let (neutral, finite) = (once_on!("LARP_LEGACY_NEUTRAL"), once_on!("LARP_LEGACY_FINITE"));
        if !neutral && !finite {
            return None;
        }
        let m = &self.s.m;
        let side = |x: V| (finite && m.assumed_finite(x, 8), m.float_k(x));
        let test = zero_test(neutral, finite, side(a), side(b));
        let c = self.cur;
        let tested = match test {
            ZeroTest::Both => return None,
            ZeroTest::Plain => return Some(self.s.m.bin(c, Bin::Mul, a, b)),
            ZeroTest::A => a,
            ZeroTest::B => b,
            ZeroTest::Min => {
                let f32t = self.s.t.f32;
                let aa = self.s.op(c, "unary.f32", Attr::ReadNone, f32t, 6, &[a]);
                let ab = self.s.op(c, "unary.f32", Attr::ReadNone, f32t, 6, &[b]);
                self.s.op(c, "binary.f32", Attr::ReadNone, f32t, 36, &[aa, ab])
            }
        };
        let m = self.s.m.bin(c, Bin::Mul, a, b);
        let zero = self.s.m.f32(0);
        let z = self.s.m.cmp(c, pred::OEQ, tested, zero);
        Some(self.s.m.select(c, z, zero, m))
    }
}

/// `LARP_BARRIER_UAV` (default ON): the `s_barrier`s of a program that writes UAVs
/// that keep the UAV fence, as `(block, instruction)`.
pub(super) fn uav_fences(
    p: &Program,
    writes: bool,
    no_barrier: &HashSet<usize>,
) -> Option<HashSet<(usize, usize)>> {
    (barrier_uav_on() && writes).then(|| needed(p, |b, _| !no_barrier.contains(&b)))
}

fn touches_memory(inst: &Inst) -> bool {
    matches!(
        inst.fields,
        Fields::Image { .. } | Fields::Buffer { .. } | Fields::Smem { .. } | Fields::Flat { .. }
    )
}

fn needed(p: &Program, emitted: impl Fn(usize, usize) -> bool) -> HashSet<(usize, usize)> {
    let barrier = |b: usize, i: usize, inst: &Inst| {
        matches!(inst.fields, Fields::Sopp { .. }) && inst.name() == "s_barrier" && emitted(b, i)
    };
    let walk = |b: usize, mut dirty: bool, mut at: Option<&mut HashSet<(usize, usize)>>| {
        for (i, inst) in p.blocks[b].insts.iter().enumerate() {
            if touches_memory(inst) {
                dirty = true;
            } else if barrier(b, i, inst) {
                if dirty
                    && let Some(set) = at.as_deref_mut()
                {
                    set.insert((b, i));
                }
                dirty = false;
            }
        }
        dirty
    };
    let n = p.blocks.len();
    let mut dirty_in = vec![false; n];
    let mut changed = true;
    while changed {
        changed = false;
        for b in 0..n {
            if walk(b, dirty_in[b], None) {
                for s in p.blocks[b].exit.successors() {
                    if s < n && !dirty_in[s] {
                        dirty_in[s] = true;
                        changed = true;
                    }
                }
            }
        }
    }
    let mut out = HashSet::new();
    for b in 0..n {
        walk(b, dirty_in[b], Some(&mut out));
    }
    out
}
