//! A DualSense's adaptive triggers and lightbar, from the title's own pad
//! effects. Ported from bandaid (dsvk/bandaid, GPL-3.0, `gameinput/
//! playstation.rs`; its trigger effects after darner's): the encoding of the
//! effects, and the hook on the title's pad apply that reads the effect
//! objects the title builds. The pad itself stays SDL's (`super::sdl`), which
//! sends what is built here with `SDL_SendGamepadEffect` and
//! `SDL_SetGamepadLED`, so no second reader opens the pad's HID device.
//!
//! The title is the Xbox build: its pads have impulse triggers (the levels
//! `SetRumble` carries) and it builds the effect objects of its PlayStation
//! pad class too, which the hook reads. Only a DualSense gets them.
//!
//! - `LARP_DS_TRIGGERS`: `0` or `off`, none (the hook is not placed); `2` a
//!   strong vibration on both triggers (a test); `3` the title's
//!   PlayStation presets (the heavy brake curve left, the rifle break right);
//!   else, unset too, the title's effects.
//! - `LARP_DS_LIGHTBAR`: `off` or `0` leaves the pad's own colour; `#RRGGBB`,
//!   `RRGGBB`, `red`, `amber`, `magenta` or `white`; unset, the title's
//!   PlayStation magenta.

use std::sync::{LazyLock, Mutex, PoisonError};

/// One DualSense adaptive-trigger effect: the eleven bytes Sony's output
/// report carries (mode, then ten parameters).
pub(super) type Trigger = [u8; 11];

/// The latest effect on each trigger. Zero mode means no effect.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Triggers {
    pub left: Trigger,
    pub right: Trigger,
}

/// The title's PlayStation presets (its control settings) and lightbar
/// colours (its light effects).
mod presets {
    pub const RIFLE_SHOTGUN_SNIPER: [u8; 10] = [1, 1, 1, 1, 1, 1, 1, 2, 2, 1];
    pub const VEH_BRAKE_HEAVY: [u8; 10] = [0, 0, 0, 2, 3, 5, 5, 3, 2, 2];
    pub const LIGHTBAR_MAGENTA: [u8; 3] = [0xF3, 0x30, 0xD9];
    pub const LIGHTBAR_RED: [u8; 3] = [0xFF, 0x00, 0x00];
    pub const LIGHTBAR_AMBER: [u8; 3] = [0x94, 0x4F, 0x00];
    pub const LIGHTBAR_WHITE: [u8; 3] = [0xFF, 0xFF, 0xFF];
}

/// `LARP_DS_TRIGGERS`, read once.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Off,
    Title,
    Test,
    Presets,
}

fn mode() -> Mode {
    static MODE: LazyLock<Mode> = LazyLock::new(|| match std::env::var("LARP_DS_TRIGGERS").as_deref().map(str::trim) {
        Ok("0" | "off") => Mode::Off,
        Ok("2") => Mode::Test,
        Ok("3") => Mode::Presets,
        _ => Mode::Title,
    });
    *MODE
}

/// Whether a DualSense gets trigger effects at all.
pub(super) fn enabled() -> bool {
    mode() != Mode::Off
}

/// The lightbar colour to set on a DualSense, `None` to leave its own.
pub(super) fn lightbar() -> Option<[u8; 3]> {
    static LIGHTBAR: LazyLock<Option<[u8; 3]>> =
        LazyLock::new(|| lightbar_for(std::env::var("LARP_DS_LIGHTBAR").ok().as_deref()));
    *LIGHTBAR
}

fn lightbar_for(given: Option<&str>) -> Option<[u8; 3]> {
    let Some(s) = given.map(str::trim) else {
        return Some(presets::LIGHTBAR_MAGENTA);
    };
    match s.to_ascii_lowercase().as_str() {
        "off" | "0" => None,
        "red" => Some(presets::LIGHTBAR_RED),
        "amber" | "orange" => Some(presets::LIGHTBAR_AMBER),
        "magenta" | "pink" => Some(presets::LIGHTBAR_MAGENTA),
        "white" => Some(presets::LIGHTBAR_WHITE),
        _ => {
            let hex = s.strip_prefix('#').unwrap_or(s);
            if hex.len() != 6 {
                return None;
            }
            let byte = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).ok();
            Some([byte(0)?, byte(2)?, byte(4)?])
        }
    }
}

/// Releases an adaptive trigger's motor (mode `0x05`).
pub(super) const fn effect_off() -> Trigger {
    [0x05, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]
}

/// A 10-zone strength array (`0` zone off, `1..=8` force) as the 11-byte
/// multi-position payload (`0x21` feedback, `0x25` weapon, `0x26` vibration
/// with `frequency_hz` at byte 9).
fn encode_multi_position(mode: u8, strengths: [u8; 10], frequency_hz: u8) -> Trigger {
    let mut effect = [0u8; 11];
    let mut mask = 0u16;
    let mut packed = 0u32;
    for (zone, &strength) in strengths.iter().enumerate() {
        if strength == 0 {
            continue;
        }
        mask |= 1u16 << zone;
        packed |= u32::from(strength.min(8) - 1) << (3 * zone);
    }
    if mask == 0 {
        return effect_off();
    }
    effect[0] = mode;
    effect[1] = (mask & 0xFF) as u8;
    effect[2] = ((mask >> 8) & 0x03) as u8;
    effect[3..7].copy_from_slice(&packed.to_le_bytes());
    effect[9] = frequency_hz;
    effect
}

/// The same force (`0..=7`) on all ten zones.
fn zone_effect(mode: u8, force: u8, frequency: u8) -> Trigger {
    let mut effect = [0u8; 11];
    effect[0] = mode;
    effect[1] = 0xFF;
    effect[2] = 0x03;
    let force = u32::from(force.min(7));
    let bits = (0..10).fold(0u32, |bits, zone| bits | force << (3 * zone));
    effect[3..7].copy_from_slice(&bits.to_le_bytes());
    effect[9] = frequency;
    effect
}

fn param_to_zone(pos: f32) -> usize {
    (pos.clamp(0.0, 1.0) * 9.0).round() as usize
}

fn param_to_strength(val: f32) -> u8 {
    if val <= 0.0 { 0 } else { (val.clamp(0.0, 1.0) * 7.0).round() as u8 + 1 }
}

/// A feedback, weapon or vibration effect over the zones `start..=end`.
fn range_effect(mode: u8, start_pos: f32, end_pos: f32, strength: f32, frequency: u8) -> Trigger {
    let start = param_to_zone(start_pos);
    let end = param_to_zone(end_pos).max(start);
    let force = param_to_strength(strength);
    if force == 0 {
        return if mode == 0x26 { zone_effect(0x26, 0, frequency) } else { effect_off() };
    }
    let mut strengths = [0u8; 10];
    strengths[start..=end].fill(force);
    encode_multi_position(mode, strengths, frequency)
}

/// A force rising linearly over the zones `start..=end`.
fn slope_effect(start_pos: f32, end_pos: f32, strength: f32) -> Trigger {
    let start = param_to_zone(start_pos);
    let end = param_to_zone(end_pos).max(start);
    let peak = param_to_strength(strength);
    if peak == 0 {
        return effect_off();
    }
    let span = (end - start).max(1) as f32;
    let mut strengths = [0u8; 10];
    for (i, zone) in (start..=end).enumerate() {
        let t = i as f32 / span;
        strengths[zone] = ((1.0 + t * f32::from(peak - 1)).round() as u8).clamp(1, 8);
    }
    encode_multi_position(0x21, strengths, 0)
}

/// An impulse-trigger level (`0..=1`) as a trigger vibration (`0x26`) of
/// 28 to 80 Hz.
fn vibration(level: f32) -> Trigger {
    if level <= 0.0 {
        return [0u8; 11];
    }
    let level = level.clamp(0.0, 1.0);
    zone_effect(0x26, (level * 7.0).round() as u8, (28.0 + level * 52.0).round() as u8)
}

/// The title's effect type as a DualSense mode: the low values are the
/// modes themselves (3 slope, 4 vibration, 6 weapon), the high ones the
/// title's own enum.
fn trigger_mode(ty: i32) -> u8 {
    match ty {
        1 => 0x01,
        3 => 0x03,
        4 => 0x04,
        5 => 0x05,
        6 => 0x06,
        7 | 79 => 0x21,
        8 => 0x08,
        9 => 0x09,
        11 => 0x0b,
        59 => 0x25,
        68 => 0x26,
        _ => 0,
    }
}

fn effect(ty: i32, params: [f32; 3]) -> Trigger {
    let start = params[0];
    let end = if params[1] > 0.0 { params[1] } else { 1.0 };
    let strength = params[2];
    match trigger_mode(ty) {
        0 | 0x12 => [0u8; 11],
        0x05 => effect_off(),
        0x03 => slope_effect(start, end, strength),
        0x04 | 0x26 => {
            let freq = if params[1] > 1.0 { params[1].clamp(1.0, 250.0).round() as u8 } else { 0x40 };
            range_effect(0x26, start, 1.0, strength, freq)
        }
        0x06 | 0x25 => range_effect(0x25, start, end, strength, 0),
        _ => range_effect(0x21, start, end, strength, 0),
    }
}

/// What the hook read last (the title's own effects), and the levels
/// `SetRumble` carried last.
static HOOKED: Mutex<Triggers> = Mutex::new(Triggers { left: [0; 11], right: [0; 11] });
static LEVELS: Mutex<Triggers> = Mutex::new(Triggers { left: [0; 11], right: [0; 11] });

/// The effects a DualSense is to have now: per trigger, the title's own
/// effect where it has one, else the level `SetRumble` carries for it (an
/// effect on one trigger must not hide the other's level).
pub(super) fn triggers() -> Triggers {
    match mode() {
        Mode::Off => return Triggers::default(),
        Mode::Test => return Triggers { left: zone_effect(0x21, 7, 0), right: zone_effect(0x21, 7, 0) },
        Mode::Presets => {
            return Triggers {
                left: encode_multi_position(0x21, presets::VEH_BRAKE_HEAVY, 0),
                right: encode_multi_position(0x21, presets::RIFLE_SHOTGUN_SNIPER, 0),
            };
        }
        Mode::Title => {}
    }
    let built = *HOOKED.lock().unwrap_or_else(PoisonError::into_inner);
    let levels = *LEVELS.lock().unwrap_or_else(PoisonError::into_inner);
    let pick = |own: Trigger, level: Trigger| if own[0] != 0 { own } else { level };
    Triggers { left: pick(built.left, levels.left), right: pick(built.right, levels.right) }
}

/// What to send after `sent` for `wanted`: a trigger that had an effect
/// and has none now is released (`0x05`), as the pad keeps an effect until
/// told otherwise.
pub(super) fn transition(sent: Triggers, wanted: Triggers) -> Triggers {
    let one = |prev: Trigger, next: Trigger| {
        if next[0] != 0 {
            next
        } else if prev[0] != 0 && prev[0] != 0x05 {
            effect_off()
        } else {
            [0u8; 11]
        }
    };
    Triggers { left: one(sent.left, wanted.left), right: one(sent.right, wanted.right) }
}

/// The title's impulse-trigger levels (`SetRumble`'s third and fourth).
pub(super) fn set_levels(left: f32, right: f32) {
    if enabled() {
        *LEVELS.lock().unwrap_or_else(PoisonError::into_inner) =
            Triggers { left: vibration(left), right: vibration(right) };
    }
}

/// The effect packet `SDL_SendGamepadEffect` takes for a DualSense (SDL's
/// `DS5EffectsState_t`, 47 bytes): the right trigger's effect at 10, the
/// left's at 21, each flagged in the first byte (0x04 right, 0x08 left).
pub(super) fn effect_packet(t: &Triggers) -> [u8; 47] {
    let mut p = [0u8; 47];
    if t.right[0] != 0 {
        p[0] |= 0x04;
        p[10..21].copy_from_slice(&t.right);
    }
    if t.left[0] != 0 {
        p[0] |= 0x08;
        p[21..32].copy_from_slice(&t.left);
    }
    p
}

/// Whether a pad of this vendor and product is a DualSense (or Edge).
pub(super) fn is_dualsense(vendor: u16, product: u16) -> bool {
    vendor == 0x054C && matches!(product, 0x0CE6 | 0x0DF2)
}

/// The title's pad class apply in its image, and the vtable slot that holds
/// it; the hook is placed only where the slot holds that function.
const APPLY_RVA: usize = 0xc16250;
const APPLY_SLOT_RVA: usize = 0x65f1cf0;
/// The image's size, for the pointers the title passes.
const IMAGE_MAX: usize = 0xb06c200;

static ORIGINAL: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Points the title's pad apply at [`apply_hook`], which runs the original
/// and then reads the effects it built. Before the title runs; not with
/// `LARP_DS_TRIGGERS=0`, and not where the slot holds another function
/// (another build of the title).
pub fn install_hook() {
    use std::sync::atomic::{AtomicBool, Ordering};
    use windows_sys::Win32::System::Memory::{PAGE_READWRITE, VirtualProtect};

    static INSTALLED: AtomicBool = AtomicBool::new(false);
    if INSTALLED.swap(true, Ordering::AcqRel) || !enabled() {
        return;
    }
    let Some(base) = crate::runtime::main_image() else {
        return;
    };
    let slot = (base + APPLY_SLOT_RVA) as *mut usize;
    let original = base + APPLY_RVA;
    // SAFETY: the slot lies in the mapped image (its size is past it).
    if unsafe { std::ptr::read_volatile(slot) } != original {
        tracing::info!("DualSense: the title's pad apply is not where this build has it; no adaptive triggers");
        return;
    }
    let mut old = 0;
    // SAFETY: the slot is in the mapped image.
    if unsafe { VirtualProtect(slot.cast(), size_of::<usize>(), PAGE_READWRITE, &mut old) } == 0 {
        tracing::warn!("DualSense: the title's pad apply slot not made writable; no adaptive triggers");
        return;
    }
    ORIGINAL.store(original, Ordering::Release);
    // SAFETY: writable now; the original is stored before the slot names the hook.
    unsafe {
        std::ptr::write_volatile(slot, apply_hook as *const () as usize);
        VirtualProtect(slot.cast(), size_of::<usize>(), old, &mut old);
    }
    tracing::info!("DualSense: the title's pad effects go to a DualSense's adaptive triggers (LARP_DS_TRIGGERS=0 for none)");
}

unsafe extern "system" fn apply_hook(pad: *mut std::ffi::c_void, list: *const std::ffi::c_void) -> u8 {
    let original = ORIGINAL.load(std::sync::atomic::Ordering::Acquire);
    // SAFETY: the function the slot held until the hook took its place.
    let original: unsafe extern "system" fn(*mut std::ffi::c_void, *const std::ffi::c_void) -> u8 =
        unsafe { std::mem::transmute(original) };
    // SAFETY: the title's own call, passed on.
    let result = unsafe { original(pad, list) };
    if let Some(base) = crate::runtime::main_image() {
        // SAFETY: the title's list; `capture` checks what it follows.
        unsafe { capture(base, list) };
    }
    result
}

/// Reads the effect objects the title built (`{ pointer, count }` at
/// `list`) and keeps the last of each trigger.
unsafe fn capture(base: usize, list: *const std::ffi::c_void) {
    let mut found = Triggers::default();
    let in_image = |address: usize, size: usize| address >= base && address.saturating_add(size) <= base + IMAGE_MAX;
    if !list.is_null() {
        // SAFETY: the title passes this layout.
        let (objects, count) = unsafe {
            (
                std::ptr::read_unaligned(list.cast::<*const *const std::ffi::c_void>()),
                std::ptr::read_unaligned(list.cast::<u8>().add(8).cast::<u32>()),
            )
        };
        if !objects.is_null() && (1..=64).contains(&count) {
            for index in 0..count as usize {
                // SAFETY: the title's array of `count` objects.
                let object = unsafe { std::ptr::read_unaligned(objects.add(index)) };
                if object.is_null() {
                    continue;
                }
                // SAFETY: an object starts with its vtable; only its vtable and
                // getter must be the title image's.
                let vtable = unsafe { std::ptr::read_unaligned(object.cast::<usize>()) };
                if !in_image(vtable, 16) {
                    continue;
                }
                // SAFETY: the type getter is the vtable's second method.
                let getter = unsafe { std::ptr::read_unaligned((vtable as *const usize).add(1)) };
                if !in_image(getter, 1) {
                    continue;
                }
                // SAFETY: as above.
                let getter: unsafe extern "system" fn(*const std::ffi::c_void) -> i32 = unsafe { std::mem::transmute(getter) };
                // SAFETY: the object's own method; its subtype at +8 and its
                // parameters at +0x10.
                let (ty, subtype, params, byte) = unsafe {
                    let p = object.cast::<u8>().add(0x10);
                    (
                        getter(object),
                        std::ptr::read_unaligned(object.cast::<u8>().add(8).cast::<u32>()),
                        [
                            std::ptr::read_unaligned(p.cast::<f32>()),
                            std::ptr::read_unaligned(p.add(4).cast::<f32>()),
                            std::ptr::read_unaligned(p.add(8).cast::<f32>()),
                        ],
                        *p,
                    )
                };
                // Types 0 and 10 are the two trigger strengths (10 as a byte),
                // 2 releases one; the others are the adaptive effects.
                let built = match ty {
                    0 => vibration(params[0]),
                    10 => vibration(f32::from(byte) / 255.0),
                    2 => effect_off(),
                    _ => effect(ty, params),
                };
                if built[0] == 0 {
                    continue;
                }
                if subtype == 0 {
                    found.left = built;
                } else {
                    found.right = built;
                }
            }
        }
    }
    *HOOKED.lock().unwrap_or_else(PoisonError::into_inner) = found;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn effects_and_packet() {
        assert_eq!(effect_off()[0], 0x05);
        let weapon = range_effect(0x25, 0.2, 0.6, 1.0, 0);
        assert_eq!(weapon[0], 0x25);
        assert_ne!(weapon[1], 0);
        let t = Triggers { left: weapon, right: [0; 11] };
        let p = effect_packet(&t);
        assert_eq!(p[0], 0x08);
        assert_eq!(&p[21..32], &weapon);
        // A trigger whose effect ends is released once, then left alone.
        let released = transition(t, Triggers::default());
        assert_eq!(released.left, effect_off());
        assert_eq!(transition(released, Triggers::default()), Triggers::default());
        assert_eq!(lightbar_for(Some("#102030")), Some([0x10, 0x20, 0x30]));
        assert_eq!(lightbar_for(Some("off")), None);
        assert!(is_dualsense(0x054C, 0x0CE6) && !is_dualsense(0x045E, 0x028E));
    }
}
