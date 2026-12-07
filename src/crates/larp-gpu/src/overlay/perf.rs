//! The performance panel, in the output's top left corner
//! ([`super::show_in_corner`]): the title's frame rate and frame time over
//! the last second (with the rate frame generation presents at, while it
//! runs, in brackets after the title's) and a graph of the last frames'
//! times, the same pair
//! for the slowest hundredth and thousandth of the last minute's frames and
//! for its longest frame, how busy the card is and what a frame copies, the
//! process's and the card's memory (the card's as use / the limit of the
//! kept textures / budget), what of the card's memory each of the layer's
//! pools holds (`crate::hostmem`), and the host pipelines made and being
//! made. Toggled with F9 (`larp_hle`'s
//! gameinput), shown from the start with `LARP_PERF_OVERLAY=1`. The
//! settings menu, in the middle, shows beside it.
//!
//! Hidden, a present reads one atomic here. Shown, each of the title's
//! frames at the host's present notes its time ([`frame`]), and four times a
//! second the panel is made anew from counts kept elsewhere: atomics, the
//! frame line's per-second figures ([`second`]) and the system's memory
//! queries; no lock of the submission path is taken.

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

/// Toggles of the panel so far, odd while it shows; [`UNREAD`] until the
/// environment was read.
static TOGGLES: AtomicU32 = AtomicU32::new(UNREAD);
const UNREAD: u32 = u32::MAX;

/// [`TOGGLES`], read from the environment the first time.
fn toggles() -> u32 {
    let t = TOGGLES.load(Ordering::Acquire);
    if t != UNREAD {
        return t;
    }
    let on = std::env::var("LARP_PERF_OVERLAY").is_ok_and(|v| !matches!(v.trim(), "" | "0"));
    let _ = TOGGLES.compare_exchange(UNREAD, u32::from(on), Ordering::AcqRel, Ordering::Acquire);
    TOGGLES.load(Ordering::Acquire)
}

/// Shows the panel if it is hidden, hides it if it shows.
pub fn toggle() {
    toggles();
    // Under the sampler's lock, so that a panel being made as it is hidden
    // is not shown after.
    let _sampler = sampler::lock();
    if TOGGLES.fetch_add(1, Ordering::AcqRel).wrapping_add(1) % 2 == 0 {
        super::hide_corner();
    }
}

/// Whether the performance overlay panel is currently visible.
pub fn shown() -> bool {
    toggles() % 2 == 1
}

/// Swap chain presents so far, on either path (the title's frames, and
/// frame generation's own with them).
static PRESENTS: AtomicU64 = AtomicU64::new(0);

/// A swap chain present was made.
pub(crate) fn presented() {
    PRESENTS.fetch_add(1, Ordering::Relaxed);
}

/// Frames shown by a present beyond the one it was given: those Streamline's
/// frame generation adds to it.
pub(crate) fn presented_more(n: u64) {
    PRESENTS.fetch_add(n, Ordering::Relaxed);
}

/// The frame line's figures of its last second, as f32 bits (NaN before
/// the first): the card's busy share in percent, and the megabytes of title
/// memory a frame copied.
static BUSY: AtomicU32 = AtomicU32::new(u32::MAX);
static COPIED: AtomicU32 = AtomicU32::new(u32::MAX);

/// The frame line's figures of the second just counted (`host`'s meter).
pub(crate) fn second(busy_percent: f64, copied_mb: f64) {
    BUSY.store((busy_percent as f32).to_bits(), Ordering::Relaxed);
    COPIED.store((copied_mb as f32).to_bits(), Ordering::Relaxed);
}

/// Last known back-buffer output dimensions packed as `(width << 32) | height`.
static OUTPUT_SIZE: AtomicU64 = AtomicU64::new(0);

pub(crate) fn set_output_size(width: u32, height: u32) {
    OUTPUT_SIZE.store((u64::from(width) << 32) | u64::from(height), Ordering::Relaxed);
}

pub(crate) use sampler::frame;

mod sysinfo {
    use std::sync::OnceLock;
    use std::time::Instant;

    pub(super) struct SystemInfo {
        pub(super) gpu: String,
        pub(super) cpu: String,
        pub(super) total_ram: u64,
        pub(super) logical_cores: usize,
        pub(super) target_res: Option<String>,
        pub(super) session_start: Instant,
    }

    /// Total kernel + user CPU time consumed by this process, in 100-ns ticks.
    pub(super) fn process_cpu_100ns() -> Option<u64> {
        use windows_sys::Win32::Foundation::FILETIME;
        use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
        let mut creation = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
        let mut exit = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
        let mut kernel = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
        let mut user = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
        // SAFETY: valid current process pseudo-handle and stack FILETIME pointers.
        let ok = unsafe { GetProcessTimes(GetCurrentProcess(), &mut creation, &mut exit, &mut kernel, &mut user) };
        if ok == 0 {
            return None;
        }
        let to_u64 = |ft: FILETIME| (u64::from(ft.dwHighDateTime) << 32) | u64::from(ft.dwLowDateTime);
        Some(to_u64(kernel).saturating_add(to_u64(user)))
    }

    /// Process RAM usage: `(working_set_bytes, private_commit_bytes)`.
    pub(super) fn process_ram_bytes() -> Option<(u64, u64)> {
        use windows_sys::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX};
        use windows_sys::Win32::System::Threading::GetCurrentProcess;
        let mut counters: PROCESS_MEMORY_COUNTERS_EX = unsafe { std::mem::zeroed() };
        counters.cb = size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
        // SAFETY: valid current process pseudo-handle and sized PROCESS_MEMORY_COUNTERS_EX.
        let ok = unsafe {
            K32GetProcessMemoryInfo(
                GetCurrentProcess(),
                (&mut counters as *mut PROCESS_MEMORY_COUNTERS_EX).cast(),
                counters.cb,
            )
        };
        if ok != 0 {
            Some((counters.WorkingSetSize as u64, counters.PrivateUsage as u64))
        } else {
            None
        }
    }

    fn clean_spaces(s: &str) -> String {
        s.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    fn shorten_gpu(raw: &str, vram_bytes: u64) -> String {
        let mut s = raw
            .replace("(R)", "")
            .replace("(TM)", "")
            .replace("Graphics", "")
            .replace("Series", "");
        s = clean_spaces(&s);
        let gb = ((vram_bytes as f64) / f64::from(1u32 << 30)).round() as u64;
        let suffix = if gb > 0 { format!(" ({gb} GB)") } else { String::new() };
        let max_name = 30usize.saturating_sub(suffix.len());
        if s.chars().count() > max_name {
            for prefix in ["NVIDIA GeForce ", "AMD Radeon ", "Intel Arc ", "Intel "] {
                if let Some(rest) = s.strip_prefix(prefix) {
                    s = rest.to_string();
                    break;
                }
            }
        }
        let trimmed: String = s.chars().take(max_name).collect();
        format!("{}{suffix}", trimmed.trim_end())
    }

    fn cpu_brand() -> String {
        #[cfg(target_arch = "x86_64")]
        let raw = {
            let max_ext = std::arch::x86_64::__cpuid(0x8000_0000).eax;
            if max_ext >= 0x8000_0004 {
                let mut bytes = [0u8; 48];
                for (i, leaf) in [0x8000_0002u32, 0x8000_0003, 0x8000_0004].into_iter().enumerate() {
                    let r = std::arch::x86_64::__cpuid(leaf);
                    let dst = &mut bytes[i * 16..(i + 1) * 16];
                    dst[0..4].copy_from_slice(&r.eax.to_le_bytes());
                    dst[4..8].copy_from_slice(&r.ebx.to_le_bytes());
                    dst[8..12].copy_from_slice(&r.ecx.to_le_bytes());
                    dst[12..16].copy_from_slice(&r.edx.to_le_bytes());
                }
                let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
                String::from_utf8_lossy(&bytes[..end]).into_owned()
            } else {
                String::from("x86_64 CPU")
            }
        };
        #[cfg(not(target_arch = "x86_64"))]
        let raw = String::from("CPU");

        let mut s = raw
            .replace("(R)", "")
            .replace("(TM)", "")
            .replace("Processor", "")
            .replace("CPU", "");
        if let Some(idx) = s.find(" @ ") {
            s.truncate(idx);
        }
        if let Some(idx) = s.find(" with ") {
            s.truncate(idx);
        }
        s = s
            .split_whitespace()
            .filter(|w| !w.ends_with("-Core") && *w != "Core")
            .collect::<Vec<_>>()
            .join(" ");
        let threads = std::thread::available_parallelism().map_or(0, |n| n.get());
        let suffix = if threads > 0 { format!(" ({threads}T)") } else { String::new() };
        let max_name = 30usize.saturating_sub(suffix.len());
        if s.chars().count() > max_name {
            for prefix in ["AMD ", "Intel "] {
                if let Some(rest) = s.strip_prefix(prefix) {
                    s = rest.to_string();
                    break;
                }
            }
        }
        let trimmed: String = s.chars().take(max_name).collect();
        format!("{}{suffix}", trimmed.trim_end())
    }

    fn total_physical_ram() -> u64 {
        use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
        let mut status = MEMORYSTATUSEX {
            dwLength: size_of::<MEMORYSTATUSEX>() as u32,
            ..unsafe { std::mem::zeroed() }
        };
        // SAFETY: properly sized MEMORYSTATUSEX out-pointer.
        let ok = unsafe { GlobalMemoryStatusEx(&mut status) };
        if ok != 0 { status.ullTotalPhys } else { 0 }
    }

    pub(super) fn get() -> &'static SystemInfo {
        static INFO: OnceLock<SystemInfo> = OnceLock::new();
        INFO.get_or_init(|| {
            let gpu = crate::host::host()
                .and_then(|h| h.adapter_info())
                .map(|(name, vram)| shorten_gpu(&name, vram))
                .unwrap_or_else(|| String::from("Unknown GPU"));
            let target_res = std::env::var("LARP_RESOLUTION")
                .ok()
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty() && !v.eq_ignore_ascii_case("default"));
            SystemInfo {
                gpu,
                cpu: cpu_brand(),
                total_ram: total_physical_ram(),
                logical_cores: std::thread::available_parallelism().map_or(1, |n| n.get()).max(1),
                target_res,
                session_start: Instant::now(),
            }
        })
    }
}

mod sampler {
    use std::collections::VecDeque;
    use std::sync::{Mutex, MutexGuard};
    use std::time::{Duration, Instant};

    use super::super::{Band, Panel, Row, Span, Tone};
    use crate::hostmem::{Place, Pool};
    use super::{BUSY, COPIED, OUTPUT_SIZE, Ordering, PRESENTS, TOGGLES, sysinfo, toggles};

    /// The panel's width in characters. The graph has a bar for each three
    /// pixels of it before scaling ([`GRAPH`] frames).
    const COLUMNS: u16 = 38;
    const GRAPH: usize = COLUMNS as usize * 4;
    /// How often the panel is made anew.
    const REFRESH: Duration = Duration::from_millis(250);
    /// The frames the rate and the time are of: the last second's.
    const RATE_OVER_MS: f32 = 1000.0;
    /// The frames the lows and the longest frame are of: the last minute's.
    const LOWS_OVER_MS: f32 = 60_000.0;
    /// The lows have a figure from this many frames on.
    const LOWS_LEAST: usize = 100;
    /// The samples of the presents' count the presented rate is over (the
    /// last second's, at [`REFRESH`]).
    const PRESENT_SAMPLES: usize = 5;

    /// What the panel is made from, kept while it shows.
    pub(super) struct Sampler {
        /// The [`TOGGLES`] it was started at: shown again, it starts anew.
        toggles: u32,
        last: Instant,
        /// The last frames' times, milliseconds, oldest first.
        times: VecDeque<f32>,
        /// The times of the last [`LOWS_OVER_MS`] of frames, oldest first,
        /// and their sum.
        minute: VecDeque<f32>,
        minute_ms: f32,
        refreshed: Option<Instant>,
        /// The presents' count at the last refreshes, oldest first.
        presents: VecDeque<(Instant, u64)>,
        /// Previous `(wall_time, process_cpu_100ns)` for CPU % calculation.
        cpu_prev: Option<(Instant, u64)>,
        /// Smoothed process CPU utilization (0..100%).
        cpu_pct: f32,
    }

    static SAMPLER: Mutex<Option<Sampler>> = Mutex::new(None);

    pub(super) fn lock() -> MutexGuard<'static, Option<Sampler>> {
        SAMPLER.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// One of the title's frames reached the host's present (on either
    /// path).
    pub(crate) fn frame() {
        if toggles() % 2 == 0 {
            return;
        }
        let mut held = lock();
        let t = TOGGLES.load(Ordering::Acquire);
        if t % 2 == 0 {
            return;
        }
        let now = Instant::now();
        if held.as_ref().is_none_or(|s| s.toggles != t) {
            *held = Some(Sampler {
                toggles: t,
                last: now,
                times: VecDeque::with_capacity(GRAPH + 1),
                minute: VecDeque::new(),
                minute_ms: 0.0,
                refreshed: None,
                presents: VecDeque::with_capacity(PRESENT_SAMPLES + 1),
                cpu_prev: sysinfo::process_cpu_100ns().map(|c| (now, c)),
                cpu_pct: 0.0,
            });
        }
        let s = held.as_mut().expect("made above");
        if s.refreshed.is_some() {
            let ms = now.duration_since(s.last).as_secs_f32() * 1000.0;
            s.times.push_back(ms);
            if s.times.len() > GRAPH {
                s.times.pop_front();
            }
            s.minute.push_back(ms);
            s.minute_ms += ms;
            while s.minute.len() > 1 && s.minute_ms - s.minute[0] >= LOWS_OVER_MS {
                s.minute_ms -= s.minute.pop_front().unwrap_or(0.0);
            }
        }
        s.last = now;
        if s.refreshed.is_some_and(|at| now.duration_since(at) < REFRESH) {
            return;
        }
        s.refreshed = Some(now);
        if let Some(cpu_now) = sysinfo::process_cpu_100ns() {
            if let Some((prev_t, prev_c)) = s.cpu_prev {
                let wall_100ns = now.duration_since(prev_t).as_secs_f64() * 1e7;
                let cores = sysinfo::get().logical_cores as f64;
                if wall_100ns > 1.0 {
                    let raw = (cpu_now.saturating_sub(prev_c) as f64 / (wall_100ns * cores) * 100.0).clamp(0.0, 100.0) as f32;
                    s.cpu_pct = if s.cpu_pct == 0.0 { raw } else { s.cpu_pct * 0.5 + raw * 0.5 };
                }
            }
            s.cpu_prev = Some((now, cpu_now));
        }
        s.presents.push_back((now, PRESENTS.load(Ordering::Relaxed)));
        if s.presents.len() > PRESENT_SAMPLES {
            s.presents.pop_front();
        }
        super::super::show_in_corner(s.panel());
    }

    fn span(column: u16, text: impl Into<String>, tone: Tone) -> Span {
        Span {
            column,
            text: text.into(),
            tone,
        }
    }

    /// A span that ends at the panel's right edge.
    fn right(text: impl Into<String>, tone: Tone) -> Span {
        let text = text.into();
        span(COLUMNS.saturating_sub(text.chars().count() as u16), text, tone)
    }

    /// A row of a label at the left and its value at the right.
    fn line(label: &str, value: impl Into<String>, tone: Tone) -> Row {
        Row {
            band: Band::Plain,
            spans: vec![span(0, label, Tone::Dim), right(value, tone)],
        }
    }

    /// A frame time as the rate it makes and itself, in the columns every
    /// such row shares: "<rate> fps  <time> ms", the time with a decimal
    /// under 100 ms.
    fn rate_and_time(ms: f32) -> String {
        let time = if ms < 99.95 { format!("{ms:.1}") } else { format!("{ms:.0}") };
        format!("{:>3.0} fps {time:>6} ms", 1000.0 / ms.max(0.001))
    }

    fn gb(bytes: u64) -> f64 {
        bytes as f64 / f64::from(1u32 << 30)
    }

    /// A size as the pools' rows give it: GB with a decimal from 1 GB on,
    /// else MB.
    fn size(bytes: u64) -> String {
        if bytes >= 1 << 30 { format!("{:.1} GB", gb(bytes)) } else { format!("{} MB", bytes >> 20) }
    }

    /// A pool's colour, distinct from the others' on the panel's dark
    /// ground.
    fn colour(pool: Pool) -> [u8; 3] {
        match pool {
            Pool::Streamed => [86, 156, 255],
            Pool::Textures => [255, 146, 72],
            Pool::Copies => [96, 206, 124],
            Pool::FedHeap => [236, 206, 76],
            Pool::Geometry => [184, 124, 255],
            Pool::RayTracing => [255, 98, 124],
            Pool::Bind => [80, 214, 214],
            Pool::FrameGen => [244, 124, 206],
            Pool::Sharpen => [140, 232, 176],
            Pool::Upload => [168, 196, 92],
            Pool::ReadBack => [204, 164, 126],
            Pool::Diagnostics => [164, 164, 196],
            Pool::AliasPool => [226, 232, 120],
        }
    }

    /// Accent palette for the Nikz build HUD.
    const BRAND_CYAN: [u8; 3] = [104, 204, 255];
    const GENERATED: [u8; 3] = [116, 232, 152];
    const LOAD_OK: [u8; 3] = [108, 218, 148];
    const LOAD_WARN: [u8; 3] = [255, 198, 88];
    const LOAD_HIGH: [u8; 3] = [255, 106, 122];
    const RAM_COLOR: [u8; 3] = [132, 178, 255];

    fn load_colour(pct: f32) -> [u8; 3] {
        if pct >= 85.0 {
            LOAD_HIGH
        } else if pct >= 60.0 {
            LOAD_WARN
        } else {
            LOAD_OK
        }
    }

    fn pct_meter(pct: f32, colour: [u8; 3]) -> Row {
        let filled = ((pct.clamp(0.0, 100.0) / 100.0) * f32::from(u16::MAX)) as u16;
        Row {
            band: Band::Meter { parts: vec![(filled, colour)], mark: None, thick: 3 },
            spans: Vec::new(),
        }
    }

    fn format_session(d: Duration) -> String {
        let secs = d.as_secs();
        let h = secs / 3600;
        let m = (secs % 3600) / 60;
        let s = secs % 60;
        format!("{h:02}:{m:02}:{s:02}")
    }

    /// The free space of the layer's heaps, what is under [`ROW_LEAST`]
    /// together, and the card's memory no pool names.
    const FREE: [u8; 3] = [112, 132, 162];
    const OTHER: [u8; 3] = [136, 140, 150];
    const UNNAMED: [u8; 3] = [84, 92, 110];

    /// A pool with less than this on the card has no row of its own.
    const ROW_LEAST: u64 = 64 << 20;

    /// Maximum individual VRAM pool rows shown; remaining pools collapse into "other pools".
    const MAX_POOL_ROWS: usize = 5;

    /// A horizontal divider line across the panel.
    fn rule() -> Row {
        Row { band: Band::Rule, spans: Vec::new() }
    }

    /// Compact VRAM breakdown: one stacked coloured bar with a budget mark,
    /// followed by the top pools and a collapsed remainder (no redundant mini-bars).
    fn memory(rows: &mut Vec<Row>, budget: u64, used: u64) {
        let a = crate::hostmem::now();
        let mut parts: Vec<(&str, u64, [u8; 3])> =
            a.largest(Place::Card).into_iter().map(|(p, bytes)| (p.name(), bytes, colour(p))).collect();
        if a.free[Place::Card as usize] > 0 {
            parts.push(("heaps' free", a.free[Place::Card as usize], FREE));
        }
        parts.sort_by_key(|&(_, bytes, _)| std::cmp::Reverse(bytes));
        let named = a.total(Place::Card);
        let unnamed = used.saturating_sub(named);
        let scale = budget.max(used).max(named).max(1);
        let share = |bytes: u64| (u128::from(bytes) * u128::from(u16::MAX) / u128::from(scale)) as u16;
        let stacked = parts.iter().map(|&(_, bytes, c)| (share(bytes), c)).chain([(share(unnamed), UNNAMED)]).collect();
        rows.push(Row {
            band: Band::Meter { parts: stacked, mark: Some(share(budget)), thick: 4 },
            spans: Vec::new(),
        });
        if unnamed > 0 {
            let at = parts.iter().position(|p| p.1 < unnamed).unwrap_or(parts.len());
            parts.insert(at, ("driver / other", unnamed, UNNAMED));
        }
        let mut other: u64 = 0;
        let mut kept = Vec::with_capacity(MAX_POOL_ROWS + 1);
        for item in parts {
            if kept.len() < MAX_POOL_ROWS && item.1 >= ROW_LEAST {
                kept.push(item);
            } else {
                other += item.1;
            }
        }
        if other > 0 {
            kept.push(("other pools", other, OTHER));
        }
        for (name, bytes, c) in kept {
            let tone = if c == UNNAMED || c == OTHER { Tone::Dim } else { Tone::Rgb(c) };
            let spans = vec![span(0, name, tone), right(size(bytes), Tone::Text)];
            rows.push(Row { band: Band::Plain, spans });
        }
    }

    impl Sampler {
        fn panel(&self) -> Panel {
            let each = crate::dlssfg::generated_each();
            let shown = match (self.presents.front(), self.presents.back()) {
                (Some(&(t0, c0)), Some(&(t1, c1))) if each > 0 && t1 > t0 => {
                    Some((c1 - c0) as f64 / t1.duration_since(t0).as_secs_f64())
                }
                _ => None,
            };
            // Title bar: "NIKZ BUILD" brand on left, resolution + active FG badge on right.
            let sys = sysinfo::get();
            let res_tag = if let Some(res) = &sys.target_res {
                res.clone()
            } else {
                let packed = OUTPUT_SIZE.load(Ordering::Relaxed);
                let (out_w, out_h) = ((packed >> 32) as u32, packed as u32);
                if out_w > 0 && out_h > 0 { format!("{out_w}x{out_h}") } else { String::new() }
            };
            let fg_name = crate::dlssfg::running().map_or("FG", |g| g.name());
            let fg_tag = if each > 0 { format!("{fg_name} {}x", each + 1) } else { String::new() };
            let badge = match (!res_tag.is_empty(), !fg_tag.is_empty()) {
                (true, true) => format!("{res_tag}  {fg_tag}"),
                (true, false) => res_tag,
                (false, true) => fg_tag,
                (false, false) => String::from("F9"),
            };
            let mut rows = vec![Row {
                band: Band::Title,
                spans: vec![
                    span(0, "NIKZ BUILD", Tone::Rgb(BRAND_CYAN)),
                    right(badge, if each > 0 { Tone::Rgb(GENERATED) } else { Tone::Value }),
                ],
            }];

            // Session timer & PC hardware specs.
            rows.push(line("Session", format_session(sys.session_start.elapsed()), Tone::Rgb(BRAND_CYAN)));
            rows.push(line("GPU", &sys.gpu, Tone::Text));
            rows.push(line("CPU", &sys.cpu, Tone::Text));
            rows.push(rule());

            // Frame rate & frame time head + bar graph.
            let (mut n, mut sum) = (0u32, 0.0f32);
            for &ms in self.times.iter().rev() {
                if sum >= RATE_OVER_MS {
                    break;
                }
                (n, sum) = (n + 1, sum + ms);
            }
            let longest = self.times.iter().copied().fold(0.0f32, f32::max);
            let mut head = Vec::new();
            if n > 0 {
                let rate = format!("{:.0}", n as f32 * 1000.0 / sum);
                let mut after = rate.chars().count() as u16 * 2 + 1;
                head.push(span(0, rate, Tone::Heading));
                if let Some(shown) = shown {
                    let shown = format!("({shown:.0})");
                    let width = shown.chars().count() as u16;
                    head.push(span(after, shown, Tone::Rgb(GENERATED)));
                    after += width + 1;
                }
                head.push(span(after, "fps", Tone::Dim));
                head.push(right(format!("{:.1} ms", sum / n as f32), Tone::Value));
            } else {
                head.push(span(0, "-", Tone::Dim));
                head.push(span(3, "fps", Tone::Dim));
            }
            rows.push(Row { band: Band::Head, spans: head });
            let mut sorted: Vec<f32> = self.times.iter().copied().collect();
            sorted.sort_by(f32::total_cmp);
            let median = sorted.get(sorted.len() / 2).copied().unwrap_or(0.0);
            let top = longest.max(1000.0 / 30.0);
            let bars = self
                .times
                .iter()
                .map(|&ms| {
                    let tone = if ms > 1.5 * median { Tone::Rgb(LOAD_HIGH) } else { Tone::Rgb(BRAND_CYAN) };
                    ((ms / top * 255.0).clamp(0.0, 255.0) as u8, tone)
                })
                .collect();
            rows.push(Row { band: Band::Bars(bars), spans: Vec::new() });

            let mut slowest: Vec<f32> = self.minute.iter().copied().collect();
            slowest.sort_by(|a, b| b.total_cmp(a));
            let low = |share: f32| {
                let k = ((slowest.len() as f32 * share).ceil() as usize).max(1);
                slowest[..k].iter().sum::<f32>() / k as f32
            };
            if slowest.len() >= LOWS_LEAST {
                rows.push(line("1% low", rate_and_time(low(0.01)), Tone::Value));
                rows.push(line("0.1% low", rate_and_time(low(0.001)), Tone::Value));
                let spike_tone = if slowest[0] > 100.0 { Tone::Rgb(LOAD_HIGH) } else { Tone::Dim };
                rows.push(line("longest", rate_and_time(slowest[0]), spike_tone));
            } else {
                for label in ["1% low", "0.1% low", "longest"] {
                    rows.push(line(label, "-", Tone::Dim));
                }
            }

            // Real-time process CPU & GPU utilization bars.
            rows.push(rule());
            let cpu_col = load_colour(self.cpu_pct);
            rows.push(line("CPU proc", format!("{:.1}%", self.cpu_pct), Tone::Rgb(cpu_col)));
            rows.push(pct_meter(self.cpu_pct, cpu_col));
            let [busy, copied] = [&BUSY, &COPIED].map(|v| f32::from_bits(v.load(Ordering::Relaxed)));
            if !busy.is_nan() {
                let gpu_col = load_colour(busy);
                rows.push(line("GPU load", format!("{busy:.0}%  {copied:.1} MB/f"), Tone::Rgb(gpu_col)));
                rows.push(pct_meter(busy, gpu_col));
            }

            // Process RAM & GPU VRAM section.
            rows.push(rule());
            let (ws_bytes, commit_bytes) = sysinfo::process_ram_bytes()
                .unwrap_or_else(|| {
                    let r = crate::host::private_resident();
                    (r, r)
                });
            let ram_used = gb(ws_bytes);
            let ram_pct = if sys.total_ram > 0 {
                (ws_bytes as f64 / sys.total_ram as f64 * 100.0).clamp(0.0, 100.0) as f32
            } else {
                0.0
            };
            let ram_text = if sys.total_ram > 0 {
                format!("{ram_used:.1} / {:.0} GB ({ram_pct:.0}%)", gb(sys.total_ram))
            } else {
                format!("{ram_used:.1} GB")
            };
            let ram_col = if ram_pct >= 80.0 { LOAD_HIGH } else if ram_pct >= 60.0 { LOAD_WARN } else { RAM_COLOR };
            rows.push(line("RAM proc", ram_text, Tone::Rgb(ram_col)));
            if sys.total_ram > 0 {
                rows.push(pct_meter(ram_pct, ram_col));
            }
            if commit_bytes > ws_bytes + (512 << 20) {
                rows.push(line("RAM commit", format!("{:.1} GB", gb(commit_bytes)), Tone::Dim));
            }
            if let Some(g) = crate::host::host().and_then(|h| h.video_memory_groups()) {
                let over = |group: [u64; 4]| if group[1] > group[0] { Tone::Rgb(LOAD_HIGH) } else { Tone::Value };
                let target = crate::cardmem::figures().map_or(g[0][0], |f| f.target());
                rows.push(line("VRAM", format!("{:.1} / {:.1} / {:.1} GB", gb(g[0][1]), gb(target), gb(g[0][0])), over(g[0])));
                memory(&mut rows, g[0][0], g[0][1]);
                if g[1][1] >= 1 << 29 {
                    rows.push(line("shared", format!("{:.1} / {:.1} GB", gb(g[1][1]), gb(g[1][0])), over(g[1])));
                }
            }

            // Runtime / Pipelines section.
            rows.push(rule());
            let [made, loaded, making, waiting] = crate::pipeline::host_counts();
            rows.push(line("Pipelines", format!("{}", made + loaded), Tone::Value));
            if waiting > 0 {
                rows.push(line("Compiling", format!("{making} now, {} queued", waiting.saturating_sub(making)), Tone::Rgb(LOAD_WARN)));
            }
            Panel { columns: COLUMNS, rows }
        }
    }
}
