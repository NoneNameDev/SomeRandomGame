# larp GUI Launcher & Optimized Fork (Community Fork of VIctory)

> [!IMPORTANT]
> **THIS REPOSITORY IS NOT A GAME.**
> This is an **unofficial community fork** of the open-source [VIctory](https://github.com/Marvisak/VIctory) (`larp`) Direct3D 12 runtime, packaged together with a **GUI launcher and configuration front-end ("a launcher for the launcher")** (`Larp.cmd` / `bin/gui.ps1`).
>
> - **No copyrighted game content:** This repository contains **zero games, zero game binaries, zero game assets, zero encryption/decryption keys, and zero console firmware/BIOS files**. You must provide your own legally obtained files.
> - **No proprietary upscaler binaries bundled:** NVIDIA DLSS, NVIDIA Streamline, and AMD FSR DLLs are **not** included in this repository. They are optionally downloaded directly from their official public vendor repositories when you run the setup wizard.
> - **Open-source fork (GPL-3.0-or-later):** This is a modified derivative work of [VIctory](https://github.com/Marvisak/VIctory), distributed with full corresponding source code in [`src/`](src/) under the **GNU General Public License v3.0 or later** ([LICENSE](LICENSE)).

> [!NOTE]
> **Важно (RU): ЭТО НЕ ИГРА.**
> Данный репозиторий — это **неофициальный форк** открытого слоя совместимости [VIctory](https://github.com/Marvisak/VIctory) (`larp`) и **графический лаунчер-оболочка для самого лаунчера (`larp`)** с удобной настройкой параметров и пресетами. Репозиторий **не содержит никаких игр, игровых ресурсов, ключей, прошивок или проприетарных DLL** (DLSS/FSR скачиваются отдельно напрямую из официальных репозиториев NVIDIA/AMD). Весь модифицированный исходный код открыт в папке [`src/`](src/) по лицензии GPL-3.0-or-later.

---

## Fork & Modification Notice (GPL-3.0)

In accordance with **Section 5 of the GNU General Public License v3.0**:
- **Upstream Base:** [VIctory](https://github.com/Marvisak/VIctory) (`larp`), licensed under GPL-3.0-or-later.
- **Modified By:** Nikz (community fork, modified **2026**).
- **License:** Distributed as a whole under **GPL-3.0-or-later** ([LICENSE](LICENSE)), with **NO WARRANTY** of any kind. Complete corresponding source code for the prebuilt `bin/larp.exe` binary is included in [`src/`](src/).

### Summary of Modifications Over Upstream

#### 1. Bilingual WPF GUI Launcher — "Launcher for the Launcher" (`Larp.cmd`, `bin/gui.ps1`)
- Standalone dark-themed Windows WPF configuration front-end for managing `larp` without editing `.ini` files by hand.
- Instant **English / Russian** UI switcher (English default).
- **Interactive Keyboard & Mouse Controls Editor (`bindings.ini`):** Live press-any-key / click-mouse / scroll-wheel binding capture for all 25 actions, secondary key support, conflict detection, 1:1 mouse aim sensitivity sliders, sprint mode selector, and PC/Default presets.
- Full editor for all `options.ini` launch/memory/driver flags and all **97 `settings.ini` graphics options** (with live search and modified-only filter).
- One-click hardware presets (e.g. **RTX 3060 · 60 FPS (DLSS E + FG 2x)**, **RTX 3060 · 30 FPS Native**, **Series X**).
- Built-in **NVIDIA Profile Inspector Fix (`0x001ABC0F = 0x40000000`)** manager: live status detection, one-click elevated apply, pre-launch reminder, and `.nip` export (`larp-nvidia-inspector.nip`).
- Built-in upscaler library status check and wrapper for `configure.cmd`.

#### 2. Runtime & D3D12 Layer Optimizations (`src/`)
- **Single-Pass 4K/HiDPI Swap-Chain Composite (`planes.rs`, `dlssfg.rs`, `host.rs`):** Fuses scaled frame stretch + premultiplied UI plane overlay into one fullscreen shader draw (`record_composite`), cutting 4K swap-chain composite draw calls and backbuffer read-modify-write bandwidth in half.
- **Submission Hot-Path Reduction (`host.rs`):** Replaces SipHash `HashMap` with `FastMap` in `submit()` and `card_before()`, and eliminates per-list/per-entry temporary `Vec` allocations across `PLANNED`, `backs`, and `writes`.
- **Deferred No-Bake Pipeline Pre-Creation (`pipeline/make.rs`):** Defers pre-creating previously drawn graphics pipelines until after the title builds its render phases (`drawn::late()`) and excludes decoration/bake pipelines by default (`LARP_KEEP_DRAWN=no-bake`), fixing black billboards, missing textures, and corrupted alpha/decal artifacts, plus extends watchdog heartbeat during world loading.
- **Deferred Staged View Release (`descriptor/stage.rs`):** Retires staged descriptor slots and host resources only after the GPU fence clears all in-flight work, preventing GPU use-after-free / missing textures while gating per-slot null SRV writes behind the `diagnostics` feature in release builds.
- **Global Barrier Deduplication (`barriers.rs`):** Deduplicates exact duplicate global barriers inside `Barrier()` calls without changing synchronization or access flags.
- **Coalesced Copy Queue & Staging (`heapfeed.rs`, `staging.rs`, `host.rs`):**
  - Coalesces consecutive adjacent heap-feed uploads directly inside staging arenas (`Staging::try_extend`).
  - Merges adjacent contiguous `CopyBufferRegion` calls on the copy queue.
  - Reuses scratch buffers in `Spans::add` and uses `FastMap` in `copy_runs`, cutting per-frame heap allocations.
- **Fast-Path View-Heap Picks (`draw.rs`):** `Picks::same()` skips redundant map/set rebuilds when rewritten descriptor slots are unchanged.
- **Smoother Frame Generation Pacing (`dlssfg.rs`, `frame.rs`):**
  - EWMA frame interval smoothing (75% history / 25% latest, clamped `8..67 ms`) and clamped `frame_ms` for stable FSR 3.1 optical flow pacing.
  - Sub-millisecond hybrid sleep + lock-free spin finish in `frame::wait()` and `dlssfg::pacer()` to reduce Windows timer judder on 30 → 60 FPS pacing.
- **Audio DSP (`dsp_convolution = on`):** Phone calls and reverb go through the audio DSP's convolution. `off` (`LARP_DSP_CONVOLUTION=0`) silences it, and the other side of a phone call is not heard; a sample that is not finite is already replaced by silence in the program.
- **Release Build Config (`.cargo/config.toml`):** Compiled with `-C target-cpu=x86-64-v3` (AVX2, FMA, BMI2) + Thin LTO. **CPU requirement:** Intel Haswell (4th gen Core, 2013) or newer, AMD Zen (Ryzen) or newer. Earlier releases (0.0.4 and before) were built with `target-cpu=native` and faulted at start (`0xC000001D`) on CPUs without the build PC's AVX-512.

---

## Quick Start (English)

### 1. Requirements
- **Windows 10 / 11 (x64)**
- **Direct3D 12 Raytracing Tier 1.1+ GPU** (12 GB VRAM recommended, e.g. NVIDIA RTX 3060) with up-to-date graphics drivers
- Your own legally obtained local title folder (not included in this repository)

### 2. First-Time Setup
1. Clone or download this repository into a short ASCII path (e.g. `D:\larp`).
2. Double-click **`Larp.cmd`** to open the GUI Launcher.
3. On the **Launch & Memory** tab:
   - Click **Browse…** and point **Target Folder (`game_dir`)** to your own local folder.
   - Check the **NVIDIA Profile Inspector Fix (0x001ABC0F)** card (NVIDIA GPUs). If it shows *Not Applied*, click **Apply NVIDIA Fix (Admin)** once (requires UAC confirmation).
     - *(Optional)* Click **Export .nip Profile** or import [`larp-nvidia-inspector.nip`](larp-nvidia-inspector.nip) in NVIDIA Profile Inspector for Unlimited Shader Cache & Prefer Maximum Performance.
4. Open **Libraries & System** → click **Run Library Setup Wizard (`configure.cmd`)** to download official **NVIDIA DLSS** and **AMD FSR 3.1** runtime DLLs into `bin\dlss` and `bin\fsr` directly from their upstream GitHub releases.
   - *(RTX 40/50 GPUs can also download NVIDIA Streamline for DLSS Frame Generation.)*
5. Select a preset at the top (for RTX 3060 12 GB: **★ RTX 3060 · 60 FPS (DLSS K + FG 2x)**) and click **▶ PLAY**.

### 3. Recommended Profile for RTX 3060 12 GB (Stable 60 FPS, No Shadow Flicker)
| Setting | Value | Purpose |
|---|---|---|
| Hardware Profile | `Xbox Series S` | Lighter assets & lower VRAM usage |
| Output Resolution (`options.ini`) | `1664x936` | ~25% lower GPU & FSR FG overhead vs 1080p |
| Frame Rate Cap | `30` | Stable 33.3 ms base → **60.0 FPS** with FG 2x |
| Upscaler / Mode | `dlss` / `balanced` | Tensor Core upscaling |
| DLSS Preset (`LARP_DLSS_PRESET`) | `e` | Fast CNN model on RTX 3060 (2–3× faster than Transformer `k` on Ampere) |
| Frame Generation / Generator | `2x` / `fsr` | AMD FSR 3.1.6 FG works on RTX 20/30 alongside DLSS |
| NVIDIA Reflex | `off` | Allows CPU/GPU overlap (+30–40% base FPS on 3060) |
| `rt_dynamic_shadows` / `rt_lod_light_shadows` | `off` / `off` | Avoids per-frame dynamic BVH rebuilds & shadow flicker |
| `bvh_quality` / `rt_directional` / `rt_local` | `low` / `low` / `low` | Lightweight RT shadow settings |
| `global_illumination` / `reflection` / `volumetrics` | `low` / `low` / `low` | Keeps RTX 3060 under 33 ms base frame time |
| `shadow_soft_shadows` / `shadow_grass` / `ssro` | `low` / `low` / `1` | Cuts heavy screen-space & shadow GPU overhead |
| `lod_scale` / `small_cull_threshold` | `default` / `default` | Prevents shadow-caster LOD popping |
| `stream_budget` / `card_budget` / `kept_max_mb` | `6000` / `10200` / `2560` | Keeps VRAM within 12 GB without missing textures |
| `dsp_convolution` | `on` | Phone calls and reverb (off mutes the other side of a call) |
| `cpu_tweaks` | `on` | Processor work cut ported from [bandaid](https://github.com/dsvk/bandaid): libopus, libdeflate, BCPack on AVX2, no duplicate fixed-function state, QoS / no priority boosts, no background shader work |
| `frame_tweaks` | `on` | The frame's own work cut, from bandaid: heap buffer-view pass made ahead of the frame (`LARP_HEAP_AHEAD_PASS`) without re-looking at its own slots (`LARP_HEAP_LOOKS=lean`), fed-heap bytes copied with its lock let go (`LARP_FEED_COPY=unlocked`), copy-queue runs by sorting (`LARP_COPY_FAST`) |
| `inplace` | `on` | Fed-heap write-backs copied by the card from the game's memory where it lies, no CPU copy (`LARP_INPLACE`, from bandaid) |
| `ccd` | `off` | Game threads and the layer's frame threads on one CPU chiplet / L3 (`LARP_CORES=ccd`); try it on multi-CCD Ryzen |
| `ds_triggers` / `ds_lightbar` | `on` / `default` | DualSense adaptive triggers and lightbar from the game's own pad effects |

> **Tip:** If subtle contact shadows still shimmer on your GPU, set `directional_screen_space_shadow_quality = 0` in the **RT & Shadows** tab or switch `upscaler_mode = quality`.

---

## Быстрая настройка (Русский)

1. Скачайте или клонируйте репозиторий в папку с коротким путём на латинице (например, `D:\larp`).
2. Запустите **`Larp.cmd`** (в правом верхнем углу можно переключить интерфейс на **RU**).
3. На вкладке **Запуск и Память** укажите путь к вашей локальной папке с приложением (в репозиторий она **не** входит).
4. На видеокартах NVIDIA в карточке **Фикс NVIDIA Profile Inspector (0x001ABC0F)** нажмите **Применить фикс NVIDIA (Админ)** (один раз). При желании можно также импортировать [`larp-nvidia-inspector.nip`](larp-nvidia-inspector.nip) в NVIDIA Profile Inspector (включает Unlimited Shader Cache и Prefer Maximum Performance).
5. На вкладке **Библиотеки и Система** нажмите **Мастер загрузки библиотек (`configure.cmd`)**, чтобы скачать официальные **DLSS** и **FSR** в `bin\dlss` и `bin\fsr` напрямую с GitHub NVIDIA/AMD.
6. Выберите пресет вверху (для RTX 3060: **★ RTX 3060 · 60 FPS (DLSS K + FG 2x)** или **30 FPS Натив (Без FG)**) и нажмите **▶ ИГРАТЬ**.

### Горячие клавиши оверлея
- **`F9`** — панель производительности (FPS, время кадра, VRAM).
- **`F10`** — внутриигровое меню настроек `larp` (апскейлер, генерация кадров, качество теней/RT — часть применяется на лету).

---

## Building From Source

Requirements: Windows 10/11 x64, Rust toolchain (pinned in [`src/rust-toolchain.toml`](src/rust-toolchain.toml)), MSVC C++17 build tools, and Windows SDK (`dxc`).

```powershell
cargo build --manifest-path src\Cargo.toml --release -p larp
Copy-Item src\target\release\larp.exe bin\larp.exe -Force
```

Diagnostics build (debugging only — adds heavy CPU validation overhead):
```powershell
cargo build --manifest-path src\Cargo.toml --release -p larp --features diagnostics
Copy-Item src\target\release\larp.exe bin\larp-diag.exe -Force
```

---

## Repository Structure

```text
├── Larp.cmd                       # Bilingual WPF GUI launcher ("launcher for the launcher")
├── configure.cmd                  # CLI setup & official upscaler library downloader
├── series-s.cmd / series-x.cmd    # Direct CLI launch shortcuts
├── options.ini                    # Default launch, VRAM budget, DLSS preset & audio options
├── bindings.ini                   # Mouse & keyboard bindings
├── larp-nvidia-inspector.nip      # Optional NVIDIA Profile Inspector profile
├── bin/
│   ├── larp.exe                   # Prebuilt optimized release binary built from src/
│   ├── gui.ps1                    # WPF GUI launcher script
│   ├── launch.ps1 / options.ps1   # Launch & config helper scripts
│   ├── configure.ps1 / libraries.ps1
│   ├── D3D12/                     # Microsoft DirectX 12 Agility SDK redistributable
│   ├── shader-replace/            # Compiled DXIL helper shaders from upstream larp
│   └── SDL3.dll + VC++ runtimes   # Open-source / standard redistributable runtimes
└── src/                           # Complete corresponding GPL-3.0 source code
```

---

## Credits, Trademarks & Legal Disclaimer

### Upstream Credits
- **[VIctory](https://github.com/Marvisak/VIctory)** — original open-source compatibility layer (`larp`), licensed under **GPL-3.0-or-later**.
- **[XCL](https://github.com/ivall/xcl)** — reference implementations (GPL-2.0-only).
- **[Darner](https://git.gtahub.st/TrustNo1/Darner)** — input / mouse aiming hooks (GPL-3.0).
- **[bandaid](https://github.com/dsvk/bandaid)** — the CPU and frame work cut behind `cpu_tweaks`, `frame_tweaks` and `inplace` (GPL-3.0-or-later).

### Cheat Menu credits (F10 › Cheat Menu, test tools for the 1.0.2.1 build, offline story mode)
- **worldsmith by worldsmithh** and the worldsmith contributors — its trainer ([github.com/worldsmithh](https://github.com/worldsmithh)) (GPL-3.0-or-later): *Make This Vehicle Yours* and the game-thread hook it runs on are ported from its `garage.rs`, `gamethread.rs`, `game.rs` and `spawn.rs` (`crates/larp-hle/src/inventory.rs`).
- **[ViceHook](https://github.com/0x000NULL/vicehook)** (MIT, Ethan Aldrich; larp support in [ACDevkit/vicehook](https://github.com/ACDevkit/vicehook)) — how natives are bound, called on the script thread and how async creation tasks are held (`crates/larp-hle/src/trainer.rs`).
- **[Kerosene](https://github.com/ACDevkit/Kerosene)** (MIT, ACDevkit and contributors) — the wallet and BuckMe through the game's inventory code (after KillianG's mod SDK and letilav0/VISE, MIT), the weapon give, and the natives behind the player, vehicle and world tools. The weapon and vehicle lists in `trainer\` come from its `data\`.
- Native ids and arguments: the community NativeDB published by [modpapi](https://github.com/modpapi) (CC BY 4.0).

### Legal & Trademark Notice
- This project is an **independent, non-commercial, open-source community fork and configuration launcher** intended solely for interoperability, experimentation, and personal use with software you legally own.
- **No copyrighted third-party game files, assets, keys, or proprietary GPU upscaler DLLs are hosted or distributed in this repository.**
- All product names, logos, and trademarks (including Direct3D, DirectX, Windows, Xbox, NVIDIA, DLSS, Reflex, AMD, FSR, SDL) are the property of their respective owners. Their mention is purely descriptive and does not imply affiliation, sponsorship, or endorsement.
- Provided **"AS IS"** without warranty of any kind under the terms of the **GNU General Public License v3.0 or later**. See [LICENSE](LICENSE).
