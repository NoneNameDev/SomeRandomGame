use std::path::Path;

use anyhow::{Context, Result};

use crate::{Console, Unimplemented};

pub fn run(
    exe: &Path,
    unimplemented: Unimplemented,
    strict: bool,
    execute: bool,
    console: Console,
    stream_budget: Option<u64>,
    card_budget: Option<u64>,
    title_args: &[String],
) -> Result<()> {
    use std::sync::Arc;
    use larp_hle::{HleResolver, HostPolicy};
    use larp_loader::{BindReport, UnimplementedPolicy, WithTitleDlls};

    // A title that relaunched itself: the old process must be gone first.
    larp_hle::modules::lifecycle::wait_for_previous();
    let cfg = larp_core::Config::load()?;
    let original = std::fs::read(exe).with_context(|| format!("reading {}", exe.display()))?;
    let prepared = larp_loader::prepare(&original)?;
    let hash = prepared.original_hash.to_hex();
    match larp_game::identify(&hash) {
        Some(build) => println!("build          {} ({hash})", build.label),
        None => println!("build          unknown ({hash})"),
    }

    let images = cfg.cache_subdir("images")?;
    // The caches are this run's until it ends: `larp prepare-shaders` does not write them
    // meanwhile, and this run does not start while it does (`crate::prepare`).
    let _cache_lock = crate::prepare::lock_for_run(&cfg.cache_dir)?;
    larp_hle::modules::d3d12x::use_shader_cache(cfg.cache_subdir("shaders")?);
    // Our replacement shaders, before the title starts.
    larp_hle::modules::d3d12x::shader_replace::open().map_err(anyhow::Error::msg)?;
    // DirectStorage's decoded results, beside the translations.
    larp_hle::modules::dstorage::use_cache(cfg.cache_subdir("dstorage")?);
    let image = larp_loader::load(&prepared, &images)?;
    // The title's watchdog is fed while a draw or dispatch waits for its
    // pipeline (`larp_gpu::pipeline`, "wait for every pipeline").
    if let Some(heartbeat) = larp_loader::watchdog_heartbeat(image.base(), &prepared.original_hash) {
        larp_hle::modules::d3d12x::feed_watchdog_at(heartbeat);
    }
    // The program is mapped from the copy `load` wrote: the file's bytes
    // and their patched copy are not read again, and were held for the
    // whole run (two blocks of 114.7 MB each for the title, in
    // physical memory: one run's memory map).
    drop(prepared);
    drop(original);
    larp_hle::runtime::set_main_image(image.base());
    larp_hle::runtime::set_image_path(image.base(), exe);
    larp_hle::modules::kernel::set_title_args(exe, title_args);
    println!(
        "mapped at      {:#x} (preferred {:#x})",
        image.base(),
        image.info().image_base
    );
    let resolver = HleResolver::new(if strict {
        HostPolicy::none()
    } else {
        HostPolicy::default()
    });
    let wanted = |dll: &str| title_dll(&resolver.host, dll);
    let title_dir = exe.parent().unwrap_or(Path::new("."));
    // A missing manifest leaves id 0 and no storage quota.
    let manifest =
        std::fs::read_to_string(title_dir.join("MicrosoftGame.config")).unwrap_or_default();
    let title = larp_hle::runtime::Title::from_manifest(&manifest);
    let storage = cfg.data_subdir(&format!("{:08X}/storage", title.id))?;
    println!(
        "title          {:08X}, storage {} ({} MB)",
        title.id,
        storage.display(),
        title.storage_bytes >> 20
    );
    // The console's fixed drives: the package as `G:`, temporary files `T:`.
    larp_hle::modules::files::mount_at('G', title_dir);
    let temp = cfg.data_subdir(&format!("{:08X}/temp", title.id))?;
    larp_hle::modules::files::mount_at('T', &temp);
    larp_hle::runtime::set_title(larp_hle::runtime::Title { storage, ..title });
    larp_hle::console::set(match console {
        Console::SeriesX => larp_hle::console::Console::SeriesX,
        Console::SeriesS => larp_hle::console::Console::SeriesS,
    });
    println!("console        {}", larp_hle::console::current().name());
    larp_hle::cardmem::ask(card_budget.map(|mb| mb << 20));
    let dlls = larp_loader::load_title_dlls(image.info(), title_dir, &images, &wanted)?;
    for (name, dll) in &dlls {
        println!("title dll      {name} at {:#x}", dll.base());
        larp_hle::runtime::set_image_path(dll.base(), &title_dir.join(name));
    }

    let policy = match unimplemented {
        Unimplemented::Trap => UnimplementedPolicy::Trap,
        Unimplemented::Zero => UnimplementedPolicy::ReturnZero,
    };
    let with_dlls = WithTitleDlls {
        inner: &resolver,
        dlls: &dlls,
    };
    let show = |name: &str, report: BindReport| {
        println!(
            "bound          {name}: {} hle, {} host, {} title, {} missing",
            report.hle,
            report.host,
            report.title,
            report.missing.len()
        );
        for m in &report.missing {
            println!("  missing      {}!{}", m.dll, m.symbol);
        }
    };
    for (name, dll) in &dlls {
        show(name, dll.bind_imports(&with_dlls, policy)?);
    }
    let exe_name = exe.file_name().unwrap_or_default().to_string_lossy();
    show(&exe_name, image.bind_imports(&with_dlls, policy)?);
    if !execute {
        println!("not executing (pass --execute to start the title)");
        return Ok(());
    }
    // A DualSense's adaptive triggers from the title's pad effects: a hook on its pad apply, placed in the
    // image as it runs (relocated, its imports bound), as bandaid places it.
    larp_hle::modules::gameinput::dualsense::install_hook();
    // Which processors title threads run on, before anything starts one.
    larp_hle::modules::placement::start();
    // The settings file before the hooks that read it.
    larp_hle::settings::load(larp_hle::runtime::title().settings_file());
    larp_loader::report_crashes();
    larp_loader::log_crashes_to(temp.with_file_name("crashes.log"));
    larp_hle::modules::kernel::report_host_aborts();
    larp_hle::runtime::use_console_timers();
    // Every thread's stack when the title stops for good (the stall observer).
    larp_hle::modules::d3d12x::stacks_at_stall(larp_loader::dump_stacks);
    #[cfg(feature = "diagnostics")]
    diagnostics();
    // Before any hook: it aims the title's instructions at moved arrays, and a detour's copy of some would not follow.
    crate::subrender::recording_threads(&hash, image.base());
    bvh_builder(&image, &hash)?;
    crate::hooks::constant_uploads(&hash, image.base());
    crate::hooks::fence_wait(&hash, image.base());
    // An output size the title does not list, listed before the back
    // buffers' budget is sized from it (or a listed one in its place).
    crate::hooks::display_mode(&hash, image.base());
    crate::hooks::capacities(&hash, image.base());
    crate::pieces::install(&hash, image.base()).map_err(anyhow::Error::msg)?;
    crate::hooks::stream_pager(&hash, image.base(), stream_budget.map(|mb| mb << 20)).map_err(anyhow::Error::msg)?;
    crate::mips::install(&hash, image.base()).map_err(anyhow::Error::msg)?;
    crate::hooks::streamed_final(&hash, image.base());
    larp_hle::mouselook::install_for(&hash, image.base());
    crate::hooks::render_phases(&hash, image.base());
    crate::hooks::render_phases_create(&hash, image.base());
    crate::hooks::reflex(&hash, image.base());
    crate::hooks::global_tables(&hash, image.base());
    crate::hooks::descriptor_tables(&hash, image.base());
    crate::hooks::wcheap_final(&hash, image.base());
    dlss(&hash, &image)?;
    // After `dlss`, which may make the run's output another size.
    crate::hooks::display_report();
    crate::hooks::view_pool_free(&hash, image.base());
    crate::hooks::stream_band_choice(&hash, image.base());
    crate::hooks::settings(&hash, image.base());
    crate::hooks::lod_scale(&hash, image.base());
    larp_hle::debug::init(image.base(), image.info().size_of_image as usize);
    // The F10 Debug tab's weapon and vehicle tools: the title's natives bound and PLAYER_PED_ID detoured,
    // before the title runs (build 1.0.2.1 only; LARP_TEST_TOOLS=0 for none).
    larp_hle::trainer::install(image.base(), image.info().size_of_image as usize);
    crate::hooks::rain_height_range(&hash, image.base());
    crate::copyback::install(&hash, image.base()).map_err(anyhow::Error::msg)?;
    #[cfg(feature = "diagnostics")]
    crate::hooks::mip_counts(&hash, image.base());
    #[cfg(feature = "diagnostics")]
    crate::hooks::speech(&hash, image.base());
    crate::hooks::video_planes(&hash, image.base());
    crate::heap_events::heap_events(&hash, image.base());
    // The button prompts the title shows (`LARP_PROMPTS`): a hook on its UI movies, before it runs.
    button_prompts(&image, &hash);
    let late = LateDlls {
        host: resolver.host.clone(),
        title_dir: title_dir.to_owned(),
        cache_dir: images,
        policy,
        mapped: std::sync::Mutex::new(dlls.clone()),
        lock: LoaderLock::default(),
    };
    larp_hle::runtime::set_title_dll_loader(Box::new(move |file| {
        late.load(file, show).map_err(|e| format!("{e:#}"))
    }));
    // SAFETY: imports are bound; from here on we run title code.
    let main = unsafe { Arc::new(image).spawn_main(dlls, larp_hle::modules::placement::title_thread)? };
    let code = main
        .join()
        .map_err(|_| anyhow::anyhow!("title main thread panicked"))??;
    println!("title exited with {code}");
    Ok(())
}

/// The title's calls into the console's ray-tracing structure builder
/// (`XboxBvhBuilder.dll`) go to `larp_gpu::bvh`, which answers the prebuild with the host's
/// sizes and the build, rehydrate and copy calls with host structures alone (the prebuild with
/// the DLL's own when the host has no ray tracing), and the title's structure memory is the
/// layer's buffers (`crate::hooks::bvh_memory`). Only if all four imports are there and both
/// memory functions are detoured; else no import is touched (a detour placed runs the function
/// as it was), and nothing builds the title's structures.
fn bvh_builder(image: &larp_loader::LoadedImage, hash: &str) -> Result<()> {
    use larp_hle::bvh;
    const DLL: &str = "xboxbvhbuilder";
    const PREBUILD: &str = "?GetRaytracingAccelerationStructurePrebuildInfo@XboxBvhBuilder@@";
    let imports = [
        (PREBUILD, bvh::prebuild as *const () as usize),
        ("?BuildRaytracingAccelerationStructureBatched2X@XboxBvhBuilder@@", bvh::build as *const () as usize),
        ("?RehydrateRaytracingAccelerationStructureBatched2X@XboxBvhBuilder@@", bvh::rehydrate as *const () as usize),
        ("?CopyRaytracingAccelerationStructure@XboxBvhBuilder@@", bvh::copy as *const () as usize),
    ];
    // All four first: one missing, or bound to nothing (the prebuild's is called without host
    // ray tracing), leaves every slot as it was.
    let bound = |symbol: &str| image.bound_import(DLL, symbol).is_some_and(|(_, at)| at != 0);
    if let Some((missing, _)) = imports.iter().find(|(symbol, _)| !bound(symbol)) {
        tracing::warn!("hook: none for the ray-tracing structure builder: no bound import {missing}");
        return Ok(());
    }
    if !crate::hooks::bvh_memory(hash, image.base()) {
        tracing::warn!("hook: none for the ray-tracing structure builder: its structure memory's functions are not detoured");
        return Ok(());
    }
    let mut console_prebuild = 0;
    for (symbol, entry) in imports {
        let original = image.hook_import(DLL, symbol, entry)?;
        if symbol == PREBUILD {
            console_prebuild = original.unwrap_or(0);
        }
        tracing::debug!("hook: {symbol} (host ray tracing)");
    }
    bvh::now_hooked(console_prebuild);
    Ok(())
}

/// Unless `LARP_UPSCALER=off`: the title's FidelityFX upscaler is answered
/// by DLSS or FSR (`larp_gpu::dlss`, `larp_gpu::fsr`): the four
/// FidelityFX imports go to the layer and the title's upscaler pick is
/// detoured to the FidelityFX path. Everything is checked first (the build's
/// hooks, the imports, NGX and AMD's runtime on the host device); each of
/// the two missing is said, and with neither the title is left as it is.
fn dlss(hash: &str, image: &larp_loader::LoadedImage) -> Result<()> {
    if !hook_upscaler(hash, image)? {
        console_upscaler_size();
    }
    Ok(())
}

/// The output size the console's own FidelityFX upscaler (FSR4) is built
/// for: its shipping tables hold only the fixed 1920x1080 Quality ones. At
/// another output it says "Shipping FSR4 configuration mismatch:
/// maxUpscaleSize must be 1920x1080" and the title then divides by zero
/// (0xc0000094) right after the load.
const CONSOLE_FSR_OUTPUT: (u32, u32) = (1920, 1080);

/// The title's upscaler is left as it is ([`hook_upscaler`] placed nothing):
/// on a Series S the title takes the console's FidelityFX path by itself
/// (`larp_gpu::dlss`), whose code then runs, so the run's output size is
/// made the one it is built for ([`CONSOLE_FSR_OUTPUT`]) and that is said.
/// A Series X keeps its own upscaler (TAA2), at any size.
fn console_upscaler_size() {
    if larp_hle::console::current() != larp_hle::console::Console::SeriesS {
        return;
    }
    let (w, h) = CONSOLE_FSR_OUTPUT;
    if let Some(was) = larp_hle::settings::force_output_size(w, h) {
        println!(
            "resolution     the title's output size this run: {w}x{h} in place of {was}: without DLSS or FSR in its \
             place a Series S runs the console's own FSR4, built for {w}x{h} alone (any other size stops the game \
             at the load); DLSS or FSR (configure.cmd) or a Series X allows other sizes"
        );
        tracing::warn!(
            size = format_args!("{w}x{h}"),
            replaced = %was,
            "resolution: the console's own upscaler runs (no DLSS or FSR in its place), which takes this size alone"
        );
    }
}

/// [`dlss`]: places the hooks; whether the title's FidelityFX calls now
/// come to the layer (so the console's FidelityFX code never runs).
fn hook_upscaler(hash: &str, image: &larp_loader::LoadedImage) -> Result<bool> {
    use larp_hle::dlss;
    if !dlss::wanted() {
        return Ok(false);
    }
    let not_used = |why: &str| {
        println!("dlss           not used: {why}");
        dlss::not_used(why);
    };
    const DLL: &str = "amd_fidelityfx_loader_xbox";
    let Some(mode) = larp_game::hooks::hooks(hash).and_then(|h| h.upscaler_mode) else {
        not_used("no hooks for this build (the upscaler's pick)");
        return Ok(false);
    };
    let imports = [
        ("ffxCreateContext", dlss::create_context as *const () as usize),
        ("ffxDestroyContext", dlss::destroy_context as *const () as usize),
        ("ffxDispatch", dlss::dispatch as *const () as usize),
        ("ffxQuery", dlss::query as *const () as usize),
    ];
    if let Some((missing, _)) = imports.iter().find(|(symbol, _)| image.bound_import(DLL, symbol).is_none()) {
        not_used(&format!("no import {missing}"));
        return Ok(false);
    }
    // Each upscaler readied by itself: one missing leaves the other.
    let mut ready = false;
    for (upscaler, name, prepared) in [(dlss::DLSS, "DLSS", dlss::prepare()), (dlss::FSR, "FSR", larp_hle::fsr::prepare())] {
        match prepared {
            Ok(line) => {
                println!("dlss           {name}: {line}");
                ready = true;
            }
            Err(why) => {
                println!("dlss           {name} not there: {why}");
                dlss::missing(upscaler, &why);
            }
        }
    }
    if !ready {
        not_used("neither DLSS nor FSR is there");
        return Ok(false);
    }
    // The imports first: only the FidelityFX path calls them, and it is not
    // taken until the pick is detoured. The console's FidelityFX code is
    // never called.
    for (symbol, entry) in imports {
        image.hook_import(DLL, symbol, entry)?;
        tracing::debug!("hook: {symbol} (LARP_UPSCALER)");
    }
    if crate::hooks::upscaler_mode(image.base(), &mode) {
        // Frame generation goes by the upscaler dispatch's inputs.
        crate::hooks::camera_source(hash, image.base());
        // Each generator's answer: DLSS's where Streamline is set up,
        // AMD's where its runtime loads (`larp_hle::ffx::prepare`).
        for line in larp_hle::dlssfg::prepare() {
            println!("dlss           {line}");
        }
    }
    Ok(true)
}

/// The debugging aids (README): scheduled stack dumps.
#[cfg(feature = "diagnostics")]
fn diagnostics() {
    larp_loader::dump_stacks_on_schedule();
    larp_hle::modules::audio::timing_probe();
}

/// The button prompts (`larp_game::prompts`), from `LARP_PROMPTS`:
/// - `auto` (the default; unset, empty or unknown too): prompts follow the last
///   device used, prompts already on screen included: key caps after a key that
///   presses the pad, a mouse button, the wheel or a deliberate mouse movement;
///   PlayStation symbols after a DualSense or DualShock 4 (a Sony pad SDL
///   reads); the title's Xbox pictures after another pad. Until anything is
///   used, as a pad connected says ([`start_prompt_style`]).
/// - `playstation` (`ps`, `dualsense`): always PlayStation symbols.
/// - `keys` (`keycaps`, `keyboard`, `kb`): always key caps.
/// - `xbox`: the title's own Xbox pictures, no hook placed.
///
/// Key caps name the keys `bindings.ini` binds when mouse and keyboard is on,
/// else the stand-in pad's keys (`larp_core::pad::fallback_key`). Only in the
/// build the hook's offsets are known for (`larp_game::prompts::offsets`).
fn button_prompts(image: &larp_loader::LoadedImage, hash: &str) {
    use larp_game::prompts::{Style, hook::Pick};
    use larp_hle::modules::gameinput;
    let (styles, pick, label): (Vec<Style>, Pick, &str) =
        match prompts_asked(std::env::var_os("LARP_PROMPTS").as_deref()) {
            PromptsAsked::Xbox => {
                println!("prompts        Xbox pictures (LARP_PROMPTS=xbox): the title's own");
                return;
            }
            PromptsAsked::Forced(style) => (
                vec![style],
                Box::new(move || Some(style)),
                match style {
                    Style::PlayStation => "PlayStation symbols",
                    Style::KeyCaps => "keyboard key caps",
                },
            ),
            PromptsAsked::Auto => (
                vec![Style::KeyCaps, Style::PlayStation],
                Box::new(|| {
                    follow_last_input(
                        gameinput::last_input(),
                        start_prompt_style(gameinput::playstation_pad_connected(), gameinput::pad_connected()),
                    )
                }),
                "following the last device used",
            ),
        };
    let Some(offsets) = larp_game::prompts::offsets(hash) else {
        println!("prompts        {label}: not placed, no offsets for this build (Xbox pictures)");
        return;
    };
    if styles.contains(&Style::KeyCaps) && gameinput::mnk_enabled() {
        larp_game::prompts::use_bound_keys(gameinput::bound_keys());
    }
    // SAFETY: the mapped, bound image of the build the offsets are for; no title thread runs yet.
    match unsafe { larp_game::prompts::hook::install(image, offsets, styles, pick) } {
        Ok(()) => println!("prompts        {label}: hook placed"),
        Err(refused) => println!("prompts        {label}: not placed, {refused} (Xbox pictures)"),
    }
}

/// What `LARP_PROMPTS` asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PromptsAsked {
    /// `auto`, and unset, empty or unknown: follow the last device used.
    Auto,
    /// `xbox`: the title's own prompts.
    Xbox,
    /// `playstation` (`ps`, `dualsense`) or `keys` (`keycaps`, `keyboard`, `kb`).
    Forced(larp_game::prompts::Style),
}

/// `LARP_PROMPTS`, its case and surrounding blanks ignored; an unknown word
/// is said and read as `auto`.
fn prompts_asked(value: Option<&std::ffi::OsStr>) -> PromptsAsked {
    use larp_game::prompts::Style;
    let Some(value) = value else {
        return PromptsAsked::Auto;
    };
    let word = value.to_string_lossy().trim().to_ascii_lowercase();
    match word.as_str() {
        "xbox" => PromptsAsked::Xbox,
        "playstation" | "ps" | "dualsense" => PromptsAsked::Forced(Style::PlayStation),
        "keys" | "keycaps" | "keyboard" | "kb" => PromptsAsked::Forced(Style::KeyCaps),
        "" | "auto" => PromptsAsked::Auto,
        other => {
            tracing::warn!(value = other, "LARP_PROMPTS: not auto, xbox, playstation or keys; read as auto");
            PromptsAsked::Auto
        }
    }
}

/// What `LARP_PROMPTS=auto` shows before anything is used: PlayStation
/// symbols with a PlayStation pad connected, the stock Xbox prompts (`None`)
/// with another pad, else key caps (the keyboard is then the pad).
fn start_prompt_style(playstation_pad: bool, pad: bool) -> Option<larp_game::prompts::Style> {
    use larp_game::prompts::Style;
    if playstation_pad {
        Some(Style::PlayStation)
    } else if pad {
        None
    } else {
        Some(Style::KeyCaps)
    }
}

/// What `LARP_PROMPTS=auto` shows for the last device used: key caps for the
/// keyboard and mouse, PlayStation symbols for a PlayStation pad, and for
/// another pad PlayStation symbols when a PlayStation pad is connected too
/// (one pad seen twice, e.g. through a remapper's virtual pad), else the
/// stock Xbox prompts (`None`). `at_start` until anything is used.
fn follow_last_input(
    last: Option<larp_hle::modules::gameinput::LastInput>,
    at_start: Option<larp_game::prompts::Style>,
) -> Option<larp_game::prompts::Style> {
    use larp_game::prompts::Style;
    use larp_hle::modules::gameinput::LastInput;
    match last {
        None => at_start,
        Some(LastInput::KeyboardMouse) => Some(Style::KeyCaps),
        Some(LastInput::PlayStationPad) => Some(Style::PlayStation),
        Some(LastInput::Pad) => (at_start == Some(Style::PlayStation)).then_some(Style::PlayStation),
    }
}

#[cfg(test)]
mod prompt_style_tests {
    use super::{PromptsAsked, follow_last_input, prompts_asked, start_prompt_style};
    use larp_game::prompts::Style;
    use larp_hle::modules::gameinput::LastInput;
    use std::ffi::OsStr;

    #[test]
    fn prompts_variable_maps_each_word_to_its_style() {
        let asked = |v: &str| prompts_asked(Some(OsStr::new(v)));
        assert_eq!(prompts_asked(None), PromptsAsked::Auto, "unset");
        assert_eq!(asked("auto"), PromptsAsked::Auto);
        assert_eq!(asked("xbox"), PromptsAsked::Xbox);
        assert_eq!(asked(" XBOX "), PromptsAsked::Xbox);
        for v in ["playstation", "ps", "dualsense", " PS "] {
            assert_eq!(asked(v), PromptsAsked::Forced(Style::PlayStation), "{v:?}");
        }
        for v in ["keys", "keycaps", "keyboard", "kb", "Keys\r"] {
            assert_eq!(asked(v), PromptsAsked::Forced(Style::KeyCaps), "{v:?}");
        }
    }

    #[test]
    fn prompts_variable_reads_empty_and_unknown_as_auto() {
        for v in ["", "  ", "key", "playstation5", "1"] {
            assert_eq!(prompts_asked(Some(OsStr::new(v))), PromptsAsked::Auto, "{v:?}");
        }
    }

    #[test]
    fn before_anything_is_used_a_connected_pad_picks_the_style() {
        assert_eq!(start_prompt_style(true, true), Some(Style::PlayStation));
        assert_eq!(start_prompt_style(false, true), None);
        assert_eq!(start_prompt_style(false, false), Some(Style::KeyCaps));
    }

    #[test]
    fn auto_prompts_follow_the_last_device_used() {
        for at_start in [None, Some(Style::KeyCaps), Some(Style::PlayStation)] {
            assert_eq!(follow_last_input(None, at_start), at_start, "nothing used yet");
            assert_eq!(follow_last_input(Some(LastInput::KeyboardMouse), at_start), Some(Style::KeyCaps));
            assert_eq!(follow_last_input(Some(LastInput::PlayStationPad), at_start), Some(Style::PlayStation));
        }
        // Started on key caps with no pad, then picked up an Xbox pad.
        assert_eq!(follow_last_input(Some(LastInput::Pad), Some(Style::KeyCaps)), None);
        assert_eq!(follow_last_input(Some(LastInput::Pad), None), None);
        assert_eq!(follow_last_input(Some(LastInput::Pad), Some(Style::PlayStation)), Some(Style::PlayStation));
    }
}

/// DLLs the host or our runtime provide are never taken from the title.
fn title_dll(host: &larp_hle::HostPolicy, dll: &str) -> bool {
    !host.allows(dll) && !larp_hle::registry().iter().any(|m| m.serves(dll))
}

/// Title DLLs the title loads itself (`LoadLibrary`) that nothing imports,
/// e.g. The title's upscaler behind its FidelityFX loader.
struct LateDlls {
    host: larp_hle::HostPolicy,
    title_dir: std::path::PathBuf,
    cache_dir: std::path::PathBuf,
    policy: larp_loader::UnimplementedPolicy,
    /// Every title DLL mapped so far, to bind new ones against.
    mapped: std::sync::Mutex<Vec<(String, larp_loader::LoadedImage)>>,
    lock: LoaderLock,
}

impl LateDlls {
    /// Every `LoadLibrary` of the title comes here first. Returns a title
    /// image called `file`, mapping it and the title DLLs it needs first,
    /// binding them and running their `DllMain` on the calling thread, as
    /// the Windows loader would; `None` if `file` is no title image.
    fn load(
        &self,
        file: &str,
        show: impl Fn(&str, larp_loader::BindReport),
    ) -> Result<Option<usize>> {
        use larp_hle::runtime::{forget_image, image_named, set_image_path};
        // Waits while another thread initialises a DLL; a `DllMain` that
        // loads another DLL re-enters.
        self.lock.hold(|| {
            if let Some(base) = image_named(file) {
                return Ok(Some(base));
            }
            let new = {
                let mut mapped = self.mapped.lock().unwrap_or_else(|e| e.into_inner());
                let wanted = |dll: &str| title_dll(&self.host, dll) && image_named(dll).is_none();
                let new = larp_loader::load_title_dll(
                    file,
                    &self.title_dir,
                    &self.cache_dir,
                    &wanted,
                )?;
                let hle = larp_hle::HleResolver::new(self.host.clone());
                let old = larp_loader::WithTitleDlls {
                    inner: &hle,
                    dlls: &mapped,
                };
                let resolver = larp_loader::WithTitleDlls {
                    inner: &old,
                    dlls: &new,
                };
                for (name, dll) in &new {
                    println!(
                        "title dll      {name} at {:#x} (loaded by the title)",
                        dll.base()
                    );
                    show(name, dll.bind_imports(&resolver, self.policy)?);
                    set_image_path(dll.base(), &self.title_dir.join(name));
                }
                // Visible before their `DllMain`s run, which may load more.
                mapped.extend(new.iter().cloned());
                new
            };
            let failed = new.iter().enumerate().find_map(|(i, (name, dll))| {
                // SAFETY: bound above, dependencies attached first.
                let attached = unsafe { dll.attach() };
                attached
                    .err()
                    .map(|e| (i, e.context(format!("attaching {name}"))))
            });
            let Some((i, error)) = failed else {
                return Ok(new.last().map(|(_, dll)| dll.base()));
            };
            // As `LoadLibrary` does when a `DllMain` fails: detach what this
            // load attached (the failed one too) and unmap all of it.
            let bases: Vec<_> = new.iter().map(|(_, d)| d.base()).collect();
            self.mapped
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .retain(|(_, d)| !bases.contains(&d.base()));
            for (_, done) in new[..=i].iter().rev() {
                // SAFETY: attached (or failing to) on this thread just now.
                unsafe { done.detach() };
            }
            for (_, dll) in new {
                forget_image(dll.base());
                // SAFETY: detached, and no title code holds it yet.
                unsafe { dll.unload() };
            }
            Err(error)
        })
    }
}

/// The Windows loader lock's shape: one thread at a time, re-entered by
/// the thread that holds it.
#[derive(Default)]
struct LoaderLock {
    owner: std::sync::Mutex<(Option<std::thread::ThreadId>, usize)>,
    free: std::sync::Condvar,
}

impl LoaderLock {
    fn hold<T>(&self, f: impl FnOnce() -> T) -> T {
        let me = std::thread::current().id();
        let lock = || self.owner.lock().unwrap_or_else(|e| e.into_inner());
        {
            let mut owner = lock();
            while owner.0.is_some_and(|o| o != me) {
                owner = self.free.wait(owner).unwrap_or_else(|e| e.into_inner());
            }
            *owner = (Some(me), owner.1 + 1);
        }
        let result = f();
        let mut owner = lock();
        owner.1 -= 1;
        if owner.1 == 0 {
            owner.0 = None;
            self.free.notify_one();
        }
        result
    }
}
