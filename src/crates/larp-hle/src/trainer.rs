//! Test tools of the F10 Debug tab that act through the title's own script functions ("natives"):
//! give a weapon, spawn a vehicle. Build 1.0.2.1 only (PE stamp [`BUILD`]); offline story mode.
//!
//! Ported from ViceHook (MIT, Ethan Aldrich; github.com/0x000NULL/vicehook and its larp-support
//! branch at github.com/ACDevkit/vicehook: `src/core.cpp`, `src/spawn.cpp`, `docs/SPAWNING.md`) and
//! Kerosene (MIT, ACDevkit and contributors; github.com/ACDevkit/Kerosene: `src/spawn.cpp`
//! `giveItemRaw`, `src/weapons.cpp`). Native ids are the community NativeDB's (modpapi, CC BY 4.0).
//! No code of theirs is copied; what they found is used:
//!
//! - **Binding natives.** Every handler opens with `cmp dword [rcx+10h], 0` (argc) and a `js` to a
//!   cold block that writes the handler's 64-bit id with `mov r64, imm64`; the image's function table
//!   (`.pdata`) is walked for that shape ([`scan`]): 6,820 natives in 1.0.2.1.
//! - **Calling.** A handler takes `{args, ret, argc, retc}` of 8-byte cells ([`Ctx`]); entities are
//!   two cells, a vector two (x,y in one, z in the next).
//! - **Where.** On the title's script update path: nearly every game script calls PLAYER_PED_ID each
//!   frame, so its handler is detoured ([`hook`]) and the work runs there once a frame, always in the
//!   same game script thread (the one calling it on most frames, [`elect`]): entity flags and script
//!   heaps are the calling script thread's.
//! - **Creating.** Entities and inventory items come from async natives returning a task: each call
//!   needs the token the *calling* program uses for the game's own task type ([`token_for`]), the task
//!   must be pinned with a strong handle until it ends (the GC moves it, [`resolve_strong`]), and only
//!   then released (an early release corrupts the script heap).
//!
//! Every call is checked against the build; nothing runs until the menu asks for it, and then the hook
//! costs two cheap native calls per PLAYER_PED_ID call.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

/// The PE stamp of the Xbox Series build 1.0.2.1 these addresses and ids belong to.
const BUILD: u32 = 1_794_606_036;

// Natives (NativeDB ids).
const PLAYER_PED_ID: u64 = 0x6471_F11F_F69D_8A77;
const GET_FRAME_COUNT: u64 = 0x030E_FF3E_8820_56A7;
const GET_ID_OF_THIS_THREAD: u64 = 0x9410_969F_AAAD_A3CB;
const GET_ENTITY_COORDS: u64 = 0x6C66_0BB2_5792_A0F9;
const GET_ENTITY_FORWARD_VECTOR: u64 = 0xA44F_6468_DBED_263F;
const GET_ENTITY_HEADING: u64 = 0x91D0_AAF8_3DCF_226A;
const IS_WEAPON_VALID: u64 = 0xA30C_CB4C_6C83_8EE9;
const GIVE_ITEM_TO_PED_ASYNC: u64 = 0xF6B9_0B9A_3B4F_8493;
const GET_PED_AMMO_TYPE_FROM_WEAPON: u64 = 0xCD94_608B_8015_2C74;
const GET_MAX_AMMO: u64 = 0x85DF_36CC_23E9_EDD3;
const SET_PED_AMMO_BY_TYPE: u64 = 0xEE18_9281_A02E_1E0F;
const SET_CURRENT_PED_WEAPON: u64 = 0xAB68_83F3_5209_6D4D;
const CREATE_VEHICLE_ASYNC: u64 = 0xE964_9529_58DE_F7B3;
const SET_PED_INTO_VEHICLE: u64 = 0x61E3_F9C2_08A4_F29D;

/// The game's task types, as the hash at their type record's +0x10 (the same in every program).
const VEHICLE_TASK: u64 = 0xB160_382E_3F59_FF92;
/// Engine helpers (RVAs): a strong handle on a script object `(holder, object)`, its release `(holder)`.
const PIN_RVA: usize = 0x381_A110;
const UNPIN_RVA: usize = 0x205_D410;
/// PLAYER_PED_ID's handler and its first instructions (push rsi, push rdi, push rbx, sub rsp, 30h).
const PLAYER_PED_ID_RVA: usize = 0x450_4480;
const PROLOGUE: [u8; 7] = [0x56, 0x57, 0x53, 0x48, 0x83, 0xec, 0x30];
/// The give's cells (Kerosene `weapons.cpp`): one of it; reason joaat("default"); when that kind is
/// full, the game replaces one and removes it (selector 1, no-room mode 2), never dropping it.
const GIVE_COUNT_1: u64 = 1 | (0xFFFF_FFFF << 32);
const GIVE_REASON: u64 = 0xE4DF_46D5 << 32;
const FIT_SWAP_REMOVE: u64 = 1 | (2 << 32);
/// Frames a task may take, and frames of the election and of a lost thread (ViceHook's).
const TASK_FRAMES: u32 = 300;
const ELECT_FRAMES: i64 = 60;
const LOST_FRAMES: i64 = 90;

/// A handler's argument block.
#[repr(C)]
struct Ctx {
    args: *mut u64,
    ret: *mut u64,
    argc: i32,
    retc: i32,
}

type Handler = unsafe extern "C" fn(*mut Ctx);

struct Image {
    base: usize,
    size: usize,
    natives: HashMap<u64, usize>,
}

static IMAGE: OnceLock<Image> = OnceLock::new();
/// The handler as it was (the detour's trampoline).
static ORIGINAL: AtomicUsize = AtomicUsize::new(0);
/// Work was asked for: the hook ticks from then on.
static ACTIVE: AtomicBool = AtomicBool::new(false);
static TICKING: AtomicBool = AtomicBool::new(false);
static WORK: Mutex<VecDeque<Action>> = Mutex::new(VecDeque::new());
static STATE: Mutex<Tick> = Mutex::new(Tick::new());
static STATUS: Mutex<String> = Mutex::new(String::new());

#[derive(Clone, Copy, Debug)]
enum Action {
    GiveWeapon(u32),
    SpawnVehicle(u64),
    /// A one-off tool of [`TOOLS`] (its name, its work), run in the script thread.
    Run(&'static str, fn(&mut Tick)),
}

/// A task in flight: its strong handle's holder, frames waited, and what to do once it is done.
struct Pending {
    holder: [u64; 4],
    frames: u32,
    then: Then,
}

#[derive(Clone, Copy)]
enum Then {
    /// Fill the weapon's ammunition and put it in hand.
    Weapon(u32),
    /// Seat the player in the vehicle (the entity lands at the task's +0x28).
    Vehicle(u64),
}

struct Tick {
    last_frame: i64,
    chosen: i64,
    chosen_seen: i64,
    elect_start: i64,
    /// (script thread, frames seen, last frame) during an election.
    seen: Vec<(i64, i64, i64)>,
    pending: Vec<Pending>,
    /// The game's TLS slot (found, as it differs between layers).
    slot: Option<usize>,
    /// The toggles of [`TOGGLES`] applied last frame (bit per toggle), to undo one once it is off.
    applied: u32,
    /// The vehicle the vehicle toggles last held (to give it back when you leave it or turn them off).
    held_vehicle: [u64; 2],
    /// A teleport landing in progress.
    landing: Option<Landing>,
}

impl Tick {
    const fn new() -> Tick {
        Tick {
            last_frame: -1,
            chosen: -1,
            chosen_seen: 0,
            elect_start: -1,
            seen: Vec::new(),
            pending: Vec::new(),
            slot: None,
            applied: 0,
            held_vehicle: [0, 0],
            landing: None,
        }
    }
}

fn say(text: String) {
    tracing::info!("test tools: {text}");
    *STATUS.lock().unwrap_or_else(|e| e.into_inner()) = text;
}

/// What the tools last did, for the menu.
pub fn status() -> String {
    STATUS.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// Whether the natives are bound and the hook is in.
pub fn ready() -> bool {
    IMAGE.get().is_some() && ORIGINAL.load(Ordering::Acquire) != 0
}

/// Binds the natives and detours PLAYER_PED_ID, before title code runs. Nothing on another build.
pub fn install(base: usize, size: usize) {
    if std::env::var("LARP_TEST_TOOLS").is_ok_and(|v| matches!(v.trim(), "0" | "off")) {
        return;
    }
    let Some(stamp) = pe_stamp(base) else { return };
    if stamp != BUILD {
        tracing::info!(stamp, "test tools: not build 1.0.2.1; weapons and vehicles are off");
        return;
    }
    let natives = scan(base, size);
    let handler = base + PLAYER_PED_ID_RVA;
    if natives.get(&PLAYER_PED_ID) != Some(&handler) {
        tracing::warn!(natives = natives.len(), "test tools: PLAYER_PED_ID is not where build 1.0.2.1 has it; off");
        return;
    }
    let count = natives.len();
    let _ = IMAGE.set(Image { base, size, natives });
    // SAFETY: the handler's first seven bytes are whole instructions with no relative operand (checked
    // by `detour` against PROLOGUE); `hook` has its signature and lives for the process; the title has
    // not started, so no thread runs those bytes.
    match unsafe { larp_loader::detour(handler, &PROLOGUE, &[], hook as *const () as usize, &ORIGINAL) } {
        Ok(()) => {
            say(format!("{count} natives bound; weapons and vehicles ready (build 1.0.2.1)"));
            // The inventory tools' game-thread hook (garage), before the title runs too.
            crate::inventory::install(base);
        }
        Err(e) => tracing::warn!(error = %e, "test tools: PLAYER_PED_ID could not be hooked; off"),
    }
}

fn pe_stamp(base: usize) -> Option<u32> {
    let pe = crate::debug::read_checked::<u32>(base + 0x3c)? as usize;
    crate::debug::read_checked::<u32>(base + pe + 8)
}

/// The natives of the image: handler id -> handler address (the module text).
fn scan(base: usize, size: usize) -> HashMap<u64, usize> {
    let mut found: HashMap<u64, usize> = HashMap::new();
    let mut twice: Vec<u64> = Vec::new();
    // SAFETY: the mapped image is readable for `size` bytes.
    let image = unsafe { std::slice::from_raw_parts(base as *const u8, size) };
    let u32_at = |o: usize| image.get(o..o + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    let Some(pe) = u32_at(0x3c).map(|v| v as usize) else { return found };
    let Some(sections) = image.get(pe + 6..pe + 8).map(|b| u16::from_le_bytes([b[0], b[1]]) as usize) else { return found };
    let optional = pe + 24;
    let Some(opt_size) = image.get(pe + 20..pe + 22).map(|b| u16::from_le_bytes([b[0], b[1]]) as usize) else { return found };
    // The exception directory (index 3) of a PE32+ optional header, at +112 + 3 * 8.
    let (Some(pdata), Some(pdata_len)) = (u32_at(optional + 112 + 24), u32_at(optional + 112 + 28)) else { return found };
    let text = (0..sections).find_map(|i| {
        let at = optional + opt_size + i * 40;
        (image.get(at..at + 5)? == b".text").then(|| Some((u32_at(at + 12)? as usize, u32_at(at + 8)? as usize)))?
    });
    let Some((t0, tlen)) = text else { return found };
    let t1 = t0 + tlen;
    for f in 0..pdata_len as usize / 12 {
        let at = pdata as usize + f * 12;
        let (Some(begin), Some(end)) = (u32_at(at), u32_at(at + 4)) else { break };
        let (begin, end) = (begin as usize, end as usize);
        if begin < t0 || end > t1 || end < begin + 0x10 {
            continue;
        }
        let body = &image[begin..end];
        let len = body.len().min(0x50);
        let Some(o) = (0..len.saturating_sub(3)).find(|&o| body[o..o + 4] == [0x83, 0x79, 0x10, 0x00]) else { continue };
        // The `js` after it: short or near.
        let mut cold = None;
        for k in o + 4..(o + 16).min(body.len().saturating_sub(6)) {
            if body[k] == 0x78 {
                cold = Some((begin + k + 2).wrapping_add_signed(body[k + 1] as i8 as isize));
                break;
            }
            if body[k] == 0x0f && body[k + 1] == 0x88 {
                let rel = i32::from_le_bytes([body[k + 2], body[k + 3], body[k + 4], body[k + 5]]);
                cold = Some((begin + k + 6).wrapping_add_signed(rel as isize));
                break;
            }
        }
        let Some(cold) = cold.filter(|&c| c >= t0 && c + 24 <= t1) else { continue };
        // The id: `mov r64, imm64` (REX.W 48 or 49, B8+r) within the cold block's first bytes.
        for k in 0..14 {
            let (rex, op) = (image[cold + k], image[cold + k + 1]);
            if (rex == 0x48 || rex == 0x49) && (0xb8..=0xbf).contains(&op) {
                let mut id = [0u8; 8];
                id.copy_from_slice(&image[cold + k + 2..cold + k + 10]);
                let id = u64::from_le_bytes(id);
                if found.insert(id, base + begin).is_some() {
                    twice.push(id);
                }
                break;
            }
        }
    }
    // An id two handlers write is never bound.
    for id in twice {
        found.remove(&id);
    }
    found
}

/// Calls native `id` with `args`: its first four result cells. On the game's script thread only.
fn call(id: u64, args: &[u64]) -> [u64; 4] {
    let mut ret = [0u64; 4];
    let Some(&handler) = IMAGE.get().and_then(|i| i.natives.get(&id)) else { return ret };
    let mut cells = [0u64; 32];
    let n = args.len().min(32);
    cells[..n].copy_from_slice(&args[..n]);
    let mut ctx = Ctx { args: cells.as_mut_ptr(), ret: ret.as_mut_ptr(), argc: n as i32, retc: 4 };
    // PLAYER_PED_ID's own handler is the trampoline now (the hook would only pass it on).
    let handler = if id == PLAYER_PED_ID { ORIGINAL.load(Ordering::Acquire) } else { handler };
    // SAFETY: a bound handler of build 1.0.2.1 with the cells its NativeDB entry names, on a game
    // script thread (the hook's).
    unsafe { std::mem::transmute::<usize, Handler>(handler)(&mut ctx) };
    ret
}

fn call_int(id: u64) -> i64 {
    call(id, &[])[0] as u32 as i32 as i64
}

/// The detour: runs the tick in the elected script thread once a frame, then the native as it was.
unsafe extern "C" fn hook(ctx: *mut Ctx) {
    // SAFETY: the game passes its argument block.
    let argc = unsafe { (*ctx).argc };
    if argc >= 0 && ACTIVE.load(Ordering::Relaxed) && TICKING.compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed).is_ok() {
        tick();
        TICKING.store(false, Ordering::Release);
    }
    let original = ORIGINAL.load(Ordering::Acquire);
    // SAFETY: the trampoline `detour` made, with the handler's signature.
    unsafe { std::mem::transmute::<usize, Handler>(original)(ctx) };
}

/// Whether this call, in game script thread `thread` at `frame`, is the one to tick in (ViceHook's
/// election: the thread calling PLAYER_PED_ID on most frames over [`ELECT_FRAMES`]).
fn elect(t: &mut Tick, frame: i64, thread: i64) -> bool {
    if t.chosen >= 0 {
        if thread == t.chosen {
            t.chosen_seen = frame;
            return true;
        }
        if frame - t.chosen_seen < LOST_FRAMES {
            return false;
        }
        say(format!("game script thread {} stopped; choosing another", t.chosen));
        t.chosen = -1;
        t.elect_start = -1;
    }
    if t.elect_start < 0 {
        t.elect_start = frame;
        t.seen.clear();
    }
    match t.seen.iter_mut().find(|s| s.0 == thread) {
        None => t.seen.push((thread, 1, frame)),
        Some(s) if s.2 != frame => {
            s.1 += 1;
            s.2 = frame;
        }
        Some(_) => {}
    }
    if frame - t.elect_start < ELECT_FRAMES {
        return false;
    }
    let Some(best) = t.seen.iter().max_by(|x, y| x.1.cmp(&y.1).then(y.0.cmp(&x.0))).copied() else { return false };
    t.chosen = best.0;
    t.chosen_seen = frame;
    say(format!("running in game script thread {} ({} of {} frames)", best.0, best.1, frame - t.elect_start));
    t.chosen == thread
}

fn tick() {
    let frame = call_int(GET_FRAME_COUNT);
    let mut t = STATE.lock().unwrap_or_else(|e| e.into_inner());
    if frame == t.last_frame {
        return;
    }
    let thread = call_int(GET_ID_OF_THIS_THREAD);
    if thread <= 0 || !elect(&mut t, frame, thread) {
        return;
    }
    t.last_frame = frame;
    // Tasks in flight first, then one new action a frame.
    let mut pending = std::mem::take(&mut t.pending);
    pending.retain_mut(|p| !follow(&mut t, p));
    t.pending.extend(pending);
    apply_toggles(&mut t);
    land(&mut t);
    let next = WORK.lock().unwrap_or_else(|e| e.into_inner()).pop_front();
    if let Some(action) = next {
        start(&mut t, action);
    }
    // Jobs another thread waits on (`on_script_thread`).
    drop(t);
    let jobs = std::mem::take(&mut *JOBS.lock().unwrap_or_else(|e| e.into_inner()));
    for job in jobs {
        job();
    }
}

type Job = Box<dyn FnOnce() + Send>;
/// Work of other threads to run in the script thread at the next tick ([`on_script_thread`]).
static JOBS: Mutex<Vec<Job>> = Mutex::new(Vec::new());

/// Runs `f` in the game's script thread at its next tick and waits for its result (5 s at most). For a
/// thread of ours that orchestrates several steps (`crate::inventory`); never from the script thread.
pub(crate) fn on_script_thread<R: Send + 'static>(f: impl FnOnce() -> R + Send + 'static) -> Option<R> {
    if !ready() {
        return None;
    }
    ACTIVE.store(true, Ordering::Release);
    let (tx, rx) = std::sync::mpsc::channel();
    JOBS.lock().unwrap_or_else(|e| e.into_inner()).push(Box::new(move || {
        let _ = tx.send(f());
    }));
    rx.recv_timeout(std::time::Duration::from_secs(5)).ok()
}

/// Calls native `id` (`crate::inventory`'s script-thread steps): its first four result cells.
pub(crate) fn native(id: u64, args: &[u64]) -> [u64; 4] {
    call(id, args)
}

/// The title image's base, once the natives are bound.
pub(crate) fn image_base() -> Option<usize> {
    IMAGE.get().map(|i| i.base)
}

/// Says `text` where the Cheat Menu shows the last answer.
pub(crate) fn report(text: String) {
    say(text);
}

/// The player's ped (two cells).
fn me() -> [u64; 2] {
    let r = call(PLAYER_PED_ID, &[]);
    [r[0], r[1]]
}

fn start(t: &mut Tick, action: Action) {
    if let Action::Run(name, work) = action {
        tracing::debug!(name, "test tools: running");
        return work(t);
    }
    let ped = me();
    if ped == [0, 0] {
        return say("no player ped yet".into());
    }
    let Some(token) = token_for(t, VEHICLE_TASK) else {
        return say("this game script has no task type for it; try again in a moment".into());
    };
    let (task, then) = match action {
        Action::Run(..) => return,
        Action::GiveWeapon(weapon) => {
            if call(IS_WEAPON_VALID, &[u64::from(weapon)])[0] as u32 == 0 {
                return say(format!("{weapon:08X} is no weapon of this build"));
            }
            // ped, {guid 16 bytes, item, count, reason, landing}, cancel token, task type token.
            let args = [ped[0], ped[1], 0, 0, u64::from(weapon), GIVE_COUNT_1, GIVE_REASON, FIT_SWAP_REMOVE, 0, u64::from(token)];
            (call(GIVE_ITEM_TO_PED_ASYNC, &args)[0], Then::Weapon(weapon))
        }
        Action::SpawnVehicle(model) => {
            let at = call(GET_ENTITY_COORDS, &[ped[0], ped[1], 1]);
            let ahead = call(GET_ENTITY_FORWARD_VECTOR, &[ped[0], ped[1]]);
            let heading = call(GET_ENTITY_HEADING, &[ped[0], ped[1]])[0] as u32;
            let (x, y) = (f32::from_bits(at[0] as u32), f32::from_bits((at[0] >> 32) as u32));
            let z = f32::from_bits(at[1] as u32);
            let (fx, fy) = (f32::from_bits(ahead[0] as u32), f32::from_bits((ahead[0] >> 32) as u32));
            let (x, y) = (x + fx * 6.0, y + fy * 6.0);
            // The 96-byte block (ViceHook `spawnVehicle`): model +0x00, -1 at +0x1C, position +0x20,
            // heading +0x30, flags 0x10100 at +0x38, -1.0f at +0x54; the cancel token; the type token.
            let mut cells = [0u64; 14];
            cells[0] = model;
            cells[3] = 0xFFFF_FFFF_0000_0000;
            cells[4] = u64::from(x.to_bits()) | (u64::from(y.to_bits()) << 32);
            cells[5] = u64::from((z + 0.5).to_bits());
            cells[6] = u64::from(heading);
            cells[7] = 0x10100;
            cells[10] = 0xBF80_0000_0000_0000;
            cells[13] = u64::from(token);
            (call(CREATE_VEHICLE_ASYNC, &cells)[0], Then::Vehicle(model))
        }
    };
    let Some(image) = IMAGE.get() else { return };
    if !readable(task as usize, 0x40) {
        return say(format!("{action:?}: the game gave no task"));
    }
    let mut holder = [0u64; 4];
    // SAFETY: the engine's strong-handle helper of build 1.0.2.1, `(holder, object)`, on the script thread.
    unsafe {
        std::mem::transmute::<usize, unsafe extern "C" fn(*mut u64, usize)>(image.base + PIN_RVA)(holder.as_mut_ptr(), task as usize)
    };
    if holder[0] as u32 == 0 {
        return say(format!("{action:?}: asked; the task could not be held, so its end is not known"));
    }
    say(format!("{action:?}: asked"));
    t.pending.push(Pending { holder, frames: 0, then });
}

/// One frame of a task in flight: whether it is over.
fn follow(t: &mut Tick, p: &mut Pending) -> bool {
    p.frames += 1;
    let mut q = [0u64; 8];
    let at = resolve_strong(t, p.holder[0] as u32);
    let done = at != 0 && read_words(at, &mut q) && (q[2] >> 16) & 0xff >= 5;
    if !done {
        if p.frames >= TASK_FRAMES {
            // Left pinned (a release while it runs corrupts the heap): a small leak.
            say("the game did not finish the request in time".into());
            return true;
        }
        return false;
    }
    let status = (q[2] >> 16) & 0xff;
    if let Some(image) = IMAGE.get() {
        // SAFETY: the release helper `(holder)`, once the task is done.
        unsafe {
            std::mem::transmute::<usize, unsafe extern "C" fn(*mut u64, usize)>(image.base + UNPIN_RVA)(p.holder.as_mut_ptr(), 0)
        };
    }
    let ok = status == 5 && q[4] == 0;
    let ped = me();
    match p.then {
        Then::Weapon(weapon) => {
            if !ok {
                say(format!("weapon {weapon:08X}: the game refused it (status {status})"));
                return true;
            }
            let ammo = call(GET_PED_AMMO_TYPE_FROM_WEAPON, &[ped[0], ped[1], u64::from(weapon)])[0] as u32;
            if ammo != 0 {
                let mut most: i32 = 0;
                call(GET_MAX_AMMO, &[ped[0], ped[1], std::ptr::from_mut(&mut most) as u64, u64::from(weapon)]);
                let most = if most > 0 { most } else { 9999 };
                call(SET_PED_AMMO_BY_TYPE, &[ped[0], ped[1], u64::from(ammo), most as u32 as u64, 0]);
            }
            call(SET_CURRENT_PED_WEAPON, &[ped[0], ped[1], u64::from(weapon), 1, 0, 0, 0, 0]);
            say(format!("weapon {weapon:08X} given, ammunition full"));
        }
        Then::Vehicle(model) => {
            if !ok {
                say(format!("vehicle {model:016X}: the game refused it (status {status})"));
                return true;
            }
            // The entity reference at +0x28.
            let car = [q[5], q[6]];
            call(SET_PED_INTO_VEHICLE, &[ped[0], ped[1], car[0], car[1], (-1i32) as u32 as u64]);
            say(format!("vehicle {model:016X} spawned, you are in it"));
        }
    }
    true
}

fn readable(at: usize, len: usize) -> bool {
    use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEMORY_BASIC_INFORMATION, PAGE_GUARD, PAGE_NOACCESS, VirtualQuery};
    if at < 0x1_0000 || at.checked_add(len).is_none() {
        return false;
    }
    let mut page = at & !0xfff;
    while page < at + len {
        let mut info: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
        // SAFETY: a query of our own address space into a local.
        if unsafe { VirtualQuery(page as *const _, &mut info, size_of::<MEMORY_BASIC_INFORMATION>()) } == 0
            || info.State != MEM_COMMIT
            || info.Protect & (PAGE_GUARD | PAGE_NOACCESS) != 0
            || info.Protect & 0xee == 0
        {
            return false;
        }
        page += 0x1000;
    }
    true
}

fn read_words(at: usize, out: &mut [u64]) -> bool {
    if !readable(at, out.len() * 8) {
        return false;
    }
    for (k, w) in out.iter_mut().enumerate() {
        match crate::debug::read_checked::<u64>(at + k * 8) {
            Some(v) => *w = v,
            None => return false,
        }
    }
    true
}

/// The game's TLS block of this thread through slot `slot` (`gs:[0x58]` is the thread's TLS array).
fn block_at(slot: usize) -> usize {
    let array: usize;
    // SAFETY: reads this thread's TEB field ThreadLocalStoragePointer.
    unsafe { std::arch::asm!("mov {}, gs:[0x58]", out(reg) array, options(nostack, readonly, preserves_flags)) };
    if array == 0 {
        return 0;
    }
    crate::debug::read_checked::<usize>(array + slot * 8).unwrap_or(0)
}

fn in_image(p: u64) -> bool {
    IMAGE.get().is_some_and(|i| (i.base as u64..(i.base + i.size) as u64).contains(&p))
}

/// The script program the task builder would use, through TLS slot `slot` (ViceHook `programVia`):
/// the block's script context at +0x1478, whose vtable's fn[4] gives the program.
fn program_via(slot: usize) -> u64 {
    let block = block_at(slot);
    if block == 0 {
        return 0;
    }
    let Some(ctx) = crate::debug::read_checked::<u64>(block + 0x1478).filter(|&c| c != 0) else { return 0 };
    let Some(vt) = crate::debug::read_checked::<u64>(ctx as usize).filter(|&v| in_image(v)) else { return 0 };
    let Some(f4) = crate::debug::read_checked::<u64>(vt as usize + 0x20).filter(|&f| in_image(f)) else { return 0 };
    // SAFETY: the context's own method of build 1.0.2.1, called with it, on the script thread.
    let program = unsafe { std::mem::transmute::<u64, unsafe extern "C" fn(u64) -> u64>(f4)(ctx) };
    let count = crate::debug::read_checked::<u32>(program as usize + 0x144).unwrap_or(0);
    let table = crate::debug::read_checked::<u64>(program as usize + 0x148).unwrap_or(0);
    if program == 0 || count == 0 || !readable(table as usize, 24) { 0 } else { program }
}

fn current_program(t: &mut Tick) -> u64 {
    if let Some(slot) = t.slot {
        let p = program_via(slot);
        if p != 0 {
            return p;
        }
    }
    for slot in 0..128 {
        let p = program_via(slot);
        if p != 0 {
            if t.slot != Some(slot) {
                tracing::info!(slot, "test tools: the game's TLS slot");
            }
            t.slot = Some(slot);
            return p;
        }
    }
    0
}

/// The calling program's token for task type `hash`: its type ranges are 24-byte entries {module, ?,
/// first token, end} at +0x148 (count at +0x144); a module's 136-byte type records at [module + 0x30].
fn token_for(t: &mut Tick, hash: u64) -> Option<u32> {
    let program = current_program(t);
    let count = crate::debug::read_checked::<u32>(program as usize + 0x144)?;
    let table = crate::debug::read_checked::<u64>(program as usize + 0x148)? as usize;
    for i in 0..count.min(64) as usize {
        let entry = table + i * 24;
        let (Some(module), Some(first), Some(end)) = (
            crate::debug::read_checked::<u64>(entry),
            crate::debug::read_checked::<u32>(entry + 16),
            crate::debug::read_checked::<u32>(entry + 20),
        ) else {
            continue;
        };
        let Some(records) = crate::debug::read_checked::<u64>(module as usize + 0x30) else { continue };
        for token in first..end {
            let at = records as usize + (token - first) as usize * 136 + 0x10;
            match crate::debug::read_checked::<u64>(at) {
                Some(h) if h == hash => return Some(token),
                Some(_) => {}
                None => break,
            }
        }
    }
    None
}

/// Where strong handle `handle` points now (the GC moves objects): [block + 0x1470] -> [+0x1610] +
/// slot * [+0x161C], each slot `object | 1 << 56`.
fn resolve_strong(t: &mut Tick, handle: u32) -> usize {
    if t.slot.is_none() {
        current_program(t);
    }
    let Some(slot) = t.slot else { return 0 };
    let block = block_at(slot);
    let Some(ctx) = crate::debug::read_checked::<u64>(block + 0x1470).filter(|&c| c != 0) else { return 0 };
    let (Some(slots), Some(stride)) =
        (crate::debug::read_checked::<u64>(ctx as usize + 0x1610), crate::debug::read_checked::<u32>(ctx as usize + 0x161c))
    else {
        return 0;
    };
    let at = slots as usize + ((handle >> 4) & 0xff_ffff) as usize * stride as usize;
    crate::debug::read_checked::<u64>(at).map_or(0, |v| (v & 0x00ff_ffff_ffff_ffff) as usize)
}

fn queue(action: Action) -> Result<String, String> {
    if !ready() {
        return Err("Weapons and vehicles are off: build 1.0.2.1 only (see the log).".into());
    }
    WORK.lock().unwrap_or_else(|e| e.into_inner()).push_back(action);
    let first = !ACTIVE.swap(true, Ordering::AcqRel);
    Ok(if first {
        "Asked: the first time takes a couple of seconds (finding the game's script thread).".into()
    } else {
        "Asked.".into()
    })
}

/// Gives the player weapon `hash` with full ammunition, in hand.
pub fn give_weapon(hash: u32) -> Result<String, String> {
    queue(Action::GiveWeapon(hash))
}

/// Spawns vehicle model `key` (64-bit) in front of the player and seats them in it.
pub fn spawn_vehicle(key: u64) -> Result<String, String> {
    queue(Action::SpawnVehicle(key))
}

/// A vehicle model's 64-bit key: the low 64 bits of MurmurHash3 x64 128 (seed 0) of its lower-case
/// name (Kerosene's `data/vehicles.txt` notes).
pub fn model_key(name: &str) -> u64 {
    murmur3_x64_128_low(name.to_ascii_lowercase().as_bytes())
}

fn murmur3_x64_128_low(data: &[u8]) -> u64 {
    const C1: u64 = 0x87c3_7b91_1142_53d5;
    const C2: u64 = 0x4cf5_ad43_2745_937f;
    let fmix = |mut k: u64| {
        k ^= k >> 33;
        k = k.wrapping_mul(0xff51_afd7_ed55_8ccd);
        k ^= k >> 33;
        k = k.wrapping_mul(0xc4ce_b9fe_1a85_ec53);
        k ^ (k >> 33)
    };
    let (mut h1, mut h2) = (0u64, 0u64);
    let blocks = data.len() / 16;
    for i in 0..blocks {
        let b = &data[i * 16..i * 16 + 16];
        let mut k1 = u64::from_le_bytes(b[..8].try_into().unwrap_or_default());
        let mut k2 = u64::from_le_bytes(b[8..].try_into().unwrap_or_default());
        k1 = k1.wrapping_mul(C1).rotate_left(31).wrapping_mul(C2);
        h1 ^= k1;
        h1 = h1.rotate_left(27).wrapping_add(h2).wrapping_mul(5).wrapping_add(0x52dc_e729);
        k2 = k2.wrapping_mul(C2).rotate_left(33).wrapping_mul(C1);
        h2 ^= k2;
        h2 = h2.rotate_left(31).wrapping_add(h1).wrapping_mul(5).wrapping_add(0x3849_5ab5);
    }
    let tail = &data[blocks * 16..];
    let (mut k1, mut k2) = (0u64, 0u64);
    for (i, &b) in tail.iter().enumerate() {
        if i < 8 {
            k1 |= u64::from(b) << (8 * i);
        } else {
            k2 |= u64::from(b) << (8 * (i - 8));
        }
    }
    if tail.len() > 8 {
        h2 ^= k2.wrapping_mul(C2).rotate_left(33).wrapping_mul(C1);
    }
    if !tail.is_empty() {
        h1 ^= k1.wrapping_mul(C1).rotate_left(31).wrapping_mul(C2);
    }
    let len = data.len() as u64;
    h1 ^= len;
    h2 ^= len;
    h1 = h1.wrapping_add(h2);
    h2 = h2.wrapping_add(h1);
    h1 = fmix(h1);
    h2 = fmix(h2);
    h1.wrapping_add(h2)
}

/// The lists the menu offers, read once from `trainer\weapons.txt` and `trainer\vehicles.txt` beside
/// the launcher's folder (Kerosene's formats: `0xHASH|name` and `category|model[|0xKEY]`; `#` starts
/// a comment). Not shipped with the layer: they name the title's content.
pub struct Lists {
    pub weapons: Vec<(u32, String)>,
    pub vehicles: Vec<(u64, String)>,
}

pub fn lists() -> &'static Lists {
    static LISTS: OnceLock<Lists> = OnceLock::new();
    LISTS.get_or_init(|| {
        let dir = crate::debug::logs_dir().with_file_name("trainer");
        let lines = |file: &str| -> Vec<String> {
            std::fs::read_to_string(dir.join(file))
                .unwrap_or_default()
                .lines()
                .map(|l| l.trim().to_owned())
                .filter(|l| !l.is_empty() && !l.starts_with('#'))
                .collect()
        };
        let weapons: Vec<(u32, String)> = lines("weapons.txt")
            .iter()
            .filter_map(|l| {
                let (hash, name) = l.split_once('|')?;
                let hash = u32::from_str_radix(hash.trim().trim_start_matches("0x").trim_start_matches("0X"), 16).ok()?;
                Some((hash, name.trim().to_owned()))
            })
            .collect();
        let vehicles: Vec<(u64, String)> = lines("vehicles.txt")
            .iter()
            .filter_map(|l| {
                let mut parts = l.split('|');
                let category = parts.next()?.trim();
                let model = parts.next()?.trim();
                let key = parts
                    .next()
                    .and_then(|k| u64::from_str_radix(k.trim().trim_start_matches("0x").trim_start_matches("0X"), 16).ok())
                    .unwrap_or_else(|| model_key(model));
                Some((key, format!("{model} ({category})")))
            })
            .collect();
        tracing::info!(weapons = weapons.len(), vehicles = vehicles.len(), dir = %dir.display(), "test tools: lists read");
        Lists { weapons, vehicles }
    })
}

// ----------------------------------------------------------------- the player, the vehicle, the world
//
// The natives below are the ones Kerosene builds its Player, Weapons, Vehicles and World pages on, checked
// in the running game there (`src/player.cpp`, `src/weapons.cpp`, `src/vehicles.cpp`, `src/world.cpp`,
// `src/teleport.cpp`); ids and arguments from the NativeDB.

const SET_ENTITY_INVINCIBLE: u64 = 0x3BD9_0347_5A3C_78C9;
const SET_ENTITY_CAN_BE_DAMAGED: u64 = 0x46F1_79E0_F2F9_2ADD;
const SET_ENTITY_VISIBLE: u64 = 0x37B2_7ED0_E86B_4B03;
const SET_ENTITY_HEALTH: u64 = 0x7420_54EA_53D8_9812;
const GET_ENTITY_MAX_HEALTH: u64 = 0x92E8_F3C3_EA28_A89F;
const GET_PED_VITAL_MAX: u64 = 0x9B2B_5774_6024_69A3;
const SET_PED_VITAL: u64 = 0xC335_7AF4_A6E5_DEC9;
const CLEAR_PLAYER_WANTED_LEVEL: u64 = 0x6D73_8559_B1B4_6693;
const SET_MAX_WANTED_LEVEL: u64 = 0x11DC_91E6_D75B_42D3;
const SET_DISABLE_PLAYER_WANTED_LEVEL: u64 = 0xC6E0_04E4_798B_2EC7;
const SET_POLICE_IGNORE_PLAYER: u64 = 0x3CDC_5451_252F_7504;
const RESTORE_PED_STAMINA: u64 = 0x7640_5DE0_98A9_7F2F;
const SET_PED_INFINITE_AMMO_CLIP: u64 = 0x4943_58BE_0455_E1F9;
const GET_VEHICLE_PED_IS_USING: u64 = 0xE5D1_5782_9F6B_52FE;
const SET_VEHICLE_FIXED: u64 = 0x562E_51A9_867E_ED7D;
const SET_VEHICLE_ENGINE_HEALTH: u64 = 0x74B9_AB10_7423_A466;
const SET_VEHICLE_DIRT_LEVEL: u64 = 0x116E_A2F5_8A73_CB9F;
const SET_VEHICLE_TYRES_CAN_BURST: u64 = 0xCAEF_901A_142F_5B16;
const PLACE_ENTITY_ON_GROUND_PROPERLY: u64 = 0x6188_D2D6_6A78_6EC4;
const SET_CLOCK_TIME: u64 = 0x04D2_1127_C5AD_3A60;
const PAUSE_CLOCK: u64 = 0x6D40_C881_B2E5_A6F3;
const SET_TIME_SCALE: u64 = 0xAF7A_B7A9_697D_509F;
const CLEAR_AREA: u64 = 0x1588_2A4E_C477_D569;
const SET_VEHICLE_DENSITY: u64 = 0x03D8_4ECC_9F9C_8B14;
const SET_RANDOM_VEHICLE_DENSITY: u64 = 0x6F1E_15F3_E06E_2BBB;
const SET_PARKED_VEHICLE_DENSITY: u64 = 0xC729_E2B5_0120_5689;
const SET_PED_DENSITY: u64 = 0x20E1_0293_D13A_DD21;
const SET_SCENARIO_PED_DENSITY: u64 = 0x5E3F_C767_85AA_9EBC;
const SET_ENTITY_COORDS: u64 = 0xF9F5_FD94_F97B_C258;
const FREEZE_ENTITY_POSITION: u64 = 0x294E_68AB_8261_0485;
const REQUEST_COLLISION_AT_COORD: u64 = 0x9D5F_CC36_F5C8_DF0E;
const GET_GROUND_Z_AND_NORMAL: u64 = 0x9CE6_1954_D5D6_3565;
const IS_WAYPOINT_ACTIVE: u64 = 0x3954_A11B_DFD4_E440;
const GET_WAYPOINT_COORDS: u64 = 0x3C08_78C4_D64C_F2F8;
/// Kerosene's Clear Area flags (taken there from oakboat's trainer).
const CLEAR_AREA_FLAGS: u64 = 0x0B5C_0583;

fn float(v: f32) -> u64 {
    u64::from(v.to_bits())
}

/// A vector as its two cells.
fn vector(x: f32, y: f32, z: f32) -> [u64; 2] {
    [float(x) | (float(y) << 32), float(z)]
}

fn unvector(cells: [u64; 4]) -> (f32, f32, f32) {
    (f32::from_bits(cells[0] as u32), f32::from_bits((cells[0] >> 32) as u32), f32::from_bits(cells[1] as u32))
}

/// The vehicle the player is in or using, if any.
fn my_vehicle(ped: [u64; 2]) -> Option<[u64; 2]> {
    let r = call(GET_VEHICLE_PED_IS_USING, &[ped[0], ped[1], 0]);
    (r[0] != 0 || r[1] != 0).then_some([r[0], r[1]])
}

/// A toggle of the Cheat Menu, applied every frame while on and undone once when turned off.
pub struct Toggle {
    pub label: &'static str,
    pub about: &'static str,
    on: AtomicBool,
}

impl Toggle {
    const fn new(label: &'static str, about: &'static str) -> Toggle {
        Toggle { label, about, on: AtomicBool::new(false) }
    }
    pub fn is_on(&self) -> bool {
        self.on.load(Ordering::Relaxed)
    }
}

pub static TOGGLES: [Toggle; 11] = [
    Toggle::new("God Mode", "You take no damage."),
    Toggle::new("Invisible", "Others can't see you."),
    Toggle::new("Never Wanted", "No wanted level at all (the maximum held at 0)."),
    Toggle::new("Police Ignore You", "The police don't react to you."),
    Toggle::new("Infinite Stamina", "Sprint and swim without tiring."),
    Toggle::new("Infinite Ammo, No Reload", "The clip of the weapon in hand never runs out."),
    Toggle::new("Vehicle God Mode", "The vehicle you're in takes no damage and its tyres don't burst."),
    Toggle::new("No Traffic", "No cars on the roads or parked (held every frame)."),
    Toggle::new("No Pedestrians", "No people on the streets (held every frame)."),
    Toggle::new("Slow Motion", "The game runs at a third of its speed."),
    Toggle::new("Freeze Clock", "Time of day stops."),
];
const GOD: usize = 0;
const INVISIBLE: usize = 1;
const NEVER_WANTED: usize = 2;
const POLICE_IGNORE: usize = 3;
const STAMINA: usize = 4;
const INF_AMMO: usize = 5;
const VEHICLE_GOD: usize = 6;
const NO_TRAFFIC: usize = 7;
const NO_PEDS: usize = 8;
const SLOW: usize = 9;
const FREEZE_CLOCK: usize = 10;

/// Turns toggle `i` of [`TOGGLES`] over: its new state.
pub fn flip(i: usize) -> Result<bool, String> {
    if !ready() {
        return Err("The cheat tools are off: build 1.0.2.1 only (see the log).".into());
    }
    let Some(toggle) = TOGGLES.get(i) else { return Err("no such toggle".into()) };
    let now = !toggle.on.fetch_xor(true, Ordering::AcqRel);
    ACTIVE.store(true, Ordering::Release);
    Ok(now)
}

/// Each frame: the toggles that are on, and those just turned off undone once.
fn apply_toggles(t: &mut Tick) {
    let mut on = 0u32;
    for (i, toggle) in TOGGLES.iter().enumerate() {
        if toggle.is_on() {
            on |= 1 << i;
        }
    }
    if on == 0 && t.applied == 0 {
        return;
    }
    let ped = me();
    if ped == [0, 0] {
        return;
    }
    let was = |i: usize| t.applied & (1 << i) != 0;
    let is = |i: usize| on & (1 << i) != 0;
    let (p0, p1) = (ped[0], ped[1]);
    if is(GOD) {
        call(SET_ENTITY_INVINCIBLE, &[p0, p1, 1]);
        call(SET_ENTITY_CAN_BE_DAMAGED, &[p0, p1, 0]);
    } else if was(GOD) {
        call(SET_ENTITY_INVINCIBLE, &[p0, p1, 0]);
        call(SET_ENTITY_CAN_BE_DAMAGED, &[p0, p1, 1]);
    }
    if is(INVISIBLE) {
        call(SET_ENTITY_VISIBLE, &[p0, p1, 0]);
    } else if was(INVISIBLE) {
        call(SET_ENTITY_VISIBLE, &[p0, p1, 1]);
    }
    if is(NEVER_WANTED) {
        call(SET_MAX_WANTED_LEVEL, &[0]);
        call(CLEAR_PLAYER_WANTED_LEVEL, &[p0, p1]);
        call(SET_DISABLE_PLAYER_WANTED_LEVEL, &[p0, p1, 1]);
    } else if was(NEVER_WANTED) {
        call(SET_DISABLE_PLAYER_WANTED_LEVEL, &[p0, p1, 0]);
        call(SET_MAX_WANTED_LEVEL, &[5]);
    }
    if is(POLICE_IGNORE) {
        call(SET_POLICE_IGNORE_PLAYER, &[p0, p1, 1]);
    } else if was(POLICE_IGNORE) {
        call(SET_POLICE_IGNORE_PLAYER, &[p0, p1, 0]);
    }
    if is(STAMINA) {
        call(RESTORE_PED_STAMINA, &[p0, p1, float(100.0)]);
    }
    if is(INF_AMMO) {
        call(SET_PED_INFINITE_AMMO_CLIP, &[p0, p1, 1]);
    } else if was(INF_AMMO) {
        call(SET_PED_INFINITE_AMMO_CLIP, &[p0, p1, 0]);
    }
    // The vehicle toggle: the vehicle you're in held; one you left, or all once it is off, given back.
    let car = if is(VEHICLE_GOD) { my_vehicle(ped) } else { None };
    if t.held_vehicle != [0, 0] && car != Some(t.held_vehicle) {
        let v = t.held_vehicle;
        call(SET_ENTITY_INVINCIBLE, &[v[0], v[1], 0]);
        call(SET_VEHICLE_TYRES_CAN_BURST, &[v[0], v[1], 1]);
        t.held_vehicle = [0, 0];
    }
    if let Some(v) = car {
        call(SET_ENTITY_INVINCIBLE, &[v[0], v[1], 1]);
        call(SET_VEHICLE_TYRES_CAN_BURST, &[v[0], v[1], 0]);
        t.held_vehicle = v;
    }
    if is(NO_TRAFFIC) {
        for id in [SET_VEHICLE_DENSITY, SET_RANDOM_VEHICLE_DENSITY, SET_PARKED_VEHICLE_DENSITY] {
            call(id, &[float(0.0)]);
        }
    }
    if is(NO_PEDS) {
        for id in [SET_PED_DENSITY, SET_SCENARIO_PED_DENSITY] {
            call(id, &[float(0.0)]);
        }
    }
    if is(SLOW) {
        call(SET_TIME_SCALE, &[float(0.33)]);
    } else if was(SLOW) {
        call(SET_TIME_SCALE, &[float(1.0)]);
    }
    if is(FREEZE_CLOCK) != was(FREEZE_CLOCK) {
        call(PAUSE_CLOCK, &[u64::from(is(FREEZE_CLOCK)), 0]);
    }
    t.applied = on;
}

/// A one-off tool of the Cheat Menu.
pub struct Tool {
    pub label: &'static str,
    pub about: &'static str,
    work: fn(&mut Tick),
}

pub static TOOLS: [Tool; 15] = [
    Tool { label: "Heal", about: "Full health and every vital.", work: heal },
    Tool { label: "Clear Wanted Level", about: "The police stop looking for you.", work: clear_wanted },
    Tool {
        label: "Teleport To Waypoint",
        about: "To the map's waypoint, landing on the ground (or back where you were if the ground never loads).",
        work: to_waypoint,
    },
    Tool { label: "Repair Vehicle", about: "The vehicle you're in: repaired and washed.", work: repair },
    Tool { label: "Flip Vehicle", about: "The vehicle you're in: back on its wheels.", work: flip_vehicle },
    Tool { label: "Time 07:00", about: "Morning.", work: |_| set_time(7) },
    Tool { label: "Time 12:00", about: "Noon.", work: |_| set_time(12) },
    Tool { label: "Time 19:00", about: "Sunset.", work: |_| set_time(19) },
    Tool { label: "Time 00:00", about: "Midnight.", work: |_| set_time(0) },
    Tool { label: "Clear Area", about: "Removes cars, people, fires and debris within 50 m.", work: clear_area },
    // The wallet and the garage (`crate::inventory`): their work runs on a thread of ours, which waits on the
    // script and game threads.
    Tool {
        label: "Fill Wallet ($20,000)",
        about: "Cash in your pocket to $20,000, the game's own cap (more breaks the shops). The counter on screen redraws \
                at your next purchase. Needs some cash already (an empty wallet has no item to change).",
        work: |_| say(crate::inventory::wallet(false, true, crate::inventory::WALLET_CAP)),
    },
    Tool {
        label: "BuckMe +$100,000",
        about: "Adds $100,000 to BuckMe, your bank account (big purchases are paid from it).",
        work: |_| say(crate::inventory::wallet(true, false, 100_000)),
    },
    Tool {
        label: "BuckMe +$1,000,000",
        about: "Adds $1,000,000 to BuckMe.",
        work: |_| say(crate::inventory::wallet(true, false, 1_000_000)),
    },
    Tool {
        label: "BuckMe = $999,999,999",
        about: "Sets BuckMe to its cap. If anything in the game misbehaves, set it lower again.",
        work: |_| say(crate::inventory::wallet(true, true, crate::inventory::BANK_CAP)),
    },
    Tool {
        label: "Make This Vehicle Yours",
        about: "The vehicle you sit in becomes yours, parked in a free spot of one of your garages. Take your own active \
                car out of a garage once first (the game says who you are by it). From worldsmith by worldsmithh.",
        work: |_| say(crate::inventory::make_mine()),
    },
];

/// Runs tool `i` of [`TOOLS`] in the game's script thread.
pub fn run(i: usize) -> Result<String, String> {
    let Some(tool) = TOOLS.get(i) else { return Err("no such tool".into()) };
    queue(Action::Run(tool.label, tool.work))
}

fn heal(_: &mut Tick) {
    let p = me();
    let max = call(GET_ENTITY_MAX_HEALTH, &[p[0], p[1], 0])[0] as u32;
    call(SET_ENTITY_HEALTH, &[p[0], p[1], u64::from(max), 0, 0, 0, 0]);
    // The six per-ped vitals {current, max}.
    for vital in 0..6u64 {
        let most = f32::from_bits(call(GET_PED_VITAL_MAX, &[p[0], p[1], vital])[0] as u32);
        if most > 0.0 {
            call(SET_PED_VITAL, &[p[0], p[1], float(most), vital]);
        }
    }
    say(format!("healed ({max} health)"));
}

fn clear_wanted(_: &mut Tick) {
    let p = me();
    call(CLEAR_PLAYER_WANTED_LEVEL, &[p[0], p[1]]);
    say("wanted level cleared".into());
}

fn repair(_: &mut Tick) {
    let Some(v) = my_vehicle(me()) else { return say("not in a vehicle".into()) };
    call(SET_VEHICLE_FIXED, &[v[0], v[1]]);
    call(SET_VEHICLE_ENGINE_HEALTH, &[v[0], v[1], float(1000.0)]);
    call(SET_VEHICLE_DIRT_LEVEL, &[v[0], v[1], float(0.0)]);
    say("vehicle repaired".into());
}

fn flip_vehicle(_: &mut Tick) {
    let Some(v) = my_vehicle(me()) else { return say("not in a vehicle".into()) };
    call(PLACE_ENTITY_ON_GROUND_PROPERLY, &[v[0], v[1], 0]);
    say("vehicle put back on its wheels".into());
}

fn set_time(hour: u64) {
    call(SET_CLOCK_TIME, &[hour, 0, 0, 0]);
    say(format!("time set to {hour:02}:00"));
}

fn clear_area(_: &mut Tick) {
    let p = me();
    let at = call(GET_ENTITY_COORDS, &[p[0], p[1], 0]);
    call(CLEAR_AREA, &[at[0], at[1], float(50.0), CLEAR_AREA_FLAGS]);
    say("area cleared (50 m)".into());
}

/// A teleport landing (Kerosene's `teleport.cpp`, simplified): the mover held frozen low over the spot, at
/// heights in turn, while the game streams the ground's collision around it; once the ground probe answers
/// the same for a few frames, put just above it and let go. If it never answers, back where it was.
struct Landing {
    mover: [u64; 2],
    x: f32,
    y: f32,
    from: (f32, f32, f32),
    frames: u32,
    ground: Option<f32>,
    same: u32,
}

/// Hold heights and frames at each (Kerosene's steps, in frames at about 60 a second).
const HOLDS: [(f32, u32); 7] = [(40.0, 84), (140.0, 42), (8.0, 42), (280.0, 36), (450.0, 36), (650.0, 36), (850.0, 36)];

fn to_waypoint(t: &mut Tick) {
    if call(IS_WAYPOINT_ACTIVE, &[])[0] as u32 == 0 {
        return say("no waypoint on the map".into());
    }
    let (x, y, _) = unvector(call(GET_WAYPOINT_COORDS, &[]));
    let p = me();
    let mover = my_vehicle(p).unwrap_or(p);
    let from = unvector(call(GET_ENTITY_COORDS, &[mover[0], mover[1], 0]));
    call(FREEZE_ENTITY_POSITION, &[mover[0], mover[1], 1]);
    t.landing = Some(Landing { mover, x, y, from, frames: 0, ground: None, same: 0 });
    say("teleporting...".into());
}

fn place(mover: [u64; 2], x: f32, y: f32, z: f32) {
    let at = vector(x, y, z);
    call(SET_ENTITY_COORDS, &[mover[0], mover[1], at[0], at[1], 0, 0, 0, 0, float(-1.0)]);
}

/// One frame of a landing.
fn land(t: &mut Tick) {
    let Some(mut l) = t.landing.take() else { return };
    l.frames += 1;
    // Where the hold is this frame (the steps in turn, twice).
    let mut left = l.frames;
    let mut height = None;
    for _ in 0..2 {
        for &(h, n) in &HOLDS {
            if height.is_none() && left <= n {
                height = Some(h);
            }
            left = left.saturating_sub(n);
        }
    }
    let at = vector(l.x, l.y, 1000.0);
    call(REQUEST_COLLISION_AT_COORD, &[at[0], at[1]]);
    #[repr(C, align(16))]
    struct Four([f32; 4]);
    let (mut found, mut normal) = (Four([0.0; 4]), Four([0.0; 4]));
    let hit = call(
        GET_GROUND_Z_AND_NORMAL,
        &[at[0], at[1], std::ptr::from_mut(&mut found) as u64, std::ptr::from_mut(&mut normal) as u64],
    )[0] as u32
        != 0
        && found.0[0].is_finite();
    if hit {
        let z = found.0[0];
        if l.ground.is_some_and(|g| (g - z).abs() < 0.5) {
            l.same += 1;
        } else {
            l.same = 0;
        }
        l.ground = Some(z);
        if l.same >= 12 {
            place(l.mover, l.x, l.y, z + 1.0);
            call(FREEZE_ENTITY_POSITION, &[l.mover[0], l.mover[1], 0]);
            return say(format!("teleported ({:.0}, {:.0}, {:.0})", l.x, l.y, z));
        }
        place(l.mover, l.x, l.y, z + 2.0);
    } else if let Some(h) = height {
        place(l.mover, l.x, l.y, h);
    } else {
        // The ground never came: back where it was.
        place(l.mover, l.from.0, l.from.1, l.from.2);
        call(FREEZE_ENTITY_POSITION, &[l.mover[0], l.mover[1], 0]);
        return say("the ground there never loaded: put back".into());
    }
    t.landing = Some(l);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The player's model key in 1.0.2.1 (Kerosene, read from the game's model table): the low 64
    /// bits of MurmurHash3 x64 128 of "player_story000_00"; and the empty input.
    #[test]
    fn model_keys_match_the_game() {
        assert_eq!(model_key("Player_Story000_00"), 0x6B13_B6B4_3F95_9856);
        assert_eq!(murmur3_x64_128_low(b""), 0);
    }
}
