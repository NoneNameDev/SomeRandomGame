//! The settings menu over the game: toggled with F10, driven by a pad's
//! d-pad or left stick, A and B and the shoulders, or by the keyboard's
//! arrows, Enter, Escape, Tab and the page keys (`crate::modules::gameinput`
//! gives the buttons held at each of its polls). While it is open, and
//! until everything is let go after it closes, the title is given no pad
//! or keyboard input. Drawn by `larp_gpu::overlay`.

use std::time::{Duration, Instant};

use larp_game::settings::{Page, When};
use larp_gpu::overlay::{self, Band, Panel, Row, Span, Tone};

use super::{Pick, QUEUED, State, file, save, state};

/// The menu's actions, as bits of what is held.
pub const UP: u32 = 1;
pub const DOWN: u32 = 2;
pub const LEFT: u32 = 4;
pub const RIGHT: u32 = 8;
pub const CONFIRM: u32 = 0x10;
pub const BACK: u32 = 0x20;
pub const PREV_PAGE: u32 = 0x40;
pub const NEXT_PAGE: u32 = 0x80;
pub const TOGGLE: u32 = 0x100;

const DIRECTIONS: u32 = UP | DOWN | LEFT | RIGHT;
/// A direction held repeats after this, then this often.
const REPEAT_AFTER: Duration = Duration::from_millis(350);
const REPEAT_EVERY: Duration = Duration::from_millis(90);

const COLUMNS: u16 = 76;
/// Options shown at once; the list scrolls past them.
const VISIBLE: usize = 14;
const LABEL_AT: u16 = 2;
const VALUE_AT: u16 = 34;
const WHEN_AT: u16 = 60;
/// Rows of the selected option's description.
const ABOUT_ROWS: usize = 2;
/// Rows of when its change takes effect.
const EFFECT_ROWS: usize = 2;

#[derive(Default)]
pub(super) struct Menu {
    open: bool,
    page: usize,
    /// Per page: the option the cursor is on and the first one shown.
    cursor: [usize; TAB_COUNT],
    top: [usize; TAB_COUNT],
    /// While a value is being chosen: its index in the option's picks
    /// (0 the default). On the Debug tab, `Some(0)` means live-stepping.
    edit: Option<usize>,
    /// What was held at the last poll.
    held: u32,
    /// The direction repeating and when it repeats next.
    repeat: Option<(u32, Instant)>,
    /// Closed, and the title gets nothing until all is let go.
    swallow: bool,
    /// A line for the next panel (a refused change or debug action result).
    note: Option<String>,
}

const PAGES: [Page; 2] = [Page::Picture, Page::Untested];
const DEBUG_PAGE: usize = 2;
const TAB_COUNT: usize = 3;
const TAB_NAMES: [&str; TAB_COUNT] = ["Picture", "Untested", "Debug"];

struct DebugItem {
    label: &'static str,
    about: &'static str,
    badge: &'static str,
}

const DEBUG_ITEMS: [DebugItem; 20] = [
    DebugItem {
        label: "Cash (+$10,000)",
        about: "Shows current player cash (build 1.0.2.1). Press Enter to immediately add +$10,000.",
        badge: "live",
    },
    DebugItem {
        label: "Cash (+$100,000)",
        about: "Press Enter to immediately add +$100,000 to player cash (clamped at $999,999,999).",
        badge: "live",
    },
    DebugItem {
        label: "Time of Day (HH:MM:SS)",
        about: "Live in-game clock (build 1.0.2.1). Press Enter to adjust live: Left/Right +/-1 hour, Up/Down +/-15 min.",
        badge: "live",
    },
    DebugItem {
        label: "Time Preset",
        about: "Instantly jumps time of day between Dawn (06:00), Noon (12:00), Sunset (18:30), and Night (23:00).",
        badge: "live",
    },
    DebugItem {
        label: "Freeze Time",
        about: "Locks the in-game clock at the current time so lighting and sun position never drift.",
        badge: "live",
    },
    DebugItem {
        label: "Classic Weather Fix",
        about: "Patches the weather manager (build 1.0.2.1) to walk all weather types on the game clock instead of staying stuck on one cycle.",
        badge: "live",
    },
    DebugItem {
        label: "Weather Entry",
        about: "Live weather entry / type index. Press Enter to step live: Left/Right by 1, Up/Down by 10.",
        badge: "live",
    },
    DebugItem {
        label: "Weather Cycle",
        about: "Live weather cycle index in the weather manager state. Press Enter, then Left/Right to step.",
        badge: "live",
    },
    DebugItem {
        label: "Weather Set",
        about: "Live weather set index in the weather manager state. Press Enter, then Left/Right to step.",
        badge: "live",
    },
    DebugItem {
        label: "Frame Generation",
        about: "Instantly cycles frame generation multiplier (off / 2x / 3x / 4x) at the next presented frame.",
        badge: "live",
    },
    DebugItem {
        label: "Frame Generator",
        about: "Instantly cycles active frame generation backend (auto / dlss / fsr / mfg).",
        badge: "live",
    },
    DebugItem {
        label: "Texture Drop (Mip Bias)",
        about: "Drops streamed textures by 0, 1, or 2 mip levels on the fly to free VRAM and prevent PCIe spillover.",
        badge: "live",
    },
    DebugItem {
        label: "Perf Overlay (F9)",
        about: "Shows or hides the top-left performance and memory telemetry panel.",
        badge: "live",
    },
    DebugItem {
        label: "Trim Driver RAM Cache",
        about: "Evicts mapped GPU driver shader-cache files (DXCache / D3DSCache / NV_Cache) from process Working Set RAM.",
        badge: "action",
    },
    DebugItem {
        label: "Save Pipeline Cache",
        about: "Flushes all compiled D3D12 pipelines to disk immediately so newly compiled shaders are never lost.",
        badge: "action",
    },
    DebugItem {
        label: "Profile Shaders (2s)",
        about: "Captures 2 seconds of live Dispatch/Draw/Mesh shader calls and writes Top-40 CS & GFX report to logs/shader_profile.txt.",
        badge: "action",
    },
    DebugItem {
        label: "Camera Pos & FOV",
        about: "Live world coordinates (X, Y, Z) and vertical FOV from the active viewport camera. Press Enter to refresh.",
        badge: "info",
    },
    DebugItem {
        label: "Process RAM (WS/Commit)",
        about: "Current working set and private committed memory of this process. Press Enter to refresh.",
        badge: "info",
    },
    DebugItem {
        label: "VRAM (Used / Budget)",
        about: "Current GPU video memory usage vs active VRAM budget. Press Enter to refresh.",
        badge: "info",
    },
    DebugItem {
        label: "Dump Thread Stacks",
        about: "Writes stack traces of all threads to the log for diagnosing hangs or frametime spikes.",
        badge: "action",
    },
];

/// The options of page `page`, by index into the state's: not one given
/// at the launch alone.
fn on_page(s: &State, page: usize) -> Vec<usize> {
    (0..s.opts.len())
        .filter(|&i| s.opts[i].def.page == PAGES[page] && !s.opts[i].def.at_launch())
        .collect()
}

/// Where `pick` stands in an option's picks: the default first.
fn index(pick: Pick) -> usize {
    pick.map_or(0, |i| i + 1)
}

fn pick(index: usize) -> Pick {
    index.checked_sub(1)
}

/// The menu's share of a poll of the input: `held`, the actions held now,
/// and whether anything at all is pressed. True if the title is to get no
/// input from this poll.
pub fn input(held: u32, anything: bool) -> bool {
    let mut guard = state();
    let Some(s) = guard.as_mut() else {
        return false;
    };
    let pressed = held & !s.menu.held;
    s.menu.held = held;
    if pressed & TOGGLE != 0 {
        if s.menu.open {
            close(s);
        } else {
            s.menu.open = true;
            s.menu.swallow = false;
            show(s);
        }
        return true;
    }
    if !s.menu.open {
        if s.menu.swallow && anything {
            return true;
        }
        s.menu.swallow = false;
        return false;
    }
    let now = Instant::now();
    let mut act = pressed;
    match s.menu.repeat {
        _ if pressed & DIRECTIONS != 0 => {
            let d = pressed & DIRECTIONS;
            s.menu.repeat = Some((d & d.wrapping_neg(), now + REPEAT_AFTER));
        }
        Some((d, _)) if held & d == 0 => s.menu.repeat = None,
        Some((d, at)) if now >= at => {
            act |= d;
            s.menu.repeat = Some((d, now + REPEAT_EVERY));
        }
        _ => {}
    }
    if act != 0 {
        act_on(s, act);
        if s.menu.open {
            show(s);
        }
    }
    true
}

fn close(s: &mut State) {
    s.menu.open = false;
    s.menu.edit = None;
    s.menu.repeat = None;
    s.menu.note = None;
    s.menu.swallow = true;
    overlay::hide();
}

fn act_on(s: &mut State, act: u32) {
    let page = s.menu.page;
    if page == DEBUG_PAGE {
        act_on_debug(s, act);
        return;
    }
    let list = on_page(s, page);
    let at = s.menu.cursor[page].min(list.len().saturating_sub(1));
    let Some(&o) = list.get(at) else { return };
    s.menu.note = None;
    if let Some(e) = s.menu.edit {
        let n = s.opts[o].def.choices.len() + 1;
        if act & (UP | LEFT) != 0 {
            s.menu.edit = Some((e + n - 1) % n);
        } else if act & (DOWN | RIGHT) != 0 {
            s.menu.edit = Some((e + 1) % n);
        } else if act & CONFIRM != 0 {
            s.menu.edit = None;
            change(s, o, pick(e));
        } else if act & BACK != 0 {
            s.menu.edit = None;
        }
        return;
    }
    if act & UP != 0 {
        s.menu.cursor[page] = (at + list.len() - 1) % list.len();
    } else if act & DOWN != 0 {
        s.menu.cursor[page] = (at + 1) % list.len();
    } else if act & (LEFT | PREV_PAGE) != 0 {
        s.menu.page = (page + TAB_COUNT - 1) % TAB_COUNT;
    } else if act & (RIGHT | NEXT_PAGE) != 0 {
        s.menu.page = (page + 1) % TAB_COUNT;
    } else if act & CONFIRM != 0 {
        match s.opts[o].def.env.filter(|_| s.opts[o].env.is_some()) {
            Some(var) => {
                s.menu.note = Some(format!(
                    "Fixed by {var} in the environment: not changed here."
                ))
            }
            None => s.menu.edit = Some(index(s.opts[o].wanted)),
        }
    } else if act & BACK != 0 {
        close(s);
        return;
    }
    // The cursor's row stays in view.
    let page = s.menu.page;
    let at = s.menu.cursor[page];
    let top = &mut s.menu.top[page];
    if at < *top {
        *top = at;
    } else if at >= *top + VISIBLE {
        *top = at + 1 - VISIBLE;
    }
}

fn act_on_debug(s: &mut State, act: u32) {
    let at = s.menu.cursor[DEBUG_PAGE].min(DEBUG_ITEMS.len() - 1);
    if s.menu.edit.is_some() {
        if act & (CONFIRM | BACK) != 0 {
            s.menu.edit = None;
            return;
        }
        let step = if act & LEFT != 0 {
            -1
        } else if act & RIGHT != 0 {
            1
        } else if act & UP != 0 {
            -10
        } else if act & DOWN != 0 {
            10
        } else {
            0
        };
        if step != 0 {
            let res = match at {
                2 => {
                    let delta_min = if act & LEFT != 0 {
                        -60
                    } else if act & RIGHT != 0 {
                        60
                    } else if act & UP != 0 {
                        -15
                    } else {
                        15
                    };
                    crate::debug::step_clock_minutes(delta_min)
                        .map(|(h, m, sec)| format!("Time of Day -> {h:02}:{m:02}:{sec:02}"))
                }
                6 => crate::debug::step_weather_entry(step).map(|v| format!("Weather entry -> #{v}")),
                7 => crate::debug::step_weather_cycle(step.clamp(-1, 1)).map(|v| format!("Weather cycle -> #{v}")),
                8 => crate::debug::step_weather_set(step.clamp(-1, 1)).map(|v| format!("Weather set -> #{v}")),
                _ => Ok(String::new()),
            };
            s.menu.note = Some(match res {
                Ok(msg) => msg,
                Err(err) => err,
            });
        }
        return;
    }

    s.menu.note = None;
    if act & UP != 0 {
        s.menu.cursor[DEBUG_PAGE] = (at + DEBUG_ITEMS.len() - 1) % DEBUG_ITEMS.len();
    } else if act & DOWN != 0 {
        s.menu.cursor[DEBUG_PAGE] = (at + 1) % DEBUG_ITEMS.len();
    } else if act & (LEFT | PREV_PAGE) != 0 {
        s.menu.page = (DEBUG_PAGE + TAB_COUNT - 1) % TAB_COUNT;
    } else if act & (RIGHT | NEXT_PAGE) != 0 {
        s.menu.page = (DEBUG_PAGE + 1) % TAB_COUNT;
    } else if act & BACK != 0 {
        close(s);
        return;
    } else if act & CONFIRM != 0 {
        match at {
            0 => {
                s.menu.note = Some(match crate::debug::add_cash(10_000) {
                    Ok(v) => format!("Cash +$10,000 -> ${v}"),
                    Err(e) => e,
                });
            }
            1 => {
                s.menu.note = Some(match crate::debug::add_cash(100_000) {
                    Ok(v) => format!("Cash +$100,000 -> ${v}"),
                    Err(e) => e,
                });
            }
            2 => {
                if crate::debug::clock_supported() {
                    s.menu.edit = Some(0);
                } else {
                    s.menu.note = Some("Clock controls unavailable: title bytes do not match build 1.0.2.1.".into());
                }
            }
            3 => {
                let presets: [(&str, i32, i32); 4] = [
                    ("Dawn", 6, 0),
                    ("Noon", 12, 0),
                    ("Sunset", 18, 30),
                    ("Night", 23, 0),
                ];
                let cur_h = crate::debug::read_clock().map_or(0, |(h, _, _)| h);
                let next = presets
                    .iter()
                    .position(|&(_, h, _)| h > cur_h)
                    .unwrap_or(0);
                let (name, h, m) = presets[next];
                s.menu.note = Some(match crate::debug::set_clock_hms(h, m, 0) {
                    Ok((hh, mm, ss)) => format!("Time Preset -> {name} ({hh:02}:{mm:02}:{ss:02})."),
                    Err(e) => e,
                });
            }
            4 => {
                s.menu.note = Some(match crate::debug::toggle_freeze_time() {
                    Ok(true) => "Freeze Time enabled.".into(),
                    Ok(false) => "Freeze Time disabled.".into(),
                    Err(e) => e,
                });
            }
            5 => {
                let target = !crate::debug::classic_weather_enabled();
                s.menu.note = Some(match crate::debug::set_classic_weather(target) {
                    Ok(msg) | Err(msg) => msg,
                });
            }
            6 | 7 | 8 => {
                if crate::debug::weather_supported() {
                    s.menu.edit = Some(0);
                } else {
                    s.menu.note = Some("Weather controls unavailable: title bytes do not match build 1.0.2.1.".into());
                }
            }
            9 => {
                let next = (larp_gpu::dlssfg::asked_count() + 1) % 4;
                let actual = larp_gpu::dlssfg::ask(next);
                let label = match next {
                    0 => "off",
                    1 => "2x",
                    2 => "3x",
                    _ => "4x",
                };
                s.menu.note = Some(format!("Frame Generation -> {label} (active generated frames: {actual})."));
            }
            10 => {
                let next = (larp_gpu::dlssfg::asked_generator() + 1) % 4;
                larp_gpu::dlssfg::ask_generator(if next == 0 { None } else { Some(next) });
                let label = match next {
                    1 => "dlss",
                    2 => "fsr",
                    3 => "mfg",
                    _ => "auto",
                };
                s.menu.note = Some(format!("Frame Generator -> {label}."));
            }
            11 => {
                let next = (larp_gpu::cardmem::texture_drop() + 1) % 3;
                larp_gpu::cardmem::ask_texture_drop(next);
                let st = larp_gpu::cardmem::texture_drop_status();
                s.menu.note = Some(if st.is_empty() {
                    format!("Texture Drop -> -{next} mip level(s).")
                } else {
                    format!("Texture Drop -> -{next} ({st})")
                });
            }
            12 => {
                larp_gpu::overlay::perf::toggle();
                let state_str = if larp_gpu::overlay::perf::shown() { "shown" } else { "hidden" };
                s.menu.note = Some(format!("Performance overlay (F9): {state_str}."));
            }
            13 => {
                let (freed, views) = larp_gpu::drivercache::trim_now();
                s.menu.note = Some(if views == 0 {
                    "No mapped driver shader-cache views found in process memory.".into()
                } else {
                    format!("Trimmed {views} driver cache views (-{freed} MB RAM working set).")
                });
            }
            14 => {
                larp_gpu::pipeline::save_pipeline_cache();
                s.menu.note = Some("Pipeline cache flushed to disk.".into());
            }
            15 => {
                s.menu.note = Some(larp_gpu::shader_profile::start(2));
            }
            16 => {
                if let Some(([x, y, z], fov)) = larp_gpu::dlssfg::last_camera() {
                    s.menu.note = Some(format!("Camera: X={x:.1} Y={y:.1} Z={z:.1} | FOV={fov:.1} deg"));
                } else {
                    s.menu.note = Some("Camera position not captured yet (requires upscaler dispatch).".into());
                }
            }
            17 => {
                if let Some((ws, commit)) = crate::debug::process_ram_mb() {
                    s.menu.note = Some(format!("Process RAM: {ws} MB working set / {commit} MB private commit."));
                }
            }
            18 => {
                if let Some((used, budget)) = larp_gpu::cardmem::vram_mb() {
                    s.menu.note = Some(format!("VRAM: {used} MB used / {budget} MB budget."));
                } else {
                    s.menu.note = Some("VRAM telemetry not available yet.".into());
                }
            }
            19 => {
                larp_loader::dump_stacks();
                s.menu.note = Some("Thread stacks dumped to log.".into());
            }
            _ => {}
        }
    }
    let at = s.menu.cursor[DEBUG_PAGE];
    let top = &mut s.menu.top[DEBUG_PAGE];
    if at < *top {
        *top = at;
    } else if at >= *top + VISIBLE {
        *top = at + 1 - VISIBLE;
    }
}

/// The file's value of option `o` becomes `to`: written to the file at
/// once, and given to the title at once or at the next start.
fn change(s: &mut State, o: usize, to: Pick) {
    let opt = &mut s.opts[o];
    if opt.wanted == to {
        return;
    }
    let (was, def) = (opt.text(opt.wanted), opt.def);
    opt.wanted = to;
    let text = to.map_or("default", |i| def.choices[i].text);
    s.file.set(def.key, text, def.page);
    let saved = match save(&s.path, &s.file.text()) {
        Ok(()) => format!("written to {}", s.path.display()),
        Err(e) => format!("not written to {} ({e})", s.path.display()),
    };
    let opt = &mut s.opts[o];
    let when = match opt.when(s.live) {
        w @ (When::Now | When::Reset) if !def.target.in_block() => {
            opt.running = to;
            super::ours(def.target, to.map(|i| def.choices[i].value));
            if w == When::Now { "at once, by the layer" } else { "at the title's frame reset, which the layer asks for" }
                .to_owned()
        }
        w @ (When::Now | When::Reset) => {
            opt.queued = Some(to);
            QUEUED.store(true, std::sync::atomic::Ordering::Release);
            if w == When::Now { "at once" } else { "at once, by the title's frame reset" }.to_owned()
        }
        When::Start(why) => format!("at the next start ({why})"),
    };
    println!(
        "settings       menu: {} {} -> {}, {when}; {saved}",
        def.key,
        was,
        opt.text(to)
    );
}

/// Words of `text` in lines of at most `width` characters.
fn wrap(text: &str, width: usize) -> Vec<String> {
    let mut lines = vec![String::new()];
    for word in text.split_whitespace() {
        let line = lines.last_mut().expect("one line at least");
        if !line.is_empty() && line.len() + 1 + word.len() > width {
            lines.push(word.to_owned());
        } else {
            if !line.is_empty() {
                line.push(' ');
            }
            line.push_str(word);
        }
    }
    lines
}

fn span(column: u16, text: impl Into<String>, tone: Tone) -> Span {
    Span {
        column,
        text: text.into(),
        tone,
    }
}

fn row(band: Band, spans: Vec<Span>) -> Row {
    Row { band, spans }
}

fn rule() -> Row {
    row(Band::Rule, Vec::new())
}

fn when_text(when: When) -> (&'static str, Tone) {
    match when {
        When::Now => ("now", Tone::Now),
        When::Reset => ("now, resets", Tone::Now),
        When::Start(_) => ("next start", Tone::Later),
    }
}

/// The panel for the menu as it stands, shown from the next present.
fn show(s: &State) {
    let page = s.menu.page;
    let mut rows = Vec::new();
    let mut title = vec![span(1, "Settings", Tone::Heading)];
    let mut column = 38;
    for (i, name) in TAB_NAMES.iter().enumerate() {
        let tone = if i == page { Tone::Value } else { Tone::Dim };
        let text = if i == page {
            format!("[{name}]")
        } else {
            format!(" {name} ")
        };
        let width = text.len() as u16 + 2;
        title.push(span(column, text, tone));
        column += width;
    }
    rows.push(row(Band::Title, title));
    if page == DEBUG_PAGE {
        show_debug(s, rows);
        return;
    }
    let list = on_page(s, page);
    let at = s.menu.cursor[page].min(list.len().saturating_sub(1));
    let top = s.menu.top[page];
    let about_page = match PAGES[page] {
        Page::Picture => "Read in the title's code.",
        Page::Untested => "Read by the title; their effect on this host is not known.",
    };
    rows.push(row(
        Band::Plain,
        vec![
            span(1, about_page, Tone::Dim),
            span(WHEN_AT + 6, format!("{}/{}", at + 1, list.len()), Tone::Dim),
        ],
    ));
    rows.push(rule());
    for slot in 0..VISIBLE {
        let Some(&o) = list.get(top + slot) else {
            rows.push(row(Band::Plain, Vec::new()));
            continue;
        };
        let opt = &s.opts[o];
        let selected = top + slot == at;
        let label_tone = if selected { Tone::Heading } else { Tone::Text };
        let mut spans = vec![span(LABEL_AT, opt.def.label, label_tone)];
        match (&opt.env, s.menu.edit.filter(|_| selected)) {
            (Some((text, _)), _) => {
                spans.push(span(VALUE_AT, text.clone(), Tone::Fixed));
                spans.push(span(WHEN_AT, "environment", Tone::Fixed));
            }
            (None, Some(e)) => {
                spans.push(span(
                    VALUE_AT,
                    format!("< {} >", opt.text(pick(e))),
                    Tone::Value,
                ));
                let (w, t) = when_text(opt.when(s.live));
                spans.push(span(WHEN_AT, w, t));
            }
            (None, None) => {
                spans.push(span(VALUE_AT, opt.text(opt.wanted), Tone::Value));
                let (w, t) = when_text(opt.when(s.live));
                spans.push(span(WHEN_AT, w, t));
            }
        }
        rows.push(row(
            if selected {
                Band::Selected
            } else {
                Band::Plain
            },
            spans,
        ));
    }
    rows.push(rule());
    let selected = list.get(at).map(|&o| &s.opts[o]);
    let mut about = selected.map_or_else(Vec::new, |o| wrap(o.def.about, (COLUMNS - 2) as usize));
    about.resize(ABOUT_ROWS, String::new());
    for line in about.into_iter().take(ABOUT_ROWS) {
        rows.push(row(Band::Plain, vec![span(1, line, Tone::Text)]));
    }
    let (effect, effect_tone, state_line) = match selected {
        Some(o) => match (&o.env, o.def.env) {
            (Some((text, _)), Some(var)) => (
                format!("Fixed by {var}={text} in the environment; the file's value is not used."),
                Tone::Fixed,
                String::new(),
            ),
            _ => {
                let when = o.when(s.live);
                let tone = if matches!(when, When::Now | When::Reset) {
                    Tone::Now
                } else {
                    Tone::Later
                };
                let running = if o.wanted != o.running && !matches!(when, When::Now | When::Reset) {
                    format!("This run: {}.", o.text(o.running))
                } else {
                    super::ours_status(o.def.target)
                };
                (file::when(when), tone, running)
            }
        },
        None => (String::new(), Tone::Dim, String::new()),
    };
    let mut effect = wrap(&effect, (COLUMNS - 2) as usize);
    effect.resize(EFFECT_ROWS, String::new());
    for line in effect.into_iter().take(EFFECT_ROWS) {
        rows.push(row(Band::Plain, vec![span(1, line, effect_tone)]));
    }
    let line = s.menu.note.clone().unwrap_or(state_line);
    rows.push(row(Band::Plain, vec![span(1, line, Tone::Later)]));
    if s.manager.is_none() && selected.is_some_and(|o| o.def.target.in_block()) {
        let last = rows.len() - 1;
        rows[last] = row(
            Band::Plain,
            vec![span(
                1,
                "No hooks for this build: the title's settings are not changed.",
                Tone::Fixed,
            )],
        );
    }
    rows.push(rule());
    let hints = if s.menu.edit.is_some() {
        "Left/Right choose   A/Enter set   B/Esc cancel"
    } else {
        "Up/Down move   Left/Right page   A/Enter change   B/Esc close   F10 hide"
    };
    rows.push(row(Band::Plain, vec![span(1, hints, Tone::Dim)]));
    overlay::show(Panel {
        columns: COLUMNS,
        rows,
    });
}

fn show_debug(s: &State, mut rows: Vec<Row>) {
    let at = s.menu.cursor[DEBUG_PAGE].min(DEBUG_ITEMS.len() - 1);
    let top = s.menu.top[DEBUG_PAGE];
    let cash = crate::debug::read_cash();
    let clock = crate::debug::read_clock();
    let freeze = crate::debug::freeze_time_enabled();
    let weather = crate::debug::read_weather();
    let classic = crate::debug::classic_weather_enabled();
    let ram = crate::debug::process_ram_mb();
    let vram = larp_gpu::cardmem::vram_mb();
    let cam = larp_gpu::dlssfg::last_camera();
    let fg_count = larp_gpu::dlssfg::asked_count();
    let fg_gen = larp_gpu::dlssfg::asked_generator();
    let tex_drop = larp_gpu::cardmem::texture_drop();
    let prof_status = larp_gpu::shader_profile::status();
    let perf_on = larp_gpu::overlay::perf::shown();

    rows.push(row(
        Band::Plain,
        vec![
            span(1, "Time, weather, FG, memory, camera, and shader profiler.", Tone::Dim),
            span(WHEN_AT + 6, format!("{}/{}", at + 1, DEBUG_ITEMS.len()), Tone::Dim),
        ],
    ));
    rows.push(rule());

    for slot in 0..VISIBLE {
        let idx = top + slot;
        let Some(item) = DEBUG_ITEMS.get(idx) else {
            rows.push(row(Band::Plain, Vec::new()));
            continue;
        };
        let selected = idx == at;
        let editing = selected && s.menu.edit.is_some();
        let label_tone = if selected { Tone::Heading } else { Tone::Text };
        let (val_text, val_tone) = match idx {
            0 => match cash {
                Some(v) => (format!("${v} [+$10k]"), Tone::Now),
                None => ("n/a".into(), Tone::Fixed),
            },
            1 => {
                if cash.is_some() {
                    ("[+$100,000]".into(), Tone::Now)
                } else {
                    ("n/a".into(), Tone::Fixed)
                }
            }
            2 => match clock {
                Some((h, m, sec)) => {
                    let t = format!("{h:02}:{m:02}:{sec:02}");
                    (if editing { format!("< {t} >") } else { t }, Tone::Now)
                }
                None => ("n/a".into(), Tone::Fixed),
            },
            3 => {
                if clock.is_some() {
                    ("[Next Preset]".into(), Tone::Value)
                } else {
                    ("n/a".into(), Tone::Fixed)
                }
            }
            4 => {
                if clock.is_some() {
                    (if freeze { "on".into() } else { "off".into() }, if freeze { Tone::Now } else { Tone::Value })
                } else {
                    ("n/a".into(), Tone::Fixed)
                }
            }
            5 => {
                if weather.is_some() {
                    (if classic { "on".into() } else { "off".into() }, if classic { Tone::Now } else { Tone::Value })
                } else {
                    ("n/a".into(), Tone::Fixed)
                }
            }
            6 => match weather {
                Some(w) => {
                    let s_val = format!("#{} / {}", w.entry, w.types_count);
                    (if editing { format!("< {s_val} >") } else { s_val }, Tone::Value)
                }
                None => ("n/a".into(), Tone::Fixed),
            },
            7 => match weather {
                Some(w) => {
                    let s_val = format!("#{}", w.cycle);
                    (if editing { format!("< {s_val} >") } else { s_val }, Tone::Value)
                }
                None => ("n/a".into(), Tone::Fixed),
            },
            8 => match weather {
                Some(w) => {
                    let s_val = format!("#{}", w.set);
                    (if editing { format!("< {s_val} >") } else { s_val }, Tone::Value)
                }
                None => ("n/a".into(), Tone::Fixed),
            },
            9 => {
                let txt = match fg_count {
                    0 => "off",
                    1 => "2x",
                    2 => "3x",
                    _ => "4x",
                };
                (txt.into(), if fg_count > 0 { Tone::Now } else { Tone::Value })
            }
            10 => {
                let txt = match fg_gen {
                    1 => "dlss",
                    2 => "fsr",
                    3 => "mfg",
                    _ => "auto",
                };
                (txt.into(), Tone::Value)
            }
            11 => {
                let txt = match tex_drop {
                    0 => "0 (full)",
                    1 => "-1 mip",
                    _ => "-2 mips",
                };
                (txt.into(), if tex_drop > 0 { Tone::Later } else { Tone::Value })
            }
            12 => (
                if perf_on { "shown".into() } else { "hidden".into() },
                if perf_on { Tone::Now } else { Tone::Value },
            ),
            13 => ("[Run Trim]".into(), Tone::Now),
            14 => ("[Save Now]".into(), Tone::Now),
            15 => (prof_status.clone(), Tone::Now),
            16 => match cam {
                Some(([x, y, z], fov)) => (format!("{x:.0},{y:.0},{z:.0} ({fov:.0}d)"), Tone::Value),
                None => ("n/a".into(), Tone::Dim),
            },
            17 => match ram {
                Some((ws, commit)) => (format!("{ws} / {commit} MB"), Tone::Value),
                None => ("n/a".into(), Tone::Dim),
            },
            18 => match vram {
                Some((used, budget)) => (format!("{used} / {budget} MB"), Tone::Value),
                None => ("n/a".into(), Tone::Dim),
            },
            19 => ("[Dump]".into(), Tone::Later),
            _ => (String::new(), Tone::Dim),
        };
        let spans = vec![
            span(LABEL_AT, item.label, label_tone),
            span(VALUE_AT, val_text, val_tone),
            span(WHEN_AT, item.badge, Tone::Now),
        ];
        rows.push(row(
            if selected { Band::Selected } else { Band::Plain },
            spans,
        ));
    }

    rows.push(rule());
    let mut about = wrap(DEBUG_ITEMS[at].about, (COLUMNS - 2) as usize);
    about.resize(ABOUT_ROWS, String::new());
    for line in about.into_iter().take(ABOUT_ROWS) {
        rows.push(row(Band::Plain, vec![span(1, line, Tone::Text)]));
    }
    let build_line = match crate::debug::image_info() {
        Some((base, size, true)) => format!("Title image: {base:#x} ({} MB) — weather hooks ready (1.0.2.1).", size >> 20),
        Some((base, size, false)) => format!("Title image: {base:#x} ({} MB) — weather offsets not matched.", size >> 20),
        None => "Title image: not registered.".into(),
    };
    rows.push(row(Band::Plain, vec![span(1, build_line, Tone::Dim)]));
    rows.push(row(Band::Plain, Vec::new()));
    let note = s.menu.note.clone().unwrap_or_default();
    rows.push(row(Band::Plain, vec![span(1, note, Tone::Now)]));
    rows.push(rule());
    let hints = if s.menu.edit.is_some() {
        "Left/Right +/-1   Up/Down +/-10   A/Enter or B/Esc done"
    } else {
        "Up/Down move   Left/Right page   A/Enter run/toggle   B/Esc close   F10 hide"
    };
    rows.push(row(Band::Plain, vec![span(1, hints, Tone::Dim)]));
    overlay::show(Panel {
        columns: COLUMNS,
        rows,
    });
}
