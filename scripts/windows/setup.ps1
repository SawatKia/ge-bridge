<#
.SYNOPSIS
  Checks and installs what ge-bridge needs on Windows, then downloads the Rust crates.

.DESCRIPTION
  Gets this PC ready to build and test ge-bridge:
    - Visual Studio Build Tools with the C++ workload (the MSVC linker)
    - Rust (cargo) through rustup
    - Node.js 22 or later, only for the tests
  Missing tools are installed with winget. Then "cargo fetch" downloads the crates.

.PARAMETER Check
  Only report what is missing. Exits 1 if anything required is missing.

.PARAMETER Yes
  Install what is missing without asking (for scripts and AI agents).
  This also accepts winget's source and package agreements for those installs.

.EXAMPLE
  powershell -ExecutionPolicy Bypass -File scripts\windows\setup.ps1
.EXAMPLE
  powershell -ExecutionPolicy Bypass -File scripts\windows\setup.ps1 -Check
#>
param(
  [switch]$Check,
  [switch]$Yes
)
. (Join-Path $PSScriptRoot 'common.ps1')

function Confirm-Step([string]$Question) {
  if ($Yes) { return $true }
  if (-not [Environment]::UserInteractive -or [Console]::IsInputRedirected) { return $false }
  $answer = Read-Host "$Question [y/N]"
  return $answer -match '^(y|yes)$'
}

function Install-WithWinget([string]$Id, [string[]]$Extra = @()) {
  if (-not (Test-Command 'winget')) {
    Stop-WithError "winget is not available. Install '$Id' by hand, then run this script again."
  }
  $wingetArgs = @('install', '--id', $Id, '-e', '--source', 'winget') + $Extra
  if ($Yes) { $wingetArgs += @('--accept-source-agreements', '--accept-package-agreements') }
  & winget @wingetArgs
  if ($LASTEXITCODE -ne 0) { Stop-WithError "winget install $Id failed (exit $LASTEXITCODE)" }
  Update-SessionPath
}

$missing = $false
Write-Step 'Checking prerequisites'

if (Test-Command 'git') { Write-Ok ((& git --version) -replace 'git version ', 'git ') }
else { Write-Warn 'git not found (only needed to clone and update the repo)' }

$msvc = Get-MsvcPath
if ($msvc) { Write-Ok "MSVC C++ build tools ($msvc)" }
elseif ($Check) { Write-Miss 'Visual Studio Build Tools with "Desktop development with C++"'; $missing = $true }
elseif (Confirm-Step 'Install Visual Studio Build Tools 2022 with the C++ workload (several GB)?') {
  Install-WithWinget 'Microsoft.VisualStudio.2022.BuildTools' @('--override', '--quiet --wait --norestart --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended')
  if (Get-MsvcPath) { Write-Ok 'MSVC C++ build tools installed' }
  else { Write-Miss 'Build Tools installed, but the C++ tools were not found. Open "Visual Studio Installer" and add "Desktop development with C++".'; $missing = $true }
}
else { Write-Miss 'Visual Studio Build Tools with "Desktop development with C++"'; $missing = $true }

if (Test-Command 'cargo') { Write-Ok (& cargo --version) }
elseif ($Check) { Write-Miss 'Rust. Install from https://rustup.rs or run this script with -Yes'; $missing = $true }
elseif (Confirm-Step 'Install Rust with rustup (winget Rustlang.Rustup)?') {
  Install-WithWinget 'Rustlang.Rustup'
  if (Test-Command 'rustup') { & rustup default stable-msvc | Out-Null }
  if (Test-Command 'cargo') { Write-Ok (& cargo --version) }
  else { Write-Miss 'rustup installed, but cargo is not on PATH yet. Open a new terminal and run this script again.'; $missing = $true }
}
else { Write-Miss 'Rust. Install from https://rustup.rs or run this script with -Yes'; $missing = $true }

if (Test-NodeOk) { Write-Ok "Node.js $(& node --version) (for the tests)" }
elseif (-not $Check -and (Confirm-Step "Install Node.js LTS with winget (needed only for the tests)?")) {
  Install-WithWinget 'OpenJS.NodeJS.LTS'
  if (Test-NodeOk) { Write-Ok "Node.js $(& node --version)" }
  else { Write-Warn 'Node.js installed. Open a new terminal so it is on PATH.' }
}
else { Write-Warn "Node.js $($script:GeMinNodeMajor)+ not found. Only the tests need it. Install from https://nodejs.org" }

if ($missing) {
  Write-Host ''
  Stop-WithError 'some prerequisites are missing (see above). Fix them, then run this script again.'
}

if (-not $Check) {
  Write-Step 'Downloading Rust crates (cargo fetch)'
  Invoke-Native 'cargo fetch' { cargo fetch }
}

Write-Host ''
Write-Ok 'Ready. Next steps:'
Write-Host '  scripts\windows\build.ps1   build target\release\ge-bridge.exe and ge-bridge-cli.exe'
Write-Host '  scripts\windows\test.ps1    run every test layer'
Write-Host '  scripts\windows\run.ps1     start ge-bridge (tray icon)'
