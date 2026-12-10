//! The title's view slots go back to its pool only when no list in flight
//! can name them, and their host slots keep what they showed until then.
//!
//! The title gives a view slot back with `desc_view_pool_free`, a lock-free
//! push onto a list that is last in, first out, with no frame count and no
//! fence: the slot freed last is the next one handed out.
//! Two of its paths free a slot
//! while frames in flight still pick it by the index in their data (a
//! material's parameter change, the mip record's release): lists recorded
//! before the free, and for the mip record's release lists of the frame
//! being recorded at the free, recorded after it, carry the index (the same
//! section). On the console that shows nothing: at most one frame is in
//! flight, and a slot handed out again names nothing until its texture's
//! reads are complete, then complete memory. Here the slot's next view is of
//! a host texture whose bytes are copied in at the next submission, and a
//! list sent before reads the texture's piece of the heap as it was left.
//!
//! So the push waits: [`defer`] (from the detour of `desc_view_pool_free`,
//! on the title's thread) queues the slot, and it is pushed ([`send`], and
//! at each later free) when [`FRAMES`] frames have begun since and every
//! submission started by then has finished. The frames counted are the
//! title's submit thread's (`crate::frame::current`: the frame-begin items it
//! has processed), not its render thread's, and a frame's lists are all
//! submitted once the submit thread begins the next frame. While the render
//! thread records frame M, the last frame whose lists can name the slot is
//! M, and the count is M-2 at least: the render thread waits for the present
//! before the last, no more.
//! Once it has recorded M, that last frame is M+1, which the update thread
//! builds then and whose draw data may name the slot, and the count is M-1
//! at least. Either way the count rises by three before every such list is
//! submitted. Until the
//! push no view can be written in the slot: the pool does not have it. The
//! layer's own state is as before: the detour tells it at the title's call
//! that the slot is freed (`crate::descriptor` `view_slot_freeing`,
//! `view_slot_freed`), and its record reads as no view from then
//! ([`defer`] clears the word the push will overwrite with the list's link;
//! no title code reads a freed slot's record).
//!
//! The same wait keeps the host slot: a slot freed while it showed a texture
//! of `crate::texevents`' registry keeps showing it while the slot waits here
//! (`crate::texevents::freed_held`), for the lists above, which may run up to
//! the push. Just before the push [`send`] ends that hold, and the host slot
//! is made from its record, null (`crate::texevents::slot_returning`): after
//! the push the pool may give the slot to a view on any thread at once, and
//! that view's making must find the hold over. So no record is ever written
//! in a slot whose hold stands, and one clock, this module's, ends both.
//!
//! The pool has no count of its own and `desc_view_pool_alloc` returns 0
//! from an empty list, untested by its callers. More than [`LIMIT`] slots
//! waiting is taken as a fault of this module's: the oldest are pushed
//! early, their holds ended first all the same, counted and said once.
//!
//! What the push calls is the title's function as it was, which is a
//! compare-and-exchange loop on the pool's globals and may run on any
//! thread.

use std::collections::VecDeque;
use std::sync::Mutex;
use std::sync::atomic::{
    AtomicBool, AtomicU64, AtomicUsize,
    Ordering::{Acquire, Relaxed, Release},
};

/// Frames the submit thread must have begun since a free before its stamp
/// is taken (module comment).
const FRAMES: u64 = 3;

/// Slots waiting at most. The pool holds 327,680; a driven run frees up to
/// some 2,800 a frame.
const LIMIT: usize = 65_536;

struct Waiting {
    slot: u64,
    /// The frame of the free.
    frame: u64,
    /// The last submission started when [`FRAMES`] frames had begun since
    /// the free; 0 until then.
    stamp: u64,
}

/// The slots waiting, oldest first. A free is stamped once and the stamped
/// ones are always a run at the front: stamping goes along the queue and
/// stops at the first entry too young, so no entry behind an unstamped one
/// has a stamp.
struct Queue {
    entries: VecDeque<Waiting>,
    /// How many entries at the front have their stamp (`entries[..stamped]`
    /// all have `stamp != 0`, every one from `stamped` on has `stamp == 0`):
    /// where the next stamping starts, so a free or a submission does not
    /// walk the thousands stamped already.
    stamped: usize,
}

impl Queue {
    const fn new() -> Self {
        Self { entries: VecDeque::new(), stamped: 0 }
    }

    fn push(&mut self, slot: u64, frame: u64) {
        self.entries.push_back(Waiting { slot, frame, stamp: 0 });
    }

    /// Stamps the entries that `frame` makes old enough, from the first
    /// without a stamp on, and takes out those whose wait is over (or that
    /// are over [`LIMIT`]): their slots, how many of them went early for the
    /// limit, and the frames they waited in sum.
    fn take_ready(&mut self, frame: u64, started: u64, finished: u64) -> (Vec<u64>, u64, u64) {
        if self.entries.is_empty() {
            return (Vec::new(), 0, 0);
        }
        // Oldest first, so the frames and the stamps rise along the queue.
        let stamp = started.max(1);
        while let Some(w) = self.entries.get_mut(self.stamped) {
            if frame < w.frame.saturating_add(FRAMES) {
                break;
            }
            w.stamp = stamp;
            self.stamped += 1;
        }
        let mut ready = Vec::new();
        let mut early = 0u64;
        let mut waited_frames = 0u64;
        while let Some(w) = self.entries.front() {
            let over = self.entries.len() > LIMIT;
            if !over && (w.stamp == 0 || finished < w.stamp) {
                break;
            }
            let was_stamped = w.stamp != 0;
            early += u64::from(over && (!was_stamped || finished < w.stamp));
            waited_frames += frame.saturating_sub(w.frame);
            ready.push(w.slot);
            self.entries.pop_front();
            if was_stamped {
                self.stamped -= 1;
            }
        }
        (ready, early, waited_frames)
    }
}

static QUEUE: Mutex<Queue> = Mutex::new(Queue::new());
/// Whether [`QUEUE`] holds anything, written under its lock: [`send`] reads
/// it and leaves the lock alone while nothing waits.
static HAS_WAITING: AtomicBool = AtomicBool::new(false);

/// `desc_view_pool_free` as it was (`apps/larp` `hooks`), as an address;
/// 0 until the detour is placed.
static PUSH: AtomicUsize = AtomicUsize::new(0);

const DEFERRED: usize = 0;
const PUSHED: usize = 1;
const EARLY: usize = 2;
const WAITED_FRAMES: usize = 3;
/// Host slots made null while their slot waits here: of texture and other
/// views (must be 0: `crate::texevents::freed_held` keeps a registry
/// texture's), of buffer views (the draws' pass over the buffer views picked
/// by index, `crate::draw`, looks at a freed one again and makes it null).
#[cfg_attr(not(feature = "diagnostics"), allow(dead_code))]
const NULLED_WAITING: usize = 4;
const COUNTS: usize = 6;
static FRAME: [AtomicU64; COUNTS] = [const { AtomicU64::new(0) }; COUNTS];
static MOST: AtomicU64 = AtomicU64::new(0);
static EARLY_SAID: AtomicU64 = AtomicU64::new(0);
/// Diagnostics: the slots in [`QUEUE`], by their record's address, for
/// [`nulled`].
#[cfg(feature = "diagnostics")]
static WAITING: Mutex<Option<std::collections::HashSet<u64>>> = Mutex::new(None);

/// Diagnostics: whether the slot at `slot` (its record's address) waits
/// here for its push.
#[cfg(feature = "diagnostics")]
pub(crate) fn waits(slot: u64) -> bool {
    WAITING.lock().unwrap_or_else(|e| e.into_inner()).as_ref().is_some_and(|w| w.contains(&slot))
}

/// The detour is placed: `push` is `desc_view_pool_free` as it was.
pub fn placed(push: usize) {
    PUSH.store(push, Relaxed);
}

/// The title freed the view slot at `slot` (its record's address), and the
/// layer has been told: the record reads as no view from here on, and the
/// slot goes back to the title's pool when no list in flight can name it
/// (module comment). The slots that can go back now do.
pub fn defer(slot: u64) {
    // A write of the record, counted as the layer's writes are
    // (`crate::descriptor::writing`).
    {
        let _writing = crate::descriptor::writing(slot);
        // SAFETY: the slot's record, which the title gave up with this call
        // and which no thread writes until the pool hands the slot out
        // again; the push writes this word.
        unsafe { (slot as *mut u32).write_unaligned(0) };
    }
    FRAME[DEFERRED].fetch_add(1, Relaxed);
    #[cfg(feature = "diagnostics")]
    WAITING.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(Default::default).insert(slot);
    let push = PUSH.load(Relaxed);
    let (ready, early, waited_frames) = {
        let mut q = QUEUE.lock().unwrap_or_else(|e| e.into_inner());
        let frame = crate::frame::current();
        q.push(slot, frame);
        MOST.fetch_max(q.entries.len() as u64, Relaxed);
        let out = if push != 0 {
            let (started, finished) = (crate::host::started(), crate::host::finished());
            q.take_ready(frame, started, finished)
        } else {
            (Vec::new(), 0, 0)
        };
        HAS_WAITING.store(!q.entries.is_empty(), Release);
        out
    };
    if push != 0 {
        finish_send(push, ready, early, waited_frames);
    }
}

/// Pushes the slots whose wait is over (module comment), each after the
/// layer's hold on its host slot is ended; from [`defer`] and once a
/// submission (`Host::submit`). The holds are ended outside the queue's
/// lock: ending one takes the registry's lock and makes the host slot.
pub(crate) fn send() {
    let push = PUSH.load(Relaxed);
    if push == 0 || !HAS_WAITING.load(Acquire) {
        return;
    }
    let (ready, early, waited_frames) = {
        let mut q = QUEUE.lock().unwrap_or_else(|e| e.into_inner());
        if q.entries.is_empty() {
            HAS_WAITING.store(false, Release);
            return;
        }
        let frame = crate::frame::current();
        let (started, finished) = (crate::host::started(), crate::host::finished());
        let out = q.take_ready(frame, started, finished);
        if q.entries.is_empty() {
            HAS_WAITING.store(false, Release);
        }
        out
    };
    finish_send(push, ready, early, waited_frames);
}

/// The second half of [`defer`] and [`send`], outside the queue's lock: the
/// counts, then the slots taken out go back to the title's pool, each after
/// the layer's hold on its host slot is ended.
fn finish_send(push: usize, ready: Vec<u64>, early: u64, waited_frames: u64) {
    if waited_frames > 0 {
        FRAME[WAITED_FRAMES].fetch_add(waited_frames, Relaxed);
    }
    if early > 0 {
        FRAME[EARLY].fetch_add(early, Relaxed);
        if EARLY_SAID.swap(1, Relaxed) == 0 {
            tracing::warn!(
                "freed view slots: more than {LIMIT} wait to go back to the title's pool; the oldest go back before \
                 their lists have finished (said once; counted in the periodic line)"
            );
        }
    }
    if ready.is_empty() {
        return;
    }
    FRAME[PUSHED].fetch_add(ready.len() as u64, Relaxed);
    // SAFETY: `desc_view_pool_free(slot)` as it was, for a slot the title
    // freed and nothing has taken since; a compare-and-exchange loop on the
    // pool's list, on any thread.
    let push: extern "system" fn(u64) -> u64 = unsafe { std::mem::transmute(push) };
    for slot in ready {
        #[cfg(feature = "diagnostics")]
        if let Some(w) = WAITING.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
            w.remove(&slot);
        }
        // Before the push: once the pool has the slot, a view written there
        // on another thread is made at once and must find no hold.
        crate::texevents::slot_returning(slot);
        crate::descriptor::view_slot_returning(slot);
        push(slot);
    }
}

/// Diagnostics: the host slot of the title slot at `handle` was made null;
/// `buffer`: it held a buffer view. Counted if the slot waits here; of
/// texture and other views, counted by `what` it showed (the texture's
/// description) for the periodic line, and the first [`SAID`] since the
/// start or the title's last frame reset ([`frame_reset`]) said with `how`
/// (who made it null). What it showed, if it was so counted.
#[cfg_attr(not(feature = "diagnostics"), allow(unused_variables))]
pub(crate) fn nulled(handle: u64, buffer: bool, what: impl FnOnce() -> String, how: impl FnOnce() -> String) -> Option<String> {
    #[cfg(feature = "diagnostics")]
    if PUSH.load(Relaxed) != 0
        && WAITING.lock().unwrap_or_else(|e| e.into_inner()).as_ref().is_some_and(|w| w.contains(&handle))
    {
        FRAME[NULLED_WAITING + usize::from(buffer)].fetch_add(1, Relaxed);
        if !buffer {
            let what = what();
            if NULLED_SAID.fetch_add(1, Relaxed) < SAID {
                tracing::trace!(
                    "freed view slots: the host slot of {handle:#x} made null while the slot is held back: it showed \
                     {what}; {} (frame {})",
                    how(),
                    crate::frame::current()
                );
            }
            *NULLED_BY.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(Default::default).entry(what.clone()).or_insert(0) += 1;
            return Some(what);
        }
    }
    None
}

/// The title's frame reset begins (`crate::dlss::resetting`): diagnostics
/// builds say the next [`SAID`] nulls of [`nulled`] again, those of what the
/// reset releases.
pub(crate) fn frame_reset() {
    #[cfg(feature = "diagnostics")]
    {
        NULLED_SAID.store(0, Relaxed);
        tracing::debug!("freed view slots: the title's frame reset begins (frame {})", crate::frame::current());
    }
}

/// The nulls [`nulled`] says at most, from the start and from each frame
/// reset.
#[cfg(feature = "diagnostics")]
const SAID: u64 = 200;
#[cfg(feature = "diagnostics")]
static NULLED_SAID: AtomicU64 = AtomicU64::new(0);
/// Since the last line: the nulls [`nulled`] counted of texture and other
/// views, by what the slot showed.
#[cfg(feature = "diagnostics")]
static NULLED_BY: Mutex<Option<std::collections::HashMap<String, u64>>> = Mutex::new(None);

/// The periodic line (diagnostics builds): per frame, the frees held back
/// and the slots pushed, how long they waited, those pushed early for the
/// limit (must be 0), and the host slots made null while they waited
/// ([`nulled`]), then those of texture and other views by what they showed.
pub(crate) fn line(frames: f64) {
    #[cfg(feature = "diagnostics")]
    {
        let c: [f64; COUNTS] = std::array::from_fn(|i| FRAME[i].swap(0, Relaxed) as f64);
        let waiting = QUEUE.lock().unwrap_or_else(|e| e.into_inner()).entries.len();
        if c[DEFERRED] > 0.0 || waiting > 0 {
            tracing::debug!(
                "freed view slots per frame: {:.1} held back from the title's pool, {:.1} given back (after {:.1} frames \
                 on average), {:.2} given back early for the limit of {LIMIT} waiting (expected 0); host slots made \
                 null while their slot was held back: of texture and other views {:.2} (expected 0), of buffer views \
                 {:.2}; now {waiting} wait, the most since the start {}",
                c[DEFERRED] / frames,
                c[PUSHED] / frames,
                if c[PUSHED] > 0.0 { c[WAITED_FRAMES] / c[PUSHED] } else { 0.0 },
                c[EARLY] / frames,
                c[NULLED_WAITING] / frames,
                c[NULLED_WAITING + 1] / frames,
                MOST.load(Relaxed),
            );
        }
        let by = NULLED_BY.lock().unwrap_or_else(|e| e.into_inner()).take().unwrap_or_default();
        if !by.is_empty() {
            let mut by: Vec<(String, u64)> = by.into_iter().collect();
            by.sort_unstable_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
            let kinds = by.len();
            let most: Vec<String> = by.iter().take(16).map(|(what, n)| format!("{n} of {what}")).collect();
            tracing::debug!(
                "freed view slots: host slots of texture and other views made null while held back since the last \
                 line, by what they showed ({kinds} kinds, the 16 most): {}",
                most.join("; ")
            );
        }
    }
    #[cfg(not(feature = "diagnostics"))]
    let _ = frames;
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The queue as it was before the cursor: every call walks the stamped
    /// entries again.
    fn full_scan(q: &mut VecDeque<Waiting>, frame: u64, started: u64, finished: u64) -> (Vec<u64>, u64, u64) {
        if q.is_empty() {
            return (Vec::new(), 0, 0);
        }
        for w in q.iter_mut() {
            if w.stamp != 0 {
                continue;
            }
            if frame < w.frame + FRAMES {
                break;
            }
            w.stamp = started.max(1);
        }
        let mut ready = Vec::new();
        let mut early = 0u64;
        let mut waited_frames = 0u64;
        while let Some(w) = q.front() {
            let over = q.len() > LIMIT;
            if !over && (w.stamp == 0 || finished < w.stamp) {
                break;
            }
            early += u64::from(over && (w.stamp == 0 || finished < w.stamp));
            waited_frames += frame.saturating_sub(w.frame);
            ready.push(w.slot);
            q.pop_front();
        }
        (ready, early, waited_frames)
    }

    fn same(q: &Queue, r: &VecDeque<Waiting>) {
        assert_eq!(q.entries.len(), r.len());
        assert!(q.stamped <= q.entries.len());
        for (i, (a, b)) in q.entries.iter().zip(r.iter()).enumerate() {
            assert_eq!((a.slot, a.frame, a.stamp), (b.slot, b.frame, b.stamp));
            if i < q.stamped {
                assert_ne!(a.stamp, 0, "entry {i} is before the cursor and must have its stamp");
            } else {
                assert_eq!(a.stamp, 0, "entry {i} is at or behind the cursor and must have no stamp");
            }
        }
    }

    #[test]
    fn stamp_cursor_matches_full_scan_and_limit_eviction() {
        let mut fast = Queue::new();
        let mut reference: VecDeque<Waiting> = VecDeque::new();
        let mut slot = 0x1000u64;
        let mut frame = 1u64;
        let mut started = 1u64;
        let mut finished = 0u64;

        // Frames going by with submissions starting and finishing between
        // the frees.
        for step in 0..400u64 {
            if step % 20 == 0 {
                frame += 1;
            }
            if step % 7 == 0 {
                started += 1;
            }
            if step % 11 == 0 && finished < started {
                finished += 1;
            }
            for _ in 0..5 {
                slot += 0x20;
                fast.push(slot, frame);
                reference.push_back(Waiting { slot, frame, stamp: 0 });
                let got = fast.take_ready(frame, started, finished);
                let expected = full_scan(&mut reference, frame, started, finished);
                assert_eq!(got, expected);
                same(&fast, &reference);
            }
        }

        // Everything goes back.
        frame += FRAMES + 1;
        started += 1;
        finished = started;
        let got = fast.take_ready(frame, started, finished);
        let expected = full_scan(&mut reference, frame, started, finished);
        assert_eq!(got, expected);
        assert!(fast.entries.is_empty());
        assert_eq!(fast.stamped, 0);

        // Over the limit with no entry stamped: the early ones leave and the
        // cursor stays at 0.
        for _ in 0..=LIMIT + 10 {
            slot += 0x20;
            fast.push(slot, frame);
            reference.push_back(Waiting { slot, frame, stamp: 0 });
        }
        let got = fast.take_ready(frame, started, finished);
        let expected = full_scan(&mut reference, frame, started, finished);
        assert_eq!(got, expected);
        assert_eq!(got.1, 11);
        assert_eq!(fast.stamped, 0);
        same(&fast, &reference);

        // Over the limit with stamped entries whose lists have not finished
        // in front of unstamped ones.
        frame += FRAMES;
        started += 10;
        let got = fast.take_ready(frame, started, finished);
        let expected = full_scan(&mut reference, frame, started, finished);
        assert_eq!(got, expected);
        assert_eq!(fast.stamped, LIMIT);
        for _ in 0..5 {
            slot += 0x20;
            fast.push(slot, frame);
            reference.push_back(Waiting { slot, frame, stamp: 0 });
        }
        let got = fast.take_ready(frame, started, finished);
        let expected = full_scan(&mut reference, frame, started, finished);
        assert_eq!(got, expected);
        assert_eq!(got.1, 5);
        assert_eq!(fast.stamped, LIMIT - 5);
        same(&fast, &reference);
    }

    /// Frees pushed with frames that do not rise along the queue (two
    /// threads read the frame count and take the lock in the other order):
    /// the stamped entries are a run at the front all the same.
    #[test]
    fn stamp_cursor_matches_full_scan_with_frames_out_of_order() {
        let mut fast = Queue::new();
        let mut reference: VecDeque<Waiting> = VecDeque::new();
        let mut seed = 0x9E37_79B9_7F4A_7C15u64;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let (mut frame, mut started, mut finished) = (10u64, 1u64, 0u64);
        for step in 0..20_000u64 {
            match next() % 8 {
                0 => frame += 1,
                1 => started += 1,
                2 if finished < started => finished += 1,
                _ => {}
            }
            if next() % 3 != 0 {
                let slot = 0x1000 + step * 0x20;
                // At the frame count or one behind it.
                let at = frame - next() % 2;
                fast.push(slot, at);
                reference.push_back(Waiting { slot, frame: at, stamp: 0 });
            }
            let got = fast.take_ready(frame, started, finished);
            let expected = full_scan(&mut reference, frame, started, finished);
            assert_eq!(got, expected, "step {step}");
            same(&fast, &reference);
        }
    }

    #[test]
    #[ignore = "benchmark"]
    fn benchmark_stamp_cursor_against_full_scan() {
        use std::time::Instant;

        // Some 2,800 frees a frame over four frames; the first frame's are
        // stamped and wait for their submission to finish.
        let mut fast = Queue::new();
        let mut old: VecDeque<Waiting> = VecDeque::new();
        for f in 1..=4u64 {
            for i in 0..2_800u64 {
                let s = (f << 20) + i * 32;
                fast.push(s, f);
                old.push_back(Waiting { slot: s, frame: f, stamp: 0 });
            }
        }
        let _ = fast.take_ready(4, 10, 9);
        let _ = full_scan(&mut old, 4, 10, 9);

        let frees = 2_800u64;
        let t0 = Instant::now();
        for i in 0..frees {
            let s = (5u64 << 20) + i * 32;
            old.push_back(Waiting { slot: s, frame: 4, stamp: 0 });
            let (ready, _, _) = full_scan(&mut old, 4, 10, 9);
            std::hint::black_box(ready);
        }
        let old_time = t0.elapsed();

        let t1 = Instant::now();
        for i in 0..frees {
            let s = (5u64 << 20) + i * 32;
            fast.push(s, 4);
            let (ready, _, _) = fast.take_ready(4, 10, 9);
            std::hint::black_box(ready);
        }
        let new_time = t1.elapsed();

        eprintln!(
            "{frees} frees in one frame behind 2,800 stamped and 8,400 waiting: full scan {:.3} ms, cursor {:.3} ms, {:.1}x",
            old_time.as_secs_f64() * 1e3,
            new_time.as_secs_f64() * 1e3,
            old_time.as_secs_f64() / new_time.as_secs_f64(),
        );
    }
}
