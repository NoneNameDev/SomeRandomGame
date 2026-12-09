//! The Cheat Menu's tools that go through the title's inventory code: the wallet and BuckMe, and making
//! the vehicle you sit in yours, parked in one of your garages. Build 1.0.2.1 only; offline story mode.
//!
//! - **Wallet** (cash and BuckMe): after Kerosene's `src/wallet.cpp` (MIT, ACDevkit and the Kerosene
//!   contributors), which follows KillianG's mod SDK and letilav0/VISE (both MIT). The balance is an int64
//!   on the player's cash inventory item (type joaat("currency_cash")) in a currency bucket; the item is reached
//!   by walking the player's inventory with the game's own for-each, nothing is scanned. Every function used is
//!   checked against the first twelve bytes its finders recorded before anything is called. The pocket holds
//!   $20,000 at most (more breaks the shops, Kerosene found in game); bigger sums go to BuckMe, the bank.
//! - **Make it yours**: ported from **worldsmith by worldsmithh** and the worldsmith contributors
//!   (GPL-3.0-or-later, <https://github.com/worldsmithh>: `core/src/garage.rs`
//!   `make_mine`, `items`, `free_spot`, `add_record`, `car_serial`, `set_item_data`, `core/src/gamethread.rs`,
//!   `core/src/game.rs` `player_ped`, `core/src/spawn.rs` `nearest_vehicle`). Its notice asks every port to
//!   credit "worldsmith by worldsmithh": this module, the README and the Cheat Menu's credits do. Its tracker
//!   removal (`spawn::clear_slot`) is not ported: a car made yours may keep a tracker it came with.
//!
//! Inventory transactions run on the game's update thread, as worldsmith runs them: a hook at the top of the
//! game's update function ([`GAME_TICK_RVA`]) runs queued work there ([`on_game_thread`]); natives run in the
//! game script thread (`crate::trainer::on_script_thread`).

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;

use crate::debug::read_checked as read;

// ----------------------------------------------------------------------------------------- memory

fn ptr_ok(p: u64) -> bool {
    p >= 0x1_0000 && p >> 47 == 0 && p & 3 == 0
}

fn writable(p: u64, n: usize) -> bool {
    use windows_sys::Win32::System::Memory::{
        MEM_COMMIT, MEMORY_BASIC_INFORMATION, PAGE_EXECUTE_READWRITE, PAGE_EXECUTE_WRITECOPY, PAGE_GUARD, PAGE_NOACCESS,
        PAGE_READWRITE, PAGE_WRITECOPY, VirtualQuery,
    };
    if p < 0x1_0000 {
        return false;
    }
    let mut q = p & !0xfff;
    while q < p + n as u64 {
        let mut info: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
        // SAFETY: a query of our own address space into a local.
        if unsafe { VirtualQuery(q as *const _, &mut info, size_of::<MEMORY_BASIC_INFORMATION>()) } == 0
            || info.State != MEM_COMMIT
            || info.Protect & (PAGE_GUARD | PAGE_NOACCESS) != 0
            || info.Protect & (PAGE_READWRITE | PAGE_WRITECOPY | PAGE_EXECUTE_READWRITE | PAGE_EXECUTE_WRITECOPY) == 0
        {
            return false;
        }
        q += 0x1000;
    }
    true
}

fn base() -> Option<u64> {
    crate::trainer::image_base().map(|b| b as u64)
}

/// The image's size of build 1.0.2.1 (Kerosene's check, with the PE stamp `crate::trainer` checks).
const IMAGE_SIZE: u32 = 0x0B06_D000;

/// Whether the code at each RVA starts with the bytes recorded for it.
fn code_is(base: u64, sigs: &[(u64, [u8; 12])]) -> Result<(), String> {
    let pe = read::<u32>(base as usize + 0x3c).ok_or("the game image can't be read")? as u64;
    let size = read::<u32>((base + pe + 0x18 + 0x38) as usize).unwrap_or(0);
    if size != IMAGE_SIZE {
        return Err("needs game build 1.0.2.1".into());
    }
    for (rva, want) in sigs {
        if read::<[u8; 12]>((base + rva) as usize) != Some(*want) {
            tracing::warn!(rva = format_args!("{rva:#x}"), "cheat menu: the game's code isn't the expected one; off");
            return Err(format!("the game's code at {rva:08X} isn't the expected one"));
        }
    }
    Ok(())
}

// ----------------------------------------------------------------------------------------- the wallet

const MONEY_ITEM: u32 = 0x7C40_7083; // joaat("currency_cash")
/// Currency buckets: the pocket, BuckMe (bank), the stash (VISE's names).
const WALLET_BUCKET: u32 = 0x96F2_DE61;
const BANK_BUCKET: u32 = 0x545A_A73A;
const QTY_OFF: u64 = 0x18;
const DEF_OFF: u64 = 0x38;
const DEF_HASH_OFF: u64 = 0x08;
const INFO_RVA: u64 = 0x0AB5_6E38; // the local player's entity; +0x9C its handle
const ENTITY_FROM_HANDLE_RVA: u64 = 0x050A_B0D0;
const BANK_RVA: u64 = 0x00B7_C910;
const STASH_RVA: u64 = 0x00B7_C990;
const CASH_RVA: u64 = 0x00B7_C9E0;
const TOTAL_RVA: u64 = 0x00B7_CA30;
const READY_RVA: u64 = 0x0012_9270;
const CURRENCY_DEF_RVA: u64 = 0x0333_8D40;
const FOR_EACH_RVA: u64 = 0x02EB_7360;
const ITEM_LOOKUP_RVA: u64 = 0x02EB_6CA0;
const COPY16_RVA: u64 = 0x008D_04C0;
const NOOP_RVA: u64 = 0x0000_4380;
const HUD_RVA: u64 = 0x00B7_CA60;
/// The pocket's cap, and BuckMe's (Kerosene `kWalletCap`, `kBuckMeCap`).
pub const WALLET_CAP: i64 = 20_000;
pub const BANK_CAP: i64 = 999_999_999;

const WALLET_SIGS: [(u64, [u8; 12]); 12] = [
    (HUD_RVA, [0x48, 0x83, 0xEC, 0x48, 0x48, 0x8D, 0x44, 0x24, 0x40, 0x4C, 0x8D, 0x5C]),
    (BANK_RVA, [0x48, 0x83, 0xEC, 0x28, 0x48, 0x8B, 0x05, 0x1D, 0xA5, 0xFD, 0x09, 0x48]),
    (STASH_RVA, [0x48, 0x83, 0xEC, 0x28, 0x48, 0x8B, 0x05, 0x9D, 0xA4, 0xFD, 0x09, 0x48]),
    (CASH_RVA, [0x48, 0x83, 0xEC, 0x28, 0x48, 0x8B, 0x05, 0x4D, 0xA4, 0xFD, 0x09, 0x48]),
    (TOTAL_RVA, [0x48, 0x83, 0xEC, 0x28, 0x48, 0x8B, 0x05, 0xFD, 0xA3, 0xFD, 0x09, 0x48]),
    (READY_RVA, [0x48, 0x89, 0xD0, 0x48, 0x85, 0xD2, 0x74, 0x0A, 0x89, 0xCA, 0x48, 0x89]),
    (CURRENCY_DEF_RVA, [0x56, 0x48, 0x8B, 0x05, 0x58, 0xE8, 0x87, 0x07, 0x48, 0x85, 0xC0, 0x74]),
    (FOR_EACH_RVA, [0x41, 0x56, 0x56, 0x57, 0x53, 0x48, 0x81, 0xEC, 0xF8, 0x00, 0x00, 0x00]),
    (ITEM_LOOKUP_RVA, [0x56, 0x57, 0x66, 0x85, 0xD2, 0x74, 0x6D, 0x0F, 0xB7, 0xD2, 0xC1, 0xE2]),
    (COPY16_RVA, [0x48, 0x85, 0xC9, 0x74, 0x08, 0xC5, 0xF8, 0x10, 0x02, 0xC5, 0xF8, 0x11]),
    (NOOP_RVA, [0xC3, 0xCC, 0xCC, 0xCC, 0xCC, 0xCC, 0xCC, 0xCC, 0xCC, 0xCC, 0xCC, 0xCC]),
    (ENTITY_FROM_HANDLE_RVA, [0x48, 0x83, 0xEC, 0x28, 0xE8, 0x17, 0x00, 0x00, 0x00, 0x48, 0x85, 0xC0]),
];

/// The balances (cash, bank, stash, total) last read in the script thread, for the menu.
static BALANCES: Mutex<Option<[i64; 4]>> = Mutex::new(None);

pub fn balances() -> Option<[i64; 4]> {
    *BALANCES.lock().unwrap_or_else(|e| e.into_inner())
}

unsafe fn getter(base: u64, rva: u64) -> i64 {
    // SAFETY: one of the signature-checked balance getters of build 1.0.2.1: `int64 ()`.
    unsafe { std::mem::transmute::<u64, unsafe extern "C" fn() -> i64>(base + rva)() }
}

/// The game's in-place callback object: a 0x50-byte payload, then invoke / copy / destroy.
#[repr(C, align(16))]
struct Callback {
    payload: [usize; 10],
    invoke: usize,
    copy: usize,
    destroy: usize,
}

struct Scan {
    lookup: usize,
    count: usize,
    items: [u64; 8],
}

/// The callback's invoke: `(payload, element, variant)`, nonzero to go on.
unsafe extern "C" fn collect_item(payload: *mut usize, element: u64, variant: u32) -> u32 {
    // SAFETY: the payload's first word is our `Scan`; the element is the game's (its item list at +8, count +0x10).
    unsafe {
        let scan = &mut *(*payload as *mut Scan);
        let list = *((element + 0x08) as *const u64);
        let count = *((element + 0x10) as *const u16);
        let lookup = std::mem::transmute::<usize, unsafe extern "C" fn(u64, u16, u32, u32) -> u64>(scan.lookup);
        let item = lookup(list, count, MONEY_ITEM, variant);
        if item != 0 && scan.count < 8 {
            scan.items[scan.count] = item;
            scan.count += 1;
        }
    }
    1
}

/// The player's inventory owner (Kerosene's "ped"): `entity_from_handle([[INFO] + 0x9C])`.
unsafe fn inventory_owner(base: u64) -> Option<u64> {
    let info = read::<u64>((base + INFO_RVA) as usize).filter(|&p| ptr_ok(p))?;
    let handle = read::<u32>((info + 0x9c) as usize).filter(|&h| h != 0)?;
    // SAFETY: the signature-checked `entity* (uint32 handle)` of build 1.0.2.1.
    let owner = unsafe { std::mem::transmute::<u64, unsafe extern "C" fn(u32) -> u64>(base + ENTITY_FROM_HANDLE_RVA)(handle) };
    (owner != 0).then_some(owner)
}

/// The cash stacks of a bucket, walked with the game's own functions (script thread).
unsafe fn stacks(base: u64, bucket: u32) -> Result<Vec<u64>, String> {
    let owner = unsafe { inventory_owner(base) }.ok_or("no player character right now")?;
    let id = read::<u32>((owner + 0x0c) as usize).ok_or("no inventory")?;
    let storage = read::<u64>((owner + 0x10) as usize).ok_or("no inventory")?;
    // SAFETY: the signature-checked functions of build 1.0.2.1, with what their finders pass.
    unsafe {
        let ready = std::mem::transmute::<u64, unsafe extern "C" fn(u32, u64) -> u32>(base + READY_RVA);
        if ready(id, storage) == 0 {
            return Err("the inventory isn't ready yet".into());
        }
        let def = std::mem::transmute::<u64, unsafe extern "C" fn(u32) -> u64>(base + CURRENCY_DEF_RVA)(bucket);
        if def == 0 {
            return Err("that currency is unknown".into());
        }
        let mut scan = Scan { lookup: (base + ITEM_LOOKUP_RVA) as usize, count: 0, items: [0; 8] };
        let mut cb = Callback {
            payload: [0; 10],
            invoke: collect_item as *const () as usize,
            copy: (base + COPY16_RVA) as usize,
            destroy: (base + NOOP_RVA) as usize,
        };
        cb.payload[0] = std::ptr::from_mut(&mut scan) as usize;
        std::mem::transmute::<u64, unsafe extern "C" fn(u64, u64, *mut Callback)>(base + FOR_EACH_RVA)(owner, def, &mut cb);
        Ok(scan.items[..scan.count].to_vec())
    }
}

/// Adds `amount` to a bucket, or (absolute) makes it exactly `amount`: Kerosene's `apply`, in the script
/// thread. The first stack takes the difference to the game's own getter; for BuckMe, a set below what the
/// other stacks hold lowers them too, each keeping at least 1. Never 0: the game deletes an emptied item.
fn apply(bank: bool, absolute: bool, amount: i64) -> Result<String, String> {
    let base = base().ok_or("the cheat tools are off")?;
    code_is(base, &WALLET_SIGS)?;
    let limit = if bank { BANK_CAP } else { WALLET_CAP };
    if amount < 1 {
        return Err("that amount can't be applied (it has to leave at least $1)".into());
    }
    let items = unsafe { stacks(base, if bank { BANK_BUCKET } else { WALLET_BUCKET }) }?;
    if items.is_empty() {
        return Err("no cash item there (it may be empty at $0): get some money any normal way first".into());
    }
    let mut q = Vec::with_capacity(items.len());
    for &item in &items {
        let def = read::<u64>((item + DEF_OFF) as usize).unwrap_or(0);
        let kind = read::<u32>((def + DEF_HASH_OFF) as usize).unwrap_or(0);
        let qty = read::<i64>((item + QTY_OFF) as usize).unwrap_or(-1);
        if def == 0 || kind != MONEY_ITEM || !(0..=1_000_000_000_000).contains(&qty) {
            return Err(format!("a cash item failed its checks (type {kind:08X}); nothing written"));
        }
        q.push(qty);
    }
    let sum: i64 = q.iter().sum();
    let now = unsafe { getter(base, if bank { BANK_RVA } else { CASH_RVA }) };
    if !absolute && now >= limit {
        return Err(format!("already at the limit (${limit})"));
    }
    let target = if absolute { amount.min(limit) } else { (now + amount).min(limit) };
    let mut nq = q.clone();
    let delta = target - now;
    if delta >= 0 || !bank {
        nq[0] = q[0] + delta;
        if nq[0] < 1 {
            return Err("that would empty the wallet (the game deletes an empty one)".into());
        }
    } else {
        let mut cut = -delta;
        for k in (0..nq.len()).rev() {
            let take = (nq[k] - 1).min(cut);
            if take > 0 {
                nq[k] -= take;
                cut -= take;
            }
        }
        if cut > 0 {
            return Err("BuckMe can't go that low (part of it sits outside its stacks)".into());
        }
    }
    for (k, &item) in items.iter().enumerate() {
        if nq[k] == q[k] {
            continue;
        }
        let at = item + QTY_OFF;
        if !writable(at, 8) {
            return Err("the balance can't be written".into());
        }
        // SAFETY: the checked cash item's int64 quantity, writable.
        unsafe { std::ptr::write_volatile(at as *mut i64, nq[k]) };
    }
    let (cash, bank_now, stash, total) =
        unsafe { (getter(base, CASH_RVA), getter(base, BANK_RVA), getter(base, STASH_RVA), getter(base, TOTAL_RVA)) };
    *BALANCES.lock().unwrap_or_else(|e| e.into_inner()) = Some([cash, bank_now, stash, total]);
    // The HUD's "wallet updated" message, for the pocket only (after a bank change the screens showed double).
    if !bank {
        // SAFETY: the signature-checked `void (int64 total, cash, stash, bank)`.
        unsafe { std::mem::transmute::<u64, unsafe extern "C" fn(i64, i64, i64, i64)>(base + HUD_RVA)(total, cash, stash, bank_now) };
    }
    tracing::info!(bank, absolute, amount, stacks = ?q, now = ?nq, cash, bank_now, sum, "cheat menu: wallet changed");
    let shown = if bank { bank_now } else { cash };
    Ok(format!(
        "{} ${now} -> ${shown}{}",
        if bank { "BuckMe" } else { "cash" },
        if bank { "" } else { " (the on-screen counter redraws at the next purchase)" }
    ))
}

/// Reads the balances in the script thread, for the menu.
pub fn refresh() {
    std::thread::spawn(|| {
        let Some(base) = base() else { return };
        if code_is(base, &WALLET_SIGS).is_err() {
            return;
        }
        let read = crate::trainer::on_script_thread(move || unsafe {
            [getter(base, CASH_RVA), getter(base, BANK_RVA), getter(base, STASH_RVA), getter(base, TOTAL_RVA)]
        });
        if read.is_some() {
            *BALANCES.lock().unwrap_or_else(|e| e.into_inner()) = read;
        }
    });
}

/// Changes the pocket or BuckMe on a thread of ours (the work itself in the script thread).
pub fn wallet(bank: bool, absolute: bool, amount: i64) -> String {
    if crate::trainer::image_base().is_none() {
        return "The cheat tools are off: build 1.0.2.1 only.".into();
    }
    std::thread::spawn(move || {
        let r = crate::trainer::on_script_thread(move || apply(bank, absolute, amount))
            .unwrap_or_else(|| Err("the game's script thread did not answer".into()));
        crate::trainer::report(r.unwrap_or_else(|e| e));
    });
    "Asked.".into()
}

// ----------------------------------------------------------------------------------------- the game thread
// worldsmith by worldsmithh (core/src/gamethread.rs): a hook at the top of the game's update function runs
// queued work there; the trampoline saves the volatile registers and xmm0-5, calls `on_tick`, then runs the
// function's own first eight bytes (push r15, r14, r12, rsi, rdi) and jumps back.

const GAME_TICK_RVA: u64 = 0x051F_20F0;
const GAME_TICK_ENTRY: [u8; 8] = [0x41, 0x57, 0x41, 0x56, 0x41, 0x54, 0x56, 0x57];

type GameJob = Box<dyn FnOnce() + Send>;
static GAME_JOBS: Mutex<Vec<GameJob>> = Mutex::new(Vec::new());
static GAME_OPEN: AtomicBool = AtomicBool::new(false);

extern "C" fn on_game_tick() {
    if !GAME_OPEN.load(Ordering::Acquire) {
        return;
    }
    let Ok(mut q) = GAME_JOBS.try_lock() else { return };
    if q.is_empty() {
        return;
    }
    let jobs = std::mem::take(&mut *q);
    drop(q);
    for job in jobs {
        job();
    }
}

fn trampoline(back: u64) -> Vec<u8> {
    let mut c = vec![0x50, 0x51, 0x52, 0x41, 0x50, 0x41, 0x51, 0x41, 0x52, 0x41, 0x53];
    c.extend([0x48, 0x83, 0xec, 0x60]);
    for n in 0..6u8 {
        c.extend([0xf3, 0x0f, 0x7f, 0x44 | (n << 3), 0x24, n * 0x10]);
    }
    c.extend([0x48, 0x83, 0xec, 0x20]);
    c.extend([0x48, 0xb8]);
    c.extend((on_game_tick as *const () as u64).to_le_bytes());
    c.extend([0xff, 0xd0]);
    c.extend([0x48, 0x83, 0xc4, 0x20]);
    for n in 0..6u8 {
        c.extend([0xf3, 0x0f, 0x6f, 0x44 | (n << 3), 0x24, n * 0x10]);
    }
    c.extend([0x48, 0x83, 0xc4, 0x60]);
    c.extend([0x41, 0x5b, 0x41, 0x5a, 0x41, 0x59, 0x41, 0x58, 0x5a, 0x59, 0x58]);
    c.extend(GAME_TICK_ENTRY);
    c.extend([0xff, 0x25, 0, 0, 0, 0]);
    c.extend(back.to_le_bytes());
    c
}

/// Places the game-thread hook, before the title runs (`crate::trainer::install`).
pub fn install(base: usize) {
    let site = base + GAME_TICK_RVA as usize;
    if read::<[u8; 8]>(site) != Some(GAME_TICK_ENTRY) {
        tracing::warn!("cheat menu: the game's update function isn't where build 1.0.2.1 has it; garage tools off");
        return;
    }
    let code = trampoline(site as u64 + 8);
    let Ok(at) = larp_loader::near_data(site, code.len() + 16) else {
        tracing::warn!("cheat menu: no room near the game's update function; garage tools off");
        return;
    };
    use windows_sys::Win32::System::Memory::{PAGE_EXECUTE_READWRITE, VirtualProtect};
    // SAFETY: our own block near the site, written then made executable (kept writable: the page may hold
    // other data of the loader's).
    let placed = unsafe {
        std::ptr::copy_nonoverlapping(code.as_ptr(), at as *mut u8, code.len());
        let mut old = 0u32;
        VirtualProtect(at as *const _, code.len(), PAGE_EXECUTE_READWRITE, &mut old) != 0
    };
    let rel = (at as i64 - (site as i64 + 5)) as i32;
    let mut jump = [0x90u8; 8];
    jump[0] = 0xe9;
    jump[1..5].copy_from_slice(&rel.to_le_bytes());
    // SAFETY: the function's first eight bytes are whole instructions (checked above); the title has not
    // started, so no thread runs them.
    if placed && unsafe { larp_loader::patch(site, &GAME_TICK_ENTRY, &jump) }.is_ok() {
        GAME_OPEN.store(true, Ordering::Release);
        tracing::info!("cheat menu: game-thread hook placed (inventory transactions)");
    } else {
        tracing::warn!("cheat menu: the game-thread hook could not be placed; garage tools off");
    }
}

/// Runs `f` on the game's update thread and waits for it (5 s at most).
fn on_game_thread<R: Send + 'static>(f: impl FnOnce() -> R + Send + 'static) -> Option<R> {
    if !GAME_OPEN.load(Ordering::Acquire) {
        return None;
    }
    let (tx, rx) = std::sync::mpsc::channel();
    GAME_JOBS.lock().unwrap_or_else(|e| e.into_inner()).push(Box::new(move || {
        let _ = tx.send(f());
    }));
    rx.recv_timeout(std::time::Duration::from_secs(5)).ok()
}

// ----------------------------------------------------------------------------------------- the garage
// worldsmith by worldsmithh (core/src/garage.rs, game.rs, spawn.rs), build 1.0.2.1.

const LOCAL_PLAYER_RVA: u64 = 0x0AB5_6E38;
const PED_POOL_RVA: u64 = 0x0ABB_6918;
const ENTITY_POOLS_RVA: u64 = 0x0ABB_E7C0;
const INVENTORY_OF_RVA: u64 = 0x050A_B0D0;
const TXN_BEGIN_RVA: u64 = 0x02EC_2410;
const OP_INIT_RVA: u64 = 0x02EB_A520;
const OP_ADD_RVA: u64 = 0x015A_4F20;
const OP_DROP_RVA: u64 = 0x00BF_E920;
const TXN_SUBMIT_RVA: u64 = 0x00DA_ABA0;
const SET_DATA_SUBMIT_RVA: u64 = 0x02EC_06B0;
const SET_DATA_OBJ_VT_RVA: u64 = 0x0655_D0B0;
const SET_DATA_REQ_VT_RVA: u64 = 0x0655_D1A0;
const TXN_NONE_RVA: u64 = 0x0AB3_CD80;
const HANDLE_OF_RVA: u64 = 0x002A_6520;
const REASON_ADD: u32 = 0xBC94_03C8;
const STOCK_PRESET: u32 = 0xA9A6_5866;
const SERIAL_DECOR: u32 = 0x45EE_BD7D;
// Natives: make a vehicle record; decorators (exists / get / set).
const ADD_RECORD: u64 = 0xB06B_500D_CD93_7238;
const DECOR_EXISTS: u64 = 0xCB9B_2320_262E_3240;
const DECOR_GET: u64 = 0x889D_0264_BB24_9D8D;
const DECOR_SET: u64 = 0xAD59_F6F0_1770_B280;
const GET_VEHICLE_PED_IS_USING: u64 = 0xE5D1_5782_9F6B_52FE;
const PLAYER_PED_ID: u64 = 0x6471_F11F_F69D_8A77;
const ENTITY_TYPE_PED: u8 = 3;
const HANDLE_IDX: u32 = 0x0001_ffff;

pub fn joaat(s: &str) -> u32 {
    let mut h: u32 = 0;
    for &c in s.as_bytes() {
        h = h.wrapping_add(u32::from(c));
        h = h.wrapping_add(h << 10);
        h ^= h >> 6;
    }
    h = h.wrapping_add(h << 3);
    h ^= h >> 11;
    h.wrapping_add(h << 15)
}

fn rd<T: Copy>(p: u64) -> Option<T> {
    read::<T>(p as usize)
}

fn world_position(entity: u64) -> Option<[f32; 3]> {
    let [x, y, z] = rd::<[f32; 3]>(entity + 0x70)?;
    let [cx, cy] = rd::<[i16; 2]>(entity + 0x7c)?;
    Some([x + f32::from(cx) * 32.0, y + f32::from(cy) * 32.0, z])
}

fn player_ped(base: u64) -> Result<u64, String> {
    let player = rd::<u64>(base + LOCAL_PLAYER_RVA).filter(|&p| ptr_ok(p)).ok_or("no local player")?;
    let handle = rd::<u32>(player + 0x9c).ok_or("no player handle")?;
    let idx = handle & HANDLE_IDX;
    if idx == HANDLE_IDX {
        return Err("no player ped".into());
    }
    for rva in [ENTITY_POOLS_RVA + 3 * 8, PED_POOL_RVA] {
        let Some(pool) = rd::<u64>(base + rva).filter(|&p| ptr_ok(p)) else { continue };
        let storage = rd::<u64>(pool).unwrap_or(0);
        let elem = u64::from(rd::<u32>(pool + 8).unwrap_or(0));
        let flags = rd::<u64>(pool + 0x28).unwrap_or(0);
        let occ = rd::<u32>(pool + 0x30).unwrap_or(0);
        if !ptr_ok(storage) || !ptr_ok(flags) || occ == 0 || !(1..=0x4_0000).contains(&elem) {
            continue;
        }
        let flag = rd::<u32>(flags + u64::from(idx) * 4).unwrap_or(0);
        let ped = storage + u64::from(idx) * elem;
        if flag & occ == occ && rd::<u8>(ped + 0x30) == Some(ENTITY_TYPE_PED) {
            return Ok(ped);
        }
    }
    Err("the player ped wasn't found in the pools".into())
}

/// The vehicle (its entity) nearest the player within `r` metres, from the vehicle pool.
fn nearest_vehicle(base: u64, ped: u64, r: f32) -> Option<u64> {
    let p = world_position(ped)?;
    let ptr = |x: u64| rd::<u64>(x).filter(|&v| ptr_ok(v)).unwrap_or(0);
    let pool = ptr(base + ENTITY_POOLS_RVA + 2 * 8);
    let (storage, elem, n, flags, occ) =
        (ptr(pool), u64::from(rd::<u32>(pool + 8)?), rd::<u32>(pool + 0xc)?, ptr(pool + 0x28), rd::<u32>(pool + 0x30)?);
    (0..u64::from(n.min(0x1_0000)))
        .filter(|&i| rd::<u32>(flags + i * 4).unwrap_or(0) & occ == occ)
        .map(|i| storage + i * elem)
        .map(|v| (v, world_position(v).map_or(f32::MAX, |q| (q[0] - p[0]).hypot(q[1] - p[1]))))
        .filter(|x| x.1 < r)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|x| x.0)
}

#[derive(Clone, Copy)]
struct Item {
    ptr: u64,
    hash: u32,
    parent: u64,
    slot: u32,
}

/// Every item of the player's inventory (its group table walked; the inventory found in the game thread).
fn items(base: u64, ped: u64) -> Vec<Item> {
    let id = rd::<u32>(ped + 0x9c).unwrap_or(0);
    let inv = on_game_thread(move || unsafe {
        std::mem::transmute::<u64, unsafe extern "C" fn(u32) -> u64>(base + INVENTORY_OF_RVA)(id)
    })
    .unwrap_or(0);
    let Some(c) = rd::<u64>(inv + 0x10).filter(|&c| ptr_ok(c)) else { return Vec::new() };
    let (Some(n), Some(groups)) = (rd::<u32>(c + 0x60), rd::<u64>(c + 0x68).filter(|&p| ptr_ok(p))) else { return Vec::new() };
    let mut out = Vec::new();
    for gi in 0..u64::from(n.min(4096)) {
        let grp = groups + gi * 400;
        let Some(ctl) = rd::<[u8; 16]>(grp) else { continue };
        for (k, &cb) in ctl.iter().enumerate() {
            if cb >= 0x80 {
                continue;
            }
            let Some(ptr) = rd::<u64>(grp + 16 + k as u64 * 24 + 16).filter(|&p| ptr_ok(p)) else { continue };
            let hash = rd::<u64>(ptr + 0x38).and_then(|d| rd::<u32>(d + 0x08)).unwrap_or(0);
            out.push(Item { ptr, hash, parent: rd(ptr + 0x30).unwrap_or(0), slot: rd(ptr + 0x40).unwrap_or(0) });
        }
    }
    out
}

fn spot_of(slot: u32) -> Option<u32> {
    (0..40).find(|&k| joaat(&format!("slotid_vehicle_{k}")) == slot)
}

struct Garage {
    item: u64,
    spots: u32,
    property: u32,
}

fn garages(all: &[Item]) -> Vec<Garage> {
    let size = |h: u32| (1..=10).find(|&n| joaat(&format!("garage_{n:02}")) == h);
    let by = |p: u64| all.iter().find(|i| i.ptr == p);
    all.iter()
        .filter_map(|i| {
            let spots = size(i.hash)?;
            let property = by(by(i.parent)?.parent)?.hash;
            Some(Garage { item: i.ptr, spots, property })
        })
        .collect()
}

fn free_spot(all: &[Item]) -> Option<(Garage, u32)> {
    let mut gs = garages(all);
    gs.sort_by_key(|g| g.spots);
    gs.into_iter().find_map(|g| {
        let shown = if g.spots == 1 { 0..1 } else { 1..g.spots };
        let spot = shown.into_iter().find(|&k| !all.iter().any(|i| i.parent == g.item && spot_of(i.slot) == Some(k)))?;
        Some((g, spot))
    })
}

type VehicleData = [u8; 0x38];

fn put(d: &mut VehicleData, at: usize, v: u32) {
    d[at - 0x50..at - 0x4c].copy_from_slice(&v.to_le_bytes());
}

/// A new item `hash` under `parent` at `slot`: one transaction of the game's (game thread).
fn create_item(base: u64, ped: u64, parent: u64, slot: u32, hash: u32) -> Result<(), String> {
    let guid = rd::<[u64; 2]>(parent + 0x20).ok_or("parent unreadable")?;
    let id = rd::<u32>(ped + 0x9c).unwrap_or(0);
    on_game_thread(move || unsafe {
        let inv = std::mem::transmute::<u64, unsafe extern "C" fn(u32) -> u64>(base + INVENTORY_OF_RVA)(id);
        if !ptr_ok(inv) {
            return Err("no inventory".to_string());
        }
        let begin = std::mem::transmute::<u64, unsafe extern "C" fn(u64, u32, u8, u64) -> u64>(base + TXN_BEGIN_RVA);
        let mut txn = begin(inv, REASON_ADD, 0, 0);
        if txn == 0 {
            return Err("the game refused the transaction".to_string());
        }
        #[repr(C, align(16))]
        struct Op([u8; 0x240]);
        let mut op = Op([0; 0x240]);
        let zero = [0u64; 2];
        let init = std::mem::transmute::<
            u64,
            unsafe extern "C" fn(*mut Op, u32, i64, *const [u64; 2], u32, u8, u32, *const [u64; 2], u64, u8),
        >(base + OP_INIT_RVA);
        init(&mut op, hash, 1, &guid, slot, 0, REASON_ADD, &zero, 0, 1);
        let add = std::mem::transmute::<u64, unsafe extern "C" fn(u64, *mut Op, u8) -> u8>(base + OP_ADD_RVA);
        let ok = add(txn, &mut op, 0);
        std::mem::transmute::<u64, unsafe extern "C" fn(*mut Op)>(base + OP_DROP_RVA)(&mut op);
        let submit = std::mem::transmute::<u64, unsafe extern "C" fn(u64, *mut u32, *mut u64)>(base + TXN_SUBMIT_RVA);
        let mut out = 0u32;
        submit(inv, &mut out, &mut txn);
        if ok == 0 { Err(format!("the game refused the item (txn {out:#x})")) } else { Ok(()) }
    })
    .unwrap_or_else(|| Err("the game thread did not answer".into()))
}

/// A vehicle item's data block (+0x50..+0x88) set through the game's transaction (game thread).
fn set_item_data(base: u64, ped: u64, item: u64, data: VehicleData) -> Result<(), String> {
    let (Some(key), Some(def)) = (rd::<[u8; 16]>(item + 0x20), rd::<u64>(item + 0x38)) else {
        return Err("item unreadable".into());
    };
    let hash = rd::<u32>(def + 0x08).unwrap_or(0);
    let id = rd::<u32>(ped + 0x9c).unwrap_or(0);
    on_game_thread(move || unsafe {
        let inv = std::mem::transmute::<u64, unsafe extern "C" fn(u32) -> u64>(base + INVENTORY_OF_RVA)(id);
        if !ptr_ok(inv) {
            return Err("no inventory".to_string());
        }
        #[repr(C, align(16))]
        struct Obj([u8; 0x40]);
        let mut obj = Obj([0; 0x40]);
        obj.0[..8].copy_from_slice(&(base + SET_DATA_OBJ_VT_RVA).to_le_bytes());
        obj.0[8..].copy_from_slice(&data);
        #[repr(C, align(16))]
        struct Req([u8; 0x38]);
        let mut req = Req([0; 0x38]);
        req.0[0x00..0x08].copy_from_slice(&(base + SET_DATA_REQ_VT_RVA).to_le_bytes());
        req.0[0x0c..0x10].copy_from_slice(&0x74b3_1be3u32.to_le_bytes());
        req.0[0x10..0x14].copy_from_slice(&0x5fc0_cebbu32.to_le_bytes());
        req.0[0x14] = 1;
        req.0[0x18..0x28].copy_from_slice(&key);
        req.0[0x28..0x30].copy_from_slice(&(&obj as *const Obj as u64).to_le_bytes());
        req.0[0x30..0x34].copy_from_slice(&hash.to_le_bytes());
        let submit = std::mem::transmute::<u64, unsafe extern "C" fn(u64, *mut u32, *const Req, u8)>(base + SET_DATA_SUBMIT_RVA);
        let mut txn = 0u32;
        submit(inv, &mut txn, &req, 0);
        let none = rd::<u32>(base + TXN_NONE_RVA).unwrap_or(u32::MAX);
        if txn == none { Err(format!("the game refused the car's data (txn {txn:#x})")) } else { Ok(()) }
    })
    .unwrap_or_else(|| Err("the game thread did not answer".into()))
}

/// The script reference of entity `ent` (the game's own conversion).
unsafe fn handle_of(base: u64, ent: u64) -> [u64; 2] {
    let mut h = [0u64; 2];
    // SAFETY: the game's `(entity, out, 2)` conversion of build 1.0.2.1.
    unsafe { std::mem::transmute::<u64, unsafe extern "C" fn(u64, *mut [u64; 2], i32)>(base + HANDLE_OF_RVA)(ent, &mut h, 2) };
    h
}

/// The vehicle's serial decorator, set once (script thread).
fn car_serial(base: u64, veh: u64) -> u32 {
    let fresh = u64::from(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |d| d.subsec_nanos()) | 1);
    crate::trainer::on_script_thread(move || {
        let h = unsafe { handle_of(base, veh) };
        let has = crate::trainer::native(DECOR_EXISTS, &[h[0], h[1], u64::from(SERIAL_DECOR)])[0] & 0xff != 0;
        if has {
            return crate::trainer::native(DECOR_GET, &[h[0], h[1], u64::from(SERIAL_DECOR)])[0] as u32;
        }
        crate::trainer::native(DECOR_SET, &[h[0], h[1], u64::from(SERIAL_DECOR), fresh]);
        fresh as u32
    })
    .unwrap_or(fresh as u32)
}

/// The model's name, by its hash ([veh + 0x20] + 0x68) among the vehicle list's names.
fn model_name(veh: u64) -> Option<String> {
    let h = rd::<u32>(rd::<u64>(veh + 0x20)? + 0x68)?;
    crate::trainer::lists()
        .vehicles
        .iter()
        .map(|v| v.1.split(" (").next().unwrap_or_default().to_owned())
        .find(|n| joaat(n) == h)
}

static BUSY: AtomicU64 = AtomicU64::new(0);

/// Makes the vehicle you sit in yours: a vehicle item in a free spot of one of your garages, with the
/// game's own record of how it looks, your owner id and its serial (worldsmith's `make_mine`).
pub fn make_mine() -> String {
    if !GAME_OPEN.load(Ordering::Acquire) || crate::trainer::image_base().is_none() {
        return "The garage tools are off: build 1.0.2.1 only (see the log).".into();
    }
    if BUSY.swap(1, Ordering::AcqRel) == 1 {
        return "Busy with the last one.".into();
    }
    std::thread::spawn(|| {
        let r = make_mine_now();
        BUSY.store(0, Ordering::Release);
        crate::trainer::report(r.unwrap_or_else(|e| e));
    });
    "Asked: making it yours...".into()
}

fn make_mine_now() -> Result<String, String> {
    let base = base().ok_or("the cheat tools are off")?;
    let seated = crate::trainer::on_script_thread(|| {
        let p = crate::trainer::native(PLAYER_PED_ID, &[]);
        let v = crate::trainer::native(GET_VEHICLE_PED_IS_USING, &[p[0], p[1], 0]);
        v[0] != 0 || v[1] != 0
    })
    .ok_or("the game's script thread did not answer")?;
    if !seated {
        return Err("sit in the vehicle first".into());
    }
    let ped = player_ped(base)?;
    let veh = nearest_vehicle(base, ped, 3.0).ok_or("the vehicle you're in wasn't found")?;
    let name = model_name(veh).ok_or("unknown model (not in trainer\\vehicles.txt)")?;
    let hash = joaat(&format!("vehiclespec_{name}_base_spec_item"));
    let all = items(base, ped);
    if all.is_empty() {
        return Err("your inventory couldn't be read".into());
    }
    let cars: Vec<&Item> = all.iter().filter(|i| spot_of(i.slot).is_some() && i.hash != 0).collect();
    let owner = cars
        .iter()
        .filter(|c| rd::<u8>(c.ptr + 0x6d).is_some_and(|f| f & 0x08 != 0))
        .find_map(|c| rd::<u32>(c.ptr + 0x58))
        .ok_or("no active car out: take your own active car out of a garage once, so the game says who you are")?;
    let (garage, spot) = free_spot(&all).ok_or("no free garage spot")?;
    let key = crate::trainer::on_script_thread(move || {
        let h = unsafe { handle_of(base, veh) };
        crate::trainer::native(ADD_RECORD, &[h[0], h[1], 1])[0] as u32
    })
    .filter(|&k| k != 0)
    .ok_or("the game made no record of the car (50 in use?)")?;
    let mut d: VehicleData = [0; 0x38];
    put(&mut d, 0x68, key);
    put(&mut d, 0x58, owner);
    put(&mut d, 0x5c, car_serial(base, veh));
    put(&mut d, 0x7c, STOCK_PRESET);
    d[0x80 - 0x50] = 1;
    d[0x6c - 0x50] = 0x30;
    put(&mut d, 0x70, garage.property);
    let slot = joaat(&format!("slotid_vehicle_{spot}"));
    create_item(base, ped, garage.item, slot, hash)?;
    // The new item, once the game has made it.
    let mut root = None;
    for _ in 0..30 {
        std::thread::sleep(std::time::Duration::from_millis(100));
        if let Some(i) = items(base, ped).into_iter().find(|i| i.parent == garage.item && i.slot == slot && !all.iter().any(|b| b.ptr == i.ptr)) {
            root = Some(i.ptr);
            break;
        }
    }
    let root = root.ok_or("the car's item did not appear")?;
    set_item_data(base, ped, root, d)?;
    tracing::info!(name, spot, property = format_args!("{:08x}", garage.property), record = format_args!("{key:08x}"), "cheat menu: vehicle made yours");
    Ok(format!("{name} is yours: spot {spot} of a garage (record {key:08x})"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// joaat as the game hashes (worldsmith's test: "purchase" is the owned wardrobe's reason).
    #[test]
    fn joaat_matches_the_game() {
        assert_eq!(joaat("purchase"), 0xb178_44b4);
        assert_eq!(joaat("currency_cash"), MONEY_ITEM);
    }
}
