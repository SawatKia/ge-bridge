# Kept for old docs and habits. The test runner now lives in scripts\windows\test.ps1.
& (Join-Path (Split-Path -Parent $PSScriptRoot) 'scripts\windows\test.ps1') @args
exit $LASTEXITCODE
