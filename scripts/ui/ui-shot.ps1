<#
Captures the window of a process to a PNG, without changing focus. Exit 3 and no file if another window covers it.
Usage: ui-shot.ps1 -TargetPid <pid> -Out <path.png>
  -TargetPid  process id whose MainWindowHandle is captured (mandatory)
  -Out        png path to write; the folder is created (mandatory)
Prints the output path.
#>
param(
  [Parameter(Mandatory=$true)][int]$TargetPid,
  [Parameter(Mandatory=$true)][string]$Out
)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
Add-Type @"
using System;using System.Runtime.InteropServices;
public class UiShotW{[DllImport("user32.dll")]public static extern bool GetWindowRect(IntPtr h,out RC r);
[DllImport("user32.dll")]public static extern IntPtr WindowFromPoint(PT p);
[DllImport("user32.dll")]public static extern int GetWindowThreadProcessId(IntPtr h,out int p);
[StructLayout(LayoutKind.Sequential)]public struct PT{public int X,Y;}
[DllImport("user32.dll")]public static extern bool IsIconic(IntPtr h);
[DllImport("user32.dll")]public static extern bool SetProcessDPIAware();
[DllImport("dwmapi.dll")]public static extern int DwmGetWindowAttribute(IntPtr h,int a,out RC r,int s);
[StructLayout(LayoutKind.Sequential)]public struct RC{public int L,T,Rt,B;}}
"@
[UiShotW]::SetProcessDPIAware() | Out-Null
$p = Get-Process -Id $TargetPid
$h = $p.MainWindowHandle
if ($h -eq [IntPtr]::Zero) { throw "pid $TargetPid has no main window" }
if ([UiShotW]::IsIconic($h)) { throw "window of pid $TargetPid is minimized" }
$wr = New-Object UiShotW+RC
if (-not [UiShotW]::GetWindowRect($h, [ref]$wr)) { throw 'GetWindowRect failed' }
# crop to the visible frame: GetWindowRect includes invisible borders
$r = $wr
$f = New-Object UiShotW+RC
if ([UiShotW]::DwmGetWindowAttribute($h, 9, [ref]$f, 16) -eq 0) { $f.L++; $f.T++; $f.Rt--; $f.B--; $r = $f }
$w = $r.Rt - $r.L; $ht = $r.B - $r.T
if ($w -le 0 -or $ht -le 0) { throw "empty window rect $w x $ht" }
$full = [System.IO.Path]::GetFullPath($Out)
$dir = Split-Path -Parent $full
if (-not (Test-Path $dir)) { New-Item -ItemType Directory -Path $dir -Force | Out-Null }
# screen pixels are the only true colours (PrintWindow shifts the glass backdrop), so refuse a covered window
# shortcut: a 20x20 grid probe, so a cover smaller than one cell can slip through
for ($i = 0; $i -lt 20; $i++) {
  for ($j = 0; $j -lt 20; $j++) {
    $pt = New-Object UiShotW+PT
    $pt.X = $r.L + [int](($w - 1) * $i / 19); $pt.Y = $r.T + [int](($ht - 1) * $j / 19)
    $op = 0
    [UiShotW]::GetWindowThreadProcessId([UiShotW]::WindowFromPoint($pt), [ref]$op) | Out-Null
    if ($op -ne $TargetPid) { [Console]::Error.WriteLine("ui-shot: window of pid $TargetPid is covered by pid $op, no shot taken"); exit 3 }
  }
}
$bmp = New-Object System.Drawing.Bitmap $w, $ht
$g = [System.Drawing.Graphics]::FromImage($bmp)
$g.CopyFromScreen($r.L, $r.T, 0, 0, $bmp.Size)
$bmp.Save($full, [System.Drawing.Imaging.ImageFormat]::Png)
$g.Dispose(); $bmp.Dispose()
$full
