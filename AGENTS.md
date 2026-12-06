# AGENTS.md — Contributor & AI Agent Guide

This document explains how this repository is structured, how to build and verify changes, and the hard rules every human contributor or AI coding agent must follow.

---

## 1. Project Overview

- **What this repository is:** An unofficial open-source community fork of [VIctory](https://github.com/Marvisak/VIctory) (`larp`, a Windows D3D12 compatibility runtime) packaged with a bilingual (EN/RU) WPF GUI launcher (`Larp.cmd` / `bin/gui.ps1`).
- **License:** GNU General Public License v3.0 or later (`GPL-3.0-or-later`).
- **Legal & DMCA policy (STRICT):**
  - **NOT A GAME.** Never commit copyrighted game binaries, game assets, keys, firmware, or proprietary vendor upscaler DLLs (`nvngx_dlss*.dll`, `amd_fidelityfx_*.dll`, `sl.*.dll`).
  - Never mention third-party game titles or publishers in code comments, commit messages, PR descriptions, or documentation.
  - Never commit personal file paths (e.g. `C:\Users\<name>\...`, local `game_dir` values in `options.ini`) or private credentials.

---

## 2. Repository Map

```text
├── AGENTS.md                      # This guide (canonical instructions for agents)
├── CLAUDE.md                      # Claude Code entry point (points to AGENTS.md)
├── README.md                      # User documentation (EN + RU)
├── Larp.cmd                       # Launches bin/gui.ps1 (bilingual WPF GUI launcher)
├── configure.cmd                  # CLI library setup wizard (downloads official DLSS/FSR)
├── series-s.cmd / series-x.cmd    # Direct CLI launch shortcuts
├── options.ini                    # Default launch, VRAM budget, DLSS preset & audio flags
├── bindings.ini                   # Mouse & keyboard bindings (25 actions + aim settings)
├── larp-nvidia-inspector.nip      # Optional NVIDIA Profile Inspector profile
├── bin/
│   ├── larp.exe                   # Prebuilt release binary built from src/
│   ├── gui.ps1                    # WPF GUI launcher (Settings, Controls, NVIDIA Fix, Presets)
│   ├── launch.ps1 / options.ps1   # Launch wrapper & options.ini parser/validator
│   ├── configure.ps1 / libraries.ps1
│   ├── D3D12/                     # Microsoft DirectX 12 Agility SDK redistributable
│   ├── shader-replace/            # Compiled DXIL helper shaders
│   └── SDL3.dll + VC++ runtimes   # Open-source / standard redistributable runtimes
└── src/                           # Complete corresponding Rust + C++ (D3D12MA) source tree
    ├── Cargo.toml                 # Rust workspace root (edition 2024)
    ├── apps/larp/                 # CLI binary crate (`larp`)
    └── crates/
        ├── larp-gpu/              # D3D12 translation, submission, barriers, descriptors, FG
        ├── larp-hle/              # HLE modules (`dstorage`, `gameinput/mnk`, audio, settings)
        ├── larp-shader/           # Shader IR & DXIL emitter
        ├── larp-pipeline/         # Pipeline cache
        ├── larp-game/             # Title-specific hooks & settings bridge
        ├── larp-loader/           # PE loader & hooks
        └── larp-core / larp-pe / larp-formats / larp-tracy
```

---

## 3. Build & Verification Commands

### Rust Runtime (`src/` → `bin/larp.exe`)
Requirements: Windows 10/11 x64, Rust toolchain (`src/rust-toolchain.toml`), MSVC C++17 build tools, Windows SDK (`dxc`).

```powershell
# 1. Always verify diagnostics feature compiles with 0 errors / 0 warnings
cargo check --manifest-path src\Cargo.toml -p larp --features diagnostics

# 2. Build optimized release binary
cargo build --manifest-path src\Cargo.toml --release -p larp

# 3. Deploy built binary into bin/larp.exe (must always match src/)
Copy-Item src\target\release\larp.exe bin\larp.exe -Force

# 4. Sanity check binary
.\bin\larp.exe --version
```

> **Rule:** `bin/larp.exe` MUST always be built directly from `src/` in this repository. Never drop in an external prebuilt binary whose source is not in `src/`.

### PowerShell WPF Launcher (`bin/gui.ps1`, `bin/options.ps1`, `bin/launch.ps1`)
After editing any `.ps1` file, verify PowerShell AST parsing has zero syntax errors:

```powershell
$tokens = $null; $errs = $null
[System.Management.Automation.Language.Parser]::ParseFile('bin\gui.ps1', [ref]$tokens, [ref]$errs) | Out-Null
if ($errs.Count -gt 0) { $errs; exit 1 } else { 'PARSE_OK' }
```

---

## 4. Git Workflow Rules (STRICT)

1. **NEVER push directly to `main`.** Always create or update a feature/PR branch (e.g. `perf/...`, `fix/...`, `feat/...`) so changes can be tested in-game locally before merging via Pull Request.
2. **Keep `src/` and `bin/larp.exe` in sync** in every runtime commit.
3. **Verify before committing:**
   - `cargo check --features diagnostics` passes.
   - `cargo build --release -p larp` passes.
   - No personal `game_dir` path leaked into `options.ini`.
   - No `target/`, `logs/`, `cache/`, `data/`, or proprietary upscaler DLLs staged.

---

## 5. Known Pitfalls & Hard-Won Lessons

Read these before changing rendering, streaming, or graphics presets — these regressions were already hit and fixed:

1. **Do NOT break `drawn::late()` / `no-bake` in `src/crates/larp-gpu/src/pipeline/make.rs`:**
   - Pre-creating decoration/bake pipelines (`PS_BakeDecorations_*`) before render phases build causes black billboards, missing textures, and corrupted alpha/decal artifacts.
   - Keep `LARP_KEEP_DRAWN=no-bake` as default and keep the `LOADING_UNTIL` watchdog heartbeat active during world loading.
2. **Do NOT starve `dstorage` workers (`src/crates/larp-hle/src/modules/dstorage.rs`):**
   - Running 32+ workers at normal priority causes 200–400 ms frametime spikes; capping too low (e.g. 12 workers at `THREAD_PRIORITY_BELOW_NORMAL`) starves highway streaming bursts (16,000+ reads / 5 s) and causes distant road textures to turn black.
   - Current balanced setting: `(cores / 2).clamp(4, 16)` workers at normal priority + reusable thread-local scratch buffers (capped at 4 MiB) + `larp-relay` and `larp-frame-pacer` at `THREAD_PRIORITY_ABOVE_NORMAL`.
3. **Do NOT enable risky `[untested]` graphics settings in presets (`bin/gui.ps1` / `settings.ini`):**
   - Lowering `vrs_enabled = on`, `decal_quality = low`, `tree_quality = low`, `tessellation = low`, `pom_quality = low`, etc. triggers `unordered buffer view: left null` and brings back black billboards / floating triangles with zero FPS gain.
   - Lowering `global_illumination_quality = low`, `ssro_sample_count = 1`, or `shadow_soft_shadows = low` causes lighting/RTGI flicker. Keep them at `default`.
4. **RTX 20/30 DLSS Preset:**
   - Use `dlss_preset = e` (fast CNN) on Ampere/Turing GPUs; Transformer preset `k` is significantly heavier on RTX 3060.
5. **GUI Launcher (`bin/gui.ps1`) conventions:**
   - Maintain full **English + Russian** localization for every new label/tooltip.
   - Always format floats with `[System.Globalization.CultureInfo]::InvariantCulture` when writing `bindings.ini` (Russian/European Windows locales use `,` otherwise, which breaks `mnk.rs` parsing).
   - Validate key names against `src/crates/larp-hle/src/modules/gameinput/mnk.rs` — any single invalid token disables M&K input.

---

## 6. Performance Profiling Guide (`logs/play.log`)

When diagnosing FPS or stutter issues, inspect `logs/play.log` first:
- `X fps, Y ms/frame (A ms preparing: copies ...; B ms on the GPU; C ms copying back ...), N draws/frame`:
  - `B ms on the GPU` near `0–2 ms` → **CPU-bound** (look at `preparing` in `host.rs`, command recording in `draw.rs`, descriptor mirroring in `descriptor/host.rs`, queue draining in `queue.rs`).
  - `B ms on the GPU` high (`>10 ms`) → **GPU-bound** (resolution, DLSS preset/mode, RT settings).
- `dstorage: since the last report reads=... ms_each=... most_running=... workers=... held_back=...`:
  - If `most_running == workers` continuously during movement and textures pop in black, `dstorage` is saturated.
- `VRAM` / `kept mip textures` / `kept textures dropped`:
  - If `kept textures dropped > 0`, lower `kept_max_mb` or `stream_budget` in `options.ini`.
