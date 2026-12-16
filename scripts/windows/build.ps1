<#
.SYNOPSIS
  Builds ge-bridge.exe and ge-bridge-cli.exe.

.PARAMETER DebugBuild
  Debug build in target\debug. It keeps a console window, so log output is visible.

.PARAMETER Dist
  Also pack both exes and the extension folder into dist\ge-bridge-windows-<arch>\
  and a .zip next to it, ready to hand to someone who only wants to use ge-bridge.

.EXAMPLE
  powershell -ExecutionPolicy Bypass -File scripts\windows\build.ps1 -Dist
#>
param(
  [switch]$DebugBuild,
  [switch]$Dist
)
. (Join-Path $PSScriptRoot 'common.ps1')
Assert-Cargo

$profileName = if ($DebugBuild) { 'debug' } else { 'release' }
Write-Step "cargo build ($profileName)"
if ($DebugBuild) { Invoke-Native 'cargo build' { cargo build } }
else { Invoke-Native 'cargo build --release' { cargo build --release } }

$out = Join-Path $script:GeRoot "target\$profileName"
Write-Ok (Join-Path $out 'ge-bridge.exe')
Write-Ok (Join-Path $out 'ge-bridge-cli.exe')

if ($Dist) {
  $arch = switch ($env:PROCESSOR_ARCHITECTURE) { 'ARM64' { 'aarch64' } default { 'x86_64' } }
  $name = "ge-bridge-windows-$arch"
  $distRoot = Join-Path $script:GeRoot 'dist'
  $dir = Join-Path $distRoot $name
  Write-Step "packing $dir"
  if (Test-Path $dir) { Remove-Item -Recurse -Force $dir }
  New-Item -ItemType Directory -Force $dir | Out-Null
  Copy-Item (Join-Path $out 'ge-bridge.exe'), (Join-Path $out 'ge-bridge-cli.exe') $dir
  Copy-Item -Recurse (Join-Path $script:GeRoot 'extension') (Join-Path $dir 'extension')
  Copy-Item (Join-Path $script:GeRoot 'README.md') $dir
  $zip = Join-Path $distRoot "$name.zip"
  if (Test-Path $zip) { Remove-Item -Force $zip }
  Compress-Archive -Path $dir -DestinationPath $zip
  Write-Ok $zip
}

Write-Host ''
Write-Host 'Next: scripts\windows\run.ps1   (starts ge-bridge; then load the extension, see README -> Quick start)'
