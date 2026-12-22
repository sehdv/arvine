<#
.SYNOPSIS
  Start arvine and print only its pid once the main window exists.
.PARAMETER Exe
  Path to arvine.exe (mandatory).
.PARAMETER ArvineHome
  Folder used as ARVINE_HOME for the child only; created if missing. Default: a new temp folder.
.PARAMETER Cwd
  Working directory of the child. Default: current directory.
.PARAMETER WaitSeconds
  Seconds to wait for a main window. Default 15.
.NOTES
  Exit 0 and pid on stdout; exit 2 if no window appeared in time. Never touches other arvine processes.
  Usage: .\ui-launch.ps1 -Exe target\release\arvine.exe
#>
param(
  [Parameter(Mandatory = $true)][string]$Exe,
  [string]$ArvineHome = '',
  [string]$Cwd = (Get-Location).Path,
  [int]$WaitSeconds = 15
)
$ErrorActionPreference = 'Stop'
if ($ArvineHome -eq '') { $ArvineHome = Join-Path ([IO.Path]::GetTempPath()) ('arvine-ui-' + [guid]::NewGuid().ToString('N')) }
New-Item -ItemType Directory -Force -Path $ArvineHome | Out-Null
$old = $env:ARVINE_HOME
$env:ARVINE_HOME = $ArvineHome
try { $proc = Start-Process -FilePath $Exe -WorkingDirectory $Cwd -PassThru }
finally { $env:ARVINE_HOME = $old }
$deadline = (Get-Date).AddSeconds($WaitSeconds)
while ((Get-Date) -lt $deadline) {
  $proc.Refresh()
  if ($proc.HasExited) { break }
  if ($proc.MainWindowHandle -ne 0) { Write-Output $proc.Id; exit 0 }
  Start-Sleep -Milliseconds 200
}
[Console]::Error.WriteLine("ui-launch: no arvine window within $WaitSeconds s (pid $($proc.Id))")
exit 2
