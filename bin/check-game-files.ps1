# Checks the game's files against the streaming errors of a run: for each compressed read that failed
# in the log ("dstorage: request failed: zlib ..."), whether some file of the game's folder holds a zlib
# stream at that offset that inflates. None anywhere: the game's files are damaged or incomplete there
# (the textures show as coloured noise); found: the files are fine and the failure is the layer's.
#
# Проверяет файлы игры по ошибкам стриминга в логе: для каждого упавшего сжатого чтения
# ("dstorage: request failed: zlib ...") ищет файл игры, где по этому смещению лежит рабочий поток zlib.
# Нигде не нашлось - файлы игры повреждены или скачаны не до конца (текстуры выглядят как цветной шум);
# нашлось - файлы в порядке, ошибка на стороне слоя.
#
#   powershell -NoProfile -ExecutionPolicy Bypass -File bin\check-game-files.ps1 [-Log logs\play.log] [-GameDir <folder>] [-Sample 200]
param([string]$Log, [string]$GameDir, [int]$Sample = 200)
$ErrorActionPreference = 'Stop'
$here = Split-Path -Parent $PSScriptRoot
if (-not $Log) { $Log = Join-Path $here 'logs\play.log' }
if (-not $GameDir) {
    $ini = Join-Path $here 'options.ini'
    if (Test-Path $ini) {
        $line = Get-Content $ini | Where-Object { $_ -match '^\s*game_dir\s*=' } | Select-Object -First 1
        if ($line) { $GameDir = ($line -replace '^\s*game_dir\s*=', '').Trim() }
    }
    if (-not $GameDir -and (Test-Path (Join-Path $here 'game-dir.txt'))) {
        $GameDir = (Get-Content (Join-Path $here 'game-dir.txt') -TotalCount 1).Trim()
    }
}
if (-not (Test-Path -LiteralPath $Log)) { throw "no log at $Log / нет лога" }
if (-not $GameDir -or -not (Test-Path -LiteralPath $GameDir)) { throw "the game's folder is not known: pass -GameDir / не известна папка игры: укажите -GameDir" }

$pattern = 'request failed: zlib options=0x1 offset=(\d+) source_size=(\d+) destination_size=(\d+)'
$seen = @{}
# The log's colours (ANSI escapes) sit between a field's name and its value.
$colours = [string][char]27 + '\[[0-9;]*m'
$rows = foreach ($l in [System.IO.File]::ReadLines((Resolve-Path -LiteralPath $Log))) {
    $m = [regex]::Match(($l -replace $colours, ''), $pattern)
    if (-not $m.Success) { continue }
    $key = $m.Groups[1].Value + ':' + $m.Groups[2].Value
    if ($seen.ContainsKey($key)) { continue }
    $seen[$key] = $true
    [pscustomobject]@{ off = [int64]$m.Groups[1].Value; src = [int]$m.Groups[2].Value; dst = [int]$m.Groups[3].Value }
}
$failedLines = (Select-String -LiteralPath $Log -Pattern 'dstorage: request failed' -SimpleMatch).Count
if (-not $rows) {
    "log: $Log"
    "no failed zlib reads in the log ($failedLines failed reads of other kinds) / в логе нет упавших zlib-чтений"
    exit 0
}
$step = [math]::Max(1, [math]::Floor($rows.Count / $Sample))
$pick = for ($i = 0; $i -lt $rows.Count; $i += $step) { $rows[$i] }

Add-Type -AssemblyName System.IO.Compression
$files = Get-ChildItem -LiteralPath $GameDir -Recurse -File | Where-Object { $_.Length -gt 64MB }
$streams = @{}
foreach ($f in $files) { $streams[$f.FullName] = [System.IO.File]::Open($f.FullName, 'Open', 'Read', 'ReadWrite') }

# Whether `buf` is a zlib stream that inflates to at most `dst` bytes.
function Test-Inflates([byte[]]$buf, [int]$dst) {
    if ($buf.Length -lt 2 -or $buf[0] -ne 0x78 -or ((([int]$buf[0]) * 256 + $buf[1]) % 31) -ne 0) { return $false }
    try {
        $ms = [System.IO.MemoryStream]::new($buf, 2, ($buf.Length - 2))
        $ds = [System.IO.Compression.DeflateStream]::new($ms, [System.IO.Compression.CompressionMode]::Decompress)
        $out = [byte[]]::new($dst + 1)
        $tot = 0
        while (($k = $ds.Read($out, $tot, $out.Length - $tot)) -gt 0) { $tot += $k; if ($tot -ge $out.Length) { break } }
        return ($tot -gt 0 -and $tot -le $dst)
    } catch { return $false }
}

$good = 0; $bad = 0; $zeros = 0
foreach ($r in $pick) {
    $found = $false
    $allZero = $true
    foreach ($f in $files) {
        if ($f.Length -lt $r.off + $r.src) { continue }
        $s = $streams[$f.FullName]
        $buf = [byte[]]::new($r.src)
        $s.Position = $r.off
        if ($s.Read($buf, 0, $r.src) -ne $r.src) { continue }
        if (Test-Inflates $buf $r.dst) { $found = $true; break }
    }
    if ($found) { $good++ } else { $bad++ }
}
foreach ($s in $streams.Values) { $s.Dispose() }

"log:        $Log ($failedLines failed reads, $($rows.Count) distinct zlib ones; $($pick.Count) checked)"
"game files: $GameDir"
"inflate fine in this folder / распаковываются из этой папки: $good"
"inflate nowhere / не распаковываются нигде:                    $bad"
if ($bad -gt 0 -and $good -eq 0) {
    'The game''s files are damaged or incomplete where it streams textures from: get them again or check them, then run again.'
    'Файлы игры повреждены или скачаны не до конца там, откуда грузятся текстуры: перекачайте или проверьте их и запустите снова.'
} elseif ($bad -eq 0) {
    'The files hold good data there: the failures are not the files'' fault. Send the log.'
    'Данные в файлах целые: ошибки не из-за файлов. Пришлите лог.'
} else {
    'Some places are damaged, some not: check the game''s files first.'
    'Часть мест повреждена, часть нет: сначала проверьте файлы игры.'
}
