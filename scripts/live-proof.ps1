# Live proof of "disabled stays disabled" with throwaway entries named "ZzProbe Live": a Run value, two Startup
# files, a task and a service. Stops before changing anything when the plan names an entry that is not its own,
# and removes all of them at the end. Needs the resident app and an elevated shell; takes about two minutes.
#   powershell -NoProfile -ExecutionPolicy Bypass -File scripts\live-proof.ps1 [-Out <file>]
#Requires -Version 5.1
#Requires -RunAsAdministrator
[CmdletBinding()]
param([string]$Out = '')
if (-not $Out) { $Out = Join-Path $PSScriptRoot '..\artifacts\live-proof.txt' }
$ErrorActionPreference = 'Continue'
$exe = Join-Path $PSScriptRoot '..\build\MichStartupMaster.exe'
$run = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
$name = 'ZzProbe Live'; $svc = 'ZzProbeLiveSvc'
$lnk = Join-Path ([Environment]::GetFolderPath('Startup')) "$name.lnk"
$cmdFile = Join-Path ([Environment]::GetFolderPath('Startup')) "$name.cmd"
$svcKey = "HKLM:\SYSTEM\CurrentControlSet\Services\$svc"
$state = Join-Path $env:LOCALAPPDATA 'MichStartupMaster'
$log = New-Object System.Collections.Generic.List[string]
function Say([string]$t) { $log.Add($t); Write-Host $t; $log | Set-Content -LiteralPath $Out -Encoding UTF8 }
function Add-Link { $s = (New-Object -ComObject WScript.Shell).CreateShortcut($lnk); $s.TargetPath = 'C:\ZzProbe\live.exe'; $s.Save() }
function Get-State {
  $task = Get-ScheduledTask -TaskPath '\' -TaskName $name -ErrorAction SilentlyContinue
  [ordered]@{
    run = [bool](Get-ItemProperty -Path $run -Name $name -ErrorAction SilentlyContinue)
    extra = [bool](Get-ItemProperty -Path $run -Name 'ZzProbe Extra' -ErrorAction SilentlyContinue)
    lnk = Test-Path -LiteralPath $lnk; cmd = Test-Path -LiteralPath $cmdFile
    task = [bool]($task -and $task.Settings.Enabled)
    svc = ((Get-ItemProperty -Path $svcKey -Name Start -ErrorAction SilentlyContinue).Start -eq 2)
  }
}
function Show([string]$label) { $s = Get-State; Say ('{0,-34} {1}' -f $label, (($s.GetEnumerator() | ForEach-Object { '{0}={1}' -f $_.Key, $(if ($_.Value) { 'ON' } else { 'off' }) }) -join ' ')) }
function Wait-Until([scriptblock]$test, [int]$seconds) {
  $w = [Diagnostics.Stopwatch]::StartNew()
  while ($w.Elapsed.TotalSeconds -lt $seconds) { if (& $test) { return [Math]::Round($w.Elapsed.TotalSeconds, 1) }; Start-Sleep -Milliseconds 200 }
  return -1
}
function Invoke-App { $t = & $exe @args 2>&1 | Out-String; Say ("> {0}`r`n{1}  exit={2}" -f ($args -join ' '), $t.TrimEnd(), $LASTEXITCODE) }
$tail = (Get-ItemProperty "HKLM:\SYSTEM\CurrentControlSet\Services\Tailscale" -Name Start).Start
try {
  New-Item -ItemType Directory -Force 'C:\ZzProbe' | Out-Null
  Copy-Item "$env:SystemRoot\System32\whoami.exe" 'C:\ZzProbe\live.exe' -Force
  Set-ItemProperty -Path $run -Name $name -Value 'C:\ZzProbe\live.exe --tray'
  Add-Link; Set-Content -LiteralPath $cmdFile -Value '@exit' -Encoding ASCII
  $a = New-ScheduledTaskAction -Execute 'C:\ZzProbe\live.exe' -Argument '--task'; $tr = New-ScheduledTaskTrigger -AtLogOn
  Register-ScheduledTask -TaskPath '\' -TaskName $name -Action $a -Trigger $tr -Force | Out-Null
  & sc.exe create $svc binPath= 'C:\ZzProbe\live.exe --svc' start= auto DisplayName= $name | Out-Null
  Show 'created'
  $b = [Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes("Registry Run$([char]1)$name$([char]1)"))
  $seen = Wait-Until { (Get-Content -LiteralPath (Join-Path $state 'startup-first-seen.tsv') -Raw).Contains($b.Substring(0, 32)) } 40
  Say "hidden app noticed the new entries after $seen s"
  $plan = & $exe disable $name --plan 2>&1 | Out-String; Say $plan.TrimEnd()
  $foreign = @($plan -split "`r?`n" | Where-Object { $_ -match '^\s{2}\S' -and $_ -notmatch 'ZzProbe' })
  if ($foreign.Count -gt 0 -or $plan -notmatch 'PLAN disable ZzProbe') { Say 'ABORT: the plan names something that is not mine'; throw 'foreign entry in plan' }
  Invoke-App disable $name
  Show 'after disable'
  Invoke-App disable $name
  Set-ItemProperty -Path $run -Name $name -Value 'C:\ZzProbe\live.exe --back'
  $t1 = Wait-Until { -not (Get-State).run } 40
  Add-Link; $t2 = Wait-Until { -not (Get-State).lnk } 40
  Enable-ScheduledTask -TaskPath '\' -TaskName $name | Out-Null; $t3 = Wait-Until { -not (Get-State).task } 40
  Set-ItemProperty -Path $svcKey -Name Start -Value 2; $t4 = Wait-Until { -not (Get-State).svc } 45
  Say "came back and was switched off again after: Run $t1 s, Startup file $t2 s, task $t3 s, service $t4 s"
  Set-ItemProperty -Path $run -Name 'ZzProbe Extra' -Value 'C:\ZzProbe\extra.exe'
  $t5 = Wait-Until { -not (Get-State).extra } 60
  Say "a new entry of the same app was switched off after $t5 s"
  Show 'all off'
  Invoke-App enable $name
  Show 'after enable'
  Start-Sleep -Seconds 40
  Show '40 s later, still on'
  Say ("Run value restored: {0}" -f (Get-ItemProperty -Path $run -Name $name -ErrorAction SilentlyContinue).$name)
}
finally {
  Remove-ItemProperty -Path $run -Name $name, 'ZzProbe Extra' -ErrorAction SilentlyContinue
  foreach ($f in $lnk, $cmdFile) { if (Test-Path -LiteralPath $f) { Remove-Item -LiteralPath $f -Force } }
  Unregister-ScheduledTask -TaskPath '\' -TaskName $name -Confirm:$false -ErrorAction SilentlyContinue
  & sc.exe delete $svc | Out-Null
  if (Test-Path -LiteralPath 'C:\ZzProbe') { Remove-Item -LiteralPath 'C:\ZzProbe' -Recurse -Force }
  # The programs are gone: the boot repair forgets that the task was wanted on.
  & $exe --repair-rules | Out-Null
  Show 'cleaned up'
  Say ("Tailscale start type before/after: {0}/{1}" -f $tail, (Get-ItemProperty "HKLM:\SYSTEM\CurrentControlSet\Services\Tailscale" -Name Start).Start)
  Say ('leftovers: managed={0} listed={1}' -f (& $exe --list-managed | Select-String -Pattern 'ZzProbe' -Quiet), (& $exe starts --all --routes | Select-String -Pattern 'ZzProbe' -Quiet))
  Say 'DONE'
}
