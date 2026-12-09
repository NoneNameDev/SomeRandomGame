//! Runtime debug and diagnostics tools exposed in the F10 `[Debug]` tab.
//!
//! Includes:
//! - Build-verified weather manager controls (Classic Weather Fix toggle and live
//!   inspection/override of weather state `{set, cycle, entry}` for build 1.0.2.1).
//! - Live memory and runtime actions (driver shader-cache working-set trim,
//!   performance overlay toggle, process memory readout).
//!
//! Every image patch compares the exact expected instruction bytes first;
//! unknown builds are left untouched.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// Weather manager image offsets (build 1.0.2.1).
const OFF_TYPES_COUNT: usize = 0x0ab4_6530; // u16: number of weather types
const OFF_STATE_SET: usize = 0x0ab4_6548; // u32: active cycle set
const OFF_STATE_CYCLE: usize = 0x0ab4_654c; // u32: active cycle
const OFF_STATE_ENTRY: usize = 0x0ab4_6550; // u32: active entry / type index
const MAX_CLASSIC_TYPES: u32 = 181;

/// Game clock (`CClock`) global offsets (build 1.0.2.1), verified via
/// `vmovups ymm1, [rip + disp32]` at `+0x158_128f` targeting `+0x0ab5_cdc0`.
const OFF_CLOCK_VERIFY: usize = 0x0158_128f;
const CLOCK_VERIFY_BYTES: [u8; 8] = [0xc5, 0xfc, 0x10, 0x0d, 0x29, 0xbb, 0x5d, 0x09];
const OFF_CLOCK_BASE: usize = 0x0ab5_cdc0;
const OFF_CLOCK_HOUR: usize = OFF_CLOCK_BASE + 0x10; // i32 (0..23)
const OFF_CLOCK_MIN: usize = OFF_CLOCK_BASE + 0x14; // i32 (0..59)
const OFF_CLOCK_SEC: usize = OFF_CLOCK_BASE + 0x18; // i32 (0..59)

/// Same-length instruction rewrite site for the Classic Weather Fix.
struct Site {
    at: usize,
    old: &'static str,
    new: &'static str,
}

/// Six coordinated sites that switch the weather manager from the stuck cycle
/// to walking all weather types on the game clock (`t * 67 % n`).
const CLASSIC_SITES: [Site; 6] = [
    Site {
        at: 0x158_1320,
        old: "488b1511525c09488d0c49448b4704488b4cca084b8d14800fb74cd110",
        new: "448b47046bc0430fb70d02525c0981f9b50000007605b9b50000006690",
    },
    Site {
        at: 0x158_13dd,
        old: "488b44d008428b0480",
        new: "4489c0660f1f440000",
    },
    Site {
        at: 0x237_0f00,
        old: "8b11488b052f567d08448b4104488d14524f8d0480488b54d0088b41084e8b4cc208420fb74cc210ffc831d2f7f1418b0491488d048048c1e004480305e7557d08c3",
        new: "8b41080fb70d26567d0881f9b50000007605b9b50000006bd14301d083e84331d2f7f189d0488d048048c1e004480305f4557d08c3cccccccccccccccccccccccccc",
    },
    Site {
        at: 0x5ea_b53a,
        old: "448b050fb0c904488b44d008428b0480",
        new: "8b0510b0c904662e0f1f840000000000",
    },
    Site {
        at: 0x237_1eec,
        old: "488b44d0088b0488",
        new: "89c8660f1f440000",
    },
    Site {
        at: 0x237_1f50,
        old: "488b44d0088b0c88",
        new: "89c9660f1f440000",
    },
];

struct ImageState {
    base: usize,
    size: usize,
    weather_supported: bool,
    clock_supported: bool,
    classic_weather: bool,
}

static IMAGE: Mutex<Option<ImageState>> = Mutex::new(None);
static FREEZE_TIME: AtomicBool = AtomicBool::new(false);
static FROZEN_HMS: Mutex<(i32, i32, i32)> = Mutex::new((12, 0, 0));
static FREEZE_THREAD_STARTED: std::sync::Once = std::sync::Once::new();

fn hex_bytes(hex: &str) -> Vec<u8> {
    (0..hex.len() / 2)
        .map(|i| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).expect("valid hex"))
        .collect()
}

fn bytes_match(base: usize, size: usize, at: usize, want: &[u8]) -> bool {
    if at.checked_add(want.len()).is_none_or(|end| end > size) {
        return false;
    }
    // SAFETY: range `[base + at, base + at + want.len())` is within the mapped title image.
    unsafe { std::slice::from_raw_parts((base + at) as *const u8, want.len()) == want }
}

/// Registers the mapped title image for runtime debug controls and applies
/// `LARP_WEATHER=classic` if requested in the environment.
pub fn init(base: usize, size: usize) {
    let weather_supported = size > OFF_STATE_ENTRY + 4
        && CLASSIC_SITES
            .iter()
            .all(|s| bytes_match(base, size, s.at, &hex_bytes(s.old)));
    let clock_supported =
        size > OFF_CLOCK_SEC + 4 && bytes_match(base, size, OFF_CLOCK_VERIFY, &CLOCK_VERIFY_BYTES);

    let mut guard = IMAGE.lock().unwrap_or_else(|e| e.into_inner());
    *guard = Some(ImageState {
        base,
        size,
        weather_supported,
        clock_supported,
        classic_weather: false,
    });
    drop(guard);

    if let Ok(mode) = std::env::var("LARP_WEATHER") {
        match mode.trim().to_ascii_lowercase().as_str() {
            "" | "off" | "0" => {}
            "classic" => match set_classic_weather(true) {
                Ok(msg) => println!("title patch    {msg}"),
                Err(msg) => println!("title patch    {msg}"),
            },
            other => {
                println!("title patch    LARP_WEATHER={other} is not known (off, classic)");
            }
        }
    }
}

/// Returns `(base, size, weather_supported)` if an image has been registered.
pub fn image_info() -> Option<(usize, usize, bool)> {
    let guard = IMAGE.lock().unwrap_or_else(|e| e.into_inner());
    guard.as_ref().map(|i| (i.base, i.size, i.weather_supported))
}

/// Whether the weather manager offsets match the loaded title build.
pub fn weather_supported() -> bool {
    let guard = IMAGE.lock().unwrap_or_else(|e| e.into_inner());
    guard.as_ref().is_some_and(|i| i.weather_supported)
}

/// Whether the Classic Weather Fix patch is currently active.
pub fn classic_weather_enabled() -> bool {
    let guard = IMAGE.lock().unwrap_or_else(|e| e.into_inner());
    guard.as_ref().is_some_and(|i| i.classic_weather)
}

/// Enables or disables the Classic Weather Fix patch at runtime.
pub fn set_classic_weather(enable: bool) -> Result<String, String> {
    let mut guard = IMAGE.lock().unwrap_or_else(|e| e.into_inner());
    let Some(img) = guard.as_mut() else {
        return Err("No title image registered.".into());
    };
    if !img.weather_supported {
        return Err("Classic Weather Fix unavailable: title bytes do not match build 1.0.2.1.".into());
    }
    if img.classic_weather == enable {
        return Ok(if enable {
            "Classic Weather Fix is already enabled.".into()
        } else {
            "Classic Weather Fix is already disabled.".into()
        });
    }

    let check_all = CLASSIC_SITES.iter().all(|s| {
        let expect = if enable { hex_bytes(s.old) } else { hex_bytes(s.new) };
        bytes_match(img.base, img.size, s.at, &expect)
    });
    if !check_all {
        return Err("Classic Weather Fix skipped: unexpected bytes at one or more sites.".into());
    }

    for site in &CLASSIC_SITES {
        let (expect, write) = if enable {
            (hex_bytes(site.old), hex_bytes(site.new))
        } else {
            (hex_bytes(site.new), hex_bytes(site.old))
        };
        // SAFETY: exact same-length whole-instruction replacement verified above.
        if let Err(e) = unsafe { larp_loader::patch(img.base + site.at, &expect, &write) } {
            return Err(format!("Weather patch failed at +{:#x}: {e}", site.at));
        }
    }

    img.classic_weather = enable;
    if enable {
        Ok("Classic Weather Fix enabled: weather now walks all weather types.".into())
    } else {
        Ok("Classic Weather Fix disabled: restored original weather cycle.".into())
    }
}

/// Live snapshot of the title's weather manager state.
#[derive(Debug, Clone, Copy)]
pub struct WeatherState {
    pub types_count: u16,
    pub set: u32,
    pub cycle: u32,
    pub entry: u32,
}

/// Reads the live weather manager globals if the build is supported.
pub fn read_weather() -> Option<WeatherState> {
    let guard = IMAGE.lock().unwrap_or_else(|e| e.into_inner());
    let img = guard.as_ref()?;
    if !img.weather_supported || img.size <= OFF_STATE_ENTRY + 4 {
        return None;
    }
    // SAFETY: offsets verified within mapped image for build 1.0.2.1.
    unsafe {
        let types_count = std::ptr::read_volatile((img.base + OFF_TYPES_COUNT) as *const u16);
        let set = std::ptr::read_volatile((img.base + OFF_STATE_SET) as *const u32);
        let cycle = std::ptr::read_volatile((img.base + OFF_STATE_CYCLE) as *const u32);
        let entry = std::ptr::read_volatile((img.base + OFF_STATE_ENTRY) as *const u32);
        Some(WeatherState {
            types_count,
            set,
            cycle,
            entry,
        })
    }
}

/// Steps the weather entry index by `delta` (wrapping within available types).
pub fn step_weather_entry(delta: i32) -> Result<u32, String> {
    let guard = IMAGE.lock().unwrap_or_else(|e| e.into_inner());
    let Some(img) = guard.as_ref() else {
        return Err("No title image registered.".into());
    };
    if !img.weather_supported {
        return Err("Weather state unavailable on this build.".into());
    }
    // SAFETY: aligned u16/u32 reads & write inside verified title globals.
    unsafe {
        let count = std::ptr::read_volatile((img.base + OFF_TYPES_COUNT) as *const u16) as u32;
        let limit = if count > 0 {
            count.min(MAX_CLASSIC_TYPES)
        } else {
            MAX_CLASSIC_TYPES
        };
        let cur = std::ptr::read_volatile((img.base + OFF_STATE_ENTRY) as *const u32);
        let next = ((cur as i64 + i64::from(delta)).rem_euclid(i64::from(limit))) as u32;
        std::ptr::write_volatile((img.base + OFF_STATE_ENTRY) as *mut u32, next);
        Ok(next)
    }
}

/// Steps the weather cycle index by `delta` (clamped to `0..=64`).
pub fn step_weather_cycle(delta: i32) -> Result<u32, String> {
    let guard = IMAGE.lock().unwrap_or_else(|e| e.into_inner());
    let Some(img) = guard.as_ref() else {
        return Err("No title image registered.".into());
    };
    if !img.weather_supported {
        return Err("Weather state unavailable on this build.".into());
    }
    // SAFETY: aligned u32 read & write inside verified title globals.
    unsafe {
        let cur = std::ptr::read_volatile((img.base + OFF_STATE_CYCLE) as *const u32);
        let next = (cur as i64 + i64::from(delta)).clamp(0, 64) as u32;
        std::ptr::write_volatile((img.base + OFF_STATE_CYCLE) as *mut u32, next);
        Ok(next)
    }
}

/// Steps the weather set index by `delta` (clamped to `0..=16`).
pub fn step_weather_set(delta: i32) -> Result<u32, String> {
    let guard = IMAGE.lock().unwrap_or_else(|e| e.into_inner());
    let Some(img) = guard.as_ref() else {
        return Err("No title image registered.".into());
    };
    if !img.weather_supported {
        return Err("Weather state unavailable on this build.".into());
    }
    // SAFETY: aligned u32 read & write inside verified title globals.
    unsafe {
        let cur = std::ptr::read_volatile((img.base + OFF_STATE_SET) as *const u32);
        let next = (cur as i64 + i64::from(delta)).clamp(0, 16) as u32;
        std::ptr::write_volatile((img.base + OFF_STATE_SET) as *mut u32, next);
        Ok(next)
    }
}

/// Returns current process RAM usage `(working_set_mb, private_commit_mb)`.
pub fn process_ram_mb() -> Option<(u64, u64)> {
    use windows_sys::Win32::System::ProcessStatus::{
        K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX,
    };
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    // SAFETY: zero-initialized Win32 struct with valid cb size.
    let mut counters: PROCESS_MEMORY_COUNTERS_EX = unsafe { std::mem::zeroed() };
    counters.cb = size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
    let ok = unsafe {
        K32GetProcessMemoryInfo(
            GetCurrentProcess(),
            (&mut counters as *mut PROCESS_MEMORY_COUNTERS_EX).cast(),
            counters.cb,
        )
    };
    if ok == 0 {
        return None;
    }
    Some((
        (counters.WorkingSetSize as u64) >> 20,
        (counters.PrivateUsage as u64) >> 20,
    ))
}

/// Whether the game clock (`CClock`) offsets match the loaded title build.
pub fn clock_supported() -> bool {
    let guard = IMAGE.lock().unwrap_or_else(|e| e.into_inner());
    guard.as_ref().is_some_and(|i| i.clock_supported)
}

/// Reads the live in-game time of day `(hour, minute, second)`.
pub fn read_clock() -> Option<(i32, i32, i32)> {
    let guard = IMAGE.lock().unwrap_or_else(|e| e.into_inner());
    let img = guard.as_ref()?;
    if !img.clock_supported || img.size <= OFF_CLOCK_SEC + 4 {
        return None;
    }
    // SAFETY: verified CClock offsets inside the mapped title image.
    unsafe {
        let h = std::ptr::read_volatile((img.base + OFF_CLOCK_HOUR) as *const i32).clamp(0, 23);
        let m = std::ptr::read_volatile((img.base + OFF_CLOCK_MIN) as *const i32).clamp(0, 59);
        let s = std::ptr::read_volatile((img.base + OFF_CLOCK_SEC) as *const i32).clamp(0, 59);
        Some((h, m, s))
    }
}

/// Writes the in-game time of day `(hour, minute, second)`.
pub fn set_clock_hms(hour: i32, minute: i32, second: i32) -> Result<(i32, i32, i32), String> {
    let h = hour.rem_euclid(24);
    let m = minute.rem_euclid(60);
    let s = second.rem_euclid(60);
    let guard = IMAGE.lock().unwrap_or_else(|e| e.into_inner());
    let Some(img) = guard.as_ref() else {
        return Err("No title image registered.".into());
    };
    if !img.clock_supported {
        return Err("Clock controls unavailable on this build.".into());
    }
    // SAFETY: aligned i32 writes into verified CClock globals.
    unsafe {
        std::ptr::write_volatile((img.base + OFF_CLOCK_HOUR) as *mut i32, h);
        std::ptr::write_volatile((img.base + OFF_CLOCK_MIN) as *mut i32, m);
        std::ptr::write_volatile((img.base + OFF_CLOCK_SEC) as *mut i32, s);
    }
    *FROZEN_HMS.lock().unwrap_or_else(|e| e.into_inner()) = (h, m, s);
    Ok((h, m, s))
}

/// Steps the in-game clock by `delta_minutes` (wrapping across 24 hours).
pub fn step_clock_minutes(delta_minutes: i32) -> Result<(i32, i32, i32), String> {
    let (h, m, _s) = read_clock().ok_or_else(|| "Clock controls unavailable on this build.".to_owned())?;
    let total = (h * 60 + m + delta_minutes).rem_euclid(24 * 60);
    set_clock_hms(total / 60, total % 60, 0)
}

/// Whether time-of-day freeze is currently active.
pub fn freeze_time_enabled() -> bool {
    FREEZE_TIME.load(Ordering::Relaxed)
}

/// Toggles time-of-day freeze at the current in-game time.
pub fn toggle_freeze_time() -> Result<bool, String> {
    if !clock_supported() {
        return Err("Clock controls unavailable on this build.".into());
    }
    let next = !FREEZE_TIME.load(Ordering::Relaxed);
    if next {
        if let Some(hms) = read_clock() {
            *FROZEN_HMS.lock().unwrap_or_else(|e| e.into_inner()) = hms;
        }
        FREEZE_THREAD_STARTED.call_once(|| {
            let _ = std::thread::Builder::new()
                .name("larp-clock-freeze".into())
                .spawn(|| loop {
                    std::thread::sleep(Duration::from_millis(50));
                    if !FREEZE_TIME.load(Ordering::Relaxed) {
                        continue;
                    }
                    let (h, m, s) = *FROZEN_HMS.lock().unwrap_or_else(|e| e.into_inner());
                    let base = {
                        let g = IMAGE.lock().unwrap_or_else(|e| e.into_inner());
                        g.as_ref().filter(|i| i.clock_supported).map(|i| i.base)
                    };
                    if let Some(base) = base {
                        // SAFETY: aligned i32 writes inside verified CClock globals.
                        unsafe {
                            std::ptr::write_volatile((base + OFF_CLOCK_HOUR) as *mut i32, h);
                            std::ptr::write_volatile((base + OFF_CLOCK_MIN) as *mut i32, m);
                            std::ptr::write_volatile((base + OFF_CLOCK_SEC) as *mut i32, s);
                        }
                    }
                });
        });
    }
    FREEZE_TIME.store(next, Ordering::Relaxed);
    Ok(next)
}

/// Player cash, two-level pointer chains (build 1.0.2.1, found with `bin\scan.ps1`):
/// `[[base + rva] + off1] + off2 -> i32`. The first chain that resolves is used.
const CASH_CHAINS: [(usize, usize, usize); 2] = [(0x098c_26d0, 0x280, 0xe7b8), (0x098c_26f8, 0x250, 0xe7b8)];

/// The most cash the game shows.
pub const CASH_MAX: i32 = 999_999_999;

/// Reads `T` at `at` in this process, or `None` where the memory is not readable: a pointer of a
/// chain read before the game set it up (menus, loading) gives nothing instead of a fault.
pub(crate) fn read_checked<T: Copy>(at: usize) -> Option<T> {
    use windows_sys::Win32::System::Diagnostics::Debug::ReadProcessMemory;
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    if at < 0x1_0000 {
        return None;
    }
    let mut out = std::mem::MaybeUninit::<T>::uninit();
    let mut read = 0usize;
    // SAFETY: a read of our own process into a local of the size asked; the system checks the source.
    let ok = unsafe {
        ReadProcessMemory(GetCurrentProcess(), at as *const _, out.as_mut_ptr().cast(), size_of::<T>(), &mut read)
    };
    // SAFETY: the system wrote all `size_of::<T>()` bytes when it says so.
    (ok != 0 && read == size_of::<T>()).then(|| unsafe { out.assume_init() })
}

/// A pointer read from a chain: inside user space and aligned.
fn ptr_ok(p: usize) -> bool {
    (0x1_0000..0x7fff_ffff_0000).contains(&p) && p & 7 == 0
}

/// The live player cash (`*mut i32`) on build 1.0.2.1, once the game has set it up.
fn resolve_cash_ptr() -> Option<*mut i32> {
    let (base, size) = {
        let guard = IMAGE.lock().unwrap_or_else(|e| e.into_inner());
        let img = guard.as_ref()?;
        if !img.clock_supported {
            return None;
        }
        (img.base, img.size)
    };
    CASH_CHAINS.iter().find_map(|&(rva, off1, off2)| {
        if rva + 8 > size {
            return None;
        }
        let p1 = read_checked::<usize>(base + rva).filter(|&p| ptr_ok(p))?;
        let p2 = read_checked::<usize>(p1 + off1).filter(|&p| ptr_ok(p))?;
        let cash = p2 + off2;
        read_checked::<i32>(cash)?;
        Some(cash as *mut i32)
    })
}

/// The player's cash, if the game has it set up.
pub fn read_cash() -> Option<i32> {
    read_checked::<i32>(resolve_cash_ptr()? as usize)
}

/// Where each cash chain stops, for the log: the chain's static, what was read at each hop.
fn log_cash_chains() {
    let Some((base, _, _)) = image_info() else { return };
    for &(rva, off1, off2) in &CASH_CHAINS {
        let p1 = read_checked::<usize>(base + rva);
        let p2 = p1.filter(|&p| ptr_ok(p)).and_then(|p| read_checked::<usize>(p + off1));
        let cash = p2.filter(|&p| ptr_ok(p)).and_then(|p| read_checked::<i32>(p + off2));
        tracing::info!(
            chain = format_args!("[[+{rva:#x}]+{off1:#x}]+{off2:#x}"),
            p1 = ?p1.map(|p| format!("{p:#x}")),
            p2 = ?p2.map(|p| format!("{p:#x}")),
            cash = ?cash,
            "test tools: cash chain"
        );
    }
}

/// Sets the player's cash to `value` (clamped to `0..=CASH_MAX`): the value now.
pub fn set_cash(value: i64) -> Result<i32, String> {
    let Some(ptr) = resolve_cash_ptr() else {
        log_cash_chains();
        return Err("Cash not found: enter gameplay first (build 1.0.2.1 only); the chains are in the log.".into());
    };
    let next = value.clamp(0, i64::from(CASH_MAX)) as i32;
    // SAFETY: an aligned i32 of the player's state, read just now through the checked chain.
    unsafe { std::ptr::write_volatile(ptr, next) };
    Ok(next)
}

/// Adds `delta` to the player's cash (clamped): the value now.
pub fn add_cash(delta: i64) -> Result<i32, String> {
    let Some(now) = read_cash() else {
        log_cash_chains();
        return Err("Cash not found: enter gameplay first (build 1.0.2.1 only); the chains are in the log.".into());
    };
    set_cash(i64::from(now) + delta)
}

/// Test tooling, step 1 towards giving weapons and spawning vehicles: the game's script functions
/// ("natives") are reached through a table the game fills at its start, in its own memory, not in the
/// image (no table nor registration pattern was found in the file). This scans the process's committed
/// writable memory for long runs of pointers into the game's code, the shapes such a table takes: a
/// run of code pointers (stride 8), or of (64-bit hash, code pointer) pairs (stride 16, either order).
/// Read only; on a thread of its own; the runs found go to `logs\native-scan.txt` and the log.
pub fn scan_native_tables() -> Result<String, String> {
    use std::sync::atomic::AtomicBool;
    static RUNNING: AtomicBool = AtomicBool::new(false);
    let (base, size) = {
        let guard = IMAGE.lock().unwrap_or_else(|e| e.into_inner());
        let img = guard.as_ref().ok_or("The game's image is not known yet.")?;
        (img.base, img.size)
    };
    let (text_from, text_to) = code_range(base, size).ok_or("The game's code section was not found in its image.")?;
    if RUNNING.swap(true, Ordering::AcqRel) {
        return Err("A scan is running already: it ends in native-scan.txt in the logs folder.".into());
    }
    let path = scan_path();
    tracing::info!(
        file = %path.display(),
        code = format_args!("{text_from:#x}..{text_to:#x}"),
        "test tools: script table scan begun"
    );
    std::thread::Builder::new()
        .name("larp-native-scan".into())
        .spawn(move || {
            let began = std::time::Instant::now();
            let text = scan_runs(base, text_from, text_to);
            let written = std::fs::write(&path, &text);
            tracing::info!(
                ms = began.elapsed().as_millis() as u64,
                file = %path.display(),
                error = ?written.err(),
                "test tools: script table scan done; {}",
                text.lines().next().unwrap_or("")
            );
            RUNNING.store(false, Ordering::Release);
        })
        .map_err(|e| format!("No thread for the scan: {e}"))?;
    Ok("Script table scan started: it reads all of the game's memory (up to a minute), then native-scan.txt in the logs folder."
        .into())
}

/// The `logs` folder beside the launcher's (`bin\larp.exe` -> `logs`), whatever the working folder is;
/// the working folder's `logs` where the program's own path is not known.
pub(crate) fn logs_dir() -> std::path::PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|exe| Some(exe.parent()?.parent()?.join("logs")))
        .filter(|dir| dir.is_dir())
        .unwrap_or_else(|| std::path::PathBuf::from("logs"))
}

/// `native-scan.txt` in [`logs_dir`].
fn scan_path() -> std::path::PathBuf {
    logs_dir().join("native-scan.txt")
}

/// The game's code section `[from, to)` as addresses, from the image's own headers.
fn code_range(base: usize, size: usize) -> Option<(usize, usize)> {
    let pe = read_checked::<u32>(base + 0x3c)? as usize;
    let sections = read_checked::<u16>(base + pe + 6)? as usize;
    let optional = read_checked::<u16>(base + pe + 20)? as usize;
    let first = base + pe + 24 + optional;
    (0..sections).find_map(|i| {
        let at = first + i * 40;
        let name = read_checked::<[u8; 8]>(at)?;
        let vsize = read_checked::<u32>(at + 8)? as usize;
        let va = read_checked::<u32>(at + 12)? as usize;
        (name.starts_with(b".text") && va + vsize <= size).then_some((base + va, base + va + vsize))
    })
}

/// Walks the committed writable regions and lists the runs (the module text above).
fn scan_runs(base: usize, text_from: usize, text_to: usize) -> String {
    use windows_sys::Win32::System::Memory::{
        MEM_COMMIT, MEMORY_BASIC_INFORMATION, PAGE_EXECUTE_READWRITE, PAGE_READWRITE, PAGE_WRITECOPY, VirtualQuery,
    };
    const MIN_PTRS: usize = 800;
    const MIN_PAIRS: usize = 400;
    let code = |v: u64| (text_from as u64..text_to as u64).contains(&v);
    let mut runs: Vec<(usize, usize, usize, usize)> = Vec::new(); // (address, stride, pointer offset, count)
    // Short runs of code pointers (3 to 32 long): how many of each length, and per 64 KiB of memory
    // how many of 5 to 16 (the blocks a table of script functions in buckets is made of: a handful
    // of handlers, then their hashes).
    let mut lengths = [0u64; 33];
    let mut blocks: std::collections::BTreeMap<usize, (u32, [u32; 17])> = std::collections::BTreeMap::new();
    let mut scanned = 0usize;
    let mut at = 0x1_0000usize;
    while at < 0x7fff_ffff_0000 {
        let mut info: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
        // SAFETY: a query of our own address space into a local.
        if unsafe { VirtualQuery(at as *const _, &mut info, size_of::<MEMORY_BASIC_INFORMATION>()) } == 0 {
            break;
        }
        let from = info.BaseAddress as usize;
        let len = info.RegionSize;
        let writable = info.Protect & (PAGE_READWRITE | PAGE_WRITECOPY | PAGE_EXECUTE_READWRITE) != 0;
        // In pieces of at most 256 MB, each copied with `ReadProcessMemory`: a region the game lets go
        // of meanwhile ends the piece instead of faulting (a table is far smaller than a piece).
        const PIECE: usize = 256 << 20;
        let mut piece_at = from;
        let piece_end = from + len;
        let mut buffer: Vec<u64> = Vec::new();
        while info.State == MEM_COMMIT && writable && info.Protect & 0x100 == 0 && piece_at < piece_end {
            let take = (piece_end - piece_at).min(PIECE);
            let from = piece_at;
            piece_at += take;
            buffer.resize(take / 8, 0);
            let mut read = 0usize;
            // SAFETY: a read of our own process into a buffer of `take` bytes.
            let ok = unsafe {
                use windows_sys::Win32::System::Diagnostics::Debug::ReadProcessMemory;
                use windows_sys::Win32::System::Threading::GetCurrentProcess;
                ReadProcessMemory(GetCurrentProcess(), from as *const _, buffer.as_mut_ptr().cast(), take, &mut read)
            };
            if ok == 0 && read == 0 {
                break;
            }
            let words = read / 8;
            if (scanned + read) >> 32 != scanned >> 32 {
                tracing::info!(gb = (scanned + read) >> 30, runs = runs.len(), "test tools: script table scan under way");
            }
            scanned += read;
            let w = &buffer[..words];
            // Stride 8: code pointers one after another.
            let mut i = 0;
            while i < words {
                let mut j = i;
                while j < words && code(w[j]) {
                    j += 1;
                }
                let n = j - i;
                if n >= MIN_PTRS {
                    runs.push((from + i * 8, 8, 0, n));
                }
                if (3..=32).contains(&n) {
                    lengths[n] += 1;
                    if (5..=16).contains(&n) {
                        let b = blocks.entry((from + i * 8) >> 16).or_insert((0, [0; 17]));
                        b.0 += 1;
                        b.1[n] += 1;
                    }
                }
                i = j + 1;
            }
            // Stride 16: (hash, pointer) or (pointer, hash) pairs.
            for po in 0..2 {
                for phase in 0..2 {
                    let mut i = phase;
                    while i + 1 < words {
                        let mut j = i;
                        while j + 1 < words && code(w[j + po]) && !code(w[j + 1 - po]) && w[j + 1 - po] > 0xffff_ffff {
                            j += 2;
                        }
                        if (j - i) / 2 >= MIN_PAIRS {
                            runs.push((from + i * 8, 16, po * 8, (j - i) / 2));
                        }
                        i = j + 2;
                    }
                }
            }
        }
        at = from.saturating_add(len.max(0x1000));
    }
    runs.sort_by(|a, b| b.3.cmp(&a.3));
    let mut out = format!(
        "{} runs found in {} MB of writable memory; image base {base:#x}, code {text_from:#x}..{text_to:#x}\n",
        runs.len(),
        scanned >> 20
    );
    out.push_str("\nshort runs of code pointers by length:");
    for (n, &c) in lengths.iter().enumerate().filter(|(_, c)| **c != 0) {
        out.push_str(&format!(" {n}:{c}"));
    }
    out.push('\n');
    // The 64 KiB stretches densest in blocks of 5 to 16, with one of them dumped as words.
    let mut dense: Vec<(usize, u32, [u32; 17])> = blocks.into_iter().map(|(k, (c, by))| (k << 16, c, by)).collect();
    dense.sort_by(|a, b| b.1.cmp(&a.1));
    for &(at, count, by) in dense.iter().take(12) {
        let top = (5..=16).max_by_key(|&n| by[n]).unwrap_or(7);
        out.push_str(&format!(
            "\nblocks at {at:#x}..+64K: {count} runs of 5-16 code pointers, most of length {top} ({})\n",
            by[top]
        ));
    }
    if let Some(&(at, ..)) = dense.first() {
        out.push_str(&format!("\nwords of the densest stretch from {at:#x} (code pointers as rva):\n"));
        for k in 0..512 {
            let a = at + k * 8;
            let Some(v) = read_checked::<u64>(a) else { break };
            if code(v) {
                out.push_str(&format!("{a:#x} rva {:#x}\n", v as usize - base));
            } else {
                out.push_str(&format!("{a:#x} {v:016x}\n"));
            }
        }
    }
    for &(address, stride, po, count) in runs.iter().take(16) {
        out.push_str(&format!(
            "\nrun at {address:#x}: {count} entries, stride {stride}, pointer at +{po}\n"
        ));
        for k in 0..count.min(4096) {
            let e = address + k * stride;
            let Some(ptr) = read_checked::<u64>(e + po) else { break };
            if stride == 16 {
                let hash = read_checked::<u64>(e + 8 - po).unwrap_or(0);
                out.push_str(&format!("{k:5} {hash:016x} rva {:#x}\n", ptr as usize - base));
            } else {
                out.push_str(&format!("{k:5} rva {:#x}\n", ptr as usize - base));
            }
        }
    }
    out
}
