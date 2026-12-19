# Run with pwsh on Linux. All service operations are mocked and all paths are temporary.
$ErrorActionPreference = 'Stop'
if (!$IsLinux) { throw 'Linux simulation only' }
$root = Join-Path ([IO.Path]::GetTempPath()) ([guid]::NewGuid().ToString())
$env:ProgramFiles="$root/programs"
$env:APPDATA="$root/profiles"
$Config=Join-Path $env:APPDATA 'cn.luoqingciya.NovaDesk.windows'
$Folder=Join-Path $env:ProgramFiles 'NovaDeskPresence'
$Program=Join-Path $Folder 'novadesk-service.exe'
New-Item -ItemType Directory $Config,$Folder | Out-Null
try {
  Set-Content "$Config/config.json" '{}'
  $source = 'client/packaging/service/manage-windows.ps1'
  $errors=$null
  [void][System.Management.Automation.Language.Parser]::ParseFile((Resolve-Path $source),[ref]$null,[ref]$errors)
  if ($errors) { throw $errors }
  # Test the upgrade branch without modifying system services or requiring elevation.
  Get-Content $source | Select-Object -Skip 1 | Set-Content "$root/upgrade.ps1"
  $global:state='Running'
  $global:broken=$false
  function Get-CimInstance { @{ PathName="`"$Program`" --config `"$Config/config.json`""; StartName='NT SERVICE\NovaDeskPresence'; State=$global:state } }
  function Get-Service { @{Status=$global:state} }
  function Stop-Service { $global:state='Stopped' }
  function Start-Service {
    if ($global:broken -and (Get-Content $Program -Raw).Contains('#!')){ throw 'startup failed' }
    $global:state='Running'
  }
  function sc.exe { $global:LASTEXITCODE=0 }
  function Start-Sleep {}
  Set-Content $Program 'old'
  Set-Content "$root/novadesk-service.exe" "#!/bin/sh`nexit 0"
  chmod +x "$root/novadesk-service.exe"
  Set-Content "$root/service.sha256" ((Get-FileHash "$root/novadesk-service.exe").Hash + '  novadesk-service.exe')
  $global:broken=$true
  try { & "$root/upgrade.ps1" -Action Upgrade; throw 'missed failure' } catch { if ($_.Exception.Message -ne 'startup failed') { throw } }
  if ($global:state -ne 'Running' -or (Get-Content $Program) -ne 'old') {throw 'rollback failed'}
  $global:broken=$false
  & "$root/upgrade.ps1" -Action Upgrade
  if ($global:state -ne 'Running' -or !(Get-Content $Program -Raw).Contains('#!')) {throw 'upgrade failed'}
  $global:state='Stopped'
  & "$root/upgrade.ps1" -Action Upgrade
  if ($global:state -ne 'Stopped') {throw 'restarted stopped service'}
  Set-Content "$root/service.sha256" 'invalid  novadesk-service.exe'
  try { & "$root/upgrade.ps1" -Action Upgrade; throw 'missed mismatch' } catch { if ($_.Exception.Message -ne 'Service checksum mismatch') { throw } }
  'PowerShell isolated upgrade tests passed'
} finally {
  Remove-Item -Recurse -Force $root
}
