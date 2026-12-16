# Shared helpers for scripts\windows\*.ps1. Dot-source it; do not run it.
# Works in Windows PowerShell 5.1 and PowerShell 7.

$ErrorActionPreference = 'Stop'
$script:GeRoot = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
Set-Location $script:GeRoot

# Node is needed only for the tests.
$script:GeMinNodeMajor = 22

function Write-Step([string]$Text) { Write-Host "==> $Text" -ForegroundColor Cyan }
function Write-Ok([string]$Text)   { Write-Host "  ok    $Text" -ForegroundColor Green }
function Write-Warn([string]$Text) { Write-Host "  warn  $Text" -ForegroundColor Yellow }
function Write-Miss([string]$Text) { Write-Host "  miss  $Text" -ForegroundColor Red }
function Stop-WithError([string]$Text) { Write-Host "error: $Text" -ForegroundColor Red; exit 1 }

function Test-Command([string]$Name) { [bool](Get-Command $Name -ErrorAction SilentlyContinue) }

# Picks up PATH changes made by installers in this same session.
function Update-SessionPath {
  $machine = [Environment]::GetEnvironmentVariable('Path', 'Machine')
  $user = [Environment]::GetEnvironmentVariable('Path', 'User')
  $env:Path = "$machine;$user"
  $cargoBin = Join-Path $env:USERPROFILE '.cargo\bin'
  if ((Test-Path $cargoBin) -and ($env:Path -notlike "*$cargoBin*")) { $env:Path = "$cargoBin;$env:Path" }
}
Update-SessionPath

function Get-NodeMajor {
  if (-not (Test-Command 'node')) { return 0 }
  try { return [int](& node -p "process.versions.node.split('.')[0]") } catch { return 0 }
}

function Test-NodeOk { (Get-NodeMajor) -ge $script:GeMinNodeMajor }

# Path of a Visual Studio install that has the MSVC C++ tools, or $null.
function Get-MsvcPath {
  $vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
  if (-not (Test-Path $vswhere)) { return $null }
  $p = & $vswhere -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
  if ($p) { return $p } else { return $null }
}

function Assert-Cargo {
  if (-not (Test-Command 'cargo')) { Stop-WithError 'cargo not found. Run scripts\windows\setup.ps1 first.' }
}

# Runs a native command and stops the script if it fails.
function Invoke-Native([string]$What, [scriptblock]$Cmd) {
  & $Cmd
  if ($LASTEXITCODE -ne 0) { Stop-WithError "$What failed (exit $LASTEXITCODE)" }
}

$script:GeBinDir = if ($env:GE_BRIDGE_TEST_BIN_DIR) { $env:GE_BRIDGE_TEST_BIN_DIR } else { Join-Path $script:GeRoot 'target\release' }
$script:GeServerExe = Join-Path $script:GeBinDir 'ge-bridge.exe'
$script:GeCliExe = Join-Path $script:GeBinDir 'ge-bridge-cli.exe'
