# Windows runner (WIN-E2E): scripts\e2e\run.ps1 -App <exe> -NativeDriver <msedgedriver.exe> [-LogDir <dir>]
# Video = real UVC cam picked from the app's own device list (E2E_UVC_MATCH, default OBSBOT); PTZ = mock-visca.
param([Parameter(Mandatory)][string]$App, [Parameter(Mandatory)][string]$NativeDriver,
      [string]$LogDir = "$env:TEMP\argus-e2e-logs\$(Get-Date -Format yyyyMMdd-HHmmss)")
$ErrorActionPreference = 'Stop'
$dir = $PSScriptRoot; New-Item -ItemType Directory -Force $LogDir | Out-Null
$env:E2E_APP = $App; $env:E2E_VISCA_LOG = "$LogDir\visca.jsonl"
$port = if ($env:E2E_VISCA_PORT) { $env:E2E_VISCA_PORT } else { '52381' }
$mock = Start-Process node -ArgumentList "`"$dir\mock-visca.mjs`"",$port,"`"$env:E2E_VISCA_LOG`"" -PassThru -WindowStyle Hidden `
  -RedirectStandardOutput "$LogDir\mock-visca.log" -RedirectStandardError "$LogDir\mock-visca.err"
$drv = Start-Process tauri-driver -ArgumentList '--native-driver',"`"$NativeDriver`"" -PassThru -WindowStyle Hidden `
  -RedirectStandardOutput "$LogDir\tauri-driver.log" -RedirectStandardError "$LogDir\tauri-driver.err"
try {
  for ($i = 0; $i -lt 50; $i++) { try { Invoke-RestMethod http://127.0.0.1:4444/status -TimeoutSec 1 | Out-Null; break } catch { Start-Sleep -Milliseconds 200 } }
  node "$dir\smoke.mjs" 2>&1 | Tee-Object "$LogDir\smoke.log"
  $rc = $LASTEXITCODE
} finally {
  foreach ($p in $drv, $mock) { if ($p -and -not $p.HasExited) { Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue } }
  Get-Process msedgedriver -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $NativeDriver } | Stop-Process -Force -ErrorAction SilentlyContinue
}
"exit=$rc log=$LogDir\smoke.log"; exit $rc
