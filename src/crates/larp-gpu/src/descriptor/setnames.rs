//! `LARP_VIEW_SHAPES` (on unless `0`): views of per-frame memory named for
//! their frame, not by a shape kept for the run.
//!
//! Ported from the public smoothness package of 2026-12-07 (GPL-3.0-or-later,
//! its `descriptor/setnames.rs`; there `VIEW_SHAPES=1`, proven in flight:
//! the decline gone, memory flat), without its `report`/`verify` modes and
//! with counters of its own.
//!
//! A placed buffer view's record names it by its address and the number of
//! its shape (`super::Views::shape`), and the shapes are kept for the run: a
//! drive makes a few hundred never-seen shapes a frame, nearly all of views of
//! per-frame memory (memory the title hands out anew every frame), and the
//! table of 2^22 shapes is full at about minute 8. Past that, views go to the
//! table of entries, which grows without bound: the worst frames and the
//! frame-to-frame jumps grew lap by lap there (worst 1 % 42.7 -> 74.2 ms,
//! process memory about +0.4 GB a minute).
//!
//! Here such a view, whose shape has no number and has not been seen in
//! [`frames_to_number`] distinct frames, is named instead by a slot of a ring
//! of views and that slot's epoch: its record is of the placed kind with the
//! reserved shape number [`FRAMED_SHAPE`], and the 40 bits of the address
//! hold the slot and the epoch. The slot holds the whole view. A slot is
//! taken again only when no write, read or making of its view has used it for
//! [`AGE`] frames (a view of per-frame memory is dead after its frame; its
//! record's carried slot, `super::stage::carry`, serves its binds meanwhile),
//! under a new epoch: a record of the old epoch names no view from then on,
//! never another, and two records with the same words always name the same
//! view (what the host keys its slots and kept views by). A shape seen again
//! in later frames is numbered as before ([`recurring`]). Views outside the
//! per-frame memory, textures and mip handles keep their shapes.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering::AcqRel, Ordering::Acquire, Ordering::Relaxed, Ordering::Release};

use super::View;

/// Whether views of per-frame memory are named by the ring.
pub(super) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = std::env::var("LARP_VIEW_SHAPES").map_or(true, |v| {
            let v = v.trim();
            !(v == "0" || v.eq_ignore_ascii_case("off"))
        });
        tracing::info!(
            on,
            "LARP_VIEW_SHAPES: placed buffer views of per-frame memory whose shape is new and of one frame are named by a \
             ring of views (a slot taken again after {AGE} idle frames) instead of a shape kept for the run"
        );
        on
    })
}

/// The shape number reserved for records named by the ring (never given to
/// a shape while the ring is on, `super::Views::shape`).
pub(super) const FRAMED_SHAPE: u32 = (super::SHAPES - 1) as u32;
const RING_BITS: u32 = 20;
/// Views the ring can hold (about 147 MB at most); it uses [`LIMIT`] of
/// them, from 262,144 (about 37 MB), doubled when no slot near the cursor
/// is idle long enough.
const RING: usize = 1 << RING_BITS;
static LIMIT: AtomicUsize = AtomicUsize::new(1 << 18);
const EPOCH_BITS: u32 = super::PLACED_ADDRESS_BITS - RING_BITS;
/// Frames a slot's view must be unused before the slot is taken again.
pub(super) const AGE: u64 = 300;
const PAGE: usize = 1 << 10;
/// A placed view as words: whether unordered, the resource description,
/// the view's description.
const WORDS: usize = 31;

struct Slot {
    /// The epoch times two, plus one while its view is written.
    seq: AtomicU64,
    /// The frame of the last use plus one.
    used: AtomicU64,
    words: [AtomicU32; WORDS],
}

static PAGES: [OnceLock<Box<[Slot]>>; RING / PAGE] = [const { OnceLock::new() }; RING / PAGE];
static CURSOR: AtomicU64 = AtomicU64::new(0);

/// Since the start: views named by the ring, shapes numbered because they
/// recur, times the ring grew, namings that found no idle slot (the view then
/// takes a shape number as before), binds of a record whose slot was taken
/// again (must be none: such a bind finds no view).
static COUNTS: [AtomicU64; 5] = [const { AtomicU64::new(0) }; 5];
const MADE: usize = 0;
const PROMOTED: usize = 1;
const GROWN: usize = 2;
const FULL: usize = 3;
const GONE: usize = 4;

fn page(n: usize) -> &'static [Slot] {
    PAGES[n].get_or_init(|| {
        (0..PAGE)
            .map(|_| Slot { seq: AtomicU64::new(0), used: AtomicU64::new(0), words: [const { AtomicU32::new(0) }; WORDS] })
            .collect()
    })
}

fn encode(view: &View) -> Option<[u32; WORDS]> {
    let View::Placed(unordered, resource, desc) = view else { return None };
    let mut w = [0u32; WORDS];
    w[0] = u32::from(*unordered);
    w[1..15].copy_from_slice(resource);
    w[15..].copy_from_slice(desc);
    Some(w)
}

fn decode(w: &[u32; WORDS]) -> View {
    let mut resource = [0u32; 14];
    let mut desc = [0u32; 16];
    resource.copy_from_slice(&w[1..15]);
    desc.copy_from_slice(&w[15..]);
    View::Placed(w[0] != 0, resource, desc)
}

fn now() -> u64 {
    crate::frame::current() + 1
}

/// A ring name for `view`: the 40 bits a record holds in the place of the
/// address. None if no slot near the cursor is idle long enough.
pub(super) fn name(view: &View) -> Option<u64> {
    let words = encode(view)?;
    let now = now();
    for tries in 0..192 {
        // (No idle slot in 64 looks: the ring grows, while it can.)
        if tries > 0 && tries % 64 == 0 {
            let limit = LIMIT.load(Relaxed);
            if limit >= RING {
                break;
            }
            if LIMIT.compare_exchange(limit, limit * 2, Relaxed, Relaxed).is_ok() {
                COUNTS[GROWN].fetch_add(1, Relaxed);
                tracing::info!(slots = limit * 2, "LARP_VIEW_SHAPES: the ring of per-frame views grew");
            }
        }
        let idx = CURSOR.fetch_add(1, Relaxed) as usize % LIMIT.load(Relaxed);
        let s = &page(idx / PAGE)[idx % PAGE];
        let seq = s.seq.load(Acquire);
        if seq & 1 != 0 {
            continue;
        }
        let used = s.used.load(Relaxed);
        if used != 0 && used + AGE > now {
            continue;
        }
        let epoch = match ((seq >> 1) + 1) & ((1 << EPOCH_BITS) - 1) {
            0 => 1,
            e => e,
        };
        if s.seq.compare_exchange(seq, epoch << 1 | 1, AcqRel, Relaxed).is_err() {
            continue;
        }
        for (a, w) in s.words.iter().zip(words) {
            a.store(w, Relaxed);
        }
        s.used.store(now, Relaxed);
        s.seq.store(epoch << 1, Release);
        COUNTS[MADE].fetch_add(1, Relaxed);
        return Some(epoch << RING_BITS | idx as u64);
    }
    if COUNTS[FULL].fetch_add(1, Relaxed) == 0 {
        tracing::warn!("LARP_VIEW_SHAPES: no idle slot in the ring for a per-frame view: it takes a shape number (counted)");
    }
    None
}

/// The view ring name `name` (40 bits) names; none if its slot was taken
/// again since. A use: the slot's view stays for [`AGE`] frames from now.
pub(super) fn view(name: u64) -> Option<View> {
    let idx = (name & (RING as u64 - 1)) as usize;
    let epoch = name >> RING_BITS;
    let s = PAGES[idx / PAGE].get()?.get(idx % PAGE)?;
    let seq = s.seq.load(Acquire);
    if seq != epoch << 1 {
        return None;
    }
    let w: [u32; WORDS] = std::array::from_fn(|k| s.words[k].load(Relaxed));
    std::sync::atomic::fence(Acquire);
    if s.seq.load(Relaxed) != seq {
        return None;
    }
    let now = now();
    if s.used.load(Relaxed) != now {
        s.used.store(now, Relaxed);
    }
    Some(decode(&w))
}

/// A shape numbered because it recurs ([`recurring`]).
pub(super) fn promoted() {
    COUNTS[PROMOTED].fetch_add(1, Relaxed);
}

/// A bind found no view for a record named by the ring: its slot was taken
/// again (must be none; said for the first few).
pub(super) fn gone() {
    let n = COUNTS[GONE].fetch_add(1, Relaxed) + 1;
    if n <= 4 || n.is_power_of_two() {
        tracing::warn!(
            binds = n,
            "LARP_VIEW_SHAPES: a bind of a record named by the ring whose slot was taken again (a null view; must be none)"
        );
    }
}

/// For a line now and then: views named by the ring, shapes numbered as
/// recurring, the ring's slots in use and its growths, namings with no idle
/// slot, binds that found their slot taken again.
pub(crate) fn line() -> String {
    let c: Vec<u64> = COUNTS.iter().map(|c| c.load(Relaxed)).collect();
    format!(
        "per-frame views named by the ring {}, recurring shapes numbered {}, ring slots {} (grew {}), namings with no \
         idle slot {}, binds of a slot taken again {}",
        c[MADE],
        c[PROMOTED],
        LIMIT.load(Relaxed),
        c[GROWN],
        c[FULL],
        c[GONE]
    )
}

/// Of each shape hash's place, the top 32 bits of the hash, the number of
/// distinct frames it was seen in (8 bits, saturating) and the low 24 bits
/// of the frame it was last seen in, for [`recurring`].
const SEEN_BITS: u32 = 20;
static SEEN: [AtomicU64; 1 << SEEN_BITS] = [const { AtomicU64::new(0) }; 1 << SEEN_BITS];

/// Distinct frames a shape of per-frame memory must be seen in before it is
/// numbered (`LARP_VIEW_SHAPES_FRAMES`, default 8, at least 2).
fn frames_to_number() -> u64 {
    static K: OnceLock<u64> = OnceLock::new();
    *K.get_or_init(|| {
        std::env::var("LARP_VIEW_SHAPES_FRAMES")
            .ok()
            .and_then(|v| v.trim().parse::<u64>().ok())
            .filter(|&k| k >= 2)
            .map_or(8, |k| k.min(255))
    })
}

/// Whether the shape whose hash is `h` has been seen in
/// [`frames_to_number`] distinct frames, this one included (and so is
/// numbered as before); notes it seen in this one. A collision of hashes
/// only numbers a shape, or names one more view by the ring.
pub(super) fn recurring(h: u64) -> bool {
    let place = &SEEN[(h >> 8) as usize & ((1 << SEEN_BITS) - 1)];
    let frame = crate::frame::current() & 0xFF_FFFF;
    let mine = h >> 32 << 32;
    let mut was = place.load(Relaxed);
    loop {
        let count = if was >> 32 << 32 != mine {
            1
        } else if was & 0xFF_FFFF == frame {
            (was >> 24) & 0xFF
        } else {
            (((was >> 24) & 0xFF) + 1).min(255)
        };
        match place.compare_exchange_weak(was, mine | count << 24 | frame, Relaxed, Relaxed) {
            Ok(_) => return count >= frames_to_number(),
            Err(now) => was = now,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A view goes into the ring and comes back the same; a slot taken again
    /// (its epoch moved) names no view under its old name.
    #[test]
    fn a_ring_name_gives_its_view_and_an_old_epoch_none() {
        let mut resource = [0u32; 14];
        resource[0] = 1;
        resource[3] = 0x1234;
        let mut desc = [0u32; 16];
        desc[10] = 0xABCD_0000;
        desc[11] = 0x12;
        let view = View::Placed(true, resource, desc);
        let name = name(&view).expect("a slot");
        assert_eq!(super::view(name), Some(view.clone()));
        let idx = (name & (RING as u64 - 1)) as usize;
        // Taken again under the next epoch: the old name names nothing.
        let s = &page(idx / PAGE)[idx % PAGE];
        let seq = s.seq.load(Acquire);
        s.seq.store(seq + 2, Release);
        assert_eq!(super::view(name), None);
        assert!(name >> RING_BITS != 0, "an epoch is never 0");
    }

    /// A shape is numbered once seen in enough distinct frames, not before.
    #[test]
    fn a_shape_seen_in_one_frame_only_is_not_recurring() {
        let h = 0xDEAD_BEEF_1234_5600;
        assert!(!recurring(h));
        assert!(!recurring(h), "the same frame again is not another frame");
    }
}
