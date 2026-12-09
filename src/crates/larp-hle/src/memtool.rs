//! Test tooling of the F10 Debug tab: a value search over the title's memory, as a memory scanner
//! does it, and a write watch on what it finds (`larp_loader::start_write_watch`). Used to find a
//! value seen on screen (the player's cash, a weapon's ammunition) and the title's code that
//! changes it, when the title keeps no names of its own.
//!
//! A new search lists every 4-byte aligned place of committed writable memory holding the value as a
//! 32-bit integer; the next one keeps those that hold the new value. Both run on a thread of their
//! own (a new search reads all of the title's memory: a minute and more); memory is read with
//! `ReadProcessMemory`, so memory let go meanwhile is skipped, not faulted on.

use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::Mutex;

/// The most places a search keeps (a value as common as 0 or 1 is no use to search for).
const MOST: usize = 16_000_000;
/// The most places listed in a report and written by [`set_results`].
const LISTED: usize = 32;

/// The value searched for, edited in the menu.
static VALUE: AtomicI64 = AtomicI64::new(0);
static RUNNING: AtomicBool = AtomicBool::new(false);
/// The places found by the last search, in address order.
static FOUND: Mutex<Vec<usize>> = Mutex::new(Vec::new());
/// What the last search said, for the menu.
static STATUS: Mutex<String> = Mutex::new(String::new());

pub fn value() -> i64 {
    VALUE.load(Ordering::Relaxed)
}

/// Moves the value by `delta` (kept within `i32`).
pub fn step_value(delta: i64) -> i64 {
    let next = (value() + delta).clamp(i64::from(i32::MIN), i64::from(i32::MAX));
    VALUE.store(next, Ordering::Relaxed);
    next
}

pub fn running() -> bool {
    RUNNING.load(Ordering::Acquire)
}

pub fn found_count() -> usize {
    FOUND.lock().unwrap_or_else(|e| e.into_inner()).len()
}

pub fn status() -> String {
    STATUS.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

fn say(text: String) {
    tracing::info!("value search: {text}");
    *STATUS.lock().unwrap_or_else(|e| e.into_inner()) = text;
}

/// Runs `work` on a thread of its own unless a search runs already.
fn in_background(name: &str, work: impl FnOnce() + Send + 'static) -> Result<String, String> {
    if RUNNING.swap(true, Ordering::AcqRel) {
        return Err("A search is running already.".into());
    }
    std::thread::Builder::new()
        .name(format!("larp-{name}"))
        .spawn(move || {
            work();
            RUNNING.store(false, Ordering::Release);
        })
        .map(|_| "Searching...".to_string())
        .map_err(|e| {
            RUNNING.store(false, Ordering::Release);
            format!("No thread for the search: {e}")
        })
}

/// A new search for the value: every place holding it now.
pub fn new_search() -> Result<String, String> {
    let want = value() as i32;
    in_background("value-search", move || {
        let began = std::time::Instant::now();
        let mut found = Vec::new();
        let mut scanned = 0usize;
        let mut full = false;
        *STATUS.lock().unwrap_or_else(|e| e.into_inner()) = format!("searching {want}: 0 GB read");
        each_region(|from, words| {
            let before = scanned;
            scanned += words.len() * 4;
            if scanned >> 30 != before >> 30 {
                // (For the menu: how far the search has got, and what it found so far.)
                *STATUS.lock().unwrap_or_else(|e| e.into_inner()) =
                    format!("searching {want}: {} GB read, {} places so far - wait", scanned >> 30, found.len());
            }
            for (i, &w) in words.iter().enumerate() {
                if w as i32 == want {
                    if found.len() == MOST {
                        full = true;
                        return false;
                    }
                    found.push(from + i * 4);
                }
            }
            true
        });
        let n = found.len();
        *FOUND.lock().unwrap_or_else(|e| e.into_inner()) = found;
        say(if full {
            format!("{want}: more than {MOST} places, kept the first; search for a rarer value")
        } else {
            format!("{want}: {n} places in {} MB, {:.0} s", scanned >> 20, began.elapsed().as_secs_f64())
        });
    })
}

/// The next search: of the places found, those holding the value now.
pub fn next_search() -> Result<String, String> {
    let want = value() as i32;
    let before = std::mem::take(&mut *FOUND.lock().unwrap_or_else(|e| e.into_inner()));
    if before.is_empty() {
        return Err("Nothing found yet: run a new search first.".into());
    }
    in_background("value-search", move || {
        // Read page by page: places of one page are read with one call.
        let mut kept = Vec::new();
        let mut page = vec![0u8; 4096];
        let mut i = 0;
        while i < before.len() {
            let base = before[i] & !0xfff;
            let readable = read_into(base, &mut page);
            while i < before.len() && before[i] & !0xfff == base {
                let at = before[i] - base;
                if readable && i32::from_le_bytes([page[at], page[at + 1], page[at + 2], page[at + 3]]) == want {
                    kept.push(before[i]);
                }
                i += 1;
            }
        }
        let n = kept.len();
        *FOUND.lock().unwrap_or_else(|e| e.into_inner()) = kept;
        say(format!("{want}: {n} of {} places hold it now", before.len()));
    })
}

/// The places found (at most [`LISTED`]), each with its value now, and the title image's base for
/// telling image places from heap ones.
pub fn results() -> Vec<(usize, Option<i32>)> {
    FOUND.lock().unwrap_or_else(|e| e.into_inner()).iter().take(LISTED).map(|&a| (a, crate::debug::read_checked(a))).collect()
}

/// Writes the value into every place found, when they are few ([`LISTED`] at most).
pub fn set_results() -> Result<String, String> {
    let places: Vec<usize> = FOUND.lock().unwrap_or_else(|e| e.into_inner()).clone();
    if places.is_empty() || places.len() > LISTED {
        return Err(format!("{} places: narrow them to {LISTED} or fewer with next searches first.", places.len()));
    }
    let want = value() as i32;
    let mut written = 0;
    for &a in &places {
        if crate::debug::read_checked::<i32>(a).is_some() {
            // SAFETY: a 4-byte aligned place of committed writable memory, readable just now.
            unsafe { std::ptr::write_volatile(a as *mut i32, want) };
            written += 1;
        }
    }
    Ok(format!("Wrote {want} to {written} places."))
}

/// The places found and the bytes around the first of them, to the log and `logs\value-search.txt`.
pub fn report() -> Result<String, String> {
    let list = results();
    if list.is_empty() {
        return Err("Nothing found yet.".into());
    }
    let base = crate::debug::image_info().map_or(0, |i| i.0);
    let mut out = format!("{}\nplaces ({} in all, the first {}):\n", status(), found_count(), list.len());
    for &(a, v) in &list {
        out.push_str(&format!("{a:#x} {} value {v:?}\n", where_is(a, base)));
    }
    let first = list[0].0;
    out.push_str(&format!("\nwords around {first:#x}:\n"));
    for k in -64i64..64 {
        let a = (first as i64 + k * 8) as usize & !7;
        if let Some(w) = crate::debug::read_checked::<u64>(a) {
            out.push_str(&format!("{a:#x} {w:016x}{}\n", if a == first & !7 { "  <-" } else { "" }));
        }
    }
    let path = crate::debug::logs_dir().join("value-search.txt");
    std::fs::write(&path, &out).map_err(|e| format!("{}: {e}", path.display()))?;
    tracing::info!("value search: report written to {}", path.display());
    Ok(format!("{} places listed in value-search.txt in the logs folder.", list.len()))
}

/// A watch of writes to the first place found, or its end with what it saw (`logs\write-watch.txt`).
pub fn toggle_watch() -> Result<String, String> {
    if larp_loader::write_watch_running() {
        let Some(w) = larp_loader::stop_write_watch() else {
            return Err("No watch was running.".into());
        };
        let base = crate::debug::image_info().map_or(0, |i| i.0);
        let mut out = format!(
            "writes to {:#x}: {} in all, {} threads watched ({} refused), {} distinct call chains\n",
            w.place,
            w.hits,
            w.threads.0,
            w.threads.1,
            w.chains.len()
        );
        for (chain, n, v) in &w.chains {
            out.push_str(&format!("\n{n} writes, value after the last {v}:\n"));
            for (k, &pc) in chain.iter().enumerate() {
                out.push_str(&format!(
                    "  {}{}\n",
                    if k == 0 { "after the write: " } else { "called from:     " },
                    where_is(pc as usize, base)
                ));
            }
        }
        let path = crate::debug::logs_dir().join("write-watch.txt");
        std::fs::write(&path, &out).map_err(|e| format!("{}: {e}", path.display()))?;
        tracing::info!("value search: write watch ended, {} writes, written to {}", w.hits, path.display());
        return Ok(format!("Watch ended: {} writes, {} chains, in write-watch.txt in the logs folder.", w.hits, w.chains.len()));
    }
    let first = FOUND.lock().unwrap_or_else(|e| e.into_inner()).first().copied();
    let Some(place) = first else {
        return Err("Nothing found yet: search for the value first.".into());
    };
    let (armed, refused) = larp_loader::start_write_watch(place)?;
    Ok(format!("Watching writes to {place:#x} on {armed} threads ({refused} refused); Enter again ends it."))
}

/// `image+0x...` for a place in the title's image, else the bare address.
fn where_is(a: usize, base: usize) -> String {
    match crate::debug::image_info() {
        Some((b, size, _)) if a >= b && a < b + size => format!("image+{:#x}", a - base),
        _ => format!("{a:#x}"),
    }
}

/// Reads `buf.len()` bytes at `at` into `buf`: whether all were read.
fn read_into(at: usize, buf: &mut [u8]) -> bool {
    use windows_sys::Win32::System::Diagnostics::Debug::ReadProcessMemory;
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    let mut read = 0usize;
    // SAFETY: a read of our own process into `buf`.
    let ok = unsafe { ReadProcessMemory(GetCurrentProcess(), at as *const _, buf.as_mut_ptr().cast(), buf.len(), &mut read) };
    ok != 0 && read == buf.len()
}

/// Calls `each(address, words)` over the committed writable memory of the process, in pieces of at
/// most 64 MB read with `ReadProcessMemory`, until it returns false.
fn each_region(mut each: impl FnMut(usize, &[u32]) -> bool) {
    use windows_sys::Win32::System::Memory::{
        MEM_COMMIT, MEMORY_BASIC_INFORMATION, PAGE_EXECUTE_READWRITE, PAGE_GUARD, PAGE_READWRITE, PAGE_WRITECOPY, VirtualQuery,
    };
    const PIECE: usize = 64 << 20;
    let mut buffer: Vec<u32> = Vec::new();
    let mut at = 0x1_0000usize;
    while at < 0x7fff_ffff_0000 {
        let mut info: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
        // SAFETY: a query of our own address space into a local.
        if unsafe { VirtualQuery(at as *const _, &mut info, size_of::<MEMORY_BASIC_INFORMATION>()) } == 0 {
            break;
        }
        let (from, len) = (info.BaseAddress as usize, info.RegionSize);
        let writable = info.Protect & (PAGE_READWRITE | PAGE_WRITECOPY | PAGE_EXECUTE_READWRITE) != 0;
        if info.State == MEM_COMMIT && writable && info.Protect & PAGE_GUARD == 0 {
            let mut p = from;
            while p < from + len {
                let take = (from + len - p).min(PIECE);
                buffer.resize(take / 4, 0);
                // SAFETY: the buffer holds `take` bytes.
                let bytes = unsafe { std::slice::from_raw_parts_mut(buffer.as_mut_ptr().cast::<u8>(), take) };
                if read_into(p, bytes) && !each(p, &buffer) {
                    return;
                }
                p += take;
            }
        }
        at = from.saturating_add(len.max(0x1000));
    }
}
