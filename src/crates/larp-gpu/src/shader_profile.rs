//! Lightweight on-demand shader profiler triggered from the F10 `[Debug]` tab.
//!
//! Zero overhead while inactive (a single relaxed atomic load). When started,
//! records every `Dispatch`, `DispatchMesh`, `Draw`, and `DrawIndexed` call for
//! `duration` seconds, aggregates call counts, total work units (threadgroups /
//! vertices / indices), and CPU recording microseconds per pipeline name/hash,
//! and writes a sorted Top-50 report to `logs/shader_profile.txt`.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Compute,
    Mesh,
    Draw,
}

impl Kind {
    fn tag(self) -> &'static str {
        match self {
            Kind::Compute => "CS",
            Kind::Mesh => "MS",
            Kind::Draw => "DR",
        }
    }
}

#[derive(Default, Clone)]
struct Entry {
    calls: u64,
    work: u64,
    record_ns: u64,
}

static ACTIVE: AtomicBool = AtomicBool::new(false);
static DATA: Mutex<Option<HashMap<(Kind, String), Entry>>> = Mutex::new(None);
static STATUS: Mutex<String> = Mutex::new(String::new());

/// Fast path check called on every draw/dispatch.
#[inline(always)]
pub fn active() -> bool {
    ACTIVE.load(Ordering::Relaxed)
}

/// Returns the latest profiler status line for the F10 `[Debug]` menu.
pub fn status() -> String {
    if active() {
        return "capturing...".into();
    }
    let s = STATUS.lock().unwrap_or_else(|e| e.into_inner());
    if s.is_empty() {
        "[Capture 2s]".into()
    } else {
        s.clone()
    }
}

/// Records one shader invocation while [`active()`] is true.
pub(crate) fn record(kind: Kind, pipeline_name: &str, work: u64, record_ns: u64) {
    if !active() {
        return;
    }
    let mut guard = DATA.lock().unwrap_or_else(|e| e.into_inner());
    let Some(map) = guard.as_mut() else {
        return;
    };
    let e = map.entry((kind, pipeline_name.to_owned())).or_default();
    e.calls += 1;
    e.work = e.work.saturating_add(work);
    e.record_ns = e.record_ns.saturating_add(record_ns);
}

/// Starts a background capture for `secs` seconds and writes `logs/shader_profile.txt`.
pub fn start(secs: u64) -> String {
    if ACTIVE.swap(true, Ordering::AcqRel) {
        return "Shader profiler is already capturing...".into();
    }
    {
        let mut guard = DATA.lock().unwrap_or_else(|e| e.into_inner());
        *guard = Some(HashMap::with_capacity(512));
    }
    {
        let mut st = STATUS.lock().unwrap_or_else(|e| e.into_inner());
        *st = format!("capturing ({secs}s)...");
    }

    let _ = std::thread::Builder::new()
        .name("larp-shader-profile".into())
        .spawn(move || {
            let started = Instant::now();
            std::thread::sleep(Duration::from_secs(secs));
            ACTIVE.store(false, Ordering::Release);
            let elapsed = started.elapsed().as_secs_f64().max(0.001);

            let map = {
                let mut guard = DATA.lock().unwrap_or_else(|e| e.into_inner());
                guard.take().unwrap_or_default()
            };

            let mut compute: Vec<_> = map
                .iter()
                .filter(|((k, _), _)| *k == Kind::Compute)
                .map(|((_, name), e)| (name.clone(), e.clone()))
                .collect();
            let mut graphics: Vec<_> = map
                .iter()
                .filter(|((k, _), _)| *k != Kind::Compute)
                .map(|((k, name), e)| (*k, name.clone(), e.clone()))
                .collect();

            compute.sort_by(|a, b| b.1.work.cmp(&a.1.work).then(b.1.calls.cmp(&a.1.calls)));
            graphics.sort_by(|a, b| b.2.calls.cmp(&a.2.calls).then(b.2.work.cmp(&a.2.work)));

            let total_cs_calls: u64 = compute.iter().map(|(_, e)| e.calls).sum();
            let total_gfx_calls: u64 = graphics.iter().map(|(_, _, e)| e.calls).sum();

            let mut out = String::new();
            let _ = writeln!(out, "=== larp Shader Profile ({elapsed:.2}s window) ===");
            let _ = writeln!(
                out,
                "Unique pipelines: {} compute, {} graphics/mesh | Total calls: {} CS ({:.0}/s), {} GFX ({:.0}/s)\n",
                compute.len(),
                graphics.len(),
                total_cs_calls,
                total_cs_calls as f64 / elapsed,
                total_gfx_calls,
                total_gfx_calls as f64 / elapsed,
            );

            let _ = writeln!(out, "--- Top 40 Compute Shaders (sorted by total threadgroups) ---");
            let _ = writeln!(
                out,
                "{:>4}  {:>8}  {:>14}  {:>9}  {}",
                "#", "Calls", "ThreadGroups", "Rec(ms)", "Pipeline / Shader Hash"
            );
            for (i, (name, e)) in compute.iter().take(40).enumerate() {
                let _ = writeln!(
                    out,
                    "{:>4}  {:>8}  {:>14}  {:>9.2}  {}",
                    i + 1,
                    e.calls,
                    e.work,
                    e.record_ns as f64 / 1_000_000.0,
                    name
                );
            }

            let _ = writeln!(out, "\n--- Top 40 Graphics / Mesh Shaders (sorted by call count) ---");
            let _ = writeln!(
                out,
                "{:>4}  {:>3}  {:>8}  {:>14}  {:>9}  {}",
                "#", "Tag", "Calls", "WorkUnits", "Rec(ms)", "Pipeline / Shader Hash"
            );
            for (i, (k, name, e)) in graphics.iter().take(40).enumerate() {
                let _ = writeln!(
                    out,
                    "{:>4}  {:>3}  {:>8}  {:>14}  {:>9.2}  {}",
                    i + 1,
                    k.tag(),
                    e.calls,
                    e.work,
                    e.record_ns as f64 / 1_000_000.0,
                    name
                );
            }

            let path = std::path::PathBuf::from("logs/shader_profile.txt");
            if let Some(parent) = path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let summary = match std::fs::write(&path, &out) {
                Ok(()) => {
                    tracing::info!(
                        "shader profile: wrote {} ({} CS, {} GFX unique pipelines)",
                        path.display(),
                        compute.len(),
                        graphics.len()
                    );
                    format!("saved ({} CS, {} GFX)", compute.len(), graphics.len())
                }
                Err(e) => {
                    tracing::warn!("shader profile: failed to write {}: {e}", path.display());
                    format!("write err: {e}")
                }
            };
            let mut st = STATUS.lock().unwrap_or_else(|e| e.into_inner());
            *st = summary;
        });

    format!("Capturing shaders for {secs}s -> logs/shader_profile.txt...")
}
