<#
 ui-input.ps1: send mouse and keyboard input to the window of one process.
 Usage: powershell -File ui-input.ps1 -TargetPid <pid> -Actions "move 400 300;down;up;key ctrl+shift+d;type hello;wait 500"
 Params:
   -TargetPid  process id whose main window receives input (mandatory)
   -Actions    ';'-separated actions (so 'type' text cannot contain ';'):
     move X Y     window-relative cursor move (must lie inside the window, else exit 2), 12 smooth steps plus a 1px jiggle
     down | up    left mouse button
     wheel N      vertical wheel delta (120 = one notch); hwheel N = horizontal
     wait MS      sleep
     key CHORD    ctrl/shift/alt modifiers then one key joined by '+': a-z, 0-9,
                  enter, tab, esc, space, left, up, right, down (keybd_event)
     type TEXT    rest of the action, sent with SendKeys, metacharacters escaped
 Guard: the target window must be foreground (3 tries, 1 s apart) before any action
 and again before each key/type/down/up; otherwise prints "ABORT: foreground pid X is not Y"
 and exits 3 having sent nothing further.
#>
param([Parameter(Mandatory)][int]$TargetPid, [Parameter(Mandatory)][string]$Actions)
Add-Type -AssemblyName System.Windows.Forms
if (-not ('UiIn' -as [type])) {
Add-Type @"
using System;using System.Runtime.InteropServices;
public class UiIn{
[DllImport("user32.dll")]public static extern bool SetCursorPos(int x,int y);
[DllImport("user32.dll")]public static extern void mouse_event(uint f,int x,int y,int d,UIntPtr e);
[DllImport("user32.dll")]public static extern void keybd_event(byte v,byte s,uint f,UIntPtr e);
[DllImport("user32.dll")]public static extern bool GetWindowRect(IntPtr h,out RC r);
[DllImport("dwmapi.dll")]public static extern int DwmGetWindowAttribute(IntPtr h,int a,out RC r,int s);
[DllImport("user32.dll")]public static extern IntPtr WindowFromPoint(PT p);
[DllImport("user32.dll")]public static extern bool SetProcessDPIAware();
[DllImport("user32.dll")]public static extern bool SetForegroundWindow(IntPtr h);
[DllImport("user32.dll")]public static extern IntPtr GetForegroundWindow();
[DllImport("user32.dll")]public static extern int GetWindowThreadProcessId(IntPtr h,out int p);
[DllImport("user32.dll")]public static extern bool GetCursorPos(out PT p);
[StructLayout(LayoutKind.Sequential)]public struct RC{public int L,T,Rt,B;}
[StructLayout(LayoutKind.Sequential)]public struct PT{public int X,Y;}}
"@
}
[UiIn]::SetProcessDPIAware() | Out-Null
$p = Get-Process -Id $TargetPid
$z = [UIntPtr]::Zero

function Test-Foreground([int]$tries) {
  for ($n = 0; $n -lt $tries; $n++) {
    # keep an owned dialog of the target active: only raise the window when another process has focus
    $cur = 0
    [UiIn]::GetWindowThreadProcessId([UiIn]::GetForegroundWindow(), [ref]$cur) | Out-Null
    if ($cur -ne $TargetPid) { [UiIn]::SetForegroundWindow($p.MainWindowHandle) | Out-Null }
    Start-Sleep -Milliseconds 400
    $script:fp = 0
    [UiIn]::GetWindowThreadProcessId([UiIn]::GetForegroundWindow(), [ref]$script:fp) | Out-Null
    if ($script:fp -eq $TargetPid) { return $true }
    if ($n -lt $tries - 1) { Start-Sleep -Seconds 1 }
  }
  return $false
}
function Assert-Foreground([int]$tries) {
  if (-not (Test-Foreground $tries)) { "ABORT: foreground pid $($script:fp) is not $TargetPid"; exit 3 }
}

function Assert-CursorOnTarget {
  $c = New-Object UiIn+PT; [UiIn]::GetCursorPos([ref]$c) | Out-Null
  $cp = 0
  [UiIn]::GetWindowThreadProcessId([UiIn]::WindowFromPoint($c), [ref]$cp) | Out-Null
  if ($cp -ne $TargetPid) { "ABORT: window under cursor belongs to pid $cp, not $TargetPid"; exit 3 }
}

$vk = @{ enter = 0x0D; tab = 0x09; esc = 0x1B; space = 0x20; left = 0x25; up = 0x26; right = 0x27; down = 0x28 }
$mod = @{ ctrl = 0x11; shift = 0x10; alt = 0x12 }

Assert-Foreground 3
$r = New-Object UiIn+RC
[UiIn]::GetWindowRect($p.MainWindowHandle, [ref]$r) | Out-Null
# same origin as ui-shot, so shot pixels and move coordinates agree
$f = New-Object UiIn+RC
if ([UiIn]::DwmGetWindowAttribute($p.MainWindowHandle, 9, [ref]$f, 16) -eq 0) { $f.L++; $f.T++; $f.Rt--; $f.B--; $r = $f }

foreach ($a in ($Actions -split ';')) {
  $a = $a.Trim()
  if ($a -eq '') { continue }
  $t = $a -split ' '
  switch ($t[0]) {
    'move' {
      $tx = $r.L + [int]$t[1]; $ty = $r.T + [int]$t[2]
      if ([int]$t[1] -lt 0 -or [int]$t[2] -lt 0 -or $tx -ge $r.Rt -or $ty -ge $r.B) { "ERROR: move $($t[1]) $($t[2]) is outside the target window"; exit 2 }
      $c = New-Object UiIn+PT; [UiIn]::GetCursorPos([ref]$c) | Out-Null
      for ($i = 1; $i -le 12; $i++) {
        [UiIn]::SetCursorPos([int]($c.X + ($tx - $c.X) * $i / 12), [int]($c.Y + ($ty - $c.Y) * $i / 12)) | Out-Null
        [UiIn]::mouse_event(1, 1, 0, 0, $z); Start-Sleep -Milliseconds 25
      }
      [UiIn]::mouse_event(1, -1, 0, 0, $z); Start-Sleep -Milliseconds 150
    }
    'leave' {
      # hover only: just outside the left or right frame edge, never clicks there
      $ox = $r.L - 30; if ($ox -lt 0) { $ox = $r.Rt + 30 }
      [UiIn]::SetCursorPos($ox, [int](($r.T + $r.B) / 2)) | Out-Null
      [UiIn]::mouse_event(1, 1, 0, 0, $z); Start-Sleep -Milliseconds 300
    }
    'down'   { Assert-Foreground 3; Assert-CursorOnTarget; [UiIn]::mouse_event(2, 0, 0, 0, $z); Start-Sleep -Milliseconds 120 }
    'up'     { Assert-Foreground 3; [UiIn]::mouse_event(4, 0, 0, 0, $z); Start-Sleep -Milliseconds 150 }
    'dblclick' { Assert-Foreground 3; Assert-CursorOnTarget; foreach ($f in 2, 4, 2, 4) { [UiIn]::mouse_event($f, 0, 0, 0, $z); Start-Sleep -Milliseconds 60 } }
    'wheel'  { Assert-Foreground 3; Assert-CursorOnTarget; [UiIn]::mouse_event(0x800, 0, 0, [int]$t[1], $z); Start-Sleep -Milliseconds 250 }
    'hwheel' { Assert-Foreground 3; Assert-CursorOnTarget; [UiIn]::mouse_event(0x1000, 0, 0, [int]$t[1], $z); Start-Sleep -Milliseconds 250 }
    'wait'   { Start-Sleep -Milliseconds ([int]$t[1]) }
    'key' {
      Assert-Foreground 3
      $parts = $t[1].ToLower() -split '\+'
      $k = $parts[$parts.Count - 1]
      if ($vk.ContainsKey($k)) { $code = $vk[$k] }
      elseif ($k -match '^[a-z0-9]$') { $code = [int][char]$k.ToUpper() }
      else { "ERROR: unknown key '$k'"; exit 2 }
      $mods = @(); if ($parts.Count -gt 1) { $mods = $parts[0..($parts.Count - 2)] }
      foreach ($m in $mods) { if (-not $mod.ContainsKey($m)) { "ERROR: unknown modifier '$m'"; exit 2 } }
      foreach ($m in $mods) {
        [UiIn]::keybd_event([byte]$mod[$m], 0, 0, $z)
      }
      Start-Sleep -Milliseconds 80
      [UiIn]::keybd_event([byte]$code, 0, 0, $z); Start-Sleep -Milliseconds 80; [UiIn]::keybd_event([byte]$code, 0, 2, $z)
      foreach ($m in $mods) { [UiIn]::keybd_event([byte]$mod[$m], 0, 2, $z) }
      Start-Sleep -Milliseconds 300
    }
    'type' {
      Assert-Foreground 3
      $text = $a.Substring(4).TrimStart(' ')
      # SendKeys types letters with Caps Lock applied, so pre-invert them
      if ([System.Windows.Forms.Control]::IsKeyLocked('CapsLock')) {
        $text = -join ($text.ToCharArray() | ForEach-Object { if ([char]::IsUpper($_)) { [char]::ToLower($_) } else { [char]::ToUpper($_) } })
      }
      $esc = [regex]::Replace($text, '[+^%~(){}\[\]]', '{$0}')
      [System.Windows.Forms.SendKeys]::SendWait($esc)
    }
    default { "ERROR: unknown action '$($t[0])'"; exit 2 }
  }
}
