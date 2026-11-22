# Read-only inspection: no desktop clicks, input hooks or window activation.
$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new()
Add-Type -AssemblyName UIAutomationClient
Add-Type -AssemblyName UIAutomationTypes
Add-Type @'
using System;
using System.Text;
using System.Runtime.InteropServices;
public static class TooEngineWindows {
  [StructLayout(LayoutKind.Sequential)] public struct IconId { public uint size; public IntPtr hwnd; public uint id; public Guid guid; }
  [StructLayout(LayoutKind.Sequential)] public struct Rect { public int left, top, right, bottom; }
  public delegate bool EnumProc(IntPtr hwnd, IntPtr param);
  [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc callback, IntPtr param);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr hwnd);
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint pid);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetWindowText(IntPtr hwnd, StringBuilder text, int length);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern IntPtr FindWindow(string className, string name);
  [DllImport("shell32.dll")] public static extern int Shell_NotifyIconGetRect(ref IconId icon, out Rect rect);
}
'@
$taskProcesses = @(Get-CimInstance Win32_Process | Where-Object { $_.Name -match '^Lively.*\.exe$' } | Select-Object ProcessId, Name, ExecutablePath)
$taskWindows = [System.Collections.Generic.List[object]]::new()
$taskRegisteredIcons = [System.Collections.Generic.List[object]]::new()
$taskCallback = [TooEngineWindows+EnumProc] {
  param($taskHandle, $taskParam)
  [uint32]$taskWindowPid = 0
  [void][TooEngineWindows]::GetWindowThreadProcessId($taskHandle, [ref]$taskWindowPid)
  if ($taskProcesses.ProcessId -contains $taskWindowPid) {
    # WinForms NotifyIcon IDs start at 1; stock Lively creates one instance.
    $taskIcon = [TooEngineWindows+IconId]::new()
    $taskIcon.size = [Runtime.InteropServices.Marshal]::SizeOf($taskIcon)
    $taskIcon.hwnd = $taskHandle
    $taskIcon.id = 1
    $taskRect = [TooEngineWindows+Rect]::new()
    $taskResult = [TooEngineWindows]::Shell_NotifyIconGetRect([ref]$taskIcon, [ref]$taskRect)
    if ($taskResult -ge 0) { $taskRegisteredIcons.Add(@{ pid = $taskWindowPid; hwnd = $taskHandle.ToInt64(); id = 1; result = $taskResult; rect = $taskRect }) }
  }
  if ($taskProcesses.ProcessId -contains $taskWindowPid -and [TooEngineWindows]::IsWindowVisible($taskHandle)) {
    $taskText = [System.Text.StringBuilder]::new(512)
    [void][TooEngineWindows]::GetWindowText($taskHandle, $taskText, 512)
    if ($taskText.Length -gt 0) { $taskWindows.Add(@{ pid = $taskWindowPid; title = $taskText.ToString() }) }
  }
  return $true
}
[void][TooEngineWindows]::EnumWindows($taskCallback, [IntPtr]::Zero)
$taskTray = [System.Collections.Generic.List[object]]::new()
foreach ($taskClass in @('Shell_TrayWnd', 'NotifyIconOverflowWindow')) {
  $taskHandle = [TooEngineWindows]::FindWindow($taskClass, $null)
  if ($taskHandle -eq [IntPtr]::Zero) { continue }
  $taskElement = [System.Windows.Automation.AutomationElement]::FromHandle($taskHandle)
  $taskElements = $taskElement.FindAll([System.Windows.Automation.TreeScope]::Descendants, [System.Windows.Automation.Condition]::TrueCondition)
  foreach ($taskChild in $taskElements) {
    if ($taskChild.Current.Name -match 'Lively|Too ?Desktop') { $taskTray.Add(@{ name = $taskChild.Current.Name; offscreen = $taskChild.Current.IsOffscreen; host = $taskClass }) }
  }
}
@{ processes = $taskProcesses; visibleEngineWindows = @($taskWindows.ToArray()); registeredEngineIcons = @($taskRegisteredIcons.ToArray()); trayEntries = @($taskTray.ToArray()) } | ConvertTo-Json -Depth 5 -Compress
