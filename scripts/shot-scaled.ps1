# Screenshot the app at an emulated UI scale (1.5 = 150 percent, 2.0 = 200 percent) WITHOUT changing any Windows setting.
# The app reads MSM_UI_SCALE (egui pixels_per_point + window size scaled the same way).
# The window is a GPU surface (PrintWindow returns black), so the pixels are copied from the screen.
# Usage: powershell -NoProfile -ExecutionPolicy Bypass -File shot-scaled.ps1 -Scale 1.5 -Out C:\x\s150.png [-Exe path]
param([Parameter(Mandatory=$true)][double]$Scale, [Parameter(Mandatory=$true)][string]$Out, [string]$Exe = '')
$here = Split-Path -Parent $MyInvocation.MyCommand.Path
if (-not $Exe) { $Exe = Join-Path $here '..\build\MichStartupMaster.exe' }
# A stale LIB path (removed Visual Studio) makes Add-Type's compiler fail; this process only.
Remove-Item Env:\LIB -ErrorAction SilentlyContinue
Add-Type -AssemblyName System.Drawing
Add-Type @"
using System;
using System.Collections.Generic;
using System.Text;
using System.Runtime.InteropServices;
public class ScaledShot {
    [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
    [DllImport("user32.dll")] public static extern bool EnumWindows(EP cb, IntPtr lp);
    public delegate bool EP(IntPtr h, IntPtr lp);
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RC r);
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
    [StructLayout(LayoutKind.Sequential)] public struct RC { public int L, T, R, B; }
    public static List<IntPtr> Visible(uint pid) {
        var found = new List<IntPtr>();
        EnumWindows((h, l) => { uint p; GetWindowThreadProcessId(h, out p); RC r; if (p == pid && IsWindowVisible(h) && GetWindowRect(h, out r) && (r.R - r.L) > 200) found.Add(h); return true; }, IntPtr.Zero);
        return found;
    }
}
"@
[ScaledShot]::SetProcessDPIAware() | Out-Null
$env:MSM_UI_SCALE = [string]::Format([cultureinfo]::InvariantCulture, '{0}', $Scale)
$proc = Start-Process -FilePath $Exe -PassThru
$code = 3
try {
    $deadline = (Get-Date).AddSeconds(20); $hwnd = [IntPtr]::Zero
    do { Start-Sleep -Milliseconds 500; $proc.Refresh(); if ($proc.MainWindowHandle -ne [IntPtr]::Zero) { $rr = New-Object ScaledShot+RC; [ScaledShot]::GetWindowRect($proc.MainWindowHandle, [ref]$rr) | Out-Null; if (($rr.R - $rr.L) -gt 400) { $hwnd = $proc.MainWindowHandle } } } while ($hwnd -eq [IntPtr]::Zero -and (Get-Date) -lt $deadline)
    if ($hwnd -eq [IntPtr]::Zero) { Write-Host 'SHOT window-not-found'; exit 3 }
    Start-Sleep -Seconds 8
    [ScaledShot]::SetForegroundWindow($hwnd) | Out-Null
    Start-Sleep -Milliseconds 800
    $r = New-Object ScaledShot+RC
    [ScaledShot]::GetWindowRect($hwnd, [ref]$r) | Out-Null
    $w = $r.R - $r.L; $h = $r.B - $r.T
    # Retry until the copy has content (a GPU surface can copy as flat black before its first paint).
    for ($try = 0; $try -lt 5; $try++) {
        $bmp = New-Object System.Drawing.Bitmap $w, $h
        $g = [System.Drawing.Graphics]::FromImage($bmp)
        $g.CopyFromScreen($r.L, $r.T, 0, 0, (New-Object System.Drawing.Size $w, $h))
        $g.Dispose()
        $seen = @{}; for ($i = 0; $i -lt 400; $i++) { $seen[$bmp.GetPixel(($i * 97) % $w, ($i * 53) % $h).ToArgb()] = 1 }
        if ($seen.Count -gt 6) { break }
        $bmp.Dispose(); Start-Sleep -Seconds 2
    }
    $bmp.Save($Out, [System.Drawing.Imaging.ImageFormat]::Png); $bmp.Dispose()
    Write-Host "SHOT $Out ${w}x${h} scale=$Scale"
    $code = 0
} finally {
    # Stop ONLY the process this script started.
    if ($proc -and -not $proc.HasExited) { Stop-Process -Id $proc.Id -Force -ErrorAction SilentlyContinue }
    Remove-Item Env:\MSM_UI_SCALE -ErrorAction SilentlyContinue
}
exit $code
