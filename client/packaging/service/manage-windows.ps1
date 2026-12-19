#Requires -RunAsAdministrator
[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidateSet('Install','Upgrade','Uninstall')][string]$Action,
    [string]$ConfigDir = (Join-Path $env:APPDATA 'cn.luoqingciya.NovaDesk.windows')
)
$ErrorActionPreference = 'Stop'
$name = 'NovaDeskPresence'
$account = "NT SERVICE\$name"
$dir = Join-Path $env:ProgramFiles 'NovaDeskPresence'
$exe = Join-Path $dir 'novadesk-service.exe'
$service = Get-CimInstance Win32_Service -Filter "Name='$name'"
function Remove-PresenceService($instance) {
    if ($instance.State -ne 'Stopped') { Stop-Service -Name $name }
    if (Test-Path -LiteralPath $ConfigDir) {
        & icacls.exe $ConfigDir /remove:g $account
        if ($LASTEXITCODE -ne 0) { throw 'Failed to remove service read permission' }
    }
    $result = Invoke-CimMethod -InputObject $instance -MethodName Delete
    if ($result.ReturnValue -ne 0) { throw "Service deletion failed ($($result.ReturnValue))" }
}
function Set-PresenceRecovery {
    & sc.exe failure $name reset= 86400 actions= restart/10000/restart/30000/restart/60000
    if ($LASTEXITCODE -ne 0) { throw 'Unable to set service recovery actions' }
}

function Start-PresenceChecked {
    Start-Service -Name $name
    Start-Sleep -Seconds 2
    if ((Get-Service -Name $name).Status -ne 'Running') { throw 'Service failed its startup check' }
}

if ($Action -eq 'Uninstall') {
    if ($service) {
        if ($service.PathName -ne ('"{0}" --config "{1}"' -f $exe,(Join-Path $ConfigDir 'config.json'))) {
            throw 'Specify the same ConfigDir used at installation.'
        }
        Remove-PresenceService $service
    }
    if (Test-Path -LiteralPath $exe) { Remove-Item -LiteralPath $exe }
    return
}
$config = Join-Path $ConfigDir 'config.json'
$command = '"{0}" --config "{1}"' -f $exe,$config
if ($Action -eq 'Upgrade') {
    if (!$service -or $service.PathName -ne $command -or $service.StartName -ne $account) {
        throw 'Expected an installed service with the same ConfigDir and service account.'
    }
    if ($service.State -notin 'Running','Stopped') { throw 'Wait until the service is running or stopped.' }
} elseif ($service) { throw 'Service already installed. Use -Action Upgrade.' }
if (!(Test-Path -LiteralPath $config -PathType Leaf)) { throw 'Desktop config.json not found. Specify -ConfigDir.' }
New-Item -ItemType Directory -Force -Path $dir | Out-Null
$source = Join-Path $PSScriptRoot 'novadesk-service.exe'
$expected = (Get-Content -LiteralPath (Join-Path $PSScriptRoot 'service.sha256') -Raw).Split(' ')[0]
$staged = Join-Path $dir ([guid]::NewGuid().ToString() + '.exe')
try {
    Copy-Item -LiteralPath $source -Destination $staged
    if ((Get-FileHash -Algorithm SHA256 -LiteralPath $staged).Hash -ne $expected) {
        throw 'Service checksum mismatch'
    }
    & $staged --check --config $config
    if ($LASTEXITCODE -ne 0) { throw 'Invalid desktop configuration.' }
    if ($Action -eq 'Upgrade') {
        $running = $service.State -eq 'Running'
        $backup = "$staged.previous"
        if ($running) { Stop-Service -Name $name }
        try {
            [System.IO.File]::Replace($staged, $exe, $backup)
            Set-PresenceRecovery
            if ($running) { Start-PresenceChecked }
        } catch {
            $failure = $_
            if (Test-Path -LiteralPath $backup) {
                if ((Get-Service -Name $name).Status -ne 'Stopped') { Stop-Service -Name $name }
                [System.IO.File]::Replace($backup, $exe, $staged)
            }
            if ($running) { Start-PresenceChecked }
            throw $failure
        }
        Remove-Item -LiteralPath $backup
        return
    }
    Move-Item -LiteralPath $staged -Destination $exe -Force
} finally {
    if (Test-Path -LiteralPath $staged) { Remove-Item -LiteralPath $staged }
}
$result = Invoke-CimMethod -ClassName Win32_Service -MethodName Create -Arguments @{
    Name = $name
    DisplayName = 'NovaDesk Device Presence'
    PathName = $command
    ServiceType = [byte]16
    ErrorControl = [byte]1
    StartMode = 'Automatic'
    DesktopInteract = $false
    StartName = $account
}
if ($result.ReturnValue -ne 0) { throw "Service creation failed ($($result.ReturnValue))" }
try {
    # The desktop replaces config.json atomically, so grant inheritable read access.
    & icacls.exe $ConfigDir /grant:r "${account}:(OI)(R)"
    if ($LASTEXITCODE -ne 0) { throw 'Could not grant read access' }
    Set-PresenceRecovery
    Start-PresenceChecked
} catch {
    Remove-PresenceService (Get-CimInstance Win32_Service -Filter "Name='$name'")
    throw
}
