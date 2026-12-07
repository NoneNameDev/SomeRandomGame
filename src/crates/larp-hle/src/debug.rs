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

/// Player cash 2-level pointer chains (build 1.0.2.1):
/// `[[base + rva] + off1] + off2 -> i32`.
const CASH_CHAINS: [(usize, usize, usize); 2] = [
    (0x098c_26d0, 0x280, 0xe7b8),
    (0x098c_26f8, 0x250, 0xe7b8),
];

fn ptr_ok(p: usize) -> bool {
    p >= 0x1_0000 && p < 0x7fff_ffff_0000 && (p & 7) == 0
}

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

/// Resolves the live player cash pointer (`*mut i32`) on build 1.0.2.1.
fn resolve_cash_ptr() -> Option<*mut i32> {
    let guard = IMAGE.lock().unwrap_or_else(|e| e.into_inner());
    let img = guard.as_ref()?;
    if !img.clock_supported {
        return None;
    }
    let base = img.base;
    let size = img.size;
    drop(guard);

    for &(rva, off1, off2) in &CASH_CHAINS {
        if rva + 8 > size {
            continue;
        }
        // SAFETY: verified build 1.0.2.1 static pointer chain; each hop checked with `ptr_ok`.
        unsafe {
            let p1 = std::ptr::read_volatile((base + rva) as *const usize);
            if !ptr_ok(p1) {
                continue;
            }
            let p2 = std::ptr::read_volatile((p1 + off1) as *const usize);
            if !ptr_ok(p2) {
                continue;
            }
            return Some((p2 + off2) as *mut i32);
        }
    }
    None
}

/// Reads current player cash if available.
pub fn read_cash() -> Option<i32> {
    let ptr = resolve_cash_ptr()?;
    // SAFETY: validated 2-level pointer chain for build 1.0.2.1.
    Some(unsafe { std::ptr::read_volatile(ptr) })
}

/// Adds `delta` to current player cash (clamped to `0..=999_999_999`).
pub fn add_cash(delta: i32) -> Result<i32, String> {
    let Some(ptr) = resolve_cash_ptr() else {
        return Err("Cash pointer not ready yet (enter gameplay first).".into());
    };
    // SAFETY: validated aligned i32 pointer inside live player state.
    unsafe {
        let cur = std::ptr::read_volatile(ptr);
        let next = cur.saturating_add(delta).clamp(0, 999_999_999);
        std::ptr::write_volatile(ptr, next);
        Ok(next)
    }
}
