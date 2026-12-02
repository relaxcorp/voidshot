# Press key combinations through the OS input queue, the same path a real
# keyboard takes (so low-level hooks see them). Usage: sendkeys.ps1 F9 Ctrl+Alt+K Esc
# Keys carry their hardware scan codes like a real keyboard; prefix a chord
# with ~ to send it without (on-screen keyboards and macro tools do that).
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
  [DllImport("user32.dll")] public static extern uint MapVirtualKey(uint code, uint mapType);
  public static void Key(byte vk, bool up, bool withScan) {
    uint flags = up ? 2u : 0u;
    byte scan = 0;
    if (withScan) {
      uint sc = MapVirtualKey(vk, 4); // MAPVK_VK_TO_VSC_EX: 0xE0xx for extended keys
      scan = (byte)(sc & 0xFF);
      if ((sc & 0xFF00) == 0xE000) flags |= 1u; // KEYEVENTF_EXTENDEDKEY
    }
    keybd_event(vk, scan, flags, UIntPtr.Zero);
  }
  public static uint LastInput() { var i = new LASTINPUTINFO(); i.cbSize = 8; GetLastInputInfo(ref i); return i.dwTime; }
  public static uint ForegroundPid() { uint pid; GetWindowThreadProcessId(GetForegroundWindow(), out pid); return pid; }
}
"@
$vk = @{ Ctrl = 0x11; Shift = 0x10; Alt = 0x12; Win = 0x5B; Esc = 0x1B; Backspace = 0x08; PrintScreen = 0x2C; F8 = 0x77; F9 = 0x78; K = 0x4B; A = 0x41 }
foreach ($spec in $Chords) {
  $withScan = -not $spec.StartsWith("~")
  $chord = $spec.TrimStart("~")
  $fg = [Kbd]::ForegroundPid()
  $fgName = (Get-Process -Id $fg -ErrorAction SilentlyContinue).ProcessName
  $before = [Kbd]::LastInput()
  Start-Sleep -Milliseconds 30
  $keys = @($chord.Split("+") | ForEach-Object { $vk[$_] })
  foreach ($k in $keys) { [Kbd]::Key([byte]$k, $false, $withScan); Start-Sleep -Milliseconds 40 }
  [array]::Reverse($keys)
  foreach ($k in $keys) { [Kbd]::Key([byte]$k, $true, $withScan); Start-Sleep -Milliseconds 40 }
  $after = [Kbd]::LastInput()
  Write-Host "    [keys] $spec  foreground=$fgName($fg)  input registered=$($after -ne $before)"
  Start-Sleep -Milliseconds 200
}
