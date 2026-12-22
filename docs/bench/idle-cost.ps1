# Idle cost of a running arvine, as % of one core at the nominal clock, plus memory.
# Usage: powershell -File idle-cost.ps1 -ProcId <arvine pid> [-Secs 30]
# Metric: QueryProcessCycleTime (not quantised like process CPU time) over the sample window.
param([Parameter(Mandatory)][int]$ProcId, [int]$Secs = 30)
Add-Type @"
using System;using System.Runtime.InteropServices;
public class Q{[DllImport("kernel32.dll")]public static extern bool QueryProcessCycleTime(IntPtr h,out ulong c);
[DllImport("kernel32.dll")]public static extern IntPtr OpenProcess(uint a,bool i,int p);}
"@
$h = [Q]::OpenProcess(0x1000, $false, $ProcId)
$mhz = (Get-CimInstance Win32_Processor | Select-Object -First 1).MaxClockSpeed
[uint64]$a = 0; [Q]::QueryProcessCycleTime($h, [ref]$a) | Out-Null
Start-Sleep -Seconds $Secs
[uint64]$b = 0; [Q]::QueryProcessCycleTime($h, [ref]$b) | Out-Null
$p = Get-Process -Id $ProcId
$pct = (($b - $a) / $Secs) / ($mhz * 1e6) * 100
"{0:N2} % of one core at {1} MHz; private {2:N1} MB; working set {3:N1} MB; threads {4}" -f $pct, $mhz, ($p.PrivateMemorySize64 / 1MB), ($p.WorkingSet64 / 1MB), $p.Threads.Count
