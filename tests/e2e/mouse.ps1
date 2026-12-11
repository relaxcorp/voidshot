# Real mouse input through the OS: `mouse.ps1 click X Y` or `mouse.ps1 drag X1 Y1 X2 Y2`
# (screen pixels). Before acting, prints which window Windows would deliver
# the click at X Y to, so z-order problems (taskbar on top) show up.
param([string]$Action, [Parameter(ValueFromRemainingArguments = $true)][int[]]$Coords)
Add-Type @"
using System;
using System.Runtime.InteropServices;
using System.Text;
public static class Mouse {
  [StructLayout(LayoutKind.Sequential)] public struct POINT { public int X; public int Y; }
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] public static extern void mouse_event(uint f, int dx, int dy, uint d, UIntPtr e);
  [DllImport("user32.dll")] public static extern IntPtr WindowFromPoint(POINT p);
  [DllImport("user32.dll")] public static extern IntPtr GetAncestor(IntPtr h, uint flags);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetClassName(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
  public static string Under(int x, int y) {
    var p = new POINT { X = x, Y = y };
    var top = GetAncestor(WindowFromPoint(p), 2);
    var sb = new StringBuilder(256); GetClassName(top, sb, 256);
    uint pid; GetWindowThreadProcessId(top, out pid);
    return sb.ToString() + " pid " + pid;
  }
  public static void Down() { mouse_event(2, 0, 0, 0, UIntPtr.Zero); }
  public static void Up() { mouse_event(4, 0, 0, 0, UIntPtr.Zero); }
}
"@
$x = $Coords[0]; $y = $Coords[1]
$under = [Mouse]::Under($x, $y)
$name = (Get-Process -Id ($under.Split(" ")[-1]) -ErrorAction SilentlyContinue).ProcessName
Write-Host "    [mouse] $Action at $x,$y -> window $under ($name)"
[Mouse]::SetCursorPos($x, $y) | Out-Null; Start-Sleep -Milliseconds 60
[Mouse]::Down(); Start-Sleep -Milliseconds 60
if ($Action -eq "drag") {
  $x2 = $Coords[2]; $y2 = $Coords[3]
  for ($i = 1; $i -le 10; $i++) { [Mouse]::SetCursorPos($x + ($x2 - $x) * $i / 10, $y + ($y2 - $y) * $i / 10) | Out-Null; Start-Sleep -Milliseconds 20 }
}
[Mouse]::Up(); Start-Sleep -Milliseconds 150
