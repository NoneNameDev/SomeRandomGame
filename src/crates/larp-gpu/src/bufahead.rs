//! `LARP_BUFFER_AHEAD` (on by default; `0` or `off` turns it off, and then
//! each hook is one cached load and the code runs as before).
//!
//! A buffer's host copy is made at its first fetch (`crate::shadow::find` /
//! `found`), which on a recording thread can be inside a draw's making: the
//! copy's creation is a kernel call of 1-20 ms off the processor. The title
//! writes the buffer view's record before it draws with it (5 ms or more
//! ahead for nearly all of them), and that write's making leaves buffer
//! views for later (`descriptor::host` `make_from`). Here each such write's
//! buffer range is noted (the first time it is seen, again after
//! [`REHAND_MS`]) and handed to one worker thread (`larp-bufahead`, below
//! normal priority) that calls `crate::shadow::find` for it, so the copy is
//! made and stored exactly as a draw's fetch would make it; the draw then
//! finds it.
//!
//! Bounds: per frame at most `LARP_BUFFER_AHEAD_FRAME_MB` (default 32) and
//! `LARP_BUFFER_AHEAD_FRAME_N` (default 32) copies made; while copies made
//! ahead and not yet drawn exceed `LARP_BUFFER_AHEAD_IDLE_MB` (default
//! 128), nothing more is made (they age out of the account after
//! [`AGE_FRAMES`] frames as "never drawn"; the copies themselves are let go
//! by the copy table's own rules, as any copy). A draw-time fetch of 1 ms
//! or more counts as covered when its range was written
//! `LARP_BUFFER_AHEAD_LEAD_MS` (default 5) or more before.
//!
//! Must be zero: the draw found another copy than the one made ahead for
//! its range while that one is alive (the table would hold two).

use std::cell::Cell;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Condvar, Mutex, OnceLock, Weak};
use std::time::{Duration, Instant};

use crate::shadow::Shadow;

/// `LARP_BUFFER_AHEAD` (read once, said once).
#[inline]
pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = !std::env::var("LARP_BUFFER_AHEAD").is_ok_and(|v| matches!(v.trim(), "0" | "off"));
        if on {
            tracing::info!(
                "LARP_BUFFER_AHEAD: on (LARP_BUFFER_AHEAD=0 turns it off): the host copies of buffers whose views the \
                 title writes are made by a worker ahead of the draw (per frame at most {} MB / {} copies; none while {} \
                 MB made ahead are not drawn yet; a draw fetch of 1 ms+ counts as covered with a lead of {} ms)",
                frame_mb(),
                frame_n(),
                idle_mb(),
                lead_ms()
            );
        } else {
            tracing::info!("LARP_BUFFER_AHEAD: off (LARP_BUFFER_AHEAD=0): host copies are made at the draw's fetch");
        }
        on
    })
}

fn env_u64(var: &str, default: u64) -> u64 {
    std::env::var(var)
        .ok()
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(default)
}
fn lead_ms() -> u64 {
    static V: OnceLock<u64> = OnceLock::new();
    *V.get_or_init(|| env_u64("LARP_BUFFER_AHEAD_LEAD_MS", 5))
}
fn frame_mb() -> u64 {
    static V: OnceLock<u64> = OnceLock::new();
    *V.get_or_init(|| env_u64("LARP_BUFFER_AHEAD_FRAME_MB", 32))
}
fn frame_n() -> u64 {
    static V: OnceLock<u64> = OnceLock::new();
    *V.get_or_init(|| env_u64("LARP_BUFFER_AHEAD_FRAME_N", 32))
}
fn idle_mb() -> u64 {
    static V: OnceLock<u64> = OnceLock::new();
    *V.get_or_init(|| env_u64("LARP_BUFFER_AHEAD_IDLE_MB", 128))
}

/// A range seen again after this long is handed over again (its copy may
/// have been let go, or the memory given to another buffer).
const REHAND_MS: u64 = 2_000;
/// Ranges noted at most (the note is cleared when over: counted).
const MOST_NOTED: usize = 32_768;
/// Hand-overs queued at most (more are dropped: counted).
const MOST_QUEUED: usize = 4_096;
/// A copy made ahead and not drawn this many frames is counted never drawn.
const AGE_FRAMES: u64 = 300;

// ---------------------------------------------------------------- counters

#[derive(Clone, Copy)]
enum C {
    Handed,
    HandedBytes,
    QueueDrops,
    NotedCleared,
    Made,
    MadeBytes,
    MadeNs,
    FoundMade,
    NoCopy,
    SkipFrame,
    SkipIdle,
    Used,
    NeverAged,
    NeverLetGo,
    SlowFetch,
    SlowFetchNs,
    Covered,
    SlowNotFinished,
    SlowSkipped,
    SlowOtherRange,
    SlowOtherCopy,
    SlowNotHanded,
    /// Must be zero.
    OtherCopyAlive,
}
const N: usize = C::OtherCopyAlive as usize + 1;
/// Since the start.
static RUN: [AtomicU64; N] = [const { AtomicU64::new(0) }; N];
static MADE_LONGEST: AtomicU64 = AtomicU64::new(0);

#[inline]
fn add(c: C, n: u64) {
    RUN[c as usize].fetch_add(n, Relaxed);
}

// ---------------------------------------------------------------- the notes

/// What became of a noted range.
#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Queued,
    Making,
    /// Made by the worker (the copy's address), or found made.
    Made(usize),
    Found(usize),
    NoCopy,
    Skipped,
}

struct Note {
    end: u64,
    first: Instant,
    state: State,
}

static NOTED: Mutex<BTreeMap<u64, Note>> = Mutex::new(BTreeMap::new());

/// A copy made ahead, until drawn or aged.
struct Ahead {
    copy: Weak<Shadow>,
    bytes: u64,
    frame: u64,
}
static AHEAD: Mutex<Option<HashMap<usize, Ahead>>> = Mutex::new(None);
/// Bytes of copies made ahead and not drawn yet (alive or not, until aged).
static IDLE_BYTES: AtomicU64 = AtomicU64::new(0);

static QUEUE: Mutex<VecDeque<(u64, u64)>> = Mutex::new(VecDeque::new());
static WAKE: Condvar = Condvar::new();

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

thread_local! {
    /// Inside a draw's making (`descriptor::host` `make_from`, `By::Draw`).
    static DRAWING: Cell<bool> = const { Cell::new(false) };
    /// Copies this thread's fetches created (`crate::shadow` `lookup`,
    /// `loose`): whether the worker's fetch made its copy.
    static CREATED: Cell<u64> = const { Cell::new(0) };
}

/// `crate::shadow`: the calling thread's fetch created a copy (switch on).
#[inline]
pub(crate) fn created() {
    if on() {
        CREATED.set(CREATED.get() + 1);
    }
}

/// A draw's making, until dropped (`None` off).
pub(crate) struct Drawing;

#[inline]
pub(crate) fn drawing() -> Option<Drawing> {
    if !on() {
        return None;
    }
    DRAWING.set(true);
    Some(Drawing)
}

impl Drop for Drawing {
    fn drop(&mut self) {
        DRAWING.set(false);
    }
}

/// The title wrote a buffer view's record for `[address, address + len)`,
/// left for later by its making (call with the switch on; cheap when seen).
pub(crate) fn written(address: u64, len: u64) {
    if address == 0 || len == 0 {
        return;
    }
    let Some(end) = address.checked_add(len) else {
        return;
    };
    let now = Instant::now();
    {
        let mut noted = lock(&NOTED);
        if let Some(n) = noted.get(&address)
            && n.end == end
            && now.saturating_duration_since(n.first).as_millis() < u128::from(REHAND_MS)
        {
            return;
        }
        if noted.len() >= MOST_NOTED {
            noted.clear();
            add(C::NotedCleared, 1);
        }
        noted.insert(
            address,
            Note {
                end,
                first: now,
                state: State::Queued,
            },
        );
    }
    add(C::Handed, 1);
    add(C::HandedBytes, len);
    start_worker();
    let mut q = lock(&QUEUE);
    if q.len() >= MOST_QUEUED {
        add(C::QueueDrops, 1);
        return;
    }
    q.push_back((address, len));
    drop(q);
    WAKE.notify_one();
}

fn set_state(address: u64, state: State) {
    if let Some(n) = lock(&NOTED).get_mut(&address) {
        n.state = state;
    }
}

// ---------------------------------------------------------------- the worker

fn start_worker() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let spawned = std::thread::Builder::new().name("larp-bufahead".into()).spawn(worker);
        if let Err(e) = spawned {
            tracing::warn!(error = %e, "LARP_BUFFER_AHEAD: the worker was not started (nothing is made ahead)");
        }
    });
}

fn worker() {
    // Under the recording threads.
    // SAFETY: a plain call on our own thread.
    unsafe {
        use windows::Win32::System::Threading::{
            GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL,
        };
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
    }
    crate::copyslab::mark_ahead_worker();
    let mut frame = 0u64;
    let (mut frame_bytes, mut frame_count) = (0u64, 0u64);
    loop {
        let (address, len) = {
            let mut q = lock(&QUEUE);
            loop {
                if let Some(item) = q.pop_front() {
                    break item;
                }
                q = WAKE
                    .wait_timeout(q, Duration::from_millis(500))
                    .map(|r| r.0)
                    .unwrap_or_else(|e| e.into_inner().0);
            }
        };
        let now_frame = crate::frame::current();
        if now_frame != frame {
            (frame, frame_bytes, frame_count) = (now_frame, 0, 0);
        }
        age(now_frame);
        if frame_bytes + len > frame_mb() << 20 || frame_count >= frame_n() {
            add(C::SkipFrame, 1);
            set_state(address, State::Skipped);
            continue;
        }
        if IDLE_BYTES.load(Relaxed) > idle_mb() << 20 {
            add(C::SkipIdle, 1);
            set_state(address, State::Skipped);
            continue;
        }
        set_state(address, State::Making);
        let began = Instant::now();
        let before = CREATED.get();
        let copy = crate::shadow::find(address, len);
        let made = CREATED.get() != before;
        let ns = began.elapsed().as_nanos() as u64;
        let Some(copy) = copy else {
            add(C::NoCopy, 1);
            set_state(address, State::NoCopy);
            continue;
        };
        let id = Arc::as_ptr(&copy) as usize;
        if made {
            add(C::Made, 1);
            add(C::MadeBytes, len);
            add(C::MadeNs, ns);
            MADE_LONGEST.fetch_max(ns, Relaxed);
            frame_bytes += len;
            frame_count += 1;
            IDLE_BYTES.fetch_add(len, Relaxed);
            lock(&AHEAD).get_or_insert_with(HashMap::new).insert(
                id,
                Ahead {
                    copy: Arc::downgrade(&copy),
                    bytes: len,
                    frame: now_frame,
                },
            );
            set_state(address, State::Made(id));
        } else {
            add(C::FoundMade, 1);
            set_state(address, State::Found(id));
        }
        // (The copy is let go here: the table holds it, as a draw's fetch
        // leaves it.)
    }
}

/// Takes `bytes` off [`IDLE_BYTES`] (never below zero).
fn idle_less(bytes: u64) {
    let _ = IDLE_BYTES.fetch_update(Relaxed, Relaxed, |b| Some(b.saturating_sub(bytes)));
}

/// Copies made ahead and not drawn for [`AGE_FRAMES`], or let go: out of the
/// account, counted never drawn.
fn age(frame: u64) {
    let mut g = lock(&AHEAD);
    let Some(map) = g.as_mut() else { return };
    map.retain(|_, a| {
        let gone = a.copy.strong_count() == 0;
        let old = frame.saturating_sub(a.frame) > AGE_FRAMES;
        if gone || old {
            add(if gone { C::NeverLetGo } else { C::NeverAged }, 1);
            idle_less(a.bytes);
            return false;
        }
        true
    });
}

// ---------------------------------------------------------------- draw-time fetches

/// A fetch of a buffer's copy begins (`Some` only inside a draw's making,
/// switch on).
#[inline]
pub(crate) fn fetch_begin() -> Option<Instant> {
    (on() && DRAWING.get()).then(Instant::now)
}

/// The draw-time fetch begun at `began` of `[address, address + len)` found
/// the copy `copy` (its address; 0 none).
pub(crate) fn fetch_end(began: Option<Instant>, address: u64, len: u64, copy: usize) {
    let Some(began) = began else { return };
    let ns = began.elapsed().as_nanos() as u64;
    if copy != 0
        && let Some(a) = lock(&AHEAD).as_mut().and_then(|m| m.remove(&copy))
    {
        add(C::Used, 1);
        idle_less(a.bytes);
    }
    if ns < 1_000_000 {
        return;
    }
    add(C::SlowFetch, 1);
    add(C::SlowFetchNs, ns);
    let noted = lock(&NOTED)
        .range(..=address)
        .next_back()
        .filter(|(_, n)| n.end > address)
        .map(|(&start, n)| (start, n.end, n.first, n.state));
    let Some((start, end, first, state)) = noted else {
        add(C::SlowNotHanded, 1);
        return;
    };
    if began.saturating_duration_since(first).as_millis() >= u128::from(lead_ms()) {
        add(C::Covered, 1);
    }
    if (start, end) != (address, address.saturating_add(len)) {
        add(C::SlowOtherRange, 1);
        return;
    }
    match state {
        State::Queued | State::Making => add(C::SlowNotFinished, 1),
        State::Skipped => add(C::SlowSkipped, 1),
        State::Made(id) | State::Found(id) if id != copy => {
            add(C::SlowOtherCopy, 1);
            // The one made ahead still alive: the table holds two (must be zero).
            let alive = lock(&AHEAD)
                .as_ref()
                .and_then(|m| m.get(&id))
                .is_some_and(|a| a.copy.strong_count() > 0);
            if alive {
                add(C::OtherCopyAlive, 1);
                if RUN[C::OtherCopyAlive as usize].load(Relaxed) == 1 {
                    tracing::error!(
                        "LARP_BUFFER_AHEAD: a draw found another copy than the one made ahead for its range while that one \
                         is alive (must be zero; said once)"
                    );
                }
            }
        }
        // (Made ahead and the draw still slow: the fetch's other parts.)
        _ => {}
    }
}

// ---------------------------------------------------------------- the line

/// For the memory line now and then (`crate::hostmem`): counts since the start.
pub(crate) fn line() -> String {
    if !on() {
        return "buffer ahead: off (LARP_BUFFER_AHEAD=0)".to_owned();
    }
    let g = |x: C| RUN[x as usize].load(Relaxed);
    let ms = |ns: u64| ns as f64 / 1e6;
    let mb = |b: u64| b as f64 / 1048576.0;
    let (idle_n, idle_b) = lock(&AHEAD).as_ref().map_or((0, 0), |m| {
        (m.len(), m.values().map(|a| a.bytes).sum::<u64>())
    });
    format!(
        "buffer ahead: view writes handed over {} ({:.1} MB), queue drops {}, notes cleared {}; made ahead {} ({:.1} MB, \
         {:.1} ms, longest {:.3} ms), found made already {}, no copy {}, skipped for the frame cap {} / the idle cap {}; \
         made ahead and drawn {}, never drawn: aged {} / let go {}; not drawn yet {idle_n} ({:.1} MB); draw fetches of 1 \
         ms+ {} ({:.1} ms), covered (lead >= {} ms) {}, despite a hand-over: not finished {}, skipped {}, another range \
         {}, another copy {}; not handed {}; MUST BE ZERO: another copy with the ahead one alive {}",
        g(C::Handed),
        mb(g(C::HandedBytes)),
        g(C::QueueDrops),
        g(C::NotedCleared),
        g(C::Made),
        mb(g(C::MadeBytes)),
        ms(g(C::MadeNs)),
        ms(MADE_LONGEST.load(Relaxed)),
        g(C::FoundMade),
        g(C::NoCopy),
        g(C::SkipFrame),
        g(C::SkipIdle),
        g(C::Used),
        g(C::NeverAged),
        g(C::NeverLetGo),
        mb(idle_b),
        g(C::SlowFetch),
        ms(g(C::SlowFetchNs)),
        lead_ms(),
        g(C::Covered),
        g(C::SlowNotFinished),
        g(C::SlowSkipped),
        g(C::SlowOtherRange),
        g(C::SlowOtherCopy),
        g(C::SlowNotHanded),
        g(C::OtherCopyAlive),
    )
}
