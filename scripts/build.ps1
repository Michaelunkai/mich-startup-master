# Mich Startup Master - build, test and guarded deploy to build\
#   powershell -NoProfile -ExecutionPolicy Bypass -File scripts\build.ps1             (build, test, deploy, relaunch)
#   powershell -NoProfile -ExecutionPolicy Bypass -File scripts\build.ps1 -StageOnly  (build and test only; stop the resident app first)
# Everything it writes stays inside the project folder. The marker is written only after every live gate passed.
#Requires -Version 5.1
[CmdletBinding()]
param(
  [switch]$StageOnly,
  [switch]$KeepCache
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version 2.0

$Root = Split-Path -Parent $PSScriptRoot
$BuildDir = Join-Path $Root 'build'
$LiveExe = Join-Path $BuildDir 'MichStartupMaster.exe'
$ArtifactDir = Join-Path $Root 'artifacts'
$OutputDir = Join-Path $ArtifactDir 'runtime-output'
$StageDir = Join-Path $ArtifactDir 'stage'
$StageExe = Join-Path $StageDir 'MichStartupMaster.exe'
$PreviousExe = Join-Path $ArtifactDir 'previous\MichStartupMaster.exe'
$MarkerPath = Join-Path $OutputDir 'deployment-active.json'
$CargoTarget = Join-Path $Root 'rust\target'
$StopScript = Join-Path $Root 'Stop-MichStartupMaster.ps1'
$Version = (Select-String -Path (Join-Path $Root 'rust\Cargo.toml') -Pattern '^version\s*=\s*"([^"]+)"' | Select-Object -First 1).Matches[0].Groups[1].Value

function Write-Step([string]$Text) { Write-Host "==> $Text" -ForegroundColor Cyan }

function Stop-Resident {
  if (-not (Get-Process -Name 'MichStartupMaster' -ErrorAction SilentlyContinue)) { return }
  # The resident app runs elevated, so stopping it needs the same token.
  $arguments = '-NoProfile -ExecutionPolicy Bypass -File "{0}" -ExecutablePath "{1}"' -f $StopScript, $LiveExe
  # The app runs short-lived helpers of the same exe; one that starts or ends mid-stop fails that attempt.
  foreach ($attempt in 1..4) {
    $stop = Start-Process -FilePath 'powershell.exe' -ArgumentList $arguments -Verb RunAs -WindowStyle Hidden -Wait -PassThru
    if ($stop.ExitCode -eq 0) { return }
    Start-Sleep -Seconds 1
  }
  throw "Stop-MichStartupMaster.ps1 failed 4 times, last exit code $($stop.ExitCode)"
}

function Start-Resident {
  Start-ScheduledTask -TaskPath '\MichStartupMaster\' -TaskName 'MichStartupMasterApp'
  $deadline = (Get-Date).AddSeconds(30)
  do {
    Start-Sleep -Milliseconds 500
    $running = @(Get-Process -Name 'MichStartupMaster' -ErrorAction SilentlyContinue).Count -gt 0
  } while (-not $running -and (Get-Date) -lt $deadline)
  $result = (Get-ScheduledTaskInfo -TaskPath '\MichStartupMaster\' -TaskName 'MichStartupMasterApp').LastTaskResult
  # 0x41301 = the task is still running, which is how an unelevated resident reports itself.
  if (-not $running -or ($result -ne 0 -and $result -ne 0x41301)) { throw ('Logon task did not start the app (running={0} result=0x{1:X})' -f $running, $result) }
}

function Invoke-Gate([string]$Name, [string]$Expected) {
  $text = & $LiveExe $Name 2>&1 | Out-String
  if ($LASTEXITCODE -ne 0 -or $text -notmatch $Expected) { throw "Gate $Name failed (exit=$LASTEXITCODE): $($text.Substring(0, [Math]::Min(400, $text.Length)))" }
  Write-Host ($text.Trim() -split "`r?`n" | Select-Object -First 1)
}

$deploying = $false
try {
  Write-Step "Build $Version (cargo release)"
  $env:CARGO_TARGET_DIR = $CargoTarget
  $target = 'x86_64-pc-windows-msvc'
  $kits = (Get-ItemProperty 'HKLM:\SOFTWARE\WOW6432Node\Microsoft\Windows Kits\Installed Roots' -ErrorAction SilentlyContinue)
  $sdkBin = if ($kits -and $kits.PSObject.Properties['KitsRoot10']) { Join-Path $kits.KitsRoot10 'bin' } else { '' }
  $ErrorActionPreference = 'Continue'
  $msvcStd = try { "$(& rustc --print target-libdir --target $target 2>$null)".Trim() } catch { '' }
  $ErrorActionPreference = 'Stop'
  if (-not $sdkBin -or -not (Test-Path -LiteralPath $sdkBin) -or -not $msvcStd -or -not (Test-Path -LiteralPath $msvcStd)) {
    # No Windows SDK (rc.exe), or Rust has no MSVC target: use the MinGW toolchain.
    $target = 'x86_64-pc-windows-gnu'
    if (Test-Path -LiteralPath 'F:\backup\rust\native\mingw64\bin') { $env:PATH = "F:\backup\rust\native\mingw64\bin;F:\backup\rust\cargo\bin;$env:PATH" }
  }
  Push-Location (Join-Path $Root 'rust')
  try {
    # cargo reports progress on stderr, which Windows PowerShell would turn into a terminating error.
    $ErrorActionPreference = 'Continue'
    & cargo build --release --locked --target $target -p msm-app
    $cargoExit = $LASTEXITCODE
  } finally { $ErrorActionPreference = 'Stop'; Pop-Location }
  if ($cargoExit -ne 0) { throw "cargo build failed with $cargoExit" }

  Write-Step 'Stage'
  New-Item -ItemType Directory -Force -Path $StageDir | Out-Null
  Copy-Item -LiteralPath (Join-Path $CargoTarget "$target\release\MichStartupMaster.exe") -Destination $StageExe -Force

  if (-not $StageOnly) { Write-Step 'Stop resident app'; Stop-Resident }

  Write-Step 'Safe suite against the staged exe'
  $ErrorActionPreference = 'Continue'
  $suite = & powershell.exe -NoProfile -ExecutionPolicy Bypass -File (Join-Path $PSScriptRoot 'test.ps1') -TestAppPath $StageExe 2>&1 | Out-String
  $suiteExit = $LASTEXITCODE
  $ErrorActionPreference = 'Stop'
  Write-Host $suite.Trim()
  if ($suiteExit -ne 0 -or $suite -notmatch 'SAFE_TESTS passed') { throw "Safe suite failed (exit=$suiteExit)" }
  if ($StageOnly) { Write-Host "STAGED_AND_TESTED binary=$StageExe version=$Version" -ForegroundColor Green; exit 0 }

  Write-Step 'Deploy to build\'
  New-Item -ItemType Directory -Force -Path $BuildDir, (Split-Path -Parent $PreviousExe), $OutputDir | Out-Null
  if (Test-Path -LiteralPath $LiveExe) { Copy-Item -LiteralPath $LiveExe -Destination $PreviousExe -Force }
  $deploying = $true
  Copy-Item -LiteralPath $StageExe -Destination $LiveExe -Force

  Write-Step 'Register and start the boot agent'
  $registration = & $LiveExe --register-agent 2>&1 | Out-String
  if ($LASTEXITCODE -ne 0) { throw "Agent registration failed: $registration" }
  Start-Resident

  Write-Step 'Live gates'
  Invoke-Gate '--smoke' 'passed=true'
  Invoke-Gate '--verify-live-inventory' 'passed=true'
  Invoke-Gate '--verify-switches' 'VERIFY_SWITCHES passed=true'
  Invoke-Gate '--audit-boot' '(?s)gaps=0 errors=0.*TRAY_AUDIT apps=\d+ running=\d+ findings=0 uncertain=0'

  $marker = [ordered]@{ outcome = 'DEPLOYED_AND_VERIFIED'; binary = $LiveExe; version = $Version; deployedAt = (Get-Date).ToUniversalTime().ToString('yyyy-MM-ddTHH:mm:ssZ') }
  [IO.File]::WriteAllText($MarkerPath, ($marker | ConvertTo-Json))
  $deploying = $false

  Write-Step 'Remove build leftovers'
  $leftovers = @($StageDir, (Split-Path -Parent $PreviousExe)) + @(Get-ChildItem -LiteralPath $OutputDir -Directory -Filter 'safe-test-*' | ForEach-Object FullName)
  if (-not $KeepCache) { $leftovers += $CargoTarget }
  foreach ($path in $leftovers) { if (Test-Path -LiteralPath $path) { Remove-Item -LiteralPath $path -Recurse -Force } }

  Write-Host "DEPLOYED_AND_VERIFIED binary=$LiveExe version=$Version" -ForegroundColor Green
  exit 0
}
catch {
  $ErrorActionPreference = 'Continue'
  Write-Host "FAILED: $($_.Exception.Message)" -ForegroundColor Red
  if ($deploying -and (Test-Path -LiteralPath $PreviousExe)) {
    Write-Step 'Roll back to the previous exe'
    try { Stop-Resident; Copy-Item -LiteralPath $PreviousExe -Destination $LiveExe -Force; Write-Host 'Previous exe restored.' }
    catch { Write-Host "Rollback failed: $($_.Exception.Message). Previous exe: $PreviousExe" -ForegroundColor Red }
  }
  if (-not $StageOnly -and -not (Get-Process -Name 'MichStartupMaster' -ErrorAction SilentlyContinue)) {
    try { Start-Resident; Write-Host 'App restarted.' } catch { Write-Host "App not restarted: $($_.Exception.Message)" -ForegroundColor Red }
  }
  exit 1
}
