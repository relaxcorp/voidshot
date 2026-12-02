# Press key combinations through the OS input queue, the same path a real
# keyboard takes (so low-level hooks see them). Usage: sendkeys.ps1 F9 Ctrl+Alt+K Esc
# Prints the foreground process and whether Windows registered the input.
param([Parameter(ValueFromRemainingArguments = $true)][string[]]$Chords)
Add-Type @"
using System;
using System.Runtime.InteropServices;
public static class Kbd {
  [StructLayout(LayoutKind.Sequential)] public struct LASTINPUTINFO { public uint cbSize; public uint dwTime; }
  [DllImport("user32.dll")] public static extern void keybd_event(byte vk, byte scan, uint flags, UIntPtr extra);
  [DllImport("user32.dll")] public static extern bool GetLastInputInfo(ref LASTINPUTINFO info);
  [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint pid);
  public static uint LastInput() { var i = new LASTINPUTINFO(); i.cbSize = 8; GetLastInputInfo(ref i); return i.dwTime; }
  public static uint ForegroundPid() { uint pid; GetWindowThreadProcessId(GetForegroundWindow(), out pid); return pid; }
}
"@
$vk = @{ Ctrl = 0x11; Shift = 0x10; Alt = 0x12; Win = 0x5B; Esc = 0x1B; Backspace = 0x08; PrintScreen = 0x2C; F9 = 0x78; K = 0x4B; A = 0x41 }
foreach ($chord in $Chords) {
  $fg = [Kbd]::ForegroundPid()
  $fgName = (Get-Process -Id $fg -ErrorAction SilentlyContinue).ProcessName
  $before = [Kbd]::LastInput()
  Start-Sleep -Milliseconds 30
  $keys = @($chord.Split("+") | ForEach-Object { $vk[$_] })
  foreach ($k in $keys) { [Kbd]::keybd_event([byte]$k, 0, 0, [UIntPtr]::Zero); Start-Sleep -Milliseconds 40 }
  [array]::Reverse($keys)
  foreach ($k in $keys) { [Kbd]::keybd_event([byte]$k, 0, 2, [UIntPtr]::Zero); Start-Sleep -Milliseconds 40 }
  $after = [Kbd]::LastInput()
  Write-Host "    [keys] $chord  foreground=$fgName($fg)  input registered=$($after -ne $before)"
  Start-Sleep -Milliseconds 200
}
