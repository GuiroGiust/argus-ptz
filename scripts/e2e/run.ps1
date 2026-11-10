# Windows runner (WIN-E2E): scripts\e2e\run.ps1 -App <exe> -NativeDriver <msedgedriver.exe> [-LogDir <dir>]
# Video = real UVC cam picked from the app's own device list (E2E_UVC_MATCH, default OBSBOT); PTZ = mock-visca.
param([Parameter(Mandatory)][string]$App, [Parameter(Mandatory)][string]$NativeDriver,
      [string]$LogDir = "$env:TEMP\argus-e2e-logs\$(Get-Date -Format yyyyMMdd-HHmmss)",
      [string]$Script = 'smoke-ui.mjs', [string[]]$ScriptArgs = @(), [switch]$Attach)
$ErrorActionPreference = 'Stop'
$dir = $PSScriptRoot; New-Item -ItemType Directory -Force $LogDir | Out-Null
# UVC pan/tilt debug lines (cur/next) are the real-camera position evidence.
if (-not $env:RUST_LOG) { $env:RUST_LOG = 'info,argus_ptz_lib::transports::uvc_control=debug,argus_ptz_lib::commands::preset_commands=debug,argus_ptz_lib::services::hid_report_parser=warn' }
$env:E2E_APP = $App; $env:E2E_LOGDIR = $LogDir; $env:E2E_VISCA_LOG = "$LogDir\visca.jsonl"
$port = if ($env:E2E_VISCA_PORT) { $env:E2E_VISCA_PORT } else { '52381' }
$mock = Start-Process node -ArgumentList "`"$dir\mock-visca.mjs`"",$port,"`"$env:E2E_VISCA_LOG`"" -PassThru -WindowStyle Hidden `
  -RedirectStandardOutput "$LogDir\mock-visca.log" -RedirectStandardError "$LogDir\mock-visca.err"
$appProc = $null; $drv = $null
try {
if ($Attach) {
  # Runner starts the app (stdout -> app.log for UVC pose readback); msedgedriver attaches over CDP.
  $env:WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS = '--remote-debugging-port=9222'
  $env:E2E_ATTACH = '127.0.0.1:9222'; $env:E2E_APP_LOG = "$LogDir\app.log"
  $appProc = Start-Process $App -PassThru -RedirectStandardOutput "$LogDir\app.log" -RedirectStandardError "$LogDir\app.err"
  $env:E2E_APP_PID = "$($appProc.Id)"
  for ($i = 0; $i -lt 100; $i++) { try { Invoke-RestMethod http://127.0.0.1:9222/json/version -TimeoutSec 1 | Out-Null; break } catch { Start-Sleep -Milliseconds 200 } }
  $drv = Start-Process $NativeDriver -ArgumentList '--port=4444' -PassThru -WindowStyle Hidden `
    -RedirectStandardOutput "$LogDir\msedgedriver.log" -RedirectStandardError "$LogDir\msedgedriver.err"
} else {
$drv = Start-Process tauri-driver -ArgumentList '--native-driver',"`"$NativeDriver`"" -PassThru -WindowStyle Hidden `
  -RedirectStandardOutput "$LogDir\tauri-driver.log" -RedirectStandardError "$LogDir\tauri-driver.err"
}
  for ($i = 0; $i -lt 50; $i++) { try { Invoke-RestMethod http://127.0.0.1:4444/status -TimeoutSec 1 | Out-Null; break } catch { Start-Sleep -Milliseconds 200 } }
  node "$dir\$Script" @ScriptArgs 2>&1 | Tee-Object "$LogDir\$([IO.Path]::GetFileNameWithoutExtension($Script)).log"
  $rc = $LASTEXITCODE
} finally {
  foreach ($p in $appProc, $drv, $mock) { if ($p -and -not $p.HasExited) { Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue } }
  Get-Process msedgedriver -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $NativeDriver } | Stop-Process -Force -ErrorAction SilentlyContinue
}
"exit=$rc log=$LogDir"; exit $rc
