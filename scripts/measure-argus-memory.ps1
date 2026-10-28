# 004-4.8 operator helper — sample Argus process Working Set (MiB).
# Usage (with Argus running):
#   powershell -File scripts/measure-argus-memory.ps1
#   powershell -File scripts/measure-argus-memory.ps1 -Label "1cam-live"
# Prefer in-app Advanced → Process memory for the true WebView+Rust process.

param(
    [string]$Label = "sample",
    [string]$ProcessName = "argus-ptz"
)

$procs = Get-Process -Name $ProcessName -ErrorAction SilentlyContinue
if (-not $procs) {
    $procs = Get-Process | Where-Object {
        $_.ProcessName -match "argus|Argus"
    }
}

if (-not $procs) {
    Write-Host "No Argus process found. Start the app (npm run tauri dev) then re-run."
    Write-Host "Or use Advanced → Process memory inside the app."
    exit 1
}

foreach ($p in $procs) {
    $ws = [math]::Round($p.WorkingSet64 / 1MB, 1)
    $priv = [math]::Round($p.PrivateMemorySize64 / 1MB, 1)
    $line = "{0:u}  {1}: pid={2}  WS={3} MiB  private={4} MiB  name={5}" -f `
        (Get-Date), $Label, $p.Id, $ws, $priv, $p.ProcessName
    Write-Host $line
}
