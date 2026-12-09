//! A write watch on one place of the title's memory, for test tooling (the F10 Debug tab's value
//! search): which code writes there, and through which calls. Used to name the title's functions
//! behind a value seen on screen (a weapon's ammunition, the player's cash) when the title keeps no
//! names of its own.
//!
//! DR3 of every thread of the process (but the caller's) is set to break on a write of 4 bytes
//! at the place: each thread suspended, its debug registers set, resumed. Threads made later are
//! not watched. A data breakpoint traps once the writing instruction is done, as a single-step
//! exception whose DR6 names the register; the handler, first in the vectored list, records the
//! instruction after the write and the return addresses (`crate::crash::unwind`), counted by
//! that chain, and lets the thread go on. [`stop_write_watch`] clears DR3 again on every thread
//! and gives the chains, the most frequent first. `crate::tls_watch` uses DR0 to DR2 in the
//! diagnostics build; DR3 is left to this module.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

use windows_sys::Win32::Foundation::{CloseHandle, EXCEPTION_SINGLE_STEP, INVALID_HANDLE_VALUE};
use windows_sys::Win32::System::Diagnostics::Debug::{
    AddVectoredExceptionHandler, CONTEXT_DEBUG_REGISTERS_AMD64, EXCEPTION_POINTERS, GetThreadContext, SetThreadContext,
};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcessId, GetCurrentThreadId, OpenThread, ResumeThread, SuspendThread, THREAD_GET_CONTEXT,
    THREAD_SET_CONTEXT, THREAD_SUSPEND_RESUME,
};

use crate::crash::Aligned16;

const EXCEPTION_CONTINUE_SEARCH: i32 = 0;
const EXCEPTION_CONTINUE_EXECUTION: i32 = -1;
/// DR7 for DR3: local enable L3 (bit 6), R/W3 = 01 (write) and LEN3 = 11 (4 bytes), at bits 28..31.
const DR7_OURS: u64 = (1 << 6) | (0b1101 << 28);
/// Every DR7 bit of DR3.
const DR7_MASK: u64 = (0b11 << 6) | (0b1111 << 28);
/// DR6's bit for DR3, and BS (a single step of the trap flag, not ours).
const DR6_OURS: u64 = 1 << 3;
const DR6_STEP: u64 = 1 << 14;
/// The most distinct chains kept, and frames per chain.
const MOST_CHAINS: usize = 256;
const FRAMES: usize = 12;

/// The watched place (0: none).
static PLACE: AtomicU64 = AtomicU64::new(0);
static HITS: AtomicU64 = AtomicU64::new(0);
/// Chains of the writes seen: (instruction after the write, return addresses) -> (count, value after).
static CHAINS: Mutex<Option<HashMap<Vec<u64>, (u64, u32)>>> = Mutex::new(None);
static INSTALLED: OnceLock<()> = OnceLock::new();
static BUSY: AtomicBool = AtomicBool::new(false);

/// What a watch saw ([`stop_write_watch`]).
pub struct WriteWatch {
    /// The watched place.
    pub place: usize,
    /// Writes seen.
    pub hits: u64,
    /// Threads armed and threads the system would not arm when it began.
    pub threads: (u32, u32),
    /// Each distinct chain: the instruction after the write first, then the return addresses; how
    /// many writes took it; the value after the last of them. The most frequent first.
    pub chains: Vec<(Vec<u64>, u64, u32)>,
}

/// Threads armed and refused by the running watch.
static ARMED: Mutex<(u32, u32)> = Mutex::new((0, 0));

/// Begins watching the 4 bytes at `place` (aligned to 4) for writes on every thread there is now.
/// One watch at a time.
pub fn start_write_watch(place: usize) -> Result<(u32, u32), String> {
    if !place.is_multiple_of(4) || place < 0x1_0000 {
        return Err(format!("{place:#x} is no place to watch (4-byte aligned)"));
    }
    if BUSY.swap(true, Ordering::AcqRel) {
        return Err("A write watch is running already.".into());
    }
    INSTALLED.get_or_init(|| {
        // SAFETY: the handler acts only on single-step exceptions of DR3 at the watched place.
        unsafe { AddVectoredExceptionHandler(1, Some(on_exception)) };
    });
    *CHAINS.lock().unwrap_or_else(|e| e.into_inner()) = Some(HashMap::new());
    HITS.store(0, Ordering::Relaxed);
    PLACE.store(place as u64, Ordering::Release);
    let armed = each_thread(|c| {
        c.Dr3 = place as u64;
        c.Dr6 = 0;
        c.Dr7 = (c.Dr7 & !DR7_MASK) | DR7_OURS;
    });
    *ARMED.lock().unwrap_or_else(|e| e.into_inner()) = armed;
    tracing::info!(place = format_args!("{place:#x}"), armed = armed.0, refused = armed.1, "write watch: begun");
    Ok(armed)
}

/// Ends the watch: DR3 cleared on every thread, and what it saw.
pub fn stop_write_watch() -> Option<WriteWatch> {
    if !BUSY.load(Ordering::Acquire) {
        return None;
    }
    each_thread(|c| {
        c.Dr3 = 0;
        c.Dr7 &= !DR7_MASK;
    });
    let place = PLACE.swap(0, Ordering::AcqRel) as usize;
    let chains = CHAINS.lock().unwrap_or_else(|e| e.into_inner()).take().unwrap_or_default();
    let mut chains: Vec<(Vec<u64>, u64, u32)> = chains.into_iter().map(|(k, (n, v))| (k, n, v)).collect();
    chains.sort_by(|a, b| b.1.cmp(&a.1));
    let threads = *ARMED.lock().unwrap_or_else(|e| e.into_inner());
    BUSY.store(false, Ordering::Release);
    Some(WriteWatch { place, hits: HITS.load(Ordering::Relaxed), threads, chains })
}

/// Whether a watch is running.
pub fn write_watch_running() -> bool {
    BUSY.load(Ordering::Acquire)
}

/// Runs `set` on the debug registers of every thread of the process but the caller's, each
/// suspended meanwhile: (threads set, threads refused).
fn each_thread(set: impl Fn(&mut windows_sys::Win32::System::Diagnostics::Debug::CONTEXT)) -> (u32, u32) {
    let (mut done, mut refused) = (0u32, 0u32);
    // SAFETY: a snapshot of the process's threads, closed below.
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) };
    if snapshot == INVALID_HANDLE_VALUE {
        return (0, 0);
    }
    let (process, me) = unsafe { (GetCurrentProcessId(), GetCurrentThreadId()) };
    let mut entry: THREADENTRY32 = unsafe { std::mem::zeroed() };
    entry.dwSize = size_of::<THREADENTRY32>() as u32;
    // SAFETY: walks the snapshot into `entry`.
    let mut more = unsafe { Thread32First(snapshot, &mut entry) } != 0;
    while more {
        if entry.th32OwnerProcessID == process && entry.th32ThreadID != me {
            // SAFETY: a thread of this process, opened for its context and suspension, closed below.
            let thread =
                unsafe { OpenThread(THREAD_GET_CONTEXT | THREAD_SET_CONTEXT | THREAD_SUSPEND_RESUME, 0, entry.th32ThreadID) };
            if !thread.is_null() {
                // SAFETY: the thread is suspended while its registers are read and written; the
                // context is 16-byte aligned (`Aligned16`); nothing of ours is locked meanwhile.
                let ok = unsafe {
                    if SuspendThread(thread) == u32::MAX {
                        false
                    } else {
                        let mut context = Aligned16(std::mem::zeroed());
                        context.0.ContextFlags = CONTEXT_DEBUG_REGISTERS_AMD64;
                        let ok = GetThreadContext(thread, &mut context.0) != 0 && {
                            set(&mut context.0);
                            context.0.ContextFlags = CONTEXT_DEBUG_REGISTERS_AMD64;
                            SetThreadContext(thread, &context.0) != 0
                        };
                        ResumeThread(thread);
                        ok
                    }
                };
                if ok {
                    done += 1;
                } else {
                    refused += 1;
                }
                // SAFETY: opened above.
                unsafe { CloseHandle(thread) };
            }
        }
        // SAFETY: as above.
        more = unsafe { Thread32Next(snapshot, &mut entry) } != 0;
    }
    // SAFETY: the snapshot made above.
    unsafe { CloseHandle(snapshot) };
    (done, refused)
}

unsafe extern "system" fn on_exception(info: *mut EXCEPTION_POINTERS) -> i32 {
    // SAFETY: the system passes a valid record and context.
    let (record, context) = unsafe { (&*(*info).ExceptionRecord, &mut *(*info).ContextRecord) };
    if record.ExceptionCode != EXCEPTION_SINGLE_STEP {
        return EXCEPTION_CONTINUE_SEARCH;
    }
    let place = PLACE.load(Ordering::Acquire);
    if place == 0 || context.Dr6 & DR6_OURS == 0 || context.Dr3 != place {
        return EXCEPTION_CONTINUE_SEARCH;
    }
    HITS.fetch_add(1, Ordering::Relaxed);
    // SAFETY: the watched place was just written by this thread: it is mapped.
    let value = unsafe { (place as *const u32).read_volatile() };
    let mut chain: Vec<u64> = crate::crash::unwind(*context);
    chain.truncate(FRAMES);
    if let Ok(mut chains) = CHAINS.try_lock()
        && let Some(chains) = chains.as_mut()
        && (chains.len() < MOST_CHAINS || chains.contains_key(&chain))
    {
        let e = chains.entry(chain).or_insert((0, 0));
        e.0 += 1;
        e.1 = value;
    }
    context.Dr6 &= !DR6_OURS;
    if context.Dr6 & DR6_STEP != 0 {
        return EXCEPTION_CONTINUE_SEARCH;
    }
    EXCEPTION_CONTINUE_EXECUTION
}
