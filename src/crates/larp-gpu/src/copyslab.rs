//! Host copies of small title buffers cut from standing heaps
//! (`LARP_COPY_SLABS`), and one maker per new copy (`LARP_ONE_MAKER`). Both
//! on by default; `0` (or `off`) turns either off, and then each hook is one
//! cached load and the code runs as before.
//!
//! Why: the long frames (100-420 ms) were a recording thread blocked off
//! the processor while it made, at first use, the committed host copy of a
//! small title buffer (`crate::shadow` `mirrored` -> `Host::shared_buffer`,
//! and the card kinds `Shadow::uploaded_copy` / `Shadow::owned_copy` ->
//! `Host::uav_buffer`): a kernel call of 1-20 ms, in bursts.
//!
//! # Slabs
//!
//! Placed buffers in standing heaps, not sub-ranges of large buffers: a
//! copy's `buffer` is bound and viewed at offset 0 everywhere (vertex and
//! index views, root views by GPU address, buffer views whose
//! `FirstElement` counts elements from the copy's start), so a sub-range
//! would need its base added at each of those places, and a base that is
//! not a multiple of every stride cannot be expressed at all. A placed
//! buffer is its own resource of exactly today's width (the copy's size on
//! 64 KiB), at a 64 KiB-aligned place of a heap, so nothing outside the
//! copy's making changes. Buffers need no aliasing barrier or
//! initialisation between submissions.
//!
//! - Size classes: whole 64 KiB steps, 64 KiB to 960 KiB (15 classes). A
//!   copy of 1 MiB or more stays as today.
//! - PC pieces (`mirrored`): heaps of about 4 MiB a class (at least 4
//!   pieces), custom heap, write-back CPU pages in the PC's memory (as
//!   `Host::shared_buffer`'s), mapped once for the run; made by the worker
//!   thread `larp-copy-slabs`, one a class at start, more when a class's
//!   stock falls under a quarter of a heap, up to `LARP_COPY_SLABS_MB`
//!   (default 256, 16-4096) in all. A piece given back is zeroed by the
//!   worker before it is free again (a committed buffer starts zeroed); if a
//!   class has no zeroed piece, the asking thread zeroes a returned one (a
//!   memset, no kernel call); with none at all, the copy is committed as
//!   today.
//! - Card pieces (the card kinds): DEFAULT heaps (16 MiB for the 64 KiB
//!   class, about 2 MiB, at least 4 pieces, for the others; a class other
//!   than 64 KiB gets a heap only once asked [`CARD_RARE_ASKS`] times),
//!   made only under `LARP_COPY_SLABS_CARD_MB` (default 1024) and while the
//!   card's use stays under its target (`crate::cardmem::may_grow`). A heap
//!   made without `CREATE_NOT_ZEROED` starts zeroed; a reused piece is
//!   filled whole by the copy's first upload (the title's bytes, then
//!   zeros; or zeros alone), `crate::shadow` `slab_fill_held`.
//! - Give back (`impl Drop for Shadow` -> [`give_back`]): the piece is
//!   parked; the worker retires it (`crate::host::retire`, so it waits for
//!   every submission running then) once its resource has no reference but
//!   the piece's own (`crate::host::references` = 1: no list, view slot or
//!   staged view keeps it); the retirement's end puts it with the pieces to
//!   zero (PC) or back in the stock (card), or parks it again if a reference
//!   appeared meanwhile.
//!
//! Must be zero (said once as an error, and in the summary line): a piece
//! handed to two live copies (or given back not handed out); a piece given
//! back before the submissions it waited for finished; a piece still
//! referenced at hand-out; a title thread's stock miss under the bound once
//! the worker made its first heaps (PC); a card stock run dry with the worker
//! 250 ms+ late on its low stock (under bound and target); a reused card
//! piece with no fill.
//!
//! # One maker
//!
//! `crate::shadow` `lookup` makes a new copy with no table lock held and
//! drops it if another thread stored one first. `LARP_ONE_MAKER` adds a
//! "being made" state: the first thread to plan a copy for an entry (start,
//! end, buffer object, class) makes it; another thread that plans the same
//! waits until that making ends and asks again (then finds it stored). A
//! wait longer than 200 ms gives up and makes (counted; should be 0). Must
//! be zero: a waiter whose answer does not hold its asked range.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC;

const STEP: u64 = 64 << 10;
/// Classes 1..=15 (64 KiB to 960 KiB), index class - 1.
const CLASSES: usize = 15;
/// About this many bytes a PC heap.
const HEAP_TARGET: u64 = 4 << 20;

/// The class index of a copy of `size` bytes (on 64 KiB), if a slab serves it.
fn class_of(size: u64) -> Option<usize> {
    if size == 0 || !size.is_multiple_of(STEP) {
        return None;
    }
    let c = (size / STEP) as usize;
    (1..=CLASSES).contains(&c).then_some(c - 1)
}

fn class_bytes(i: usize) -> u64 {
    (i as u64 + 1) * STEP
}

fn pieces_per_heap(i: usize) -> u64 {
    (HEAP_TARGET / class_bytes(i)).max(4)
}

// ------------------------------------------------------------ switches

/// A switch on unless set to `0` or `off`.
fn switch_on(var: &str) -> bool {
    !std::env::var(var).is_ok_and(|v| matches!(v.trim(), "0" | "off"))
}

fn env_mb(var: &str, default: u64) -> u64 {
    std::env::var(var)
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .unwrap_or(default)
        .clamp(16, 4096)
        << 20
}

/// `LARP_COPY_SLABS` (read once, said once).
pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = switch_on("LARP_COPY_SLABS");
        if on {
            tracing::info!(
                "LARP_COPY_SLABS: on (LARP_COPY_SLABS=0 turns it off): host copies under 1 MiB cut from standing heaps by \
                 size class (PC copies up to {} MB, LARP_COPY_SLABS_MB; card kinds up to {} MB, LARP_COPY_SLABS_CARD_MB, \
                 and the card's target)",
                bound() >> 20,
                card_bound() >> 20
            );
        } else {
            tracing::info!("LARP_COPY_SLABS: off (LARP_COPY_SLABS=0): every small host copy is committed at its making");
        }
        on
    })
}

/// `LARP_ONE_MAKER` (read once, said once).
pub(crate) fn one_maker_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = switch_on("LARP_ONE_MAKER");
        if on {
            tracing::info!(
                "LARP_ONE_MAKER: on (LARP_ONE_MAKER=0 turns it off): one thread makes a new host copy, others wanting it \
                 wait for it (200 ms at most)"
            );
        } else {
            tracing::info!("LARP_ONE_MAKER: off (LARP_ONE_MAKER=0): each thread makes the copy it misses");
        }
        on
    })
}

/// `LARP_COPY_SLABS_MB` (default 256, 16-4096): the PC heaps' bytes at most.
fn bound() -> u64 {
    static B: OnceLock<u64> = OnceLock::new();
    *B.get_or_init(|| env_mb("LARP_COPY_SLABS_MB", 256))
}

/// `LARP_COPY_SLABS_CARD_MB` (default 1024, 16-4096): the card heaps' bytes
/// at most, pieces in use and in stock together.
fn card_bound() -> u64 {
    static B: OnceLock<u64> = OnceLock::new();
    *B.get_or_init(|| env_mb("LARP_COPY_SLABS_CARD_MB", 1024))
}

thread_local! {
    /// The buffer-ahead worker (`crate::bufahead`): its stock misses are not
    /// a title thread's.
    static AHEAD_WORKER: Cell<bool> = const { Cell::new(false) };
}

/// The calling thread is the buffer-ahead worker.
pub(crate) fn mark_ahead_worker() {
    AHEAD_WORKER.set(true);
}

/// At each present: the switches said and the slabs' worker started at the
/// first (heaps made off the frame threads, before the world).
pub(crate) fn frame() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let _ = one_maker_on();
        let _ = crate::bufahead::on();
        let _ = slabs();
    });
}

// ------------------------------------------------------------ counters

#[derive(Clone, Copy)]
#[repr(usize)]
enum C {
    // PC slabs
    Served,
    ServedZeroedHere,
    Committed,
    OverBound,
    Returned,
    Unparked,
    GivenBack,
    Parked,
    Zeroed,
    HeapsMade,
    HeapBytes,
    // must be zero
    MissStock,
    Double,
    BackEarly,
    StillReferenced,
    // one maker
    Waits,
    WaitNs,
    Avoided,
    MadeAfterWait,
    WaitTimeouts,
    LostBeaten,
    LostChanged,
    // one maker, must be zero
    WrongAnswer,
    // card kinds
    CardServed,
    CardServedAhead,
    CardServedFresh,
    CardCommitted,
    CardCommittedAhead,
    CardOverBound,
    CardBudget,
    CardRare,
    CardBurst,
    CardHeapsMade,
    CardHeapBytes,
    CardFills,
    CardFillBytes,
    CardReturned,
    CardGivenBack,
    // card kinds, must be zero
    CardMissStock,
    CardFillLost,
}
const CN: usize = C::CardFillLost as usize + 1;

/// Since the start.
static RUN: [AtomicU64; CN] = [const { AtomicU64::new(0) }; CN];
static WAIT_LONGEST: AtomicU64 = AtomicU64::new(0);

#[inline]
fn add(c: C, n: u64) {
    RUN[c as usize].fetch_add(n, Relaxed);
}

fn said_once(c: C, what: &str) {
    if RUN[c as usize].load(Relaxed) == 1 {
        tracing::error!("LARP_COPY_SLABS / LARP_ONE_MAKER: {what} (must be zero; said once)");
    }
}

// ------------------------------------------------------------ pieces

/// A standing piece: a placed buffer of its class.
struct Piece {
    resource: ID3D12Resource,
    /// The PC piece's mapping; null for a card piece (not mapped).
    data: *mut u8,
    id: u32,
    /// A card piece never handed out: its heap was made zeroed. A piece
    /// handed out before holds what its last copy left.
    fresh: bool,
}
// SAFETY: D3D12 resources are free-threaded; `data` is a mapping of the
// resource that lives as long as it.
unsafe impl Send for Piece {}

#[derive(Default)]
struct Class {
    free: Vec<Piece>,
    dirty: Vec<Piece>,
    parked: Vec<Piece>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

struct Slabs {
    /// PC pieces by class.
    classes: Vec<Mutex<Class>>,
    /// Per piece id: handed to a live copy now.
    live: Mutex<Vec<bool>>,
    /// The PC heaps' bytes.
    bytes: AtomicU64,
    next_id: AtomicU64,
    /// Heaps, kept for the run.
    heaps: Mutex<Vec<ID3D12Heap>>,
    wake: Condvar,
    wake_lock: Mutex<bool>,
    /// The worker made its first heap of every PC class (a stock miss
    /// before that is the start's, not counted as must-be-zero).
    ready: AtomicBool,
    /// The card kinds: pieces in DEFAULT heaps by class, their bytes, per
    /// class whether a copy asked for one (the worker grows only those).
    card_classes: Vec<Mutex<Class>>,
    card_bytes: AtomicU64,
    card_wanted: [AtomicBool; CLASSES],
    /// Asks per class (a class other than 64 KiB gets a heap only once
    /// asked [`CARD_RARE_ASKS`] times).
    card_asks: [AtomicU64; CLASSES],
    /// Per class: since when (ns of [`now_ns`], 0 none) the stock is low
    /// and the worker was asked for another heap and has not answered.
    card_low_since: [AtomicU64; CLASSES],
    /// The worker is making a card heap of this class now.
    card_making: [AtomicBool; CLASSES],
    /// The card's target refused the last heap asked (`cardmem::may_grow`).
    card_refused: AtomicBool,
}
// SAFETY: D3D12 heaps and resources are free-threaded; the pieces' mappings
// are touched only by the holder of the piece (under the class's lock, or
// handed out to one copy).
unsafe impl Send for Slabs {}
// SAFETY: as above.
unsafe impl Sync for Slabs {}

fn slabs() -> Option<&'static Slabs> {
    static S: OnceLock<Option<Slabs>> = OnceLock::new();
    S.get_or_init(|| {
        if !on() {
            return None;
        }
        let s = Slabs {
            classes: (0..CLASSES).map(|_| Mutex::new(Class::default())).collect(),
            live: Mutex::new(Vec::new()),
            bytes: AtomicU64::new(0),
            next_id: AtomicU64::new(0),
            heaps: Mutex::new(Vec::new()),
            wake: Condvar::new(),
            wake_lock: Mutex::new(false),
            ready: AtomicBool::new(false),
            card_classes: (0..CLASSES).map(|_| Mutex::new(Class::default())).collect(),
            card_bytes: AtomicU64::new(0),
            card_wanted: [const { AtomicBool::new(false) }; CLASSES],
            card_asks: [const { AtomicU64::new(0) }; CLASSES],
            card_low_since: [const { AtomicU64::new(0) }; CLASSES],
            card_making: [const { AtomicBool::new(false) }; CLASSES],
            card_refused: AtomicBool::new(false),
        };
        // (The worker waits for this initialisation to end: `slabs()` there.)
        let spawned = std::thread::Builder::new()
            .name("larp-copy-slabs".into())
            .spawn(worker);
        if let Err(e) = spawned {
            tracing::warn!(error = %e, "LARP_COPY_SLABS: no worker thread; slabs stay off");
            return None;
        }
        Some(s)
    })
    .as_ref()
}

fn nudge(s: &Slabs) {
    *lock(&s.wake_lock) = true;
    s.wake.notify_one();
}

fn piece_desc(bytes: u64) -> D3D12_RESOURCE_DESC {
    D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Width: bytes,
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
        ..Default::default()
    }
}

/// The per-piece table grown to every id given out.
fn grow_live(s: &Slabs) {
    let mut live = lock(&s.live);
    let want = s.next_id.load(Relaxed) as usize;
    if live.len() < want {
        live.resize(want, false);
    }
}

/// A PC heap of class `i` and its pieces, made on the worker. `false` if
/// none could be made (said once) or the bound is reached.
fn make_heap(s: &Slabs, i: usize) -> bool {
    let Some(host) = crate::host::host() else {
        return false;
    };
    let piece = class_bytes(i);
    let n = pieces_per_heap(i);
    let size = piece * n;
    if s.bytes.load(Relaxed) + size > bound() {
        return false;
    }
    let desc = D3D12_HEAP_DESC {
        SizeInBytes: size,
        Properties: D3D12_HEAP_PROPERTIES {
            Type: D3D12_HEAP_TYPE_CUSTOM,
            CPUPageProperty: D3D12_CPU_PAGE_PROPERTY_WRITE_BACK,
            MemoryPoolPreference: D3D12_MEMORY_POOL_L0,
            ..Default::default()
        },
        Alignment: 0,
        Flags: D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS,
    };
    let mut heap: Option<ID3D12Heap> = None;
    // SAFETY: plain creation.
    let made = unsafe { host.device.CreateHeap(&desc, &mut heap) };
    let Some(heap) = made.as_ref().ok().and(heap) else {
        static SAID: std::sync::Once = std::sync::Once::new();
        SAID.call_once(|| tracing::warn!(error = ?made.err(), size, "LARP_COPY_SLABS: a standing heap could not be made (said once)"));
        return false;
    };
    crate::host::name(&heap, || format!("copy slabs, class {} KiB", piece >> 10));
    crate::hostmem::heap(crate::hostmem::Pool::Copies, &heap);
    let rd = piece_desc(piece);
    let mut pieces = Vec::with_capacity(n as usize);
    for k in 0..n {
        let mut r: Option<ID3D12Resource> = None;
        // SAFETY: a heap of ours, a piece of it nothing else lies in.
        let placed = unsafe {
            host.device.CreatePlacedResource(
                &heap,
                k * piece,
                &rd,
                D3D12_RESOURCE_STATE_COMMON,
                None,
                &mut r,
            )
        };
        let Some(r) = placed.ok().and(r) else { break };
        let mut data = std::ptr::null_mut();
        // SAFETY: a live buffer in memory the CPU maps, mapped whole, for the run.
        if unsafe { r.Map(0, None, Some(&mut data)) }.is_err() {
            break;
        }
        let id = s.next_id.fetch_add(1, Relaxed) as u32;
        pieces.push(Piece {
            resource: r,
            data: data.cast(),
            id,
            fresh: true,
        });
    }
    // (None placed: the heap goes with this.)
    if pieces.is_empty() {
        return false;
    }
    lock(&s.heaps).push(heap);
    s.bytes.fetch_add(size, Relaxed);
    add(C::HeapsMade, 1);
    add(C::HeapBytes, size);
    grow_live(s);
    lock(&s.classes[i]).free.extend(pieces);
    true
}

fn zero(p: &Piece, bytes: u64) {
    // SAFETY: the piece's mapping, `bytes` long; no copy holds the piece.
    unsafe { std::ptr::write_bytes(p.data, 0, bytes as usize) };
}

/// Parked pieces of `class` (of `classes`) whose other holders let go:
/// retired once more (to their stock once the submissions running now end).
fn unpark(classes: &[Mutex<Class>], i: usize, on_card: bool) {
    let free_again: Vec<Piece> = {
        let mut c = lock(&classes[i]);
        if c.parked.is_empty() {
            return;
        }
        let (go, stay): (Vec<Piece>, Vec<Piece>) = std::mem::take(&mut c.parked)
            .into_iter()
            .partition(|p| crate::host::references(&p.resource) == 1);
        c.parked = stay;
        go
    };
    for p in free_again {
        add(C::Unparked, 1);
        crate::host::retire(Back {
            piece: Some(p),
            class: i,
            started: crate::host::started(),
            on_card,
        });
    }
}

fn worker() {
    // Below the frame's threads.
    // SAFETY: a plain call on our own thread.
    unsafe {
        use windows::Win32::System::Threading::{
            GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL,
        };
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
    }
    // The slabs are made by `slabs()` on another thread; this waits for them.
    let Some(s) = slabs() else { return };
    // At start: one heap a PC class.
    for i in 0..CLASSES {
        make_heap(s, i);
    }
    s.ready.store(true, Relaxed);
    // The card kinds' 64 KiB class (nearly all the card makes) is stocked at
    // start with two heaps, under bound and the card target: its first makes
    // come at the load in bursts.
    s.card_wanted[0].store(true, Relaxed);
    for _ in 0..2 {
        s.card_making[0].store(true, Relaxed);
        let made = make_card_heap(s, 0);
        s.card_making[0].store(false, Relaxed);
        if !made {
            break;
        }
    }
    tracing::info!(
        "LARP_COPY_SLABS: standing heaps made at start: PC {:.1} MB, card {:.1} MB, in {} heaps",
        s.bytes.load(Relaxed) as f64 / 1048576.0,
        s.card_bytes.load(Relaxed) as f64 / 1048576.0,
        lock(&s.heaps).len()
    );
    loop {
        {
            let mut woken = lock(&s.wake_lock);
            if !*woken {
                woken = s
                    .wake
                    .wait_timeout(woken, Duration::from_millis(50))
                    .unwrap_or_else(|e| e.into_inner())
                    .0;
            }
            *woken = false;
        }
        for i in 0..CLASSES {
            // Zero what was given back.
            let dirty = std::mem::take(&mut lock(&s.classes[i]).dirty);
            if !dirty.is_empty() {
                for p in &dirty {
                    zero(p, class_bytes(i));
                }
                add(C::Zeroed, dirty.len() as u64);
                lock(&s.classes[i]).free.extend(dirty);
            }
            unpark(&s.classes, i, false);
            // Stock low: another heap.
            let stock = {
                let c = lock(&s.classes[i]);
                (c.free.len() + c.dirty.len()) as u64
            };
            if stock < pieces_per_heap(i) / 4 + 1 {
                make_heap(s, i);
            }
        }
        card_turn(s);
    }
}

// ------------------------------------------------------------ card slabs

/// About this many bytes a card heap of the 64 KiB class (nearly all the
/// card makes): its bursts are served from one heap's stock. Other classes:
/// about [`CARD_HEAP_OTHER`], at least 4 pieces.
const CARD_HEAP_TARGET: u64 = 16 << 20;
const CARD_HEAP_OTHER: u64 = 2 << 20;
/// Asks before a class other than 64 KiB gets a heap.
const CARD_RARE_ASKS: u64 = 16;
/// The worker makes at most this many heaps of a class in one turn.
const CARD_HEAPS_A_TURN: usize = 4;
/// A low stock the worker has not answered in this long, then run dry on a
/// copy: the worker failed (must be zero); sooner, a burst outran it.
const CARD_LATE_NS: u64 = 250_000_000;
/// Pieces placed before they go to the stock together (a heap of 256 placed
/// pieces took the worker past 250 ms at the load while the stock was dry).
const PUBLISH_BATCH: usize = 32;

fn card_pieces_per_heap(i: usize) -> u64 {
    if i == 0 {
        CARD_HEAP_TARGET / class_bytes(0)
    } else {
        (CARD_HEAP_OTHER / class_bytes(i)).max(4)
    }
}

fn now_ns() -> u64 {
    static T0: OnceLock<Instant> = OnceLock::new();
    T0.get_or_init(Instant::now).elapsed().as_nanos() as u64 + 1
}

/// The stock of card class `i` is low: the worker is asked (the moment kept).
fn card_low(s: &Slabs, i: usize) {
    let _ = s.card_low_since[i].compare_exchange(0, now_ns(), Relaxed, Relaxed);
    nudge(s);
}

/// The worker's turn for the card classes: parked pieces whose other
/// holders let go are retired once more; a class a copy asked for whose
/// stock is under half a heap gets another.
fn card_turn(s: &Slabs) {
    for i in 0..CLASSES {
        unpark(&s.card_classes, i, true);
        if !s.card_wanted[i].load(Relaxed) {
            continue;
        }
        if i != 0 && s.card_asks[i].load(Relaxed) < CARD_RARE_ASKS {
            continue;
        }
        for _ in 0..CARD_HEAPS_A_TURN {
            let stock = lock(&s.card_classes[i]).free.len() as u64;
            if stock >= card_pieces_per_heap(i) / 2 {
                break;
            }
            s.card_making[i].store(true, Relaxed);
            let made = make_card_heap(s, i);
            s.card_making[i].store(false, Relaxed);
            if !made {
                break;
            }
        }
        // Answered: made, or bound / target said no (counted at the miss).
        s.card_low_since[i].store(0, Relaxed);
    }
}

/// A card heap of class `i` and its pieces (placed buffers that shaders
/// may write, as `Host::uav_buffer`'s), made on the worker: only under the
/// card bound and while the card's use stays under its target with it
/// (`cardmem::may_grow`), so it never pushes the kept textures out; past
/// either, copies are committed as today. A heap made without
/// `CREATE_NOT_ZEROED` starts zeroed: its pieces are fresh.
fn make_card_heap(s: &Slabs, i: usize) -> bool {
    let Some(host) = crate::host::host() else {
        return false;
    };
    let piece = class_bytes(i);
    let n = card_pieces_per_heap(i);
    let size = piece * n;
    if s.card_bytes.load(Relaxed) + size > card_bound() {
        return false;
    }
    if !crate::cardmem::may_grow(size) {
        s.card_refused.store(true, Relaxed);
        return false;
    }
    s.card_refused.store(false, Relaxed);
    let desc = D3D12_HEAP_DESC {
        SizeInBytes: size,
        Properties: D3D12_HEAP_PROPERTIES {
            Type: D3D12_HEAP_TYPE_DEFAULT,
            ..Default::default()
        },
        Alignment: 0,
        Flags: D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS,
    };
    let mut heap: Option<ID3D12Heap> = None;
    // SAFETY: plain creation.
    let made = unsafe { host.device.CreateHeap(&desc, &mut heap) };
    let Some(heap) = made.as_ref().ok().and(heap) else {
        static SAID: std::sync::Once = std::sync::Once::new();
        SAID.call_once(|| tracing::warn!(error = ?made.err(), size, "LARP_COPY_SLABS: a card heap could not be made (said once)"));
        return false;
    };
    crate::host::name(&heap, || {
        format!("copy slabs, card, class {} KiB", piece >> 10)
    });
    crate::hostmem::heap(crate::hostmem::Pool::Copies, &heap);
    lock(&s.heaps).push(heap.clone());
    s.card_bytes.fetch_add(size, Relaxed);
    add(C::CardHeapsMade, 1);
    add(C::CardHeapBytes, size);
    let rd = piece_desc(piece);
    let mut pieces = Vec::with_capacity(PUBLISH_BATCH);
    let mut any = false;
    let publish = |pieces: &mut Vec<Piece>| {
        if pieces.is_empty() {
            return;
        }
        grow_live(s);
        lock(&s.card_classes[i]).free.append(pieces);
    };
    for k in 0..n {
        let mut r: Option<ID3D12Resource> = None;
        // SAFETY: a heap of ours, a piece of it nothing else lies in.
        let placed = unsafe {
            host.device.CreatePlacedResource(
                &heap,
                k * piece,
                &rd,
                D3D12_RESOURCE_STATE_COMMON,
                None,
                &mut r,
            )
        };
        let Some(r) = placed.ok().and(r) else { break };
        let id = s.next_id.fetch_add(1, Relaxed) as u32;
        pieces.push(Piece {
            resource: r,
            data: std::ptr::null_mut(),
            id,
            fresh: true,
        });
        any = true;
        if pieces.len() >= PUBLISH_BATCH {
            publish(&mut pieces);
        }
    }
    publish(&mut pieces);
    any
}

/// Marks `piece` handed to a live copy (a piece already live: must be zero).
fn hand_out(s: &Slabs, piece: &Piece) {
    let mut live = lock(&s.live);
    if let Some(l) = live.get_mut(piece.id as usize) {
        if *l {
            add(C::Double, 1);
            said_once(C::Double, "a copy slab handed to two live copies");
        }
        *l = true;
    }
}

/// A free piece of `class`, popped; one still referenced is left out of the
/// stock (must be zero). `zero_dirty`: a returned piece not zeroed yet may
/// be taken and zeroed here.
fn pop(classes: &[Mutex<Class>], i: usize, zero_dirty: bool) -> Option<Piece> {
    loop {
        let (p, here) = {
            let mut c = lock(&classes[i]);
            match c.free.pop() {
                Some(p) => (Some(p), false),
                None if zero_dirty => (c.dirty.pop(), true),
                None => (None, false),
            }
        };
        let p = p?;
        if here {
            // A returned piece not zeroed yet: zeroed here (no kernel call).
            zero(&p, class_bytes(i));
            add(C::ServedZeroedHere, 1);
        }
        if crate::host::references(&p.resource) != 1 {
            add(C::StillReferenced, 1);
            said_once(
                C::StillReferenced,
                "a copy slab still referenced when handed out (left out of the stock)",
            );
            // Left out: whoever holds it lets it go in time; the piece is
            // lost to the stock (its heap stays).
            std::mem::forget(p);
            continue;
        }
        return Some(p);
    }
}

/// `crate::shadow` `Shadow::uploaded_copy` / `Shadow::owned_copy` (not a
/// window, not an alias-pool placement), about to make a committed card
/// copy of `size` bytes (on 64 KiB): a card piece if one is in stock
/// (`None`: committed as today, counted). A piece that held another copy
/// must be filled whole by this copy's first upload ([`Slab::needs_fill`]).
pub(crate) fn take_card(size: u64) -> Option<Slab> {
    if !on() {
        return None;
    }
    let i = class_of(size)?;
    let s = slabs()?;
    s.card_wanted[i].store(true, Relaxed);
    s.card_asks[i].fetch_add(1, Relaxed);
    let ahead = AHEAD_WORKER.get();
    let Some(piece) = pop(&s.card_classes, i, false) else {
        // Why it is committed, one reason each.
        add(C::CardCommitted, 1);
        if ahead {
            add(C::CardCommittedAhead, 1);
        }
        let per = class_bytes(i) * card_pieces_per_heap(i);
        let low_since = s.card_low_since[i].load(Relaxed);
        if s.card_bytes.load(Relaxed) + per > card_bound() {
            add(C::CardOverBound, 1);
        } else if s.card_refused.load(Relaxed) {
            add(C::CardBudget, 1);
        } else if i != 0 && s.card_asks[i].load(Relaxed) < CARD_RARE_ASKS {
            add(C::CardRare, 1);
        } else if low_since != 0
            && now_ns().saturating_sub(low_since) > CARD_LATE_NS
            && !s.card_making[i].load(Relaxed)
        {
            add(C::CardMissStock, 1);
            said_once(
                C::CardMissStock,
                "a card copy committed: its class's stock ran dry and the slab worker, not making a heap of it, had not \
                 answered the low stock in 250 ms (under bound and target)",
            );
        } else {
            // The stock ran dry before the worker's next heap (a burst, the
            // class's first heap, or the worker placing a heap's pieces now).
            add(C::CardBurst, 1);
        }
        card_low(s, i);
        return None;
    };
    hand_out(s, &piece);
    add(C::CardServed, 1);
    if ahead {
        add(C::CardServedAhead, 1);
    }
    if piece.fresh {
        add(C::CardServedFresh, 1);
    }
    if lock(&s.card_classes[i]).free.len() as u64 <= card_pieces_per_heap(i) / 2 {
        card_low(s, i);
    }
    Some(Slab {
        piece: Some(piece),
        class: i,
        on_card: true,
    })
}

/// A card piece's whole fill was queued with the copy's first upload
/// (`bytes`), or could not be (no upload memory: must be zero).
pub(crate) fn card_filled(bytes: Option<u64>) {
    match bytes {
        Some(b) => {
            add(C::CardFills, 1);
            add(C::CardFillBytes, b);
        }
        None => {
            add(C::CardFillLost, 1);
            said_once(
                C::CardFillLost,
                "a reused card slab got no fill (no upload memory): it holds its last copy's bytes",
            );
        }
    }
}

/// A piece on its way back: dropped by `crate::host::retire` once the
/// submissions running when it was retired have finished.
struct Back {
    piece: Option<Piece>,
    class: usize,
    started: u64,
    /// A card piece: back to the card stock, not zeroed (its next copy's
    /// first upload fills it whole).
    on_card: bool,
}

impl Drop for Back {
    fn drop(&mut self) {
        let Some(mut p) = self.piece.take() else {
            return;
        };
        let Some(s) = slabs() else { return };
        if crate::host::finished() < self.started {
            add(C::BackEarly, 1);
            said_once(
                C::BackEarly,
                "a copy slab came back before the submissions it waited for finished",
            );
        }
        let classes = if self.on_card {
            &s.card_classes
        } else {
            &s.classes
        };
        // (Lock order: a class's, then the per-piece table's.)
        let mut c = lock(&classes[self.class]);
        if crate::host::references(&p.resource) != 1 {
            add(C::Parked, 1);
            c.parked.push(p);
            return;
        }
        {
            let mut live = lock(&s.live);
            match live.get_mut(p.id as usize) {
                Some(l) if *l => *l = false,
                _ => {
                    add(C::Double, 1);
                    said_once(C::Double, "a copy slab given back that was not handed out");
                }
            }
        }
        if self.on_card {
            add(C::CardGivenBack, 1);
            p.fresh = false;
            c.free.push(p);
        } else {
            add(C::GivenBack, 1);
            c.dirty.push(p);
        }
    }
}

/// A slab a copy holds (`crate::shadow::Shadow`'s `slab`).
pub(crate) struct Slab {
    piece: Option<Piece>,
    class: usize,
    /// A card-kind piece (DEFAULT heap, not mapped).
    on_card: bool,
}

impl Slab {
    pub(crate) fn resource(&self) -> &ID3D12Resource {
        &self
            .piece
            .as_ref()
            .expect("a slab holds its piece until given back")
            .resource
    }
    /// The PC piece's mapping (null for a card piece).
    pub(crate) fn data(&self) -> *mut u8 {
        self.piece.as_ref().map_or(std::ptr::null_mut(), |p| p.data)
    }
    /// A card-kind piece that holds what its last copy left: the copy's
    /// first upload must fill it whole ([`Slab::bytes`]).
    pub(crate) fn needs_fill(&self) -> bool {
        self.on_card && self.piece.as_ref().is_some_and(|p| !p.fresh)
    }
    /// The piece's width.
    pub(crate) fn bytes(&self) -> u64 {
        class_bytes(self.class)
    }
}

/// `crate::shadow` `mirrored`, for a copy of `size` bytes (on 64 KiB) about
/// to be made in the PC's memory: a zeroed piece if one is in stock
/// (`None`: made as today).
pub(crate) fn take(size: u64) -> Option<Slab> {
    if !on() {
        return None;
    }
    let i = class_of(size)?;
    let s = slabs()?;
    let Some(piece) = pop(&s.classes, i, true) else {
        add(C::Committed, 1);
        if s.bytes.load(Relaxed) + class_bytes(i) * pieces_per_heap(i) > bound() {
            add(C::OverBound, 1);
        } else if !AHEAD_WORKER.get() && s.ready.load(Relaxed) {
            add(C::MissStock, 1);
            said_once(
                C::MissStock,
                "a title thread committed a small PC copy the slab stock should have served (under the bound)",
            );
        }
        nudge(s);
        return None;
    };
    hand_out(s, &piece);
    add(C::Served, 1);
    // Stock under a quarter of a heap: the worker makes more.
    if lock(&s.classes[i]).free.len() as u64 <= pieces_per_heap(i) / 4 {
        nudge(s);
    }
    Some(Slab {
        piece: Some(piece),
        class: i,
        on_card: false,
    })
}

/// `impl Drop for Shadow` of a copy that holds `slab`: back to the stock once
/// nothing else holds it and the submissions running then have finished.
///
/// The copy's own reference (its `buffer`) goes only after this, so the
/// piece is parked here: the worker retires it (`crate::host::retire`, with
/// the submission count of that later moment, a superset of the one at the
/// drop) once its resource has no reference but the piece's.
pub(crate) fn give_back(mut slab: Slab) {
    let Some(piece) = slab.piece.take() else {
        return;
    };
    let Some(s) = slabs() else { return };
    if slab.on_card {
        lock(&s.card_classes[slab.class]).parked.push(piece);
        add(C::CardReturned, 1);
    } else {
        lock(&s.classes[slab.class]).parked.push(piece);
        add(C::Returned, 1);
    }
}

// ------------------------------------------------------------ one maker

type MakeKey = (u64, u64, usize, bool);

struct Making {
    keys: Mutex<HashMap<MakeKey, u32>>,
    done: Condvar,
}

fn making() -> &'static Making {
    static M: OnceLock<Making> = OnceLock::new();
    M.get_or_init(|| Making {
        keys: Mutex::new(HashMap::new()),
        done: Condvar::new(),
    })
}

thread_local! {
    /// Keys this thread is making (a nested ask of its own never waits).
    static MINE: RefCell<Vec<MakeKey>> = const { RefCell::new(Vec::new()) };
}

/// A making registered; ended when dropped.
pub(crate) struct MakerGuard {
    key: MakeKey,
}

impl Drop for MakerGuard {
    fn drop(&mut self) {
        let m = making();
        {
            let mut keys = lock(&m.keys);
            if let Some(n) = keys.get_mut(&self.key) {
                *n -= 1;
                if *n == 0 {
                    keys.remove(&self.key);
                }
            }
        }
        MINE.with(|v| {
            let mut v = v.borrow_mut();
            if let Some(at) = v.iter().rposition(|k| *k == self.key) {
                v.remove(at);
            }
        });
        m.done.notify_all();
    }
}

/// What `lookup` does before it makes a copy.
pub(crate) enum Turn {
    /// Make it (holding the guard, if any, until the copy is stored or lost).
    Make(Option<MakerGuard>),
    /// Another thread made it meanwhile (or tried): ask again.
    Waited,
}

/// The longest a thread waits for another's making.
const MOST_WAIT: Duration = Duration::from_millis(200);

/// `crate::shadow` `lookup`, about to make a copy of `[start, end)` (buffer
/// object `object`, 0 none; `in_class`).
pub(crate) fn turn(start: u64, end: u64, object: usize, in_class: bool) -> Turn {
    if !one_maker_on() {
        return Turn::Make(None);
    }
    let key = (start, end, object, in_class);
    if MINE.with(|v| v.borrow().contains(&key)) {
        return Turn::Make(None);
    }
    let m = making();
    let mut keys = lock(&m.keys);
    if keys.contains_key(&key) {
        // Wait for that making to end, then ask again.
        let began = Instant::now();
        while keys.contains_key(&key) {
            let left = MOST_WAIT.saturating_sub(began.elapsed());
            if left.is_zero() {
                break;
            }
            keys = m
                .done
                .wait_timeout(keys, left)
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
        let ns = began.elapsed().as_nanos() as u64;
        add(C::Waits, 1);
        add(C::WaitNs, ns);
        WAIT_LONGEST.fetch_max(ns, Relaxed);
        if !keys.contains_key(&key) {
            return Turn::Waited;
        }
        add(C::WaitTimeouts, 1);
    }
    *keys.entry(key).or_insert(0) += 1;
    drop(keys);
    MINE.with(|v| v.borrow_mut().push(key));
    Turn::Make(Some(MakerGuard { key }))
}

/// `lookup` returns a copy after a wait (`made`: this thread made it after
/// all); `holds`: the copy holds the asked range.
pub(crate) fn after_wait(made: bool, holds: bool) {
    add(if made { C::MadeAfterWait } else { C::Avoided }, 1);
    if !holds {
        add(C::WrongAnswer, 1);
        said_once(
            C::WrongAnswer,
            "LARP_ONE_MAKER: a waiter got a copy that does not hold its asked range",
        );
    }
}

/// `crate::shadow` `lost`: a copy made and dropped (`beaten`: another
/// thread stored one first; else the entry changed).
pub(crate) fn copy_lost(beaten: bool) {
    if one_maker_on() {
        add(
            if beaten {
                C::LostBeaten
            } else {
                C::LostChanged
            },
            1,
        );
    }
}

// ------------------------------------------------------------ the line

/// For the memory line now and then (`crate::hostmem`): the slabs' and the
/// one maker's counts since the start, must-be-zero counts named.
pub(crate) fn line() -> String {
    let g = |c: C| RUN[c as usize].load(Relaxed);
    let mb = |b: u64| b as f64 / 1048576.0;
    let slabs = match slabs() {
        None => "copy slabs: off (LARP_COPY_SLABS=0)".to_owned(),
        Some(s) => {
            let (mut free, mut dirty, mut parked, mut card_free, mut card_parked) = (0, 0, 0, 0, 0);
            for c in &s.classes {
                let c = lock(c);
                (free, dirty, parked) = (
                    free + c.free.len(),
                    dirty + c.dirty.len(),
                    parked + c.parked.len(),
                );
            }
            for c in &s.card_classes {
                let c = lock(c);
                (card_free, card_parked) = (card_free + c.free.len(), card_parked + c.parked.len());
            }
            format!(
                "copy slabs: PC copies served {} (zeroed on the asking thread {}), committed {} (over the bound {}); \
                 given back {}, retired by the worker {}, back to the stock {}, parked again {}, zeroed {}; PC heaps \
                 {:.1} of {} MB, pieces free {free}, to zero {dirty}, parked {parked}; card copies served {} (on the \
                 buffer-ahead worker {}, fresh {}), committed {} (on the buffer-ahead worker {}; over the card bound {}, \
                 card target refused {}, rare class {}, burst {}), fills of reused pieces {} ({:.1} MB), given back {}, \
                 back to the stock {}; card heaps {:.1} of {} MB, pieces free {card_free}, parked {card_parked}; MUST \
                 BE ZERO: handed to two live copies {}, back before its submissions finished {}, still referenced at \
                 hand-out {}, title-thread PC stock miss under the bound {}, card stock dry with the worker 250 ms+ late \
                 {}, reused card piece with no fill {}",
                g(C::Served),
                g(C::ServedZeroedHere),
                g(C::Committed),
                g(C::OverBound),
                g(C::Returned),
                g(C::Unparked),
                g(C::GivenBack),
                g(C::Parked),
                g(C::Zeroed),
                mb(s.bytes.load(Relaxed)),
                bound() >> 20,
                g(C::CardServed),
                g(C::CardServedAhead),
                g(C::CardServedFresh),
                g(C::CardCommitted),
                g(C::CardCommittedAhead),
                g(C::CardOverBound),
                g(C::CardBudget),
                g(C::CardRare),
                g(C::CardBurst),
                g(C::CardFills),
                mb(g(C::CardFillBytes)),
                g(C::CardReturned),
                g(C::CardGivenBack),
                mb(s.card_bytes.load(Relaxed)),
                card_bound() >> 20,
                g(C::Double),
                g(C::BackEarly),
                g(C::StillReferenced),
                g(C::MissStock),
                g(C::CardMissStock),
                g(C::CardFillLost),
            )
        }
    };
    let one = if one_maker_on() {
        format!(
            "one maker: waits {} ({:.3} ms, longest {:.3} ms), then found made {}, made after all {}, given up after \
             200 ms {} (should be 0); copies made and lost: beaten {}, entry changed {}; MUST BE ZERO: a waiter's copy \
             not holding its range {}",
            g(C::Waits),
            g(C::WaitNs) as f64 / 1e6,
            WAIT_LONGEST.load(Relaxed) as f64 / 1e6,
            g(C::Avoided),
            g(C::MadeAfterWait),
            g(C::WaitTimeouts),
            g(C::LostBeaten),
            g(C::LostChanged),
            g(C::WrongAnswer),
        )
    } else {
        "one maker: off (LARP_ONE_MAKER=0)".to_owned()
    };
    format!("{slabs}; {one}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classes_are_whole_64k_steps_under_1m() {
        assert_eq!(class_of(0), None);
        assert_eq!(class_of(1), None);
        assert_eq!(class_of(STEP - 1), None);
        assert_eq!(class_of(STEP), Some(0));
        assert_eq!(class_of(2 * STEP), Some(1));
        assert_eq!(class_of(STEP + 4096), None);
        assert_eq!(class_of(15 * STEP), Some(14));
        assert_eq!(class_of(16 * STEP), None, "1 MiB is not a slab class");
        assert_eq!(class_of(1 << 30), None);
        for i in 0..CLASSES {
            assert_eq!(class_of(class_bytes(i)), Some(i));
        }
    }

    #[test]
    fn heaps_hold_at_least_four_pieces_near_their_target() {
        for i in 0..CLASSES {
            let n = pieces_per_heap(i);
            assert!(n >= 4);
            assert!(class_bytes(i) * n <= HEAP_TARGET.max(4 * class_bytes(i)));
            let card = card_pieces_per_heap(i);
            assert!(card >= 4);
        }
        assert_eq!(pieces_per_heap(0), 64);
        assert_eq!(card_pieces_per_heap(0), 256);
        assert_eq!(pieces_per_heap(14), 4);
        // Every heap is whole pieces at 64 KiB-aligned places.
        for i in 0..CLASSES {
            assert!(class_bytes(i).is_multiple_of(STEP));
        }
    }
}
