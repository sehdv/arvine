<#
Usage: ui-focus.ps1 -Image shot.png -Xs 100,500 [-YMin 28] [-YMax 52] [-Y 36] [-FocusColor 5c5c5c] [-IdleColor 2a2a2a]
For each x, scans rows YMin..YMax (the pane top border row shifts with the OS window frame)
and prints one line: x=focused if any row is FocusColor, else x=idle if any row is IdleColor,
else x=unknown(rrggbb), the lowercase hex of the pixel at row YMin. -Y, when given, scans only that row.
Defaults are theme.rs BORDER_FOCUS_HEX 0x5c5c5c and BORDER_HEX 0x2a2a2a.
Exit 0 always, except exit 2 when the image is missing, an x is outside the image, or YMin is below the image.
#>
param(
  [Parameter(Mandatory=$true)][string]$Image,
  [Parameter(Mandatory=$true)][string[]]$Xs,
  [int]$YMin = 28,
  [int]$YMax = 52,
  [int]$Y = -1,
  [string]$FocusColor = '5c5c5c',
  [string]$IdleColor = '2a2a2a',
  # the frosted theme lets the desktop bleed through, so screen pixels drift from theme.rs
  [int]$Tolerance = 12
)
function Test-Near($c, [string]$hex) {
  $n = [Convert]::ToInt32($hex, 16)
  [Math]::Abs($c.R - ($n -shr 16)) -le $Tolerance -and [Math]::Abs($c.G - (($n -shr 8) -band 255)) -le $Tolerance -and [Math]::Abs($c.B - ($n -band 255)) -le $Tolerance
}
if (-not (Test-Path -LiteralPath $Image)) { Write-Error "image not found: $Image"; exit 2 }
Add-Type -AssemblyName System.Drawing
$b = [System.Drawing.Bitmap]::FromFile((Resolve-Path -LiteralPath $Image).Path)
if ($Y -ge 0) { $YMin = $Y; $YMax = $Y }
if ($YMin -ge $b.Height) { $b.Dispose(); [Console]::Error.WriteLine("YMin outside image: $YMin"); exit 2 }
if ($YMax -ge $b.Height) { $YMax = $b.Height - 1 }
$f = $FocusColor.ToLower(); $i = $IdleColor.ToLower()
$o = @()
foreach ($x in (($Xs -join ',') -split ',')) {
  if ([int]$x -lt 0 -or [int]$x -ge $b.Width) { $b.Dispose(); [Console]::Error.WriteLine("x outside image: $x"); exit 2 }
  $hasF = $false; $hasI = $false; $first = $null
  for ($y = $YMin; $y -le $YMax; $y++) {
    $c = $b.GetPixel([int]$x, $y)
    $hex = '{0:x2}{1:x2}{2:x2}' -f $c.R, $c.G, $c.B
    if ($null -eq $first) { $first = $hex }
    if (Test-Near $c $f) { $hasF = $true; break }
    if (Test-Near $c $i) { $hasI = $true }
  }
  if ($hasF) { $s = 'focused' } elseif ($hasI) { $s = 'idle' } else { $s = "unknown($first)" }
  $o += "$x=$s"
}
$b.Dispose()
$o -join ' '
exit 0
