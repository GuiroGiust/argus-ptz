# Foreground/focus probe for the app window (Windows). Prints one JSON line:
# {"appFg":bool,"fgPid":N,"fgProc":"..","fgTitle":"..","idleMs":N,"activated":bool}
# idleMs = time since the last real keyboard/mouse input on this machine (GetLastInputInfo).
# -Activate: if the app window isn't foreground, restore it and bring it to the front once
# (AttachThreadInput + SetForegroundWindow; no synthetic input), then report the state after.
param([Parameter(Mandatory)][int]$AppPid, [switch]$Activate)
$ErrorActionPreference = 'Stop'
Add-Type -TypeDefinition @'
using System; using System.Runtime.InteropServices; using System.Text;
public static class E2eFocus {
  [StructLayout(LayoutKind.Sequential)] struct LII { public uint cb; public uint t; }
  [DllImport("user32.dll")] static extern IntPtr GetForegroundWindow();
  [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll")] static extern bool GetLastInputInfo(ref LII l);
  [DllImport("user32.dll")] static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("user32.dll")] static extern bool BringWindowToTop(IntPtr h);
  [DllImport("user32.dll")] static extern bool ShowWindow(IntPtr h, int cmd);
  [DllImport("user32.dll")] static extern bool IsIconic(IntPtr h);
  [DllImport("user32.dll")] static extern bool AttachThreadInput(uint a, uint b, bool attach);
  [DllImport("kernel32.dll")] static extern uint GetCurrentThreadId();
  public static uint FgPid() { uint p; GetWindowThreadProcessId(GetForegroundWindow(), out p); return p; }
  public static string FgTitle() { var s = new StringBuilder(256); GetWindowText(GetForegroundWindow(), s, 256); return s.ToString(); }
  public static long IdleMs() { var l = new LII(); l.cb = 8; GetLastInputInfo(ref l); return (long)(uint)(Environment.TickCount - (int)l.t); }
  public static void Activate(IntPtr h) {
    uint dummy; uint fgT = GetWindowThreadProcessId(GetForegroundWindow(), out dummy), me = GetCurrentThreadId();
    bool att = fgT != 0 && fgT != me && AttachThreadInput(me, fgT, true);
    try { if (IsIconic(h)) ShowWindow(h, 9); BringWindowToTop(h); SetForegroundWindow(h); }
    finally { if (att) AttachThreadInput(me, fgT, false); }
  } }
'@
$p = Get-Process -Id $AppPid
$activated = $false
if ($Activate -and [E2eFocus]::FgPid() -ne [uint32]$AppPid -and $p.MainWindowHandle -ne [IntPtr]::Zero) {
  [E2eFocus]::Activate($p.MainWindowHandle); $activated = $true; Start-Sleep -Milliseconds 300
}
$fp = [E2eFocus]::FgPid(); $fn = (Get-Process -Id $fp -ErrorAction SilentlyContinue).Name
[pscustomobject]@{ appFg = ($fp -eq [uint32]$AppPid); fgPid = $fp; fgProc = $fn; fgTitle = [E2eFocus]::FgTitle(); idleMs = [E2eFocus]::IdleMs(); activated = $activated } | ConvertTo-Json -Compress
