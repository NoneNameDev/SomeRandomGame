# Lightweight live int32 memory scanner for a running larp.exe process.
# Uses compiled C# P/Invoke (ReadProcessMemory / WriteProcessMemory) for fast scans (~1s).
# Usage: run .\bin\scan.ps1 while the title is running.

$ErrorActionPreference = 'Stop'

$csharp = @"
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;

public static class MemScan {
    const uint PROCESS_VM_READ = 0x0010;
    const uint PROCESS_VM_WRITE = 0x0020;
    const uint PROCESS_VM_OPERATION = 0x0008;
    const uint PROCESS_QUERY_INFORMATION = 0x0400;
    const uint MEM_COMMIT = 0x1000;
    const uint MEM_PRIVATE = 0x20000;
    const uint MEM_IMAGE = 0x1000000;
    const uint PAGE_READWRITE = 0x04;
    const uint PAGE_WRITECOPY = 0x08;
    const uint PAGE_GUARD = 0x100;
    const uint PAGE_NOCACHE = 0x200;
    const uint PAGE_WRITECOMBINE = 0x400;

    [StructLayout(LayoutKind.Sequential)]
    struct MEMORY_BASIC_INFORMATION {
        public IntPtr BaseAddress;
        public IntPtr AllocationBase;
        public uint AllocationProtect;
        public ushort PartitionId;
        public IntPtr RegionSize;
        public uint State;
        public uint Protect;
        public uint Type;
    }

    [DllImport("kernel32.dll", SetLastError = true)]
    public static extern IntPtr OpenProcess(uint access, bool inherit, int pid);

    [DllImport("kernel32.dll", SetLastError = true)]
    public static extern bool CloseHandle(IntPtr h);

    [DllImport("kernel32.dll", SetLastError = true)]
    static extern UIntPtr VirtualQueryEx(IntPtr h, IntPtr addr, out MEMORY_BASIC_INFORMATION mbi, UIntPtr size);

    [DllImport("kernel32.dll", SetLastError = true)]
    static extern bool ReadProcessMemory(IntPtr h, IntPtr addr, byte[] buf, int size, out IntPtr read);

    [DllImport("kernel32.dll", SetLastError = true)]
    static extern bool WriteProcessMemory(IntPtr h, IntPtr addr, byte[] buf, int size, out IntPtr written);

    [DllImport("kernel32.dll", SetLastError = true)]
    static extern bool VirtualProtectEx(IntPtr h, IntPtr addr, UIntPtr size, uint newProt, out uint oldProt);

    public static int LastErr = 0;

    public static IntPtr Open(int pid) {
        return OpenProcess(PROCESS_VM_READ | PROCESS_VM_WRITE | PROCESS_VM_OPERATION | PROCESS_QUERY_INFORMATION, false, pid);
    }

    public static ulong[] ScanInt32(IntPtr h, int target) {
        var hits = new List<ulong>(4096);
        byte b0 = (byte)(target & 0xFF);
        byte b1 = (byte)((target >> 8) & 0xFF);
        byte b2 = (byte)((target >> 16) & 0xFF);
        byte b3 = (byte)((target >> 24) & 0xFF);

        ulong addr = 0x10000;
        ulong maxAddr = 0x00007FFFFFFF0000UL;
        var mbiSize = (UIntPtr)Marshal.SizeOf(typeof(MEMORY_BASIC_INFORMATION));
        byte[] chunk = new byte[4 * 1024 * 1024];

        while (addr < maxAddr) {
            MEMORY_BASIC_INFORMATION mbi;
            if (VirtualQueryEx(h, (IntPtr)addr, out mbi, mbiSize) == UIntPtr.Zero) break;
            ulong rBase = (ulong)mbi.BaseAddress;
            ulong rSize = (ulong)mbi.RegionSize;
            if (rSize == 0) break;

            bool rw = (mbi.State == MEM_COMMIT)
                && (mbi.Type == MEM_PRIVATE || mbi.Type == MEM_IMAGE)
                && ((mbi.Protect & (PAGE_GUARD | PAGE_NOCACHE | PAGE_WRITECOMBINE)) == 0)
                && (((mbi.Protect & 0xFF) == PAGE_READWRITE) || ((mbi.Protect & 0xFF) == PAGE_WRITECOPY));

            if (rw && rSize <= 4096UL * 1024 * 1024) {
                ulong off = 0;
                while (off < rSize) {
                    int toRead = (int)Math.Min((ulong)chunk.Length, rSize - off);
                    IntPtr read;
                    if (ReadProcessMemory(h, (IntPtr)(rBase + off), chunk, toRead, out read)) {
                        int n = (int)read - 3;
                        for (int i = 0; i < n; i += 4) {
                            if (chunk[i] == b0 && chunk[i + 1] == b1 && chunk[i + 2] == b2 && chunk[i + 3] == b3) {
                                hits.Add(rBase + off + (ulong)i);
                                if (hits.Count >= 2000000) return hits.ToArray();
                            }
                        }
                    }
                    off += (ulong)toRead;
                }
            }

            ulong next = rBase + rSize;
            if (next <= addr) break;
            addr = next;
        }
        return hits.ToArray();
    }

    public static ulong[] FilterInt32(IntPtr h, ulong[] prev, int target) {
        var hits = new List<ulong>(Math.Min(prev.Length, 4096));
        byte[] buf = new byte[4];
        IntPtr read;
        for (int i = 0; i < prev.Length; i++) {
            if (ReadProcessMemory(h, (IntPtr)prev[i], buf, 4, out read) && (int)read == 4) {
                int v = BitConverter.ToInt32(buf, 0);
                if (v == target) hits.Add(prev[i]);
            }
        }
        return hits.ToArray();
    }

    public static int ReadInt32(IntPtr h, ulong addr, out bool ok) {
        byte[] buf = new byte[4];
        IntPtr read;
        ok = ReadProcessMemory(h, (IntPtr)addr, buf, 4, out read) && (int)read == 4;
        return ok ? BitConverter.ToInt32(buf, 0) : 0;
    }

    public static bool WriteInt32(IntPtr h, ulong addr, int value) {
        byte[] buf = BitConverter.GetBytes(value);
        IntPtr written;
        if (WriteProcessMemory(h, (IntPtr)addr, buf, 4, out written) && (int)written == 4) return true;
        uint oldProt;
        if (VirtualProtectEx(h, (IntPtr)addr, (UIntPtr)4, PAGE_READWRITE, out oldProt)) {
            bool ok = WriteProcessMemory(h, (IntPtr)addr, buf, 4, out written) && (int)written == 4;
            LastErr = ok ? 0 : Marshal.GetLastWin32Error();
            uint tmp;
            VirtualProtectEx(h, (IntPtr)addr, (UIntPtr)4, oldProt, out tmp);
            return ok;
        }
        LastErr = Marshal.GetLastWin32Error();
        return false;
    }
}
"@

if (-not ('MemScan' -as [type])) {
    Add-Type -TypeDefinition $csharp -Language CSharp
}

$proc = Get-Process -Name 'larp' -ErrorAction SilentlyContinue | Sort-Object WorkingSet64 -Descending | Select-Object -First 1
if (-not $proc) {
    Write-Host "larp.exe is not running. Start the game first, then run .\bin\scan.ps1" -ForegroundColor Yellow
    exit 1
}

$h = [MemScan]::Open($proc.Id)
if ($h -eq [IntPtr]::Zero) {
    Write-Host "Failed to open larp.exe (PID $($proc.Id)). Try running PowerShell as Administrator." -ForegroundColor Red
    exit 1
}

Write-Host "Attached to larp.exe (PID $($proc.Id))" -ForegroundColor Green
Write-Host "Commands:" -ForegroundColor Cyan
Write-Host "  new <value>          - First scan for int32 (e.g. 'new 5000' or 'new 1')"
Write-Host "  next <value>         - Filter previous results (e.g. 'next 4950' or 'next 2')"
Write-Host "  list                 - Show up to 30 current matches with live values"
Write-Host "  set <idx> <value>    - Write int32 to match #idx (e.g. 'set 0 0' or 'set 0 999999')"
Write-Host "  save <label>         - Save current matches to logs\scan_results.txt"
Write-Host "  quit                 - Exit"
Write-Host ""

[uint64[]]$matches = @()

try {
    while ($true) {
        $line = Read-Host "scan"
        if (-not $line) { continue }
        $parts = $line.Trim() -split '\s+'
        $cmd = $parts[0].ToLowerInvariant()

        switch ($cmd) {
            'quit' { break }
            'exit' { break }
            'new' {
                if ($parts.Length -lt 2) { Write-Host "Usage: new <int32>" -ForegroundColor Yellow; continue }
                $val = [int]$parts[1]
                $sw = [System.Diagnostics.Stopwatch]::StartNew()
                $matches = [MemScan]::ScanInt32($h, $val)
                $sw.Stop()
                Write-Host ("Found {0} matches for {1} in {2:F2}s" -f $matches.Length, $val, $sw.Elapsed.TotalSeconds) -ForegroundColor Green
            }
            'next' {
                if ($parts.Length -lt 2) { Write-Host "Usage: next <int32>" -ForegroundColor Yellow; continue }
                if ($matches.Length -eq 0) { Write-Host "Run 'new <val>' first." -ForegroundColor Yellow; continue }
                $val = [int]$parts[1]
                $matches = [MemScan]::FilterInt32($h, $matches, $val)
                Write-Host ("Remaining: {0} matches" -f $matches.Length) -ForegroundColor Green
                if ($matches.Length -le 20) {
                    for ($i = 0; $i -lt $matches.Length; $i++) {
                        $ok = $false
                        $cur = [MemScan]::ReadInt32($h, $matches[$i], [ref]$ok)
                        Write-Host ("  [{0}] 0x{1:X16} = {2}" -f $i, $matches[$i], $cur)
                    }
                }
            }
            'list' {
                $n = [Math]::Min($matches.Length, 30)
                Write-Host ("Showing {0} of {1} matches:" -f $n, $matches.Length)
                for ($i = 0; $i -lt $n; $i++) {
                    $ok = $false
                    $cur = [MemScan]::ReadInt32($h, $matches[$i], [ref]$ok)
                    Write-Host ("  [{0}] 0x{1:X16} = {2}" -f $i, $matches[$i], $cur)
                }
            }
            'set' {
                if ($parts.Length -lt 3) { Write-Host "Usage: set <index> <value>" -ForegroundColor Yellow; continue }
                $idx = [int]$parts[1]
                $val = [int]$parts[2]
                if ($idx -lt 0 -or $idx -ge $matches.Length) { Write-Host "Invalid index." -ForegroundColor Red; continue }
                $ok = [MemScan]::WriteInt32($h, $matches[$idx], $val)
                if ($ok) {
                    Write-Host ("Wrote {0} to 0x{1:X16}" -f $val, $matches[$idx]) -ForegroundColor Green
                } else {
                    Write-Host ("Write failed (Win32 error {0})." -f [MemScan]::LastErr) -ForegroundColor Red
                }
            }
            'save' {
                $label = if ($parts.Length -ge 2) { $parts[1] } else { 'result' }
                $outDir = Join-Path (Split-Path $PSScriptRoot -Parent) 'logs'
                New-Item -ItemType Directory -Force -Path $outDir | Out-Null
                $outFile = Join-Path $outDir 'scan_results.txt'
                $lines = @("=== $label ($(Get-Date -Format 'yyyy-MM-dd HH:mm:ss')) ===")
                $n = [Math]::Min($matches.Length, 50)
                for ($i = 0; $i -lt $n; $i++) {
                    $ok = $false
                    $cur = [MemScan]::ReadInt32($h, $matches[$i], [ref]$ok)
                    $lines += ("  [{0}] 0x{1:X16} = {2}" -f $i, $matches[$i], $cur)
                }
                Add-Content -Path $outFile -Value ($lines -join "`r`n")
                Write-Host "Saved to $outFile" -ForegroundColor Green
            }
            default {
                Write-Host "Unknown command: $cmd" -ForegroundColor Yellow
            }
        }
        if ($cmd -eq 'quit' -or $cmd -eq 'exit') { break }
    }
} finally {
    [MemScan]::CloseHandle($h) | Out-Null
}
