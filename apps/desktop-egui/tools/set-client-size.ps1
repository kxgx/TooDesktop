# 把指定 PID 的 Electron 主窗口客户区钉到物理 2000×1250（125% 下 = 1600×1000 CSS）。
# 用法：pwsh -File set-client-size.ps1 -TargetPid 12345 [-ClientW 2000] [-ClientH 1250]
param(
  [int]$TargetPid = 0,
  [int]$ClientW = 2000,
  [int]$ClientH = 1250
)
$src = @'
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;
public class Win {
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr h, IntPtr after, int x, int y, int cx, int cy, uint flags);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] public static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
  [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc cb, IntPtr l);
  [DllImport("user32.dll")] public static extern IntPtr GetParent(IntPtr h);
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int cmd);
  public delegate bool EnumProc(IntPtr h, IntPtr l);
  public struct RECT { public int Left, Top, Right, Bottom; }
  public static List<IntPtr> TopLevel(uint pid) {
    var list = new List<IntPtr>();
    EnumWindows((h, l) => {
      uint p; GetWindowThreadProcessId(h, out p);
      if (p == pid && IsWindowVisible(h) && GetParent(h) == IntPtr.Zero) {
        RECT r; GetWindowRect(h, out r);
        if (r.Right - r.Left > 200) list.Add(h);
      }
      return true;
    }, IntPtr.Zero);
    return list;
  }
}
'@
Add-Type -TypeDefinition $src
$hwnds = [Win]::TopLevel([uint32]$TargetPid)
if ($hwnds.Count -eq 0) { Write-Error "PID $TargetPid 没有可见顶层窗口"; exit 1 }
$h = $hwnds[0]
# 最大化窗口 SetWindowPos 无效：先还原（SW_RESTORE=9）。
[void][Win]::ShowWindow($h, 9)
Start-Sleep -Milliseconds 400
$wr = New-Object Win+RECT; [void][Win]::GetWindowRect($h, [ref]$wr)
$cr = New-Object Win+RECT; [void][Win]::GetClientRect($h, [ref]$cr)
$frameW = ($wr.Right - $wr.Left) - $cr.Right
$frameH = ($wr.Bottom - $wr.Top) - $cr.Bottom
$newW = $ClientW + $frameW
$newH = $ClientH + $frameH
$sb = New-Object System.Text.StringBuilder 256
[void][Win]::GetWindowText($h, $sb, 256)
Write-Host "HWND=$h title='$($sb.ToString())' rect=$($wr.Left),$($wr.Top),$($wr.Right),$($wr.Bottom) client=$($cr.Right)x$($cr.Bottom)"
[void][Win]::SetWindowPos($h, [IntPtr]::Zero, $wr.Left, $wr.Top, $newW, $newH, 0x0004 -bor 0x0010)
Start-Sleep -Milliseconds 600
$wr2 = New-Object Win+RECT; [void][Win]::GetWindowRect($h, [ref]$wr2)
$cr2 = New-Object Win+RECT; [void][Win]::GetClientRect($h, [ref]$cr2)
Write-Host "after: client=$($cr2.Right)x$($cr2.Bottom) window=$($wr2.Right - $wr2.Left)x$($wr2.Bottom - $wr2.Top)"
