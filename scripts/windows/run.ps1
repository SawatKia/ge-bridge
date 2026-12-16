<#
.SYNOPSIS
  Builds ge-bridge if needed and starts it.

.DESCRIPTION
  By default ge-bridge.exe starts in the background with its tray icon, like a double-click.
  -NoTray runs the server in this window without a tray icon until you press Ctrl+C.

.PARAMETER Port
  Port for this run only (default 8787, or the saved one).

.PARAMETER NoTray
  Run without a tray icon, in this window.

.EXAMPLE
  powershell -ExecutionPolicy Bypass -File scripts\windows\run.ps1
#>
param(
  [int]$Port = 0,
  [switch]$NoTray
)
. (Join-Path $PSScriptRoot 'common.ps1')

if (-not (Test-Path $script:GeServerExe)) {
  Write-Step 'no release build yet, building'
  Assert-Cargo
  Invoke-Native 'cargo build --release' { cargo build --release }
}

if ($Port -gt 0) { $env:GE_BRIDGE_PORT = "$Port" }
$shownPort = if ($Port -gt 0) { $Port } else { 8787 }
Write-Host "Load the browser extension once: chrome://extensions -> Developer mode -> Load unpacked -> $(Join-Path $script:GeRoot 'extension')"
Write-Host "Check it: & '$($script:GeCliExe)' doctor"
Write-Host "Dashboard: http://127.0.0.1:$shownPort/"

if ($NoTray) {
  $env:GE_BRIDGE_NO_TRAY = '1'
  Write-Step 'ge-bridge running without a tray icon (Ctrl+C to stop)'
  Start-Process -FilePath $script:GeServerExe -NoNewWindow -Wait
}
else {
  Start-Process -FilePath $script:GeServerExe
  Write-Ok 'ge-bridge started. Look for its icon in the system tray (click ^ if hidden).'
}
