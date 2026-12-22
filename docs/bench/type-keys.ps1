# Types text into the arvine window of -TargetPid; refuses unless that window is in the foreground.
param([Parameter(Mandatory)][int]$TargetPid, [Parameter(Mandatory)][string]$Keys)
Add-Type -AssemblyName System.Windows.Forms
Add-Type @"
using System;using System.Runtime.InteropServices;
public class T{[DllImport("user32.dll")]public static extern bool SetForegroundWindow(IntPtr h);
[DllImport("user32.dll")]public static extern IntPtr GetForegroundWindow();
[DllImport("user32.dll")]public static extern int GetWindowThreadProcessId(IntPtr h,out int p);}
"@
$p = Get-Process -Id $TargetPid
[T]::SetForegroundWindow($p.MainWindowHandle) | Out-Null
Start-Sleep -Milliseconds 400
$fp = 0; [T]::GetWindowThreadProcessId([T]::GetForegroundWindow(), [ref]$fp) | Out-Null
if ($fp -ne $TargetPid) { "ABORT: foreground pid $fp is not $TargetPid"; exit 3 }
[System.Windows.Forms.SendKeys]::SendWait($Keys)
