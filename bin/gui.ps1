# Modern bilingual (EN / RU) WPF launcher for larp: manages all options.ini and
# data\<title>\settings.ini keys, GPU presets, full search across all 97 settings,
# and upscaler library status.
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName PresentationFramework
Add-Type -AssemblyName PresentationCore
Add-Type -AssemblyName WindowsBase
Add-Type -AssemblyName System.Windows.Forms

$bin   = $PSScriptRoot
$here  = Split-Path -Parent $bin
. (Join-Path $bin 'options.ps1')
. (Join-Path $bin 'libraries.ps1')

$ini   = Join-Path $here 'options.ini'
$opt   = Read-Options $ini
$state = Join-Path $here 'gui.json'
$saved = @{ console = 's'; intro = $false; diag = $false; lang = 'en' }
if (Test-Path -LiteralPath $state) {
    try {
        $j = Get-Content -LiteralPath $state -Raw -Encoding UTF8 | ConvertFrom-Json
        if ($null -ne $j.console) { $saved.console = "$($j.console)" }
        if ($null -ne $j.intro)   { $saved.intro   = [bool]$j.intro }
        if ($null -ne $j.diag)    { $saved.diag    = [bool]$j.diag }
        if ($null -ne $j.lang -and "$($j.lang)" -in @('en', 'ru')) { $saved.lang = "$($j.lang)" }
    } catch { }
}
if ($env:LARP_GUI_LANG -in @('en', 'ru')) { $saved.lang = $env:LARP_GUI_LANG }
$script:lang = $saved.lang

# ==============================================================================
# LOCALIZATION (EN default / RU)
# ==============================================================================
$I18N = @{
    en = @{
        win_title        = 'larp — Launcher & Settings'
        subtitle         = 'Xbox Series → Windows D3D12 Compatibility Layer'
        state_ready      = 'Ready'
        state_running    = 'Running'
        btn_log          = 'Log'
        btn_log_tip      = 'Open logs\play.log'
        btn_keys         = 'Keys'
        btn_keys_tip     = 'Open bindings.ini'
        btn_folder       = 'Folder'
        btn_folder_tip   = 'Open larp folder'
        presets_lbl      = 'Presets:'
        preset_3060      = '★ RTX 3060 · 60 FPS (DLSS K + FG 2x)'
        preset_1080      = 'RTX 3060 · 30 FPS Native (No FG)'
        preset_fg        = '⚡ 1080p · 60 FPS (DLSS Perf + FG 2x)'
        preset_qual      = '✦ Quality (Series X)'
        preset_reset     = '↺ Reset Graphics'
        tab_launch       = 'Launch & Memory'
        tab_picture      = 'Display & Upscaler'
        tab_rt           = 'RT & Shadows'
        tab_world        = 'World, Water & FX'
        tab_all          = 'All Settings (Search)'
        tab_tools        = 'Libraries & System'
        chk_mod_only     = 'Modified only (non-default)'
        search_tip       = 'Filter by key, title, or description...'
        btn_save         = 'Save'
        btn_play         = '▶  PLAY'

        card_game_t      = 'Game Folder & Console Profile'
        card_game_s      = 'Folder containing game_scarlett_master.exe and core launch options.'
        btn_browse       = 'Browse…'
        dlg_folder       = 'Select the folder containing game_scarlett_master.exe'
        lbl_console      = 'Console Profile'
        hint_console     = 'Series S uses lighter assets and rendering budgets (best for RTX 3060).'
        opt_console      = @('Xbox Series S (higher FPS, lower VRAM)', 'Xbox Series X (higher quality)')
        lbl_res          = 'Output Resolution'
        hint_res         = 'Applied at startup (LARP_RESOLUTION). 1664×936 saves ~25% GPU load.'
        opt_res          = @('Game default', '3840×2160 (4K)', '2560×1440 (QHD)', '1920×1080 (Full HD)', '1664×936 (Best for RTX 3060)', '1280×720 (HD)')
        lbl_rate         = 'Target Frame Rate'
        hint_rate        = 'Sets game tick interval & FPS cap (LARP_FRAME_RATE). 30 gives smooth pacing.'
        opt_rate         = @('30 FPS (locked console pacing)', '40 FPS (balanced)', '60 FPS (uncapped / FG)')
        lbl_lic          = 'Add-ons (DLC Licenses)'
        hint_lic         = 'DLC entitlements exposed to the game.'
        opt_lic          = @('All add-ons (all)', 'Ultimate Edition only', 'Vice City Pack only', 'None (none)')

        card_mem_t       = 'VRAM Budget & Texture Cache'
        card_mem_s       = 'Prevents VRAM spillover into system RAM and eliminates missing/black textures.'
        lbl_stream       = 'Game Stream Budget (stream_budget)'
        hint_stream      = 'MB the game keeps resident for streamed textures & geometry.'
        lbl_card         = 'VRAM Ceiling (card_budget)'
        hint_card        = 'Layer trims cache below this MB limit before Windows spills VRAM to RAM.'
        lbl_kept         = 'Mip Cache Limit (LARP_KEPT_MAX_MB)'
        hint_kept        = 'Caps kept texture cache; 2560 MB is ideal for 12 GB cards (RTX 3060).'
        lbl_keepdrawn    = 'Pipeline Pre-creation (LARP_KEEP_DRAWN)'
        hint_keepdrawn   = 'Pre-builds shaders at startup to avoid mid-game stutters.'
        opt_keepdrawn    = @('All previously drawn (default)', 'Mesh pipelines only (mesh)', 'Disabled (0 — saves RAM/VRAM)')

        card_flags_t     = 'Additional Launch Options'
        chk_mnk          = 'Mouse & Keyboard support (use bindings.ini)'
        chk_dsp          = 'Disable DSP reverb convolution (LARP_DSP_CONVOLUTION=0 — fixes missing audio)'
        chk_perf         = 'Show F9 performance overlay on startup'
        chk_intro        = 'Play intro video (-Intro)'
        chk_diag         = 'Diagnostics build (larp-diag.exe — MUCH lower FPS, debugging only!)'

        card_up_t        = 'Upscaler, Frame Generation & NVIDIA Reflex'
        card_up_s        = 'For RTX 3060 stable 60 FPS: DLSS Balanced/Perf + Preset K (Transformer) + FSR FG 2x + Reflex OFF.'
        lbl_dlss_preset  = 'NVIDIA DLSS Preset (LARP_DLSS_PRESET)'
        hint_dlss_preset = 'Preset K/M (DLSS 4 Transformer) eliminates shadow & foliage flicker; Preset E is legacy CNN.'
        card_img_t       = 'Display, Textures & Post-Processing'
        card_rt_t        = 'Ray Tracing & BVH'
        card_rt_s        = 'rt_dynamic_shadows = off + Series S RT low boosts base FPS to 30+ and reduces shadow flicker.'
        card_sh_t        = 'Shadows, Lighting & Reflections'
        card_water_t     = 'Water & Reflections'
        card_vol_t       = 'Volumetrics, Materials & Simulation'
        card_lod_t       = 'LOD Distance, Foliage, Vehicles, NPCs & Streaming'
        card_all_t       = 'Complete Settings List ({0} options)'
        card_all_s       = 'Any change here syncs immediately with the other tabs.'
        card_missing_t   = 'Game settings.ini not created yet'
        card_missing_s   = 'data\<title>\settings.ini is created automatically after the first game launch.'

        card_libs_t      = 'Upscaling & Frame Generation Libraries'
        card_libs_s      = 'DLSS, Streamline (DLSS FG) and AMD FSR are downloaded into bin\ via configure.cmd.'
        lib_installed    = 'Installed'
        lib_missing      = 'Missing {0} file(s)'
        lib_meta         = 'Folder: bin\{0}  |  Source: {1}'
        btn_configure    = 'Run Library Setup Wizard (configure.cmd)'
        card_tools_t     = 'Tools & Configuration Files'
        t_open_opt       = 'Open options.ini'
        t_open_set       = 'Open settings.ini'
        t_open_bind      = 'Open bindings.ini'
        t_open_log       = 'Open logs\play.log'
        t_nvprofile      = 'Apply NVIDIA Inspector Fix (Admin)'
        t_export_nip     = 'Export .nip for Profile Inspector'
        t_refresh_libs   = 'Refresh Library Status'
        card_nv_t        = 'NVIDIA Profile Inspector Fix (0x001ABC0F)'
        card_nv_s        = 'Sets driver shader heap bit (0x001ABC0F = 0x40000000) for larp.exe to prevent NVIDIA crashes & shader corruption. Also exports a .nip profile with Unlimited Shader Cache & Max Performance.'
        nv_ok            = 'Active (0x001ABC0F = 0x40000000)'
        nv_need_admin    = 'Not Applied (Admin required)'
        nv_no_gpu        = 'No NVIDIA Driver / N/A'
        nv_err           = 'Check Failed'
        nv_btn_apply     = 'Apply NVIDIA Fix (Admin)'
        nv_btn_nip       = 'Export .nip Profile'
        nv_btn_check     = 'Re-check'
        nv_status_ok     = 'NVIDIA Profile Inspector fix is active (0x001ABC0F = 0x40000000).'
        nv_status_done   = 'NVIDIA Profile Inspector fix applied! Restart the game for the driver to use it.'
        nv_status_fail   = 'Could not apply NVIDIA fix (UAC cancelled or failed). You can import larp-nvidia-inspector.nip manually.'
        nv_status_nip    = 'Exported NVIDIA Profile Inspector profile to: {0}'
        nv_play_prompt   = "NVIDIA Profile Inspector shader heap fix (0x001ABC0F = 0x40000000) is not applied yet.`nWithout it, the game can crash or show shader glitches on NVIDIA GPUs.`n`nApply it now (requires Administrator prompt)?"
        info_cache       = 'Shader & DirectStorage cache: {0}'
        info_missing_exe = 'larp.exe not found'
        info_missing_dbg = 'larp-diag.exe not present'

        status_fmt       = 'Modified graphics options: {0} of {1}  •  Mip cache: {2} MB  •  VRAM cap: {3} MB'
        status_saved     = 'Settings saved ({0}).'
        status_launched  = 'Game launched…'
        status_nolog     = 'Log file has not been created yet.'
        status_nobind    = 'bindings.ini not found.'
        status_libs_ref  = 'Library status refreshed.'
        status_p3060     = 'Applied "RTX 3060 · 60 FPS (DLSS K + FG 2x)" — 936p, 30 base × 2 FG, Reflex Off, RT Dynamic Off.'
        status_p1080     = 'Applied "RTX 3060 · 30 FPS Native (No FG)" — 936p, DLSS Balanced K, FG Off, Reflex Off.'
        status_pfg       = 'Applied "1080p · 60 FPS (DLSS Perf + FG 2x)" — 1080p, 30 base × 2 FG, Reflex Off, RT Dynamic Off.'
        status_pqual     = 'Applied "Quality (Series X)" preset.'
        status_preset    = 'All graphics settings reset to default (click Save or PLAY).'
        err_no_exe       = "game_scarlett_master.exe not found in:`n{0}"
        err_running      = 'The game is already running.'
        err_save         = "Failed to save settings:`n{0}"
        err_bad_val      = 'Invalid value for {0}: {1}'
    }
    ru = @{
        win_title        = 'larp — Лаунчер и настройки'
        subtitle         = 'Слой совместимости Xbox Series → Windows D3D12'
        state_ready      = 'Готов'
        state_running    = 'Запущена'
        btn_log          = 'Лог'
        btn_log_tip      = 'Открыть logs\play.log'
        btn_keys         = 'Клавиши'
        btn_keys_tip     = 'Открыть bindings.ini'
        btn_folder       = 'Папка'
        btn_folder_tip   = 'Открыть папку larp'
        presets_lbl      = 'Пресеты:'
        preset_3060      = '★ RTX 3060 · 60 FPS (DLSS K + FG 2x)'
        preset_1080      = 'RTX 3060 · 30 FPS Натив (Без FG)'
        preset_fg        = '⚡ 1080p · 60 FPS (DLSS Perf + FG 2x)'
        preset_qual      = '✦ Качество (Series X)'
        preset_reset     = '↺ Сброс графики'
        tab_launch       = 'Запуск и Память'
        tab_picture      = 'Экран и Апскейлер'
        tab_rt           = 'RT и Тени'
        tab_world        = 'Мир, Вода и Эффекты'
        tab_all          = 'Все параметры (поиск)'
        tab_tools        = 'Библиотеки и Система'
        chk_mod_only     = 'Только изменённые (не default)'
        search_tip       = 'Поиск по ключу, названию или описанию...'
        btn_save         = 'Сохранить'
        btn_play         = '▶  ИГРАТЬ'

        card_game_t      = 'Папка игры и профиль консоли'
        card_game_s      = 'Путь к папке с game_scarlett_master.exe и основные параметры запуска.'
        btn_browse       = 'Выбрать…'
        dlg_folder       = 'Выберите папку с game_scarlett_master.exe'
        lbl_console      = 'Профиль консоли'
        hint_console     = 'Series S использует более лёгкие ассеты и настройки (лучше для RTX 3060).'
        opt_console      = @('Xbox Series S (выше FPS, меньше VRAM)', 'Xbox Series X (выше качество)')
        lbl_res          = 'Выходное разрешение'
        hint_res         = 'Задаётся при запуске (LARP_RESOLUTION). 1664×936 снимает ~25% нагрузки с GPU.'
        opt_res          = @('Как в настройках игры', '3840×2160 (4K)', '2560×1440 (QHD)', '1920×1080 (Full HD)', '1664×936 (Оптимум для RTX 3060)', '1280×720 (HD)')
        lbl_rate         = 'Целевой лимит FPS'
        hint_rate        = 'Управляет шагом игрового времени (LARP_FRAME_RATE). 30 даёт ровный фреймпейсинг.'
        opt_rate         = @('30 FPS (ровный консольный лок)', '40 FPS (баланс)', '60 FPS (максимум / FG)')
        lbl_lic          = 'Дополнения (DLC)'
        hint_lic         = 'Какие дополнения видны игре как купленные.'
        opt_lic          = @('Все дополнения (all)', 'Только Ultimate Edition', 'Только Vice City Pack', 'Без дополнений (none)')

        card_mem_t       = 'Видеопамять (VRAM) и кэш текстур'
        card_mem_s       = 'Защита от перелива VRAM в ОЗУ и пропадания/почернения текстур.'
        lbl_stream       = 'Бюджет подгрузки игры (stream_budget)'
        hint_stream      = 'Сколько МБ игра держит под стриминг текстур и геометрии.'
        lbl_card         = 'Потолок VRAM для слоя (card_budget)'
        hint_card        = 'Слой сбрасывает кэш заранее, не допуская перелива в системную ОЗУ.'
        lbl_kept         = 'Лимит кэша mip-текстур (LARP_KEPT_MAX_MB)'
        hint_kept        = 'Ограничивает кэш текстур; 2560 МБ оптимально для 12 ГБ карт (RTX 3060).'
        lbl_keepdrawn    = 'Предзагрузка пайплайнов (LARP_KEEP_DRAWN)'
        hint_keepdrawn   = 'Компилирует шейдеры при старте, убирая фризы во время игры.'
        opt_keepdrawn    = @('Все использованные (default)', 'Только Mesh-пайплайны (mesh)', 'Выкл (0 — экономит RAM/VRAM)')

        card_flags_t     = 'Дополнительные опции запуска'
        chk_mnk          = 'Клавиатура и мышь (использовать bindings.ini)'
        chk_dsp          = 'Отключить DSP-реверберацию (LARP_DSP_CONVOLUTION=0 — фикс пропадания звука)'
        chk_perf         = 'Показывать панель производительности (F9) сразу при запуске'
        chk_intro        = 'Показывать вступительный ролик (-Intro)'
        chk_diag         = 'Диагностическая сборка (larp-diag.exe — СИЛЬНО снижает FPS, только для отладки!)'

        card_up_t        = 'Апскейлер, Frame Generation и NVIDIA Reflex'
        card_up_s        = 'Для RTX 3060 стабильные 60 FPS: DLSS Balanced/Perf + Preset K (Transformer) + FSR FG 2x + Reflex ВЫКЛ.'
        lbl_dlss_preset  = 'Пресет NVIDIA DLSS (LARP_DLSS_PRESET)'
        hint_dlss_preset = 'Preset K/M (DLSS 4 Transformer) убирает мигание теней и листвы; Preset E — старый CNN.'
        card_img_t       = 'Изображение, текстуры и постобработка'
        card_rt_t        = 'Трассировка лучей (Ray Tracing / BVH)'
        card_rt_s        = 'rt_dynamic_shadows = off + RT low (Series S) поднимает базовый FPS до 30+ и стабилизирует тени.'
        card_sh_t        = 'Тени, освещение и отражения'
        card_water_t     = 'Вода и отражения на воде'
        card_vol_t       = 'Объёмные эффекты, материалы и симуляция'
        card_lod_t       = 'Дальность (LOD), трава, деревья, NPC и транспорт'
        card_all_t       = 'Полный список параметров ({0} шт.)'
        card_all_s       = 'Любое изменение здесь мгновенно синхронизируется с остальными вкладками.'
        card_missing_t   = 'Настройки игры ещё не созданы'
        card_missing_s   = 'Файл data\<ID игры>\settings.ini появится автоматически после первого запуска игры.'

        card_libs_t      = 'Библиотеки апскейлинга и генерации кадров'
        card_libs_s      = 'DLSS, Streamline (DLSS FG) и AMD FSR загружаются в bin\ через configure.cmd.'
        lib_installed    = 'Установлено'
        lib_missing      = 'Не хватает {0} ф.'
        lib_meta         = 'Папка: bin\{0}  |  Источник: {1}'
        btn_configure    = 'Запустить мастер загрузки библиотек (configure.cmd)'
        card_tools_t     = 'Инструменты и файлы конфигурации'
        t_open_opt       = 'Открыть options.ini'
        t_open_set       = 'Открыть settings.ini'
        t_open_bind      = 'Открыть bindings.ini'
        t_open_log       = 'Открыть logs\play.log'
        t_nvprofile      = 'Применить фикс NVIDIA Inspector (Админ)'
        t_export_nip     = 'Экспорт .nip для Profile Inspector'
        t_refresh_libs   = 'Обновить статус библиотек'
        card_nv_t        = 'Фикс NVIDIA Profile Inspector (0x001ABC0F)'
        card_nv_s        = 'Записывает бит кучи шейдеров драйвера (0x001ABC0F = 0x40000000) для larp.exe — защищает от вылетов и артефактов на картах NVIDIA. Также можно выгрузить .nip профиль (Shader Cache Unlimited + Max Perf).'
        nv_ok            = 'Активен (0x001ABC0F = 0x40000000)'
        nv_need_admin    = 'Не применён (нужны права Админа)'
        nv_no_gpu        = 'Нет драйвера NVIDIA / не требуется'
        nv_err           = 'Ошибка проверки'
        nv_btn_apply     = 'Применить фикс NVIDIA (Админ)'
        nv_btn_nip       = 'Экспорт .nip профиля'
        nv_btn_check     = 'Проверить'
        nv_status_ok     = 'Фикс NVIDIA Profile Inspector уже активен (0x001ABC0F = 0x40000000).'
        nv_status_done   = 'Фикс NVIDIA Profile Inspector применён! При следующем запуске драйвер использует его.'
        nv_status_fail   = 'Не удалось применить фикс NVIDIA (отменено UAC или ошибка). Можно импортировать larp-nvidia-inspector.nip вручную.'
        nv_status_nip    = 'Профиль NVIDIA Profile Inspector сохранён: {0}'
        nv_play_prompt   = "Фикс NVIDIA Profile Inspector (0x001ABC0F = 0x40000000) ещё не применён.`nБез него возможны вылеты и баги шейдеров на видеокартах NVIDIA.`n`nПрименить сейчас (потребуется подтверждение администратора)?"
        info_cache       = 'Кэш шейдеров и DirectStorage: {0}'
        info_missing_exe = 'larp.exe не найден'
        info_missing_dbg = 'larp-diag.exe отсутствует'

        status_fmt       = 'Изменено параметров графики: {0} из {1}  •  Кэш mip: {2} МБ  •  Потолок VRAM: {3} МБ'
        status_saved     = 'Настройки сохранены ({0}).'
        status_launched  = 'Игра запущена…'
        status_nolog     = 'Лог ещё не создан.'
        status_nobind    = 'Файл bindings.ini не найден.'
        status_libs_ref  = 'Статус библиотек обновлён.'
        status_p3060     = 'Применён «RTX 3060 · 60 FPS (DLSS K + FG 2x)» — 936p, 30 база × 2 FG, Reflex Выкл, RT Dynamic Выкл.'
        status_p1080     = 'Применён «RTX 3060 · 30 FPS Натив (Без FG)» — 936p, DLSS Balanced K, FG Выкл, Reflex Выкл.'
        status_pfg       = 'Применён «1080p · 60 FPS (DLSS Perf + FG 2x)» — 1080p, 30 база × 2 FG, Reflex Выкл, RT Dynamic Выкл.'
        status_pqual     = 'Применён пресет «Качество (Series X)».'
        status_preset    = 'Все настройки графики сброшены на default (нажмите Сохранить или ИГРАТЬ).'
        err_no_exe       = "В указанной папке не найден game_scarlett_master.exe:`n{0}"
        err_running      = 'Игра уже запущена.'
        err_save         = "Ошибка сохранения:`n{0}"
        err_bad_val      = 'Некорректное значение {0}: {1}'
    }
}

function T([string]$Key) { return $I18N[$script:lang][$Key] }

function Get-SettingsPath {
    $d = Join-Path $here 'data'
    if (-not (Test-Path -LiteralPath $d)) { return $null }
    Get-ChildItem -LiteralPath $d -Directory |
        ForEach-Object { Join-Path $_.FullName 'settings.ini' } |
        Where-Object { Test-Path -LiteralPath $_ } |
        Select-Object -First 1
}

function Parse-SettingsIni([string]$Path) {
    $items = New-Object System.Collections.Generic.List[object]
    if (-not $Path -or -not (Test-Path -LiteralPath $Path)) { return $items }
    $section = 'picture'
    $commentBuf = New-Object System.Collections.Generic.List[string]
    foreach ($raw in Get-Content -LiteralPath $Path -Encoding UTF8) {
        $line = $raw.Trim()
        if (-not $line) { $commentBuf.Clear(); continue }
        if ($line -match '^\[([^\]]+)\]$') { $section = $Matches[1].Trim(); $commentBuf.Clear(); continue }
        if ($line.StartsWith(';')) { $commentBuf.Add($line.Substring(1).Trim()); continue }
        if ($line -match '^([a-zA-Z0-9_]+)\s*=\s*(.*?)\s*$') {
            $key = $Matches[1]; $val = $Matches[2]
            $title = $key; $desc = ''; $values = @('default')
            foreach ($c in $commentBuf) {
                if ($c -match '^Values:\s*([^\.]+)\.') {
                    $vstr = $Matches[1].Trim()
                    $parsed = New-Object System.Collections.Generic.List[string]
                    foreach ($part in ($vstr -split ',')) {
                        $p = $part.Trim()
                        if ($p -match '^(-?\d+)\s+to\s+(-?\d+)$') {
                            $a = [int]$Matches[1]; $b = [int]$Matches[2]
                            for ($n = $a; $n -le $b; $n++) { $parsed.Add("$n") }
                        } elseif ($p) {
                            $parsed.Add($p)
                        }
                    }
                    if ($parsed.Count -gt 0) { $values = @($parsed) }
                    $rest = $c -replace '^Values:\s*[^\.]+\.\s*', ''
                    if ($rest) { $desc = ($desc + ' ' + $rest).Trim() }
                } elseif (-not $desc) {
                    if ($c -match '^([^:\.]+)\.\s*(.*)$') {
                        $title = $Matches[1].Trim(); $desc = $Matches[2].Trim()
                    } else { $desc = $c }
                } else {
                    $desc = ($desc + ' ' + $c).Trim()
                }
            }
            if ($val -and ($values -notcontains $val)) { $values = @($values + $val) }
            $items.Add([pscustomobject]@{ Key = $key; Value = $val; Title = $title; Desc = $desc; Values = $values; Section = $section })
            $commentBuf.Clear()
        }
    }
    return $items
}

function Save-SettingsMap([string]$Path, [hashtable]$Map) {
    if (-not $Path -or -not (Test-Path -LiteralPath $Path)) { return }
    $lines = @(Get-Content -LiteralPath $Path -Encoding UTF8)
    $written = @{}
    for ($i = 0; $i -lt $lines.Count; $i++) {
        if ($lines[$i] -match '^\s*([a-zA-Z0-9_]+)\s*=') {
            $k = $Matches[1]
            if ($Map.ContainsKey($k)) {
                $lines[$i] = "$k = $($Map[$k])"
                $written[$k] = $true
            }
        }
    }
    foreach ($k in $Map.Keys) {
        if (-not $written.ContainsKey($k)) { $lines += "$k = $($Map[$k])" }
    }
    [IO.File]::WriteAllLines($Path, [string[]]$lines, (New-Object Text.UTF8Encoding($false)))
}

$settingsPath  = Get-SettingsPath
$settingsItems = Parse-SettingsIni $settingsPath
$settingsByKey = @{}
foreach ($it in $settingsItems) { $settingsByKey[$it.Key] = $it }

$ruLabels = @{
    upscaler = 'Апскейлер (DLSS / FSR)'; upscaler_mode = 'Режим апскейлера'; upscaler_sharpening = 'Резкость апскейлера'
    frame_generation = 'Генерация кадров (Frame Gen)'; frame_generator = 'Генератор кадров (DLSS / FSR)'
    reflex = 'NVIDIA Reflex'; texture_detail = 'Детализация текстур (VRAM)'; scaling_mode = 'Масштаб рендера игры'
    taa = 'Временное сглаживание (TAA)'; motion_blur = 'Размытие в движении'; motion_blur_limit = 'Макс. длина размытия'
    motion_blur_scale = 'Сила размытия'; gamma = 'Гамма (15 = 2.4)'; sync_interval = 'VSync интервал'
    vrs_enabled = 'Variable Rate Shading (VRS)'; manual_mip_bias = 'Смещение чёткости текстур (Mip Bias)'
    bvh_quality = 'Качество BVH-структур RT'; rt_directional_shadows = 'RT-тени от солнца'
    rt_local_shadows = 'RT-тени от локальных источников'; rt_lod_light_shadows = 'RT-тени дальних огней'
    rt_dynamic_shadows = 'RT-тени движущихся объектов'; directional_shadow_quality = 'Качество теней от солнца'
    local_shadow_quality = 'Качество локальных теней'; directional_screen_space_shadow_quality = 'Экранные тени солнца (SSSS)'
    shadow_soft_shadows = 'Мягкие тени'; shadow_grass_shadows = 'Тени травы'; shadow_long_shadows = 'Длинные тени'
    shadow_particle_shadows = 'Тени частиц'; shadow_alpha_shadow_quality = 'Тени полупрозрачных поверхностей'
    shadow_alpha_tinted_shadows = 'Цветные тени полупрозрачности'; world_height_shadow_quality = 'Тени карты высот мира'
    global_illumination_quality = 'Глобальное освещение (GI)'; lighting_quality = 'Качество освещения'
    reflection_quality = 'Качество отражений'; mirror_quality = 'Качество зеркал'; ssro_sample_count = 'Сэмплы SSRO'
    water_quality = 'Общее качество воды'; water_lighting_quality = 'Освещение воды'; water_simulation_quality = 'Симуляция воды'
    water_surface_wave_sim_quality = 'Симуляция волн'; water_tessellation_quality = 'Тесселяция воды'
    water_reflection_res_x = 'Ширина отражений воды'; water_reflection_res_y = 'Высота отражений воды'
    water_reflection_ssr = 'SSR-отражения на воде'; volumetrics_quality = 'Объёмный туман и лучи'
    volumetrics_lighting_quality = 'Освещение объёмных эффектов'; volumetrics_raymarch_resolution_unclamped = 'Полное разрешение объёмов'
    particle_quality = 'Качество частиц'; subsurface_scatter_quality = 'Подповерхностное рассеивание'
    tessellation = 'Тесселяция'; pom_quality = 'Parallax Occlusion Mapping (POM)'; decal_quality = 'Качество декалей'
    deepsurface_quality = 'Деформация поверхностей'; fur_display_quality = 'Качество меха'
    hair_simulation_quality = 'Симуляция волос'; hair_gpu_memory_budget = 'Бюджет VRAM на волосы'
    alpha_transmission = 'Прохождение света (листва/ткань)'; tree_quality = 'Качество деревьев'
    tree_tessellation_enabled = 'Тесселяция деревьев'; grass_lod = 'Дальность детализации травы'
    imposter_quality = 'Качество импостеров'; lod_scale = 'Дальность прорисовки объектов (LOD)'
    small_cull_threshold = 'Отсечение мелких объектов'; vehicle_lod_bias = 'Детализация транспорта (LOD)'
    vehicle_hd_count = 'Кол-во HD-транспорта'; vehicle_max_texture_quality = 'Макс. текстуры транспорта'
    ped_max_texture_quality = 'Макс. текстуры NPC'; ped_prop_max_texture_quality = 'Макс. текстуры аксессуаров NPC'
    weapon_max_texture_quality = 'Макс. текстуры оружия'; texture_streaming_quality = 'Качество стриминга текстур'
    max_tex_upgrades_per_frame = 'Апгрейдов текстур за кадр'; decoration_resolution_shift = 'Снижение разрешения декораций'
    timecycle_quality = 'Качество атмосферы'; lens_flares_screen_res_div_exponent = 'Разрешение бликов линз'
    damage_models_enabled = 'Модели повреждений'; map_msaa = 'Сглаживание карты (MSAA)'
    async_compute_enabled = 'Асинхронные вычисления (Async Compute)'; transfer_queues_enabled = 'Очереди передачи (Transfer Queues)'
}

$valLabels = @{
    en = @{
        'default' = 'Default (Game)'; 'off' = 'Off'; 'on' = 'On'; 'low' = 'Low'; 'medium' = 'Medium'; 'high' = 'High'; 'ultra' = 'Ultra'
        'dlss' = 'NVIDIA DLSS'; 'fsr' = 'AMD FSR'; 'quality' = 'Quality (67%)'; 'balanced' = 'Balanced (58%)'
        'performance' = 'Performance (50%)'; 'ultra performance' = 'Ultra Performance (33%)'; 'boost' = 'On + Boost'
        'full' = 'Full'; '1 level down' = '-1 Level (saves VRAM)'; '2 levels down' = '-2 Levels (min VRAM)'
    }
    ru = @{
        'default' = 'По умолчанию (из игры)'; 'off' = 'Выкл (off)'; 'on' = 'Вкл (on)'; 'low' = 'Низкое (low)'; 'medium' = 'Среднее (medium)'
        'high' = 'Высокое (high)'; 'ultra' = 'Ультра (ultra)'; 'dlss' = 'NVIDIA DLSS'; 'fsr' = 'AMD FSR'
        'quality' = 'Качество (67%)'; 'balanced' = 'Баланс (58%)'; 'performance' = 'Производительность (50%)'
        'ultra performance' = 'Ультра-произв. (33%)'; 'boost' = 'Вкл + Boost'; 'full' = 'Полная (full)'
        '1 level down' = '-1 уровень (меньше VRAM)'; '2 levels down' = '-2 уровня (минимум VRAM)'
    }
}

function Format-ValLabel([string]$v) {
    $m = $valLabels[$script:lang]
    if ($m.ContainsKey($v)) { return $m[$v] }
    return $v
}

[xml]$xaml = @'
<Window xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation"
        xmlns:x="http://schemas.microsoft.com/winfx/2006/xaml"
        Title="larp — Launcher"
        Width="960" Height="750" MinWidth="850" MinHeight="640"
        WindowStartupLocation="CenterScreen"
        Background="#11131A" Foreground="#E6E9F2"
        FontFamily="Segoe UI" FontSize="13">
    <Window.Resources>
        <SolidColorBrush x:Key="BgWindow" Color="#11131A"/>
        <SolidColorBrush x:Key="BgCard" Color="#191C26"/>
        <SolidColorBrush x:Key="BgInput" Color="#222634"/>
        <SolidColorBrush x:Key="BgInputHover" Color="#2A3042"/>
        <SolidColorBrush x:Key="BorderSubtle" Color="#2E3446"/>
        <SolidColorBrush x:Key="FgMain" Color="#E6E9F2"/>
        <SolidColorBrush x:Key="FgDim" Color="#9AA3B8"/>
        <SolidColorBrush x:Key="Accent" Color="#4F8BFF"/>
        <SolidColorBrush x:Key="AccentHover" Color="#669BFF"/>
        <SolidColorBrush x:Key="Success" Color="#2EC27E"/>
        <SolidColorBrush x:Key="Warn" Color="#F5A623"/>

        <Style TargetType="TextBlock">
            <Setter Property="Foreground" Value="{StaticResource FgMain}"/>
        </Style>

        <Style TargetType="Button">
            <Setter Property="Background" Value="{StaticResource BgInput}"/>
            <Setter Property="Foreground" Value="{StaticResource FgMain}"/>
            <Setter Property="BorderBrush" Value="{StaticResource BorderSubtle}"/>
            <Setter Property="BorderThickness" Value="1"/>
            <Setter Property="Padding" Value="12,6"/>
            <Setter Property="Cursor" Value="Hand"/>
            <Setter Property="Template">
                <Setter.Value>
                    <ControlTemplate TargetType="Button">
                        <Border x:Name="bd" Background="{TemplateBinding Background}"
                                BorderBrush="{TemplateBinding BorderBrush}"
                                BorderThickness="{TemplateBinding BorderThickness}"
                                CornerRadius="6" Padding="{TemplateBinding Padding}">
                            <ContentPresenter HorizontalAlignment="Center" VerticalAlignment="Center"/>
                        </Border>
                        <ControlTemplate.Triggers>
                            <Trigger Property="IsMouseOver" Value="True">
                                <Setter TargetName="bd" Property="Background" Value="{StaticResource BgInputHover}"/>
                            </Trigger>
                            <Trigger Property="IsPressed" Value="True">
                                <Setter TargetName="bd" Property="Opacity" Value="0.85"/>
                            </Trigger>
                        </ControlTemplate.Triggers>
                    </ControlTemplate>
                </Setter.Value>
            </Setter>
        </Style>

        <Style x:Key="PrimaryButton" TargetType="Button" BasedOn="{StaticResource {x:Type Button}}">
            <Setter Property="Background" Value="{StaticResource Accent}"/>
            <Setter Property="BorderBrush" Value="{StaticResource Accent}"/>
            <Setter Property="Foreground" Value="White"/>
            <Setter Property="FontWeight" Value="SemiBold"/>
            <Setter Property="Template">
                <Setter.Value>
                    <ControlTemplate TargetType="Button">
                        <Border x:Name="bd" Background="{TemplateBinding Background}"
                                BorderBrush="{TemplateBinding BorderBrush}"
                                BorderThickness="1" CornerRadius="7" Padding="{TemplateBinding Padding}">
                            <ContentPresenter HorizontalAlignment="Center" VerticalAlignment="Center"/>
                        </Border>
                        <ControlTemplate.Triggers>
                            <Trigger Property="IsMouseOver" Value="True">
                                <Setter TargetName="bd" Property="Background" Value="{StaticResource AccentHover}"/>
                            </Trigger>
                            <Trigger Property="IsPressed" Value="True">
                                <Setter TargetName="bd" Property="Opacity" Value="0.88"/>
                            </Trigger>
                        </ControlTemplate.Triggers>
                    </ControlTemplate>
                </Setter.Value>
            </Setter>
        </Style>

        <Style x:Key="PresetButton" TargetType="Button" BasedOn="{StaticResource {x:Type Button}}">
            <Setter Property="Padding" Value="10,5"/>
            <Setter Property="FontSize" Value="12"/>
            <Setter Property="Margin" Value="0,0,6,0"/>
        </Style>

        <Style TargetType="TextBox">
            <Setter Property="Background" Value="{StaticResource BgInput}"/>
            <Setter Property="Foreground" Value="{StaticResource FgMain}"/>
            <Setter Property="CaretBrush" Value="{StaticResource FgMain}"/>
            <Setter Property="BorderBrush" Value="{StaticResource BorderSubtle}"/>
            <Setter Property="BorderThickness" Value="1"/>
            <Setter Property="Padding" Value="8,5"/>
            <Setter Property="VerticalContentAlignment" Value="Center"/>
        </Style>

        <Style TargetType="CheckBox">
            <Setter Property="Foreground" Value="{StaticResource FgMain}"/>
            <Setter Property="VerticalContentAlignment" Value="Center"/>
            <Setter Property="Margin" Value="0,4,0,4"/>
            <Setter Property="Cursor" Value="Hand"/>
        </Style>

        <Style TargetType="ComboBox">
            <Setter Property="Foreground" Value="#11131A"/>
            <Setter Property="Background" Value="#DCE2F0"/>
            <Setter Property="BorderBrush" Value="{StaticResource BorderSubtle}"/>
            <Setter Property="Height" Value="30"/>
            <Setter Property="Padding" Value="8,3"/>
            <Setter Property="VerticalContentAlignment" Value="Center"/>
        </Style>

        <Style TargetType="TabControl">
            <Setter Property="Background" Value="Transparent"/>
            <Setter Property="BorderThickness" Value="0"/>
        </Style>

        <Style TargetType="TabItem">
            <Setter Property="Foreground" Value="{StaticResource FgDim}"/>
            <Setter Property="Background" Value="Transparent"/>
            <Setter Property="Padding" Value="13,8"/>
            <Setter Property="FontSize" Value="13"/>
            <Setter Property="FontWeight" Value="SemiBold"/>
            <Setter Property="Cursor" Value="Hand"/>
            <Setter Property="Template">
                <Setter.Value>
                    <ControlTemplate TargetType="TabItem">
                        <Border x:Name="bd" Background="{TemplateBinding Background}"
                                BorderBrush="Transparent" BorderThickness="0,0,0,2"
                                Padding="{TemplateBinding Padding}" Margin="0,0,4,0">
                            <ContentPresenter ContentSource="Header" HorizontalAlignment="Center" VerticalAlignment="Center"/>
                        </Border>
                        <ControlTemplate.Triggers>
                            <Trigger Property="IsSelected" Value="True">
                                <Setter Property="Foreground" Value="{StaticResource FgMain}"/>
                                <Setter TargetName="bd" Property="BorderBrush" Value="{StaticResource Accent}"/>
                                <Setter TargetName="bd" Property="Background" Value="#1B2030"/>
                            </Trigger>
                            <Trigger Property="IsMouseOver" Value="True">
                                <Setter Property="Foreground" Value="{StaticResource FgMain}"/>
                            </Trigger>
                        </ControlTemplate.Triggers>
                    </ControlTemplate>
                </Setter.Value>
            </Setter>
        </Style>
    </Window.Resources>

    <Grid Margin="16">
        <Grid.RowDefinitions>
            <RowDefinition Height="Auto"/>
            <RowDefinition Height="Auto"/>
            <RowDefinition Height="*"/>
            <RowDefinition Height="Auto"/>
        </Grid.RowDefinitions>

        <!-- Header -->
        <Grid Grid.Row="0" Margin="0,0,0,12">
            <Grid.ColumnDefinitions>
                <ColumnDefinition Width="*"/>
                <ColumnDefinition Width="Auto"/>
            </Grid.ColumnDefinitions>
            <StackPanel Grid.Column="0">
                <StackPanel Orientation="Horizontal" VerticalAlignment="Center">
                    <TextBlock Text="larp" FontSize="22" FontWeight="Bold" Foreground="White"/>
                    <Border Background="#1E273B" CornerRadius="5" Padding="8,2" Margin="10,0,0,0" VerticalAlignment="Center">
                        <TextBlock x:Name="LblBuildBadge" Text="release" FontSize="11" Foreground="#7EB0FF"/>
                    </Border>
                    <Border x:Name="BadgeGameState" Background="#163026" CornerRadius="5" Padding="8,2" Margin="8,0,0,0" VerticalAlignment="Center">
                        <TextBlock x:Name="LblGameState" Text="Ready" FontSize="11" Foreground="#2EC27E"/>
                    </Border>
                </StackPanel>
                <TextBlock x:Name="LblSubtitle" Text="" FontSize="12" Foreground="{StaticResource FgDim}" Margin="0,2,0,0"/>
            </StackPanel>
            <StackPanel Grid.Column="1" Orientation="Horizontal" VerticalAlignment="Center">
                <ComboBox x:Name="CmbLang" Width="104" Height="30" Margin="0,0,8,0" ToolTip="Language / Язык"/>
                <Button x:Name="BtnOpenLog" Content="Log" Margin="0,0,6,0"/>
                <Button x:Name="BtnOpenBindings" Content="Keys" Margin="0,0,6,0"/>
                <Button x:Name="BtnOpenDir" Content="Folder"/>
            </StackPanel>
        </Grid>

        <!-- Presets Bar -->
        <Border Grid.Row="1" Background="{StaticResource BgCard}" BorderBrush="{StaticResource BorderSubtle}" BorderThickness="1" CornerRadius="8" Padding="10,8" Margin="0,0,0,12">
            <DockPanel LastChildFill="False">
                <TextBlock x:Name="LblPresets" Text="Presets:" Foreground="{StaticResource FgDim}" VerticalAlignment="Center" Margin="2,0,10,0" FontWeight="SemiBold"/>
                <Button x:Name="BtnPreset3060" Content="RTX 3060" Style="{StaticResource PresetButton}" BorderBrush="#4F8BFF"/>
                <Button x:Name="BtnPreset1080" Content="1080p" Style="{StaticResource PresetButton}"/>
                <Button x:Name="BtnPresetFg" Content="60 FG" Style="{StaticResource PresetButton}"/>
                <Button x:Name="BtnPresetQual" Content="Quality" Style="{StaticResource PresetButton}"/>
                <Button x:Name="BtnPresetReset" Content="Reset" Style="{StaticResource PresetButton}" DockPanel.Dock="Right" Margin="0"/>
            </DockPanel>
        </Border>

        <!-- Tabs -->
        <TabControl Grid.Row="2" x:Name="MainTabs">
            <TabItem x:Name="TabLaunch" Header="Launch">
                <ScrollViewer VerticalScrollBarVisibility="Auto" Padding="0,10,6,6">
                    <StackPanel x:Name="PanelLaunch"/>
                </ScrollViewer>
            </TabItem>
            <TabItem x:Name="TabPicture" Header="Display">
                <ScrollViewer VerticalScrollBarVisibility="Auto" Padding="0,10,6,6">
                    <StackPanel x:Name="PanelPicture"/>
                </ScrollViewer>
            </TabItem>
            <TabItem x:Name="TabRt" Header="RT">
                <ScrollViewer VerticalScrollBarVisibility="Auto" Padding="0,10,6,6">
                    <StackPanel x:Name="PanelRtShadows"/>
                </ScrollViewer>
            </TabItem>
            <TabItem x:Name="TabWorld" Header="World">
                <ScrollViewer VerticalScrollBarVisibility="Auto" Padding="0,10,6,6">
                    <StackPanel x:Name="PanelWorld"/>
                </ScrollViewer>
            </TabItem>
            <TabItem x:Name="TabAll" Header="All">
                <Grid Margin="0,10,0,0">
                    <Grid.RowDefinitions>
                        <RowDefinition Height="Auto"/>
                        <RowDefinition Height="*"/>
                    </Grid.RowDefinitions>
                    <DockPanel Grid.Row="0" Margin="0,0,0,10">
                        <CheckBox x:Name="ChkModifiedOnly" Content="Modified only" DockPanel.Dock="Right" Margin="12,0,0,0" VerticalAlignment="Center"/>
                        <TextBox x:Name="TxtSearch"/>
                    </DockPanel>
                    <ScrollViewer Grid.Row="1" VerticalScrollBarVisibility="Auto" Padding="0,0,6,6">
                        <StackPanel x:Name="PanelAllSettings"/>
                    </ScrollViewer>
                </Grid>
            </TabItem>
            <TabItem x:Name="TabTools" Header="Libraries">
                <ScrollViewer VerticalScrollBarVisibility="Auto" Padding="0,10,6,6">
                    <StackPanel x:Name="PanelTools"/>
                </ScrollViewer>
            </TabItem>
        </TabControl>

        <!-- Footer -->
        <Border Grid.Row="3" Background="{StaticResource BgCard}" BorderBrush="{StaticResource BorderSubtle}" BorderThickness="1" CornerRadius="8" Padding="12,10" Margin="0,12,0,0">
            <Grid>
                <Grid.ColumnDefinitions>
                    <ColumnDefinition Width="*"/>
                    <ColumnDefinition Width="Auto"/>
                    <ColumnDefinition Width="Auto"/>
                </Grid.ColumnDefinitions>
                <TextBlock x:Name="LblStatus" Grid.Column="0" VerticalAlignment="Center" Foreground="{StaticResource FgDim}" TextTrimming="CharacterEllipsis"/>
                <Button x:Name="BtnSave" Grid.Column="1" Content="Save" Width="125" Height="40" Margin="10,0,8,0"/>
                <Button x:Name="BtnPlay" Grid.Column="2" Content="▶  PLAY" Width="190" Height="40" FontSize="15" Style="{StaticResource PrimaryButton}"/>
            </Grid>
        </Border>
    </Grid>
</Window>
'@

$reader = New-Object System.Xml.XmlNodeReader $xaml
$win = [Windows.Markup.XamlReader]::Load($reader)
function Find-El([string]$Name) { $win.FindName($Name) }

# Apply localized static chrome
$win.Title                         = T 'win_title'
(Find-El 'LblSubtitle').Text       = T 'subtitle'
(Find-El 'LblGameState').Text      = T 'state_ready'
(Find-El 'BtnOpenLog').Content     = T 'btn_log'
(Find-El 'BtnOpenLog').ToolTip     = T 'btn_log_tip'
(Find-El 'BtnOpenBindings').Content = T 'btn_keys'
(Find-El 'BtnOpenBindings').ToolTip = T 'btn_keys_tip'
(Find-El 'BtnOpenDir').Content     = T 'btn_folder'
(Find-El 'BtnOpenDir').ToolTip     = T 'btn_folder_tip'
(Find-El 'LblPresets').Text        = T 'presets_lbl'
(Find-El 'BtnPreset3060').Content  = T 'preset_3060'
(Find-El 'BtnPreset1080').Content  = T 'preset_1080'
(Find-El 'BtnPresetFg').Content    = T 'preset_fg'
(Find-El 'BtnPresetQual').Content  = T 'preset_qual'
(Find-El 'BtnPresetReset').Content = T 'preset_reset'
(Find-El 'TabLaunch').Header       = T 'tab_launch'
(Find-El 'TabPicture').Header      = T 'tab_picture'
(Find-El 'TabRt').Header           = T 'tab_rt'
(Find-El 'TabWorld').Header        = T 'tab_world'
(Find-El 'TabAll').Header          = T 'tab_all'
(Find-El 'TabTools').Header        = T 'tab_tools'
(Find-El 'ChkModifiedOnly').Content = T 'chk_mod_only'
(Find-El 'TxtSearch').ToolTip      = T 'search_tip'
(Find-El 'BtnSave').Content        = T 'btn_save'
(Find-El 'BtnPlay').Content        = T 'btn_play'

$lblBuildBadge  = Find-El 'LblBuildBadge'
$lblGameState   = Find-El 'LblGameState'
$lblStatus      = Find-El 'LblStatus'
$panelLaunch    = Find-El 'PanelLaunch'
$panelPicture   = Find-El 'PanelPicture'
$panelRtShadows = Find-El 'PanelRtShadows'
$panelWorld     = Find-El 'PanelWorld'
$panelAll       = Find-El 'PanelAllSettings'
$panelTools     = Find-El 'PanelTools'
$txtSearch      = Find-El 'TxtSearch'
$chkModOnly     = Find-El 'ChkModifiedOnly'
$btnSave        = Find-El 'BtnSave'
$btnPlay        = Find-El 'BtnPlay'
$cmbLang        = Find-El 'CmbLang'

# Language switcher (EN / RU)
[void]$cmbLang.Items.Add('English')
[void]$cmbLang.Items.Add('Русский')
$cmbLang.SelectedIndex = if ($script:lang -eq 'ru') { 1 } else { 0 }
$script:langInit = $true
$cmbLang.Add_SelectionChanged({
    if ($script:langInit) { return }
    $newLang = if ($cmbLang.SelectedIndex -eq 1) { 'ru' } else { 'en' }
    if ($newLang -eq $script:lang) { return }
    # Persist chosen language and relaunch cleanly in the selected language.
    try {
        @{
            console = (Get-ComboValue $cConsole)
            intro   = [bool]$chkIntro.IsChecked
            diag    = [bool]$chkDiag.IsChecked
            lang    = $newLang
        } | ConvertTo-Json | Set-Content -LiteralPath $state -Encoding UTF8
    } catch { }
    Start-Process powershell.exe -WindowStyle Hidden -ArgumentList @(
        '-STA', '-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', "`"$PSCommandPath`""
    ) -WorkingDirectory $here
    $win.Close()
})
$script:langInit = $false

$script:settingCombos = @{}
$script:settingValues = @{}
$script:allRows       = New-Object System.Collections.Generic.List[object]
$script:syncing       = $false

foreach ($it in $settingsItems) {
    $script:settingValues[$it.Key] = $it.Value
    $script:settingCombos[$it.Key] = New-Object System.Collections.Generic.List[object]
}

function Set-SettingValueUi([string]$Key, [string]$Val) {
    if (-not $settingsByKey.ContainsKey($Key)) { return }
    $script:settingValues[$Key] = $Val
    $script:syncing = $true
    try {
        foreach ($cb in $script:settingCombos[$Key]) {
            $vals = $cb.Tag.Values
            $idx = [array]::IndexOf($vals, $Val)
            if ($idx -lt 0) { $idx = 0 }
            if ($cb.SelectedIndex -ne $idx) { $cb.SelectedIndex = $idx }
        }
    } finally { $script:syncing = $false }
}

function New-Card([string]$Title, [string]$Subtitle) {
    $bd = New-Object System.Windows.Controls.Border
    $bd.Background = $win.FindResource('BgCard')
    $bd.BorderBrush = $win.FindResource('BorderSubtle')
    $bd.BorderThickness = New-Object System.Windows.Thickness(1)
    $bd.CornerRadius = New-Object System.Windows.CornerRadius(8)
    $bd.Padding = New-Object System.Windows.Thickness(14, 12, 14, 12)
    $bd.Margin = New-Object System.Windows.Thickness(0, 0, 0, 12)
    $sp = New-Object System.Windows.Controls.StackPanel
    $hdr = New-Object System.Windows.Controls.TextBlock
    $hdr.Text = $Title; $hdr.FontSize = 14; $hdr.FontWeight = 'SemiBold'; $hdr.Foreground = $win.FindResource('Accent')
    [void]$sp.Children.Add($hdr)
    if ($Subtitle) {
        $sub = New-Object System.Windows.Controls.TextBlock
        $sub.Text = $Subtitle; $sub.FontSize = 11.5; $sub.Foreground = $win.FindResource('FgDim'); $sub.TextWrapping = 'Wrap'
        $sub.Margin = New-Object System.Windows.Thickness(0, 2, 0, 8)
        [void]$sp.Children.Add($sub)
    } else {
        $hdr.Margin = New-Object System.Windows.Thickness(0, 0, 0, 8)
    }
    $bd.Child = $sp
    return [pscustomobject]@{ Border = $bd; Body = $sp }
}

function Add-RowCombo([System.Windows.Controls.Panel]$Parent, [string]$Label, [string]$Hint, [string[]]$Labels, [string[]]$Values, [string]$Current, [bool]$Editable = $false) {
    $g = New-Object System.Windows.Controls.Grid
    $g.Margin = New-Object System.Windows.Thickness(0, 0, 0, 8)
    $c1 = New-Object System.Windows.Controls.ColumnDefinition; $c1.Width = New-Object System.Windows.GridLength(1, 'Star')
    $c2 = New-Object System.Windows.Controls.ColumnDefinition; $c2.Width = New-Object System.Windows.GridLength(290)
    [void]$g.ColumnDefinitions.Add($c1); [void]$g.ColumnDefinitions.Add($c2)

    $left = New-Object System.Windows.Controls.StackPanel
    $left.VerticalAlignment = 'Center'; $left.Margin = New-Object System.Windows.Thickness(0, 0, 12, 0)
    $l1 = New-Object System.Windows.Controls.TextBlock; $l1.Text = $Label; $l1.TextWrapping = 'Wrap'
    [void]$left.Children.Add($l1)
    if ($Hint) {
        $l2 = New-Object System.Windows.Controls.TextBlock
        $l2.Text = $Hint; $l2.FontSize = 11; $l2.Foreground = $win.FindResource('FgDim'); $l2.TextWrapping = 'Wrap'
        [void]$left.Children.Add($l2)
    }
    [System.Windows.Controls.Grid]::SetColumn($left, 0); [void]$g.Children.Add($left)

    $cb = New-Object System.Windows.Controls.ComboBox
    $cb.IsEditable = $Editable
    foreach ($lbl in $Labels) { [void]$cb.Items.Add($lbl) }
    $at = [array]::IndexOf($Values, $Current)
    if ($at -lt 0) { $at = [array]::IndexOf($Values, $Current.ToLowerInvariant()) }
    if ($at -ge 0) { $cb.SelectedIndex = $at } elseif ($Editable) { $cb.Text = $Current } else { $cb.SelectedIndex = 0 }
    $cb.Tag = @{ Values = $Values; Labels = $Labels; Editable = $Editable }
    [System.Windows.Controls.Grid]::SetColumn($cb, 1); [void]$g.Children.Add($cb)
    [void]$Parent.Children.Add($g)
    return [pscustomobject]@{ Row = $g; Combo = $cb }
}

function Get-ComboValue($Cb) {
    $tag = $Cb.Tag
    if ($Cb.SelectedIndex -ge 0 -and $Cb.SelectedIndex -lt $tag.Values.Count) { return $tag.Values[$Cb.SelectedIndex] }
    if ($tag.Editable) {
        $t = $Cb.Text.Trim()
        if ($t -match '^(\d+)') { return $Matches[1] }
        if ($t) { return $t.ToLowerInvariant() }
    }
    return $tag.Values[0]
}

function Add-SettingRow([System.Windows.Controls.Panel]$Parent, [string]$Key, [bool]$RegisterForSearch = $false) {
    if (-not $settingsByKey.ContainsKey($Key)) { return $null }
    $it = $settingsByKey[$Key]
    $label = if ($script:lang -eq 'ru' -and $ruLabels.ContainsKey($Key)) { $ruLabels[$Key] } else { $it.Title }
    $hint = if ($it.Desc) { "[$Key] $($it.Desc)" } else { "[$Key]" }
    $disp = @($it.Values | ForEach-Object { Format-ValLabel $_ })
    $cur  = $script:settingValues[$Key]
    $res  = Add-RowCombo $Parent $label $hint $disp $it.Values $cur $false
    $cb   = $res.Combo
    $cb.Tag = @{ Values = $it.Values; Key = $Key }
    $script:settingCombos[$Key].Add($cb)
    $cb.Add_SelectionChanged({
        param($s, $e)
        if ($script:syncing) { return }
        if ($s.SelectedIndex -ge 0) {
            Set-SettingValueUi $s.Tag.Key $s.Tag.Values[$s.SelectedIndex]
            Update-StatusText
        }
    })
    if ($RegisterForSearch) {
        $ruL = if ($ruLabels.ContainsKey($Key)) { $ruLabels[$Key] } else { '' }
        $script:allRows.Add([pscustomobject]@{
            Key  = $Key
            Text = ("$Key $label $ruL $($it.Title) $($it.Desc)").ToLowerInvariant()
            Row  = $res.Row
        })
    }
    return $res
}

# ==============================================================================
# TAB 1: LAUNCH & MEMORY
# ==============================================================================
$cardGame = New-Card (T 'card_game_t') (T 'card_game_s')
[void]$panelLaunch.Children.Add($cardGame.Border)

$gDir = New-Object System.Windows.Controls.Grid
$gDir.Margin = New-Object System.Windows.Thickness(0, 0, 0, 10)
$dc1 = New-Object System.Windows.Controls.ColumnDefinition; $dc1.Width = New-Object System.Windows.GridLength(1, 'Star')
$dc2 = New-Object System.Windows.Controls.ColumnDefinition; $dc2.Width = New-Object System.Windows.GridLength(110)
[void]$gDir.ColumnDefinitions.Add($dc1); [void]$gDir.ColumnDefinitions.Add($dc2)

$txtGameDir = New-Object System.Windows.Controls.TextBox
$txtGameDir.Text = $opt['game_dir']; $txtGameDir.Margin = New-Object System.Windows.Thickness(0, 0, 8, 0)
[System.Windows.Controls.Grid]::SetColumn($txtGameDir, 0); [void]$gDir.Children.Add($txtGameDir)

$btnBrowse = New-Object System.Windows.Controls.Button
$btnBrowse.Content = T 'btn_browse'
$btnBrowse.Add_Click({
    $d = New-Object System.Windows.Forms.FolderBrowserDialog
    $d.Description = T 'dlg_folder'
    if ($txtGameDir.Text -and (Test-Path -LiteralPath $txtGameDir.Text)) { $d.SelectedPath = $txtGameDir.Text }
    if ($d.ShowDialog() -eq [System.Windows.Forms.DialogResult]::OK) { $txtGameDir.Text = $d.SelectedPath }
})
[System.Windows.Controls.Grid]::SetColumn($btnBrowse, 1); [void]$gDir.Children.Add($btnBrowse)
[void]$cardGame.Body.Children.Add($gDir)

$cConsole = (Add-RowCombo $cardGame.Body (T 'lbl_console') (T 'hint_console') (T 'opt_console') @('s', 'x') $saved.console).Combo
$cRes     = (Add-RowCombo $cardGame.Body (T 'lbl_res') (T 'hint_res') (T 'opt_res') @('default', '3840x2160', '2560x1440', '1920x1080', '1664x936', '1280x720') $opt['resolution']).Combo
$cRate    = (Add-RowCombo $cardGame.Body (T 'lbl_rate') (T 'hint_rate') (T 'opt_rate') @('30', '40', '60') $opt['frame_rate']).Combo
$cLic     = (Add-RowCombo $cardGame.Body (T 'lbl_lic') (T 'hint_lic') (T 'opt_lic') @('all', 'ultimate', 'vcp', 'none') $opt['licenses']).Combo

$cardMem = New-Card (T 'card_mem_t') (T 'card_mem_s')
[void]$panelLaunch.Children.Add($cardMem.Border)

$mbUnit = if ($script:lang -eq 'ru') { 'МБ' } else { 'MB' }
$sBudVals = @('default', '2500', '3000', '3500', '4000', '4500', '5000', '6000', '7000', '8000')
$sBudLbls = if ($script:lang -eq 'ru') {
    @('По умолчанию (3977 МБ Series S / 6236 X)', '2500 МБ (8 ГБ)', '3000 МБ', '3500 МБ', '4000 МБ', '4500 МБ', '5000 МБ', '6000 МБ (оптимум для 12 ГБ)', '7000 МБ', '8000 МБ (16+ ГБ)')
} else {
    @('Default (3977 MB Series S / 6236 X)', '2500 MB (8 GB GPU)', '3000 MB', '3500 MB', '4000 MB', '4500 MB', '5000 MB', '6000 MB (best for 12 GB GPU)', '7000 MB', '8000 MB (16+ GB GPU)')
}
if ($opt['stream_budget'] -notin $sBudVals) { $sBudVals += $opt['stream_budget']; $sBudLbls += "$($opt['stream_budget']) $mbUnit" }
$cStreamBudget = (Add-RowCombo $cardMem.Body (T 'lbl_stream') (T 'hint_stream') $sBudLbls $sBudVals $opt['stream_budget'] $true).Combo

$cBudVals = @('default', '7000', '8000', '8500', '9000', '9500', '10000', '10200', '11000', '14000')
$cBudLbls = if ($script:lang -eq 'ru') {
    @('Как разрешает Windows (default)', '7000 МБ (8 ГБ)', '8000 МБ', '8500 МБ', '9000 МБ', '9500 МБ', '10000 МБ', '10200 МБ (оптимум для 12 ГБ)', '11000 МБ', '14000 МБ (16+ ГБ)')
} else {
    @('Windows budget (default)', '7000 MB (8 GB GPU)', '8000 MB', '8500 MB', '9000 MB', '9500 MB', '10000 MB', '10200 MB (best for 12 GB GPU)', '11000 MB', '14000 MB (16+ GB GPU)')
}
if ($opt['card_budget'] -notin $cBudVals) { $cBudVals += $opt['card_budget']; $cBudLbls += "$($opt['card_budget']) $mbUnit" }
$cCardBudget = (Add-RowCombo $cardMem.Body (T 'lbl_card') (T 'hint_card') $cBudLbls $cBudVals $opt['card_budget'] $true).Combo

$kBudVals = @('default', '1024', '1536', '2048', '2560', '3072', '4096')
$kBudLbls = if ($script:lang -eq 'ru') {
    @('Без лимита (до потолка VRAM)', '1024 МБ (8 ГБ)', '1536 МБ', '2048 МБ', '2560 МБ (оптимум для 12 ГБ)', '3072 МБ', '4096 МБ (16+ ГБ)')
} else {
    @('Unbounded (up to card_budget)', '1024 MB (8 GB GPU)', '1536 MB', '2048 MB', '2560 MB (best for 12 GB GPU)', '3072 MB', '4096 MB (16+ GB GPU)')
}
if ($opt['kept_max_mb'] -notin $kBudVals) { $kBudVals += $opt['kept_max_mb']; $kBudLbls += "$($opt['kept_max_mb']) $mbUnit" }
$cKeptMax = (Add-RowCombo $cardMem.Body (T 'lbl_kept') (T 'hint_kept') $kBudLbls $kBudVals $opt['kept_max_mb'] $true).Combo

$cKeepDrawn = (Add-RowCombo $cardMem.Body (T 'lbl_keepdrawn') (T 'hint_keepdrawn') (T 'opt_keepdrawn') @('default', 'mesh', '0') $opt['keep_drawn']).Combo

$cardFlags = New-Card (T 'card_flags_t') ''
[void]$panelLaunch.Children.Add($cardFlags.Border)

$chkMnk = New-Object System.Windows.Controls.CheckBox
$chkMnk.Content = T 'chk_mnk'; $chkMnk.IsChecked = ($opt['mnk'] -ne 'off')
[void]$cardFlags.Body.Children.Add($chkMnk)

$chkDspOff = New-Object System.Windows.Controls.CheckBox
$chkDspOff.Content = T 'chk_dsp'; $chkDspOff.IsChecked = ($opt['dsp_convolution'] -eq 'off')
[void]$cardFlags.Body.Children.Add($chkDspOff)

$chkPerf = New-Object System.Windows.Controls.CheckBox
$chkPerf.Content = T 'chk_perf'; $chkPerf.IsChecked = ($opt['perf_overlay'] -eq 'on')
[void]$cardFlags.Body.Children.Add($chkPerf)

$chkIntro = New-Object System.Windows.Controls.CheckBox
$chkIntro.Content = T 'chk_intro'; $chkIntro.IsChecked = $saved.intro
[void]$cardFlags.Body.Children.Add($chkIntro)

$chkDiag = New-Object System.Windows.Controls.CheckBox
$chkDiag.Content = T 'chk_diag'; $chkDiag.Foreground = $win.FindResource('Warn'); $chkDiag.IsChecked = $saved.diag
[void]$cardFlags.Body.Children.Add($chkDiag)

# NVIDIA Profile Inspector Fix helpers + card (Launch & Memory tab)
$script:nvBadges = New-Object System.Collections.Generic.List[object]
$script:nvDetails = New-Object System.Collections.Generic.List[object]

function Test-NvProfileStatus {
    $exe = Join-Path $bin 'larp.exe'
    if (-not (Test-Path -LiteralPath $exe)) {
        return @{ Code = -1; Output = (T 'info_missing_exe') }
    }
    try {
        $psi = New-Object System.Diagnostics.ProcessStartInfo
        $psi.FileName = $exe
        $psi.Arguments = 'nvprofile'
        $psi.WorkingDirectory = $here
        $psi.UseShellExecute = $false
        $psi.RedirectStandardOutput = $true
        $psi.RedirectStandardError = $true
        $psi.CreateNoWindow = $true
        $p = [System.Diagnostics.Process]::Start($psi)
        $out = $p.StandardOutput.ReadToEnd()
        $err = $p.StandardError.ReadToEnd()
        $p.WaitForExit(5000) | Out-Null
        $text = ($out + ' ' + $err).Trim()
        return @{ Code = $p.ExitCode; Output = $text }
    } catch {
        return @{ Code = 1; Output = $_.Exception.Message }
    }
}

function Refresh-NvProfileStatus {
    $res = Test-NvProfileStatus
    foreach ($b in $script:nvBadges) {
        if ($res.Code -eq 0) {
            $b.Badge.Background = New-Object System.Windows.Media.SolidColorBrush([System.Windows.Media.Color]::FromRgb(22, 48, 38))
            $b.Text.Foreground = $win.FindResource('Success')
            $b.Text.Text = T 'nv_ok'
        } elseif ($res.Code -eq 2) {
            $b.Badge.Background = New-Object System.Windows.Media.SolidColorBrush([System.Windows.Media.Color]::FromRgb(56, 40, 18))
            $b.Text.Foreground = $win.FindResource('Warn')
            $b.Text.Text = T 'nv_need_admin'
        } elseif ($res.Code -eq 3) {
            $b.Badge.Background = New-Object System.Windows.Media.SolidColorBrush([System.Windows.Media.Color]::FromRgb(32, 39, 51))
            $b.Text.Foreground = $win.FindResource('FgDim')
            $b.Text.Text = T 'nv_no_gpu'
        } else {
            $b.Badge.Background = New-Object System.Windows.Media.SolidColorBrush([System.Windows.Media.Color]::FromRgb(64, 26, 26))
            $b.Text.Foreground = $win.FindResource('Danger')
            $b.Text.Text = T 'nv_err'
        }
    }
    foreach ($d in $script:nvDetails) { $d.Text = $res.Output }
    return $res
}

function Invoke-NvProfileFix {
    $cur = Test-NvProfileStatus
    if ($cur.Code -eq 0) {
        Refresh-NvProfileStatus | Out-Null
        $lblStatus.Text = T 'nv_status_ok'
        return $true
    }
    $exe = Join-Path $bin 'larp.exe'
    if (-not (Test-Path -LiteralPath $exe)) { return $false }
    try {
        $p = Start-Process -FilePath $exe -ArgumentList 'nvprofile' -Verb RunAs -WorkingDirectory $here -Wait -PassThru
        $diagExe = Join-Path $bin 'larp-diag.exe'
        if (Test-Path -LiteralPath $diagExe) {
            try { Start-Process -FilePath $diagExe -ArgumentList 'nvprofile' -Verb RunAs -WorkingDirectory $here -Wait | Out-Null } catch {}
        }
        $after = Refresh-NvProfileStatus
        if ($after.Code -eq 0 -or ($p -and $p.ExitCode -eq 0)) {
            $lblStatus.Text = T 'nv_status_done'
            return $true
        }
    } catch {}
    Refresh-NvProfileStatus | Out-Null
    $lblStatus.Text = T 'nv_status_fail'
    return $false
}

function Export-NvInspectorProfile {
    $nipPath = Join-Path $here 'larp-nvidia-inspector.nip'
    $xml = @"
<?xml version="1.0" encoding="utf-16"?>
<ArrayOfProfile>
  <Profile>
    <ProfileName>larp</ProfileName>
    <Executeables>
      <string>larp.exe</string>
      <string>larp-diag.exe</string>
    </Executeables>
    <Settings>
      <ProfileSetting>
        <SettingNameInfo>Shader Heap Fix (larp)</SettingNameInfo>
        <SettingID>1752079</SettingID>
        <SettingValue>1073741824</SettingValue>
        <ValueType>Dword</ValueType>
      </ProfileSetting>
      <ProfileSetting>
        <SettingNameInfo>Shader Cache - Cache size</SettingNameInfo>
        <SettingID>11306135</SettingID>
        <SettingValue>4294967295</SettingValue>
        <ValueType>Dword</ValueType>
      </ProfileSetting>
      <ProfileSetting>
        <SettingNameInfo>Power management mode</SettingNameInfo>
        <SettingID>274197361</SettingID>
        <SettingValue>1</SettingValue>
        <ValueType>Dword</ValueType>
      </ProfileSetting>
    </Settings>
  </Profile>
</ArrayOfProfile>
"@
    [System.IO.File]::WriteAllText($nipPath, $xml, [System.Text.Encoding]::Unicode)
    $lblStatus.Text = [string]::Format((T 'nv_status_nip'), $nipPath)
    if (-not $env:LARP_GUI_SELFTEST) {
        Start-Process explorer.exe -ArgumentList "/select,`"$nipPath`""
    }
}

function Add-NvFixCard([System.Windows.Controls.Panel]$TargetPanel) {
    $cardNv = New-Card (T 'card_nv_t') (T 'card_nv_s')
    [void]$TargetPanel.Children.Add($cardNv.Border)

    $row = New-Object System.Windows.Controls.DockPanel
    $row.Margin = New-Object System.Windows.Thickness(0, 0, 0, 8)
    $badge = New-Object System.Windows.Controls.Border
    $badge.CornerRadius = New-Object System.Windows.CornerRadius(4)
    $badge.Padding = New-Object System.Windows.Thickness(8, 3, 8, 3)
    $badge.VerticalAlignment = 'Center'
    [System.Windows.Controls.DockPanel]::SetDock($badge, 'Left')
    $bt = New-Object System.Windows.Controls.TextBlock
    $bt.FontSize = 11.5; $bt.FontWeight = 'SemiBold'
    $badge.Child = $bt
    [void]$row.Children.Add($badge)

    $detail = New-Object System.Windows.Controls.TextBlock
    $detail.Foreground = $win.FindResource('FgDim'); $detail.FontSize = 11; $detail.TextWrapping = 'Wrap'
    $detail.VerticalAlignment = 'Center'; $detail.Margin = New-Object System.Windows.Thickness(10, 0, 0, 0)
    [void]$row.Children.Add($detail)
    [void]$cardNv.Body.Children.Add($row)

    $script:nvBadges.Add([pscustomobject]@{ Badge = $badge; Text = $bt })
    $script:nvDetails.Add($detail)

    $btns = New-Object System.Windows.Controls.WrapPanel
    $bApply = New-Object System.Windows.Controls.Button
    $bApply.Content = T 'nv_btn_apply'; $bApply.Margin = New-Object System.Windows.Thickness(0, 0, 8, 4)
    $bApply.Add_Click({ Invoke-NvProfileFix | Out-Null })
    [void]$btns.Children.Add($bApply)

    $bNip = New-Object System.Windows.Controls.Button
    $bNip.Content = T 'nv_btn_nip'; $bNip.Margin = New-Object System.Windows.Thickness(0, 0, 8, 4)
    $bNip.Add_Click({ Export-NvInspectorProfile })
    [void]$btns.Children.Add($bNip)

    $bChk = New-Object System.Windows.Controls.Button
    $bChk.Content = T 'nv_btn_check'; $bChk.Margin = New-Object System.Windows.Thickness(0, 0, 8, 4)
    $bChk.Add_Click({
        $r = Refresh-NvProfileStatus
        if ($r.Code -eq 0) { $lblStatus.Text = T 'nv_status_ok' } else { $lblStatus.Text = $r.Output }
    })
    [void]$btns.Children.Add($bChk)
    [void]$cardNv.Body.Children.Add($btns)
}

Add-NvFixCard $panelLaunch

# ==============================================================================
# TABS 2-5: GRAPHICS & ALL 97 SETTINGS
# ==============================================================================
if ($settingsPath) {
    $cardUp = New-Card (T 'card_up_t') (T 'card_up_s')
    [void]$panelPicture.Children.Add($cardUp.Border)
    [void](Add-SettingRow $cardUp.Body 'upscaler')
    [void](Add-SettingRow $cardUp.Body 'upscaler_mode')
    $dlssLbls = if ($script:lang -eq 'ru') {
        @('По умолчанию (Preset M — Transformer)', 'Preset A', 'Preset B', 'Preset C', 'Preset D', 'Preset E (старый CNN)', 'Preset F', 'Preset J', 'Preset K (Transformer — лучше для RTX 3060)', 'Preset M (Transformer Gen 2)')
    } else {
        @('Default (Preset M — Transformer)', 'Preset A', 'Preset B', 'Preset C', 'Preset D', 'Preset E (legacy CNN)', 'Preset F', 'Preset J', 'Preset K (Transformer — best for RTX 3060)', 'Preset M (Transformer Gen 2)')
    }
    $cDlssPreset = (Add-RowCombo $cardUp.Body (T 'lbl_dlss_preset') (T 'hint_dlss_preset') $dlssLbls @('default', 'a', 'b', 'c', 'd', 'e', 'f', 'j', 'k', 'm') $opt['dlss_preset']).Combo
    [void](Add-SettingRow $cardUp.Body 'upscaler_sharpening')
    [void](Add-SettingRow $cardUp.Body 'frame_generation')
    [void](Add-SettingRow $cardUp.Body 'frame_generator')
    [void](Add-SettingRow $cardUp.Body 'reflex')

    $cardImg = New-Card (T 'card_img_t') ''
    [void]$panelPicture.Children.Add($cardImg.Border)
    foreach ($k in @('texture_detail', 'manual_mip_bias', 'scaling_mode', 'taa', 'vrs_enabled', 'motion_blur', 'motion_blur_limit', 'motion_blur_scale', 'gamma', 'sync_interval')) {
        [void](Add-SettingRow $cardImg.Body $k)
    }

    $cardRt = New-Card (T 'card_rt_t') (T 'card_rt_s')
    [void]$panelRtShadows.Children.Add($cardRt.Border)
    foreach ($k in @('bvh_quality', 'rt_directional_shadows', 'rt_local_shadows', 'rt_lod_light_shadows', 'rt_dynamic_shadows')) {
        [void](Add-SettingRow $cardRt.Body $k)
    }

    $cardSh = New-Card (T 'card_sh_t') ''
    [void]$panelRtShadows.Children.Add($cardSh.Border)
    foreach ($k in @('global_illumination_quality', 'lighting_quality', 'reflection_quality', 'mirror_quality', 'ssro_sample_count',
                     'directional_shadow_quality', 'local_shadow_quality', 'directional_screen_space_shadow_quality',
                     'shadow_soft_shadows', 'shadow_grass_shadows', 'shadow_long_shadows', 'shadow_particle_shadows',
                     'shadow_alpha_shadow_quality', 'shadow_alpha_tinted_shadows', 'world_height_shadow_quality')) {
        [void](Add-SettingRow $cardSh.Body $k)
    }

    $cardWater = New-Card (T 'card_water_t') ''
    [void]$panelWorld.Children.Add($cardWater.Border)
    foreach ($k in @('water_quality', 'water_lighting_quality', 'water_simulation_quality', 'water_surface_wave_sim_quality',
                     'water_tessellation_quality', 'water_reflection_res_x', 'water_reflection_res_y', 'water_reflection_ssr')) {
        [void](Add-SettingRow $cardWater.Body $k)
    }

    $cardVol = New-Card (T 'card_vol_t') ''
    [void]$panelWorld.Children.Add($cardVol.Border)
    foreach ($k in @('volumetrics_quality', 'volumetrics_lighting_quality', 'volumetrics_raymarch_resolution_unclamped',
                     'particle_quality', 'subsurface_scatter_quality', 'tessellation', 'pom_quality', 'decal_quality',
                     'deepsurface_quality', 'alpha_transmission', 'fur_display_quality', 'hair_simulation_quality',
                     'hair_gpu_memory_budget', 'timecycle_quality', 'lens_flares_screen_res_div_exponent', 'map_msaa', 'damage_models_enabled')) {
        [void](Add-SettingRow $cardVol.Body $k)
    }

    $cardLod = New-Card (T 'card_lod_t') ''
    [void]$panelWorld.Children.Add($cardLod.Border)
    foreach ($k in @('lod_scale', 'grass_lod', 'tree_quality', 'tree_tessellation_enabled', 'imposter_quality', 'small_cull_threshold',
                     'vehicle_lod_bias', 'vehicle_hd_count', 'vehicle_max_texture_quality', 'ped_max_texture_quality',
                     'ped_prop_max_texture_quality', 'weapon_max_texture_quality', 'texture_streaming_quality',
                     'max_tex_upgrades_per_frame', 'decoration_resolution_shift', 'async_compute_enabled', 'transfer_queues_enabled')) {
        [void](Add-SettingRow $cardLod.Body $k)
    }

    $cardAll = New-Card ([string]::Format((T 'card_all_t'), $settingsItems.Count)) (T 'card_all_s')
    [void]$panelAll.Children.Add($cardAll.Border)
    foreach ($it in $settingsItems) { [void](Add-SettingRow $cardAll.Body $it.Key $true) }

    $filterAll = {
        $q = $txtSearch.Text.Trim().ToLowerInvariant()
        $modOnly = [bool]$chkModOnly.IsChecked
        foreach ($r in $script:allRows) {
            $matchQ = (-not $q) -or $r.Text.Contains($q)
            $matchM = (-not $modOnly) -or ($script:settingValues[$r.Key] -ne 'default')
            $r.Row.Visibility = if ($matchQ -and $matchM) { 'Visible' } else { 'Collapsed' }
        }
    }
    $txtSearch.Add_TextChanged($filterAll)
    $chkModOnly.Add_Checked($filterAll)
    $chkModOnly.Add_Unchecked($filterAll)
} else {
    $cDlssPreset = $null
    foreach ($p in @($panelPicture, $panelRtShadows, $panelWorld, $panelAll)) {
        $c = New-Card (T 'card_missing_t') (T 'card_missing_s')
        [void]$p.Children.Add($c.Border)
    }
}

# ==============================================================================
# TAB 6: LIBRARIES & SYSTEM
# ==============================================================================
$cardLibs = New-Card (T 'card_libs_t') (T 'card_libs_s')
[void]$panelTools.Children.Add($cardLibs.Border)
$libStatusList = New-Object System.Windows.Controls.StackPanel
[void]$cardLibs.Body.Children.Add($libStatusList)

function Refresh-LibraryStatus {
    $libStatusList.Children.Clear()
    foreach ($s in Get-LibrarySets) {
        $missing = @(Get-MissingFiles $bin $s)
        $row = New-Object System.Windows.Controls.DockPanel
        $row.Margin = New-Object System.Windows.Thickness(0, 0, 0, 8)
        $badge = New-Object System.Windows.Controls.Border
        $badge.CornerRadius = New-Object System.Windows.CornerRadius(4)
        $badge.Padding = New-Object System.Windows.Thickness(8, 2, 8, 2)
        $badge.VerticalAlignment = 'Center'
        [System.Windows.Controls.DockPanel]::SetDock($badge, 'Right')
        $bt = New-Object System.Windows.Controls.TextBlock
        $bt.FontSize = 11.5; $bt.FontWeight = 'SemiBold'
        if ($missing.Count -eq 0) {
            $badge.Background = New-Object System.Windows.Media.SolidColorBrush([System.Windows.Media.Color]::FromRgb(22, 48, 38))
            $bt.Foreground = $win.FindResource('Success')
            $bt.Text = T 'lib_installed'
        } else {
            $badge.Background = New-Object System.Windows.Media.SolidColorBrush([System.Windows.Media.Color]::FromRgb(56, 40, 18))
            $bt.Foreground = $win.FindResource('Warn')
            $bt.Text = [string]::Format((T 'lib_missing'), $missing.Count)
        }
        $badge.Child = $bt; [void]$row.Children.Add($badge)

        $info = New-Object System.Windows.Controls.StackPanel
        $t1 = New-Object System.Windows.Controls.TextBlock; $t1.Text = $s.what; $t1.FontWeight = 'SemiBold'
        $t2 = New-Object System.Windows.Controls.TextBlock; $t2.Text = [string]::Format((T 'lib_meta'), $s.name, $s.from); $t2.FontSize = 11; $t2.Foreground = $win.FindResource('FgDim')
        [void]$info.Children.Add($t1); [void]$info.Children.Add($t2)
        [void]$row.Children.Add($info)
        [void]$libStatusList.Children.Add($row)
    }
}
Refresh-LibraryStatus

$btnConfig = New-Object System.Windows.Controls.Button
$btnConfig.Content = T 'btn_configure'; $btnConfig.HorizontalAlignment = 'Left'; $btnConfig.Margin = New-Object System.Windows.Thickness(0, 4, 0, 0)
$btnConfig.Add_Click({
    $cmd = Join-Path $here 'configure.cmd'
    if (Test-Path -LiteralPath $cmd) { Start-Process cmd.exe -ArgumentList "/c `"$cmd`"" -WorkingDirectory $here }
})
[void]$cardLibs.Body.Children.Add($btnConfig)

Add-NvFixCard $panelTools

$cardTools = New-Card (T 'card_tools_t') ''
[void]$panelTools.Children.Add($cardTools.Border)

$wp = New-Object System.Windows.Controls.WrapPanel
function Add-ToolBtn([string]$Title, [scriptblock]$Action) {
    $b = New-Object System.Windows.Controls.Button
    $b.Content = $Title; $b.Margin = New-Object System.Windows.Thickness(0, 0, 8, 8); $b.Add_Click($Action)
    [void]$wp.Children.Add($b)
}
Add-ToolBtn (T 't_open_opt')    { Start-Process notepad.exe -ArgumentList "`"$ini`"" }
Add-ToolBtn (T 't_open_set')    { if ($settingsPath) { Start-Process notepad.exe -ArgumentList "`"$settingsPath`"" } }
Add-ToolBtn (T 't_open_bind')   { $f = Join-Path $here 'bindings.ini'; if (Test-Path -LiteralPath $f) { Start-Process notepad.exe -ArgumentList "`"$f`"" } }
Add-ToolBtn (T 't_open_log')    { $f = Join-Path $here 'logs\play.log'; if (Test-Path -LiteralPath $f) { Start-Process notepad.exe -ArgumentList "`"$f`"" } }
Add-ToolBtn (T 't_nvprofile')   { Invoke-NvProfileFix | Out-Null }
Add-ToolBtn (T 't_export_nip')  { Export-NvInspectorProfile }
Add-ToolBtn (T 't_refresh_libs') { Refresh-LibraryStatus; Refresh-NvProfileStatus | Out-Null; $lblStatus.Text = T 'status_libs_ref' }
[void]$cardTools.Body.Children.Add($wp)
Refresh-NvProfileStatus | Out-Null

$cacheDir = Join-Path $here 'cache'
$exeFile  = Join-Path $bin 'larp.exe'
$diagFile = Join-Path $bin 'larp-diag.exe'
$infoText = New-Object System.Windows.Controls.TextBlock
$infoText.Foreground = $win.FindResource('FgDim'); $infoText.FontSize = 11.5; $infoText.TextWrapping = 'Wrap'; $infoText.Margin = New-Object System.Windows.Thickness(0, 6, 0, 0)
$exeInfo  = if (Test-Path -LiteralPath $exeFile)  { "larp.exe: $((Get-Item $exeFile).LastWriteTime.ToString('dd.MM.yyyy HH:mm')) ($([math]::Round((Get-Item $exeFile).Length/1MB,1)) $mbUnit)" } else { T 'info_missing_exe' }
$diagInfo = if (Test-Path -LiteralPath $diagFile) { "larp-diag.exe: $((Get-Item $diagFile).LastWriteTime.ToString('dd.MM.yyyy HH:mm'))" } else { T 'info_missing_dbg' }
$infoText.Text = "$exeInfo`n$diagInfo`n$([string]::Format((T 'info_cache'), $cacheDir))"
[void]$cardTools.Body.Children.Add($infoText)

if (Test-Path -LiteralPath $exeFile) {
    $lblBuildBadge.Text = "larp.exe • $((Get-Item $exeFile).LastWriteTime.ToString('dd.MM HH:mm'))"
}

# ==============================================================================
# PRESETS & STATUS
# ==============================================================================
function Update-StatusText {
    $changed = @($script:settingValues.Keys | Where-Object { $script:settingValues[$_] -ne 'default' }).Count
    $lblStatus.Text = [string]::Format((T 'status_fmt'), $changed, $settingsItems.Count, (Get-ComboValue $cKeptMax), (Get-ComboValue $cCardBudget))
}

function Select-ComboByVal($Cb, [string]$Val) {
    if (-not $Cb) { return }
    $idx = [array]::IndexOf($Cb.Tag.Values, $Val)
    if ($idx -ge 0) { $Cb.SelectedIndex = $idx } elseif ($Cb.Tag.Editable) { $Cb.Text = $Val }
}

(Find-El 'BtnPreset3060').Add_Click({
    Select-ComboByVal $cConsole 's'
    Select-ComboByVal $cRes '1664x936'
    Select-ComboByVal $cRate '30'
    Select-ComboByVal $cStreamBudget '6000'
    Select-ComboByVal $cCardBudget '10200'
    Select-ComboByVal $cKeptMax '2560'
    Select-ComboByVal $cKeepDrawn 'default'
    Select-ComboByVal $cDlssPreset 'k'
    $chkDspOff.IsChecked = $true
    $chkDiag.IsChecked = $false
    foreach ($kv in @{
        upscaler = 'dlss'; upscaler_mode = 'balanced'; upscaler_sharpening = '0.2'
        frame_generation = '2x'; frame_generator = 'fsr'; reflex = 'off'; texture_detail = 'default'; motion_blur = 'off'
        bvh_quality = 'low'; rt_directional_shadows = 'low'; rt_local_shadows = 'low'
        rt_lod_light_shadows = 'off'; rt_dynamic_shadows = 'off'
        lod_scale = 'default'; grass_lod = '0.75'; small_cull_threshold = 'default'
        vrs_enabled = 'default'; volumetrics_quality = 'default'; shadow_soft_shadows = 'default'; water_reflection_ssr = 'default'
    }.GetEnumerator()) { Set-SettingValueUi $kv.Key $kv.Value }
    $lblStatus.Text = T 'status_p3060'
})

(Find-El 'BtnPreset1080').Add_Click({
    Select-ComboByVal $cConsole 's'
    Select-ComboByVal $cRes '1664x936'
    Select-ComboByVal $cRate '30'
    Select-ComboByVal $cStreamBudget '6000'
    Select-ComboByVal $cCardBudget '10200'
    Select-ComboByVal $cKeptMax '2560'
    Select-ComboByVal $cKeepDrawn 'default'
    Select-ComboByVal $cDlssPreset 'k'
    $chkDspOff.IsChecked = $true
    $chkDiag.IsChecked = $false
    foreach ($kv in @{
        upscaler = 'dlss'; upscaler_mode = 'balanced'; upscaler_sharpening = '0.2'
        frame_generation = 'off'; frame_generator = 'fsr'; reflex = 'off'; texture_detail = 'default'; motion_blur = 'off'
        bvh_quality = 'low'; rt_directional_shadows = 'low'; rt_local_shadows = 'low'
        rt_lod_light_shadows = 'off'; rt_dynamic_shadows = 'off'
        lod_scale = 'default'; grass_lod = '0.75'; small_cull_threshold = 'default'
        vrs_enabled = 'default'; volumetrics_quality = 'default'; shadow_soft_shadows = 'default'; water_reflection_ssr = 'default'
    }.GetEnumerator()) { Set-SettingValueUi $kv.Key $kv.Value }
    $lblStatus.Text = T 'status_p1080'
})

(Find-El 'BtnPresetFg').Add_Click({
    Select-ComboByVal $cConsole 's'
    Select-ComboByVal $cRes '1920x1080'
    Select-ComboByVal $cRate '30'
    Select-ComboByVal $cStreamBudget '6000'
    Select-ComboByVal $cCardBudget '10200'
    Select-ComboByVal $cKeptMax '2560'
    Select-ComboByVal $cKeepDrawn 'default'
    Select-ComboByVal $cDlssPreset 'k'
    $chkDspOff.IsChecked = $true
    $chkDiag.IsChecked = $false
    foreach ($kv in @{
        upscaler = 'dlss'; upscaler_mode = 'performance'; upscaler_sharpening = '0.2'
        frame_generation = '2x'; frame_generator = 'fsr'; reflex = 'off'
        texture_detail = 'default'; motion_blur = 'off'
        bvh_quality = 'low'; rt_directional_shadows = 'low'; rt_local_shadows = 'low'
        rt_lod_light_shadows = 'off'; rt_dynamic_shadows = 'off'
        lod_scale = 'default'; grass_lod = '0.75'; small_cull_threshold = 'default'
        vrs_enabled = 'default'; volumetrics_quality = 'default'; shadow_soft_shadows = 'default'; water_reflection_ssr = 'default'
    }.GetEnumerator()) { Set-SettingValueUi $kv.Key $kv.Value }
    $lblStatus.Text = T 'status_pfg'
})

(Find-El 'BtnPresetQual').Add_Click({
    Select-ComboByVal $cConsole 'x'
    Select-ComboByVal $cRes '2560x1440'
    Select-ComboByVal $cRate '30'
    Select-ComboByVal $cStreamBudget '6000'
    Select-ComboByVal $cCardBudget '10200'
    Select-ComboByVal $cKeptMax '2560'
    Select-ComboByVal $cKeepDrawn 'default'
    Select-ComboByVal $cDlssPreset 'k'
    $chkDspOff.IsChecked = $true
    $chkDiag.IsChecked = $false
    foreach ($kv in @{
        upscaler = 'dlss'; upscaler_mode = 'quality'; upscaler_sharpening = 'default'
        frame_generation = 'off'; reflex = 'on'; texture_detail = 'full'; motion_blur = 'off'
        bvh_quality = 'default'; rt_directional_shadows = 'default'; rt_local_shadows = 'default'
        rt_lod_light_shadows = 'default'; rt_dynamic_shadows = 'default'
        lod_scale = 'default'; grass_lod = 'default'; small_cull_threshold = 'default'
        vrs_enabled = 'default'; volumetrics_quality = 'default'; shadow_soft_shadows = 'default'; water_reflection_ssr = 'default'
    }.GetEnumerator()) { Set-SettingValueUi $kv.Key $kv.Value }
    $lblStatus.Text = T 'status_pqual'
})

(Find-El 'BtnPresetReset').Add_Click({
    foreach ($k in @($script:settingValues.Keys)) { Set-SettingValueUi $k 'default' }
    $lblStatus.Text = T 'status_preset'
})

# ==============================================================================
# SAVE & PLAY
# ==============================================================================
function Save-All {
    $dir = $txtGameDir.Text.Trim().Trim('"')
    if (-not $dir -or -not (Test-Path -LiteralPath (Join-Path $dir 'game_scarlett_master.exe'))) {
        [System.Windows.MessageBox]::Show([string]::Format((T 'err_no_exe'), $dir), 'larp', 'OK', 'Warning') | Out-Null
        return $false
    }
    $sb = Get-ComboValue $cStreamBudget
    $cb = Get-ComboValue $cCardBudget
    $km = Get-ComboValue $cKeptMax
    if ($sb -notmatch '^(default|[1-9][0-9]{0,6})$') { [System.Windows.MessageBox]::Show([string]::Format((T 'err_bad_val'), 'stream_budget', $sb), 'larp', 'OK', 'Warning') | Out-Null; return $false }
    if ($cb -notmatch '^(default|[1-9][0-9]{3,5})$') { [System.Windows.MessageBox]::Show([string]::Format((T 'err_bad_val'), 'card_budget', $cb), 'larp', 'OK', 'Warning') | Out-Null; return $false }
    if ($km -notmatch '^(default|[1-9][0-9]{1,5})$') { [System.Windows.MessageBox]::Show([string]::Format((T 'err_bad_val'), 'kept_max_mb', $km), 'larp', 'OK', 'Warning') | Out-Null; return $false }

    Set-Option $ini 'game_dir'        $dir
    Set-Option $ini 'frame_rate'      (Get-ComboValue $cRate)
    Set-Option $ini 'resolution'      (Get-ComboValue $cRes)
    Set-Option $ini 'stream_budget'   $sb
    Set-Option $ini 'card_budget'     $cb
    Set-Option $ini 'kept_max_mb'     $km
    Set-Option $ini 'keep_drawn'      (Get-ComboValue $cKeepDrawn)
    Set-Option $ini 'perf_overlay'    $(if ($chkPerf.IsChecked) { 'on' } else { 'off' })
    Set-Option $ini 'dsp_convolution' $(if ($chkDspOff.IsChecked) { 'off' } else { 'on' })
    Set-Option $ini 'mnk'             $(if ($chkMnk.IsChecked) { 'on' } else { 'off' })
    Set-Option $ini 'licenses'        (Get-ComboValue $cLic)
    if ($cDlssPreset) { Set-Option $ini 'dlss_preset' (Get-ComboValue $cDlssPreset) }

    if ($settingsPath) {
        $script:settingValues['resolution'] = Get-ComboValue $cRes
        $script:settingValues['frame_rate'] = Get-ComboValue $cRate
        Save-SettingsMap $settingsPath $script:settingValues
    }

    @{
        console = (Get-ComboValue $cConsole)
        intro   = [bool]$chkIntro.IsChecked
        diag    = [bool]$chkDiag.IsChecked
        lang    = $script:lang
    } | ConvertTo-Json | Set-Content -LiteralPath $state -Encoding UTF8

    $null = Read-Options $ini
    return $true
}

(Find-El 'BtnOpenLog').Add_Click({ $f = Join-Path $here 'logs\play.log'; if (Test-Path -LiteralPath $f) { Start-Process notepad.exe -ArgumentList "`"$f`"" } else { $lblStatus.Text = T 'status_nolog' } })
(Find-El 'BtnOpenBindings').Add_Click({ $f = Join-Path $here 'bindings.ini'; if (Test-Path -LiteralPath $f) { Start-Process notepad.exe -ArgumentList "`"$f`"" } else { $lblStatus.Text = T 'status_nobind' } })
(Find-El 'BtnOpenDir').Add_Click({ Start-Process explorer.exe -ArgumentList "`"$here`"" })

$btnSave.Add_Click({
    try {
        if (Save-All) { $lblStatus.Text = [string]::Format((T 'status_saved'), (Get-Date -Format 'HH:mm:ss')) }
    } catch {
        [System.Windows.MessageBox]::Show([string]::Format((T 'err_save'), $_.Exception.Message), 'larp', 'OK', 'Error') | Out-Null
    }
})

$btnPlay.Add_Click({
    if (Get-Process -Name 'larp', 'larp-diag' -ErrorAction SilentlyContinue) {
        [System.Windows.MessageBox]::Show((T 'err_running'), 'larp', 'OK', 'Information') | Out-Null
        return
    }
    try { if (-not (Save-All)) { return } } catch {
        [System.Windows.MessageBox]::Show([string]::Format((T 'err_save'), $_.Exception.Message), 'larp', 'OK', 'Error') | Out-Null
        return
    }
    $nv = Refresh-NvProfileStatus
    if ($nv.Code -eq 2) {
        $ans = [System.Windows.MessageBox]::Show((T 'nv_play_prompt'), 'larp', 'YesNo', 'Question')
        if ($ans -eq 'Yes') { Invoke-NvProfileFix | Out-Null }
    }
    $a = @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', "`"$(Join-Path $bin 'launch.ps1')`"")
    if ((Get-ComboValue $cConsole) -eq 's') { $a += '-SeriesS' }
    if ($chkIntro.IsChecked) { $a += '-Intro' }
    if ($chkDiag.IsChecked)  { $a += '-Diag' }
    Start-Process powershell.exe -ArgumentList $a -WorkingDirectory $here
    $lblStatus.Text = T 'status_launched'
    $win.WindowState = 'Minimized'
})

if (Get-Process -Name 'larp', 'larp-diag' -ErrorAction SilentlyContinue) {
    $lblGameState.Text = T 'state_running'
    $lblGameState.Foreground = $win.FindResource('Warn')
}
Update-StatusText

if ($env:LARP_GUI_SELFTEST) {
    "WPF_SELFTEST_OK lang=$($script:lang) settings=$($settingsItems.Count) tabs=$($win.FindName('MainTabs').Items.Count) allRows=$($script:allRows.Count)"
    exit 0
}
[void]$win.ShowDialog()
