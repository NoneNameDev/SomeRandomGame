# options.ini of the package's folder: its keys, the values each takes, and reading and writing it.
# Dot-sourced by launch.ps1, which starts the game with them, and by configure.ps1, which asks for
# the game's folder, the output size and the add-ons.
#
# The file is `key = value` lines; `;` or `#` starts a comment. A key left out has the value here.
# It is read and written as UTF-8, so a folder's name keeps its characters.
$OptionDefaults = [ordered]@{
    game_dir      = ''
    frame_rate    = '60'
    resolution    = 'default'
    stream_budget = 'default'
    card_budget   = 'default'
    kept_max_mb   = 'default'
    perf_overlay  = 'off'
    keep_drawn    = 'default'
    dlss_preset     = 'default'
    dsp_convolution = 'on'
    vec_loads       = 'off'
    mnk             = 'on'
    cpu_tweaks      = 'on'
    frame_tweaks    = 'on'
    inplace         = 'on'
    ccd             = 'off'
    ray_tracing     = 'on'
    ds_triggers     = 'on'
    ds_lightbar     = 'default'
    prompts         = 'auto'
    licenses        = 'all'
}
# The output sizes the game has a display mode for: what the program's LARP_RESOLUTION takes.
$Resolutions = '3840x2160', '2560x1440', '1920x1080', '1664x936', '1280x720', '2560x1600', '1920x1200', '3440x1440'
# The add-ons by name: the store id the game asks about, and what it is.
$Addons = [ordered]@{
    ultimate = @{ id = '9PN4LLBR8RCH'; what = 'the Ultimate Edition Upgrade' }
    vcp      = @{ id = '9PLVSSH8849X'; what = 'the Vice City Pack' }
}

# The names of the add-ons a `licenses` value says are owned: none, all, or names separated by commas.
function Get-OwnedAddons([string]$Value, [string]$Ini) {
    $names = @(switch ($Value) {
            'none' { }
            'all' { $Addons.Keys }
            default { $_ -split ',' | ForEach-Object { $_.Trim() } }
        })
    foreach ($n in $names) {
        if (-not $Addons.Contains($n)) {
            throw "${Ini}: licenses is none, all, or names of $($Addons.Keys -join ', ') separated by commas, not $Value"
        }
    }
    @($names | Select-Object -Unique)
}

# The options of $Ini as a table by key, every value checked but the game's folder, which may not
# be set yet: launch.ps1 and configure.ps1 look for the game in it.
function Read-Options([string]$Ini) {
    $opt = @{}
    foreach ($k in $OptionDefaults.Keys) { $opt[$k] = $OptionDefaults[$k] }
    if (Test-Path -LiteralPath $Ini) {
        foreach ($line in Get-Content -LiteralPath $Ini -Encoding UTF8) {
            $t = $line.Trim()
            if (-not $t -or $t -match '^[;#]') { continue }
            $k, $v = $t -split '=', 2 | ForEach-Object { $_.Trim() }
            $k = $k.ToLowerInvariant()
            if ($null -eq $v -or -not $opt.ContainsKey($k)) { throw "${Ini}: not an option: $line" }
            # The folder's name is the rest of its line as written (it may hold a ; or a #); any
            # other value ends where a comment starts.
            if ($k -eq 'game_dir') { $v = $v.Trim('"') } else { $v = ($v -replace '[;#].*$', '').Trim().ToLowerInvariant() }
            $opt[$k] = $v
        }
    }
    if ($opt['frame_rate'] -notin '30', '40', '60') {
        throw "${Ini}: frame_rate is 30, 40 or 60, not $($opt['frame_rate'])"
    }
    if ($opt['resolution'] -ne 'default' -and $opt['resolution'] -notin $Resolutions) {
        throw "${Ini}: resolution is default or one of $($Resolutions -join ', '), not $($opt['resolution'])"
    }
    if ($opt['stream_budget'] -notmatch '^(default|[1-9][0-9]{0,6})$') {
        throw "${Ini}: stream_budget is default or a number of MB (as 2000), not $($opt['stream_budget'])"
    }
    # Local addition: the card's memory the layer may count on, in MB (larp run --card-budget).
    if ($opt['card_budget'] -notmatch '^(default|[1-9][0-9]{3,5})$') {
        throw "${Ini}: card_budget is default or a number of MB (as 9000), not $($opt['card_budget'])"
    }
    if ($opt['kept_max_mb'] -notmatch '^(default|[1-9][0-9]{1,5})$') {
        throw "${Ini}: kept_max_mb is default or a number of MB (as 1280), not $($opt['kept_max_mb'])"
    }
    if ($opt['perf_overlay'] -notin 'off', 'on') {
        throw "${Ini}: perf_overlay is off or on, not $($opt['perf_overlay'])"
    }
    if ($opt['keep_drawn'] -notin 'default', 'no-bake', 'vertex', 'mesh', 'all', '0') {
        throw "${Ini}: keep_drawn is default, no-bake, vertex, mesh, all or 0, not $($opt['keep_drawn'])"
    }
    if ($opt['dlss_preset'] -notin 'default', 'a', 'b', 'c', 'd', 'e', 'f', 'j', 'k', 'm') {
        throw "${Ini}: dlss_preset is default or A/B/C/D/E/F/J/K/M, not $($opt['dlss_preset'])"
    }
    if ($opt['dsp_convolution'] -notin 'off', 'on') {
        throw "${Ini}: dsp_convolution is off or on, not $($opt['dsp_convolution'])"
    }
    if ($opt['vec_loads'] -notin 'off', 'all') {
        throw "${Ini}: vec_loads is off or all, not $($opt['vec_loads'])"
    }
    if ($opt['mnk'] -notin 'on', 'off') {
        throw "${Ini}: mnk is on or off, not $($opt['mnk'])"
    }
    if ($opt['cpu_tweaks'] -notin 'on', 'off') {
        throw "${Ini}: cpu_tweaks is on or off, not $($opt['cpu_tweaks'])"
    }
    foreach ($k in 'frame_tweaks', 'inplace', 'ccd', 'ray_tracing') {
        if ($opt[$k] -notin 'on', 'off') {
            throw "${Ini}: $k is on or off, not $($opt[$k])"
        }
    }
    if ($opt['ds_triggers'] -notin 'on', 'off', 'test', 'presets') {
        throw "${Ini}: ds_triggers is on, off, test or presets, not $($opt['ds_triggers'])"
    }
    if ($opt['ds_lightbar'] -notmatch '^(default|off|red|amber|magenta|white|#?[0-9a-f]{6})$') {
        throw "${Ini}: ds_lightbar is default, off, red, amber, magenta, white or a colour as #f330d9, not $($opt['ds_lightbar'])"
    }
    # The in-game button prompts (LARP_PROMPTS): auto follows the last device used.
    if ($opt['prompts'] -notin 'auto', 'xbox', 'playstation', 'keys') {
        throw "${Ini}: prompts is auto, xbox, playstation or keys, not $($opt['prompts'])"
    }
    $null = Get-OwnedAddons $opt['licenses'] $Ini
    $opt
}

# Writes `key = value` into $Ini in place of the key's line, every other line and comment kept; a key
# the file does not have goes at its end.
function Set-Option([string]$Ini, [string]$Key, [string]$Value) {
    $lines = @(if (Test-Path -LiteralPath $Ini) { Get-Content -LiteralPath $Ini -Encoding UTF8 })
    $at = -1
    for ($i = 0; $i -lt $lines.Count; $i++) {
        if ($lines[$i] -match "^\s*$([regex]::Escape($Key))\s*=") { $at = $i }
    }
    if ($at -ge 0) { $lines[$at] = "$Key = $Value" } else { $lines += "$Key = $Value" }
    $lines | Set-Content -LiteralPath $Ini -Encoding UTF8
}
