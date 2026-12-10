# Downloads the named sets of libraries (libraries.ps1: dlss, streamline, fsr) into bin\, for the
# launcher, which starts this hidden and reads its log: what is said goes to logs\libraries.log, and
# the exit code is 0 where every set named is whole after it, 1 otherwise.
#
#   get-libraries.ps1 -Names streamline,fsr
param([Parameter(Mandatory)][string[]]$Names)
$ErrorActionPreference = 'Stop'
$bin  = $PSScriptRoot
$here = Split-Path -Parent $bin
. (Join-Path $bin 'libraries.ps1')

$logs = Join-Path $here 'logs'
New-Item -ItemType Directory -Force $logs | Out-Null
$log = Join-Path $logs 'libraries.log'
Set-Content -LiteralPath $log -Value "libraries: $($Names -join ', ')" -Encoding UTF8
$say = { param($line) Add-Content -LiteralPath $log -Value $line -Encoding UTF8 }

$failed = 0
# A list as one argument ("streamline,fsr") is as its names.
$Names = @($Names | ForEach-Object { $_ -split ',' } | ForEach-Object { $_.Trim() } | Where-Object { $_ })
foreach ($s in Get-LibrarySets) {
    if ($s.name -notin $Names) { continue }
    & $say "$($s.what) from $($s.from)"
    try {
        Install-LibrarySet $bin $s $say
    } catch {
        & $say "FAILED $($s.name): $($_.Exception.Message)"
        $failed++
    }
}
exit $(if ($failed) { 1 } else { 0 })
