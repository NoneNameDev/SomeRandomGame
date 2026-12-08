# Reads the game's weather state from the running larp.exe (game build 1.0.2.1) and logs it.
#   powershell -ExecutionPolicy Bypass -File weather-probe.ps1            watch (read only)
#   powershell -ExecutionPolicy Bypass -File weather-probe.ps1 -Release   clear the weather holds once, then watch
# Addresses: the game's own code (weather update at 0x142370F50), found with Menyoo DX12's rvas.json (MIT).
#   ... -Fix     give the rainy weather types the rain they are missing (see below), then watch
#   ... -Rain    with -Fix: hold a rain weather now, to see it; -Release lets the cycle go on again
#
# The bug: each weather type (0x38 bytes, in the table at [0x14AB45EB8]) names its kind at [+0x30]
# (rain, shower, drizzle, thunderstorm...) and its precipitation preset at [+0x28], whose float at
# +0x18 is how much it rains. The 151 types the cycle uses (17 on) point at 9 regional presets, all
# dry but the hurricane's: so rain clouds come and no rain falls. -Fix points the rainy kinds at the
# game's own rainy preset of that kind (types 7, 8, 10, 11, 12); their regional wind is lost.
#   ... -Schedule  write the weather schedule (every region, its sub-lists, their day plans) to the log
#
# The schedule (read in 0x1415812E0): state {region, sub, day} at 0x14AB46548; regions at [0x14AB46538]
# (24 bytes, sub-lists at +8); a sub-list (40 bytes) names a hash at +4 and its day plans at +8 (u32
# indices, u16 count at +0x10); the day is (days since 1970) % that count. Day plans at [0x14AB46528]
# (80 bytes): weather types at [+0x20], the hours they start at [+0x30] (floats), u16 count at +0x38.
#   ... -Season summer   set the season (winter, spring, summer, autumn) once
#
# The 4 "regions" are the seasons (name hashes: winter, spring, summer, autumn). Nothing in the code
# moves them with the date: only a loaded save (0x142880D50), the story scripts (natives at 0x143E95270,
# 0x143E95280) and an event's save-and-restore (0x144C39AF0) set one. Winter's lists rain on 4 of 54
# and 21 of 55 days; summer's on 52 of 54 and 54 of 57. The update tick (0x142370F50) notices the
# change of 0x14AB46548 itself and blends into the new season's plan.
#   ... -Wetter   with -Fix: each rain point of the day plans also takes the cloudy steps just before
#                 and after it (overcast, clouds, kindB, kindC), so a shower lasts hours, not minutes.
#                 The game blends from one step to the next: a rain step between two dry ones only
#                 peaks at its own time. Once for each set of day plans (they are made again at load).
#   ... -Season calendar  follow the in-game month (Dec-Feb winter, Mar-May spring, Jun-Aug summer,
#                         Sep-Nov autumn; the clock at 0x14AB5CDC0 keeps the month, 0-based, at +8)
#   ... -Season game      leave the season to the game;  -Season ask  ask at the start (Enter: Regular = calendar, no longer rain)
#   ... -Dashboard        show the weather in this window, redrawn in place, instead of a scrolling log
param([switch]$Release, [switch]$Fix, [switch]$Rain, [switch]$Schedule, [switch]$Wetter, [switch]$Dashboard,
      [ValidateSet('winter', 'spring', 'summer', 'autumn', 'calendar', 'game', 'ask')][string]$Season = 'game',
      [int]$Seconds = 2,
      [string]$Process = 'larp',   # the layer's exe name without .exe, for a fork that names it otherwise
      [string]$Launch)             # a file to start once the questions are answered: the fork's play.cmd

$seasons = @('winter', 'spring', 'summer', 'autumn')

if ($Season -eq 'ask') {
    # Before anything else, so a double-click asks first and then waits for the game.
    [Console]::OutputEncoding = [Text.Encoding]::UTF8
    Clear-Host
    Write-Host ''
    Write-Host '   RAIN FIX' -ForegroundColor Cyan -NoNewline; Write-Host '   which season should the weather follow?' -ForegroundColor Gray
    Write-Host ''
    $menu = @(
        # Days with any rain, from the game's day lists (each season has two; their average):
        # winter 21/55 and 4/54, spring 38/52 and 43/52, summer 52/54 and 54/57, autumn 52/54 and 50/52.
        @('1', 'Regular',    'season follows the in-game month: about 73% over a year', 'calendar', 73),
        @('2', 'Summer',     '',                                                         'summer',   95),
        @('3', 'Autumn',     '',                                                         'autumn',   96),
        @('4', 'Spring',     '',                                                         'spring',   78),
        @('5', 'Winter',     'the driest',                                               'winter',   23))
    Write-Host '                 days with rain' -ForegroundColor DarkGray
    foreach ($m in $menu) {
        Write-Host ('    {0}  ' -f $m[0]) -ForegroundColor Yellow -NoNewline
        Write-Host ('{0,-10}' -f $m[1]) -ForegroundColor White -NoNewline
        $n = [int][Math]::Round($m[4] / 10)
        Write-Host ('█' * $n) -ForegroundColor Cyan -NoNewline; Write-Host ('░' * (10 - $n)) -ForegroundColor DarkGray -NoNewline
        Write-Host (' {0,3}%   ' -f $m[4]) -ForegroundColor White -NoNewline
        Write-Host $m[2] -ForegroundColor DarkGray -NoNewline
        if ($m[0] -eq '1') { Write-Host '   (default)' -ForegroundColor Cyan } else { Write-Host '' }
    }
    Write-Host ''
    Write-Host '   Press 1-5, or Enter for Regular: ' -ForegroundColor Gray -NoNewline
    $Season = 'calendar'
    while ($true) {
        $k = [Console]::ReadKey($true)
        if ($k.Key -eq 'Enter') { break }
        $pick = $menu | ? { $_[0] -eq [string]$k.KeyChar }
        if ($pick) { $Season = $pick[3]; break }
    }
    Write-Host ($menu | ? { $_[3] -eq $Season } | % { $_[1] }) -ForegroundColor White
    if (-not $Wetter) {
        Write-Host ''
        Write-Host '   Longer rain? ' -ForegroundColor Gray -NoNewline
        Write-Host 'cloudy hours next to a shower rain too, so it rains for hours, not minutes' -ForegroundColor DarkGray
        Write-Host '   (once on, it stays until the game is restarted)' -ForegroundColor DarkGray
        Write-Host '   Y for yes, N or Enter for no: ' -ForegroundColor Gray -NoNewline
        while ($true) {
            $k = [Console]::ReadKey($true)
            if ($k.Key -eq 'Y') { $Wetter = [switch]$true; break }
            if ($k.Key -eq 'Enter' -or $k.Key -eq 'N') { break }
        }
        Write-Host $(if ($Wetter) { 'yes' } else { 'no' }) -ForegroundColor White
    }
}
if ($Launch -and (Test-Path $Launch -PathType Container)) {
    # A folder: the layer's own launcher in it. Forks name it play.cmd, series-x.cmd, series-s.cmd...;
    # the tool .cmd files beside them (configure, fix-gpu, nvidia-profile...) are not launchers.
    $found = @(Get-ChildItem $Launch -Filter *.cmd | ? { $_.Name -notmatch 'rain-fix|weather|config|fix-gpu|nvidia|cache|setup|install|uninstall|update|profile' } |
        Sort-Object { if ($_.BaseName -eq 'play') { 0 } elseif ($_.BaseName -match 'series-?x') { 1 } else { 2 } }, Name)
    if ($found.Count -eq 0) { Write-Host "   no game launcher (.cmd) found in $Launch" -ForegroundColor Red; exit 1 }
    $Launch = $found[0].FullName
    if ($found.Count -gt 1) {
        Write-Host ''
        Write-Host '   Start the game with:' -ForegroundColor Gray
        for ($i = 0; $i -lt [Math]::Min(9, $found.Count); $i++) {
            Write-Host ('    {0}  ' -f ($i + 1)) -ForegroundColor Yellow -NoNewline
            Write-Host $found[$i].Name -ForegroundColor White -NoNewline
            if ($i -eq 0) { Write-Host '   (default)' -ForegroundColor Cyan } else { Write-Host '' }
        }
        Write-Host "   Press 1-$([Math]::Min(9, $found.Count)), or Enter for $($found[0].Name): " -ForegroundColor Gray -NoNewline
        while ($true) {
            $k = [Console]::ReadKey($true)
            if ($k.Key -eq 'Enter') { break }
            $n = [int][string]$k.KeyChar - 1
            if ($k.KeyChar -match '[1-9]' -and $n -lt $found.Count) { $Launch = $found[$n].FullName; break }
        }
        Write-Host (Split-Path -Leaf $Launch) -ForegroundColor White
    }
}
if ($Launch) { Start-Process -FilePath $Launch -WorkingDirectory (Split-Path -Parent $Launch) }   # in its own window

$kinds = @{
    'f5a87b65' = 'kindA'; '36a83d84' = 'clear'; '614a1f91' = 'sunny'; '2547e9ac' = 'mist'; 'ae737644' = 'foggy'
    '7e854040' = 'scattered'; '30fdaf5c' = 'clouds'; 'd978b73f' = 'kindB'; 'bb898d2d' = 'overcast'; 'e7722212' = 'kindC'
    '54a69840' = 'RAIN'; '7d710bf6' = 'HEAVYRAIN'; 'e72679d5' = 'SHOWER'; '995c7f44' = 'DRIZZLE'; 'b677829f' = 'thunder'
    '606dfa69' = 'thunderlightning'; '7c1c4a13' = 'THUNDERSTORM'; '6515d1fa' = 'TROPICALSTORM'; '320d0951' = 'HURRICANE'
}

# Kind (name hash at the record [+0x30] points to) -> the base type whose preset rains like it.
$rainy = @{
    '54a69840' = 8    # rain          -> rain 0.6
    '7d710bf6' = 10   # heavyrain     -> thunderstorm's 1.0
    'e72679d5' = 12   # shower        -> shower 0.2
    '995c7f44' = 7    # drizzle       -> drizzle 0.4
    '7c1c4a13' = 10   # thunderstorm  -> thunderstorm 1.0
    '6515d1fa' = 11   # tropicalstorm -> hurricane's 0.8
}

Add-Type @"
using System; using System.Runtime.InteropServices;
public static class Mem {
  [DllImport("kernel32")] public static extern IntPtr OpenProcess(int a, bool i, int pid);
  [DllImport("kernel32")] public static extern bool ReadProcessMemory(IntPtr h, IntPtr a, byte[] b, IntPtr n, out IntPtr r);
  [DllImport("kernel32")] public static extern bool WriteProcessMemory(IntPtr h, IntPtr a, byte[] b, IntPtr n, out IntPtr w);
  [StructLayout(LayoutKind.Sequential)] public struct MBI { public IntPtr Base, AllocBase; public uint AllocProtect; public IntPtr Size; public uint State, Protect, Type; }
  [DllImport("kernel32")] public static extern IntPtr VirtualQueryEx(IntPtr h, IntPtr a, out MBI m, IntPtr len);
  public static byte[] Read(IntPtr h, long a, int n) { var b = new byte[n]; IntPtr r; return ReadProcessMemory(h, (IntPtr)a, b, (IntPtr)n, out r) ? b : null; }
  public static bool Write(IntPtr h, long a, byte[] b) { IntPtr w; return WriteProcessMemory(h, (IntPtr)a, b, (IntPtr)b.Length, out w); }
  // Where the bytes `sig` are, in executable memory; -1 if nowhere.
  public static long Find(IntPtr h, byte[] sig) {
    long a = 0x10000; MBI m;
    while (VirtualQueryEx(h, (IntPtr)a, out m, (IntPtr)Marshal.SizeOf(typeof(MBI))) != IntPtr.Zero) {
      long size = (long)m.Size; if (size <= 0) break;
      if (m.State == 0x1000 && (m.Protect & 0xF0) != 0 && (m.Protect & 0x100) == 0) {
        for (long o = 0; o < size; o += 0x4000000) {
          int n = (int)Math.Min(0x4000000 + sig.Length, size - o); var b = Read(h, (long)m.Base + o, n); if (b == null) continue;
          for (int i = 0; i + sig.Length <= b.Length; i++) { int j = 0; while (j < sig.Length && b[i + j] == sig[j]) j++; if (j == sig.Length) return (long)m.Base + o + i; }
        }
      }
      a = (long)m.Base + size;
    }
    return -1;
  }
}
"@

# Started before the game is fine: it waits for it.
$p = $null
while (-not ($p = Get-Process $Process -ErrorAction SilentlyContinue | Select-Object -First 1)) {
    Write-Host "waiting for $Process.exe (start the game; a fork's exe of another name: -Process <name>)..."
    Start-Sleep -Seconds 5
}
$h = [Mem]::OpenProcess(0x0438, $false, $p.Id)   # query, read, write, operation
if ($h -eq [IntPtr]::Zero) { throw "cannot open $Process.exe (run this from the same user)" }

# The first bytes of the game's force-weather function (0x142370DB0): where they are gives where the game is loaded.
$sig = [byte[]](0x89,0x0D,0x32,0x54,0x7D,0x08,0x89,0x15,0x30,0x54,0x7D,0x08,0xC5,0xFA,0x11,0x15,0x2C,0x54,0x7D,0x08)
$want = 0x142370DB0
$at = [Mem]::Read($h, $want, $sig.Length)
$d = 0
if (-not $at -or [BitConverter]::ToString($at) -ne [BitConverter]::ToString($sig)) {
    # Just after the layer starts the game may not be loaded yet: look again for two minutes.
    for ($try = 0; ; $try++) {
        Write-Host 'looking for the game in memory...'
        $f = [Mem]::Find($h, $sig)
        if ($f -ge 0) { break }
        if ($try -ge 12 -or $p.HasExited) { throw 'weather code not found: not game build 1.0.2.1 (nothing was changed)' }
        Start-Sleep -Seconds 10; $p.Refresh()
    }
    $d = $f - $want
}
Write-Host ('game base delta: 0x{0:X}' -f $d)

function I32($a) { $b = [Mem]::Read($h, $a + $d, 4); if ($null -ne $b) { [BitConverter]::ToInt32($b, 0) } else { 'n/a' } }
function F32($a) { $b = [Mem]::Read($h, $a + $d, 4); if ($null -ne $b) { [Math]::Round([BitConverter]::ToSingle($b, 0), 3) } else { 'n/a' } }
function U8($a)  { $b = [Mem]::Read($h, $a + $d, 1); if ($null -ne $b) { $b[0] } else { 'n/a' } }
function I64($a) { $b = [Mem]::Read($h, $a + $d, 8); if ($null -ne $b) { [BitConverter]::ToInt64($b, 0) } else { 0 } }

$log = Join-Path $PSScriptRoot 'weather-probe.log'
# Every message goes to the log; on the screen it scrolls, or with -Dashboard joins its recent list.
# -LogOnly: for the log alone (the details the dashboard shows its own way).
$script:events = New-Object Collections.Generic.List[string]
function Say($t, [switch]$LogOnly) {
    $line = "$(Get-Date -Format HH:mm:ss) $t"
    Add-Content $log $line
    if ($LogOnly) { return }
    if ($Dashboard -and $script:drawing) { $script:events.Add($line); if ($script:events.Count -gt 6) { $script:events.RemoveAt(0) } }
    else { Write-Host $line }
}

# The weather types are loaded with the world: until then there is nothing to read.
while (-not ((I32 0x14AB45E80) -gt 0)) {
    if ($p.HasExited) { return }
    Write-Host 'waiting for the world to load...'; Start-Sleep -Seconds 5; $p.Refresh()
}

Say "weather types: $(I32 0x14AB45E80), table at 0x$('{0:X}' -f (I64 0x14AB45EB8)); season: $Season"

function Abs64($a) { $b = [Mem]::Read($h, $a, 8); if ($null -ne $b) { [BitConverter]::ToInt64($b, 0) } else { 0 } }
function RainOf($preset) { $b = [Mem]::Read($h, $preset + 0x18, 4); if ($null -ne $b) { [BitConverter]::ToSingle($b, 0) } else { -1 } }

# Points every rainy-kind type at its kind's rainy preset; returns how many it changed.
function Repair {
    $n = I32 0x14AB45E80; $t = I64 0x14AB45EB8
    if (-not ($n -gt 17) -or -not $t) { return 0 }
    $changed = 0
    for ($i = 17; $i -lt $n; $i++) {
        $rec = Abs64 ($t + $i * 0x38 + 0x30); if (-not $rec) { continue }
        $kb = [Mem]::Read($h, $rec, 4); if ($null -eq $kb) { continue }
        $kind = '{0:x8}' -f [BitConverter]::ToUInt32($kb, 0)
        if (-not $rainy.ContainsKey($kind)) { continue }
        $at = $t + $i * 0x38 + 0x28
        $now = Abs64 $at
        if ((RainOf $now) -gt 0) { continue }                     # rains already
        $want = Abs64 ($t + $rainy[$kind] * 0x38 + 0x28)
        if (-not ((RainOf $want) -gt 0)) { Say "preset of type $($rainy[$kind]) does not rain: not this build's layout, nothing changed"; return -1 }
        if ([Mem]::Write($h, $at, [BitConverter]::GetBytes([long]$want))) { $changed++ }
    }
    $changed
}

function U16Abs($a) { $b = [Mem]::Read($h, $a, 2); if ($null -ne $b) { [BitConverter]::ToUInt16($b, 0) } else { 0 } }
function U32Abs($a) { $b = [Mem]::Read($h, $a, 4); if ($null -ne $b) { [BitConverter]::ToUInt32($b, 0) } else { 0 } }
function KindOf($type) {
    $rec = Abs64 ((I64 0x14AB45EB8) + $type * 0x38 + 0x30)
    if (-not $rec) { return "t$type" }
    $k = '{0:x8}' -f (U32Abs $rec)
    if ($kinds.ContainsKey($k)) { $kinds[$k] } else { $k }
}

if ($Schedule) {
    $plans = I64 0x14AB46528; $planN = U16Abs (0x14AB46530 + $d)
    $regs = I64 0x14AB46538; $regN = U16Abs (0x14AB46540 + $d)
    Say ("schedule: now region {0} sub {1} day {2}; {3} regions, {4} day plans" -f (I32 0x14AB46548), (I32 0x14AB4654C), (I32 0x14AB46550), $regN, $planN)
    for ($r = 0; $r -lt [Math]::Min($regN, 16); $r++) {
        $subs = Abs64 ($regs + $r * 24 + 8); $subN = U16Abs ($regs + $r * 24 + 0x10)
        Say ("region {0}: {1} sub-lists, header {2}" -f $r, $subN, [BitConverter]::ToString([Mem]::Read($h, $regs + $r * 24, 24)))
        for ($s = 0; $s -lt [Math]::Min($subN, 32); $s++) {
            $sub = $subs + $s * 40
            $list = Abs64 ($sub + 8); $days = U16Abs ($sub + 0x10)
            $wet = 0; $lines = @()
            for ($i = 0; $i -lt [Math]::Min($days, 512); $i++) {
                $plan = $plans + (U32Abs ($list + $i * 4)) * 80
                $ty = Abs64 ($plan + 0x20); $hr = Abs64 ($plan + 0x30); $n = U16Abs ($plan + 0x38)
                $steps = @()
                for ($j = 0; $j -lt [Math]::Min($n, 48); $j++) {
                    $k = KindOf (U32Abs ($ty + $j * 4))
                    $steps += ('{0:N1} {1}' -f [BitConverter]::ToSingle([Mem]::Read($h, $hr + $j * 4, 4), 0), $k)
                }
                $line = $steps -join ' > '
                if ($line -cmatch '[A-Z]{4,}') { $wet++ }
                $lines += "      day $i (plan $(U32Abs ($list + $i * 4))): $line"
            }
            Say ("  sub {0} (hash {1:x8}): {2} days, {3} with rain" -f $s, (U32Abs ($sub + 4)), $days, $wet)
            foreach ($l in $lines) { Say $l }
        }
    }
}

if ($Fix) {
    Say "fix: $(Repair) rainy weather types given their rain"
    if ($Rain) {
        $t = I64 0x14AB45EB8; $n = I32 0x14AB45E80
        $pick = -1
        for ($i = 17; $i -lt $n -and $pick -lt 0; $i++) {
            $rec = Abs64 ($t + $i * 0x38 + 0x30)
            if ($rec -and ('{0:x8}' -f [BitConverter]::ToUInt32([Mem]::Read($h, $rec, 4), 0)) -eq '54a69840') { $pick = $i }
        }
        if ($pick -ge 0) {
            # As the trainer's direct weather write: both ends of the blend this type, held.
            [void][Mem]::Write($h, 0x14AB46190 + $d, [BitConverter]::GetBytes([int]$pick))
            [void][Mem]::Write($h, 0x14AB46194 + $d, [BitConverter]::GetBytes([int]$pick))
            [void][Mem]::Write($h, 0x14AB46198 + $d, [BitConverter]::GetBytes([single]0))
            [void][Mem]::Write($h, 0x14AB461D0 + $d, [byte[]](1))
            Say "rain: weather type $pick held (run again with -Release to let the cycle go on)"
        }
    }
}

# The season index wanted now: the one named, the in-game month's, or -1 (the game's own).
function WantedSeason {
    if ($Season -eq 'game') { return -1 }
    if ($Season -eq 'calendar') {
        $month = I32 (0x14AB5CDC0 + 8)   # 0 = January
        if (-not ($month -is [int]) -or $month -lt 0 -or $month -gt 11) { return -1 }
        return [int][Math]::Floor((($month + 1) % 12) / 3)   # Dec-Feb 0 winter, Mar-May 1, Jun-Aug 2, Sep-Nov 3
    }
    $seasons.IndexOf($Season)
}

# Sets the season wanted if another holds; a loaded save or a story script sets its own again,
# so Tick calls this every time it looks.
function SetSeason {
    $want = WantedSeason
    $was = I32 0x14AB46548
    if ($want -lt 0 -or $was -eq $want) { return }
    $regs = I64 0x14AB46538
    # Check the seasons are where this build keeps them: the name hash of the one asked for.
    $hashes = @('3eac282a', '6a4fdbc9', '91f6d955', '6c51f409')
    if (('{0:x8}' -f (U32Abs ($regs + $want * 24))) -ne $hashes[$want]) {
        if (-not $script:seasonWarned) { Say "season: $($seasons[$want]) not found where expected; nothing changed"; $script:seasonWarned = $true }
        return
    }
    $subs = U16Abs ($regs + $want * 24 + 0x10)
    if (-not ((I32 0x14AB4654C) -lt $subs)) { [void][Mem]::Write($h, 0x14AB4654C + $d, [BitConverter]::GetBytes([int]0)) }
    [void][Mem]::Write($h, 0x14AB46548 + $d, [BitConverter]::GetBytes([int]$want))
    Say "season: $($seasons[$want]) (was $($seasons[$was]))"
}
SetSeason

if ($Release) {
    # What the game's own clear-override function (0x142370E70) resets: the lock and both overrides.
    [void][Mem]::Write($h, 0x14AB461D0 + $d, [byte[]](0))
    [void][Mem]::Write($h, 0x14AB461CC + $d, [BitConverter]::GetBytes([int]-1))
    [void][Mem]::Write($h, 0x14AB46418 + $d, [BitConverter]::GetBytes([int]-1))
    Say 'released: lock 0, script override -1, persist override -1'
}

# The precipitation preset of a weather type, and how much it rains.
function PresetOf($type) { Abs64 ((I64 0x14AB45EB8) + $type * 0x38 + 0x28) }
function RainOfType($type) { RainOf (PresetOf $type) }

# A day plan's steps, [minute of the day, kind, type, rain]: plan times are parts of a day
# (0x1415812E0: hours / 24). Day $day of the current season's list; it wraps at the list's length.
function Plan($day) {
    $r = I32 0x14AB46548; $s = I32 0x14AB4654C
    $sub = (Abs64 ((I64 0x14AB46538) + $r * 24 + 8)) + $s * 40
    $days = U16Abs ($sub + 0x10); if (-not $days) { return @() }
    $plan = (I64 0x14AB46528) + (U32Abs ((Abs64 ($sub + 8)) + ($day % $days) * 4)) * 80
    $ty = Abs64 ($plan + 0x20); $hr = Abs64 ($plan + 0x30); $n = U16Abs ($plan + 0x38)
    for ($j = 0; $j -lt [Math]::Min($n, 48); $j++) {
        $t = U32Abs ($ty + $j * 4)
        $b = [Mem]::Read($h, $hr + $j * 4, 4)
        $m = if ($null -ne $b) { [int]([BitConverter]::ToSingle($b, 0) * 1440) } else { 0 }
        ,@($m, (KindOf $t), $t, (RainOfType $t))
    }
}
function Hm($m) { '{0:00}:{1:00}' -f [Math]::Floor($m / 60), ($m % 60) }
function Season { @('winter', 'spring', 'summer', 'autumn')[(I32 0x14AB46548)] }

function Today {
    $day = I32 0x14AB46550
    "today ($(Season) list $(I32 0x14AB4654C) day $day): $((Plan $day | % { "$(Hm $_[0]) $($_[1])" }) -join ' > ')"
}

# Spreads each rain step of every day plan onto its cloudy neighbours; returns how many steps it changed.
function Wetten {
    $plans = I64 0x14AB46528; $planN = U16Abs (0x14AB46530 + $d)
    $done = @{}; $changed = 0
    for ($i = 0; $i -lt [Math]::Min($planN, 1024); $i++) {
        $ty = Abs64 ($plans + $i * 80 + 0x20); $n = U16Abs ($plans + $i * 80 + 0x38)
        if (-not $ty -or $done.ContainsKey($ty)) { continue }   # plans can share their step arrays
        $done[$ty] = $true
        $types = for ($j = 0; $j -lt [Math]::Min($n, 64); $j++) { U32Abs ($ty + $j * 4) }
        $names = foreach ($t in $types) { KindOf $t }
        for ($j = 0; $j -lt $types.Count; $j++) {
            # Rain kinds are the upper-case names (HURRICANE left as it is).
            if ($names[$j] -cnotmatch '^(RAIN|HEAVYRAIN|SHOWER|DRIZZLE|THUNDERSTORM|TROPICALSTORM)$') { continue }
            foreach ($k in ($j - 1), ($j + 1)) {
                if ($k -lt 0 -or $k -ge $types.Count) { continue }
                # From the names as read, not as written: rain spreads one step, not along the plan.
                if ($names[$k] -notin 'overcast', 'clouds', 'kindB', 'kindC') { continue }
                if ([Mem]::Write($h, $ty + $k * 4, [BitConverter]::GetBytes([uint32]$types[$j]))) { $changed++ }
            }
        }
    }
    $changed
}

# ---- the dashboard: drawn in place in this window, each second ----

function Strength($r) {
    if ($r -le 0) { 'dry' } elseif ($r -lt 0.3) { 'light rain' } elseif ($r -lt 0.7) { 'rain' } else { 'heavy rain' }
}
function Bar($value, $width) {
    $n = [int][Math]::Round([Math]::Max(0, [Math]::Min(1, $value)) * $width)
    ('█' * $n) + ('░' * ($width - $n))
}
function Pretty($kind) {
    # The rainy kinds are upper case in the log; on screen they read as words, as the others.
    switch -CaseSensitive ($kind) {
        'kindA' { 'haze' }
        'kindB' { 'heavy clouds' }
        'kindC' { 'grey sky' }
        default { $kind.ToLower() }
    }
}

$script:rows = 0
# Writes the dashboard's lines, each a list of @(text, colour), over the last ones.
function Paint($lines) {
    $size = "$([Console]::WindowWidth)x$([Console]::WindowHeight)"
    if ($size -ne $script:size) { Clear-Host; $script:size = $size; $script:rows = 0 }
    $w = [Math]::Max(20, [Console]::WindowWidth - 1)
    $fit = [Math]::Min([Console]::WindowHeight, [Console]::BufferHeight) - 1
    for ($i = 0; $i -lt [Math]::Min($fit, [Math]::Max($lines.Count, $script:rows)); $i++) {
        [Console]::SetCursorPosition(0, $i)
        $used = 0
        if ($i -lt $lines.Count) {
            foreach ($seg in $lines[$i]) {
                $t = [string]$seg[0]; if ($used + $t.Length -gt $w) { $t = $t.Substring(0, [Math]::Max(0, $w - $used)) }
                Write-Host $t -ForegroundColor $seg[1] -NoNewline; $used += $t.Length
            }
        }
        Write-Host (' ' * ($w - $used)) -NoNewline
    }
    $script:rows = [Math]::Min($fit, $lines.Count)
}

function Draw {
    $day = I32 0x14AB46550
    $mNow = (I32 (0x14AB5CDC0 + 0x10)) * 60 + (I32 (0x14AB5CDC0 + 0x14))
    $month = I32 (0x14AB5CDC0 + 8)
    $now = I32 0x14AB46190; $next = I32 0x14AB46194; $blend = F32 0x14AB46198
    $rain = (RainOfType $now) * (1 - $blend) + (RainOfType $next) * $blend
    $today = @(Plan $day); $tomorrow = @(Plan ($day + 1))
    $nextRain = $today | ? { $_[0] -gt $mNow -and $_[3] -gt 0 } | Select -First 1
    $wait = if ($nextRain) { $nextRain[0] - $mNow } else { $null }
    $when = 'today'
    if (-not $nextRain) {
        $nextRain = $tomorrow | ? { $_[3] -gt 0 } | Select -First 1; $when = 'tomorrow'
        if ($nextRain) { $wait = 1440 - $mNow + $nextRain[0] }
    }
    $how = switch ($Season) { 'game' { "the game's own" } 'calendar' { 'follows the calendar' } default { 'kept' } }
    $months = 'Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec'

    $L = New-Object Collections.Generic.List[object]
    $rule = '─' * 74
    $L.Add(@(,@(" ┌$rule┐", 'DarkCyan')))
    $L.Add(@(@(' │  ', 'DarkCyan'), @('RAIN FIX', 'Cyan'), @(('   {0,-62}' -f 'weather for game build 1.0.2.1'), 'DarkGray'), @('│', 'DarkCyan')))
    $L.Add(@(,@(" └$rule┘", 'DarkCyan')))
    $L.Add(@())
    $L.Add(@(@('   Season   ', 'DarkGray'), @(('{0,-8}' -f (Season)), 'White'), @(" ($how)", 'DarkGray'),
             @('      Date ', 'DarkGray'), @(('{0} {1}' -f $months[[Math]::Max(0, [Math]::Min(11, [int]$month))], (I32 (0x14AB5CDC0 + 4))), 'White'),
             @('   Time ', 'DarkGray'), @((Hm $mNow), 'White')))
    $L.Add(@(@('   Weather  ', 'DarkGray'), @((Pretty (KindOf $now)), 'White'), @('  →  ', 'DarkGray'), @((Pretty (KindOf $next)), 'White'),
             @(('   {0} {1,3:P0}' -f (Bar $blend 10), $blend), 'DarkGray')))
    $rc = if ($rain -gt 0) { 'Cyan' } else { 'DarkGray' }
    $L.Add(@(@('   Rain     ', 'DarkGray'), @((Bar $rain 20), $rc), @(('  {0:N2}  ' -f $rain), $rc), @((Strength $rain), $rc),
             @($(if ((U8 0x14AB461D0) -eq 1) { '   weather held' } else { '' }), 'Yellow')))
    if ($nextRain) {
        $L.Add(@(@('   Next     ', 'DarkGray'), @(('{0} {1}' -f (Hm $nextRain[0]), (Pretty $nextRain[1])), 'Cyan'),
                 @((" $when, in {0}h {1:00}m   ({2})" -f [Math]::Floor($wait / 60), ($wait % 60), (Strength $nextRain[3])), 'DarkGray')))
    } else {
        $L.Add(@(@('   Next     ', 'DarkGray'), @('no rain today or tomorrow', 'DarkGray')))
    }
    $L.Add(@())
    $L.Add(@(@(('   {0,-37}' -f "TODAY · day $day"), 'Gray'), @("TOMORROW · day $($day + 1)", 'Gray')))
    $L.Add(@(,@("   $('─' * 33)    $('─' * 33)", 'DarkGray')))
    $passed = $true
    for ($i = 0; $i -lt [Math]::Max($today.Count, $tomorrow.Count); $i++) {
        $row = New-Object Collections.Generic.List[object]
        if ($i -lt $today.Count) {
            $st = $today[$i]
            $coming = $passed -and $st[0] -gt $mNow; if ($coming) { $passed = $false }
            $c = if ($coming) { 'Yellow' } elseif ($passed) { 'DarkGray' } elseif ($st[3] -gt 0) { 'Cyan' } else { 'Gray' }
            $row.Add(@($(if ($coming) { ' ► ' } else { '   ' }), 'Yellow'))
            $row.Add(@(('{0}  {1,-18}' -f (Hm $st[0]), (Pretty $st[1])), $c))
            $row.Add(@($(if ($st[3] -gt 0) { '≈ ' } else { '  ' }), $(if ($passed -and -not $coming) { 'DarkGray' } else { 'Cyan' })))
            $row.Add(@('         ', 'Gray'))
        } else { $row.Add(@((' ' * 37), 'Gray')) }
        if ($i -lt $tomorrow.Count) {
            $st = $tomorrow[$i]
            $row.Add(@(('{0}  {1,-18}' -f (Hm $st[0]), (Pretty $st[1])), $(if ($st[3] -gt 0) { 'Cyan' } else { 'Gray' })))
            $row.Add(@($(if ($st[3] -gt 0) { '≈' } else { '' }), 'Cyan'))
        }
        $L.Add($row.ToArray())
    }
    $L.Add(@())
    $L.Add(@(,@('   ► coming next   ≈ rains   grey: passed', 'DarkGray')))
    $L.Add(@())
    $L.Add(@(,@('   RECENT', 'Gray')))
    $room = [Math]::Max(0, [Console]::WindowHeight - 1 - $L.Count - 2)
    $shown = @($script:events | Select-Object -Last $room)
    foreach ($e in $shown) { $L.Add(@(,@("   $e", 'DarkGray'))) }
    $L.Add(@())
    $fx = @()
    if ($Fix) { $fx += 'rain fix on' }
    if ($Wetter -and $Fix) { $fx += 'longer rain on' }
    $L.Add(@(@(('   ' + ($fx -join ' · ')), 'DarkGreen'), @('      keep this window open; it stops when the game closes', 'DarkGray')))
    Paint $L
}

$script:last = ''; $script:lastDay = ''; $script:wetFor = 0
# One look at the game: re-applies the fixes where the game made its tables again, logs changes.
function Tick {
    SetSeason
    if ($Wetter -and $Fix -and (I64 0x14AB46528) -ne $script:wetFor) {
        $script:wetFor = I64 0x14AB46528
        # Once for these day plans, even across runs of this script: a second pass would spread the
        # rain a step further each time. The game process and where its plans are name them.
        $mark = Join-Path $env:TEMP ('weather-wetter-{0}-{1:x}.done' -f $p.Id, $script:wetFor)
        if (Test-Path $mark) { Say 'longer rain: already on for these day plans' }
        else { Say "longer rain: $(Wetten) cloudy steps next to rain made rain"; New-Item $mark -ItemType File -Force | Out-Null }
    }
    $today = Today
    if ($today -ne $script:lastDay) { Say $today -LogOnly; $script:lastDay = $today }
    $clock = '{0:00}:{1:00}' -f (I32 (0x14AB5CDC0 + 0x10)), (I32 (0x14AB5CDC0 + 0x14))
    $now = I32 0x14AB46190; $next = I32 0x14AB46194
    $s = "now {0} ({1}) next {2} ({3}) blend {4} | lock {5} override {6} persist {7} off {8} | region {9}/{10}" -f `
        $now, (KindOf $now), $next, (KindOf $next), (F32 0x14AB46198), (U8 0x14AB461D0), (I32 0x14AB461CC),
        (I32 0x14AB46418), (I32 0x14751B110), (I32 0x14AB46548), (I32 0x14AB4654C)
    # Log on change, ignoring the blend's steady creep; with the game's clock.
    $key = $s -replace 'blend [^|]*\|', '|'
    if ($key -ne $script:last) {
        Say "[$clock] $s" -LogOnly
        if ($Dashboard) { Say "[$clock] weather: $(Pretty (KindOf $now)) → $(Pretty (KindOf $next))" }
        $script:last = $key
    }
    # The table is made again when the world loads again (a save, a mission restart): repair it again.
    if ($Fix) { $c = Repair; if ($c -gt 0) { Say "rain fix: $c rainy weather types given their rain" } }
}

if ($Dashboard) {
    [Console]::OutputEncoding = [Text.Encoding]::UTF8
    $host.UI.RawUI.WindowTitle = 'Rain fix'
    try { if ([Console]::WindowHeight -lt 44) { [Console]::BufferHeight = [Math]::Max([Console]::BufferHeight, 44); [Console]::WindowHeight = 44 } } catch {}
    Clear-Host; [Console]::CursorVisible = $false
    $script:drawing = $true
}
while (-not $p.HasExited) {
    try {
        Tick
        if ($Dashboard) { Draw }
    } catch {
        $m = "error: $($_.Exception.Message)"
        if ($m -ne $script:lastError) { Say $m; $script:lastError = $m }
    }
    Start-Sleep -Seconds $(if ($Dashboard) { 1 } else { $Seconds })
    $p.Refresh()
}
if ($Dashboard) { $script:drawing = $false; [Console]::CursorVisible = $true; [Console]::SetCursorPosition(0, $script:rows + 1) }
Say 'game closed'
