<#
.SYNOPSIS
  Runs every test layer and stops at the first failing stage.

.DESCRIPTION
  1. cargo test              Rust unit tests
  2. cargo build --release   the exes the integration tests run
  3. extension unit          node --test tests/unit/*.test.mjs
  4. integration             node --test tests/integration/*.test.mjs
  None of the tests reach Gemini Enterprise or touch a running ge-bridge.

.PARAMETER Quick
  Only stages 1 and 3 (no release build, no integration tests).

.PARAMETER NoBuild
  Skip stage 2 and test the exes already in target\release (or in $env:GE_BRIDGE_TEST_BIN_DIR).
  Useful while your own ge-bridge.exe is running and locks target\release.

.EXAMPLE
  powershell -ExecutionPolicy Bypass -File scripts\windows\test.ps1
#>
param(
  [switch]$Quick,
  [switch]$NoBuild
)
. (Join-Path $PSScriptRoot 'common.ps1')
Assert-Cargo
if (-not (Test-NodeOk)) {
  Stop-WithError "Node.js $($script:GeMinNodeMajor) or later is needed for the tests. Run scripts\windows\setup.ps1."
}

$stages = @(@{ Name = 'cargo test'; Cmd = { cargo test } })
if (-not $Quick -and -not $NoBuild) { $stages += @{ Name = 'cargo build release'; Cmd = { cargo build --release } } }
$stages += @{ Name = 'extension unit'; Cmd = { node --test "tests/unit/*.test.mjs" } }
if (-not $Quick) { $stages += @{ Name = 'integration'; Cmd = { node --test "tests/integration/*.test.mjs" } } }

$summary = @()
foreach ($s in $stages) {
  Write-Step $s.Name
  $sw = [Diagnostics.Stopwatch]::StartNew()
  & $s.Cmd
  $code = $LASTEXITCODE
  $sw.Stop()
  $status = if ($code -eq 0) { 'PASS' } else { 'FAIL' }
  $summary += ('{0,-4}  {1,-20} {2,6:N1}s' -f $status, $s.Name, $sw.Elapsed.TotalSeconds)
  if ($code -ne 0) {
    Write-Host ''
    $summary | ForEach-Object { Write-Host $_ }
    Stop-WithError "stage '$($s.Name)' failed (exit $code)"
  }
}

Write-Host ''
$summary | ForEach-Object { Write-Host $_ }
Write-Host 'ALL STAGES PASSED' -ForegroundColor Green
exit 0
