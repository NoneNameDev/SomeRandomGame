# Starts the game with the program in this folder, in its window, and waits for it to end. Started by
# series-x.cmd (the game sees an Xbox Series X) and series-s.cmd (which passes -SeriesS); both hand on
# -Intro, which keeps the game's intro video.
#
# The game's folder and the options are read from options.ini in the package's folder (options.ps1;
# configure.cmd writes the folder, the output size and the add-ons into it), at each launch. The
# shader cache, the game's saves and settings, and the log stay there too: cache\, data\,
# logs\play.log (written anew at each launch). Nothing is asked and nothing is downloaded here: DLSS's, Streamline's and FSR's
# libraries are configure.cmd's to fetch, and the game starts without those that are not there.
#
# Local addition: -Measure is a measuring run for frame-time work: frame generation off, the card's
# time summed by what ran (LARP_CARD_TIMES, timestamps in every host list: a little slower), and the
# submission thread's waits by reason (larp_gpu::host debug lines), into logs\play-measure.log.
# -Set 'NAME=value', ... sets LARP_* switches for this run alone (A/B tests), after those above:
# the switches of the shell this is started in are not taken over.
# -Nsight starts nothing: it prints, and writes to logs\nsight-launch.txt, what a GPU profiler that
# launches the program itself (NVIDIA Nsight Graphics) needs: the executable, its arguments, the working
# folder and the environment of this run (frame generation off, which a frame capture does not take).
# -Prepare starts no game: with the environment of the run the other arguments describe (options.ini,
# -SeriesS, -Measure, -Diag, -Set), it translates the shaders and compiles the pipelines the game recorded in
# cache\ that the caches lack for that environment (larp.exe prepare-shaders --pipelines), so the game's next
# start with the same arguments does not do it at its menu. -Prepare -Check writes nothing and counts what the
# caches hold and lack (exit code 2 if they lack anything). The game must not be running. The result is
# printed; the program's own log lines go to logs\prepare.log.
param([switch]$Intro, [switch]$SeriesS, [switch]$Diag, [switch]$Measure, [switch]$Nsight, [switch]$Prepare, [switch]$Check, [switch]$Verify, [string[]]$Set = @())
$ErrorActionPreference = 'Stop'
$bin = $PSScriptRoot
$here = Split-Path -Parent $bin

. (Join-Path $bin 'options.ps1')
. (Join-Path $bin 'libraries.ps1')
$ini = Join-Path $here 'options.ini'
$opt = Read-Options $ini
$owned = @(Get-OwnedAddons $opt['licenses'] $ini)

if (-not $opt['game_dir']) { throw "no game folder in ${ini}: run configure.cmd first" }
$title = Join-Path $opt['game_dir'] 'game_scarlett_master.exe'
if (-not (Test-Path -LiteralPath $title)) { throw "no game at ${title}: run configure.cmd again" }

# Only these switches: none taken over from the shell this is started in.
Get-ChildItem env:LARP_* | ForEach-Object { Remove-Item "env:$($_.Name)" }
$env:LARP_CACHE_DIR = Join-Path $here 'cache'
$env:LARP_DATA_DIR = Join-Path $here 'data'
$env:LARP_FRAME_RATE = $opt['frame_rate']
# The output size the game renders at; without the variable the game keeps the one its settings hold.
if ($opt['resolution'] -ne 'default') { $env:LARP_RESOLUTION = $opt['resolution'] }
# DLSS's and FSR's libraries, where configure.cmd put them. Streamline's folder is bin\streamline,
# where the program looks for it by itself.
$env:LARP_DLSS_PATH = Join-Path $bin 'dlss'
$env:LARP_FSR_PATH = Join-Path $bin 'fsr'
$absent = @(Get-LibrarySets | Where-Object { @(Get-MissingFiles $bin $_).Count } | ForEach-Object { $_.name })
if ($owned.Count) { $env:LARP_OWNED = ($owned | ForEach-Object { $Addons[$_].id }) -join ',' }
# Mouse and keyboard as a pad, as bindings.ini (beside options.ini) binds them; without the file, the
# fixed keyboard table.
$bindings = Join-Path $here 'bindings.ini'
if ($opt['mnk'] -ne 'off' -and (Test-Path $bindings)) { $env:LARP_MNK_BINDINGS = $bindings }
if ($opt['kept_max_mb'] -ne 'default') { $env:LARP_KEPT_MAX_MB = $opt['kept_max_mb'] }
if ($opt['perf_overlay'] -eq 'on') { $env:LARP_PERF_OVERLAY = '1' }
if ($opt['keep_drawn'] -ne 'default') { $env:LARP_KEEP_DRAWN = $opt['keep_drawn'] }
if ($opt['dlss_preset'] -ne 'default') { $env:LARP_DLSS_PRESET = $opt['dlss_preset'].ToUpperInvariant() }
if ($opt['dsp_convolution'] -eq 'off') { $env:LARP_DSP_CONVOLUTION = '0' }
if ($opt['vec_loads'] -eq 'all') { $env:LARP_VEC_LOADS = 'all' }
# Processor work cut (ported from bandaid): the process's quality of service and priority boosts, the runtime's
# background shader work, BCPack on AVX2, zlib with libdeflate, Opus with libopus, fixed-function state not sent twice.
if ($opt['cpu_tweaks'] -eq 'on') {
    $env:LARP_QOS = 'high'
    $env:LARP_NO_BOOST = '1'
    $env:LARP_D3D12_BACKGROUND = '0'
    $env:LARP_BCPACK_AVX2 = '1'
    $env:LARP_INFLATE = 'libdeflate'
    $env:LARP_OPUS = 'lib'
    $env:LARP_HOST_DEDUPE = '1'
}
# The frame's own work cut (ported from bandaid): the pass over the view heap's buffer views made ahead of the
# frame on a thread of its own and without looking again at the slots it made, and the fed heap's bytes copied
# with its lock let go, and the copy queue's runs worked out by sorting.
if ($opt['frame_tweaks'] -eq 'on') {
    $env:LARP_HEAP_AHEAD_PASS = '1'
    $env:LARP_HEAP_LOOKS = 'lean'
    $env:LARP_FEED_COPY = 'unlocked'
    $env:LARP_COPY_FAST = '1'
}
# The fed heap's cache write-backs and transient releases copied by the card from the game's memory where it lies.
if ($opt['inplace'] -eq 'on') { $env:LARP_INPLACE = '1' }
# The game's threads and the layer's frame threads on one chiplet (third-level cache) of the processor.
if ($opt['ccd'] -eq 'on') { $env:LARP_CORES = 'ccd' }
# Ray tracing off: no ray-tracing structures are built and the game's programs that trace rays are not run
# (as on a card without ray tracing): more frames, flatter light and shadows.
if ($opt['ray_tracing'] -eq 'off') { $env:LARP_RAY_TRACING = 'off' }
# DualSense adaptive triggers and lightbar.
$env:LARP_DS_TRIGGERS = @{ on = '1'; off = '0'; test = '2'; presets = '3' }[$opt['ds_triggers']]
if ($opt['ds_lightbar'] -ne 'default') { $env:LARP_DS_LIGHTBAR = $opt['ds_lightbar'] }
# In-game button prompts: auto follows the last device used (xbox, playstation or keys to force one).
$env:LARP_PROMPTS = $opt['prompts']

$logs = Join-Path $here 'logs'
New-Item -ItemType Directory -Force $env:LARP_CACHE_DIR, $env:LARP_DATA_DIR, $logs | Out-Null
$log = Join-Path $logs $(if ($Measure) { 'play-measure.log' } else { 'play.log' })
# (-Prepare starts no game and leaves the game's logs as they are.)
if ($Prepare) { $log = Join-Path $logs 'prepare.log' }
if ($Measure) {
    $env:LARP_CARD_TIMES = '1'
    # Every kind of work of each report, not the log line's heaviest forty alone.
    $env:LARP_CARD_TIMES_FILE = Join-Path $logs 'card-times.tsv'
    $env:LARP_FRAME_GENERATION = 'off'
    $env:LARP_LOG = 'info,larp_gpu::host=debug,larp_gpu::reflex=debug'
    Write-Host 'measuring run: frame generation off, card times on, submission waits logged'
}
# (Started with -File, a list comes as one string: split before each LARP_ name.)
foreach ($pair in (($Set -join ',') -split ',(?=LARP_)' | Where-Object { $_ })) {
    if ($pair -notmatch '^(LARP_[A-Z0-9_]+)=(.*)$') { throw "-Set takes LARP_NAME=value, not $pair" }
    Set-Item -Path "env:$($Matches[1])" -Value $Matches[2]
    Write-Host "this run: $($Matches[1])=$($Matches[2])"
}
Set-Location $here
$args_ = @('run', "`"$title`"", '--execute')
if ($SeriesS) { $args_ += @('--console', 'series-s') }
if ($opt['stream_budget'] -ne 'default') { $args_ += @('--stream-budget', $opt['stream_budget']) }
if ($opt['card_budget'] -ne 'default') { $args_ += @('--card-budget', $opt['card_budget']) }
$args_ += '--'
if (-not $Intro) { $args_ += '-skipToIIS' }
Write-Host "game: $title, as an Xbox Series $(if ($SeriesS) { 'S' } else { 'X' })"
Write-Host "options.ini: $($opt['frame_rate']) frames a second, output size $($opt['resolution']), stream budget $($opt['stream_budget']), add-ons owned: $(if ($owned.Count) { $owned -join ', ' } else { 'none' })"
if ($absent.Count) { Write-Host "not in bin\: $($absent -join ', ') (the game runs without; configure.cmd downloads them)" }
Write-Host "log:  $log"
# Local addition: -Diag starts the diagnostics build (larp-diag.exe), whose log says why texture
# slots are made null and which objects were destroyed while a slot still showed them.
$exe = Join-Path $bin 'larp.exe'
if ($Diag -and (Test-Path (Join-Path $bin 'larp-diag.exe'))) {
    $exe = Join-Path $bin 'larp-diag.exe'
    $env:LARP_LOG = 'info,larp=debug'
    Write-Host 'diagnostics build: larp-diag.exe'
}
if ($Check -and -not $Prepare) { throw '-Check goes with -Prepare' }
if ($Prepare) {
    # The environment above is the run's; the caches are prepared for it and no game is started.
    $prep = @('prepare-shaders', '--pipelines')
    if ($Check) { $prep += '--check' }
    # Every pipeline made from its stored blob, and compiled again where the driver refuses the blob.
    if ($Verify) { $prep += '--verify' }
    Write-Host "prepare: $(Split-Path -Leaf $exe) $($prep -join ' '), for the environment of this launch; no game is started"
    $p = Start-Process -FilePath $exe -ArgumentList $prep -NoNewWindow -PassThru -RedirectStandardError $log
    $null = $p.Handle
    $p.WaitForExit()
    Write-Host "exit $($p.ExitCode)"
    exit $p.ExitCode
}
if ($Nsight) {
    $env:LARP_FRAME_GENERATION = 'off'
    # Host pipelines named by their console shaders' hashes (the names LARP_CARD_TIMES uses).
    $env:LARP_NAME_OBJECTS = '1'
    $vars = Get-ChildItem env:LARP_* | Sort-Object Name
    $out = Join-Path $logs 'nsight-launch.txt'
    $text = @(
        "Application Executable: $exe"
        "Command Line Arguments: $($args_ -join ' ')"
        "Working Directory:      $here"
        'Environment (one per line):'
        ($vars | ForEach-Object { "  $($_.Name)=$($_.Value)" })
        'Environment (one line):'
        (($vars | ForEach-Object { "$($_.Name)=$($_.Value)" }) -join ';')
    )
    $text | Set-Content -LiteralPath $out -Encoding utf8
    $text | ForEach-Object { Write-Host $_ }
    Write-Host "written to $out"
    exit 0
}
$p = Start-Process -FilePath $exe -ArgumentList $args_ -NoNewWindow -PassThru `
    -RedirectStandardOutput $log -RedirectStandardError "$log.err"
$null = $p.Handle
$p.WaitForExit()
Get-Content "$log.err" | Add-Content $log
Remove-Item -LiteralPath "$log.err"
Write-Host "exit $($p.ExitCode)"
exit $p.ExitCode
