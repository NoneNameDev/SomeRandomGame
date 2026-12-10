//! `larp prepare-shaders`: the title's recorded shaders translated and its
//! recorded pipelines compiled before a run, into the caches the run reads
//! (`larp_gpu::pipeline::prepare`), so a start after a change to the
//! translator or to one of its switches does not do that work at the
//! title's menu. With `--check` nothing is written: what the caches hold
//! for this environment is counted.
//!
//! The caches are append-only files a run keeps open and writes to, so the
//! preparation never runs beside a run: a run and a preparation each hold
//! the cache's lock file ([`CacheLock`]), and the preparation also refuses
//! where another program has a cache file open (a run of a build that takes
//! no lock).

use std::io::{Read, Write};
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use larp_hle::modules::d3d12x;

/// The lock file, in the cache's folder.
const LOCK: &str = "in-use.lock";
/// `ERROR_SHARING_VIOLATION`: another handle's share mode forbids the open.
const SHARING_VIOLATION: i32 = 32;
const SHARE_READ: u32 = 1;
const SHARE_ALL: u32 = 7;

/// The cache's lock, held while the handle lives (the system lets it go
/// when the process ends, however it ends).
pub(crate) struct CacheLock(#[allow(dead_code)] std::fs::File);

/// Why the lock was not taken.
enum NotLocked {
    /// Another process holds it: what it wrote there (`<what> <process id>`).
    Held(String),
    Other(std::io::Error),
}

/// Takes the lock of the cache in `cache` for `what` (`run`,
/// `prepare-shaders`). The file is opened to write and shared to read only:
/// a second open to write fails while the first lives, and anyone can read
/// who holds it.
fn lock(cache: &Path, what: &str) -> Result<CacheLock, NotLocked> {
    let path = cache.join(LOCK);
    let opened = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .share_mode(SHARE_READ)
        .open(&path);
    match opened {
        Ok(mut file) => {
            let _ = file.set_len(0);
            let _ = writeln!(file, "{what} {}", std::process::id());
            Ok(CacheLock(file))
        }
        Err(e) if e.raw_os_error() == Some(SHARING_VIOLATION) => Err(NotLocked::Held(holder(&path))),
        Err(e) => Err(NotLocked::Other(e)),
    }
}

/// What the lock's holder wrote into it.
fn holder(path: &Path) -> String {
    let mut text = String::new();
    if let Ok(mut file) = std::fs::OpenOptions::new().read(true).share_mode(SHARE_ALL).open(path) {
        let _ = file.read_to_string(&mut text);
    }
    match text.trim() {
        "" => "another larp process".to_owned(),
        text => text.to_owned(),
    }
}

/// For `larp run`: the lock of the cache it is about to open. A preparation
/// under way ends the start with the reason; anything else that keeps the
/// lock from being taken is said and the run goes on without it.
pub(crate) fn lock_for_run(cache: &Path) -> Result<Option<CacheLock>> {
    match lock(cache, "run") {
        Ok(lock) => Ok(Some(lock)),
        Err(NotLocked::Held(by)) if by.starts_with("prepare-shaders") => bail!(
            "the shader and pipeline caches in {} are being prepared ({by}): start the game when `larp prepare-shaders` \
             has ended",
            cache.display()
        ),
        Err(NotLocked::Held(by)) => {
            tracing::warn!(by, "cache: its lock is held by another process; this run goes on without it");
            Ok(None)
        }
        Err(NotLocked::Other(error)) => {
            tracing::warn!(%error, "cache: its lock file could not be opened; this run goes on without it");
            Ok(None)
        }
    }
}

/// The packed stores a run keeps open from its start.
fn stores(cache: &Path) -> [PathBuf; 2] {
    [cache.join("shaders").join("shaders.lpc"), cache.join("pipelines").join("blobs").join("blobs.lpc")]
}

/// Who uses the cache in `cache` now, if anyone: the lock's holder, or a
/// program that has one of the stores open (a store opens here alone only if
/// no one else has it open; looked at a few times, as a scanner may hold a
/// file for a moment).
fn used_by(cache: &Path) -> Option<String> {
    let lock = cache.join(LOCK);
    let held = std::fs::OpenOptions::new().write(true).share_mode(SHARE_ALL).open(&lock);
    if held.is_err_and(|e| e.raw_os_error() == Some(SHARING_VIOLATION)) {
        return Some(holder(&lock));
    }
    stores(cache).into_iter().find_map(|store| {
        let open_elsewhere = || {
            let alone = std::fs::OpenOptions::new().read(true).share_mode(0).open(&store);
            alone.is_err_and(|e| e.raw_os_error() == Some(SHARING_VIOLATION))
        };
        for _ in 0..4 {
            if !open_elsewhere() {
                return None;
            }
            std::thread::sleep(Duration::from_millis(250));
        }
        Some(format!("a program that has {} open", store.display()))
    })
}

/// A file's size, 0 without it.
fn size(path: &Path) -> u64 {
    std::fs::metadata(path).map_or(0, |m| m.len())
}

pub fn run(pipelines: bool, check: bool, verify: bool, jobs: Option<usize>) -> Result<()> {
    let began = Instant::now();
    let cfg = larp_core::Config::load()?;
    let cache = &cfg.cache_dir;
    let lists = cache.join("pipelines");
    if !lists.join("created-pipelines.bin").is_file() || !lists.join("created-shaders.bin").is_file() {
        println!(
            "nothing to prepare: {} holds no list of the game's pipelines yet (created-pipelines.bin, \
             created-shaders.bin); the game writes them as it runs, so play once first",
            lists.display()
        );
        return Ok(());
    }
    if let Some(by) = used_by(cache) {
        bail!(
            "the caches in {} are in use by {by}: the game is running, or another preparation. prepare-shaders does \
             not run beside it (both would write the same files); close the game first",
            cache.display()
        );
    }
    // Held to the end: a run started meanwhile says so and ends. (`--check` writes nothing, not
    // this file either.)
    let _lock = if check {
        None
    } else {
        match lock(cache, "prepare-shaders") {
            Ok(lock) => Some(lock),
            Err(NotLocked::Held(by)) => bail!("the caches in {} are in use by {by}", cache.display()),
            Err(NotLocked::Other(e)) => {
                return Err(e).with_context(|| format!("taking the cache's lock {}", cache.join(LOCK).display()));
            }
        }
    };
    let [shaders_store, blobs_store] = stores(cache);
    let before = [size(&shaders_store), size(&blobs_store)];

    // From here as `run` sets the caches up, after telling the layer that no title runs.
    d3d12x::prepare::start(check);
    d3d12x::use_shader_cache(if check { cache.join("shaders") } else { cfg.cache_subdir("shaders")? });
    d3d12x::shader_replace::open().map_err(anyhow::Error::msg)?;
    let threads = jobs.unwrap_or_else(|| std::thread::available_parallelism().map_or(4, |n| n.get())).max(1);
    println!(
        "prepare      {}, cache {}, {threads} threads",
        match (check, pipelines) {
            (true, true) => "a look at the translations and the pipeline blobs (--check: nothing is written)",
            (true, false) => "a look at the translations (--check: nothing is written)",
            (false, true) if verify => "translations and pipelines, each pipeline with a blob created from it (--verify)",
            (false, true) => "translations and pipelines",
            (false, false) => "translations",
        },
        cache.display()
    );
    let say = |line: &str| {
        println!("{line}");
        let _ = std::io::stdout().flush();
    };
    let options = d3d12x::prepare::Options { pipelines, verify, jobs: threads };
    let report = d3d12x::prepare::run(&options, &say).map_err(anyhow::Error::msg)?;
    for line in report.lines() {
        println!("{line}");
    }
    // The blobs' store is the host's own folder under vkd3d-proton or with a capture library.
    let blobs_store = report.blob_store.clone().filter(|p| p.is_file()).unwrap_or(blobs_store);
    let after = [size(&shaders_store), size(&blobs_store)];
    for (store, before, after) in [(&shaders_store, before[0], after[0]), (&blobs_store, before[1], after[1])] {
        println!(
            "store        {}: {before} bytes before, {after} after ({:+.1} MB)",
            store.display(),
            (after as f64 - before as f64) / 1e6
        );
    }
    let [read, translations, made] = report.seconds;
    println!(
        "elapsed      {:.1} s ({read:.1} s reading the lists, {translations:.1} s translations, {made:.1} s pipelines)",
        began.elapsed().as_secs_f64()
    );
    let missing_blobs = report.made.as_ref().map_or(0, |m| m.made.iter().sum::<u64>());
    if check {
        let missing = report.translations_missing() + missing_blobs;
        println!(
            "check        {}",
            if missing == 0 {
                "nothing is missing: a start in this environment translates and compiles nothing new".to_owned()
            } else {
                format!(
                    "{} translations and {missing_blobs} pipeline blobs are missing: `larp prepare-shaders{}` in this \
                     environment makes them",
                    report.translations_missing(),
                    if pipelines { " --pipelines" } else { "" }
                )
            }
        );
        if missing > 0 {
            // (for scripts: 0 nothing missing, 2 something missing)
            std::process::exit(2);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("larp-cache-lock-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// One holder at a time, named to the others; free again when its handle is gone.
    #[test]
    fn the_lock_has_one_holder_and_names_it() {
        let dir = folder("one");
        assert!(used_by(&dir).is_none());
        let first = lock(&dir, "prepare-shaders").map_err(|_| ()).unwrap();
        let said = format!("prepare-shaders {}", std::process::id());
        assert!(matches!(lock(&dir, "run"), Err(NotLocked::Held(by)) if by == said));
        assert_eq!(used_by(&dir), Some(said));
        drop(first);
        assert!(used_by(&dir).is_none());
        assert!(lock(&dir, "run").is_ok());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A run does not start beside a preparation; beside anything else that holds the lock, and
    /// without a folder for the lock file, it starts without the lock.
    #[test]
    fn a_run_stops_for_a_preparation_alone() {
        let dir = folder("run");
        let preparing = lock(&dir, "prepare-shaders").map_err(|_| ()).unwrap();
        let refused = lock_for_run(&dir).map(|_| ()).unwrap_err().to_string();
        assert!(refused.contains("are being prepared (prepare-shaders"), "{refused}");
        drop(preparing);
        let running = lock_for_run(&dir).unwrap();
        assert!(running.is_some());
        assert!(lock_for_run(&dir).unwrap().is_none());
        drop(running);
        assert!(lock_for_run(&dir.join("not there")).unwrap().is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A store another handle has open is in use; one nobody has open is not.
    #[test]
    fn a_store_open_elsewhere_is_in_use() {
        let dir = folder("store");
        let [shaders, _] = stores(&dir);
        std::fs::create_dir_all(shaders.parent().unwrap()).unwrap();
        std::fs::write(&shaders, b"store").unwrap();
        assert!(used_by(&dir).is_none());
        let open = std::fs::File::open(&shaders).unwrap();
        assert!(used_by(&dir).is_some_and(|by| by.contains("shaders.lpc")));
        drop(open);
        assert!(used_by(&dir).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
