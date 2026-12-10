//! The title's recorded shaders and pipelines made ready before a run
//! (`larp prepare-shaders`), so a start after a change to the translator
//! or to one of its switches does not translate and compile them at the
//! title's menu.
//!
//! Nothing here works out a key. The pipelines are those a start queues
//! (`make::each_listed`: the list of the title's creations, the containers
//! of their shaders, the quad mask variants), and each goes through what a
//! start's worker calls for it, [`HostPipeline::new`]: that picks the stages
//! the layer translates, takes their translations from the shader cache or
//! translates and stores them (`Shader::translated`, `crate::shader_cache`),
//! makes the root signature, names the pipeline's blob (`blobs::name`) and
//! asks `blobs::pipeline` for it. What differs from a start is told to
//! `blobs::pipeline` alone ([`stops`], [`offline`]):
//!
//! - the pass over the translations stops there, before the host pipeline;
//! - `--check` looks whether the blob is there and creates nothing, with the
//!   caches opened to read only (`larp_pipeline::pack::set_read_only`: a
//!   translation the cache lacks is made and not kept, so the pipelines of
//!   its program can still be named);
//! - the making pass creates the pipelines whose blob is not there, compute
//!   ones too, and keeps none alive: its blob goes to the writer. With
//!   `--verify` it also creates those whose blob is there from the blob, as
//!   a run does at a pipeline's first draw: a blob the host refuses (another
//!   driver) is found now, the pipeline compiled and the blob replaced.
//!
//! The host device is the one a run makes (`crate::host::host`), so the
//! adapter, the wave size the translator is told, the view heap's limits
//! and the formats and features the pipelines' state is read with are the
//! run's own; only Streamline is left out (nothing is presented).

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::Shader;
use super::host::{GraphicsState, HostPipeline};

/// What the process is: the title's run, or the offline preparation in one
/// of its passes.
const GAME: u8 = 0;
/// Translations: every recorded pipeline up to its host pipeline's creation.
const TRANSLATE: u8 = 1;
/// `--check`: whether each pipeline's blob is there; nothing is created.
const CHECK: u8 = 2;
/// The pipelines whose blob is not there are created, for the blob alone.
const MAKE: u8 = 3;

static PASS: AtomicU8 = AtomicU8::new(GAME);

/// `--verify`: the making pass creates from its blob each pipeline that has one.
static VERIFY: AtomicBool = AtomicBool::new(false);

/// The process prepares the caches and runs no title: called first, before
/// the caches are opened (`crate::shader_cache::use_shader_cache`) and the
/// host device is made. With `check` nothing is written from here on.
pub fn start(check: bool) {
    larp_pipeline::pack::set_read_only(check);
    PASS.store(TRANSLATE, Relaxed);
}

/// Whether this process is the offline preparation ([`start`]).
pub(crate) fn offline() -> bool {
    PASS.load(Relaxed) != GAME
}

/// For `blobs::pipeline`: `None` in a run and in the making pass, where it
/// goes on; else it creates nothing, and with `Some(true)` looks first
/// whether the blob is there ([`blob`]).
pub(crate) fn stops() -> Option<bool> {
    match PASS.load(Relaxed) {
        TRANSLATE => Some(false),
        CHECK => Some(true),
        _ => None,
    }
}

/// What `blobs::pipeline` did with the pipeline this thread last asked for.
pub(crate) enum Blob {
    /// Its blob is on disk (or with the writer): not created.
    Present,
    /// `--check`: no blob.
    Missing,
    /// Created from its blob.
    Loaded,
    /// Compiled; its blob is with the writer.
    Made,
    /// The host refused to create it.
    Refused(String),
}

thread_local! {
    static BLOB: RefCell<Option<Blob>> = const { RefCell::new(None) };
    static REFUSED: Cell<Option<&'static str>> = const { Cell::new(None) };
}

/// `blobs::pipeline` tells what it did (offline only).
pub(crate) fn blob(what: impl FnOnce() -> Blob) {
    if offline() {
        BLOB.with(|b| *b.borrow_mut() = Some(what()));
    }
}

/// `host::refuse` tells why a pipeline gets no host pipeline (offline only).
pub(crate) fn refused(reason: &'static str) {
    if offline() {
        REFUSED.set(Some(reason));
    }
}

/// The programs that did not translate: hash, stage, whether it was the
/// quad mask variant, and the translator's error.
static UNTRANSLATED: Mutex<Vec<(String, &'static str, bool, String)>> = Mutex::new(Vec::new());

/// `Shader::translated` and `Shader::quad_translated` tell of a program
/// that does not translate (offline only).
pub(crate) fn untranslated(hash: &str, stage: &'static str, quad: bool, error: &str) {
    if offline() {
        UNTRANSLATED.lock().unwrap_or_else(|e| e.into_inner()).push((hash.to_owned(), stage, quad, error.to_owned()));
    }
}

/// What to prepare.
pub struct Options {
    /// The host pipelines too (else the translations alone).
    pub pipelines: bool,
    /// With `pipelines`: those whose blob is there are created from it, and a blob the host
    /// refuses is replaced.
    pub verify: bool,
    /// Worker threads.
    pub jobs: usize,
}

/// A count by reason, with the first it was counted for.
pub type Reasons = Vec<(String, u64, String)>;

/// What a preparation found and did.
#[derive(Default)]
pub struct Report {
    /// Nothing was written (`--check`).
    pub check: bool,
    /// The list's creations, those left out for a shader the store lacks,
    /// those of skipped passes (`LARP_SKIP_PIPELINES`), and the host
    /// pipelines a start queues for the rest (quad mask variants included).
    pub records: u64,
    pub without_shader: u64,
    pub skipped: u64,
    pub pipelines: u64,
    pub variants: u64,
    /// The stored containers the list's pipelines name, and those of them
    /// the layer translates (the others are of stages or pipelines it makes
    /// no host pipeline for).
    pub shaders: u64,
    pub programs: u64,
    /// The quad mask variants of pixel programs asked for.
    pub quad_programs: u64,
    /// Translations found in the cache; and those it lacked: translated and
    /// stored, or with `check` only counted.
    pub cached: u64,
    pub translated: u64,
    /// Programs whose code is a replacement's that has no translation.
    pub replaced_untranslated: u64,
    /// Pixel programs with no quad mask variant (a replaced program, or one
    /// that does not translate).
    pub no_variant: u64,
    /// Programs (and variants) that do not translate, by reason: never
    /// cached, a start tries each again.
    pub untranslated: Reasons,
    /// The pipelines' pass, if asked for.
    pub made: Option<Made>,
    /// Seconds: reading the lists, the translations' pass, the pipelines'.
    pub seconds: [f64; 3],
    /// The packed store of the pipelines' blobs (or their folder).
    pub blob_store: Option<PathBuf>,
}

/// The pipelines' pass. By kind: compute, graphics, mesh.
#[derive(Default)]
pub struct Made {
    /// Their blob was there (with `--verify`: and the host took it).
    pub cached: [u64; 3],
    /// `--verify`: the pipelines created from their blobs.
    pub verified: Option<u64>,
    /// Their blob was not: created now, or with `check` only counted.
    pub made: [u64; 3],
    /// A stage does not translate: no host pipeline, in a run neither.
    pub untranslated: u64,
    /// No host pipeline for another reason, by reason.
    pub not_made: Reasons,
    /// With `check`: some of those without a blob.
    pub missing: Vec<String>,
    /// Blobs written and their bytes; writes that failed; pipelines the
    /// host gave no blob for.
    pub written: [u64; 4],
}

impl Report {
    /// Translations the cache lacked.
    pub fn translations_missing(&self) -> u64 {
        self.translated
    }

    /// The summary, a line each.
    pub fn lines(&self) -> Vec<String> {
        let mut out = Vec::new();
        let lacked = if self.check { "missing" } else { "translated and stored now" };
        out.push(format!(
            "translations {} programs and {} quad mask variants of the recorded pipelines: {} already cached, {} {lacked}",
            self.programs, self.quad_programs, self.cached, self.translated
        ));
        if self.replaced_untranslated + self.no_variant > 0 {
            out.push(format!(
                "             {} programs run a replacement that needs no translation; {} pixel programs have no quad mask \
                 variant (replaced, or not translated)",
                self.replaced_untranslated, self.no_variant
            ));
        }
        let failed: u64 = self.untranslated.iter().map(|r| r.1).sum();
        if failed > 0 {
            out.push(format!(
                "             {failed} do not translate (never cached: a start tries them again, and their pipelines' \
                 draws are dropped), by reason:"
            ));
            for (reason, n, first) in &self.untranslated {
                out.push(format!("             {n:>7}  {reason}  (e.g. {first})"));
            }
        }
        let Some(made) = &self.made else {
            out.push("pipelines    not asked for (--pipelines): a start compiles those whose blob it lacks".to_owned());
            return out;
        };
        let lacked = if self.check { "missing" } else { "made now" };
        let by_kind =
            |n: &[u64; 3]| format!("{} ({} compute, {} graphics, {} mesh)", n.iter().sum::<u64>(), n[0], n[1], n[2]);
        out.push(format!(
            "pipelines    {} host pipelines of {} recorded creations ({} quad mask variants): {} already cached, {} {lacked}",
            self.pipelines,
            self.records - self.without_shader,
            self.variants,
            by_kind(&made.cached),
            by_kind(&made.made)
        ));
        let not_made: u64 = made.not_made.iter().map(|r| r.1).sum();
        if made.untranslated + not_made + self.skipped + self.without_shader > 0 {
            out.push(format!(
                "             no host pipeline, as in a run: {} of programs that do not translate, {} for another reason; \
                 {} of skipped passes (LARP_SKIP_PIPELINES) and {} without a stored shader left out",
                made.untranslated, not_made, self.skipped, self.without_shader
            ));
            for (reason, n, first) in &made.not_made {
                out.push(format!("             {n:>7}  {reason}  (e.g. {first})"));
            }
        }
        if !made.missing.is_empty() {
            out.push("             some of those without a blob:".to_owned());
            for line in &made.missing {
                out.push(format!("               {line}"));
            }
        }
        if let Some(verified) = made.verified {
            out.push(format!(
                "             --verify: {verified} created from their blobs; one whose blob the host refused is among \
                 those made now, its blob replaced"
            ));
        }
        if !self.check {
            let [written, bytes, failed, no_blob] = made.written;
            out.push(format!(
                "             {written} blobs written ({:.1} MB); {failed} writes failed, {no_blob} pipelines gave no blob \
                 (expected 0 and 0)",
                bytes as f64 / 1e6
            ));
        }
        out
    }
}

/// One recorded creation: what its host pipeline is made from, and whether
/// its quad mask variant is made with it.
struct Job {
    shaders: Vec<Arc<Shader>>,
    graphics: Option<Box<GraphicsState>>,
    variant: bool,
}

// SAFETY: as `make::Pending`: the graphics state (whose input elements
// point into its own names) is only read after creation.
unsafe impl Send for Job {}
// SAFETY: as above.
unsafe impl Sync for Job {}

/// What became of one host pipeline in a pass.
enum Outcome {
    Cached,
    /// `--verify`: created from its blob.
    Loaded,
    /// No blob: created now, or with `--check` only found missing.
    Made,
    Untranslated,
    NotMade(String),
}

impl Job {
    /// 0 compute, 1 graphics, 2 mesh.
    fn kind(&self) -> usize {
        match self.shaders.as_slice() {
            [only] if only.stage == "compute" => 0,
            shaders if shaders.iter().any(|s| s.stage == "mesh") => 2,
            _ => 1,
        }
    }

    fn label(&self, quad: bool) -> String {
        let kind = ["compute", "graphics", "mesh"][self.kind()];
        format!("{kind}{} {:?}", if quad { " (quad mask variant)" } else { "" }, self.shaders)
    }

    /// What a start's worker calls for the pipeline (`make::Pending::make`),
    /// as far as the pass goes ([`stops`]); a pipeline created is released at
    /// once, its blob with the writer.
    fn make(&self, quad: bool) -> Outcome {
        BLOB.with(|b| b.borrow_mut().take());
        REFUSED.set(None);
        // (`--verify`: not for the blob alone, so one with a blob is created from it.)
        let for_blob = !(PASS.load(Relaxed) == MAKE && VERIFY.load(Relaxed));
        let (made, _) =
            super::blobs::unless_on_disk(for_blob, || HostPipeline::new(&self.shaders, self.graphics.as_deref(), quad));
        drop(made);
        match BLOB.with(|b| b.borrow_mut().take()) {
            Some(Blob::Present) => Outcome::Cached,
            Some(Blob::Loaded) => Outcome::Loaded,
            Some(Blob::Missing | Blob::Made) => Outcome::Made,
            Some(Blob::Refused(e)) => Outcome::NotMade(format!("the host refused it: {e}")),
            None => {
                if let Some(reason) = REFUSED.take() {
                    Outcome::NotMade(reason.to_owned())
                } else if self.shaders.iter().any(|s| matches!(s.translated.get(), Some(None))) {
                    Outcome::Untranslated
                } else if quad {
                    Outcome::NotMade("no quad mask variant of its pixel program (replaced, or not translated so)".into())
                } else {
                    Outcome::NotMade("not made (the log's warnings name it)".into())
                }
            }
        }
    }
}

/// A pass's counts, as its workers go.
#[derive(Default)]
struct Tally {
    done: AtomicU64,
    cached: [AtomicU64; 3],
    loaded: AtomicU64,
    made: [AtomicU64; 3],
    untranslated: AtomicU64,
    not_made: AtomicU64,
    reasons: Mutex<BTreeMap<String, (u64, String)>>,
    /// `--check`: some of those without a blob.
    missing: Mutex<Vec<String>>,
    missing_listed: AtomicUsize,
}

/// How many of those without a blob `--check` lists.
const LISTED: usize = 12;

impl Tally {
    fn note(&self, job: &Job, quad: bool, outcome: Outcome, check: bool) {
        match outcome {
            Outcome::Cached => {
                self.cached[job.kind()].fetch_add(1, Relaxed);
            }
            Outcome::Loaded => {
                self.cached[job.kind()].fetch_add(1, Relaxed);
                self.loaded.fetch_add(1, Relaxed);
            }
            Outcome::Made => {
                self.made[job.kind()].fetch_add(1, Relaxed);
                if check && self.missing_listed.fetch_add(1, Relaxed) < LISTED {
                    self.missing.lock().unwrap_or_else(|e| e.into_inner()).push(job.label(quad));
                }
            }
            Outcome::Untranslated => {
                self.untranslated.fetch_add(1, Relaxed);
            }
            Outcome::NotMade(reason) => {
                self.not_made.fetch_add(1, Relaxed);
                let mut reasons = self.reasons.lock().unwrap_or_else(|e| e.into_inner());
                reasons.entry(reason).or_insert_with(|| (0, job.label(quad))).0 += 1;
            }
        }
    }

    fn sum(n: &[AtomicU64; 3]) -> u64 {
        n.iter().map(|n| n.load(Relaxed)).sum()
    }
}

/// Blobs the making pass leaves with the writer before its workers wait
/// for it: each is held in memory until written.
const WRITER_ROOM: u64 = 256;

/// How often a pass says where it is.
const SAY_EVERY: Duration = Duration::from_secs(5);

/// A pipeline a worker has been at for this long is named while the pass
/// waits for it alone (the list is taken).
const SLOW: Duration = Duration::from_secs(20);

/// A step coprime to `n`, near the golden section of it: `n` things taken
/// in steps of it are all taken, neighbours far apart.
fn stride(n: usize) -> usize {
    fn gcd(a: usize, b: usize) -> usize {
        if b == 0 { a } else { gcd(b, a % b) }
    }
    let mut step = ((n as f64 * 0.618) as usize).max(1) | 1;
    while gcd(step, n.max(1)) != 1 {
        step += 2;
    }
    step
}

/// The order a pass takes the jobs in.
///
/// First those that bring a shader no job before them has, the largest such
/// container first: a pass is not over before its slowest translation is,
/// and the slow ones are among the larger programs (one run: all but two
/// pixel programs of 23 KB containers were translated in 125 s on 32
/// threads, and those two with their quad mask variants took 140 s and 150 s
/// more, each on one thread; the median container has 6 KB). Then the
/// others, whose shaders are all being translated or translated by then, in
/// steps ([`stride`]): neighbours in the list (the permutations of one
/// program, which share their other stages) are taken far apart.
fn order(jobs: &[Job]) -> Vec<usize> {
    let mut seen = HashSet::new();
    let (mut first, mut rest) = (Vec::new(), Vec::new());
    for (i, job) in jobs.iter().enumerate() {
        let new = job.shaders.iter().filter(|s| seen.insert(Arc::as_ptr(s))).map(|s| s.container.len()).max();
        match new {
            Some(bytes) => first.push((bytes, i)),
            None => rest.push(i),
        }
    }
    first.sort_by(|a, b| b.0.cmp(&a.0));
    let step = stride(rest.len());
    first.into_iter().map(|(_, i)| i).chain((0..rest.len()).map(|k| rest[k * step % rest.len()])).collect()
}

/// One pass over `jobs`, taken in `order`, on `threads` workers. `line`
/// words the progress (done, of, a second) and `stop` ends the pass early
/// with its reason.
fn pass(
    jobs: &[Job],
    order: &[usize],
    of: u64,
    threads: usize,
    tally: &Tally,
    say: &(dyn Fn(&str) + Sync),
    line: &(dyn Fn(u64, u64, f64) -> String + Sync),
    stop: &(dyn Fn() -> Option<String> + Sync),
) -> Result<f64, String> {
    let pass = PASS.load(Relaxed);
    let began = Instant::now();
    let next = AtomicUsize::new(0);
    let abort = AtomicBool::new(false);
    let running = AtomicUsize::new(0);
    let mut stopped = None;
    let threads = threads.clamp(1, jobs.len().max(1));
    // What each worker is at, and since when: said once the list is taken and the pass waits
    // for the last ones.
    let working: Vec<Mutex<Option<(usize, bool, Instant)>>> = (0..threads).map(|_| Mutex::new(None)).collect();
    let (next, abort, running, working) = (&next, &abort, &running, &working);
    std::thread::scope(|scope| {
        for i in 0..threads {
            running.fetch_add(1, Relaxed);
            let worker = move || {
                larp_tracy::thread_name(&format!("larp-prepare-{i}"));
                while !abort.load(Relaxed) {
                    let Some(&at) = order.get(next.fetch_add(1, Relaxed)) else { break };
                    let job = &jobs[at];
                    while pass == MAKE && super::blobs::queued() > WRITER_ROOM {
                        std::thread::sleep(Duration::from_millis(2));
                    }
                    for quad in [false, true] {
                        if quad && !job.variant {
                            continue;
                        }
                        *working[i].lock().unwrap_or_else(|e| e.into_inner()) = Some((at, quad, Instant::now()));
                        let outcome = job.make(quad);
                        *working[i].lock().unwrap_or_else(|e| e.into_inner()) = None;
                        if pass != TRANSLATE {
                            tally.note(job, quad, outcome, pass == CHECK);
                        }
                        tally.done.fetch_add(1, Relaxed);
                    }
                }
                running.fetch_sub(1, Relaxed);
            };
            if std::thread::Builder::new().name(format!("larp-prepare-{i}")).spawn_scoped(scope, worker).is_err() {
                running.fetch_sub(1, Relaxed);
            }
        }
        let mut said = Instant::now();
        let mut last = 0;
        while running.load(Relaxed) > 0 {
            std::thread::sleep(Duration::from_millis(100));
            if stopped.is_none()
                && let Some(why) = stop()
            {
                stopped = Some(why);
                abort.store(true, Relaxed);
            }
            if said.elapsed() >= SAY_EVERY {
                let done = tally.done.load(Relaxed);
                say(&line(done, of, (done - last) as f64 / said.elapsed().as_secs_f64()));
                (said, last) = (Instant::now(), done);
                if next.load(Relaxed) >= order.len() {
                    for at in working {
                        let at = *at.lock().unwrap_or_else(|e| e.into_inner());
                        if let Some((at, quad, since)) = at
                            && since.elapsed() >= SLOW
                        {
                            say(&format!(
                                "             still at {} for {:.0} s",
                                jobs[at].label(quad),
                                since.elapsed().as_secs_f64()
                            ));
                        }
                    }
                }
            }
        }
    });
    match stopped {
        Some(why) => Err(why),
        None => Ok(began.elapsed().as_secs_f64()),
    }
}

/// The reasons counted, most first.
fn by_count(reasons: BTreeMap<String, (u64, String)>) -> Reasons {
    let mut reasons: Reasons = reasons.into_iter().map(|(reason, (n, first))| (reason, n, first)).collect();
    reasons.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    reasons
}

/// `error` without the numbers after `0x`: the same fault at another place
/// in a program is one reason.
fn reason_of(error: &str) -> String {
    let mut out = String::with_capacity(error.len());
    let mut rest = error;
    while let Some(at) = rest.find("0x") {
        out.push_str(&rest[..at + 2]);
        out.push_str("..");
        rest = rest[at + 2..].trim_start_matches(|c: char| c.is_ascii_hexdigit());
    }
    out.push_str(rest);
    out
}

/// The host a run would have, in a line: its card, what the translator is
/// told of it, and what the pipelines' creation asks it.
fn host_line(host: &crate::host::Host) -> String {
    use windows::Win32::Graphics::Direct3D12::*;
    use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIAdapter1, IDXGIFactory4};
    // SAFETY: plain queries of the device and of its own adapter.
    let (card, lanes) = unsafe {
        let card = CreateDXGIFactory1::<IDXGIFactory4>()
            .and_then(|factory| factory.EnumAdapterByLuid::<IDXGIAdapter1>(host.device.GetAdapterLuid()))
            .and_then(|adapter| adapter.GetDesc1())
            .map_or("an adapter DXGI does not name".to_owned(), |d| {
                let end = d.Description.iter().position(|&c| c == 0).unwrap_or(d.Description.len());
                String::from_utf16_lossy(&d.Description[..end])
            });
        let mut o1 = D3D12_FEATURE_DATA_D3D12_OPTIONS1::default();
        let asked = host.device.CheckFeatureSupport(
            D3D12_FEATURE_D3D12_OPTIONS1,
            (&raw mut o1).cast(),
            size_of_val(&o1) as u32,
        );
        (card, asked.map_or(0, |()| o1.WaveLaneCountMax))
    };
    format!(
        "host         {card}: waves of at most {lanes} lanes (translations for a 32-lane host: {}), view heap's null slot \
         {}, the title's slots end at {}, mesh shaders {}, depth bounds {}",
        if larp_shader::emit::host_uses_wave32() { "yes" } else { "no" },
        larp_shader::emit::view_heap_limit(),
        larp_shader::emit::view_title_limit(),
        if host.mesh_shaders() { "yes" } else { "no" },
        if host.depth_bounds() { "yes" } else { "no" },
    )
}

/// Prepares (or with `--check` only looks at) the caches for the recorded
/// pipelines, after [`start`], with the caches' folders set
/// (`crate::shader_cache::use_shader_cache`, `super::use_pipeline_cache`)
/// and the replacement shaders read (`crate::shader_replace::open`), as a
/// run sets them. `say` prints a line: the host, the lists, each pass's
/// progress.
pub fn run(options: &Options, say: &(dyn Fn(&str) + Sync)) -> Result<Report, String> {
    if !offline() {
        return Err("the preparation was not started (prepare::start)".into());
    }
    let check = larp_pipeline::pack::read_only();
    if super::blobs::dir().is_none() {
        return Err("no cache folder is set for the pipelines".into());
    }
    let host = crate::host::host()
        .ok_or("no D3D12 device was made (the log says why); the caches are kept by host, so nothing is done without it")?;
    // The translator is told the view heap's limits before the first key is made, as in a run.
    crate::descriptor::host::probe_view_limit();
    say(&host_line(host));

    let began = Instant::now();
    let mut jobs = Vec::new();
    let mut keys = HashSet::new();
    let [mut skipped, mut variants] = [0u64; 2];
    let [records, target_sets, without_shader] = super::make::each_listed(|shaders, graphics, variant| {
        // As `make::queue`: none for a skipped pass; and one of each key (`make::shared`).
        if shaders.is_empty() || super::skipped_shader(&shaders).is_some() {
            skipped += 1 + u64::from(variant);
            return;
        }
        let key = super::make::key_of(shaders.iter().map(|s| (s.stage, s.hash.as_str())), graphics.as_deref());
        if keys.insert(key) {
            variants += u64::from(variant);
            jobs.push(Job { shaders, graphics, variant });
        }
    });
    drop(keys);
    let pipelines = jobs.len() as u64 + variants;
    let mut named: HashMap<*const Shader, &Arc<Shader>> = HashMap::new();
    for shader in jobs.iter().flat_map(|job| &job.shaders) {
        named.insert(Arc::as_ptr(shader), shader);
    }
    let mut report = Report {
        check,
        records,
        without_shader,
        skipped,
        pipelines,
        variants,
        shaders: named.len() as u64,
        ..Report::default()
    };
    report.seconds[0] = began.elapsed().as_secs_f64();
    say(&format!(
        "recorded     {records} pipeline creations of {} shaders, read in {:.1} s: {pipelines} host pipelines to look at \
         ({variants} quad mask variants over {target_sets} target sets; {skipped} of skipped passes and {without_shader} \
         without a stored shader left out)",
        named.len(),
        report.seconds[0]
    ));
    if jobs.is_empty() {
        return Ok(report);
    }

    // The translations: every pipeline up to its host pipeline's creation.
    let counts = || crate::shader_cache::counts();
    let failed = || UNTRANSLATED.lock().unwrap_or_else(|e| e.into_inner()).len();
    let lacked = if check { "missing" } else { "translated" };
    let tally = Tally::default();
    let order = order(&jobs);
    report.seconds[1] = pass(
        &jobs,
        &order,
        pipelines,
        options.jobs,
        &tally,
        say,
        &|done, of, rate| {
            let (hits, misses) = counts();
            format!(
                "translations {done} / {of} pipelines looked at ({rate:.0} a second): {hits} translations already cached, \
                 {misses} {lacked}, {} do not translate",
                failed()
            )
        },
        // Translations made and none looked up: the cache is not open, and nothing would be kept.
        &|| {
            let (hits, misses) = counts();
            (hits + misses == 0 && super::kept()[2] >= 64).then(|| {
                "the shader cache could not be opened (the log says why): translations would not be kept; nothing more \
                 is done"
                    .to_owned()
            })
        },
    )?;
    (report.cached, report.translated) = counts();
    let mut reasons: BTreeMap<String, (u64, String)> = BTreeMap::new();
    let [mut failed_programs, mut failed_variants] = [0u64; 2];
    for (hash, stage, quad, error) in std::mem::take(&mut *UNTRANSLATED.lock().unwrap_or_else(|e| e.into_inner())) {
        *(if quad { &mut failed_variants } else { &mut failed_programs }) += 1;
        let reason = format!("{}{}", if quad { "quad mask variant: " } else { "" }, reason_of(&error));
        reasons.entry(reason).or_insert_with(|| (0, format!("{stage} {hash}"))).0 += 1;
    }
    report.untranslated = by_count(reasons);
    let [mut translated, mut variants_made, mut variants_none] = [0u64; 3];
    for shader in named.values() {
        match shader.translated.get() {
            Some(Some(_)) => {
                report.programs += 1;
                translated += 1;
            }
            Some(None) => report.programs += 1,
            None => {}
        }
        match shader.quad.get() {
            Some(Some(_)) => {
                report.quad_programs += 1;
                variants_made += 1;
            }
            Some(None) => variants_none += 1,
            None => {}
        }
    }
    report.quad_programs += failed_variants;
    report.no_variant = variants_none.saturating_sub(failed_variants);
    report.replaced_untranslated = (translated + variants_made).saturating_sub(report.cached + report.translated);
    drop(named);
    say(&format!(
        "translations done in {:.1} s: {} already cached, {} {lacked}, {} do not translate",
        report.seconds[1],
        report.cached,
        report.translated,
        failed_programs + failed_variants
    ));
    if !options.pipelines {
        return Ok(report);
    }

    // The host pipelines: looked for, or those without a blob created.
    VERIFY.store(options.verify && !check, Relaxed);
    PASS.store(if check { CHECK } else { MAKE }, Relaxed);
    let tally = Tally::default();
    let lacked = if check { "without a blob" } else { "made" };
    let passed = pass(
        &jobs,
        &order,
        pipelines,
        options.jobs,
        &tally,
        say,
        &|done, of, rate| {
            format!(
                "pipelines    {done} / {of} ({rate:.0} a second): {} already cached, {} {lacked}, {} with no host pipeline; \
                 {} blobs with the writer",
                Tally::sum(&tally.cached),
                Tally::sum(&tally.made),
                tally.untranslated.load(Relaxed) + tally.not_made.load(Relaxed),
                super::blobs::queued()
            )
        },
        &|| None,
    );
    // What was compiled is written whatever ended the pass.
    let mut said = Instant::now();
    while super::blobs::queued() > 0 {
        std::thread::sleep(Duration::from_millis(20));
        if said.elapsed() >= SAY_EVERY {
            said = Instant::now();
            say(&format!("pipelines    {} blobs still with the writer", super::blobs::queued()));
        }
    }
    PASS.store(TRANSLATE, Relaxed);
    report.seconds[2] = passed?;
    let load = |n: &[AtomicU64; 3]| [n[0].load(Relaxed), n[1].load(Relaxed), n[2].load(Relaxed)];
    report.blob_store = super::blobs::store().map(|(path, _)| path);
    report.made = Some(Made {
        cached: load(&tally.cached),
        verified: VERIFY.load(Relaxed).then(|| tally.loaded.load(Relaxed)),
        made: load(&tally.made),
        untranslated: tally.untranslated.load(Relaxed),
        not_made: by_count(std::mem::take(&mut *tally.reasons.lock().unwrap_or_else(|e| e.into_inner()))),
        missing: std::mem::take(&mut *tally.missing.lock().unwrap_or_else(|e| e.into_inner())),
        written: super::blobs::written(),
    });
    Ok(report)
}
