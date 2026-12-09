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
/// The test tools (cash, weapons, vehicles, the value search): the items of [`DEBUG_ITEMS`] from
/// [`CASH_ITEM`] on, on a page of their own.
const CHEAT_PAGE: usize = 3;
const TAB_COUNT: usize = 4;
const TAB_NAMES: [&str; TAB_COUNT] = ["Picture", "Untested", "Debug", "Cheat Menu"];

/// Item ids past [`DEBUG_ITEMS`]: the Cheat Menu's toggles (`crate::trainer::TOGGLES`, from
/// [`TOGGLE_BASE`]) and one-off tools (`crate::trainer::TOOLS`, from [`TOOL_BASE`]).
const TOGGLE_BASE: usize = 100;
const TOOL_BASE: usize = 200;

/// The Cheat Menu's items in the order shown: the player, weapons, vehicles, the world, then cash and
/// the value search.
const CHEAT_ORDER: [usize; 36] = [
    // The player.
    TOGGLE_BASE, // God Mode
    TOGGLE_BASE + 1, // Invisible
    TOGGLE_BASE + 2, // Never Wanted
    TOGGLE_BASE + 3, // Police Ignore You
    TOGGLE_BASE + 4, // Infinite Stamina
    TOOL_BASE,       // Heal
    TOOL_BASE + 1,   // Clear Wanted Level
    TOOL_BASE + 2,   // Teleport To Waypoint
    // Weapons.
    WEAPON_ITEM,
    TOGGLE_BASE + 5, // Infinite Ammo, No Reload
    // Vehicles.
    VEHICLE_ITEM,
    TOOL_BASE + 3,   // Repair Vehicle
    TOOL_BASE + 4,   // Flip Vehicle
    TOGGLE_BASE + 6, // Vehicle God Mode
    TOOL_BASE + 14,  // Make This Vehicle Yours
    // The world.
    TOGGLE_BASE + 7,  // No Traffic
    TOGGLE_BASE + 8,  // No Pedestrians
    TOGGLE_BASE + 9,  // Slow Motion
    TOGGLE_BASE + 10, // Freeze Clock
    TOOL_BASE + 5,    // Time 07:00
    TOOL_BASE + 6,    // Time 12:00
    TOOL_BASE + 7,    // Time 19:00
    TOOL_BASE + 8,    // Time 00:00
    TOOL_BASE + 9,    // Clear Area
    // Money.
    CASH_ITEM,
    TOOL_BASE + 10, // Fill Wallet ($20,000)
    TOOL_BASE + 11, // BuckMe +$100,000
    TOOL_BASE + 12, // BuckMe +$1,000,000
    TOOL_BASE + 13, // BuckMe = $999,999,999
    // The value search.
    VALUE_ITEM,
    NEW_SEARCH_ITEM,
    NEXT_SEARCH_ITEM,
    RESULTS_ITEM,
    SET_RESULTS_ITEM,
    WATCH_ITEM,
    SCAN_ITEM,
];

/// The items page `page` shows, by id (the Debug page: [`DEBUG_ITEMS`] up to the test tools).
fn page_items(page: usize) -> Vec<usize> {
    if page == CHEAT_PAGE {
        CHEAT_ORDER.to_vec()
    } else {
        (0..CASH_ITEM).collect()
    }
}

/// An item's label, description and badge, by id.
fn item_text(id: usize) -> (&'static str, &'static str, &'static str) {
    if id >= TOOL_BASE {
        let t = &crate::trainer::TOOLS[id - TOOL_BASE];
        (t.label, t.about, "run")
    } else if id >= TOGGLE_BASE {
        let t = &crate::trainer::TOGGLES[id - TOGGLE_BASE];
        (t.label, t.about, "toggle")
    } else {
        let d = &DEBUG_ITEMS[id];
        (d.label, d.about, d.badge)
    }
}

struct DebugItem {
    label: &'static str,
    about: &'static str,
    badge: &'static str,
}

/// The Debug page's test controls, after the others: player cash, the script table scan, and the
/// value search (`crate::memtool`): the value, a new and a next search, the places found, writing
/// the value to them, a write watch on the first.
const CASH_ITEM: usize = 18;
const SCAN_ITEM: usize = 19;
const VALUE_ITEM: usize = 20;
const NEW_SEARCH_ITEM: usize = 21;
const NEXT_SEARCH_ITEM: usize = 22;
const RESULTS_ITEM: usize = 23;
const SET_RESULTS_ITEM: usize = 24;
const WATCH_ITEM: usize = 25;
/// The weapon and vehicle tools (`crate::trainer`): a list to pick from, Enter gives or spawns.
const WEAPON_ITEM: usize = 26;
const VEHICLE_ITEM: usize = 27;
/// What each list shows while it is not being browsed: the last one picked.
static WEAPON_AT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
static VEHICLE_AT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

const DEBUG_ITEMS: [DebugItem; 28] = [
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
    DebugItem {
        label: "Cash / BuckMe",
        about: "Your pocket cash and BuckMe (bank) as the game counts them. Enter reads them again. The rows below change \
                them (after Kerosene's wallet).",
        badge: "test",
    },
    DebugItem {
        label: "Scan Script Tables",
        about: "For the coming weapon and vehicle tools: finds the game's tables of script functions in its memory and \
                writes them to logs\\native-scan.txt. Run it in gameplay; read only.",
        badge: "test",
    },
    DebugItem {
        label: "Search Value",
        about: "The number to search for (cash, ammo on screen). Enter: edit. Left/Right pick the digit, Up/Down change it; \
                Enter or Esc ends.",
        badge: "test",
    },
    DebugItem {
        label: "New Search",
        about: "Finds every place in the game's memory holding the value now. Reads all of its memory: about a minute.",
        badge: "test",
    },
    DebugItem {
        label: "Next Search",
        about: "Change the number in the game (spend, shoot), set the new value above, then this keeps only the places \
                holding it now.",
        badge: "test",
    },
    DebugItem {
        label: "Search Results",
        about: "Places found. Enter writes the first 32 and the memory around the first to logs\\value-search.txt.",
        badge: "test",
    },
    DebugItem {
        label: "Write Value To Results",
        about: "Writes the value above into every place found (32 at most): set cash or ammo once the search found it.",
        badge: "test",
    },
    DebugItem {
        label: "Watch Writes",
        about: "Logs which game code writes the first place found (pick up or buy a weapon meanwhile). Enter starts, Enter \
                again ends and writes logs\\write-watch.txt.",
        badge: "test",
    },
    DebugItem {
        label: "Give Weapon",
        about: "Enter: pick a weapon (Left/Right one, Up/Down ten), Enter again gives it with full ammo, in hand. A full \
                kind (2 long guns, 2 handguns, 1 melee) has one replaced. List: trainer\\weapons.txt.",
        badge: "test",
    },
    DebugItem {
        label: "Spawn Vehicle",
        about: "Enter: pick a vehicle (Left/Right one, Up/Down ten), Enter again spawns it in front of you and seats you \
                in it. List: trainer\\vehicles.txt.",
        badge: "test",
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
    if page == DEBUG_PAGE || page == CHEAT_PAGE {
        act_on_debug(s, act, page);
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

fn act_on_debug(s: &mut State, act: u32, page: usize) {
    let items = page_items(page);
    let count = items.len();
    let local = s.menu.cursor[page].min(count - 1);
    let at = items[local];
    if let Some(pick) = s.menu.edit
        && (at == WEAPON_ITEM || at == VEHICLE_ITEM)
    {
        // Browsing a list: `edit` is the entry picked.
        let lists = crate::trainer::lists();
        let n = if at == WEAPON_ITEM { lists.weapons.len() } else { lists.vehicles.len() };
        if act & BACK != 0 || n == 0 {
            s.menu.edit = None;
        } else if act & CONFIRM != 0 {
            s.menu.edit = None;
            let res = if at == WEAPON_ITEM {
                WEAPON_AT.store(pick, std::sync::atomic::Ordering::Relaxed);
                crate::trainer::give_weapon(lists.weapons[pick].0)
            } else {
                VEHICLE_AT.store(pick, std::sync::atomic::Ordering::Relaxed);
                crate::trainer::spawn_vehicle(lists.vehicles[pick].0)
            };
            s.menu.note = Some(match res {
                Ok(msg) | Err(msg) => msg,
            });
        } else {
            let step: isize = if act & LEFT != 0 {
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
            s.menu.edit = Some((pick as isize + step).rem_euclid(n as isize) as usize);
        }
        return;
    }
    if let Some(digit) = s.menu.edit
        && at == VALUE_ITEM
    {
        // The value's editing: the digit picked is `edit` (0: ones).
        if act & (CONFIRM | BACK) != 0 {
            s.menu.edit = None;
        } else if act & LEFT != 0 {
            s.menu.edit = Some((digit + 1).min(9));
        } else if act & RIGHT != 0 {
            s.menu.edit = Some(digit.saturating_sub(1));
        } else if act & (UP | DOWN) != 0 {
            let unit = 10i64.pow(digit as u32);
            crate::memtool::step_value(if act & UP != 0 { unit } else { -unit });
        }
        return;
    }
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
                0 => {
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
                4 => crate::debug::step_weather_entry(step).map(|v| format!("Weather entry -> #{v}")),
                5 => crate::debug::step_weather_cycle(step.clamp(-1, 1)).map(|v| format!("Weather cycle -> #{v}")),
                6 => crate::debug::step_weather_set(step.clamp(-1, 1)).map(|v| format!("Weather set -> #{v}")),
                CASH_ITEM => {
                    let delta: i64 = if act & LEFT != 0 {
                        -10_000
                    } else if act & RIGHT != 0 {
                        10_000
                    } else if act & UP != 0 {
                        1_000_000
                    } else {
                        -1_000_000
                    };
                    crate::debug::add_cash(delta).map(|v| format!("Cash -> ${v}"))
                }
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
        s.menu.cursor[page] = (local + count - 1) % count;
    } else if act & DOWN != 0 {
        s.menu.cursor[page] = (local + 1) % count;
    } else if act & (LEFT | PREV_PAGE) != 0 {
        s.menu.page = (page + TAB_COUNT - 1) % TAB_COUNT;
    } else if act & (RIGHT | NEXT_PAGE) != 0 {
        s.menu.page = (page + 1) % TAB_COUNT;
    } else if act & BACK != 0 {
        close(s);
        return;
    } else if act & CONFIRM != 0 {
        match at {
            0 => {
                if crate::debug::clock_supported() {
                    s.menu.edit = Some(0);
                } else {
                    s.menu.note = Some("Clock controls unavailable: title bytes do not match build 1.0.2.1.".into());
                }
            }
            1 => {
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
            2 => {
                s.menu.note = Some(match crate::debug::toggle_freeze_time() {
                    Ok(true) => "Freeze Time enabled.".into(),
                    Ok(false) => "Freeze Time disabled.".into(),
                    Err(e) => e,
                });
            }
            3 => {
                let target = !crate::debug::classic_weather_enabled();
                s.menu.note = Some(match crate::debug::set_classic_weather(target) {
                    Ok(msg) | Err(msg) => msg,
                });
            }
            4 | 5 | 6 => {
                if crate::debug::weather_supported() {
                    s.menu.edit = Some(0);
                } else {
                    s.menu.note = Some("Weather controls unavailable: title bytes do not match build 1.0.2.1.".into());
                }
            }
            7 => {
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
            8 => {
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
            9 => {
                let next = (larp_gpu::cardmem::texture_drop() + 1) % 3;
                larp_gpu::cardmem::ask_texture_drop(next);
                let st = larp_gpu::cardmem::texture_drop_status();
                s.menu.note = Some(if st.is_empty() {
                    format!("Texture Drop -> -{next} mip level(s).")
                } else {
                    format!("Texture Drop -> -{next} ({st})")
                });
            }
            10 => {
                larp_gpu::overlay::perf::toggle();
                let state_str = if larp_gpu::overlay::perf::shown() { "shown" } else { "hidden" };
                s.menu.note = Some(format!("Performance overlay (F9): {state_str}."));
            }
            11 => {
                let (freed, views) = larp_gpu::drivercache::trim_now();
                s.menu.note = Some(if views == 0 {
                    "No mapped driver shader-cache views found in process memory.".into()
                } else {
                    format!("Trimmed {views} driver cache views (-{freed} MB RAM working set).")
                });
            }
            12 => {
                larp_gpu::pipeline::save_pipeline_cache();
                s.menu.note = Some("Pipeline cache flushed to disk.".into());
            }
            13 => {
                s.menu.note = Some(larp_gpu::shader_profile::start(2));
            }
            14 => {
                if let Some(([x, y, z], fov)) = larp_gpu::dlssfg::last_camera() {
                    s.menu.note = Some(format!("Camera: X={x:.1} Y={y:.1} Z={z:.1} | FOV={fov:.1} deg"));
                } else {
                    s.menu.note = Some("Camera position not captured yet (requires upscaler dispatch).".into());
                }
            }
            15 => {
                if let Some((ws, commit)) = crate::debug::process_ram_mb() {
                    s.menu.note = Some(format!("Process RAM: {ws} MB working set / {commit} MB private commit."));
                }
            }
            16 => {
                if let Some((used, budget)) = larp_gpu::cardmem::vram_mb() {
                    s.menu.note = Some(format!("VRAM: {used} MB used / {budget} MB budget."));
                } else {
                    s.menu.note = Some("VRAM telemetry not available yet.".into());
                }
            }
            17 => {
                larp_loader::dump_stacks();
                s.menu.note = Some("Thread stacks dumped to log.".into());
            }
            CASH_ITEM => {
                crate::inventory::refresh();
                s.menu.note = Some("Reading the balances...".into());
            }
            SCAN_ITEM => {
                s.menu.note = Some(match crate::debug::scan_native_tables() {
                    Ok(msg) | Err(msg) => msg,
                });
            }
            id if id >= TOOL_BASE => {
                s.menu.note = Some(match crate::trainer::run(id - TOOL_BASE) {
                    Ok(msg) | Err(msg) => msg,
                });
            }
            id if id >= TOGGLE_BASE => {
                let label = crate::trainer::TOGGLES[id - TOGGLE_BASE].label;
                s.menu.note = Some(match crate::trainer::flip(id - TOGGLE_BASE) {
                    Ok(true) => format!("{label}: on"),
                    Ok(false) => format!("{label}: off"),
                    Err(msg) => msg,
                });
            }
            VALUE_ITEM => s.menu.edit = Some(0),
            WEAPON_ITEM | VEHICLE_ITEM => {
                let lists = crate::trainer::lists();
                let (n, last, file) = if at == WEAPON_ITEM {
                    (lists.weapons.len(), WEAPON_AT.load(std::sync::atomic::Ordering::Relaxed), "weapons.txt")
                } else {
                    (lists.vehicles.len(), VEHICLE_AT.load(std::sync::atomic::Ordering::Relaxed), "vehicles.txt")
                };
                if !crate::trainer::ready() {
                    s.menu.note = Some("Weapons and vehicles are off: build 1.0.2.1 only (see the log).".into());
                } else if n == 0 {
                    s.menu.note = Some(format!("No list: put {file} in the trainer folder beside bin."));
                } else {
                    s.menu.edit = Some(last.min(n - 1));
                }
            }
            NEW_SEARCH_ITEM | NEXT_SEARCH_ITEM | RESULTS_ITEM | SET_RESULTS_ITEM | WATCH_ITEM => {
                let res = match at {
                    NEW_SEARCH_ITEM => crate::memtool::new_search(),
                    NEXT_SEARCH_ITEM => crate::memtool::next_search(),
                    RESULTS_ITEM => crate::memtool::report(),
                    SET_RESULTS_ITEM => crate::memtool::set_results(),
                    _ => crate::memtool::toggle_watch(),
                };
                s.menu.note = Some(match res {
                    Ok(msg) | Err(msg) => msg,
                });
            }
            _ => {}
        }
    }
    let at = s.menu.cursor[page];
    let top = &mut s.menu.top[page];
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
    if page == DEBUG_PAGE || page == CHEAT_PAGE {
        show_debug(s, rows, page);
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

fn show_debug(s: &State, mut rows: Vec<Row>, page: usize) {
    let items = page_items(page);
    let count = items.len();
    let local = s.menu.cursor[page].min(count - 1);
    let at = items[local];
    let top = s.menu.top[page];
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
            span(
                1,
                if page == CHEAT_PAGE {
                    "1.0.2.1 story mode. Credits: worldsmith by worldsmithh, Kerosene, ViceHook."
                } else {
                    "Time, weather, FG, memory, camera, and shader profiler."
                },
                Tone::Dim,
            ),
            span(WHEN_AT + 6, format!("{}/{}", local + 1, count), Tone::Dim),
        ],
    ));
    rows.push(rule());

    for slot in 0..VISIBLE {
        let Some(&idx) = items.get(top + slot) else {
            rows.push(row(Band::Plain, Vec::new()));
            continue;
        };
        let (label, _, badge) = item_text(idx);
        let selected = idx == at;
        let editing = selected && s.menu.edit.is_some();
        let label_tone = if selected { Tone::Heading } else { Tone::Text };
        let (val_text, val_tone) = match idx {
            0 => match clock {
                Some((h, m, sec)) => {
                    let t = format!("{h:02}:{m:02}:{sec:02}");
                    (if editing { format!("< {t} >") } else { t }, Tone::Now)
                }
                None => ("n/a".into(), Tone::Fixed),
            },
            1 => {
                if clock.is_some() {
                    ("[Next Preset]".into(), Tone::Value)
                } else {
                    ("n/a".into(), Tone::Fixed)
                }
            }
            2 => {
                if clock.is_some() {
                    (if freeze { "on".into() } else { "off".into() }, if freeze { Tone::Now } else { Tone::Value })
                } else {
                    ("n/a".into(), Tone::Fixed)
                }
            }
            3 => {
                if weather.is_some() {
                    (if classic { "on".into() } else { "off".into() }, if classic { Tone::Now } else { Tone::Value })
                } else {
                    ("n/a".into(), Tone::Fixed)
                }
            }
            4 => match weather {
                Some(w) => {
                    let s_val = format!("#{} / {}", w.entry, w.types_count);
                    (if editing { format!("< {s_val} >") } else { s_val }, Tone::Value)
                }
                None => ("n/a".into(), Tone::Fixed),
            },
            5 => match weather {
                Some(w) => {
                    let s_val = format!("#{}", w.cycle);
                    (if editing { format!("< {s_val} >") } else { s_val }, Tone::Value)
                }
                None => ("n/a".into(), Tone::Fixed),
            },
            6 => match weather {
                Some(w) => {
                    let s_val = format!("#{}", w.set);
                    (if editing { format!("< {s_val} >") } else { s_val }, Tone::Value)
                }
                None => ("n/a".into(), Tone::Fixed),
            },
            7 => {
                let txt = match fg_count {
                    0 => "off",
                    1 => "2x",
                    2 => "3x",
                    _ => "4x",
                };
                (txt.into(), if fg_count > 0 { Tone::Now } else { Tone::Value })
            }
            8 => {
                let txt = match fg_gen {
                    1 => "dlss",
                    2 => "fsr",
                    3 => "mfg",
                    _ => "auto",
                };
                (txt.into(), Tone::Value)
            }
            9 => {
                let txt = match tex_drop {
                    0 => "0 (full)",
                    1 => "-1 mip",
                    _ => "-2 mips",
                };
                (txt.into(), if tex_drop > 0 { Tone::Later } else { Tone::Value })
            }
            10 => (
                if perf_on { "shown".into() } else { "hidden".into() },
                if perf_on { Tone::Now } else { Tone::Value },
            ),
            11 => ("[Run Trim]".into(), Tone::Now),
            12 => ("[Save Now]".into(), Tone::Now),
            13 => (prof_status.clone(), Tone::Now),
            14 => match cam {
                Some(([x, y, z], fov)) => (format!("{x:.0},{y:.0},{z:.0} ({fov:.0}d)"), Tone::Value),
                None => ("n/a".into(), Tone::Dim),
            },
            15 => match ram {
                Some((ws, commit)) => (format!("{ws} / {commit} MB"), Tone::Value),
                None => ("n/a".into(), Tone::Dim),
            },
            16 => match vram {
                Some((used, budget)) => (format!("{used} / {budget} MB"), Tone::Value),
                None => ("n/a".into(), Tone::Dim),
            },
            17 => ("[Dump]".into(), Tone::Later),
            CASH_ITEM => match crate::inventory::balances() {
                Some([cash, bank, ..]) => (format!("${cash} / ${bank}"), Tone::Now),
                None => ("[Enter: read]".into(), Tone::Later),
            },
            SCAN_ITEM => ("[Scan]".into(), Tone::Later),
            VALUE_ITEM => {
                let v = crate::memtool::value();
                match s.menu.edit.filter(|_| editing) {
                    // The digit being changed, in brackets.
                    Some(digit) => {
                        let text = format!("{:010}", v.unsigned_abs());
                        let at = text.len() - 1 - digit.min(9);
                        let sign = if v < 0 { "-" } else { "" };
                        (format!("< {sign}{}[{}]{} >", &text[..at], &text[at..=at], &text[at + 1..]), Tone::Now)
                    }
                    None => (v.to_string(), Tone::Value),
                }
            }
            NEW_SEARCH_ITEM | NEXT_SEARCH_ITEM => {
                if crate::memtool::running() {
                    ("[searching...]".into(), Tone::Now)
                } else {
                    ("[Run]".into(), Tone::Later)
                }
            }
            RESULTS_ITEM => {
                let n = crate::memtool::found_count();
                let status = crate::memtool::status();
                if crate::memtool::running() {
                    (status, Tone::Now)
                } else if status.is_empty() {
                    (format!("{n} found"), Tone::Value)
                } else {
                    (format!("{n} found - {status}"), Tone::Value)
                }
            }
            SET_RESULTS_ITEM => ("[Write]".into(), Tone::Later),
            WATCH_ITEM => {
                if larp_loader::write_watch_running() {
                    ("[watching - Enter ends]".into(), Tone::Now)
                } else {
                    ("[Start]".into(), Tone::Later)
                }
            }
            WEAPON_ITEM | VEHICLE_ITEM => {
                let lists = crate::trainer::lists();
                let names: Vec<&str> = if idx == WEAPON_ITEM {
                    lists.weapons.iter().map(|w| w.1.as_str()).collect()
                } else {
                    lists.vehicles.iter().map(|v| v.1.as_str()).collect()
                };
                let last = if idx == WEAPON_ITEM { &WEAPON_AT } else { &VEHICLE_AT };
                if !crate::trainer::ready() {
                    ("off".into(), Tone::Fixed)
                } else if names.is_empty() {
                    ("no list".into(), Tone::Fixed)
                } else if editing {
                    let pick = s.menu.edit.unwrap_or(0).min(names.len() - 1);
                    (format!("< {} > {}/{}", names[pick], pick + 1, names.len()), Tone::Now)
                } else {
                    let pick = last.load(std::sync::atomic::Ordering::Relaxed).min(names.len() - 1);
                    (format!("[{}]", names[pick]), Tone::Later)
                }
            }
            id if id >= TOOL_BASE => ("[Run]".into(), Tone::Later),
            id if id >= TOGGLE_BASE => {
                if crate::trainer::TOGGLES[id - TOGGLE_BASE].is_on() {
                    ("on".into(), Tone::Now)
                } else {
                    ("off".into(), Tone::Value)
                }
            }
            _ => (String::new(), Tone::Dim),
        };
        let spans = vec![
            span(LABEL_AT, label, label_tone),
            span(VALUE_AT, val_text, val_tone),
            span(WHEN_AT, badge, Tone::Now),
        ];
        rows.push(row(
            if selected { Band::Selected } else { Band::Plain },
            spans,
        ));
    }

    rows.push(rule());
    let mut about = wrap(item_text(at).1, (COLUMNS - 2) as usize);
    // The trainer's tools: what the game last answered, on the last line.
    if page == CHEAT_PAGE && (at == WEAPON_ITEM || at == VEHICLE_ITEM || at >= TOGGLE_BASE) {
        let status = crate::trainer::status();
        if !status.is_empty() {
            about.truncate(ABOUT_ROWS - 1);
            about.resize(ABOUT_ROWS - 1, String::new());
            about.push(format!("Last: {status}"));
        }
    }
    about.resize(ABOUT_ROWS, String::new());
    for line in about.into_iter().take(ABOUT_ROWS) {
        rows.push(row(Band::Plain, vec![span(1, line, Tone::Text)]));
    }
    let build_line = match crate::debug::image_info() {
        Some((base, size, true)) => format!("Title image: {base:#x} ({} MB) - weather/clock hooks ready (1.0.2.1).", size >> 20),
        Some((base, size, false)) => format!("Title image: {base:#x} ({} MB) - build hooks not matched.", size >> 20),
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
