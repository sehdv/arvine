<#
.SYNOPSIS
  Kill a arvine process and its whole process tree.
.PARAMETER TargetPid
  Process id to kill (mandatory). The process name must be exactly "arvine"
  (case-insensitive), otherwise nothing is killed and the exit code is 5.
.NOTES
  Prints "killed <pid>" or "not running". Exit 0 on either, 5 on a name mismatch.
  Usage: powershell -NoProfile -File scripts/ui/ui-kill.ps1 -TargetPid 1234
#>
param([Parameter(Mandatory = $true)][int]$TargetPid)

$proc = Get-Process -Id $TargetPid -ErrorAction SilentlyContinue
if (-not $proc) { Write-Output 'not running'; exit 0 }

# Safety: never kill a terminal or editor by mistake.
if ($proc.ProcessName -ine 'arvine') {
    Write-Error "refusing: pid $TargetPid is '$($proc.ProcessName)', not arvine"
    exit 5
}

# cmd.exe keeps MSYS from rewriting the /T /F flags.
& cmd.exe /c "taskkill /T /F /PID $TargetPid >nul 2>&1"
Write-Output "killed $TargetPid"
exit 0
